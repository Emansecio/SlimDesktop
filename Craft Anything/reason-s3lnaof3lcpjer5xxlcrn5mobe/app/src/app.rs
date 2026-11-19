//! A janela: sidebar com Projetos e sessões, conversa com o agente e painel do projeto.

use crate::agent::{self, AgentEvent, AgentKind, AskKind, Autonomy, Reply, RunHandle, RunRequest, fmt_ms, fmt_secs};
use crate::store::{self, Msg, Project, SortOrder, Store, ThemePref};
use crate::theme::{self, Palette};
use crate::watchdog::Watch;
use crate::workspace::{self, Change, Entry, TermRun};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Id, Key, Layout, Margin, RichText, Sense, Stroke, TextEdit, Ui, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod providers;
mod swarm;
mod swarm_panel;

use swarm::{SWARM_COMMAND, SWARM_POLL};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WsTab {
    Files,
    Changes,
    Terminal,
}

/// Abas do painel do projeto, na ordem em que aparecem.
const WS_TABS: [WsTab; 3] = [WsTab::Files, WsTab::Changes, WsTab::Terminal];

enum Dialog {
    NewProject { name: String, path: String, agent: AgentKind, autonomy: Autonomy, error: String },
    EditProject { id: u64, name: String, path: String, agent: AgentKind, model: String, autonomy: Autonomy, error: String },
    RenameSession { id: u64, title: String },
    RemoveProject { id: u64 },
    DeleteSession { id: u64 },
    /// Tirar um agente do swarm; `lose` diz o que se perde.
    RemoveAgent { swarm: String, name: String, lose: String },
    Settings,
    /// Paleta rápida de ações, sessões e configurações (⌘ P).
    CommandPalette { query: String, focus: bool },
    /// Fechar o app com comandos em segundo plano rodando (eles param junto).
    CloseApp { jobs: usize },
}

/// Sessão do Slim que precisa de recuperação para continuar (ver `App::recover_card`).
struct Recover {
    kind: crate::slim::Recovery,
    /// A mensagem que não foi, para mandar de novo depois (um comando a pessoa repete).
    resend: Option<String>,
    /// "Recuperar" clicado com trabalho pendente: falta confirmar o abandono.
    confirm: bool,
    /// A recuperação rodando fora da tela.
    rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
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
    pub stall_notice: bool,
}

struct WsState {
    project: Option<u64>,
    tab: Option<WsTab>,
    open_dirs: HashSet<PathBuf>,
    /// Pastas já lidas; compartilhadas para o desenho de cada quadro não copiar a lista.
    dir_cache: HashMap<PathBuf, std::sync::Arc<[Entry]>>,
    file: Option<PathBuf>,
    /// Linhas do arquivo aberto, ou o aviso de que não há o que mostrar (binário, sem acesso).
    file_lines: Result<Vec<String>, String>,
    /// "120 linhas, 4,2 KB".
    file_meta: String,
    changes: Option<Vec<Change>>,
    /// Estado do git por caminho absoluto (para a árvore) e as pastas que têm algo mudado.
    changed: HashMap<PathBuf, String>,
    changed_dirs: HashSet<PathBuf>,
    changes_at: Option<Instant>,
    /// Já chegou alguma resposta do git para este projeto (antes disso a aba mostra "lendo").
    changes_loaded: bool,
    /// Consulta ao git em andamento, fora da tela.
    changes_rx: Option<std::sync::mpsc::Receiver<Option<Vec<Change>>>>,
    diff_file: Option<String>,
    /// O diff lido, ou o texto do git quando não há trecho para mostrar.
    diff: Result<workspace::Diff, String>,
    /// Diff sendo lido (e interpretado) fora da tela: (arquivo, diff ou o texto do git).
    diff_rx: Option<std::sync::mpsc::Receiver<(String, Result<workspace::Diff, String>)>>,
    term_input: String,
    term_log: Vec<TermEntry>,
    term_run: Option<(String, TermRun, Instant)>,
    /// Posição no histórico de comandos (0 = o último), enquanto ↑ ↓ andam por ele.
    term_hist: Option<usize>,
    /// Filtro rápido na árvore de arquivos.
    files_filter: String,
    /// Filtro rápido na lista de mudanças.
    changes_filter: String,
    /// Todos os caminhos do projeto (para busca rápida por nome/caminho), lidos fora da tela.
    all_files: Option<Vec<String>>,
    all_files_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    /// Prévia de imagem (PNG) quando o arquivo selecionado é imagem.
    file_image: Option<(egui::TextureHandle, [usize; 2])>,
    /// Fração da largura ocupada pela lista no painel dividido (padrão 0,36).
    split_frac: f32,
    /// Quebrar linhas longas na prévia de arquivo e no diff.
    code_wrap: bool,
    /// Pedir foco no campo do terminal ao abrir a aba.
    focus_term: bool,
}

impl Default for WsState {
    fn default() -> Self {
        WsState {
            project: None,
            tab: None,
            open_dirs: HashSet::new(),
            dir_cache: HashMap::new(),
            file: None,
            file_lines: Ok(Vec::new()),
            file_meta: String::new(),
            changes: None,
            changed: HashMap::new(),
            changed_dirs: HashSet::new(),
            changes_at: None,
            changes_loaded: false,
            changes_rx: None,
            diff_file: None,
            diff: Ok(workspace::Diff::default()),
            diff_rx: None,
            term_input: String::new(),
            term_log: Vec::new(),
            term_run: None,
            term_hist: None,
            files_filter: String::new(),
            changes_filter: String::new(),
            all_files: None,
            all_files_rx: None,
            file_image: None,
            split_frac: 0.36,
            code_wrap: false,
            focus_term: false,
        }
    }
}

/// Um comando já rodado no terminal do painel.
struct TermEntry {
    cmd: String,
    out: String,
    /// Código de saída; None quando o comando nem chegou a rodar.
    code: Option<i32>,
    ms: u64,
}

pub struct App {
    pub store: Store,
    state_path: Option<PathBuf>,
    dirty: bool,
    last_save: Instant,
    /// Quem grava o arquivo fora da tela (criado no primeiro salvamento).
    saver: Option<Saver>,
    pub composer: String,
    /// Projeto escolhido na tela "nova sessão" (sem sessão aberta).
    pub draft_project: Option<u64>,
    search: String,
    dialog: Option<Dialog>,
    pub runs: HashMap<u64, RunHandle>,
    /// Execuções que já concluíram (a tela já liberou a sessão) e só falta o processo sair; com a
    /// hora da conclusão até o app pedir o fim de quem demora (depois, `None`).
    pub closing: HashMap<u64, (RunHandle, Option<Instant>)>,
    /// Mensagem já na conversa esperando o agente anterior sair para começar.
    waiting: HashMap<u64, String>,
    /// Pedido do agente esperando a pessoa (permissão, pergunta), por sessão.
    asks: HashMap<u64, PendingAsk>,
    /// Permissões dadas com "Sempre nesta conversa": (sessão, o pedido exato).
    always: HashSet<(u64, String)>,
    /// Busca dentro da conversa aberta (⌘F).
    find: Option<Find>,
    /// Plano fixo acima do campo aberto (a lista inteira) ou só a linha da tarefa atual.
    plan_open: bool,
    /// "Testar" da aba Agentes: o resultado do `--version` de cada agente (roda numa thread).
    /// O que se tira da entrada de cada passo (lida uma vez, não a cada quadro), por (sessão, índice).
    tool_facts: HashMap<(u64, usize), std::sync::Arc<ToolFacts>>,
    /// Busca da sidebar já feita: o texto buscado e, por sessão, o que ela era na hora e se bateu.
    /// Por sessão: onde ela bate com a busca (ver `store::session_match`).
    search_memo: (String, HashMap<u64, (SearchStamp, SearchMatch)>),
    /// Filtro da busca da sidebar ("Rodando", "Não lidas", "Deste projeto").
    search_filter: Option<SearchFilter>,
    ws: WsState,
    toasts: Vec<Toast>,
    palette: Palette,
    pub drawn: Drawn,
    show_archived: bool,
    search_open: bool,
    search_focus: bool,
    /// Mensagens escritas enquanto o agente trabalhava, na ordem; vão quando ele terminar, uma
    /// por vez. Textos comuns seguidos viram um item só; um comando (`/…`, `!…`) é sempre um
    /// item próprio (nunca se junta a outro texto). Nenhuma lista fica vazia no mapa.
    queued: HashMap<u64, Vec<String>>,
    /// Sessões que a pessoa parou: a fila delas espera ela mandar (como a fila pausada do terminal).
    queue_held: HashSet<u64>,
    /// Sessões do Slim que precisam de recuperação para continuar (ver `recover_card`).
    recover: HashMap<u64, Recover>,
    /// Fechar a janela com comandos em segundo plano rodando já foi confirmado.
    close_confirmed: bool,
    /// O que o agente faz agora ("Conectando ao provedor"), por sessão: passa, não é salvo.
    activity: HashMap<u64, String>,
    /// As últimas linhas do comando que roda agora (o progresso do Slim), por sessão: passa, não é salvo.
    live_tail: HashMap<u64, Vec<String>>,
    /// Conversa aberta e onde começam as mensagens que a pessoa ainda não tinha visto nela.
    new_from: Option<(u64, Option<usize>)>,
    /// Conexão com o provedor pausada esperando "Tentar de novo", com o motivo, por sessão.
    paused: HashMap<u64, String>,
    /// A primeira mensagem da fila leva anexo? (sessão, texto, resposta), para não ler o disco a
    /// cada quadro.
    head_attached: Option<(u64, String, bool)>,
    /// Skills do projeto para o menu "/": a pasta, quando foram lidas e a lista (nome, descrição).
    skills_index: Option<(PathBuf, Instant, std::sync::Arc<Vec<(String, String)>>)>,
    skills_rx: Option<std::sync::mpsc::Receiver<(PathBuf, Vec<(String, String)>)>>,
    /// Swarms abertos (por id) e onde ficam as pastas deles.
    swarms: HashMap<String, crate::swarm::engine::Engine>,
    swarm_root: PathBuf,
    /// Aviso do quadro para um agente que estava trabalhando; vai quando ele terminar (o mais
    /// novo substitui o anterior).
    swarm_rings: HashMap<u64, String>,
    /// Última vez que o app olhou os quadros (sem turno acabando, no máximo a cada `SWARM_POLL`).
    swarm_polled: Option<Instant>,
    /// Em quanto tempo o vigia do silêncio de algum swarm quer ser chamado de novo.
    swarm_quiet: Option<Duration>,
    /// A espera que o `background` pediu por último (ver `next_poll`).
    poll: Option<Duration>,
    /// O último salvamento falhou: a nova tentativa espera a próxima volta natural, sem acordar
    /// o app só para repetir o aviso.
    save_failed: bool,
    /// Sessões de swarm que você parou (o turno acaba sem reacordar o agente).
    swarm_halted: HashSet<u64>,
    /// Painel do swarm: aba, filtros, replay e o que já foi medido para desenhar.
    swarm_ui: swarm_panel::SwarmUi,
    auto_open: HashSet<(u64, usize)>,
    /// Blocos que já recolheram sozinhos (uma vez só: depois, quem manda é a pessoa).
    auto_closed: HashSet<(u64, usize)>,
    settings_tab: SettingsTab,
    user_name: String,
    user_initials: String,
    /// Vigia de cada agente em execução (regras do vigia nativo do original, ver watchdog.rs).
    watch: HashMap<u64, Watch>,
    clock0: Instant,
    /// Transição de página: qual tela está aberta e desde quando (tempo do egui, em s).
    view_key: Option<Option<u64>>,
    /// Texto e anexos que ficaram no campo de cada sessão (`None`: tela de nova sessão) ao sair dela.
    drafts: HashMap<Option<u64>, (String, Vec<String>)>,
    view_since: f64,
    /// O painel ao lado da conversa mostra o swarm (senão, o projeto), e desde quando (tempo do
    /// egui): a troca esmaece a entrada.
    panel_swarm: bool,
    panel_since: f64,
    /// Entrada do diálogo aberto (tempo do egui), para a animação de surgimento.
    dialog_since: Option<f64>,
    /// O diálogo que acabou de fechar e desde quando, enquanto ele some.
    dialog_exit: Option<(Dialog, f64)>,
    /// Janela de escolher pasta aberta: o resultado chega por aqui, sem travar a interface.
    folder_pick: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    /// Painel de anexar aberto: o projeto e onde chegam os arquivos escolhidos.
    attach_pick: Option<(u64, std::sync::mpsc::Receiver<Option<Vec<PathBuf>>>)>,
    /// Menu de modelos: o que foi digitado na busca e o provedor aberto.
    model_query: String,
    pub(crate) model_open: Option<slim_tui::api::LoginProvider>,
    /// Aba das Configurações desenhada no último quadro e quando ela entrou (anima a troca).
    settings_shown: Option<(SettingsTab, f64)>,
    /// Tema de destino e, durante a troca, de onde a paleta veio e quando começou.
    palette_target: Option<Palette>,
    theme_fade: Option<(Palette, f64)>,
    /// Quando cada menu flutuante apareceu e de que ponto ele cresce (para a entrada animada).
    popup_seen: HashMap<Id, (f64, egui::Pos2)>,
    /// Zoom aplicado por último (para notar quando ⌘ + / ⌘ − o mudam).
    zoom_applied: f32,
    /// Um agente terminou: pedir atenção no próximo quadro, se a janela estiver em segundo plano.
    attention: bool,
    /// Avisos para a notificação do sistema (título da sessão, o que houve), mostrados só com a
    /// janela fora de foco.
    notices: Vec<(String, String)>,
    toast_layers: Vec<Id>,
    /// Sessões saindo da lista ao arquivar: a linha encolhe e só então vira arquivada.
    archiving: HashMap<u64, f64>,
    /// Login do Slim: provedores conectados, o que está em uso e os modelos (ver accounts.rs).
    accounts: crate::accounts::Accounts,
    /// Logos dos provedores, carregados na primeira vez em que aparecem.
    logos: HashMap<&'static str, providers::Logo>,
    /// "Desconectar" clicado: qual provedor espera a confirmação, e desde quando.
    ask_disconnect: Option<(slim_tui::api::LoginProvider, Instant)>,
    /// O campo da chave de API acabou de abrir e deve receber o cursor.
    focus_key: bool,
    /// Arquivos anexados à próxima mensagem (caminho relativo ao projeto, ou absoluto se fora dele).
    attachments: Vec<String>,
    /// Retângulo do campo de mensagem no último quadro: os menus dos chips se alinham a ele.
    composer_rect: Option<egui::Rect>,
    /// ⇧Tab no campo de mensagem (interceptado antes do egui mover o foco): troca o modo.
    pub cycle_mode: bool,
    /// Menu de modelos: cursor do teclado, a busca do quadro anterior e o grupo "Conectar outro provedor" aberto.
    model_nav: ListNav,
    model_query_seen: String,
    model_more: bool,
    /// Menu do campo de mensagem ("/" e "@"): o destaque do teclado, o texto em que ele foi
    /// fechado com Esc (fica fechado até o texto mudar), a busca da lista à vista e onde ele está.
    cmd_nav: ListNav,
    cmd_hidden: Option<String>,
    cmd_seen: String,
    cmd_menu_rect: Option<egui::Rect>,
    /// Arquivos do projeto para o "@" (pasta, quando foram lidos, caminhos) e a leitura em andamento.
    files_index: Option<(PathBuf, Instant, std::sync::Arc<Vec<String>>)>,
    files_rx: Option<std::sync::mpsc::Receiver<(PathBuf, Vec<String>)>>,
    /// A última busca do "@" (lista, busca, resultado), para não refiltrar a cada quadro.
    mention_hits: (usize, String, Vec<String>),
    /// Branch do git do projeto da tela nova (pasta, quando foi lido, nome).
    branch: Option<(PathBuf, Instant, Option<String>)>,
    /// Projeto sendo arrastado na sidebar para reordenar.
    drag_project: Option<u64>,
    /// Navegação por teclado na paleta rápida (⌘ P).
    palette_nav: ListNav,
    /// Miniaturas dos anexos na barra de mensagem (limpas quando o anexo sai).
    attach_thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// Blocos de Markdown já analisados, para não re-analisar mensagens paradas a cada quadro.
    md_cache: HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
    /// Altura medida de mensagens finalizadas do agente, por `(sessão, índice)`: `(comprimento, hash, largura, altura)`.
    msg_heights: HashMap<(u64, usize), (usize, u64, f32, f32)>,
    /// Barra de comandos em segundo plano aberta ou recolhida por sessão (`None` = aberta só se há comandos rodando).
    jobs_open: HashMap<u64, bool>,
}

/// O que uma sessão era quando a busca a leu (ver `App::search_hits`).
#[derive(PartialEq)]
struct SearchStamp {
    messages: usize,
    updated_ms: u64,
    title: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Providers,
    Projects,
    About,
}

/// Nome da pessoa no computador (macOS: nome completo da conta).
fn user_name() -> String {
    let full = std::process::Command::new("id").arg("-F").output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    full.filter(|s| !s.is_empty())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "Você".into())
}

impl App {
    pub fn new(store: Store, state_path: Option<PathBuf>, notice: Option<String>) -> Self {
        let mut a = App {
            store,
            state_path,
            dirty: false,
            last_save: Instant::now(),
            saver: None,
            composer: String::new(),
            draft_project: None,
            search: String::new(),
            dialog: None,
            runs: HashMap::new(),
            closing: HashMap::new(),
            waiting: HashMap::new(),
            asks: HashMap::new(),
            always: HashSet::new(),
            find: None,
            plan_open: false,
            tool_facts: HashMap::new(),
            search_memo: (String::new(), HashMap::new()),
            search_filter: None,
            ws: WsState::default(),
            toasts: Vec::new(),
            palette: theme::LIGHT,
            drawn: Drawn::default(),
            show_archived: false,
            search_open: false,
            search_focus: false,
            queued: HashMap::new(),
            queue_held: HashSet::new(),
            recover: HashMap::new(),
            close_confirmed: false,
            activity: HashMap::new(),
            live_tail: HashMap::new(),
            new_from: None,
            paused: HashMap::new(),
            head_attached: None,
            skills_index: None,
            skills_rx: None,
            swarms: HashMap::new(),
            swarm_root: crate::swarm::engine::root(),
            swarm_rings: HashMap::new(),
            swarm_polled: None,
            swarm_quiet: None,
            poll: None,
            save_failed: false,
            swarm_halted: HashSet::new(),
            swarm_ui: swarm_panel::SwarmUi::default(),
            auto_open: HashSet::new(),
            auto_closed: HashSet::new(),
            settings_tab: SettingsTab::General,
            user_name: user_name(),
            user_initials: String::new(),
            watch: HashMap::new(),
            clock0: Instant::now(),
            view_key: None,
            drafts: HashMap::new(),
            view_since: 0.0,
            panel_swarm: false,
            panel_since: 0.0,
            dialog_since: None,
            dialog_exit: None,
            folder_pick: None,
            attach_pick: None,
            model_query: String::new(),
            model_open: None,
            settings_shown: None,
            palette_target: None,
            theme_fade: None,
            popup_seen: HashMap::new(),
            zoom_applied: 0.0,
            attention: false,
            notices: Vec::new(),
            toast_layers: Vec::new(),
            archiving: HashMap::new(),
            // Nos testes nada toca o login de verdade nem inicia o motor.
            accounts: crate::accounts::Accounts::new(cfg!(test)),
            logos: HashMap::new(),
            ask_disconnect: None,
            focus_key: false,
            attachments: Vec::new(),
            composer_rect: None,
            cycle_mode: false,
            model_nav: ListNav::default(),
            model_query_seen: String::new(),
            model_more: false,
            cmd_nav: ListNav::default(),
            cmd_hidden: None,
            cmd_seen: String::new(),
            cmd_menu_rect: None,
            files_index: None,
            files_rx: None,
            mention_hits: (0, String::new(), Vec::new()),
            branch: None,
            drag_project: None,
            palette_nav: ListNav::default(),
            attach_thumbs: HashMap::new(),
            md_cache: HashMap::new(),
            msg_heights: HashMap::new(),
            jobs_open: HashMap::new(),
        };
        a.user_initials = initials(&a.user_name);
        if let Some(n) = notice {
            a.toast(n);
        }
        a.load_swarms();
        a.restore_queues();
        a
    }

    /// Ao abrir: as filas guardadas voltam pausadas, com um aviso na conversa (como a fila que o
    /// Slim recupera no terminal). A pessoa confere e manda pela própria fila.
    fn restore_queues(&mut self) {
        let saved: Vec<(u64, Vec<String>)> = self.store.sessions.iter().filter(|s| !s.queued.is_empty()).map(|s| (s.id, s.queued.clone())).collect();
        for (sid, items) in saved {
            let n = items.len();
            self.queued.insert(sid, items);
            self.queue_held.insert(sid);
            let what = if n == 1 { "1 mensagem".to_string() } else { format!("{n} mensagens") };
            self.push_status(sid, format!("A fila desta conversa voltou pausada ({what}): não chegou ao agente antes de o app fechar. Confira e toque em Enviar na fila para seguir."), false);
        }
    }

    /// Guarda com cada conversa a fila dela (a mensagem que espera o agente anterior sair vem
    /// primeiro), para ela voltar se o app fechar ou cair. Só marca para salvar o que mudou.
    fn sync_saved_queues(&mut self) {
        let mut changed = false;
        for s in self.store.sessions.iter_mut() {
            let want = self.waiting.get(&s.id).into_iter().chain(self.queued.get(&s.id).into_iter().flatten());
            if !s.queued.iter().eq(want.clone()) {
                s.queued = want.cloned().collect();
                changed = true;
            }
        }
        if changed {
            self.mark_dirty();
        }
    }

    /// Aviso rápido de informação; confirmações e falhas dizem o ícone em `toast_with`.
    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast_with(msg, ToastIcon::Info, None);
    }

    pub(crate) fn toast_with(&mut self, msg: impl Into<String>, icon: ToastIcon, action: Option<(&'static str, ToastAction)>) {
        self.toasts.push(Toast { msg: msg.into(), born: Instant::now(), paused: Duration::ZERO, icon, action });
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Salva já, nesta thread (ao fechar o app). Antes espera quem grava por fora terminar,
    /// para os dois nunca escreverem o mesmo arquivo ao mesmo tempo.
    pub fn save_now(&mut self) {
        self.sync_saved_queues();
        if let Some(saver) = self.saver.take()
            && let Some(Err(e)) = saver.finish()
        {
            eprintln!("slim-desktop: não consegui salvar: {e}");
        }
        if let Some(p) = self.state_path.clone() {
            match store::save(&p, &self.store) {
                Ok(()) => self.dirty = false,
                Err(e) => self.toast_with(format!("Não consegui salvar: {e}"), ToastIcon::Error, None),
            }
        } else {
            self.dirty = false;
        }
        self.last_save = Instant::now();
    }

    /// Salva sem segurar a tela: tira um retrato rápido e serializa + grava em outra thread.
    fn save_soon(&mut self) {
        self.last_save = Instant::now();
        let Some(path) = self.state_path.clone() else {
            self.dirty = false;
            return;
        };
        let snapshot = self.store.clone();
        // Sem a thread (não abriu ou caiu), serializa e grava aqui mesmo.
        if let Err(snapshot) = self.saver.get_or_insert_with(|| Saver::start(path.clone())).write_store(snapshot)
            && let Err(e) = store::save(&path, &snapshot)
        {
            self.save_failed = true;
            self.toast_with(format!("Não consegui salvar: {e}"), ToastIcon::Error, None);
            return;
        }
        self.dirty = false;
        self.save_failed = false;
    }

    /// Erro de uma gravação feita por fora: avisa e tenta de novo no próximo salvamento.
    fn check_saved(&mut self) {
        let failed = self.saver.as_ref().and_then(|s| s.failed());
        if let Some(e) = failed {
            self.dirty = true;
            self.save_failed = true;
            self.toast_with(format!("Não consegui salvar: {e}"), ToastIcon::Error, None);
        }
    }

    pub fn selected_project_id(&self) -> Option<u64> {
        self.store
            .selected_session
            .and_then(|s| self.store.session(s))
            .map(|s| s.project_id)
            .or(self.draft_project)
            .or_else(|| self.store.projects.first().map(|p| p.id))
    }

    pub fn select_session(&mut self, id: u64) {
        self.store.selected_session = Some(id);
        if let Some(s) = self.store.session_mut(id) {
            s.unread = false;
            let pid = s.project_id;
            self.draft_project = Some(pid);
        }
        self.mark_dirty();
    }

    pub fn new_session_in(&mut self, project_id: u64) {
        // Abre a tela de nova sessão; a sessão só nasce quando a primeira mensagem é enviada.
        self.store.selected_session = None;
        self.draft_project = Some(project_id);
        self.composer.clear();
    }

    pub fn create_project(&mut self, name: &str, path: PathBuf, agent: AgentKind, autonomy: Autonomy) -> u64 {
        let id = self.store.add_project(name, path, agent, autonomy);
        self.new_session_in(id);
        self.mark_dirty();
        id
    }

    // ---------- harness ----------

    /// Envia o texto do campo de mensagem para a sessão aberta (ou cria uma nova).
    pub fn submit_composer(&mut self) {
        let text = self.message_text();
        if text.is_empty() {
            return;
        }
        let sid = match self.store.selected_session {
            Some(s) if self.store.session(s).is_some() => s,
            _ => {
                let Some(pid) = self.selected_project_id() else {
                    self.toast("Adicione um projeto antes de conversar.");
                    return;
                };
                let s = self.store.add_session(pid);
                self.store.selected_session = Some(s);
                s
            }
        };
        if self.busy(sid) {
            self.toast("O agente ainda está trabalhando nesta sessão.");
            return;
        }
        self.composer.clear();
        self.attachments.clear();
        // A pessoa voltou a mandar: a fila que esperava por ela segue depois desta mensagem.
        self.queue_held.remove(&sid);
        self.send(sid, text);
    }

    /// Ao trocar de sessão, o que estava no campo fica guardado com a sessão de onde se saiu e
    /// volta o rascunho da que abriu (assim nada vai para a conversa errada).
    fn swap_draft(&mut self, from: Option<Option<u64>>, to: Option<u64>) {
        if let Some(from) = from {
            let draft = (std::mem::take(&mut self.composer), std::mem::take(&mut self.attachments));
            if draft.0.trim().is_empty() && draft.1.is_empty() {
                self.drafts.remove(&from);
            } else {
                self.drafts.insert(from, draft);
            }
        }
        if let Some((text, files)) = self.drafts.remove(&to) {
            self.composer = text;
            self.attachments = files;
        }
    }

    /// O que vai para o agente: os anexos como `@caminho` na frente e o texto do campo.
    fn message_text(&self) -> String {
        let mut out = String::new();
        for a in &self.attachments {
            out.push('@');
            out.push_str(a);
            out.push(' ');
        }
        out.push_str(self.composer.trim());
        out.trim().to_string()
    }

    /// Anexa arquivos à próxima mensagem; o caminho fica relativo à pasta do projeto quando dá.
    fn attach_paths(&mut self, pid: u64, files: impl IntoIterator<Item = PathBuf>) {
        let Some(root) = self.store.project(pid).map(|p| p.path.clone()) else { return };
        for f in files {
            let shown = f.strip_prefix(&root).map(|r| r.display().to_string()).unwrap_or_else(|_| f.display().to_string());
            if !shown.is_empty() && !self.attachments.contains(&shown) {
                self.attachments.push(shown);
            }
        }
    }

    /// ⇧Tab no campo de mensagem: o próximo modo que o agente do projeto distingue.
    fn cycle_autonomy(&mut self, pid: u64) {
        let Some(pr) = self.store.project_mut(pid) else { return };
        let choices = pr.agent.autonomy_choices();
        let now = pr.autonomy.shown_for(pr.agent);
        let at = choices.iter().position(|a| *a == now).unwrap_or(0);
        pr.autonomy = choices[(at + 1) % choices.len()];
        self.mark_dirty();
        self.sync_engine_modes(pid);
    }

    /// `/mode auto|read-only|plan|code`, como no terminal: troca o modo do projeto (o mesmo do
    /// seletor do campo e do ⇧Tab). Sem modo, ou com um que não existe, diz o uso.
    fn mode_command(&mut self, sid: u64, text: String) {
        let Some(pid) = self.store.session(sid).map(|s| s.project_id) else { return };
        let kind = self.store.project(pid).map_or(AgentKind::Slim, |pr| pr.agent);
        let arg = text.split_whitespace().nth(1).unwrap_or("");
        match mode_arg(arg).filter(|a| kind.autonomy_choices().contains(a)) {
            Some(a) => {
                if let Some(pr) = self.store.project_mut(pid) {
                    pr.autonomy = a;
                }
                self.mark_dirty();
                self.sync_engine_modes(pid);
                self.toast(&format!("Modo: {}", a.short()));
            }
            None => {
                self.push_command(sid, text);
                self.push_status(sid, "Uso: /mode auto|read-only|plan|code".into(), false);
            }
        }
    }

    /// O modo do Slim desta conversa agora: a autonomia dela (ou a do projeto); agente de swarm
    /// fica no automático (ver `slim::engine_mode`).
    fn session_mode(&self, sid: u64) -> slim_core::OperatingMode {
        let s = self.store.session(sid);
        let autonomy = s.and_then(|s| Some(s.autonomy_override.unwrap_or(self.store.project(s.project_id)?.autonomy))).unwrap_or(Autonomy::ReadOnly);
        crate::slim::engine_mode(autonomy, s.is_some_and(|s| s.swarm.is_some()))
    }

    /// O modo do projeto mudou: os motores parados das conversas dele trocam já, como o `/mode`
    /// do terminal (um job que acordar o agente roda no modo novo; os ocupados trocam ao parar).
    fn sync_engine_modes(&self, pid: u64) {
        let Some(pr) = self.store.project(pid) else { return };
        if pr.agent != AgentKind::Slim {
            return;
        }
        for s in self.store.sessions.iter().filter(|s| s.project_id == pid) {
            if let Some((id, cwd)) = self.slim_session(s.id) {
                crate::slim::set_mode(&cwd, &id, self.session_mode(s.id));
            }
        }
    }

    /// Comandos em segundo plano rodando no motor desta conversa.
    fn session_jobs(&self, sid: u64) -> usize {
        self.slim_session(sid).map_or(0, |(id, cwd)| crate::slim::jobs(&cwd, &id).len())
    }

    /// Fechar a janela com comandos em segundo plano rodando: pergunta antes, porque eles param
    /// junto (no terminal o Slim também pede confirmação para sair com jobs).
    pub fn guard_close(&mut self, ctx: &egui::Context) {
        if self.close_confirmed || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let jobs = crate::slim::running_jobs();
        if jobs == 0 {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.dialog = Some(Dialog::CloseApp { jobs });
        ctx.request_repaint();
    }

    /// O agente trabalha nesta sessão, ou a próxima mensagem já espera o anterior sair.
    fn busy(&self, sid: u64) -> bool {
        self.runs.contains_key(&sid) || self.waiting.contains_key(&sid)
    }

    /// Resumo, arquivos, linhas e tarefas de um passo, lidos da entrada uma vez só. As mensagens
    /// só crescem no fim e a entrada de um passo não muda; o tamanho confere que é o mesmo passo.
    fn facts(&mut self, sid: u64, idx: usize, name: &str, input: &str) -> std::sync::Arc<ToolFacts> {
        if let Some(f) = self.tool_facts.get(&(sid, idx))
            && f.key == (name.len(), input.len())
        {
            return f.clone();
        }
        if self.tool_facts.len() > TOOL_FACTS_MAX {
            self.tool_facts.clear();
        }
        let f = std::sync::Arc::new(ToolFacts::read(name, input));
        self.tool_facts.insert((sid, idx), f.clone());
        f
    }

    pub fn send(&mut self, sid: u64, text: String) {
        if let Some(instructions) = compact_args(&text) {
            let instructions = instructions.to_string();
            self.compact(sid, text, instructions);
            return;
        }
        if let Some((background, command)) = bang_command(&text) {
            let command = command.to_string();
            self.bang(sid, text, background, command);
            return;
        }
        if let Some(name) = native_slash(&text) {
            let name = name.to_string();
            self.native_command(sid, text, &name);
            return;
        }
        let model = self.turn_model(sid);
        let Some(s) = self.store.session_mut(sid) else { return };
        if s.messages.is_empty() && s.swarm.is_none() {
            s.title = store::title_from(text.strip_prefix(SWARM_COMMAND).unwrap_or(&text).trim());
        }
        s.messages.push(Msg::User { text: text.clone(), at_ms: store::now_ms(), model });
        s.updated_ms = store::now_ms();
        self.store.settings.sent_count = self.store.settings.sent_count.saturating_add(1);
        self.mark_dirty();
        // `/swarm`: esta sessão vira o coordenador; nos agentes, a sua mensagem os acorda.
        let Some(prompt) = self.swarm_on_send(sid, &text) else { return };
        self.start_run(sid, prompt);
    }

    /// Um comando da pessoa entra na conversa como as mensagens (sem contar como mensagem enviada).
    fn push_command(&mut self, sid: u64, text: String) {
        let model = self.turn_model(sid);
        let Some(s) = self.store.session_mut(sid) else { return };
        s.messages.push(Msg::User { text, at_ms: store::now_ms(), model });
        s.updated_ms = store::now_ms();
        self.mark_dirty();
    }

    /// A sessão do Slim desta conversa e a pasta onde ela roda, se o Slim já abriu uma.
    fn slim_session(&self, sid: u64) -> Option<(String, PathBuf)> {
        let s = self.store.session(sid)?;
        let project = self.store.project(s.project_id)?;
        if project.agent != AgentKind::Slim || s.agent_session_kind != Some(AgentKind::Slim) {
            return None;
        }
        Some((s.agent_session.clone()?, self.run_cwd(s)?))
    }

    /// `/compact`: o motor da conversa resume o que ela tem até aqui (sem motor aberto, o Slim
    /// abre um que retoma a sessão). Conversa que ainda não tem sessão do Slim: avisa.
    fn compact(&mut self, sid: u64, text: String, instructions: String) {
        self.push_command(sid, text);
        if self.slim_session(sid).is_none() {
            self.push_status(sid, "O Slim ainda não abriu uma sessão nesta conversa: mande uma mensagem e use o /compact depois.".into(), false);
            return;
        }
        let Some(req) = self.run_request(sid, String::new()) else { return };
        self.runs.insert(sid, crate::slim::compact(req, instructions));
        self.watch.insert(sid, Watch::new(self.now_s()));
    }

    /// `!comando` (roda no shell do projeto e a saída vai para o agente com a mensagem seguinte) e
    /// `!& comando` (fica rodando em segundo plano), como no terminal: só no Acesso total e no
    /// Código (os modos do Slim que alteram o projeto).
    fn bang(&mut self, sid: u64, text: String, background: bool, command: String) {
        self.push_command(sid, text);
        let usage = if background { "Use !& COMANDO." } else { "Use !COMANDO." };
        let autonomy = self.store.session(sid).and_then(|s| {
            let pr = self.store.project(s.project_id)?;
            Some(s.autonomy_override.unwrap_or(pr.autonomy).shown_for(pr.agent))
        });
        let refusal = if command.is_empty() {
            Some(usage.to_string())
        } else if !matches!(autonomy, Some(Autonomy::Full | Autonomy::Code)) {
            Some(format!("Comandos com {} rodam só nos modos Acesso total e Código.", if background { "!&" } else { "!" }))
        } else {
            None
        };
        if let Some(why) = refusal {
            self.push_status(sid, why, true);
            return;
        }
        if self.slim_session(sid).is_none() {
            self.push_status(sid, "O Slim ainda não abriu uma sessão nesta conversa: mande uma mensagem antes de usar o !.".into(), true);
            return;
        }
        let Some(req) = self.run_request(sid, String::new()) else { return };
        if background {
            // No motor da conversa (sem motor aberto, o Slim abre um que retoma a sessão); a
            // resposta ("job_1 iniciado") chega como aviso na conversa.
            crate::slim::background_shell(req, command);
            return;
        }
        self.runs.insert(sid, crate::slim::user_shell(req, command));
        self.watch.insert(sid, Watch::new(self.now_s()));
    }

    /// Comando do próprio Slim ("/mcp", "/jobs", "/model"…): não vai para o agente (no terminal
    /// também não). O desktop atende os que tem e aponta onde ficam os outros.
    fn native_command(&mut self, sid: u64, text: String, name: &str) {
        match name {
            "mcp" => {
                self.push_command(sid, text.clone());
                if self.slim_session(sid).is_none() {
                    self.push_status(sid, "O Slim ainda não abriu uma sessão nesta conversa: mande uma mensagem e use o /mcp depois.".into(), false);
                    return;
                }
                if let Err(usage) = crate::slim::mcp_command(&text) {
                    self.push_status(sid, usage, false);
                    return;
                }
                let Some(req) = self.run_request(sid, String::new()) else { return };
                // No motor da conversa (sem motor aberto, o Slim abre um que retoma a sessão); a
                // resposta (a lista, o login, a confiança) chega como aviso na conversa.
                if let Err(usage) = crate::slim::mcp(req, &text) {
                    self.push_status(sid, usage, false);
                }
            }
            "jobs" => {
                self.push_command(sid, text);
                let (jobs, done) = self.slim_session(sid).map(|(id, cwd)| (crate::slim::jobs(&cwd, &id), crate::slim::finished_jobs(&cwd, &id))).unwrap_or_default();
                self.push_status(sid, jobs_list(&jobs, &done), false);
            }
            "new" => {
                if let Some(pid) = self.store.session(sid).map(|s| s.project_id) {
                    self.new_session_in(pid);
                }
            }
            "retry" => {
                // Com a conexão pausada, o mesmo que "Tentar de novo".
                if self.paused.contains_key(&sid) && self.runs.get(&sid).is_some_and(|h| h.retry()) {
                    self.paused.remove(&sid);
                } else {
                    self.toast("Não há conexão pausada para tentar de novo agora.");
                }
            }
            "model" | "models" => self.toast("Troque o modelo e o esforço no seletor do campo de mensagem."),
            "mode" => self.mode_command(sid, text),
            "login" | "logout" => self.toast("Conecte e desconecte provedores em Configurações → Provedores."),
            "image" => self.toast("Cole a imagem no campo ou anexe pelo clipe: ela vai junto da próxima mensagem."),
            _ => self.toast(format!("O /{name} é um comando do Slim no terminal e ainda não existe no Slim Desktop.")),
        }
    }

    /// Mensagem do quadro para um agente (não é sua: não conta como mensagem enviada).
    fn send_from_swarm(&mut self, sid: u64, text: String) {
        let model = self.turn_model(sid);
        let Some(s) = self.store.session_mut(sid) else { return };
        s.messages.push(Msg::User { text: text.clone(), at_ms: store::now_ms(), model });
        s.updated_ms = store::now_ms();
        self.mark_dirty();
        self.start_run(sid, text);
    }

    /// Começa o agente para a mensagem que já está na conversa.
    fn start_run(&mut self, sid: u64, text: String) {
        let Some(req) = self.run_request(sid, text) else { return };
        if self.closing.contains_key(&sid) {
            // O agente anterior já concluiu e só está saindo: começa assim que ele sair (ele
            // ainda pode estar fechando o arquivo da sessão que esta mensagem vai retomar).
            self.waiting.insert(sid, req.prompt);
            return;
        }
        let label = req.kind.label();
        match agent::spawn(req) {
            Ok(h) => {
                self.runs.insert(sid, h);
                self.watch.insert(sid, Watch::new(self.now_s()));
            }
            Err(e) => self.push_status(sid, format!("Não consegui iniciar o {label}: {e}"), true),
        }
    }

    /// O pedido ao agente para a conversa, com o modelo, o modo e a sessão dela. O Slim passa para
    /// o provedor do modelo do projeto, se preciso. `None`: não dá (o motivo já está na conversa).
    fn run_request(&mut self, sid: u64, text: String) -> Option<RunRequest> {
        let session = self.store.session(sid)?;
        let Some(project) = self.store.project(session.project_id).cloned() else { return None };
        let resume = match (session.agent_session.clone(), session.agent_session_kind) {
            (Some(id), Some(k)) if k == project.agent => Some(id),
            _ => None,
        };
        // O modelo do projeto é de um provedor: o Slim precisa estar nele, senão usaria o modelo
        // padrão de outro provedor sem avisar.
        let mut switched = None;
        if project.agent.is_native()
            && let Some(want) = crate::accounts::by_key(&project.provider)
        {
            self.accounts.ensure_status();
            if self.accounts.active != Some(want) {
                let name = crate::accounts::meta(want).name;
                if !self.accounts.is_connected(want) {
                    self.push_status(sid, format!("O modelo deste projeto é do provedor {name}, que não está conectado. Conecte-o em Configurações → Provedores ou escolha outro modelo."), true);
                    return None;
                }
                self.accounts.use_provider(want);
                if self.accounts.active != Some(want) {
                    let why = self.accounts.error.as_ref().filter(|(p, _)| *p == want).map(|(_, e)| e.clone()).unwrap_or_default();
                    self.push_status(sid, format!("Não consegui passar o Slim para o provedor {name}. {why}").trim().to_string(), true);
                    return None;
                }
                // A troca vale para o Slim todo (também no terminal): não acontece calada.
                switched = Some(name);
            }
        }
        // Agentes de um swarm podem ter modelo e autonomia próprios.
        let model = session.model_override.clone().unwrap_or_else(|| project.model.clone());
        let effort = self.run_effort(&project, &model);
        let autonomy = session.autonomy_override.unwrap_or(project.autonomy);
        let swarm = session.swarm.clone().and_then(|l| self.swarm_run(&l));
        let req = RunRequest {
            kind: project.agent,
            cwd: self.run_cwd(session).unwrap_or_else(|| project.path.clone()),
            prompt: text,
            resume,
            model,
            effort,
            autonomy,
            swarm,
            // Depois da troca acima: o motor da conversa é o deste provedor.
            provider: self.accounts.active.map(|p| crate::accounts::meta(p).store_key.to_string()).unwrap_or_default(),
            show_thinking: self.store.settings.show_thinking,
        };
        if let Some(name) = switched {
            self.toast(format!("O Slim passou a usar {name}, o provedor do modelo deste projeto (também no terminal)."));
        }
        Some(req)
    }

    /// Cartão de um pedido do agente no fim da conversa: permissão (Permitir, Sempre nesta
    /// conversa, Recusar), pergunta ou informação (opções e resposta escrita).
    fn ask_card(&mut self, ui: &mut Ui, sid: u64) {
        let t = ui.ctx().animate_bool_with_time(Id::unique(("pedido", sid)), self.asks.contains_key(&sid), MODAL_ANIM_S as f32);
        let Some(ask) = self.asks.get_mut(&sid) else { return };
        let p = self.palette;
        let mut chosen: Option<(Reply, &'static str)> = None;
        let mut always = false;
        let (title, icon) = match ask.kind {
            AskKind::Approval => ("O agente pede permissão", "alert"),
            AskKind::Question => ("O agente pergunta", "ⓘ"),
            AskKind::Input => ("O agente precisa de uma informação", "ⓘ"),
        };
        announce(ui, Id::unique(("aviso-pedido", sid)), &format!("{title}: {}", ask.text));
        let r = ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_card(ui, &p, |ui| {
                notice_head(ui, &p, icon, p.text2, title, None);
                notice_body(ui, |ui| {
                    // Permissão sem marcação costuma ser o próprio comando: vai toda em fonte fixa,
                    // para ler cada caractere. Com `código` no meio, só o código vai em fonte fixa.
                    if ask.kind == AskKind::Approval && !ask.text.contains('`') {
                        ui.add(egui::Label::new(RichText::new(&ask.text).font(FontId::monospace(theme::MONO)).color(p.ink)).wrap().selectable(true));
                    } else {
                        md_text(ui, &ask.text, &p, p.ink);
                    }
                    ui.add_space(8.0);
                    match ask.kind {
                        AskKind::Approval => {
                            ui.horizontal(|ui| {
                                if Btn::new("Permitir", Kind::Primary).show(ui, &p).clicked() {
                                    chosen = Some((Reply::Approve, "Você permitiu"));
                                }
                                if Btn::new("Sempre nesta conversa", Kind::Secondary).show(ui, &p).on_hover_text("Permite este mesmo pedido sem perguntar até fechar o app").clicked() {
                                    always = true;
                                    chosen = Some((Reply::Approve, "Você permitiu sempre nesta conversa"));
                                }
                                // Recusar não apaga nada: botão comum, sem o vermelho de perigo.
                                if Btn::new("Recusar", Kind::Secondary).show(ui, &p).clicked() {
                                    chosen = Some((Reply::Reject, "Você recusou"));
                                }
                            });
                        }
                        AskKind::Question | AskKind::Input => {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            for (i, o) in ask.options.iter().enumerate() {
                                let (label, about) = o.split_once('\n').unwrap_or((o.as_str(), ""));
                                if option_row(ui, &p, label, about.trim()).clicked() {
                                    chosen = Some((Reply::Choice(i, label.to_string()), "Você respondeu"));
                                }
                            }
                            ui.horizontal(|ui| {
                                let send = Btn::new("Responder", Kind::Primary).enabled(!ask.draft.trim().is_empty());
                                let w = send.width(ui, &p) + 8.0;
                                let hint = if ask.options.is_empty() { "Sua resposta" } else { "Ou escreva outra resposta" };
                                let field = ui.add(TextEdit::singleline(&mut ask.draft).desired_width(ui.available_width() - w).margin(FIELD_PAD).hint_text(hint));
                                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                                if (send.show(ui, &p).clicked() || enter) && !ask.draft.trim().is_empty() {
                                    chosen = Some((Reply::Text(ask.draft.trim().to_string()), "Você respondeu"));
                                }
                            });
                        }
                    }
                });
            })
        });
        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title));
        ui.add_space(8.0);
        if let Some((reply, verb)) = chosen
            && let Some(ask) = self.asks.remove(&sid)
        {
            if always {
                self.always.insert((sid, ask.text.clone()));
            }
            self.answer_ask(sid, ask, reply, verb);
        }
    }

    /// Conexão com o provedor pausada (as tentativas automáticas acabaram e o Slim espera, como o
    /// `/retry` do terminal): o motivo, "Tentar de novo" e "Parar". Some quando a execução anda.
    fn pause_card(&mut self, ui: &mut Ui, sid: u64) {
        let reason = self.paused.get(&sid).cloned();
        let t = ui.ctx().animate_bool_with_time(Id::unique(("pausa", sid)), reason.is_some(), MODAL_ANIM_S as f32);
        let Some(reason) = reason else { return };
        let p = self.palette;
        let title = "A conexão com o provedor está pausada";
        let why = if reason.is_empty() { "As tentativas automáticas acabaram.".to_string() } else { format!("As tentativas automáticas acabaram: {reason}") };
        announce(ui, Id::unique(("aviso-pausa", sid)), &format!("{title}. {why}"));
        let (mut retry, mut stop) = (false, false);
        let r = ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_card(ui, &p, |ui| {
                notice_head(ui, &p, "alert", p.warning, title, None);
                notice_body(ui, |ui| {
                    notice_detail(ui, &p, &why);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        retry = Btn::new("Tentar de novo", Kind::Primary).show(ui, &p).on_hover_text("O Slim tenta de novo, respeitando o intervalo que o provedor pediu").clicked();
                        stop = Btn::new("Parar", Kind::Secondary).show(ui, &p).clicked();
                    });
                });
            })
        });
        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title));
        ui.add_space(8.0);
        if retry {
            if self.runs.get(&sid).is_some_and(|h| h.retry()) {
                self.paused.remove(&sid);
            } else {
                self.toast("O agente já não está esperando.");
            }
        }
        if stop {
            self.paused.remove(&sid);
            self.stop(sid);
        }
    }

    /// A sessão do Slim desta conversa não retoma sem recuperação (o fim do arquivo ficou cortado,
    /// ou há trabalho que não terminou): o motivo e "Recuperar", que faz o `--recover` do terminal
    /// e manda de novo a mensagem que não foi. Trabalho pendente só é abandonado com confirmação.
    fn recover_card(&mut self, ui: &mut Ui, sid: u64) {
        let shown = self.recover.get(&sid).map(|r| (r.kind, r.confirm, r.rx.is_some()));
        let t = ui.ctx().animate_bool_with_time(Id::unique(("recuperar", sid)), shown.is_some(), MODAL_ANIM_S as f32);
        let Some((kind, confirm, working)) = shown else { return };
        let p = self.palette;
        let title = "A sessão do Slim desta conversa precisa ser recuperada";
        let why = match kind {
            crate::slim::Recovery::Repair => "O fim do arquivo da sessão ficou cortado (o app ou o Slim fecharam no meio de uma gravação). Recuperar tira o pedaço cortado e a conversa continua de onde parou.",
            crate::slim::Recovery::AbandonPending => "A sessão tem trabalho que não terminou (uma ferramenta ou um pedido ao provedor em andamento quando o Slim parou). Para continuar, esse trabalho é abandonado sem repetir: o que ele já fez fica como está e não é desfeito. Confira o projeto antes de pedir de novo.",
        };
        announce(ui, Id::unique(("aviso-recuperar", sid)), &format!("{title}. {why}"));
        let (mut go, mut abandon, mut later) = (false, false, false);
        let r = ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_card(ui, &p, |ui| {
                notice_head(ui, &p, "alert", p.warning, title, None);
                notice_body(ui, |ui| {
                    notice_detail(ui, &p, why);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if working {
                            ui.label(RichText::new("Recuperando…").size(theme::FS_SMALL).color(p.text3));
                        } else if confirm {
                            // Este sim perde trabalho: o vermelho fica só aqui.
                            abandon = Btn::new("Abandonar o trabalho pendente e recuperar", Kind::Danger).show(ui, &p).clicked();
                            later = Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked();
                        } else {
                            go = Btn::new("Recuperar", Kind::Primary).show(ui, &p).clicked();
                            later = Btn::new("Agora não", Kind::Secondary).show(ui, &p).clicked();
                        }
                    });
                });
            })
        });
        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title));
        ui.add_space(8.0);
        if later {
            self.recover.remove(&sid);
        }
        match (go, abandon, kind) {
            // Trabalho pendente: o primeiro clique só pede a confirmação.
            (true, _, crate::slim::Recovery::AbandonPending) => {
                if let Some(r) = self.recover.get_mut(&sid) {
                    r.confirm = true;
                }
            }
            (true, _, crate::slim::Recovery::Repair) => self.start_recovery(sid, false),
            (_, true, _) => self.start_recovery(sid, true),
            _ => {}
        }
    }

    /// Roda o `--recover` fora da tela (lê e grava o arquivo da sessão); o fim chega em
    /// `poll_recovery`.
    fn start_recovery(&mut self, sid: u64, abandon: bool) {
        let Some((id, cwd)) = self.slim_session(sid) else {
            self.recover.remove(&sid);
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("slim-desktop-recover".into()).spawn(move || {
            let _ = tx.send(crate::slim::recover_session(&cwd, &id, abandon));
            agent::wake();
        });
        match spawned {
            Ok(_) => {
                if let Some(r) = self.recover.get_mut(&sid) {
                    r.rx = Some(rx);
                }
            }
            Err(e) => self.push_status(sid, format!("Não consegui recuperar a sessão: {e}"), true),
        }
    }

    /// Recuperações que terminaram: a mensagem que não foi vai de novo.
    fn poll_recovery(&mut self) {
        let done: Vec<(u64, Result<(), String>)> = self
            .recover
            .iter()
            .filter_map(|(sid, r)| match r.rx.as_ref()?.try_recv() {
                Ok(res) => Some((*sid, res)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((*sid, Err("a recuperação parou sem responder".into()))),
            })
            .collect();
        for (sid, res) in done {
            let Some(r) = self.recover.remove(&sid) else { continue };
            match res {
                Ok(()) => match r.resend {
                    Some(text) if !self.busy(sid) => {
                        self.push_status(sid, "Sessão recuperada; a mensagem foi de novo.".into(), false);
                        self.start_run(sid, text);
                    }
                    _ => self.push_status(sid, "Sessão recuperada: a conversa pode continuar.".into(), false),
                },
                Err(e) => self.push_status(sid, format!("Não consegui recuperar a sessão: {}", agent::clip(&e, 600)), true),
            }
        }
    }

    /// Comandos em segundo plano desta conversa (do agente ou `!&`): o motor dela fica vivo pelos
    /// que rodam e, quando terminam, o Slim continua sozinho. Cada um que roda pode mostrar a
    /// saída, receber um Ctrl-C ou ser parado; os que terminaram (os últimos, enquanto o motor
    /// vive) mostram como terminaram e a saída, como no `/jobs` do terminal.
    fn jobs_line(&mut self, ui: &mut Ui, sid: u64) {
        let Some((id, cwd)) = self.store.session(sid).and_then(|s| Some((s.agent_session.clone()?, self.run_cwd(s)?))) else { return };
        let mut jobs = crate::slim::jobs(&cwd, &id);
        let done = crate::slim::finished_jobs(&cwd, &id);
        if jobs.is_empty() && done.is_empty() {
            return;
        }
        let p = self.palette;
        let running_n = jobs.len();
        // Os que terminaram vêm depois, os mais recentes, sem ocupar a tela toda.
        jobs.extend(done.into_iter().take(JOBS_DONE_SHOWN));
        let total = jobs.len();
        let open = self.jobs_open.get(&sid).copied().unwrap_or(running_n > 0);
        let text = match running_n {
            0 if open => "Comandos em segundo plano terminados".to_string(),
            0 => format!("Comandos em segundo plano terminados ({total})"),
            1 => "1 comando em segundo plano rodando".to_string(),
            n => format!("{n} comandos em segundo plano rodando"),
        };
        // (job, None: ver a saída; Some(true): Ctrl-C; Some(false): parar)
        let mut act: Option<(String, Option<bool>)> = None;
        let mut toggle = false;
        egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(Margin { left: 6, right: 6, top: 4, bottom: 4 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                let (hr, hresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                hresp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &text));
                let hh = anim(ui, hresp.id.with("hover"), hresp.hovered());
                let ho = anim(ui, Id::unique(("jobs-open-anim", sid)), open);
                if hh > 0.0 {
                    ui.painter().rect_filled(hr, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(hh));
                }
                let icon_c = egui::pos2(hr.left() + 13.0, hr.center().y);
                if running_n > 0 {
                    spinner(ui, icon_c, 4.0, p.accent);
                } else {
                    paint_icon(ui.painter(), icon_c, ">_", 13.0, p.text3.lerp_to_gamma(p.text2, hh));
                }
                paint_chevron(ui.painter(), egui::pos2(hr.right() - 12.0, hr.center().y), ho, p.text3.lerp_to_gamma(p.ink, hh));
                let title_c = (if running_n > 0 { p.text2 } else { p.text3 }).lerp_to_gamma(p.ink, hh);
                paint_elided(ui.painter(), egui::pos2(hr.left() + 26.0, hr.center().y), &text, theme::medium(theme::FS_SMALL), title_c, (hr.width() - 48.0).max(0.0));
                focus_ring(ui, &hresp, hr, theme::ROW_RADIUS, &p);
                let tip = if open { "Recolher os comandos em segundo plano" } else { "Expandir os comandos em segundo plano" };
                toggle = hresp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{tip}. Quando terminarem, o Slim continua a conversa sozinho.")).clicked();
                if ho > 0.01 {
                    ui.scope(|ui| {
                        ui.multiply_opacity(ho);
                        for j in &jobs {
                            let (r, row) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
                            let h = anim(ui, row.id.with(("job-hover", &j.id)), ui.rect_contains_pointer(r));
                            if h > 0.0 {
                                ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h));
                            }
                            let failed = j.outcome.as_deref().is_some_and(|o| o.starts_with("falhou") || o.contains("erro"));
                            let meta = match &j.outcome {
                                Some(outcome) => format!("{} · {outcome}", fmt_secs(j.elapsed_s)),
                                None if j.state != "running" => format!("{} · parando", fmt_secs(j.elapsed_s)),
                                None => fmt_secs(j.elapsed_s),
                            };
                            let meta_color = if failed { p.danger } else { p.text3 };
                            let right_edge;
                            {
                                let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(Vec2::new(4.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
                                bar.spacing_mut().item_spacing.x = 4.0;
                                if j.outcome.is_none() {
                                    if Btn::new("Parar", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Encerra o comando (só no Acesso total)").clicked() {
                                        act = Some((j.id.clone(), Some(false)));
                                    }
                                    if Btn::new("Interromper", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Manda Ctrl-C ao comando (só no Acesso total)").clicked() {
                                        act = Some((j.id.clone(), Some(true)));
                                    }
                                }
                                if Btn::new("Ver saída", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Mostra o fim da saída na conversa").clicked() {
                                    act = Some((j.id.clone(), None));
                                }
                                bar.add_space(6.0);
                                let meta_resp = bar.add(egui::Label::new(RichText::new(meta).size(theme::FS_CAPTION).color(meta_color)).extend());
                                right_edge = meta_resp.rect.left() - 10.0;
                            }
                            let dot_c = if j.outcome.is_none() {
                                p.accent
                            } else if failed {
                                p.danger
                            } else {
                                p.text3
                            };
                            ui.painter().circle_filled(egui::pos2(r.left() + 8.0, r.center().y), 2.5, dot_c);
                            let cmd_left = r.left() + 18.0;
                            let cmd_w = (right_edge - cmd_left).max(0.0);
                            let first = j.command.lines().next().unwrap_or("").trim();
                            let cmd_c = if j.outcome.is_some() { p.text2 } else { p.ink };
                            paint_elided(ui.painter(), egui::pos2(cmd_left, r.center().y), first, FontId::proportional(theme::FS_SMALL), cmd_c, cmd_w);
                            let who = if j.user { "Começado por você (!&)" } else { "Começado pelo agente" };
                            row.on_hover_text(format!("{}\n{who}", j.command));
                        }
                    });
                }
            });
        if toggle {
            self.jobs_open.insert(sid, !open);
        }
        if let Some((job, what)) = act {
            // A resposta (a saída ou a recusa do Slim) chega como aviso na conversa.
            let sent = match what {
                None => crate::slim::job_output(&cwd, &id, &job),
                // No modo da conversa: em Acesso total o motor parado passa para o automático antes.
                Some(interrupt) => crate::slim::job_control(&cwd, &id, &job, interrupt, self.session_mode(sid)),
            };
            if !sent {
                self.toast("O Slim desta conversa já fechou.");
            }
        }
        ui.add_space(6.0);
    }

    /// Entrega a resposta ao agente e deixa na conversa o que foi decidido.
    fn answer_ask(&mut self, sid: u64, ask: PendingAsk, reply: Reply, verb: &str) {
        let shown = match &reply {
            Reply::Choice(_, t) | Reply::Text(t) => format!("{verb}: {}", t.lines().next().unwrap_or("")),
            _ => format!("{verb}: {}", ask.text.lines().next().unwrap_or("")),
        };
        let sent = self.runs.get(&sid).is_some_and(|h| h.reply(&ask.id, reply));
        if sent {
            self.push_status(sid, shown, false);
        } else {
            self.toast("O agente já não está esperando esta resposta.");
        }
    }

    /// Pasta onde o Slim roda para a sessão: agente de swarm com pasta própria (ou na de outro
    /// agente) roda nela; as demais, na do projeto.
    fn run_cwd(&self, s: &store::Session) -> Option<PathBuf> {
        let project = self.store.project(s.project_id)?;
        Some(s.cwd.clone().filter(|_| s.swarm.is_some()).unwrap_or_else(|| project.path.clone()))
    }

    /// Larga tudo o que roda para a sessão (ela vai sumir do app), inclusive o motor vivo dela
    /// (jobs em segundo plano, MCP).
    fn drop_runs(&mut self, sid: u64) {
        self.stop(sid);
        self.runs.remove(&sid);
        self.waiting.remove(&sid);
        self.queue_held.remove(&sid);
        self.recover.remove(&sid);
        self.activity.remove(&sid);
        self.paused.remove(&sid);
        if let Some(s) = self.store.session(sid)
            && let (Some(id), Some(cwd)) = (s.agent_session.clone(), self.run_cwd(s))
        {
            crate::slim::close_engine(&cwd, &id);
        }
    }

    /// Mensagem para a fila da sessão (vai quando o agente terminar). Textos comuns seguidos vão
    /// juntos, na ordem em que foram escritos; um comando vai sozinho.
    fn enqueue(&mut self, sid: u64, text: String) {
        queue_push(self.queued.entry(sid).or_default(), text);
    }

    /// Mensagens que o Slim devolveu (escritas antes do que já estiver na fila): vão na frente.
    fn queue_front(&mut self, sid: u64, texts: Vec<String>) {
        let old = self.queued.remove(&sid).unwrap_or_default();
        let mut q = Vec::new();
        for t in texts.into_iter().chain(old) {
            queue_push(&mut q, t);
        }
        if !q.is_empty() {
            self.queued.insert(sid, q);
        }
    }

    /// Manda a mensagem para o agente que está trabalhando, sem esperar ele acabar (ele lê na
    /// próxima pausa entre passos). Sem execução que aceite, vai para a fila. Um comando nunca
    /// vai como mensagem: roda já ou espera (ver `command_while_running`). `false`: o texto não
    /// saiu (fica no campo).
    fn steer(&mut self, sid: u64, text: String) -> bool {
        if let Some(done) = self.command_while_running(sid, &text) {
            return done;
        }
        // Imagem ou `@arquivo` só vão no começo de uma resposta (no meio, o modelo receberia só o
        // caminho): a mensagem espera o agente terminar.
        if self.carries_attachments(sid, &text) {
            self.enqueue(sid, text);
            self.toast(ATTACHMENT_WAITS);
            return true;
        }
        match self.runs.get(&sid) {
            Some(h) if h.steer(text.clone()) => {}
            _ => self.enqueue(sid, text),
        }
        true
    }

    /// A mensagem leva imagem ou `@arquivo` do projeto, que o Slim só anexa no começo de uma
    /// resposta (lê o disco: confere se os arquivos existem).
    fn carries_attachments(&self, sid: u64, text: &str) -> bool {
        self.store.session(sid).and_then(|s| self.run_cwd(s)).is_some_and(|cwd| crate::slim::carries_attachments(&cwd, text))
    }

    /// Texto escrito com o agente trabalhando, como o terminal faz: `!& comando`, `/mcp`, `/jobs`,
    /// `/retry` e os outros comandos do Slim rodam já, e o `/compact` vai para o motor vivo (que
    /// resume na próxima pausa segura); um `!comando` espera o fim da execução (`Some(false)`: o
    /// texto fica no campo, com o aviso). `Some(true)`: atendido. `None`: não é comando (texto ou
    /// skill), segue para a fila ou para o agente.
    fn command_while_running(&mut self, sid: u64, text: &str) -> Option<bool> {
        if let Some((background, _)) = bang_command(text) {
            if !background {
                self.toast("Comandos com ! rodam só sem execução ativa; aguarde ou pare o agente.");
                return Some(false);
            }
            self.send(sid, text.to_string());
            return Some(true);
        }
        if let Some(instructions) = compact_args(text) {
            let Some((id, cwd)) = self.slim_session(sid) else {
                self.toast("O /compact espera esta execução acabar: o Slim ainda não abriu a sessão desta conversa.");
                return Some(false);
            };
            if !crate::slim::compact_live(&cwd, &id, instructions.to_string()) {
                self.toast("O /compact espera esta execução acabar.");
                return Some(false);
            }
            self.push_command(sid, text.to_string());
            return Some(true);
        }
        if native_slash(text).is_some() {
            self.send(sid, text.to_string());
            return Some(true);
        }
        None
    }

    /// Execuções que um motor começou sozinho (um job em segundo plano terminou com a conversa
    /// parada): entram na conversa delas, se ela existe e está parada; senão seguem sem aparecer.
    fn take_adopted(&mut self, now: f64) {
        for (cwd, id, h) in crate::slim::take_adopted() {
            let sid = self.session_of(&cwd, &id);
            match sid {
                Some(sid) if !self.busy(sid) && !self.closing.contains_key(&sid) => {
                    self.runs.insert(sid, h);
                    self.watch.insert(sid, Watch::new(now));
                    self.push_status(sid, "Um comando em segundo plano terminou; o Slim continuou.".into(), false);
                }
                Some(_) => drop(h),
                // Nenhuma conversa é deste motor (ela foi apagada ou mudou de pasta): ele não segue
                // trabalhando sem ninguém ver.
                None => {
                    drop(h);
                    crate::slim::close_engine(&cwd, &id);
                }
            }
        }
    }

    /// A conversa da sessão `id` do Slim que roda na pasta `cwd`.
    fn session_of(&self, cwd: &Path, id: &str) -> Option<u64> {
        self.store.sessions.iter().find(|s| s.agent_session.as_deref() == Some(id) && self.run_cwd(s).as_deref() == Some(cwd)).map(|s| s.id)
    }

    /// O que os motores disseram fora de uma resposta (o MCP, a saída de um job, o login de um
    /// servidor MCP): entra na conversa de cada um.
    fn take_notices(&mut self) {
        for (cwd, id, notice) in crate::slim::take_notices() {
            self.apply_notice(&cwd, &id, notice);
        }
    }

    fn apply_notice(&mut self, cwd: &Path, id: &str, notice: crate::slim::Notice) {
        let Some(sid) = self.session_of(cwd, id) else { return };
        match notice {
            crate::slim::Notice::Text { text, is_error } => self.push_status(sid, agent::clip(&text, 2000), is_error),
            crate::slim::Notice::JobOutput { id: job, command, text } => {
                let t = store::now_ms();
                let command = if command.is_empty() { job.clone() } else { command };
                let input = serde_json::json!({ "command": command }).to_string();
                let output = if text.trim().is_empty() { "(sem saída até agora)".to_string() } else { agent::clip(&text, agent::MAX_TOOL_OUTPUT) };
                if let Some(s) = self.store.session_mut(sid) {
                    s.messages.push(Msg::Tool { id: format!("saida-{job}-{t}"), name: "shell".into(), input, output: Some(output), is_error: false, started_ms: t, ended_ms: t });
                    s.updated_ms = t;
                }
                self.mark_dirty();
            }
            crate::slim::Notice::McpLogin { name, url, opened } => {
                let opened = opened || open_url(&url);
                let text = if opened {
                    format!("Entre no servidor MCP {name} na página que abriu no navegador; a conversa segue quando o login terminar.")
                } else {
                    format!("Para entrar no servidor MCP {name}, abra no navegador: {url}")
                };
                self.push_status(sid, text, false);
            }
        }
    }

    fn push_status(&mut self, sid: u64, text: String, is_error: bool) {
        if let Some(s) = self.store.session_mut(sid) {
            s.messages.push(Msg::Status { text, is_error, at_ms: store::now_ms() });
            s.updated_ms = store::now_ms();
        }
        self.mark_dirty();
    }

    pub fn stop(&mut self, sid: u64) {
        if let Some(h) = self.runs.get(&sid) {
            h.stop();
            // Quem parou o agente não quer que ele volte sozinho: a fila (e o que o Slim devolver
            // dela) espera a pessoa mandar.
            self.queue_held.insert(sid);
            // Num agente de swarm: o turno parado por você não é reacordado na hora.
            if self.store.session(sid).is_some_and(|s| s.swarm.is_some()) {
                self.swarm_halted.insert(sid);
            }
        }
        self.swarm_rings.remove(&sid);
    }

    /// Só para a foto de conferência: a sessão aberta com um agente calado há 42 s e o aviso aberto.
    #[cfg(unix)]
    /// Telas de conferência desta rodada: busca na conversa, busca da sidebar com filtro,
    /// pedido do agente e contexto quase cheio.
    pub fn demo_view(&mut self, view: &str) {
        let Some(sid) = self.store.selected_session else { return };
        match view {
            "find" => self.find = Some(Find { query: "tema".into(), current: 1, total: 0, focus: true, scroll: true }),
            "search" => {
                self.search_open = true;
                self.search = "escuro".into();
            }
            "search-filter" => {
                self.search_open = true;
                self.search_filter = Some(SearchFilter::Unread);
            }
            "ask" => {
                self.asks.insert(sid, PendingAsk { id: "demo".into(), kind: AskKind::Approval, text: "Rodar `cargo test --release` na pasta do projeto".into(), options: Vec::new(), draft: String::new() });
            }
            "question" => {
                let options = vec!["Seguir o sistema\nMuda junto com o macOS".into(), "Sempre escuro\nIgnora o sistema".into()];
                self.asks.insert(sid, PendingAsk { id: "demo".into(), kind: AskKind::Question, text: "Qual deve ser o tema padrão?".into(), options, draft: String::new() });
            }
            "context" => {
                if let Some(s) = self.store.session_mut(sid) {
                    s.context = (172_000, 200_000);
                }
            }
            // O agente trabalhando com um plano de cinco tarefas; "plan-open" com a lista aberta.
            #[cfg(unix)]
            "plan" | "plan-open" => {
                let Ok(h) = agent::spawn_silent(120) else { return };
                self.runs.insert(sid, h);
                self.plan_open = view == "plan-open";
                let todos = r#"{"todos":[{"content":"Ler como o tema é aplicado","status":"completed"},{"content":"Guardar a escolha do tema nas preferências","status":"completed"},{"content":"Pôr o seletor de tema na tela de configurações, ao lado do tamanho da fonte","status":"in_progress"},{"content":"Seguir o sistema quando nada foi escolhido","status":"pending"},{"content":"Rodar os testes","status":"pending"}]}"#;
                if let Some(s) = self.store.session_mut(sid) {
                    let now = store::now_ms();
                    s.messages.push(Msg::User { text: "Agora ponha o seletor na tela de configurações.".into(), at_ms: now, model: String::new() });
                    s.messages.push(Msg::Tool { id: "plano".into(), name: "TodoWrite".into(), input: todos.into(), output: Some("ok".into()), is_error: false, started_ms: now - 4_000, ended_ms: now - 3_000 });
                }
            }
            _ => {}
        }
    }

    pub fn demo_stall(&mut self) {
        let Some(sid) = self.store.selected_session else { return };
        let Ok(h) = agent::spawn_silent(120) else { return };
        self.runs.insert(sid, h);
        let now = self.now_s();
        let mut w = Watch::new(now - 42.0);
        let mut t = now - 41.0;
        while t <= now {
            w.tick(t, true);
            t += 1.0;
        }
        self.watch.insert(sid, w);
    }

    /// Aviso de agente parado (30 s sem nada, com você olhando), com Esperar e Parar.
    fn stall_notice(&mut self, ui: &mut Ui, sid: u64) {
        let now = self.now_s();
        let stall = self.watch.get(&sid).filter(|w| w.prompt_open()).map(|w| w.stall(now));
        // Chamado todo quadro (aberto ou não) para o aviso surgir suavemente quando abrir.
        let t = ui.ctx().animate_bool_with_time(Id::unique(("stall-notice", sid)), stall.is_some(), MODAL_ANIM_S as f32);
        let Some(stall) = stall else { return };
        let p = self.palette;
        self.drawn.stall_notice = true;
        // Texto fixo para o leitor de tela (o contador muda todo segundo e seria lido de novo).
        announce(ui, Id::unique(("aviso-parado", sid)), "O agente está sem mandar novidades. Dá para esperar ou parar.");
        let mut wait = false;
        let mut stop = false;
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_card(ui, &p, |ui| {
                notice_head(ui, &p, "alert", p.warning, &format!("O agente não manda nada há {}", fmt_secs(stall as u64)), None);
                notice_body(ui, |ui| {
                    notice_detail(ui, &p, "Pode estar num comando demorado. Parar encerra o agente e o que ele abriu; a conversa fica salva.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        wait = Btn::new("Esperar", Kind::Secondary).show(ui, &p).clicked();
                        stop = Btn::new("Parar o agente", Kind::Secondary).show(ui, &p).clicked();
                    });
                });
            });
        });
        ui.add_space(8.0);
        if wait && let Some(w) = self.watch.get_mut(&sid) {
            w.defer(now);
        }
        if stop {
            self.stop(sid);
            if let Some(w) = self.watch.get_mut(&sid) {
                w.defer(now);
            }
        }
    }

    /// Progresso (0→1, com desaceleração) da entrada da tela aberta; pede quadros até terminar.
    fn view_t(&self, ctx: &egui::Context) -> f32 {
        anim_progress(ctx, self.view_since, PAGE_ANIM_S)
    }

    /// Relógio do vigia, em segundos desde que o app abriu.
    fn now_s(&self) -> f64 {
        self.clock0.elapsed().as_secs_f64()
    }

    /// Confere os vigias (no máximo uma vez por segundo cada). `focused`: a janela está na frente.
    fn tick_watch(&mut self, focused: bool) -> bool {
        let now = self.now_s();
        let selected = self.store.selected_session;
        self.watch.retain(|sid, _| self.runs.contains_key(sid));
        let mut changed = false;
        for (sid, w) in self.watch.iter_mut() {
            // Esperando a pessoa responder (um pedido, ou "Tentar de novo" com a conexão pausada):
            // o agente não está parado.
            if self.asks.contains_key(sid) || self.paused.contains_key(sid) {
                w.beat(now);
            }
            changed |= w.tick(now, focused && selected == Some(*sid));
        }
        changed
    }

    /// Recebe o que os agentes produziram desde o último quadro.
    pub fn pump(&mut self) {
        self.accounts.pump();
        for (ok, notice) in std::mem::take(&mut self.accounts.notices) {
            self.toast_with(notice, if ok { ToastIcon::Ok } else { ToastIcon::Info }, None);
        }
        let now = self.now_s();
        self.take_adopted(now);
        self.take_notices();
        let ids: Vec<u64> = self.runs.keys().chain(self.closing.keys()).copied().collect();
        let mut events = Vec::new();
        // Turnos que acabaram agora (o swarm decide se o agente dorme ou é acordado de novo).
        let mut ended = Vec::new();
        for sid in ids {
            events.clear();
            let open = self.runs.contains_key(&sid);
            let handle = self.runs.get(&sid).or_else(|| self.closing.get(&sid).map(|(h, _)| h));
            if let Some(h) = handle {
                while let Ok(ev) = h.rx.try_recv() {
                    events.push(ev);
                }
            }
            // Quem já concluiu e demora a sair recebe o pedido de fim (uma vez).
            if let Some((h, since)) = self.closing.get_mut(&sid)
                && since.is_some_and(|at| at.elapsed() > CLOSING_GRACE)
            {
                h.stop();
                *since = None;
            }
            if events.is_empty() {
                continue;
            }
            if let Some(w) = self.watch.get_mut(&sid) {
                w.beat(now);
            }
            // O que passa (atividade, conexão pausada) fica fora da conversa e não precisa ser salvo.
            let mut paused_now = false;
            // O progresso do comando que roda ("shell: Compiling a") guarda as últimas linhas dele.
            let running_tool = self.store.session(sid).and_then(|s| {
                s.messages.iter().rev().find_map(|m| match m {
                    Msg::Tool { name, output: None, .. } => Some(name.clone()),
                    _ => None,
                })
            });
            events.retain(|e| match e {
                AgentEvent::Activity(a) => {
                    if let Some(line) = running_tool.as_deref().and_then(|t| a.strip_prefix(t)).and_then(|r| r.strip_prefix(": ")) {
                        push_tail(self.live_tail.entry(sid).or_default(), line);
                    }
                    self.activity.insert(sid, a.clone());
                    false
                }
                AgentEvent::ToolStart { .. } | AgentEvent::ToolEnd { .. } | AgentEvent::Done { .. } | AgentEvent::Exited { .. } => {
                    self.live_tail.remove(&sid);
                    true
                }
                AgentEvent::Paused(Some(why)) => {
                    self.paused.insert(sid, why.clone());
                    paused_now = true;
                    false
                }
                AgentEvent::Paused(None) => {
                    self.paused.remove(&sid);
                    false
                }
                _ => true,
            });
            // A conexão pausou e o Slim espera a pessoa ("Tentar de novo" ou "Parar"), como num
            // pedido: chama a atenção dela mesmo com a conversa em segundo plano.
            if paused_now && self.store.settings.notify_done {
                self.attention = true;
                let title = self.store.session(sid).map(|s| s.title.clone()).unwrap_or_default();
                self.notices.push((title, "A conexão com o provedor pausou: tente de novo ou pare".to_string()));
            }
            // Só sinal de vida: nada muda na conversa nem precisa ser salvo.
            if events.iter().all(|e| matches!(e, AgentEvent::Beat)) {
                continue;
            }
            let kind = self.store.session(sid).and_then(|s| self.store.project(s.project_id)).map(|p| p.agent);
            let selected = self.store.selected_session == Some(sid);
            let model = if events.iter().any(|e| matches!(e, AgentEvent::Steered(_))) { self.turn_model(sid) } else { String::new() };
            let mut exited = false;
            let Some(s) = self.store.session_mut(sid) else {
                self.runs.remove(&sid);
                self.closing.remove(&sid);
                continue;
            };
            // A tela libera a sessão no "Concluído"; o motor desliga logo depois, sem segurar ninguém.
            let done = open && events.iter().any(|e| matches!(e, AgentEvent::Done { .. }));
            let mut asked = Vec::new();
            let mut requeued: Vec<String> = Vec::new();
            let mut recovery = None;
            let mut no_login = false;
            for ev in events.drain(..) {
                // O Slim abriu sem o login do provedor da conversa: o app confere de novo os logins
                // (o terminal pode ter trocado), para a próxima mensagem montar o pedido certo.
                no_login |= matches!(&ev, AgentEvent::Error(t) if t == crate::slim::NO_PROVIDER_PT);
                let ev = match ev {
                    // A sessão não retoma sem recuperação: o cartão oferece (o erro fica na conversa).
                    AgentEvent::NeedsRecovery(kind) => {
                        recovery = Some(kind);
                        continue;
                    }
                    AgentEvent::Ask { id, kind, text, options } => {
                        asked.push(PendingAsk { id, kind, text, options, draft: String::new() });
                        continue;
                    }
                    // Mandada com o agente trabalhando e recebida pelo Slim: entra na conversa aqui.
                    AgentEvent::Steered(text) => {
                        s.messages.push(Msg::User { text, at_ms: store::now_ms(), model: model.clone() });
                        continue;
                    }
                    // O Slim não entregou: sai da conversa (se tinha entrado) e volta para a fila.
                    AgentEvent::Requeue { text, shown } => {
                        if shown && let Some(i) = s.messages.iter().rposition(|m| matches!(m, Msg::User { text: t, .. } if *t == text)) {
                            s.messages.remove(i);
                        }
                        requeued.push(text);
                        continue;
                    }
                    // Chegou conteúdo: ele mesmo diz o que o agente está fazendo.
                    ev @ (AgentEvent::ToolStart { .. } | AgentEvent::TextDelta(_) | AgentEvent::ThinkingDelta(_) | AgentEvent::Thinking(_) | AgentEvent::Text(_)) => {
                        self.activity.remove(&sid);
                        ev
                    }
                    ev => ev,
                };
                // Quem já concluiu não acrescenta nada ao sair: a conversa pode até já ter a
                // mensagem seguinte esperando por ele.
                if !open && matches!(ev, AgentEvent::Exited { .. }) {
                    exited = true;
                    continue;
                }
                apply_event(s, ev, kind, &mut exited);
            }
            s.updated_ms = store::now_ms();
            let title = s.title.clone();
            if !requeued.is_empty() {
                // Escritas antes do que já estiver na fila: vão na frente.
                self.queue_front(sid, requeued);
            }
            if no_login {
                self.accounts.refresh_status();
            }
            if let Some(kind) = recovery {
                // A mensagem que não foi volta depois da recuperação; um comando a pessoa repete.
                let resend = self.store.session(sid).and_then(|s| s.messages.iter().rev().find_map(|m| if let Msg::User { text, .. } = m { Some(text.clone()) } else { None })).filter(|t| !is_command(t));
                self.recover.insert(sid, Recover { kind, resend, confirm: false, rx: None });
            }
            for a in asked {
                if a.kind == AskKind::Approval && self.always.contains(&(sid, a.text.clone())) {
                    self.answer_ask(sid, a, Reply::Approve, "Permitido (sempre nesta conversa)");
                } else {
                    if self.store.settings.notify_done {
                        self.attention = true;
                        self.notices.push((title.clone(), "Esperando sua resposta".to_string()));
                    }
                    self.asks.insert(sid, a);
                }
            }
            let notify = self.store.settings.notify_done;
            let Some(s) = self.store.session_mut(sid) else { continue };
            if open && (done || exited) {
                ended.push(sid);
                self.asks.remove(&sid);
                self.activity.remove(&sid);
                self.paused.remove(&sid);
                if !selected {
                    s.unread = true;
                }
                if notify {
                    self.attention = true;
                    let failed = (exited && !done) || matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. }));
                    self.notices.push((s.title.clone(), if failed { "O agente parou com erro" } else { "O agente terminou" }.to_string()));
                }
                self.watch.remove(&sid);
                // Concluiu e só falta o motor desligar (ele ainda guarda o arquivo da sessão).
                if let Some(h) = self.runs.remove(&sid)
                    && !exited
                {
                    self.closing.insert(sid, (h, Some(Instant::now())));
                }
            } else if exited {
                self.closing.remove(&sid);
            }
            self.dirty = true;
        }
        self.swarm_pump(&ended);
    }

    /// Mantém o zoom e o ajuste "Tamanho do texto" juntos: quem mudou por último manda.
    fn sync_zoom(&mut self, ctx: &egui::Context) {
        let want = self.store.settings.text_scale.clamp(ZOOM_MIN, ZOOM_MAX);
        if (want - self.zoom_applied).abs() > 0.001 {
            ctx.set_zoom_factor(want);
            self.zoom_applied = want;
            return;
        }
        let now = ctx.zoom_factor();
        if (now - self.zoom_applied).abs() > 0.001 {
            let z = now.clamp(ZOOM_MIN, ZOOM_MAX);
            if (z - now).abs() > 0.001 {
                ctx.set_zoom_factor(z);
            }
            self.zoom_applied = z;
            self.store.settings.text_scale = z;
            self.mark_dirty();
        }
    }

    /// Texto para colar num pedido de ajuda: versão, sistema e o harness.
    /// Fica de fora tudo que é pessoal (conversas, contas, nomes de projeto).
    fn support_info(&self) -> String {
        let mut out = format!("Slim Desktop {}\nSistema: {} {}\nSlim: embutido\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
        out.push_str(&format!("Projetos: {}, sessões: {}\n", self.store.projects.len(), self.store.sessions.len()));
        out
    }

    // ---------- frame ----------

    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.sync_zoom(&ctx);
        let dark = match self.store.settings.theme {
            ThemePref::Light => false,
            ThemePref::Dark => true,
            ThemePref::System => ctx.system_theme().is_some_and(|t| t == egui::Theme::Dark),
        };
        let want = if dark { theme::DARK } else { theme::LIGHT };
        let now = ctx.input(|i| i.time);
        // "Reduzir animações" vale também para os desenhos que não enxergam o `App`.
        ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), self.store.settings.reduce_motion));
        // Troca de tema: as cores passam de uma paleta para a outra em 240 ms (na primeira
        // abertura, ou com animações reduzidas, troca direto).
        if self.palette_target != Some(want) {
            let first = self.palette_target.is_none();
            self.palette_target = Some(want);
            self.theme_fade = (!first && !self.store.settings.reduce_motion).then_some((self.palette, now));
        }
        let pal = match self.theme_fade {
            Some((from, since)) if now - since < THEME_FADE_S => {
                ctx.request_repaint();
                let t = ((now - since) / THEME_FADE_S) as f32;
                theme::mix(&from, &want, t * t * (3.0 - 2.0 * t))
            }
            _ => {
                self.theme_fade = None;
                want
            }
        };
        if pal != self.palette || ctx.global_style().visuals.panel_fill != pal.page {
            self.palette = pal;
            theme::apply(&ctx, &self.palette);
        }
        self.ensure_logos(&ctx);
        self.shortcuts(&ctx);
        self.handle_drops(&ctx);
        self.drawn = Drawn::default();

        let p = self.palette;
        let key = Some(self.store.selected_session);
        if self.view_key != key {
            self.swap_draft(self.view_key, self.store.selected_session);
            self.view_key = key;
            self.view_since = ctx.input(|i| i.time);
        }
        titlebar_drag(ui);
        // A sidebar desliza ao esconder/mostrar (⌘B) e pode ser redimensionada com duplo clique para restaurar.
        let sb_want = !self.store.settings.sidebar_collapsed;
        let sb_open = ease_to(&ctx, Id::unique("sidebar-aberta"), if sb_want { 1.0 } else { 0.0 }, theme::MOTION_PAGE);
        let sb_id = ui.scope_id().with("sidebar");
        let sb_rest_id = sb_id.with("descanso");
        if (sb_open == 0.0 || sb_open == 1.0)
            && let Some(rest) = ctx.data_mut(|d| d.remove_temp::<f32>(sb_rest_id))
            && let Some(mut st) = egui::PanelState::load(&ctx, sb_id)
        {
            st.outer_rect.set_width(rest);
            ctx.data_mut(|d| d.insert_persisted(sb_id, st));
        }
        if sb_open > 0.0 {
            let max_sb = (ui.available_width() - theme::CHAT_MIN).clamp(theme::SIDEBAR_MIN, theme::SIDEBAR_MAX);
            let stored_sb = egui::PanelState::load(&ctx, sb_id).map(|s| s.size().x);
            let mut sb = egui::Panel::left("sidebar")
                .default_size(self.store.settings.sidebar_width.clamp(theme::SIDEBAR_MIN, max_sb))
                .size_range(theme::SIDEBAR_MIN..=max_sb)
                .resizable(sb_open == 1.0)
                .show_separator_line(false);
            let rest_w = if sb_open < 1.0 {
                let rest = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(sb_rest_id, || stored_sb.unwrap_or(self.store.settings.sidebar_width).clamp(theme::SIDEBAR_MIN, max_sb)));
                sb = sb.exact_size(rest * sb_open);
                Some(rest)
            } else {
                None
            };
            let sb_reset_id = sb_id.with("reset");
            if sb_open == 1.0
                && ctx.read_response(sb_id.with("__resize")).is_some_and(|h| h.double_clicked())
                && let Some(w) = stored_sb
            {
                ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(sb_reset_id));
                ease_to(&ctx, sb_reset_id, w, 0.0);
            }
            if ctx.data(|d| d.get_temp::<(f32, f32, f64)>(sb_reset_id)).is_some() {
                let target = theme::SIDEBAR_WIDTH.min(max_sb);
                let w = ease_to(&ctx, sb_reset_id, target, theme::MOTION_MOVE);
                let done = (w - target).abs() < 0.5;
                sb = sb.exact_size(if done { target } else { w });
                if done {
                    ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(sb_reset_id));
                }
            }
            let sb_resp = sb
                .frame(egui::Frame::new().fill(p.sidebar).inner_margin(Margin { left: 10, right: 10, top: if theme::TITLEBAR_PX > 0.0 { 6 } else { 10 }, bottom: 10 }))
                .show(ui, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    // Durante a animação de recolher/abrir, mantém a largura cheia deslizando para a esquerda sem esmagar textos.
                    let child_rect = match rest_w {
                        Some(rw) => {
                            let full = (rw - 20.0).max(160.0);
                            egui::Rect::from_min_size(egui::pos2(rect.right() - full, rect.top()), Vec2::new(full, rect.height()))
                        }
                        None => rect,
                    };
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(child_rect).layout(Layout::top_down(Align::Min)));
                    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
                    inner.multiply_opacity(sb_open);
                    self.sidebar(&mut inner);
                    ui.advance_cursor_after_rect(rect);
                });
            if sb_open == 1.0 {
                let w = sb_resp.response.rect.width();
                if (w - self.store.settings.sidebar_width).abs() > 0.5 && !ctx.input(|i| i.pointer.any_down()) {
                    self.store.settings.sidebar_width = w;
                    self.mark_dirty();
                }
                paint_splitter_pill(ui, &ctx, sb_id.with("__resize"), &p);
            }
        }

        let has_session = self.store.selected_session.and_then(|s| self.store.session(s)).is_some();
        // O painel do swarm, quando aberto, fica no lugar do painel do projeto.
        let swarm_panel = self.swarm_panel_shown();
        let show_ws = (self.store.settings.show_workspace || swarm_panel) && has_session;
        // O painel (arquivos, mudanças, terminal ou o swarm) fica à direita da conversa, como a
        // sidebar à esquerda: a conversa é o centro. Ele abre e fecha deslizando a partir da borda
        // direita; ao fechar, mostra o que estava nele até sumir. Trocar projeto ↔ swarm esmaece
        // a entrada.
        let open = ease_to(&ctx, Id::unique("painel-aberto"), if show_ws { 1.0 } else { 0.0 }, theme::MOTION_PAGE);
        if show_ws && self.panel_swarm != swarm_panel {
            self.panel_swarm = swarm_panel;
            self.panel_since = ctx.input(|i| i.time);
        }
        // Durante o deslize a largura do painel é dada quadro a quadro (e o egui a grava); no
        // fim, aberto ou fechado, a de descanso volta.
        let panel_id = ui.scope_id().with("painel");
        let rest_id = panel_id.with("descanso");
        if (open == 0.0 || open == 1.0)
            && let Some(rest) = ctx.data_mut(|d| d.remove_temp::<f32>(rest_id))
            && let Some(mut st) = egui::PanelState::load(&ctx, panel_id)
        {
            st.outer_rect.set_width(rest);
            ctx.data_mut(|d| d.insert_persisted(panel_id, st));
        }
        if open > 0.0 && has_session {
            let stored = egui::PanelState::load(&ctx, panel_id).map(|s| s.size().x);
            // A conversa nunca fica mais estreita que CHAT_MIN.
            let max = (ui.available_width() - theme::CHAT_MIN).max(theme::PANEL_MIN);
            let mut panel = egui::Panel::right("painel").default_size(theme::PANEL_WIDTH.min(max)).size_range(theme::PANEL_MIN..=max).resizable(true);
            if open < 1.0 {
                let rest = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(rest_id, || stored.unwrap_or(theme::PANEL_WIDTH).min(max)));
                panel = panel.exact_size(rest * open);
            }
            // Duplo clique na divisória (que o egui já acende sob o mouse) volta à largura padrão,
            // deslizando.
            let reset_id = panel_id.with("reset");
            if open == 1.0
                && ctx.read_response(panel_id.with("__resize")).is_some_and(|h| h.double_clicked())
                && let Some(w) = stored
            {
                ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(reset_id));
                ease_to(&ctx, reset_id, w, 0.0);
            }
            if ctx.data(|d| d.get_temp::<(f32, f32, f64)>(reset_id)).is_some() {
                let target = theme::PANEL_WIDTH.min(max);
                let w = ease_to(&ctx, reset_id, target, theme::MOTION_MOVE);
                let done = (w - target).abs() < 0.5;
                panel = panel.exact_size(if done { target } else { w });
                if done {
                    ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(reset_id));
                }
            }
            // Um degrau abaixo da conversa, no tom da sidebar: as duas colunas de apoio leem
            // como uma camada só, e a linha divisória do painel separa.
            let fade = open * anim_progress(&ctx, self.panel_since, PAGE_ANIM_S);
            panel.frame(egui::Frame::new().fill(p.sidebar)).show(ui, |ui| {
                // O conteúdo desenha numa área do tamanho exato do painel, sem ocupar espaço no
                // painel: uma aba mais larga (terminal, agentes do swarm) não o alarga sozinha.
                let rect = ui.available_rect_before_wrap();
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
                inner.set_clip_rect(rect.intersect(ui.clip_rect()));
                inner.multiply_opacity(fade);
                if self.panel_swarm { self.swarm_panel(&mut inner) } else { self.workspace_panel(&mut inner) }
                ui.advance_cursor_after_rect(rect);
            });
            if open == 1.0 {
                paint_splitter_pill(ui, &ctx, panel_id.with("__resize"), &p);
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.page)).show(ui, |ui| self.chat_column(ui));

        self.dialogs(&ctx);
        self.draw_toasts(&ctx);
        self.animate_popups(&ctx);

        // A tela mudou o que o `background` precisa acompanhar (um agente começou, um comando
        // foi rodado): ele roda de novo e pede a espera certa.
        if self.next_poll() != self.poll {
            ctx.request_repaint();
        }
        // O que a tela sujou agora (um ajuste, um rascunho) é salvo pelo `background`: ele volta
        // na hora de salvar mesmo que nenhum outro evento chegue.
        if self.dirty && !self.save_failed {
            ctx.request_repaint_after(SAVE_EVERY);
        }
    }

    /// Todo o trabalho que não desenha nada: eventos dos agentes, swarms, fila, vigia, avisos e
    /// salvamento. O eframe chama isto (`eframe::App::logic`) antes de cada `frame` e também com
    /// a janela coberta ou minimizada, quando o `frame` não roda. Não pode pintar nem usar `Ui`.
    pub fn background(&mut self, ctx: &egui::Context) {
        // Com a janela escondida só `raw.focused` e `viewport()` são atuais; o resto do input é
        // o do último quadro desenhado.
        let focused = ctx.input(|i| i.raw.focused && i.viewport().minimized != Some(true) && i.viewport().occluded != Some(true));
        self.finish_archiving(self.now_s());
        self.poll_recovery();
        self.pump();
        self.pump_term();
        if std::mem::take(&mut self.attention) && !focused {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            if let Some((title, body)) = notice_text(&self.notices) {
                notify_system(&title, &body);
            }
        }
        self.notices.clear();
        if self.tick_watch(focused) {
            ctx.request_repaint();
        }
        self.send_queued();
        self.sync_saved_queues();
        self.poll = self.next_poll();
        if let Some(wait) = self.poll {
            ctx.request_repaint_after(wait);
        }
        self.check_saved();
        // Com resposta chegando a conversa muda o tempo todo: salva com menos frequência.
        let every = match () {
            _ if self.save_failed => SAVE_RETRY,
            _ if self.runs.is_empty() => SAVE_EVERY,
            _ => SAVE_EVERY_RUNNING,
        };
        if self.dirty && self.last_save.elapsed() > every {
            self.save_soon();
        } else if self.dirty {
            // Sem outro evento a caminho (janela escondida, agente quieto), volta só para salvar.
            // Depois de uma falha, tenta de novo com calma, para o aviso não se repetir sem parar.
            let wait = if self.save_failed { SAVE_RETRY } else { every };
            ctx.request_repaint_after(wait.saturating_sub(self.last_save.elapsed()) + Duration::from_millis(20));
        }
    }

    /// De quanto em quanto tempo o `background` precisa rodar sem evento nenhum; `None` quando
    /// basta esperar alguém acordar a tela.
    fn next_poll(&self) -> Option<Duration> {
        if self.accounts.busy() {
            // Login ou lista de modelos em andamento: os eventos do Slim chegam mesmo com as
            // Configurações fechadas.
            Some(Duration::from_millis(80))
        } else if self.swarm_busy() {
            // Um agente de swarm pode estar esperando a resposta do app a um pedido (criar
            // agente, estado): o quadro é conferido com mais frequência.
            Some(SWARM_POLL)
        } else if !self.runs.is_empty() || !self.closing.is_empty() || self.ws.term_run.is_some() {
            // Agentes e comandos acordam a tela quando mandam algo (`agent::wake`); esta volta só
            // confere o vigia de agente parado, o relógio do comando e o fim de quem demora a sair.
            Some(Duration::from_secs(1))
        } else if let Some(wait) = self.swarm_quiet {
            // Todos os agentes de um swarm esperando sem o trabalho ter acabado: o app volta
            // para avisar o coordenador.
            Some(wait.clamp(SWARM_POLL, Duration::from_secs(60)))
        } else {
            None
        }
    }

    /// Mensagens escritas enquanto o agente trabalhava seguem quando ele termina.
    fn send_queued(&mut self) {
        let starting: Vec<u64> = self.waiting.keys().copied().filter(|s| !self.closing.contains_key(s)).collect();
        for sid in starting {
            if let Some(text) = self.waiting.remove(&sid) {
                self.start_run(sid, text);
            }
        }
        // Uma por vez (um comando não leva a mensagem seguinte junto); a fila de quem a pessoa
        // parou espera.
        let ready: Vec<u64> = self.queued.keys().copied().filter(|s| !self.busy(*s) && !self.queue_held.contains(s)).collect();
        for sid in ready {
            let Some(q) = self.queued.get_mut(&sid) else { continue };
            let next = (!q.is_empty()).then(|| q.remove(0));
            if q.is_empty() {
                self.queued.remove(&sid);
            }
            if let Some(text) = next
                && self.store.session(sid).is_some()
            {
                self.send(sid, text);
            }
        }
        let rings: Vec<u64> = self.swarm_rings.keys().copied().filter(|s| !self.busy(*s)).collect();
        for sid in rings {
            if let Some(text) = self.swarm_rings.remove(&sid) {
                self.send_from_swarm(sid, text);
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let cmd_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        // ⌘↓ vai para o fim da conversa, mas só fora dos campos (neles, leva o cursor ao fim do texto).
        let typing = ctx.memory(|m| m.focused().is_some());
        let (to_end, find) = ctx.input_mut(|i| (!typing && i.consume_key(egui::Modifiers::COMMAND, Key::ArrowDown), i.consume_key(egui::Modifiers::COMMAND, Key::F)));
        let (b, n, k, p_cmd, comma, rename, pin, archive) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, Key::B),
                i.consume_key(egui::Modifiers::COMMAND, Key::N),
                i.consume_key(egui::Modifiers::COMMAND, Key::K),
                i.consume_key(egui::Modifiers::COMMAND, Key::P),
                i.consume_key(egui::Modifiers::COMMAND, Key::Comma),
                i.consume_key(egui::Modifiers::COMMAND, Key::R),
                i.consume_key(cmd_shift, Key::P),
                i.consume_key(cmd_shift, Key::A),
            )
        });
        if p_cmd {
            self.palette_nav = ListNav::default();
            self.dialog = Some(Dialog::CommandPalette { query: String::new(), focus: true });
        }
        if comma {
            self.dialog = Some(Dialog::Settings);
        }
        // Atalhos da sessão aberta (os mesmos que aparecem nos menus dela).
        if let Some(sid) = self.store.selected_session.filter(|s| self.store.session(*s).is_some()) {
            if find {
                // De novo com a busca aberta: só volta o foco para o campo dela.
                let query = self.find.take().map(|f| f.query).unwrap_or_default();
                self.find = Some(Find { query, current: 0, total: 0, focus: true, scroll: true });
            }
            if to_end {
                ctx.data_mut(|d| d.insert_temp(Id::unique(("ir-para-o-fim", sid)), true));
            }
            if rename {
                self.rename_session(sid);
            }
            if pin {
                self.toggle_pin(sid);
            }
            if archive {
                self.toggle_archive(sid);
            }
        }
        if b {
            self.store.settings.sidebar_collapsed = !self.store.settings.sidebar_collapsed;
            self.mark_dirty();
        }
        if n {
            match self.selected_project_id() {
                Some(pid) => self.new_session_in(pid),
                None => self.open_new_project(),
            }
        }
        if k {
            self.store.settings.sidebar_collapsed = false;
            self.search_open = true;
            self.search_focus = true;
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        // Arquivos soltos com um projeto aberto viram anexos da próxima mensagem; uma pasta abre "Novo projeto".
        let mut files: Vec<PathBuf> = dropped.iter().filter(|p| p.is_file()).cloned().collect();
        // Imagem colada (⌘V com uma imagem copiada): vira um PNG temporário anexado.
        let pasted: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| i.events.iter().filter_map(|e| if let egui::Event::PasteImage(img) = e { Some(img.clone()) } else { None }).collect());
        for img in pasted {
            match save_pasted_image(&img) {
                Ok(path) => files.push(path),
                Err(e) => self.toast_with(format!("Não consegui anexar a imagem colada: {e}"), ToastIcon::Error, None),
            }
        }
        if !files.is_empty()
            && self.dialog.is_none()
            && let Some(pid) = self.selected_project_id()
        {
            self.attach_paths(pid, files);
        }
        if let Some(dir) = dropped.into_iter().find(|p| p.is_dir()) {
            // O nome fica vazio: o campo sugere o nome da pasta e ele vale se nada for digitado.
            self.dialog = Some(Dialog::NewProject {
                name: String::new(),
                path: dir.display().to_string(),
                agent: AgentKind::Slim,
                autonomy: self.store.settings.default_autonomy,
                error: String::new(),
            });
        }
    }

    // ---------- sidebar ----------

    fn sidebar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.drawn.sidebar = true;
        let (bar, lights) = titlebar(ui.ctx());
        ui.horizontal(|ui| {
            ui.set_min_height(bar);
            if lights > 0.0 {
                ui.add_space(lights);
            } else {
                ui.add_space(ROW_PAD);
                wordmark(ui, &p);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, "▯", "Esconder a sidebar (⌘ B)", &p).clicked() {
                    self.store.settings.sidebar_collapsed = true;
                    self.mark_dirty();
                }
            });
        });
        if lights > 0.0 {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(ROW_PAD);
                wordmark(ui, &p);
            });
            ui.add_space(10.0);
        } else {
            ui.add_space(12.0);
        }

        let pid = self.selected_project_id();
        // Sem projeto não há onde abrir sessão nem o que buscar: as duas ações ficam apagadas.
        let has_projects = !self.store.projects.is_empty();
        let on_new = self.store.selected_session.is_none() && pid.is_some();
        const NEEDS_PROJECT: &str = "Crie um projeto primeiro: o agente trabalha na pasta dele";
        let new_clicked = ui.add_enabled_ui(has_projects, |ui| sidebar_action_key(ui, "＋", "Nova sessão", "⌘ N", &p, on_new).on_hover_text("⌘ N").on_disabled_hover_text(NEEDS_PROJECT).clicked()).inner;
        if new_clicked && let Some(pid) = pid {
            self.new_session_in(pid);
        }
        if self.search_open && has_projects {
            self.search_field(ui);
        } else if ui.add_enabled_ui(has_projects, |ui| sidebar_action_key(ui, "⌕", "Buscar", "⌘ K", &p, false).on_hover_text("⌘ K").on_disabled_hover_text(NEEDS_PROJECT).clicked()).inner {
            self.search_open = true;
            self.search_focus = true;
        }
        if sidebar_action_key(ui, "▣", "Novo projeto", "", &p, false).clicked() {
            self.open_new_project();
        }
        ui.add_space(14.0);

        let bottom_h = 52.0;
        let avail = ui.available_height() - bottom_h;
        let out = egui::ScrollArea::vertical().max_height(avail.max(80.0)).auto_shrink([false, false]).show(ui, |ui| {
            self.sidebar_lists(ui);
        });
        scroll_fades(ui, &out, p.sidebar);

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(8.0);
            let foot = ui.horizontal(|ui| {
                ui.add_space(2.0);
                // A linha da conta abre um menu (Configurações, tema, sobre); a engrenagem fica como atalho.
                let w = (ui.available_width() - 38.0).max(80.0);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Conta: {}", self.user_name)));
                let h = anim(ui, resp.id.with("hover"), resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)));
                if h > 0.0 {
                    ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h));
                }
                let c = r.left_center() + Vec2::new(19.0, 0.0);
                // Duas iniciais num disco no tom do nome (sempre o mesmo), um degrau acima da barra.
                let tone = theme::hue(theme::tag_hue(&self.user_name), &p);
                ui.painter().circle(c, 15.0, theme::raised_fill(&p), Stroke::NONE);
                ui.painter().circle(c, 15.0, tone.gamma_multiply(0.2), Stroke::new(1.0, tone.gamma_multiply(0.35)));
                ui.painter().text(c, egui::Align2::CENTER_CENTER, &self.user_initials, theme::semibold(theme::FS_CAPTION), tone);
                let short = short_name(&self.user_name);
                paint_elided(ui.painter(), r.left_center() + Vec2::new(42.0, 0.0), &short, FontId::proportional(theme::FS_UI), p.ink, r.width() - 42.0 - 28.0);
                paint_icon(ui.painter(), r.right_center() - Vec2::new(14.0, 0.0), "updown", 14.0, p.text3.lerp_to_gamma(p.ink, h));
                focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                let resp = if short != self.user_name { resp.on_hover_text(&self.user_name) } else { resp };
                egui::Popup::menu(&resp).align(egui::RectAlign::TOP_START).gap(6.0).show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    self.account_menu(ui);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "⚙", "Configurações (⌘ ,)", &p).clicked() {
                        self.dialog = Some(Dialog::Settings);
                    }
                });
            });
            ui.painter().hline(foot.response.rect.x_range(), foot.response.rect.top() - 4.0, Stroke::new(1.0, p.border));
        });
    }

    /// Menu da conta: quem está usando, Configurações, o tema (três opções) e o Sobre.
    fn account_menu(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.add_space(MENU_PAD);
            ui.add(egui::Label::new(RichText::new(&self.user_name).size(theme::FS_SMALL).color(p.text3)).truncate());
        });
        ui.add_space(2.0);
        if menu_item(ui, &p, "⚙", "Configurações", "⌘,").clicked() {
            self.dialog = Some(Dialog::Settings);
        }
        providers::hairline(ui, &p);
        let now = self.store.settings.theme;
        for (pref, glyph, label) in [(ThemePref::System, "◐", "Tema do sistema"), (ThemePref::Light, "☀", "Tema claro"), (ThemePref::Dark, "☾", "Tema escuro")] {
            if pick_row(ui, &p, Some((glyph, p.text2)), label, "", now == pref).clicked() && now != pref {
                self.store.settings.theme = pref;
                self.mark_dirty();
            }
        }
        providers::hairline(ui, &p);
        if menu_item(ui, &p, "ⓘ", "Sobre o Slim Desktop", "").clicked() {
            self.settings_tab = SettingsTab::About;
            self.dialog = Some(Dialog::Settings);
        }
    }

    /// Sessões que batem com a busca (`q` já em minúsculas). Cada sessão só é lida de novo
    /// quando muda (mensagem nova, texto chegando, título) ou quando a busca muda.
    fn search_hits(&mut self, q: &str) -> HashSet<u64> {
        if self.search_memo.0 != q {
            self.search_memo = (q.to_string(), HashMap::new());
        }
        let memo = &mut self.search_memo.1;
        let mut hits = HashSet::new();
        for s in &self.store.sessions {
            let stamp = SearchStamp { messages: s.messages.len(), updated_ms: s.updated_ms, title: s.title.clone() };
            let hit = match memo.get(&s.id) {
                Some((was, m)) if *was == stamp => m.is_some(),
                _ => {
                    let m = store::session_match(s, q);
                    let hit = m.is_some();
                    memo.insert(s.id, (stamp, m));
                    hit
                }
            };
            if hit {
                hits.insert(s.id);
            }
        }
        hits
    }

    /// Sessões que a busca da sidebar mostra (texto e filtro juntos); `None` sem busca nem filtro.
    fn search_shown(&mut self) -> Option<HashSet<u64>> {
        let q = self.search.trim().to_lowercase();
        let filter = self.search_filter.filter(|_| self.search_open);
        if q.is_empty() && filter.is_none() {
            return None;
        }
        let hits = (!q.is_empty()).then(|| self.search_hits(&q));
        let pid = self.selected_project_id();
        let ids = self
            .store
            .sessions
            .iter()
            .filter(|s| hits.as_ref().is_none_or(|h| h.contains(&s.id)))
            .filter(|s| match filter {
                None => true,
                Some(SearchFilter::Running) => self.busy(s.id),
                Some(SearchFilter::Unread) => s.unread,
                Some(SearchFilter::Project) => Some(s.project_id) == pid,
            })
            .map(|s| s.id)
            .collect();
        Some(ids)
    }

    /// O trecho da mensagem onde a sessão bate com a busca atual (nada se bateu no título).
    fn search_snippet(&self, id: u64) -> Option<&str> {
        if self.search.trim().is_empty() {
            return None;
        }
        self.search_memo.1.get(&id).and_then(|(_, m)| m.as_ref()).and_then(|m| m.as_deref())
    }

    /// Busca na sidebar: a própria linha "Buscar" vira o campo, com a contagem e o "×".
    /// Esc limpa o texto; com o campo vazio, fecha.
    fn search_field(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let found = self.search_shown().map(|s| s.len());
        let edit_id = Id::unique("sidebar-search");
        let focused = ui.memory(|m| m.has_focus(edit_id));
        let mut close = false;
        egui::Frame::new()
            .fill(p.raised)
            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
            .stroke(Stroke::new(1.0, if focused { p.border_strong } else { p.border }))
            .inner_margin(Margin { left: ROW_PAD as i8, right: 4, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (ir, _) = ui.allocate_exact_size(Vec2::new(14.0, 28.0), Sense::hover());
                    paint_icon(ui.painter(), ir.center(), "⌕", 14.0, if focused { p.ink } else { p.text2 });
                    let right_w = 26.0 + found.map_or(0.0, |_| 74.0);
                    let r = ui.add(
                        TextEdit::singleline(&mut self.search)
                            .id(edit_id)
                            .hint_text(RichText::new("Buscar nas sessões").color(p.text3))
                            .frame(egui::Frame::NONE)
                            .desired_width((ui.available_width() - right_w).max(60.0))
                            .min_size(Vec2::new(0.0, 28.0))
                            .font(FontId::proportional(theme::FS_UI))
                            .align(egui::Align2::LEFT_CENTER),
                    );
                    if std::mem::take(&mut self.search_focus) {
                        r.request_focus();
                    }
                    if r.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
                        if self.search.is_empty() {
                            close = true;
                        } else {
                            self.search.clear();
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "✕", "Fechar a busca (Esc)", &p).clicked() {
                            close = true;
                        }
                        if let Some(n) = found {
                            let text = match n {
                                0 => "nada".to_string(),
                                1 => "1 sessão".to_string(),
                                n => format!("{n} sessões"),
                            };
                            ui.label(RichText::new(text).size(theme::FS_CAPTION).color(p.text3));
                        }
                    });
                });
            });
        // Filtros: um de cada vez; clicar no que está ligado desliga.
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            ui.add_space(2.0);
            for (f, label) in [(SearchFilter::Running, "Rodando"), (SearchFilter::Unread, "Não lidas"), (SearchFilter::Project, "Deste projeto")] {
                let on = self.search_filter == Some(f);
                if filter_chip(ui, label, on, &p).clicked() {
                    self.search_filter = if on { None } else { Some(f) };
                }
            }
        });
        ui.add_space(4.0);
        if close {
            self.search_open = false;
            self.search.clear();
            self.search_filter = None;
        }
    }

    fn sidebar_lists(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let q = self.search.trim().to_lowercase();
        let now = store::now_ms();
        let allowed = self.search_shown();
        let searching = allowed.is_some();
        let filtered = searching && self.search_filter.is_some();
        let shown = |id: u64| allowed.as_ref().is_none_or(|h| h.contains(&id));

        #[derive(Default)]
        struct ProjBucket {
            last_ms: u64,
            has_any: bool,
            count: usize,
            any_running: bool,
            any_attention: bool,
            any_unread: bool,
            session_indices: Vec<usize>,
        }
        let proj_idx: HashMap<u64, usize> = self.store.projects.iter().enumerate().map(|(i, pr)| (pr.id, i)).collect();
        let mut buckets: Vec<ProjBucket> = (0..self.store.projects.len()).map(|_| ProjBucket::default()).collect();
        let mut pinned: Vec<(u64, u64)> = Vec::new();
        let mut archived: Vec<u64> = Vec::new();
        for (idx, s) in self.store.sessions.iter().enumerate() {
            let pi = proj_idx.get(&s.project_id).copied();
            if let Some(pi) = pi {
                let b = &mut buckets[pi];
                b.last_ms = if b.has_any { b.last_ms.max(s.updated_ms) } else { s.updated_ms };
                b.has_any = true;
            }
            if !shown(s.id) {
                continue;
            }
            if s.archived {
                archived.push(s.id);
                continue;
            }
            if s.pinned {
                pinned.push((s.id, s.updated_ms));
                continue;
            }
            if let Some(pi) = pi {
                let b = &mut buckets[pi];
                b.count += 1;
                b.any_running |= self.busy(s.id);
                b.any_attention |= self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id);
                b.any_unread |= s.unread;
                if !self.store.projects[pi].collapsed || searching {
                    b.session_indices.push(idx);
                }
            }
        }
        pinned.sort_by_key(|&(_, t)| std::cmp::Reverse(t));
        if !pinned.is_empty() {
            section_label(ui, "Fixadas", &p);
            for (id, _) in pinned {
                self.session_row(ui, id, now);
            }
            // 20 px antes de cada rótulo de seção (com os 6 do egui): os grupos se separam.
            ui.add_space(14.0);
        }

        if self.store.projects.is_empty() {
            // Sem projetos, a escolha da pasta fica no centro da janela (e soltar uma pasta em
            // qualquer lugar também cria o projeto): aqui só o que vai aparecer.
            ui.horizontal(|ui| {
                ui.add_space(ROW_PAD);
                ui.add(egui::Label::new(RichText::new("Seus projetos e as sessões de cada um aparecem aqui.").size(theme::FS_SMALL).color(p.text3)).wrap());
            });
            return;
        }
        let (rect, resp) = section_label(ui, "Projetos", &p);
        // A ordem ativa fica discreta à vista, na coluna dos atalhos e dos pontos das sessões; o "+"
        // e o destaque total surgem ao passar o mouse, ao lado dela.
        let ht = anim(ui, resp.id.with("hover"), ui.rect_contains_pointer(rect));
        let sort = egui::Rect::from_center_size(rect.right_center() - Vec2::new(14.0, 0.0), Vec2::splat(22.0));
        let plus = egui::Rect::from_center_size(rect.right_center() - Vec2::new(38.0, 0.0), Vec2::splat(22.0));
        let r_plus = ui.interact(plus, Id::unique("projects-plus"), Sense::click()).on_hover_text("Novo projeto");
        let (g, tip, next) = match self.store.settings.sort {
            SortOrder::Recent => ("⏱", "Ordem: mais recentes (clique para alfabética)", SortOrder::Alphabetical),
            SortOrder::Alphabetical => ("A–Z", "Ordem: alfabética (clique para manual)", SortOrder::Manual),
            SortOrder::Manual => ("☰", "Ordem: manual (clique para recentes)", SortOrder::Recent),
        };
        let r_sort = ui.interact(sort, Id::unique("projects-sort"), Sense::click()).on_hover_text(tip);
        if r_sort.hovered() {
            ui.painter().rect_filled(r_sort.rect, CornerRadius::same(theme::RADIUS_S), p.border);
        }
        let sort_alpha = 0.45 + 0.55 * ht;
        paint_glyph(ui.painter(), r_sort.rect, g, (if r_sort.hovered() { p.ink } else { p.text3 }).gamma_multiply(sort_alpha));
        if ht > 0.0 {
            if r_plus.hovered() {
                ui.painter().rect_filled(r_plus.rect, CornerRadius::same(theme::RADIUS_S), p.border);
            }
            paint_glyph(ui.painter(), r_plus.rect, "＋", (if r_plus.hovered() { p.ink } else { p.text3 }).gamma_multiply(ht));
        }
        if r_plus.clicked() {
            self.open_new_project();
        }
        if r_sort.clicked() {
            self.store.settings.sort = next;
            self.mark_dirty();
        }
        let any_open = self.store.projects.iter().any(|pr| !pr.collapsed);
        resp.context_menu(|ui| {
            ui.set_width(ACTION_MENU_W);
            if menu_item(ui, &p, "＋", "Novo projeto", "").clicked() {
                self.open_new_project();
            }
            if menu_item(ui, &p, if any_open { "⌃" } else { "⌄" }, if any_open { "Recolher todos os projetos" } else { "Expandir todos os projetos" }, "").clicked() {
                for pr in &mut self.store.projects {
                    pr.collapsed = any_open;
                }
                self.mark_dirty();
            }
        });

        let sort_order = self.store.settings.sort;
        let mut order: Vec<usize> = (0..self.store.projects.len()).collect();
        match sort_order {
            SortOrder::Recent => order.sort_by_cached_key(|&i| {
                let last = if buckets[i].has_any { buckets[i].last_ms } else { self.store.projects[i].created_ms };
                std::cmp::Reverse(last)
            }),
            SortOrder::Alphabetical => order.sort_by_cached_key(|&i| self.store.projects[i].name.to_lowercase()),
            SortOrder::Manual => {}
        }
        let mut drop_slot: Option<usize> = None;
        let pointer_y = ui.input(|i| i.pointer.interact_pos()).map(|pos| pos.y);
        let mut row_rects: Vec<(u64, egui::Rect)> = Vec::with_capacity(order.len());
        for pi in order {
            let b = &mut buckets[pi];
            if searching && b.count == 0 && (filtered || !self.store.projects[pi].name.to_lowercase().contains(&q)) {
                continue;
            }
            let proj = self.store.projects[pi].clone();
            let sessions: Vec<u64> = if !proj.collapsed || searching {
                if b.session_indices.len() > 1 {
                    match sort_order {
                        SortOrder::Recent | SortOrder::Manual => b.session_indices.sort_by(|&a, &c| self.store.sessions[c].updated_ms.cmp(&self.store.sessions[a].updated_ms)),
                        SortOrder::Alphabetical => b.session_indices.sort_by_cached_key(|&i| self.store.sessions[i].title.to_lowercase()),
                    }
                }
                let raw: Vec<u64> = b.session_indices.iter().map(|&idx| self.store.sessions[idx].id).collect();
                // Os agentes de um swarm ficam logo abaixo do coordenador deles.
                let mut swarm_map: HashMap<u64, (String, bool)> = HashMap::new();
                for &idx in &b.session_indices {
                    let s = &self.store.sessions[idx];
                    if let Some(l) = s.swarm.as_ref() {
                        swarm_map.insert(s.id, (l.id.clone(), l.member == crate::swarm::mentions::COORDINATOR));
                    }
                }
                if swarm_map.is_empty() {
                    raw
                } else {
                    swarm_panel::agents_under_coordinator(&raw, |id| swarm_map.get(&id).cloned())
                }
            } else {
                Vec::new()
            };
            let r = self.project_row(ui, &proj, (b.any_running, b.any_attention, b.any_unread, b.count));
            row_rects.push((proj.id, r));
            providers::reveal(ui, Id::unique(("proj-sessions", proj.id)), !proj.collapsed || searching, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for id in &sessions {
                    self.session_row(ui, *id, now);
                }
                if b.count == 0 && !searching {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.add_space(ROW_PAD);
                        if text_link(ui, "Nenhuma sessão. Começar uma", 12.5, &p).clicked() {
                            self.new_session_in(proj.id);
                        }
                    });
                }
            });
            ui.add_space(10.0);
        }
        // Reordenação manual por arraste: linha guia e aplicação ao soltar.
        if let Some(drag_id) = self.drag_project {
            if let Some(py) = pointer_y && !row_rects.is_empty() {
                let mut target_store_idx = self.store.projects.len().saturating_sub(1);
                let mut line_y = row_rects.last().map_or(0.0, |(_, r)| r.bottom() + 2.0);
                let mut line_x = row_rects[0].1.x_range();
                for (k, (pid, r)) in row_rects.iter().enumerate() {
                    if py < r.center().y {
                        line_y = r.top() - 2.0;
                        line_x = r.x_range();
                        target_store_idx = self.store.projects.iter().position(|p| p.id == *pid).unwrap_or(k);
                        break;
                    }
                    if k + 1 == row_rects.len() {
                        target_store_idx = self.store.projects.iter().position(|p| p.id == *pid).unwrap_or(k);
                    }
                }
                drop_slot = Some(target_store_idx);
                ui.painter().hline(line_x, line_y, Stroke::new(2.0, p.accent));
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.drag_project = None;
                if let Some(to) = drop_slot {
                    self.store.move_project_to(drag_id, to);
                    self.store.settings.sort = SortOrder::Manual;
                    self.mark_dirty();
                }
            }
        }

        if !archived.is_empty() {
            ui.add_space(8.0);
            let caret = ic(if self.show_archived { "⌄" } else { "›" });
            ui.horizontal(|ui| {
                ui.add_space(ROW_PAD);
                if text_link(ui, &format!("Arquivadas ({})  {caret}", archived.len()), 12.5, &p).clicked() {
                    self.show_archived = !self.show_archived;
                }
            });
            providers::reveal(ui, Id::unique("arquivadas"), self.show_archived, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for id in &archived {
                    self.session_row(ui, *id, now);
                }
            });
        }
    }

    fn project_row(&mut self, ui: &mut Ui, proj: &Project, status: (bool, bool, bool, usize)) -> egui::Rect {
        let p = self.palette;
        self.drawn.project_rows += 1;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, !proj.collapsed, &proj.name));
        if resp.drag_started() {
            self.drag_project = Some(proj.id);
        }
        let dragging_this = self.drag_project == Some(proj.id);
        let hovered = ui.rect_contains_pointer(rect) && self.drag_project.is_none();
        let menu_id = Id::unique(("proj-menu", proj.id));
        // Com o menu aberto a linha continua marcada: fica claro de qual projeto ele é.
        let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id) || resp.context_menu_opened();
        let ht = anim(ui, resp.id.with("hover"), hovered || menu_open || dragging_this);
        if ht > 0.0 {
            ui.painter().rect_filled(rect, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(ht));
        }
        let painter = ui.painter();
        // O projeto é um título de seção: o nome, pequeno e cinza, depois de um ponto no tom do
        // projeto (o mesmo no caminho do topo), que ajuda a achá-lo de relance.
        let name_color = p.text3.lerp_to_gamma(p.text2, ht);
        painter.circle_filled(rect.left_center() + Vec2::new(ROW_PAD + 3.5, 0.0), 3.5, project_tone(proj, &p));
        let name_x = ROW_PAD + PROJECT_DOT_W;
        let name_r = paint_elided(painter, rect.left_center() + Vec2::new(name_x, 0.0), &proj.name, FontId::proportional(theme::FS_SMALL), name_color, rect.width() - name_x - 72.0);
        // A seta fica sempre ao lado do nome e gira ao recolher/abrir.
        let open = anim(ui, resp.id.with("open"), !proj.collapsed);
        paint_chevron(painter, name_r.right_center() + Vec2::new(9.0, 0.5), open, name_color);
        // Recolhido: mostra estado vivo (rodando / esperando / não lida / contagem) quando o mouse não está em cima.
        let (any_running, any_attention, any_unread, count) = status;
        if proj.collapsed && ht < 1.0 {
            let fade = 1.0 - ht;
            let mut rx = rect.right() - 12.0;
            if any_running {
                spinner(ui, egui::pos2(rx, rect.center().y), 3.6, p.text2.gamma_multiply(fade));
                rx -= 14.0;
            } else if any_attention {
                ui.painter().circle_filled(egui::pos2(rx, rect.center().y), 3.0, p.warning.gamma_multiply(fade));
                rx -= 12.0;
            } else if any_unread {
                ui.painter().circle_filled(egui::pos2(rx, rect.center().y), 3.0, p.info.gamma_multiply(fade));
                rx -= 12.0;
            }
            if count > 0 {
                ui.painter().text(egui::pos2(rx, rect.center().y), egui::Align2::RIGHT_CENTER, count.to_string(), FontId::proportional(theme::FS_CAPTION), p.text3.gamma_multiply(fade * 0.8));
            }
        }

        // Ações que surgem ao passar o mouse: nova sessão e menu do projeto.
        let plus = egui::Rect::from_center_size(rect.right_center() - Vec2::new(14.0, 0.0), Vec2::splat(22.0));
        let dots = egui::Rect::from_center_size(rect.right_center() - Vec2::new(38.0, 0.0), Vec2::splat(22.0));
        let mut new_clicked = false;
        let mut open_menu = false;
        let mut hot = [false; 2];
        if hovered {
            let r_plus = ui.interact(plus, Id::unique(("proj-plus", proj.id)), Sense::click()).on_hover_text("Nova sessão neste projeto");
            let r_dots = ui.interact(dots, Id::unique(("proj-dots", proj.id)), Sense::click()).on_hover_text("Opções do projeto");
            hot = [r_plus.hovered(), r_dots.hovered()];
            new_clicked = r_plus.clicked();
            open_menu = r_dots.clicked();
        }
        if ht > 0.0 && !dragging_this {
            for (k, (r, g)) in [(plus, "＋"), (dots, "⋯")].into_iter().enumerate() {
                if hot[k] {
                    ui.painter().rect_filled(r, CornerRadius::same(theme::RADIUS_S), p.border);
                }
                paint_glyph(ui.painter(), r, g, (if hot[k] { p.ink } else { p.text2 }).gamma_multiply(ht));
            }
        }
        focus_ring(ui, &resp, rect, theme::ROW_RADIUS, &p);
        if new_clicked {
            self.new_session_in(proj.id);
        } else if resp.clicked() && !open_menu {
            if let Some(pr) = self.store.project_mut(proj.id) {
                pr.collapsed = !pr.collapsed;
            }
            self.mark_dirty();
        }
        egui::Popup::new(menu_id, ui.ctx().clone(), rect, ui.layer_id())
            .open_memory(open_menu.then_some(egui::SetOpenCommand::Toggle))
            .align(egui::RectAlign::BOTTOM_END)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| {
                ui.set_width(ACTION_MENU_W);
                self.project_menu(ui, proj);
            });
        resp.on_hover_text(agent::short_path(&proj.path)).context_menu(|ui| {
            ui.set_width(ACTION_MENU_W);
            self.project_menu(ui, proj);
        });
        rect
    }

    fn project_menu(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.palette;
        ui.spacing_mut().item_spacing.y = 2.0;
        if menu_item(ui, &p, "＋", "Nova sessão", "⌘N").clicked() {
            self.new_session_in(proj.id);
        }
        if menu_item(ui, &p, "✏", "Editar projeto", "").clicked() {
            self.dialog = Some(Dialog::EditProject {
                id: proj.id,
                name: proj.name.clone(),
                path: proj.path.display().to_string(),
                agent: proj.agent,
                model: proj.model.clone(),
                autonomy: proj.autonomy,
                error: String::new(),
            });
        }
        if menu_item(ui, &p, "📂", "Abrir pasta no Finder", "").clicked() {
            open_in_file_manager(&proj.path);
        }
        if menu_item(ui, &p, "◫", "Abrir painel do projeto", "").clicked() {
            self.store.settings.show_workspace = true;
            if let Some(s) = self.store.project_sessions(proj.id, "", false).first().map(|s| s.id) {
                self.select_session(s);
            }
            self.mark_dirty();
        }
        providers::hairline(ui, &p);
        if menu_item(ui, &p, "⌃", "Mover para cima", "").clicked() {
            self.store.move_project(proj.id, -1);
            self.store.settings.sort = SortOrder::Manual;
            self.mark_dirty();
        }
        if menu_item(ui, &p, "⌄", "Mover para baixo", "").clicked() {
            self.store.move_project(proj.id, 1);
            self.store.settings.sort = SortOrder::Manual;
            self.mark_dirty();
        }
        providers::hairline(ui, &p);
        if menu_danger(ui, &p, "🗑", "Remover da lista").clicked() {
            self.dialog = Some(Dialog::RemoveProject { id: proj.id });
        }
    }

    /// Linha da sessão. Uma sessão recém-criada entra crescendo; uma arquivada sai encolhendo.
    fn session_row(&mut self, ui: &mut Ui, id: u64, now: u64) {
        let Some(created) = self.store.session(id).map(|s| s.created_ms) else { return };
        let reduce = self.store.settings.reduce_motion;
        let started = now.saturating_sub(self.clock0.elapsed().as_millis() as u64);
        let grow = if reduce || created < started { 1.0 } else { (now.saturating_sub(created) as f64 / 1000.0 / ROW_ANIM_S).min(1.0) as f32 };
        let shrink = self.archiving.get(&id).map_or(1.0, |at| (1.0 - (self.now_s() - at) / ROW_ANIM_S).clamp(0.0, 1.0) as f32);
        let f = egui::emath::easing::cubic_out(grow) * egui::emath::easing::cubic_in_out(shrink);
        if f >= 1.0 {
            self.session_row_body(ui, id, now, 1.0);
            return;
        }
        ui.ctx().request_repaint();
        let base = if self.store.settings.two_line_rows || self.search_snippet(id).is_some() { 44.0 } else { 30.0 };
        ui.scope(|ui| {
            let clip = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), base * f));
            ui.set_clip_rect(clip.intersect(ui.clip_rect()));
            ui.multiply_opacity(f);
            self.session_row_body(ui, id, now, f);
        });
    }

    fn session_row_body(&mut self, ui: &mut Ui, id: u64, now: u64, scale: f32) {
        let p = self.palette;
        let Some(s) = self.store.session(id) else { return };
        let (title, at, unread, is_archived) = (s.title.clone(), s.updated_ms, s.unread, s.archived);
        let last_error = s.messages.last().is_some_and(|m| matches!(m, Msg::Status { is_error: true, .. }));
        self.drawn.session_rows += 1;
        let selected = self.store.selected_session == Some(id);
        let running = self.busy(id);
        // Achada pela busca dentro de uma mensagem: a segunda linha mostra o trecho.
        let snippet = self.search_snippet(id).map(str::to_owned);
        let two = self.store.settings.two_line_rows || snippet.is_some();
        let h = if two { 44.0 } else { 30.0 };
        let (alloc, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h * scale), Sense::click());
        // Durante a animação a linha ocupa menos altura; o desenho segue no tamanho cheio, cortado.
        let row = egui::Rect::from_min_size(alloc.min, Vec2::new(alloc.width(), h));
        let hovered = ui.rect_contains_pointer(row);
        let menu_id = Id::unique(("sess-menu", id));
        // Com o menu aberto a linha continua marcada: fica claro de qual sessão ele é.
        let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id) || resp.context_menu_opened();
        let ht = anim(ui, resp.id.with("hover"), hovered || menu_open);
        let sel_t = anim(ui, resp.id.with("sel"), selected);
        // A escolhida sobe um degrau suavemente (sombra e fio de luz); o mouse só clareia o fundo.
        if ht > 0.0 && sel_t < 1.0 {
            ui.painter().rect_filled(row, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(ht * (1.0 - sel_t)));
        }
        if sel_t > 0.0 {
            for mut sh in theme::raised(row, theme::ROW_RADIUS, &p) {
                if sel_t < 1.0 {
                    fade_shape(&mut sh, sel_t);
                }
                ui.painter().add(sh);
            }
        }
        let title_y = if two { row.top() + 14.0 } else { row.center().y };
        // Agente de swarm: recuado, com fio guia e bolinha de estado antes do nome.
        let agent = self.swarm_agent_state(id);
        let x0 = match agent {
            Some(st) => {
                ui.painter().vline(row.left() + ROW_PAD + 3.0, row.y_range(), Stroke::new(1.0, p.border));
                swarm_panel::paint_state_dot(ui.painter(), egui::pos2(row.left() + ROW_PAD + 14.0, title_y), 3.6, st, &p, Color32::TRANSPARENT);
                row.left() + ROW_PAD + 25.0
            }
            None => row.left() + ROW_PAD,
        };
        // O leitor de tela diz o estado do agente junto do nome ("@backend, precisa de você").
        let spoken = match agent {
            Some(st) => format!("{title}, {}", swarm_panel::state_label(st).to_lowercase()),
            None => title.clone(),
        };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &spoken));
        let color = if selected || unread || running { p.ink } else { p.text2.lerp_to_gamma(p.ink, ht) };
        let q = self.search.trim();
        let title_trail = if is_archived && hovered { 50.0 } else { 26.0 };
        paint_match(ui.painter(), egui::pos2(x0, title_y), &title, q, FontId::proportional(theme::FS_UI), color, search_mark(&p), row.right() - title_trail - x0);
        // À direita: trabalhando / não lida. Ao passar o mouse dá lugar ao "⋯" (e desarquivar rápido se arquivada).
        let ind = egui::pos2(row.right() - 14.0, title_y);
        if ht < 1.0 {
            if running {
                spinner(ui, ind, 4.0, p.text2.gamma_multiply(1.0 - ht));
            } else if unread {
                ui.painter().circle_filled(ind, 3.5, p.info.gamma_multiply(1.0 - ht));
            }
        }
        let dots = egui::Rect::from_center_size(ind, Vec2::splat(22.0));
        let unarch = egui::Rect::from_center_size(ind - Vec2::new(24.0, 0.0), Vec2::splat(22.0));
        let mut open_menu = false;
        let mut unarch_clicked = false;
        let mut dots_hot = false;
        let mut unarch_hot = false;
        if hovered {
            let r = ui.interact(dots, Id::unique(("sess-dots", id)), Sense::click()).on_hover_text("Opções da sessão");
            dots_hot = r.hovered();
            open_menu = r.clicked();
            if is_archived {
                let ru = ui.interact(unarch, Id::unique(("sess-unarch", id)), Sense::click()).on_hover_text("Desarquivar");
                unarch_hot = ru.hovered();
                unarch_clicked = ru.clicked();
            }
        }
        if ht > 0.0 {
            if dots_hot {
                ui.painter().rect_filled(dots, CornerRadius::same(theme::RADIUS_S), p.border);
            }
            paint_glyph(ui.painter(), dots, "⋯", (if dots_hot { p.ink } else { p.text2 }).gamma_multiply(ht));
            if is_archived {
                if unarch_hot {
                    ui.painter().rect_filled(unarch, CornerRadius::same(theme::RADIUS_S), p.border);
                }
                paint_glyph(ui.painter(), unarch, "🗄", (if unarch_hot { p.ink } else { p.text3 }).gamma_multiply(ht));
            }
        }
        focus_ring(ui, &resp, row, theme::ROW_RADIUS, &p);
        if two {
            let y = row.top() + 32.0;
            // Trabalhando: o que o agente faz agora ("Editando app.rs"), quando dá para dizer.
            if let Some(snip) = &snippet {
                paint_match(ui.painter(), egui::pos2(x0, y), snip, q, FontId::proportional(theme::FS_SMALL), p.text3, search_mark(&p), row.right() - x0 - 30.0);
            }
            let status = if snippet.is_some() {
                String::new()
            } else if running {
                self.store.session(id).and_then(|s| activity_label(&s.messages)).unwrap_or_else(|| "Trabalhando".to_string())
            } else if last_error {
                format!("Com erro, {}", store::relative_time(at, now))
            } else {
                store::relative_time(at, now)
            };
            // Toda sessão é local: o ícone só aparece quando diz algo (erro).
            let mut x = x0;
            if last_error && !running {
                paint_icon(ui.painter(), egui::pos2(x0 + 6.0, y), "alert", 12.0, p.danger);
                x += 17.0;
            }
            paint_elided(ui.painter(), egui::pos2(x, y), &status, FontId::proportional(theme::FS_SMALL), p.text3, row.right() - x - 30.0);
        }
        let resp = resp.on_hover_text(&title);
        if unarch_clicked {
            self.toggle_archive(id);
        } else if resp.clicked() && !open_menu {
            self.select_session(id);
        }
        // O menu só é montado quando abre (são muitas linhas na lista).
        if open_menu || egui::Popup::is_id_open(ui.ctx(), menu_id) {
            egui::Popup::new(menu_id, ui.ctx().clone(), dots, ui.layer_id())
                .open_memory(open_menu.then_some(egui::SetOpenCommand::Toggle))
                .align(egui::RectAlign::BOTTOM_END)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
                .show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    self.session_menu(ui, id);
                });
        }
        resp.context_menu(|ui| {
            ui.set_width(ACTION_MENU_W);
            self.session_menu(ui, id);
        });
    }

    fn session_menu(&mut self, ui: &mut Ui, id: u64) {
        let p = self.palette;
        let Some(s) = self.store.session(id) else { return };
        let (pinned, archived, unread, aid) = (s.pinned, s.archived, s.unread, s.agent_session.clone());
        ui.spacing_mut().item_spacing.y = 2.0;
        if menu_item(ui, &p, "✏", "Renomear", "⌘R").clicked() {
            self.rename_session(id);
        }
        if menu_item(ui, &p, "📌", if pinned { "Desafixar" } else { "Fixar" }, "⌘⇧P").clicked() {
            self.toggle_pin(id);
        }
        if menu_item(ui, &p, "🗄", if archived { "Desarquivar" } else { "Arquivar" }, "⌘⇧A").clicked() {
            self.toggle_archive(id);
        }
        if menu_item(ui, &p, if unread { "ok" } else { "dot-ring" }, if unread { "Marcar como lida" } else { "Marcar como não lida" }, "").clicked() {
            if let Some(s) = self.store.session_mut(id) {
                s.unread = !unread;
            }
            self.mark_dirty();
        }
        if let Some(aid) = aid
            && menu_item(ui, &p, "⧉", "Copiar ID da conversa do agente", "").clicked()
        {
            ui.ctx().copy_text(aid);
            self.toast_with("ID copiado.", ToastIcon::Ok, None);
        }
        providers::hairline(ui, &p);
        if menu_danger(ui, &p, "🗑", "Excluir").clicked() {
            self.dialog = Some(Dialog::DeleteSession { id });
        }
    }

    /// Menu "…" do cabeçalho: o que se faz com a conversa aberta e com a pasta dela, e depois
    /// as mesmas opções do menu da sessão na sidebar.
    fn conversation_menu(&mut self, ui: &mut Ui, id: u64) {
        let p = self.palette;
        let Some(s) = self.store.session(id) else { return };
        let path = self.store.project(s.project_id).map(|pr| pr.path.clone());
        ui.spacing_mut().item_spacing.y = 2.0;
        if menu_item(ui, &p, "📄", "Copiar conversa em Markdown", "").clicked() {
            let md = conversation_markdown(s);
            ui.ctx().copy_text(md);
            self.toast_with("Conversa copiada.", ToastIcon::Ok, None);
        }
        if let Some(path) = path {
            if menu_item(ui, &p, "📂", "Abrir pasta no Finder", "").clicked() {
                open_in_file_manager(&path);
            }
            if menu_item(ui, &p, "⧉", "Copiar caminho da pasta", "").clicked() {
                ui.ctx().copy_text(path.display().to_string());
                self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
            }
        }
        providers::hairline(ui, &p);
        self.session_menu(ui, id);
    }

    fn rename_session(&mut self, id: u64) {
        if let Some(title) = self.store.session(id).map(|s| s.title.clone()) {
            self.dialog = Some(Dialog::RenameSession { id, title });
        }
    }

    fn toggle_pin(&mut self, id: u64) {
        if let Some(s) = self.store.session_mut(id) {
            s.pinned = !s.pinned;
            self.mark_dirty();
        }
    }

    fn toggle_archive(&mut self, id: u64) {
        let reduce = self.store.settings.reduce_motion;
        let Some(s) = self.store.session_mut(id) else { return };
        if s.archived {
            s.archived = false;
            self.mark_dirty();
            return;
        }
        // A linha encolhe primeiro (finish_archiving marca como arquivada no fim); com animações
        // reduzidas, arquiva na hora.
        if reduce {
            s.archived = true;
            self.mark_dirty();
        } else {
            self.archiving.insert(id, self.now_s());
        }
        self.toast_with("Sessão arquivada.", ToastIcon::Ok, Some(("Desfazer", ToastAction::Unarchive(id))));
    }

    /// Desfaz o arquivamento, mesmo se a linha ainda estiver encolhendo.
    /// "Desfazer" do aviso de troca de provedor: o Slim volta ao provedor de antes e o projeto
    /// ao modelo de antes. Se o provedor não voltar, o projeto fica como está (senão o modelo
    /// iria para o provedor errado).
    fn restore_model(&mut self, pid: u64, agent: AgentKind, model: String, provider: String, effort: String, active: Option<slim_tui::api::LoginProvider>) {
        if let Some(prev) = active
            && self.accounts.active != Some(prev)
        {
            self.accounts.use_provider(prev);
            if self.accounts.active != Some(prev) {
                self.toast_with(format!("Não consegui voltar para {}.", crate::accounts::meta(prev).name), ToastIcon::Error, None);
                return;
            }
        }
        if let Some(pr) = self.store.project_mut(pid) {
            pr.agent = agent;
            pr.model = model;
            pr.provider = provider;
            pr.effort = effort;
        }
        self.mark_dirty();
    }

    fn undo_archive(&mut self, id: u64) {
        self.archiving.remove(&id);
        if let Some(s) = self.store.session_mut(id) {
            s.archived = false;
        }
        self.mark_dirty();
    }

    /// Arquiva de vez as sessões cuja linha já terminou de encolher.
    fn finish_archiving(&mut self, now: f64) {
        if self.archiving.is_empty() {
            return;
        }
        let done: Vec<u64> = self.archiving.iter().filter(|(_, at)| now - **at >= ROW_ANIM_S).map(|(id, _)| *id).collect();
        for id in done {
            self.archiving.remove(&id);
            if let Some(s) = self.store.session_mut(id) {
                s.archived = true;
            }
            self.mark_dirty();
        }
    }

    /// Entrada dos menus flutuantes: crescem de 96 % para 100 % a partir do centro em 140 ms,
    /// junto com o esmaecimento que o egui já faz. Diálogos e avisos têm a entrada própria.
    fn animate_popups(&mut self, ctx: &egui::Context) {
        if self.store.settings.reduce_motion {
            return;
        }
        let now = ctx.input(|i| i.time);
        let screen = ctx.content_rect();
        let dialog = Id::unique("dialog");
        let layers: Vec<egui::LayerId> = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().filter(|l| l.order == egui::Order::Foreground).collect());
        let mut seen = HashMap::new();
        for layer in layers {
            if layer.id == dialog || layer.id == Id::unique("dialog-exit") || self.toast_layers.contains(&layer.id) {
                continue;
            }
            let Some(rect) = ctx.memory(|m| m.area_rect(layer.id)) else { continue };
            // Fundos de tela cheia (o escurecido dos diálogos) não animam.
            if rect.width() > screen.width() * 0.8 || rect.height() > screen.height() * 0.8 {
                continue;
            }
            // O menu cresce a partir de onde foi aberto: o ponto da borda dele mais perto do clique
            // (o botão que o abriu fica em cima, embaixo ou ao lado; um menu de contexto, no ponteiro).
            let (since, pivot) = self.popup_seen.get(&layer.id).copied().unwrap_or_else(|| (now, ctx.input(|i| i.pointer.interact_pos()).map_or(rect.center_top(), |at| rect.clamp(at))));
            seen.insert(layer.id, (since, pivot));
            let t = ((now - since) / POPUP_ANIM_S).min(1.0) as f32;
            if t < 1.0 {
                let scale = 0.96 + 0.04 * egui::emath::easing::cubic_out(t);
                let tr = egui::emath::TSTransform::new(pivot.to_vec2() * (1.0 - scale), scale);
                ctx.transform_layer_shapes_after_rounding(layer, tr);
                ctx.request_repaint();
            }
        }
        self.popup_seen = seen;
    }

    pub fn open_settings(&mut self) {
        self.dialog = Some(Dialog::Settings);
    }

    /// Só para a foto de conferência: abre as Configurações numa aba pelo nome.
    /// Checagens automáticas (foto e autoteste) nunca leem o login de verdade nem falam com provedores.
    pub fn use_demo_accounts(&mut self) {
        self.accounts = crate::accounts::Accounts::demo("");
    }

    pub fn demo_settings(&mut self, tab: &str) {
        self.settings_tab = match tab {
            "providers" => SettingsTab::Providers,
            "projects" => SettingsTab::Projects,
            "about" => SettingsTab::About,
            _ => SettingsTab::General,
        };
        self.open_settings();
    }

    pub fn open_new_project(&mut self) {
        self.dialog = Some(Dialog::NewProject {
            name: String::new(),
            path: String::new(),
            agent: AgentKind::Slim,
            autonomy: self.store.settings.default_autonomy,
            error: String::new(),
        });
    }

    // ---------- conversa ----------

    fn chat_column(&mut self, ui: &mut Ui) {
        let sid = self.store.selected_session.filter(|s| self.store.session(*s).is_some());
        let Some(sid) = sid else {
            self.new_session_screen(ui);
            return;
        };
        self.header(ui, Some(sid));
        self.find_bar(ui);
        // Altura do campo medida no quadro anterior: ele cresce com o texto e vira duas linhas na coluna estreita.
        let h_id = Id::unique("composer-height");
        let composer_h = ui.data(|d| d.get_temp::<f32>(h_id)).unwrap_or(80.0) + 28.0;
        let transcript_h = (ui.available_height() - composer_h).max(80.0);
        let full = ui.available_width();
        let col = (full - 48.0).min(theme::TRANSCRIPT_MAX);
        let side = ((full - col) / 2.0).max(16.0);
        // Ao trocar de sessão a conversa aparece suavemente, subindo alguns pixels.
        let t = self.view_t(ui.ctx());
        // Com o agente escrevendo, a conversa desce suavemente atrás do texto (em vez de pular),
        // enquanto a pessoa estiver no fim. Rolar para cima pausa; voltar ao fim retoma.
        let follow_id = Id::unique(("segue-o-fim", sid));
        let smooth = self.runs.contains_key(&sid) && !self.store.settings.reduce_motion;
        let follow = smooth && ui.data(|d| d.get_temp::<bool>(follow_id)).unwrap_or(true) && ui.input(|i| i.smooth_scroll_delta.y == 0.0);
        // Pedido do botão "ir para o fim" (vale uma vez).
        let jump_id = Id::unique(("ir-para-o-fim", sid));
        let jump = ui.data_mut(|d| d.remove_temp::<bool>(jump_id)).unwrap_or(false);
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            let rise = (1.0 - t) * PAGE_RISE_PX;
            ui.add_space(rise);
            let out = egui::ScrollArea::vertical()
                .id_salt(("transcript", sid))
                .max_height(transcript_h - rise)
                .auto_shrink([false, false])
                .stick_to_bottom(!smooth)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(side);
                        ui.vertical(|ui| {
                            ui.set_width(col);
                            ui.add_space(12.0);
                            self.transcript(ui, sid);
                            self.swarm_footer(ui, sid);
                            // O aviso de agente parado fica no fim da conversa, junto do bloco que trabalha.
                            ui.add_space(8.0);
                            self.ask_card(ui, sid);
                            self.pause_card(ui, sid);
                            self.recover_card(ui, sid);
                            self.stall_notice(ui, sid);
                            ui.add_space(16.0);
                        });
                    });
                    // Indo até um resultado da busca: seguir o fim não puxa a conversa de volta.
                    let finding = self.find.as_ref().is_some_and(|f| f.scroll);
                    if (follow && !finding) || jump {
                        let (end, _) = ui.allocate_exact_size(Vec2::new(1.0, 1.0), Sense::hover());
                        ui.scroll_to_rect(end, Some(Align::BOTTOM));
                    }
                    if let Some(f) = &mut self.find {
                        f.scroll = false;
                    }
                });
            scroll_fades_h(ui, &out, self.palette.page, BIG_FADE);
            let hidden = out.content_size.y - out.state.clamped_offset().y - out.inner_rect.height();
            ui.data_mut(|d| d.insert_temp(follow_id, hidden < 40.0));
            // Longe do fim: um botão volta para lá e conta as mensagens que chegaram desde então.
            let p = self.palette;
            let seen_id = Id::unique(("mensagens-vistas", sid));
            let count = self.store.session(sid).map_or(0, |s| s.messages.iter().filter(|m| matches!(m, Msg::User { .. } | Msg::Assistant { .. })).count());
            if hidden < 40.0 {
                ui.data_mut(|d| d.insert_temp(seen_id, count));
            }
            let seen = ui.data(|d| d.get_temp::<usize>(seen_id)).unwrap_or(count);
            let show = anim(ui, seen_id.with("botao"), hidden > 160.0);
            if show > 0.0 {
                let label = match count.saturating_sub(seen) {
                    0 => "Ir para o fim".to_string(),
                    1 => "1 mensagem nova".to_string(),
                    n => format!("{n} mensagens novas"),
                };
                let galley = ui.painter().layout_no_wrap(label.clone(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
                let size = Vec2::new(galley.size().x + 44.0, 30.0);
                let center = egui::pos2(out.inner_rect.center().x, out.inner_rect.bottom() - 14.0 - size.y / 2.0 + (1.0 - show) * 8.0);
                let r = egui::Rect::from_center_size(center, size);
                let resp = ui.interact(r, seen_id.with("ir"), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                let h = anim(ui, resp.id.with("hover"), resp.hovered());
                let radius = CornerRadius::same((size.y / 2.0) as u8);
                let painter = ui.painter();
                let mut shadow = theme::shadow_float(&p).as_shape(r, radius);
                shadow.fill = shadow.fill.gamma_multiply(show);
                painter.add(shadow);
                painter.rect(r, radius, p.raised.lerp_to_gamma(p.highlight, h).gamma_multiply(show), Stroke::new(1.0, p.border.gamma_multiply(show)), egui::StrokeKind::Inside);
                painter.galley(egui::pos2(r.left() + 14.0, r.center().y - galley.size().y / 2.0), galley, p.ink.gamma_multiply(show));
                paint_chevron(painter, egui::pos2(r.right() - 16.0, r.center().y), 1.0, p.text2.gamma_multiply(show));
                focus_ring(ui, &resp, r, radius.nw, &p);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    ui.data_mut(|d| d.insert_temp(jump_id, true));
                    ui.ctx().request_repaint();
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(col);
                let top = ui.cursor().top();
                self.swarm_strip(ui, sid);
                self.plan_strip(ui, sid);
                self.queued_chip(ui, sid);
                self.jobs_line(ui, sid);
                self.context_notice(ui, sid);
                self.composer_box(ui, Some(sid));
                let h = ui.min_rect().bottom() - top;
                if ui.data(|d| d.get_temp::<f32>(h_id)) != Some(h) {
                    ui.data_mut(|d| d.insert_temp(h_id, h));
                    ui.ctx().request_repaint();
                }
            });
        });
    }

    fn header(&mut self, ui: &mut Ui, sid: Option<u64>) {
        let p = self.palette;
        self.drawn.header = true;
        egui::Frame::new().inner_margin(Margin { left: 18, right: 12, top: 10, bottom: 6 }).show(ui, |ui| {
            ui.set_min_height(30.0);
            ui.horizontal(|ui| {
                // Sem a sidebar, os botões da janela ficam sobre o cabeçalho: ele começa depois deles,
                // sinaliza atividade em segundo plano e dá atalho de nova sessão.
                if self.store.settings.sidebar_collapsed {
                    ui.add_space((titlebar(ui.ctx()).1 - 18.0).max(0.0));
                    let (mut n_run, mut n_attn, mut n_unread) = (0usize, 0usize, 0usize);
                    for s in self.store.sessions.iter().filter(|s| !s.archived && Some(s.id) != sid) {
                        if self.busy(s.id) {
                            n_run += 1;
                        }
                        if self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id) {
                            n_attn += 1;
                        }
                        if s.unread {
                            n_unread += 1;
                        }
                    }
                    let mut tip_parts = Vec::new();
                    if n_attn > 0 {
                        tip_parts.push(plural(n_attn, "pedindo você", "pedindo você"));
                    }
                    if n_run > 0 {
                        tip_parts.push(plural(n_run, "trabalhando", "trabalhando"));
                    }
                    if n_unread > 0 {
                        tip_parts.push(plural(n_unread, "não lida", "não lidas"));
                    }
                    let tip = if tip_parts.is_empty() {
                        "Mostrar a sidebar (⌘ B)".to_string()
                    } else {
                        format!("Mostrar a sidebar (⌘ B)\n{}", tip_parts.join(" · "))
                    };
                    let btn = icon_button(ui, "▯", &tip, &p);
                    if n_attn > 0 || n_run > 0 || n_unread > 0 {
                        let dot_c = if n_attn > 0 { p.warning } else if n_unread > 0 { p.info } else { p.text2 };
                        let at = btn.rect.right_top() + Vec2::new(-5.0, 5.0);
                        ui.painter().circle(at, 3.0, dot_c, Stroke::new(1.5, p.page));
                    }
                    if btn.clicked() {
                        self.store.settings.sidebar_collapsed = false;
                        self.mark_dirty();
                    }
                    if let Some(pid) = self.selected_project_id()
                        && icon_button(ui, "＋", "Nova sessão (⌘ N)", &p).clicked()
                    {
                        self.new_session_in(pid);
                    }
                }
                let Some(id) = sid else { return };
                let Some(s) = self.store.session(id) else { return };
                let title = s.title.clone();
                let ctx_pair = (s.context.1 > 0).then_some(s.context);
                let proj = self.store.project(s.project_id).cloned();
                // À direita do título: o modelo que responde e os tokens somados da sessão, em cinza
                // (somem se faltar espaço).
                let info = proj.as_ref().map(|_| header_info(&self.turn_model(id), &s.messages, ctx_pair.is_none())).unwrap_or_default();
                // Com o anel, os tokens vão para a dica dele (sem o anel, `header_info` já os soma).
                let tokens = if ctx_pair.is_some() { session_tokens(&s.messages) } else { 0 };
                // Trilha: projeto › sessão. O projeto abre o menu dele; o título renomeia com dois cliques.
                if let Some(pr) = &proj {
                    let galley = ui.painter().layout_no_wrap(elide_chars(&pr.name, 24), FontId::proportional(theme::FS_UI), Color32::PLACEHOLDER);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(8.0 + PROJECT_DOT_W + galley.size().x + 8.0, 28.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Projeto: {}", pr.name)));
                    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
                    let h = anim(ui, resp.id.with("hover"), resp.hovered() || open);
                    if h > 0.0 {
                        ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h));
                    }
                    // O mesmo ponto do projeto na sidebar.
                    ui.painter().circle_filled(egui::pos2(r.left() + 8.0 + 3.5, r.center().y), 3.5, project_tone(pr, &p));
                    ui.painter().galley(egui::pos2(r.left() + 8.0 + PROJECT_DOT_W, r.center().y - galley.size().y / 2.0), galley, p.text2.lerp_to_gamma(p.ink, h));
                    focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                    let resp = resp.on_hover_text(agent::short_path(&pr.path));
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_width(ACTION_MENU_W);
                        self.project_menu(ui, pr);
                    });
                    // O "›" encosta nos dois lados: projeto e sessão leem como um caminho só.
                    ui.add_space(-ui.spacing().item_spacing.x + 2.0);
                    let (cr, _) = ui.allocate_exact_size(Vec2::new(12.0, 28.0), Sense::hover());
                    paint_icon(ui.painter(), cr.center(), "›", 13.0, p.text3);
                    ui.add_space(-ui.spacing().item_spacing.x + 2.0);
                }
                let info_g = ui.painter().layout_no_wrap(info.clone(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
                let ctx_pct = ctx_pair.map(|(u, w)| ((u as f64 / w as f64) * 100.0).clamp(0.0, 999.0).round() as u32);
                let ctx_w = if ctx_pct.is_some() { 54.0 } else { 0.0 };
                // À direita ficam os botões de ícone (um a mais nas sessões de swarm).
                let room = ui.available_width() - if self.swarm_of(id).is_some() { 126.0 } else { 90.0 };
                let show_info = !info.is_empty() && room - info_g.size().x - ctx_w - 16.0 > 180.0;
                let text_w = (room - if show_info { info_g.size().x + ctx_w + 16.0 } else { 0.0 }).max(80.0);
                let label = ui
                    .scope(|ui| {
                        ui.set_max_width(text_w);
                        ui.add(egui::Label::new(RichText::new(&title).font(theme::medium(theme::FS_UI))).sense(Sense::click()).truncate())
                    })
                    .inner;
                if label.on_hover_text("Dois cliques para renomear").double_clicked() {
                    self.dialog = Some(Dialog::RenameSession { id, title: title.clone() });
                }
                // Agente trabalhando: aparece aqui também, mesmo com a sidebar escondida.
                if self.runs.contains_key(&id) {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    spinner(ui, r.center(), 5.0, p.accent);
                    resp.on_hover_text("O agente está trabalhando");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Com o painel do swarm aberto, este botão troca para o painel do projeto.
                    let swarm_open = self.swarm_panel_shown();
                    let ws = self.store.settings.show_workspace && !swarm_open;
                    let tip = if ws { "Esconder o painel do projeto" } else { "Mostrar o painel do projeto (arquivos, mudanças, terminal)" };
                    if icon_toggle(ui, "◫", tip, &p, ws).clicked() {
                        self.store.settings.show_workspace = !ws;
                        self.swarm_ui.open = false;
                        self.mark_dirty();
                    }
                    if self.swarm_of(id).is_some() && icon_toggle(ui, "◇", if swarm_open { "Esconder o painel do swarm" } else { "Mostrar o painel do swarm (quadro, agentes, grafo)" }, &p, swarm_open).clicked() {
                        self.swarm_ui.open = !swarm_open;
                    }
                    let dots = icon_button(ui, "⋯", "Mais opções", &p);
                    egui::Popup::menu(&dots).show(|ui| {
                        ui.set_width(ACTION_MENU_W);
                        self.conversation_menu(ui, id);
                    });
                    if show_info && let Some((used, window)) = ctx_pair && let Some(pct) = ctx_pct {
                        ui.add_space(8.0);
                        let color = if pct >= 95 { p.danger } else if pct >= 80 { p.warning } else { p.text3 };
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(42.0, 20.0), Sense::hover());
                        let share = (used as f32 / window as f32).clamp(0.0, 1.0);
                        paint_ctx_ring(ui.painter(), egui::pos2(r.left() + 7.0, r.center().y), 5.0, share, color, p.border);
                        ui.painter().text(egui::pos2(r.left() + 17.0, r.center().y), egui::Align2::LEFT_CENTER, format!("{pct}%"), FontId::proportional(theme::FS_CAPTION), color);
                        let total = if tokens > 0 { format!("\nNesta sessão: {}", fmt_tokens(tokens)) } else { String::new() };
                        resp.on_hover_text(format!("Contexto da conversa: {} de {} tokens ({pct}%){total}", agent::int_br(used), agent::int_br(window)));
                    }
                    if show_info && let Some(pr) = &proj {
                        ui.add_space(8.0);
                        let tip = format!("{}, modo {}. Os tokens somam a entrada e a saída de todas as respostas desta sessão.", pr.agent.label(), pr.autonomy.shown_for(pr.agent).short().to_lowercase());
                        ui.add(egui::Label::new(RichText::new(&info).size(theme::FS_SMALL).color(p.text3)).selectable(false)).on_hover_text(tip);
                    }
                });
            });
        });
    }

    fn new_session_screen(&mut self, ui: &mut Ui) {
        let p = self.palette;
        paint_backdrop(ui, &p, 0.42);
        self.header(ui, None);
        let t = self.view_t(ui.ctx());
        ui.multiply_opacity(t);
        let w = (ui.available_width() - 64.0).min(668.0);
        let side = ((ui.available_width() - w) / 2.0).max(16.0);
        // O bloco (marca, campo, sugestões e recentes) fica no centro que o olho percebe, um
        // pouco acima do meio da tela.
        ui.add_space((ui.available_height() * 0.28 - 60.0).max(24.0) + (1.0 - t) * PAGE_RISE_PX);
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(w);
                if self.store.projects.is_empty() {
                    // Mesmo desenho da tela com projetos: marca em cima e, no lugar do campo de
                    // mensagem, um cartão do mesmo tamanho que abre a escolha da pasta.
                    ui.horizontal(|ui| wordmark_large(ui, &p));
                    ui.add_space(12.0);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Escolher a pasta do projeto"));
                    // Arrastando algo sobre a janela: o cartão vira a área de soltar (borda tracejada).
                    let dragging = ui.input(|i| !i.raw.hovered_files.is_empty());
                    let h = anim(ui, resp.id.with("hover"), resp.hovered() || dragging);
                    let fill = if resp.is_pointer_button_down_on() { p.raised.lerp_to_gamma(p.ink, 0.06) } else { p.raised };
                    if dragging {
                        ui.painter().rect_filled(r, CornerRadius::same(theme::COMPOSER_RADIUS), fill);
                        let stroke = Stroke::new(1.5, p.accent);
                        ui.painter().extend(egui::Shape::dashed_line(&rounded_rect_points(r.shrink(0.75), theme::COMPOSER_RADIUS as f32), stroke, 5.0, 4.0));
                    } else {
                        ui.painter().rect(r, CornerRadius::same(theme::COMPOSER_RADIUS), fill, Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, h)), egui::StrokeKind::Inside);
                    }
                    paint_glyph(ui.painter(), egui::Rect::from_center_size(r.left_center() + Vec2::new(28.0, 0.0), Vec2::splat(22.0)), "📁", p.text2.lerp_to_gamma(p.ink, h));
                    let (title, sub) = if dragging { ("Solte a pasta para criar o projeto", "Só pastas viram projeto; arquivos soltos são ignorados aqui.") } else { ("Escolher a pasta do projeto", "Ou arraste uma pasta para a janela. O agente trabalha direto nela.") };
                    ui.painter().text(r.left_center() + Vec2::new(52.0, -9.0), egui::Align2::LEFT_CENTER, title, FontId::proportional(theme::FS_READ), p.ink);
                    ui.painter().text(r.left_center() + Vec2::new(52.0, 10.0), egui::Align2::LEFT_CENTER, sub, FontId::proportional(theme::FS_SMALL), p.text3);
                    paint_glyph(ui.painter(), egui::Rect::from_center_size(r.right_center() - Vec2::new(24.0, 0.0), Vec2::splat(18.0)), "›", p.text3.lerp_to_gamma(p.ink, h));
                    focus_ring(ui, &resp, r, theme::COMPOSER_RADIUS, &p);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.open_new_project();
                    }
                    return;
                }
                ui.horizontal(|ui| wordmark_large(ui, &p));
                ui.add_space(12.0);
                self.composer_box(ui, None);
                if self.composer.trim().is_empty() && self.attachments.is_empty() {
                    self.starters(ui);
                }
                self.recent_sessions(ui);
            });
        });
    }

    /// Embaixo do campo vazio da tela nova: pedidos comuns para começar com um clique. O texto
    /// vai para o campo (não é enviado), para ajustar antes.
    fn starters(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(pid) = self.selected_project_id() else { return };
        let mut items: Vec<(&str, &str, &str)> = vec![
            ("spark", "Explique este projeto", "Explique o que este projeto faz, como ele está organizado e por onde começar a mexer."),
            (">_", "Rode os testes", "Rode os testes do projeto e corrija o que falhar."),
        ];
        if self.project_branch(pid).is_some() {
            items.push(("⇄", "Revise as mudanças", "Revise as mudanças ainda não commitadas no git: bugs, riscos e o que falta antes do commit."));
        }
        items.push(("◇", "Monte um swarm", "/swarm "));
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (glyph, label, text) in items {
                let tip = if text.starts_with(SWARM_COMMAND) { "Começa a mensagem com /swarm: descreva a tarefa e esta sessão vira o coordenador de uma equipe de agentes" } else { text };
                // Sem contorno: as sugestões ficam um degrau abaixo do campo e só ganham fundo com o mouse.
                if Btn::new(label, Kind::Ghost).small().icon(glyph, p.text3).show(ui, &p).on_hover_text(tip).clicked() {
                    self.composer = text.to_string();
                    focus_composer_at_end(ui.ctx(), text);
                }
            }
        });
    }

    /// Branch do git da pasta do projeto, relido a cada poucos segundos.
    fn project_branch(&mut self, pid: u64) -> Option<String> {
        let dir = self.store.project(pid)?.path.clone();
        if self.branch.as_ref().is_none_or(|(d, at, _)| *d != dir || at.elapsed() > Duration::from_secs(3)) {
            let name = workspace::git_branch(&dir);
            self.branch = Some((dir, Instant::now(), name));
        }
        self.branch.as_ref().and_then(|(_, _, b)| b.clone())
    }

    /// Embaixo do campo da tela nova: as sessões mais recentes do projeto escolhido, para
    /// retomar uma conversa em vez de começar outra.
    fn recent_sessions(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(pid) = self.selected_project_id() else { return };
        let mut recent: Vec<(u64, String, u64, bool, bool)> = self
            .store
            .sessions
            .iter()
            .filter(|s| s.project_id == pid && !s.archived)
            .map(|s| (s.id, s.title.clone(), s.updated_ms, s.unread, matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. }))))
            .collect();
        if recent.is_empty() {
            return;
        }
        recent.sort_by_key(|r| std::cmp::Reverse(r.2));
        recent.truncate(3);
        let now = store::now_ms();
        ui.add_space(28.0);
        ui.horizontal(|ui| {
            ui.add_space(ROW_PAD);
            ui.label(RichText::new("Continuar de onde parou").size(theme::FS_SMALL).color(p.text3));
        });
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (id, title, at, unread, failed) in recent {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title.as_str()));
            let h = anim(ui, resp.id.with("hover"), resp.hovered());
            if h > 0.0 {
                ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h));
            }
            // Sem ícone repetido: o título alinha com o rótulo, e só o que muda aparece (não lida, erro).
            let when = store::relative_time(at, now);
            let mut right = ui.painter().text(r.right_center() - Vec2::new(ROW_PAD, 0.0), egui::Align2::RIGHT_CENTER, &when, FontId::proportional(theme::FS_SMALL), p.text3).left();
            if self.asks.contains_key(&id) || self.paused.contains_key(&id) {
                // Parado esperando uma resposta sua (um pedido, ou a conexão pausada esperando
                // "Tentar de novo"): é o que mais pede atenção.
                right = ui.painter().text(egui::pos2(right - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, "Esperando você", theme::medium(theme::FS_SMALL), p.ink).left() - 4.0;
            } else if self.busy(id) {
                spinner(ui, egui::pos2(right - 12.0, r.center().y), 4.0, p.text2);
                right -= 24.0;
            } else if failed {
                paint_icon(ui.painter(), egui::pos2(right - 14.0, r.center().y), "alert", 13.0, p.danger);
                right -= 24.0;
            } else if unread {
                ui.painter().circle_filled(egui::pos2(right - 12.0, r.center().y), 3.5, p.info);
                right -= 22.0;
            }
            paint_elided(ui.painter(), r.left_center() + Vec2::new(ROW_PAD, 0.0), &title, FontId::proportional(theme::FS_UI), p.text2.lerp_to_gamma(p.ink, h), right - r.left() - ROW_PAD - 12.0);
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.select_session(id);
            }
        }
    }

    /// Seletor de projeto da tela de nova sessão: a pasta, neutra, e o nome do projeto atual; o
    /// menu lista os projetos com a pasta de cada um.
    fn project_switch(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(pid) = self.selected_project_id() else { return };
        let Some(name) = self.store.project(pid).map(|x| x.name.clone()) else { return };
        const H: f32 = theme::CONTROL_H;
        const ICON: f32 = 18.0;
        let galley = ui.painter().layout_no_wrap(elide_chars(&name, 24), FontId::proportional(theme::FS_UI), Color32::PLACEHOLDER);
        let w = 6.0 + ICON + 7.0 + galley.size().x + 6.0 + 14.0 + 6.0;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, H), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Projeto: {name}")));
        if ui.is_rect_visible(r) {
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let h = anim(ui, resp.id.with("hover"), resp.hovered() || open);
            let fill = if resp.is_pointer_button_down_on() { p.border } else { p.hover.gamma_multiply(h) };
            ui.painter().rect_filled(r, CornerRadius::same(theme::BUTTON_RADIUS), fill);
            paint_icon(ui.painter(), egui::pos2(r.left() + 6.0 + ICON / 2.0, r.center().y), "📁", 14.0, p.text3.lerp_to_gamma(p.text2, h));
            let x = r.left() + 6.0 + ICON + 7.0;
            let text_w = galley.size().x;
            ui.painter().galley(egui::pos2(x, r.center().y - galley.size().y / 2.0), galley, p.text2.lerp_to_gamma(p.ink, h));
            paint_icon(ui.painter(), egui::pos2(x + text_w + 6.0 + 7.0, r.center().y), "updown", 13.0, p.text3.lerp_to_gamma(p.ink, h));
            focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, &p);
        }
        let resp = resp.on_hover_text("Projeto desta sessão");
        let projects: Vec<(u64, String, String)> = self.store.projects.iter().map(|x| (x.id, x.name.clone(), agent::short_path(&x.path))).collect();
        egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_START).gap(10.0).show(|ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Projetos").size(theme::FS_SMALL).color(p.text3));
            });
            let out = egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (id, n, path) in &projects {
                    let (r, row) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
                    let on = *id == pid;
                    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, n.as_str()));
                    ax_clip(ui, &row);
                    let h = anim(ui, row.id.with("hover"), row.hovered());
                    ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), if row.is_pointer_button_down_on() { p.border } else { p.hover.gamma_multiply(h) });
                    let max_w = r.width() - 12.0 - 34.0;
                    paint_elided(ui.painter(), egui::pos2(r.left() + 12.0, r.top() + 15.0), n, theme::medium(theme::FS_UI), p.ink, max_w);
                    // O caminho corta no meio: o nome da pasta, no fim, continua à vista.
                    let font = FontId::proportional(theme::FS_SMALL);
                    let shown = fit_middle(ui.painter(), path, &font, max_w);
                    paint_elided(ui.painter(), egui::pos2(r.left() + 12.0, r.top() + 32.0), &shown, font, p.text3, max_w);
                    if on {
                        paint_icon(ui.painter(), egui::pos2(r.right() - 16.0, r.center().y), "✓", 15.0, p.ink);
                    }
                    focus_ring(ui, &row, r, theme::ROW_RADIUS, &p);
                    if row.clicked() {
                        self.draft_project = Some(*id);
                    }
                }
            });
            scroll_fades(ui, &out, p.menu);
            providers::hairline(ui, &p);
            if pick_row(ui, &p, Some(("＋", p.text2)), "Novo projeto", "", false).clicked() {
                self.open_new_project();
            }
        });
    }

    fn composer_box(&mut self, ui: &mut Ui, sid: Option<u64>) {
        let p = self.palette;
        self.drawn.composer = true;
        let running = sid.is_some_and(|s| self.busy(s));
        let pid = self.selected_project_id();
        let edit_id = composer_id();
        let has_focus = ui.memory(|m| m.has_focus(edit_id));
        // Menu de "/" e "@": segue aberto com o mouse sobre ele (clicar nele tira o foco do campo).
        let over_menu = self.cmd_menu_rect.is_some_and(|r| ui.input(|i| i.pointer.hover_pos()).is_some_and(|at| r.contains(at)));
        let menu = match pid {
            Some(pid) if has_focus || over_menu => self.composer_menu(ui.ctx(), sid, pid),
            _ => None,
        };
        let rows = menu.as_ref().map_or(0, ComposerMenu::rows);
        if let Some(m) = &menu {
            // Com linhas para escolher, ↑ ↓ andam por elas e Enter (ou Tab) escolhe em vez de enviar.
            let (up, down, pick, esc) = ui.input_mut(|i| {
                let keys = |i: &mut egui::InputState, k| rows > 0 && i.consume_key(egui::Modifiers::NONE, k);
                (keys(i, Key::ArrowUp), keys(i, Key::ArrowDown), keys(i, Key::Enter) | keys(i, Key::Tab), i.consume_key(egui::Modifiers::NONE, Key::Escape))
            });
            self.cmd_nav.begin(up, down, false);
            if m.key() != self.cmd_seen {
                self.cmd_seen = m.key();
                self.cmd_nav.cursor = None;
            }
            if rows > 0 {
                self.cmd_nav.cursor = Some(self.cmd_nav.cursor.unwrap_or(0).min(rows - 1));
            }
            self.cmd_nav.activate = pick && rows > 0;
            if esc {
                self.cmd_hidden = Some(self.composer.clone());
            }
        }
        let mut send = false;
        if has_focus && rows == 0 && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
            send = true;
        }
        // ⌥ Enter com o agente trabalhando: manda agora, sem esperar ele acabar (como no terminal).
        let steer_now = has_focus && rows == 0 && running && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, Key::Enter));
        if std::mem::take(&mut self.cycle_mode)
            && let Some(pid) = pid
        {
            self.cycle_autonomy(pid);
        }
        let in_session = sid.is_some();
        let dropping = pid.is_some() && ui.input(|i| !i.raw.hovered_files.is_empty());
        let hint = if dropping {
            "Solte para anexar à mensagem"
        } else if running {
            "Oriente o agente: Enter põe na fila, ⌥ Enter manda agora"
        } else if in_session {
            "Responder ao agente…"
        } else {
            "Descreva a tarefa para o agente…"
        };
        let font = FontId::proportional(theme::FS_READ);
        // Pílula de uma linha só quando o texto cabe nela; anexos, quebras de linha, texto longo
        // ou a coluna estreita (painel aberto) usam o campo de várias linhas, que cresce até 8 linhas.
        let text_w = (ui.available_width() - COMPOSER_CONTROLS_W).max(120.0);
        // `/swarm <tarefa>` numa sessão que ainda não é de swarm: a etiqueta avisa o que vai acontecer.
        let swarm_tag = swarm::swarm_task(&self.composer).is_some() && !sid.is_some_and(|s| self.store.session(s).is_some_and(|x| x.swarm.is_some()));
        let fits = self.attachments.is_empty()
            && !swarm_tag
            && !self.composer.contains('\n')
            && self.composer.len() < 400
            && ui.painter().layout_no_wrap(self.composer.clone(), font.clone(), Color32::PLACEHOLDER).size().x <= text_w - 8.0;
        let one_line = in_session && ui.available_width() >= 640.0 && fits;
        // Raio fixo: o contorno não muda de forma quando o texto quebra para a segunda linha.
        let radius = theme::COMPOSER_RADIUS;
        let focus = anim(ui, edit_id.with("focus"), has_focus);
        let drop_t = anim(ui, edit_id.with("drop"), dropping);
        let stroke = p.border.lerp_to_gamma(p.border_strong, focus).lerp_to_gamma(p.accent, drop_t);
        let shadow = theme::shadow_float(&p);
        let margin = if one_line { Margin::same(7) } else { Margin { left: 7, right: 10, top: 14, bottom: 10 } };
        let mut remove = None;
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
            let job = composer_layout_job(buf.as_str(), wrap_width, &font, &p);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let out = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(radius))
            .shadow(shadow)
            .inner_margin(margin)
            .show(ui, |ui| {
                // O texto começa 16 px depois da borda, alinhado à parte visível do ícone "+".
                let mut text_edit = |ui: &mut Ui, text: &mut String, rows: usize, width: f32, min_h: f32, inset: f32| {
                    ui.add(
                        TextEdit::multiline(text)
                            .id(edit_id)
                            .hint_text(RichText::new(hint).color(p.text3))
                            .frame(egui::Frame::NONE.inner_margin(Margin { left: inset as i8, right: 4, top: 0, bottom: 0 }))
                            .desired_rows(rows)
                            .desired_width(width)
                            .min_size(Vec2::new(0.0, min_h))
                            .align(egui::Align2::LEFT_CENTER)
                            .font(font.clone())
                            .layouter(&mut layouter),
                    )
                };
                eased_height(ui, Id::unique(("composer-anim", sid)), |ui| {
                    if one_line {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            self.attach_button(ui, pid);
                            text_edit(ui, &mut self.composer, 1, text_w, theme::CONTROL_H, 2.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                send |= self.composer_controls(ui, sid, running, pid);
                            });
                        });
                    } else {
                        if swarm_tag {
                            egui::Frame::NONE.inner_margin(Margin { left: TEXT_INSET as i8, right: 0, top: 0, bottom: 8 }).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (r, resp) = ui.allocate_exact_size(Vec2::new(tag_width(ui.painter(), "swarm"), TAG_H), Sense::hover());
                                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, "Modo swarm: esta mensagem começa uma equipe de agentes"));
                                    paint_tag(ui.painter(), r.left_center(), "swarm", p.text2, p.border);
                                    ui.label(RichText::new("Esta sessão vira o coordenador de uma equipe de agentes.").size(theme::FS_SMALL).color(p.text3));
                                });
                            });
                        }
                        if !self.attach_thumbs.is_empty() {
                            self.attach_thumbs.retain(|k, _| self.attachments.iter().any(|a| a == k));
                        }
                        if !self.attachments.is_empty() {
                            egui::Frame::NONE.inner_margin(Margin { left: TEXT_INSET as i8, right: 0, top: 0, bottom: 10 }).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                                    for (i, a) in self.attachments.iter().enumerate() {
                                        if attachment_pill(ui, &p, a, &mut self.attach_thumbs).clicked() {
                                            remove = Some(i);
                                        }
                                    }
                                });
                            });
                        }
                        let out = egui::ScrollArea::vertical().id_salt("composer-scroll").max_height(COMPOSER_MAX_H).auto_shrink([false, true]).show(ui, |ui| {
                            text_edit(ui, &mut self.composer, if in_session { 1 } else { 2 }, f32::INFINITY, 0.0, TEXT_INSET);
                        });
                        scroll_fades(ui, &out, p.raised);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            self.attach_button(ui, pid);
                            if !in_session {
                                self.project_switch(ui);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                send |= self.composer_controls(ui, sid, running, pid);
                                // Ao lado do projeto, no espaço que sobra: o branch do git onde o agente vai trabalhar.
                                if !in_session
                                    && let Some(pid) = pid
                                    && let Some(b) = self.project_branch(pid)
                                {
                                    branch_tag(ui, &p, ui.available_rect_before_wrap(), &b);
                                }
                            });
                        });
                    }
                });
            });
        let r = out.response.rect;
        if drop_t > 0.0 {
            ui.painter().extend(egui::Shape::dashed_line(&rounded_rect_points(r.shrink(0.5), radius as f32), Stroke::new(1.5, p.accent.gamma_multiply(drop_t)), 5.0, 4.0));
            if dropping {
                let tag = "Solte para anexar";
                let tw = tag_width(ui.painter(), tag);
                paint_tag(ui.painter(), egui::pos2(r.right() - tw - 12.0, r.top()), tag, p.ink, p.menu);
            }
        }
        self.composer_rect = Some(r);
        match &menu {
            Some(m) if self.cmd_hidden.is_none() => {
                if let Some(pick) = self.composer_menu_ui(ui.ctx(), r, m) {
                    self.apply_menu_pick(ui.ctx(), m, pick);
                }
            }
            _ => self.cmd_menu_rect = None,
        }
        let rounding = CornerRadius::same(radius);
        if p.dark {
            // Luz de 1 px na borda de cima: o campo parece um pouco acima do fundo.
            let top = egui::Rect::from_min_max(r.min, egui::pos2(r.right(), r.top() + radius as f32));
            ui.painter().with_clip_rect(top).rect_stroke(r, rounding, Stroke::new(1.0, p.ink.gamma_multiply(0.06)), egui::StrokeKind::Inside);
        }
        let halo = focus.max(drop_t);
        if halo > 0.0 {
            ui.painter().rect_stroke(r, rounding, Stroke::new(3.0, p.accent.gamma_multiply(0.16 * halo)), egui::StrokeKind::Outside);
        }
        if let Some(i) = remove {
            self.attachments.remove(i);
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        // As dicas de teclado ajudam no começo e depois só ocupam espaço.
        if !in_session && self.store.settings.sent_count < HINTS_UNTIL {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                key_hint(ui, "Enter", "envia", &p);
                ui.add_space(16.0);
                key_hint(ui, "⇧ Enter", "nova linha", &p);
                ui.add_space(16.0);
                key_hint(ui, "⇧ Tab", "troca o modo", &p);
            });
        }
        if steer_now
            && let Some(s) = sid
        {
            let text = self.message_text();
            if !text.is_empty() && self.steer(s, text) {
                self.composer.clear();
                self.attachments.clear();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        if send {
            if running {
                // Igual ao original: dá para escrever enquanto trabalha; envia quando terminar.
                // Os comandos que o Slim atende no meio da execução rodam já (como no terminal).
                if let Some(s) = sid {
                    let text = self.message_text();
                    if !text.is_empty() {
                        let sent = match self.command_while_running(s, &text) {
                            Some(done) => done,
                            None => {
                                self.queue_held.remove(&s);
                                self.enqueue(s, text);
                                true
                            }
                        };
                        if sent {
                            self.composer.clear();
                            self.attachments.clear();
                        }
                    }
                }
            } else {
                self.submit_composer();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
    }

    /// O que o menu do campo oferece agora: comandos (o texto começa com "/") ou arquivos do
    /// projeto (a palavra no cursor começa com "@"). None sem menu.
    fn composer_menu(&mut self, ctx: &egui::Context, sid: Option<u64>, pid: u64) -> Option<ComposerMenu> {
        if self.cmd_hidden.as_deref() == Some(self.composer.as_str()) {
            return None;
        }
        self.cmd_hidden = None;
        if let Some(q) = slash_query(&self.composer) {
            // Numa sessão que já é de swarm, o /swarm não faz nada de novo.
            let swarm_ok = !sid.is_some_and(|s| self.store.session(s).is_some_and(|x| x.swarm.is_some()));
            let q = q.to_lowercase();
            // O /compact resume uma conversa que já existe.
            let offered = |name: &str| (swarm_ok || name != SWARM_COMMAND) && (sid.is_some() || name != COMPACT_COMMAND);
            let mut cmds: Vec<(String, String)> = SLASH_COMMANDS.iter().filter(|(name, _)| offered(name) && name[1..].starts_with(&q)).map(|(n, d)| (n.to_string(), d.to_string())).collect();
            // As skills do projeto, que o Slim roda com "/nome tarefa" (como no terminal).
            if let Some(skills) = self.project_skills(pid) {
                for (name, about) in skills.iter() {
                    if name.to_lowercase().starts_with(&q) && !cmds.iter().any(|(c, _)| c[1..] == **name) {
                        cmds.push((format!("/{name}"), about.clone()));
                    }
                }
            }
            return (!cmds.is_empty()).then_some(ComposerMenu::Slash(cmds));
        }
        let cursor = egui::text_edit::TextEditState::load(ctx, composer_id()).and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0)?;
        let (start, q) = mention_at(&self.composer, cursor)?;
        let (range, query) = (start..start + 1 + q.len(), q.to_string());
        let files = self.project_index(ctx, pid);
        let hits = files.as_ref().map(|f| self.mention_matches(f, &query)).unwrap_or_default();
        Some(ComposerMenu::Mention { range, query, hits, loading: files.is_none() })
    }

    /// Skills do projeto para o menu "/" (nome, descrição), lidas fora da tela e guardadas por um
    /// tempo. None enquanto a primeira leitura não chega.
    fn project_skills(&mut self, pid: u64) -> Option<std::sync::Arc<Vec<(String, String)>>> {
        let dir = self.store.project(pid)?.path.clone();
        if let Some(rx) = &self.skills_rx {
            match rx.try_recv() {
                Ok((d, skills)) => {
                    self.skills_index = Some((d, Instant::now(), std::sync::Arc::new(skills)));
                    self.skills_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.skills_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let fresh = self.skills_index.as_ref().is_some_and(|(d, at, _)| *d == dir && at.elapsed() < FILES_INDEX_TTL);
        if !fresh && self.skills_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let d = dir.clone();
            let started = std::thread::Builder::new().name("skills-do-projeto".into()).spawn(move || {
                let skills = crate::slim::workspace_skills(&d);
                let _ = tx.send((d, skills));
                crate::agent::wake();
            });
            if started.is_ok() {
                self.skills_rx = Some(rx);
            }
        }
        self.skills_index.as_ref().filter(|(d, ..)| *d == dir).map(|(_, _, s)| s.clone())
    }

    /// Arquivos do projeto para o "@", lidos fora da tela e guardados por um tempo. None enquanto
    /// a primeira leitura não chega.
    fn project_index(&mut self, ctx: &egui::Context, pid: u64) -> Option<std::sync::Arc<Vec<String>>> {
        let dir = self.store.project(pid)?.path.clone();
        if !dir.is_dir() {
            return Some(std::sync::Arc::new(Vec::new()));
        }
        if let Some(rx) = &self.files_rx {
            match rx.try_recv() {
                Ok((d, files)) => {
                    self.files_index = Some((d, Instant::now(), std::sync::Arc::new(files)));
                    self.files_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.files_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let fresh = self.files_index.as_ref().is_some_and(|(d, at, _)| *d == dir && at.elapsed() < FILES_INDEX_TTL);
        if !fresh && self.files_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let (d, ctx) = (dir.clone(), ctx.clone());
            std::thread::spawn(move || {
                let files = workspace::project_files(&d, FILES_INDEX_MAX);
                let _ = tx.send((d, files));
                ctx.request_repaint();
            });
            self.files_rx = Some(rx);
        }
        self.files_index.as_ref().filter(|(d, ..)| *d == dir).map(|(_, _, f)| f.clone())
    }

    fn mention_matches(&mut self, files: &std::sync::Arc<Vec<String>>, q: &str) -> Vec<String> {
        let key = std::sync::Arc::as_ptr(files) as usize;
        if self.mention_hits.0 != key || self.mention_hits.1 != q {
            self.mention_hits = (key, q.to_string(), workspace::match_files(files, q, MENTION_ROWS));
        }
        self.mention_hits.2.clone()
    }

    /// O menu do campo, colado na borda de cima dele (ou na de baixo, quando não cabe em cima).
    fn composer_menu_ui(&mut self, ctx: &egui::Context, anchor: egui::Rect, menu: &ComposerMenu) -> Option<MenuPick> {
        let p = self.palette;
        let row_h = if matches!(menu, ComposerMenu::Slash(_)) { theme::ROW_H_DESC } else { theme::ROW_H };
        let tall = menu.rows().max(1) as f32 * (row_h + 2.0) + 30.0 + 2.0 * theme::MENU_MARGIN as f32 + 8.0;
        let (pos, pivot) = if anchor.top() - tall > 8.0 { (egui::pos2(anchor.left(), anchor.top() - 6.0), egui::Align2::LEFT_BOTTOM) } else { (egui::pos2(anchor.left(), anchor.bottom() + 6.0), egui::Align2::LEFT_TOP) };
        let w = anchor.width().min(460.0) - 2.0 * theme::MENU_MARGIN as f32;
        let mut pick = None;
        let nav = &mut self.cmd_nav;
        let area = egui::Area::new(Id::unique("menu-do-campo")).order(egui::Order::Foreground).fixed_pos(pos).pivot(pivot).show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 2.0;
                let note = |ui: &mut Ui, text: &str| {
                    ui.horizontal(|ui| {
                        ui.set_height(theme::ROW_H);
                        ui.add_space(MENU_PAD);
                        ui.label(RichText::new(text).size(theme::FS_SMALL).color(p.text3));
                    });
                };
                match menu {
                    ComposerMenu::Slash(cmds) => {
                        for (name, desc) in cmds {
                            let row = MenuRow { lead: Some(("◇", p.accent)), title: name, desc, ..MenuRow::default() };
                            if nav_row(ui, &p, nav, row).0 {
                                pick = Some(MenuPick::Command(name.clone()));
                            }
                        }
                    }
                    ComposerMenu::Mention { query, hits, loading, .. } => {
                        if hits.is_empty() {
                            let text = if *loading { "Lendo os arquivos do projeto…".to_string() } else { format!("Nenhum arquivo com “{}”.", elide_chars(query, 32)) };
                            note(ui, &text);
                        }
                        for f in hits {
                            let (dir, name) = f.rsplit_once('/').unwrap_or(("", f.as_str()));
                            let dir = elide_middle(dir, 36);
                            let row = MenuRow { lead: Some(("📄", p.text3)), title: name, trailing: &dir, ..MenuRow::default() };
                            let (hit, resp) = nav_row(ui, &p, nav, row);
                            resp.on_hover_text(f);
                            if hit {
                                pick = Some(MenuPick::File(f.clone()));
                            }
                        }
                    }
                }
                ui.add_space(2.0);
                menu_rule(ui, &p);
                menu_footer(ui, |ui| {
                    key_hint(ui, "↑ ↓", "navegar", &p);
                    ui.add_space(8.0);
                    key_hint(ui, "Enter", "escolher", &p);
                    ui.add_space(8.0);
                    key_hint(ui, "Esc", "fechar", &p);
                });
            });
        });
        self.cmd_menu_rect = Some(area.response.rect);
        pick
    }

    /// Escolha no menu do campo: o comando entra no lugar do que foi digitado; o arquivo entra
    /// como "@caminho " no lugar do "@busca". O foco volta para o campo, com o cursor depois.
    fn apply_menu_pick(&mut self, ctx: &egui::Context, menu: &ComposerMenu, pick: MenuPick) {
        let caret = match (menu, pick) {
            (_, MenuPick::Command(name)) => {
                self.composer = format!("{name} ");
                self.composer.chars().count()
            }
            (ComposerMenu::Mention { range, .. }, MenuPick::File(f)) => {
                let ok = range.end <= self.composer.len() && self.composer.is_char_boundary(range.start) && self.composer.is_char_boundary(range.end);
                if !ok {
                    return;
                }
                let put = format!("@{f} ");
                self.composer.replace_range(range.clone(), &put);
                self.composer[..range.start].chars().count() + put.chars().count()
            }
            (ComposerMenu::Slash(_), MenuPick::File(_)) => return,
        };
        let mut st = egui::text_edit::TextEditState::load(ctx, composer_id()).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(caret))));
        st.store(ctx, composer_id());
        ctx.memory_mut(|m| m.request_focus(composer_id()));
        self.cmd_menu_rect = None;
    }

    /// Barra da busca na conversa (⌘F): campo integrado, "2 de 5", anterior/próximo e fechar.
    /// Enter vai ao próximo, ⇧ Enter ao anterior, Esc fecha.
    fn find_bar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(f) = &mut self.find else { return };
        let mut close = false;
        // A barra começa onde a conversa começa (mesma conta da coluna em `chat_column`).
        let full = ui.available_width();
        let col = (full - 48.0).min(theme::TRANSCRIPT_MAX);
        let side = ((full - col) / 2.0).max(16.0);
        egui::Frame::new().inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 6 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(side);
                let id = Id::unique("busca-na-conversa");
                let focused = ui.memory(|m| m.has_focus(id));
                let pill_w = col.min(440.0);
                egui::Frame::new()
                    .fill(p.raised)
                    .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                    .stroke(Stroke::new(1.0, if focused { p.border_strong } else { p.border }))
                    .inner_margin(Margin { left: 10, right: 4, top: 2, bottom: 2 })
                    .show(ui, |ui| {
                        ui.set_width((pill_w - 14.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let (ir, _) = ui.allocate_exact_size(Vec2::new(14.0, 26.0), Sense::hover());
                            paint_icon(ui.painter(), ir.center(), "⌕", 14.0, if focused { p.ink } else { p.text3 });
                            let status = match (f.query.trim().is_empty(), f.total) {
                                (true, _) => String::new(),
                                (false, 0) => "Nada encontrado".to_string(),
                                (false, n) => format!("{} de {n}", f.current + 1),
                            };
                            let status_w = if status.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(status.clone(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER).size().x + 8.0 };
                            let right_w = status_w + 3.0 * (theme::ICON_BUTTON + 4.0);
                            let field = ui.add(
                                TextEdit::singleline(&mut f.query)
                                    .id(id)
                                    .frame(egui::Frame::NONE)
                                    .desired_width((ui.available_width() - right_w).max(80.0))
                                    .min_size(Vec2::new(0.0, 26.0))
                                    .hint_text(RichText::new("Buscar nesta conversa").color(p.text3))
                                    .align(egui::Align2::LEFT_CENTER),
                            );
                            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, "Buscar nesta conversa"));
                            if std::mem::take(&mut f.focus) {
                                field.request_focus();
                            }
                            if field.changed() {
                                f.current = 0;
                                f.scroll = true;
                            }
                            let (enter, shift, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.modifiers.shift, i.key_pressed(Key::Escape)));
                            let mut step = 0i32;
                            if field.lost_focus() && enter {
                                step = if shift { -1 } else { 1 };
                                field.request_focus();
                            }
                            if esc && (field.has_focus() || field.lost_focus()) {
                                close = true;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if icon_button(ui, "✕", "Fechar a busca (Esc)", &p).clicked() {
                                    close = true;
                                }
                                if icon_button(ui, "⌄", "Próximo (Enter)", &p).clicked() {
                                    step = 1;
                                }
                                if icon_button(ui, "⌃", "Anterior (⇧ Enter)", &p).clicked() {
                                    step = -1;
                                }
                                if !status.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(status).size(theme::FS_SMALL).color(p.text3));
                                }
                            });
                            if step != 0 && f.total > 0 {
                                f.current = (f.current as i32 + step).rem_euclid(f.total as i32) as usize;
                                f.scroll = true;
                            }
                        });
                    });
            });
        });
        if close {
            self.find = None;
        }
    }

    /// Contexto quase cheio: avisa acima do campo e oferece continuar numa sessão nova.
    fn context_notice(&mut self, ui: &mut Ui, sid: u64) {
        let Some(s) = self.store.session(sid) else { return };
        let (used, window) = s.context;
        let share = if window > 0 { used as f32 / window as f32 } else { 0.0 };
        let t = ui.ctx().animate_bool_with_time(Id::unique(("contexto", sid)), share >= CONTEXT_WARN, MODAL_ANIM_S as f32);
        if t <= 0.0 {
            return;
        }
        let p = self.palette;
        let mut fresh = false;
        announce(ui, Id::unique(("aviso-contexto", sid)), "A conversa está perto do limite de contexto do modelo.");
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            // A moldura dos outros avisos, numa linha só: o ícone na mesma vertical dos cartões.
            notice_frame(&p)
                .inner_margin(Margin { left: 14, right: 6, top: 6, bottom: 6 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = NOTICE_GAP;
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(NOTICE_ICON), Sense::hover());
                        paint_icon(ui.painter(), r.center(), "alert", 15.0, p.warning);
                        // O texto começa junto do ícone e é cortado antes do botão, na ponta direita.
                        let btn = Btn::new("Continuar em sessão nova", Kind::Secondary).small();
                        let bw = btn.width(ui, &p);
                        let pct = (share * 100.0).round() as u32;
                        ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - bw - NOTICE_GAP).max(0.0));
                            ui.add(egui::Label::new(RichText::new(format!("A conversa já usa {pct}% do contexto do modelo; perto do limite o agente esquece o começo.")).size(theme::FS_SMALL).color(p.text2)).truncate());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            fresh = btn.show(ui, &p).on_hover_text("Abre uma sessão neste projeto com o resumo desta conversa no campo, para você revisar e mandar").clicked();
                        });
                    });
                });
        });
        ui.add_space(6.0);
        if fresh {
            self.continue_in_new_session(sid);
        }
    }

    /// Abre uma sessão nova no mesmo projeto com a conversa resumida no campo (só as mensagens,
    /// sem os passos; o começo é cortado se for grande).
    fn continue_in_new_session(&mut self, sid: u64) {
        let Some(s) = self.store.session(sid) else { return };
        let pid = s.project_id;
        let text = handoff_text(s);
        let new = self.store.add_session(pid);
        self.drafts.insert(Some(new), (text, Vec::new()));
        self.select_session(new);
        self.mark_dirty();
    }

    /// Lista de tarefas mais recente que o agente mandou desde a sua última mensagem.
    fn current_plan(&mut self, sid: u64) -> Option<Vec<(String, TodoState)>> {
        let s = self.store.session(sid)?;
        let (idx, name, input) = s.messages.iter().enumerate().rev().take_while(|(_, m)| !matches!(m, Msg::User { .. })).find_map(|(i, m)| match m {
            Msg::Tool { name, input, .. } if agent::is_todo_tool(name) => Some((i, name, input)),
            _ => None,
        })?;
        // O mesmo cache dos passos da conversa: a entrada só é lida de novo quando muda.
        let facts = match self.tool_facts.get(&(sid, idx)) {
            Some(f) if f.key == (name.len(), input.len()) => f.clone(),
            _ => {
                let (name, input) = (name.clone(), input.clone());
                self.facts(sid, idx, &name, &input)
            }
        };
        facts.todos.clone()
    }

    /// Plano do agente fixo acima do campo enquanto ele trabalha: a tarefa atual e quantas já
    /// foram feitas; um clique abre a lista inteira. Some quando o agente para ou termina tudo.
    fn plan_strip(&mut self, ui: &mut Ui, sid: u64) {
        let items = if self.runs.contains_key(&sid) { self.current_plan(sid) } else { None }.filter(|items| items.iter().any(|(_, st)| *st != TodoState::Done));
        let t = ui.ctx().animate_bool_with_time(Id::unique(("plano", sid)), items.is_some(), MODAL_ANIM_S as f32);
        let Some(items) = items else { return };
        let p = self.palette;
        let done = items.iter().filter(|(_, st)| *st == TodoState::Done).count();
        // A tarefa em andamento; sem uma marcada (o Codex só diz feita ou não), a primeira que falta.
        let now = items.iter().find(|(_, st)| *st == TodoState::Doing).or_else(|| items.iter().find(|(_, st)| *st == TodoState::Todo)).map_or("", |(t, _)| t.as_str());
        let count = format!("{done} de {}", items.len());
        let open = self.plan_open;
        let mut toggle = false;
        announce(ui, Id::unique(("aviso-plano", sid)), &format!("Tarefa atual: {now}"));
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            egui::Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                .inner_margin(Margin::symmetric(6, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
                    let label = format!("Plano do agente, {done} de {} feitas. Agora: {now}", items.len());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &label));
                    let h = anim(ui, resp.id.with("hover"), resp.hovered());
                    let o = anim(ui, resp.id.with("open"), open);
                    let painter = ui.painter();
                    painter.rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h));
                    let mid = r.center().y;
                    paint_icon(painter, egui::pos2(r.left() + 13.0, mid), "☑", 13.0, p.text3);
                    paint_chevron(painter, egui::pos2(r.right() - 12.0, mid), o, p.text3);
                    let font = FontId::proportional(theme::FS_SMALL);
                    let n = tabular_width(painter, &count, &font);
                    let n_x = r.right() - 26.0 - n;
                    paint_tabular(painter, egui::pos2(n_x, mid), &count, &font, p.text3);
                    let left = r.left() + 28.0;
                    // Aberto, a lista já destaca a tarefa atual: o cabeçalho só diz o que é.
                    let (head, font, color) = if open { ("Plano do agente", FontId::proportional(theme::FS_SMALL), p.text2) } else { (now, theme::medium(theme::FS_SMALL), p.ink) };
                    let mut job = egui::text::LayoutJob::single_section(head.to_owned(), egui::TextFormat::simple(font, color));
                    job.wrap = egui::text::TextWrapping::truncate_at_width((n_x - 12.0 - left).max(0.0));
                    let g = painter.layout_job(job);
                    painter.galley(egui::pos2(left, mid - g.size().y / 2.0), g, color);
                    focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                    toggle = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if open { "Mostrar só a tarefa atual" } else { "Mostrar o plano inteiro" }).clicked();
                    if open {
                        // Listas longas rolam em vez de empurrar a conversa para cima. O espaço é
                        // dado à parte: a área do campo ainda tem a altura do quadro anterior e
                        // cortaria a lista no quadro em que ela abre.
                        ui.allocate_ui(Vec2::new(ui.available_width(), PLAN_LIST_MAX_H), |ui| {
                            let out = egui::ScrollArea::vertical().id_salt(("plano-lista", sid)).max_height(PLAN_LIST_MAX_H).show(ui, |ui| {
                                ui.multiply_opacity(o);
                                ui.add_space(2.0);
                                egui::Frame::new().inner_margin(Margin { left: 6, right: 6, top: 0, bottom: 4 }).show(ui, |ui| todo_rows(ui, &p, &items));
                            });
                            scroll_fades(ui, &out, p.raised);
                        });
                    }
                });
        });
        ui.add_space(6.0);
        if toggle {
            self.plan_open = !open;
        }
    }

    /// Mensagem na fila acima do campo: o que vai quando o agente terminar, com Editar e Cancelar.
    /// "Enviar agora" só para texto sem anexo (o Slim só anexa no começo de uma resposta).
    /// Depois de "Parar", a fila espera: "Enviar" a libera.
    fn queued_chip(&mut self, ui: &mut Ui, sid: u64) {
        let items = self.queued.get(&sid).cloned();
        let t = ui.ctx().animate_bool_with_time(Id::unique(("fila", sid)), items.is_some(), MODAL_ANIM_S as f32);
        let Some(items) = items else { return };
        let Some(head) = items.first().cloned() else { return };
        let text = items.join("\n\n");
        let p = self.palette;
        let (mut edit, mut cancel, mut now, mut release) = (false, false, false, false);
        let live = self.runs.contains_key(&sid);
        let held = self.queue_held.contains(&sid);
        // Com anexo, a primeira da fila só vai no começo de uma resposta (ver `steer`); conferido
        // uma vez por texto, não a cada quadro.
        let attached = match &self.head_attached {
            Some((s, t, a)) if *s == sid && *t == head => *a,
            _ => {
                let a = self.carries_attachments(sid, &head);
                self.head_attached = Some((sid, head.clone(), a));
                a
            }
        };
        let label = match (held, items.len()) {
            (true, _) => "Na fila · pausada".to_string(),
            (false, 1) => "Na fila".to_string(),
            (false, n) => format!("Na fila ({n})"),
        };
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            egui::Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                .inner_margin(Margin { left: 12, right: 6, top: 6, bottom: 6 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        paint_icon(ui.painter(), ui.cursor().left_center() + Vec2::new(7.0, 12.0), "⏱", 13.0, p.text3);
                        ui.add_space(20.0);
                        ui.label(RichText::new(&label).size(theme::FS_SMALL).color(p.text3));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            cancel = Btn::new("Cancelar", Kind::Ghost).small().show(ui, &p).on_hover_text("Tira a mensagem da fila").clicked();
                            edit = Btn::new("Editar", Kind::Ghost).small().show(ui, &p).on_hover_text("Volta a mensagem para o campo").clicked();
                            if held {
                                release = Btn::new("Enviar", Kind::Ghost).small().show(ui, &p).on_hover_text("Você parou o agente: a fila espera você. Manda a fila quando ele estiver livre").clicked();
                            } else if live && !is_command(&head) && !attached {
                                now = Btn::new("Enviar agora", Kind::Ghost).small().show(ui, &p).on_hover_text("Manda já para o agente, que lê na próxima pausa entre passos (⌥ Enter)").clicked();
                            }
                            let first = head.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                            ui.add(egui::Label::new(RichText::new(first).size(theme::FS_SMALL).color(p.text2)).truncate()).on_hover_text(&text);
                        });
                    });
                });
        });
        ui.add_space(6.0);
        if edit || cancel {
            self.queued.remove(&sid);
            self.queue_held.remove(&sid);
        }
        if release {
            self.queue_held.remove(&sid);
        }
        if now {
            // Só a primeira vai já; o resto continua na fila.
            self.queued.remove(&sid);
            let rest: Vec<String> = items[1..].to_vec();
            if !rest.is_empty() {
                self.queued.insert(sid, rest);
            }
            // O botão só aparece para texto (um comando nunca vai como mensagem). Se a execução
            // já não aceita, a mensagem volta para a frente da fila, na mesma ordem.
            if !self.runs.get(&sid).is_some_and(|h| h.steer(head.clone())) {
                self.queue_front(sid, vec![head]);
            }
        }
        if edit {
            // Junta com o que já estiver escrito no campo, sem perder nada.
            self.composer = if self.composer.trim().is_empty() { text } else { format!("{text}\n\n{}", self.composer) };
            ui.memory_mut(|m| m.request_focus(composer_id()));
        }
    }

    /// Lado direito da barra do campo (o layout é da direita para a esquerda): enviar, 8 px,
    /// modelo, 4 px, modo. Devolve se o enviar foi clicado.
    fn composer_controls(&mut self, ui: &mut Ui, sid: Option<u64>, running: bool, pid: Option<u64>) -> bool {
        let send = self.send_or_stop(ui, sid, running);
        ui.add_space(6.0);
        if let Some(pid) = pid {
            self.model_chip(ui, pid);
            self.mode_chip(ui, sid, pid);
        }
        send
    }

    /// O painel do Finder abre na hora e sem travar o app: criado aqui (na thread da interface)
    /// ele já começa a abrir, e a espera pela escolha fica noutra thread, como no campo de pasta.
    fn attach_button(&mut self, ui: &mut Ui, pid: Option<u64>) {
        let p = self.palette;
        let done = match &self.attach_pick {
            Some((for_pid, rx)) => match rx.try_recv() {
                Ok(choice) => Some((*for_pid, choice)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((*for_pid, None)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            },
            None => None,
        };
        if let Some((for_pid, choice)) = done {
            self.attach_pick = None;
            if let Some(files) = choice.filter(|f| !f.is_empty()) {
                self.attach_paths(for_pid, files);
                ui.memory_mut(|m| m.request_focus(composer_id()));
            }
        }
        if control_button(ui, "＋", "Anexar arquivos (ou arraste para a janela)", &p).clicked()
            && self.attach_pick.is_none()
            && let Some(pid) = pid
            && let Some(dir) = self.store.project(pid).map(|pr| pr.path.clone())
        {
            let choice = rfd::AsyncFileDialog::new().set_directory(&dir).pick_files();
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(block_on(choice).map(|hs| hs.into_iter().map(|h| h.path().to_path_buf()).collect()));
                ctx.request_repaint();
            });
            self.attach_pick = Some((pid, rx));
        }
    }

    /// Botão redondo: enviar (seta) ou parar (quadrado) quando o agente está trabalhando.
    fn send_or_stop(&mut self, ui: &mut Ui, sid: Option<u64>, running: bool) -> bool {
        let p = self.palette;
        if running {
            if round_button(ui, "■", "Parar o agente", &p, true).clicked()
                && let Some(s) = sid
            {
                self.stop(s);
            }
            false
        } else {
            let enabled = !self.composer.trim().is_empty() || !self.attachments.is_empty();
            let tip = if enabled { "Enviar (Enter)" } else { "Escreva uma mensagem para enviar" };
            round_button(ui, "↑", tip, &p, enabled).clicked() && enabled
        }
    }

    /// Menu de um chip do campo de mensagem: a borda direita alinha com a do campo, e ele abre
    /// abaixo do campo (ou acima, quando não cabe, como na conversa com o campo lá embaixo).
    fn composer_popup<'a>(&self, resp: &egui::Response) -> egui::Popup<'a> {
        let anchor = self
            .composer_rect
            .filter(|c| c.intersects(resp.rect))
            .map_or(resp.rect, |c| egui::Rect::from_min_max(egui::pos2(resp.rect.left(), c.top()), c.max));
        egui::Popup::menu(resp).anchor(anchor).align(egui::RectAlign::BOTTOM_END).align_alternatives(&[egui::RectAlign::TOP_END]).gap(6.0)
    }

    /// Chip do modo: "Só leitura", "Editar" ou "Acesso total". Vale para o projeto, a partir
    /// da próxima mensagem; só aparecem os níveis que o agente distingue.
    /// Chip do modo: a permissão do agente (⇧ Tab alterna) e, à parte, o swarm da próxima
    /// mensagem. Com o swarm ligado o chip mostra "Swarm"; a permissão continua marcada no menu e
    /// vale para os agentes da equipe.
    fn mode_chip(&mut self, ui: &mut Ui, sid: Option<u64>, pid: u64) {
        let p = self.palette;
        let Some((kind, current)) = self.store.project(pid).map(|pr| (pr.agent, pr.autonomy.shown_for(pr.agent))) else { return };
        let offer = self.swarm_offer(sid);
        let swarm_on = offer.is_some() && swarm::swarm_task(&self.composer).is_some();
        let (label, (glyph, color), tip) = if swarm_on {
            ("Swarm", ("◇", p.text2), format!("Swarm: a próxima mensagem monta uma equipe de agentes\nPermissão: {}", current.short()))
        } else {
            (current.short(), mode_icon(current, &p), format!("{}\n⇧ Tab troca o modo", current.hint()))
        };
        let chip = Btn::new(label, Kind::Ghost).small().height(theme::CONTROL_H).icon(glyph, color).chevron();
        let resp = chip.show(ui, &p).on_hover_text(tip);
        let mut swarm_clicked = false;
        self.composer_popup(&resp).show(|ui| {
            ui.set_width(theme::MENU_WIDTH - 2.0 * theme::MENU_MARGIN as f32);
            ui.spacing_mut().item_spacing.y = 2.0;
            for &a in kind.autonomy_choices() {
                if pick_row(ui, &p, Some(mode_icon(a, &p)), a.short(), a.hint(), current == a).clicked() {
                    if let Some(pr) = self.store.project_mut(pid) {
                        pr.autonomy = a;
                    }
                    self.mark_dirty();
                    self.sync_engine_modes(pid);
                }
            }
            // O swarm não é um nível de permissão: fica num bloco à parte e liga/desliga.
            if let Some(here) = offer {
                ui.add_space(2.0);
                menu_rule(ui, &p);
                ui.add_space(2.0);
                let desc = if here { "Monta uma equipe de agentes; esta sessão coordena." } else { "Abre uma sessão nova para coordenar uma equipe de agentes." };
                swarm_clicked = pick_row(ui, &p, Some(("◇", p.text2)), "Swarm", desc, swarm_on).clicked();
            }
            ui.add_space(2.0);
            menu_rule(ui, &p);
            menu_footer(ui, |ui| key_hint(ui, "⇧ Tab", "alterna o modo direto no campo", &p));
        });
        if swarm_clicked {
            self.toggle_swarm(sid, pid);
            focus_composer_at_end(ui.ctx(), &self.composer);
        }
    }

    /// Provedor do Slim de onde vem o modelo do projeto: o escolhido junto com o modelo ou, sem
    /// escolha, o que está em uso no Slim.
    fn project_provider(&self, proj: &store::Project) -> Option<slim_tui::api::LoginProvider> {
        crate::accounts::by_key(&proj.provider).or(self.accounts.active)
    }

    /// O modelo de fato do projeto no Slim: o escolhido ou, sem escolha, o padrão do provedor em
    /// uso (só ele é conhecido; o padrão de outro provedor fica sem nome).
    fn project_model_id<'a>(&'a self, proj: &'a store::Project, provider: Option<slim_tui::api::LoginProvider>) -> &'a str {
        let id = proj.model.trim();
        if id.is_empty() && provider == self.accounts.active { self.accounts.default_model.as_deref().unwrap_or("") } else { id }
    }

    /// O que vem depois do nome do agente no chip: o modelo escolhido (o nome legível, quando o
    /// catálogo tem) ou, sem modelo conhecido, o nome do provedor.
    fn model_detail(&self, proj: &store::Project) -> String {
        let id = proj.model.trim();
        if proj.agent.is_native() {
            let provider = self.project_provider(proj);
            let id = self.project_model_id(proj, provider);
            if id.is_empty() {
                return provider.map(|a| crate::accounts::meta(a).name.to_string()).unwrap_or_default();
            }
            return elide_chars(&self.slim_model_name(provider, id).unwrap_or_else(|| id.to_string()), 40);
        }
        elide_chars(id, 40)
    }

    /// O modelo que vai responder na sessão, pelo nome legível: o do agente de swarm, o do
    /// projeto ou, sem escolha, o padrão do provedor (ou só o nome do provedor).
    fn turn_model(&self, sid: u64) -> String {
        let Some(s) = self.store.session(sid) else { return String::new() };
        let Some(pr) = self.store.project(s.project_id) else { return String::new() };
        match s.model_override.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => elide_chars(&self.slim_model_name(self.project_provider(pr), m).unwrap_or_else(|| m.to_string()), 40),
            None => self.model_detail(pr),
        }
    }

    /// Nome legível de um modelo de um provedor do Slim (o do catálogo), se ele estiver lá.
    pub(crate) fn slim_model_name(&self, provider: Option<slim_tui::api::LoginProvider>, id: &str) -> Option<String> {
        self.accounts.catalog(provider?)?.models.iter().find(|m| m.id == id).map(|m| m.name.clone()).filter(|n| !n.is_empty())
    }

    /// Níveis de esforço para o modelo do projeto.
    fn effort_levels(&self, proj: &store::Project) -> Vec<&'static str> {
        let provider = self.project_provider(proj);
        self.effort_levels_for(proj.agent, provider, self.project_model_id(proj, provider))
    }

    /// Níveis de esforço que o modelo `id` do provedor aceita: os do catálogo (nenhum quando o
    /// modelo não tem esse ajuste, como o Haiku). Fora do catálogo: os da geração, se for um
    /// Claude na Anthropic; senão todos os do agente (o nome foi digitado, a escolha é da pessoa).
    fn effort_levels_for(&self, agent: AgentKind, provider: Option<slim_tui::api::LoginProvider>, id: &str) -> Vec<&'static str> {
        let all = agent.effort_levels();
        if !agent.is_native() {
            return all.to_vec();
        }
        let listed = provider.and_then(|p| self.accounts.catalog(p)).and_then(|c| c.models.iter().find(|m| m.id == id)).map(|m| m.efforts.clone());
        let allowed = match listed {
            Some(levels) => levels,
            None => match provider.and_then(|p| known_effort_levels(crate::accounts::meta(p).kind, id)) {
                Some(levels) => levels.to_vec(),
                None => return all.to_vec(),
            },
        };
        all.iter().copied().filter(|l| allowed.contains(l)).collect()
    }

    /// O esforço que vale quando a pessoa escolhe "Padrão" no menu. Só a Anthropic documenta o
    /// padrão por geração; nos outros provedores a escolha continua sem rótulo.
    fn default_effort(&self, proj: &store::Project) -> Option<&'static str> {
        let provider = self.project_provider(proj);
        self.default_effort_for(provider, self.project_model_id(proj, provider))
    }

    fn default_effort_for(&self, provider: Option<slim_tui::api::LoginProvider>, id: &str) -> Option<&'static str> {
        match provider.map(|p| crate::accounts::meta(p).kind) {
            Some(slim_core::provider::ProviderKind::Anthropic) => slim_core::provider::claude_default_effort(id),
            _ => None,
        }
    }

    /// O esforço que vai para o Slim: o do projeto, se o modelo da execução aceita; senão o padrão
    /// do modelo. Assim um "Ultra" escolhido para um GPT não quebra a execução depois de trocar
    /// para um Claude (a escolha continua guardada e volta a valer no modelo que aceita).
    fn run_effort(&self, project: &store::Project, model: &str) -> String {
        let provider = self.project_provider(project);
        let id = if model.trim().is_empty() && provider == self.accounts.active { self.accounts.default_model.as_deref().unwrap_or("") } else { model.trim() };
        let effort = project.effort.trim();
        if self.effort_levels_for(project.agent, provider, id).contains(&effort) { effort.to_string() } else { String::new() }
    }

    /// Chip do modelo: um painel com a busca e os modelos dos provedores conectados, agrupados por
    /// provedor, e o esforço de raciocínio. Mostra só o modelo: o motor é sempre o Slim, e os
    /// provedores só fornecem os modelos.
    fn model_chip(&mut self, ui: &mut Ui, pid: u64) {
        let p = self.palette;
        let Some(proj) = self.store.project(pid).cloned() else { return };
        let detail = self.model_detail(&proj);
        let levels = self.effort_levels(&proj);
        let effort = levels.iter().position(|l| *l == proj.effort.trim());
        let label = if detail.is_empty() { "Modelo padrão" } else { detail.as_str() };
        let model_tip = if proj.model.trim().is_empty() && !detail.is_empty() { format!("Modelo padrão ({detail})") } else { label.to_string() };
        let tip = match effort {
            Some(i) => format!("{model_tip}\nEsforço: {}", AgentKind::effort_label(levels[i])),
            None => model_tip,
        };
        let mut chip = Btn::new(label, Kind::Ghost).small().height(theme::CONTROL_H).chevron();
        if let Some(i) = effort {
            chip = chip.bars(i + 1, levels.len());
        }
        let resp = chip.show(ui, &p).on_hover_text(tip);
        let just_opened = resp.clicked();
        if just_opened {
            self.model_query.clear();
            self.model_query_seen.clear();
            self.model_nav = ListNav::default();
            self.model_more = false;
            self.accounts.ensure_status();
            self.model_open = self.project_provider(&proj);
        }
        self.composer_popup(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(theme::MENU_WIDTH - 2.0 * theme::MENU_MARGIN as f32);
            ui.spacing_mut().item_spacing.y = 2.0;
            // Teclado: ↑/↓ andam pela lista sem sair da busca, Enter escolhe, Esc fecha.
            let (up, down, enter, esc) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, Key::Enter),
                    i.consume_key(egui::Modifiers::NONE, Key::Escape),
                )
            });
            if esc {
                ui.close();
                return;
            }
            let field = menu_search(ui, &p, &mut self.model_query, "Buscar ou digitar um modelo");
            if just_opened {
                field.request_focus();
            }
            menu_rule(ui, &p);
            ui.add_space(4.0);
            let typed = self.model_query.trim().to_string();
            let q = typed.to_lowercase();
            if typed != self.model_query_seen {
                // Buscando, o primeiro resultado já fica com o destaque: Enter escolhe ele.
                self.model_query_seen = typed.clone();
                self.model_nav.cursor = (!q.is_empty()).then_some(0);
            }
            self.model_nav.begin(up, down, enter);
            // (provedor do Slim a ativar, id do modelo)
            let mut pick: Option<(Option<slim_tui::api::LoginProvider>, String)> = None;
            let mut exact = false;
            let mut found = false;
            let list = egui::ScrollArea::vertical().id_salt("modelos").max_height(MODEL_LIST_H).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // Projeto que ainda não era do Slim: nada aparece como escolhido.
                let current = proj.agent.is_native().then(|| (self.project_provider(&proj), proj.model.as_str()));
                if let Some(got) = self.slim_model_list(ui, &q, current, &mut exact, &mut found) {
                    pick = Some(got);
                }
                if !q.is_empty() && !exact {
                    if !found {
                        ui.horizontal(|ui| {
                            ui.set_height(30.0);
                            ui.add_space(MENU_PAD);
                            ui.label(RichText::new(format!("Nenhum modelo com “{}”.", elide_chars(&typed, 32))).size(theme::FS_SMALL).color(p.text3));
                        });
                    }
                    let title = format!("Usar “{}”", elide_chars(&typed, 36));
                    let desc = if found { "Usa o nome digitado" } else { "Enter usa esse nome mesmo assim" };
                    let row = MenuRow { lead: Some(("›", p.text2)), title: &title, desc, ..MenuRow::default() };
                    if nav_row(ui, &p, &mut self.model_nav, row).0 {
                        pick = Some((None, typed.clone()));
                    }
                }
            });
            scroll_fades(ui, &list, p.menu);
            ui.add_space(4.0);
            // Esforço de raciocínio do modelo do projeto.
            let levels = self.effort_levels(&proj);
            let default = self.default_effort(&proj);
            if !levels.is_empty() {
                menu_rule(ui, &p);
                ui.add_space(8.0);
                let at = levels.iter().position(|l| *l == proj.effort.trim()).map_or(0, |i| i + 1);
                let selected = if at == 0 { None } else { levels.get(at - 1).copied() };
                let position = |level: &str| levels.iter().position(|l| *l == level);
                let (hint, hint_color) = match (selected, default) {
                    (Some(selected), Some(default)) if position(selected) > position(default) => (
                        format!("acima do padrão ({}): mais lento", AgentKind::effort_label(default)),
                        p.warning,
                    ),
                    (Some(selected), Some(default)) if position(selected) < position(default) => (
                        format!("abaixo do padrão ({}): mais rápido", AgentKind::effort_label(default)),
                        p.text3,
                    ),
                    (Some(selected), Some(default)) if position(selected) == position(default) => (
                        "padrão do modelo".to_string(),
                        p.text3,
                    ),
                    _ => ("mais esforço, respostas mais lentas".to_string(), p.text3),
                };
                ui.horizontal(|ui| {
                    ui.add_space(MENU_PAD);
                    ui.label(RichText::new("Esforço de raciocínio").size(theme::FS_SMALL).color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(MENU_PAD);
                        ui.label(RichText::new(hint).size(theme::FS_CAPTION).color(hint_color));
                    });
                });
                ui.add_space(4.0);
                let default_label = default.map(|d| format!("Padrão ({})", AgentKind::effort_label(d)));
                let default_label = default_label.as_deref().unwrap_or("Padrão");
                let mut labels = vec![default_label];
                labels.extend(levels.iter().map(|l| AgentKind::effort_label(l)));
                if let Some(i) = fit_segmented(ui, &p, Id::unique("esforco"), &labels, at, 0.0, |_, _, _, _| {}) {
                    if let Some(pr) = self.store.project_mut(pid) {
                        pr.effort = if i == 0 { String::new() } else { levels[i - 1].to_string() };
                    }
                    self.mark_dirty();
                }
                ui.add_space(8.0);
            }
            menu_rule(ui, &p);
            menu_footer(ui, |ui| {
                key_hint(ui, "↑ ↓", "navegar", &p);
                ui.add_space(8.0);
                key_hint(ui, "Enter", "escolher", &p);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_link(ui, "⚙", "Gerenciar provedores", &p).clicked() {
                        self.open_providers();
                        ui.close();
                    }
                });
            });
            if let Some((provider, id)) = pick {
                // O provedor do Slim vale para tudo (até o Slim no terminal): trocar avisa e dá para desfazer.
                let was = self.accounts.active;
                let before = (proj.agent, proj.model.clone(), proj.provider.clone(), proj.effort.clone());
                let mut switched = None;
                if let Some(pr) = provider.filter(|pr| self.accounts.active != Some(*pr)) {
                    self.accounts.use_provider(pr);
                    if self.accounts.active != Some(pr) {
                        self.toast_with(format!("Não consegui usar {}.", crate::accounts::meta(pr).name), ToastIcon::Error, None);
                        return;
                    }
                    switched = Some(pr);
                }
                // O esforço do projeto era do modelo antigo: no novo, só fica se ele aceita e não
                // passa do padrão dele (senão um "Alto" de um GPT vira overthinking num Opus 5.5).
                // Recolher o mesmo modelo não mexe na escolha já feita.
                let new_provider = provider.or_else(|| self.project_provider(&proj));
                let new_levels = self.effort_levels_for(AgentKind::Slim, new_provider, &id);
                let new_default = self.default_effort_for(new_provider, &id);
                let same_model = proj.model.trim() == id
                    && provider.is_none_or(|prov| proj.provider == crate::accounts::meta(prov).store_key);
                let kept_effort = if same_model {
                    proj.effort.trim().to_string()
                } else {
                    effort_for_new_model(&proj.effort, &new_levels, new_default)
                };
                let effort_reset = !same_model && kept_effort != proj.effort.trim();
                if let Some(pr) = self.store.project_mut(pid) {
                    pr.agent = AgentKind::Slim;
                    pr.model = id;
                    pr.effort = kept_effort;
                    // Nome digitado ("Usar …") fica no provedor que o projeto já usava.
                    if let Some(prov) = provider {
                        pr.provider = crate::accounts::meta(prov).store_key.to_string();
                    }
                }
                if let Some(now) = switched {
                    let (agent, model, provider, effort) = before;
                    let undo = ToastAction::RestoreModel { pid, agent, model, provider, effort, active: was };
                    let mut message = format!("O Slim passou a usar {}, também no terminal.", crate::accounts::meta(now).name);
                    if effort_reset {
                        message.push(' ');
                        message.push_str(&effort_reset_note(new_default));
                    }
                    self.toast_with(message, ToastIcon::Info, Some(("Desfazer", undo)));
                } else if effort_reset {
                    self.toast_with(effort_reset_note(new_default), ToastIcon::Info, None);
                }
                self.mark_dirty();
                ui.close();
            }
        });
    }

    fn transcript(&mut self, ui: &mut Ui, sid: u64) {
        let p = self.palette;
        let Some(s) = self.store.session_mut(sid) else { return };
        if s.messages.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Envie a primeira mensagem para o agente começar.").color(p.text3));
            });
            return;
        }
        // O que a pessoa já tinha visto desta conversa; daqui em diante, ela vê tudo.
        let seen = std::mem::replace(&mut s.seen, s.messages.len());
        // Empresta as mensagens durante o desenho em vez de copiá-las a cada quadro.
        let msgs = std::mem::take(&mut s.messages);
        // Ao abrir a conversa: "Novas mensagens" onde a pessoa tinha parado (some quando ela responde).
        let new_from = match self.new_from {
            Some((id, from)) if id == sid => from,
            _ => {
                let from = (seen > 0 && seen < msgs.len()).then_some(seen);
                self.new_from = Some((sid, from));
                from
            }
        };
        let new_from = new_from.filter(|&f| f < msgs.len() && !msgs[f..].iter().any(|m| matches!(m, Msg::User { .. })));
        let mut drew_new = false;
        // Conversa compacta: menos espaço entre tudo (volta ao normal no fim, para o que vem depois).
        let compact = self.store.settings.compact_chat;
        let spacing_before = ui.spacing().item_spacing;
        if compact {
            ui.spacing_mut().item_spacing.y = 4.0;
        }
        let mut user_rects: Vec<egui::Rect> = Vec::new();
        self.drawn.messages = msgs.len();
        let running = self.busy(sid);
        let reduce = self.store.settings.reduce_motion;
        let now = store::now_ms();
        let mut edit = None;
        let mut copied = false;
        // O turno atual: a mensagem da pessoa, o último bloco de passos e a última resposta.
        let mut turn_user: Option<usize> = None;
        let mut work_start: Option<usize> = None;
        let mut reply: Option<(usize, egui::Rect)> = None;
        let mut toggle_work: Option<usize> = None;
        let mut retry: Option<String> = None;
        let mut reply_copied = false;
        let mut open_changes = false;
        let mut job_out: Option<String> = None;
        let mut open_providers = false;
        let mut error_copied = false;
        let offset = store::local_offset_s();
        let today = store::local_day(now, offset);
        // Busca na conversa: as mensagens que têm o texto, e a que está em foco.
        let find_q = self.find.as_ref().map(|f| f.query.trim().to_string()).filter(|q| !q.is_empty());
        let hits = self.find.as_ref().map(|f| find_hits(&msgs, &f.query)).unwrap_or_default();
        let (focus_hit, scroll_hit) = match &mut self.find {
            Some(f) => {
                f.total = hits.len();
                f.current = f.current.min(hits.len().saturating_sub(1));
                (hits.get(f.current).copied(), f.scroll)
            }
            None => (None, false),
        };
        if let Some(q) = &find_q {
            ui.data_mut(|d| d.insert_temp(find_highlight_id(), q.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(find_highlight_id()));
        }
        let mark = |ui: &mut Ui, i: usize, r: egui::Rect| {
            if hits.binary_search(&i).is_ok() {
                // Achado da busca: um traço na margem esquerda da mensagem (em tinta no que está em
                // foco, apagado nos outros), sem moldura passando da coluna.
                let current = focus_hit == Some(i);
                let bar = egui::Rect::from_min_max(egui::pos2(r.left() - 12.0, r.top() + 2.0), egui::pos2(r.left() - 9.0, r.bottom() - 2.0));
                ui.painter().rect_filled(bar, CornerRadius::same(2), if current { p.ink } else { p.border_strong });
                if current && scroll_hit {
                    ui.scroll_to_rect(r, Some(Align::Center));
                }
            }
        };
        let mut last_day: Option<i64> = None;
        let mut last_at: Option<u64> = None;
        let mut open_file: Option<String> = None;
        let mut i = 0;
        while i < msgs.len() {
            if !drew_new && new_from.is_some_and(|f| starts_new(&msgs, i, f)) {
                drew_new = true;
                ui.add_space(6.0);
                new_separator(ui, &p);
                ui.add_space(6.0);
            }
            match &msgs[i] {
                Msg::User { text, at_ms, model } => {
                    // Cada turno novo ganha mais respiro: separa da resposta (e do status) anterior.
                    ui.add_space(if i == 0 { 6.0 } else if compact { 16.0 } else { 26.0 });
                    // Turno de outro dia: o dia no meio da conversa ("Ontem", "12 de nov.").
                    if *at_ms > 0 {
                        let day = store::local_day(*at_ms, offset);
                        if last_day != Some(day) && (last_day.is_some() || day != today) {
                            day_separator(ui, &store::day_label(*at_ms, now, offset), &p);
                            ui.add_space(14.0);
                        } else if turn_break(last_at, *at_ms) {
                            // Pausa longa no mesmo dia: a hora em que a conversa voltou.
                            day_separator(ui, &store::clock(*at_ms, offset), &p);
                            ui.add_space(14.0);
                        }
                        last_day = Some(day);
                        last_at = Some(*at_ms);
                    }
                    // O modelo mudou desde o pedido anterior: uma marca entre os turnos.
                    if let Some(m) = model_switch(&msgs, i) {
                        day_separator(ui, &format!("Trocou para {m}"), &p);
                        ui.add_space(14.0);
                    }
                    // A mensagem que acabou de ser enviada entra subindo e clareando.
                    let age = store::now_ms().saturating_sub(*at_ms) as f32 / 1000.0;
                    let enter = if reduce || age >= BUBBLE_ANIM_S { 1.0 } else { egui::emath::easing::cubic_out(age / BUBBLE_ANIM_S) };
                    if enter < 1.0 {
                        ui.ctx().request_repaint();
                    }
                    turn_user = Some(i);
                    work_start = None;
                    reply = None;
                    let bubble = ui
                        .with_layout(Layout::right_to_left(Align::Min), |ui| {
                            ui.multiply_opacity(enter);
                            egui::Frame::new()
                                .outer_margin(Margin { top: ((1.0 - enter) * 8.0) as i8, bottom: 0, left: 0, right: 0 })
                                .fill(p.highlight)
                                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                                .inner_margin(Margin::symmetric(16, 12))
                                .show(ui, |ui| {
                                    ui.set_max_width(ui.available_width() * 0.8);
                                    // A mensagem que começou o swarm: a etiqueta no lugar do comando.
                                    let task = swarm::swarm_task(text).filter(|t| !t.is_empty());
                                    let shown = match task {
                                        Some(task) => {
                                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                                let (r, resp) = ui.allocate_exact_size(Vec2::new(tag_width(ui.painter(), "swarm"), TAG_H), Sense::hover());
                                                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Modo swarm"));
                                                paint_tag(ui.painter(), r.left_center(), "swarm", p.text2, p.border);
                                            });
                                            task
                                        }
                                        None => text.as_str(),
                                    };
                                    // Mensagem longa: o começo e "Mostrar tudo" embaixo (abre sozinha num achado da busca).
                                    let long_id = Id::unique(("msg-longa", sid, i));
                                    let open_long = ui.data(|d| d.get_temp::<bool>(long_id)).unwrap_or(false) || focus_hit == Some(i);
                                    let cut = user_preview(shown);
                                    // Recolhida, o texto vai sumindo embaixo, até o "Mostrar tudo".
                                    let fades = cut.is_some() && !open_long;
                                    let body = match cut {
                                        Some(head) if !open_long => head.to_owned(),
                                        _ => shown.to_owned(),
                                    };
                                    let draw = |ui: &mut Ui| {
                                        // O balão encosta à direita, mas as linhas dele começam à esquerda.
                                        let mut job = egui::text::LayoutJob::simple(body, FontId::proportional(theme::FS_READ), p.ink, ui.available_width());
                                        for s in &mut job.sections {
                                            s.format.line_height = Some(theme::FS_READ * 1.5);
                                        }
                                        let galley = ui.painter().layout_job(job);
                                        let slot = ui.painter().add(egui::Shape::Noop);
                                        let resp = ui.add(egui::Label::new(galley.clone()).selectable(true));
                                        if let Some(q) = &find_q {
                                            let at = resp.rect.min.to_vec2();
                                            let shapes = find_match_rects(&galley, q).into_iter().map(|r| egui::Shape::rect_filled(r.translate(at), CornerRadius::same(theme::RADIUS_XS), search_mark(&p))).collect();
                                            ui.painter().set(slot, egui::Shape::Vec(shapes));
                                        }
                                        if fades {
                                            let h = (theme::FS_READ * 1.5 * 1.6).min(resp.rect.height());
                                            let r = egui::Rect::from_min_max(egui::pos2(resp.rect.left(), resp.rect.bottom() - h), resp.rect.right_bottom());
                                            paint_fade(ui.painter(), r, p.highlight, false);
                                        }
                                    };
                                    if cut.is_some() {
                                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                            draw(ui);
                                            ui.add_space(2.0);
                                            let label = if open_long { "Mostrar menos".to_string() } else { format!("Mostrar tudo ({})", plural(shown.lines().count(), "linha", "linhas")) };
                                            if text_link(ui, &label, theme::FS_SMALL, &p).clicked() {
                                                ui.data_mut(|d| d.insert_temp(long_id, !open_long));
                                            }
                                        });
                                    } else {
                                        draw(ui);
                                    }
                                })
                                .response
                                .rect
                        })
                        .inner;
                    mark(ui, i, bubble);
                    user_rects.push(bubble);
                    if *at_ms > 0 {
                        let when = if store::local_day(*at_ms, offset) == today { format!("Enviada às {}", store::clock(*at_ms, offset)) } else { format!("Enviada em {}, {}", store::day_label(*at_ms, now, offset), store::clock(*at_ms, offset)) };
                        ui.interact(bubble, Id::unique(("hora-msg", sid, i)), Sense::hover()).on_hover_text(when);
                    }
                    // Ações da mensagem: aparecem embaixo do balão ao passar o mouse por ele.
                    let near = ui.rect_contains_pointer(bubble.expand2(Vec2::new(0.0, 24.0)));
                    let id = Id::unique(("acoes-msg", sid, i));
                    let t = anim(ui, id, near);
                    let row_h = if !model.is_empty() { 24.0 } else { ease_to(ui.ctx(), id.with("h"), if near { 24.0 } else { 4.0 }, theme::MOTION_FAST) };
                    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
                    // À esquerda, abrindo a resposta que vem embaixo: quem respondeu (o modelo daquele turno).
                    if !model.is_empty() {
                        let mark = egui::Rect::from_center_size(egui::pos2(row.left() + 7.0, row.center().y), Vec2::splat(14.0));
                        paint_agent_mark(ui.painter(), mark, AgentKind::Slim, p.text3);
                        // Turno em andamento: um arco gira sobre o anel (parado com "Reduzir animações").
                        let live = running && !msgs[i + 1..].iter().any(|m| matches!(m, Msg::User { .. }));
                        if live && !reduce {
                            let turn = (ui.input(|inp| inp.time) * LOGO_SPIN_HZ).fract() as f32;
                            paint_logo_arc(ui.painter(), mark.center(), mark.width() * 0.5, turn, p.ink);
                            ui.ctx().request_repaint();
                        }
                        let max_w = (bubble.right() - row.left() - 90.0).max(60.0);
                        let label = format!("Slim · {model}");
                        let r = paint_elided(ui.painter(), egui::pos2(row.left() + 20.0, row.center().y), &label, FontId::proportional(theme::FS_SMALL), p.text3, max_w);
                        let who = ui.interact(mark.union(r), Id::unique(("quem-respondeu", sid, i)), Sense::hover());
                        who.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Resposta do Slim com {model}")));
                        who.on_hover_text("Modelo que respondeu a esta mensagem");
                    } else if *at_ms > 0 && t > 0.0 {
                        let clock = store::clock(*at_ms, offset);
                        ui.painter().text(egui::pos2(bubble.left(), row.center().y), egui::Align2::LEFT_CENTER, clock, FontId::proportional(theme::FS_CAPTION), p.text3.gamma_multiply(t));
                    }
                    if t > 0.0 && row_h >= 18.0 {
                        let area = egui::Rect::from_min_max(egui::pos2(row.left(), row.top()), egui::pos2(bubble.right(), row.bottom()));
                        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(Layout::right_to_left(Align::Center)));
                        bar.multiply_opacity(t);
                        bar.spacing_mut().item_spacing.x = 2.0;
                        if icon_link(&mut bar, "✎", "Editar e reenviar", &p).clicked() {
                            edit = Some(text.clone());
                        }
                        if icon_link(&mut bar, "⧉", "Copiar", &p).clicked() {
                            bar.ctx().copy_text(text.clone());
                            copied = true;
                        }
                    }
                    i += 1;
                }
                Msg::Assistant { text } => {
                    let streaming = running && i + 1 == msgs.len();
                    // Narração no meio do turno (o agente seguiu trabalhando depois dela): um tom
                    // abaixo, para a resposta final se destacar. Escurece suave quando vira narração.
                    let dim = anim(ui, Id::unique(("narracao", sid, i)), is_narration(&msgs, i));
                    let pal = if dim > 0.0 { Palette { ink: p.ink.lerp_to_gamma(p.text2, dim), ..p } } else { p };
                    // Resposta chegando: as letras aparecem num ritmo constante (que acelera se o
                    // texto que chegou ficar para trás), e continuam depois do fim até alcançá-lo.
                    let id = Id::unique(("chegou", sid, i));
                    let now_t = ui.input(|inp| inp.time);
                    let total = text.chars().count();
                    let mut shown_n = total;
                    let prev = ui.data(|d| d.get_temp::<(f32, f64)>(id));
                    if !reduce && (streaming || prev.is_some_and(|(n, _)| (n as usize) < total)) {
                        let (n, last) = prev.unwrap_or((0.0, now_t));
                        let next = reveal_step(n, total, (now_t - last) as f32);
                        ui.data_mut(|d| d.insert_temp(id, (next, now_t)));
                        shown_n = next as usize;
                        // Só repinta enquanto há letras por mostrar: com tudo à vista, quem acorda a
                        // tela é o texto novo chegando (e o cursor, devagar).
                        if shown_n < total {
                            ui.ctx().request_repaint();
                        }
                    }
                    let revealing = shown_n < total;
                    if streaming || revealing {
                        let since = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id.with("desde"), || now_t));
                        let t = if reduce { 1.0 } else { anim_progress(ui.ctx(), since, PAGE_ANIM_S) };
                        // Cursor parado enquanto o texto corre; com o agente quieto, pisca devagar.
                        let grew = id.with("cresceu");
                        let (len, at) = ui.data(|d| d.get_temp::<(usize, f64)>(grew)).unwrap_or((0, now_t));
                        if len != total {
                            ui.data_mut(|d| d.insert_temp(grew, (total, now_t)));
                        }
                        let flowing = revealing || len != total || now_t - at < CARET_HOLD_S;
                        let on = reduce || flowing || ((now_t - at) * CARET_BLINK_HZ).fract() < 0.6;
                        let body = trim_partial_fence(text.char_indices().nth(shown_n).map_or(text.as_str(), |(b, _)| &text[..b]));
                        let caret = if !streaming { "" } else if on { CARET } else { CARET_OFF };
                        let shown = format!("{body}{caret}");
                        ui.scope(|ui| {
                            ui.multiply_opacity(t);
                            markdown_lite_cached(ui, &shown, &pal, &mut self.md_cache);
                        });
                        if !reduce {
                            // Parado: o cursor troca a cada piscada. Correndo: acorda quando a pausa
                            // do cursor aceso acaba.
                            let wait = if flowing { CARET_HOLD_S } else { 0.09 };
                            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait));
                        }
                    } else {
                        // Resposta longa (a final do turno): os títulos dela num índice no alto e
                        // "Recolher", que deixa só o começo.
                        // Só as grandes passam pela conta (o texto curto nunca chega a 24 blocos).
                        let parsed = (text.len() > 1200 && !is_narration(&msgs, i)).then(|| md_blocks_cached(&mut self.md_cache, text));
                        let blocks: &[MdBlock] = parsed.as_deref().unwrap_or(&[]);
                        let long = parsed.is_some() && long_reply(text, blocks);
                        let fold_id = Id::unique(("resposta-recolhida", sid, i));
                        let tops_id = Id::unique(("titulos-da-resposta", sid, i));
                        let folded = long && focus_hit != Some(i) && ui.data(|d| d.get_temp::<bool>(fold_id)).unwrap_or(false);
                        let mut jump: Option<usize> = None;
                        if long {
                            let heads: Vec<&str> = blocks.iter().filter_map(|b| if let MdBlock::Heading(h) = b { Some(h.as_str()) } else { None }).collect();
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(10.0, 2.0);
                                if heads.len() >= 3 && !folded {
                                    ui.label(RichText::new("Nesta resposta").size(theme::FS_SMALL).color(p.text3));
                                    for (k, h) in heads.iter().enumerate() {
                                        if text_link(ui, &elide_chars(h, 40), theme::FS_SMALL, &p).on_hover_text("Ir para esta parte").clicked() {
                                            jump = Some(k);
                                        }
                                    }
                                }
                                let label = if folded { "Mostrar a resposta inteira" } else { "Recolher" };
                                if text_link(ui, label, theme::FS_SMALL, &p).clicked() {
                                    ui.data_mut(|d| d.insert_temp(fold_id, !folded));
                                }
                            });
                            ui.add_space(2.0);
                        }
                        let md_top = ui.cursor().top();
                        if let Some(k) = jump
                            && let Some(off) = ui.data(|d| d.get_temp::<Vec<f32>>(tops_id)).and_then(|v| v.get(k).copied())
                        {
                            let at = egui::Rect::from_min_size(egui::pos2(ui.cursor().left(), md_top + off), Vec2::new(1.0, 28.0));
                            ui.scroll_to_rect(at.expand(8.0), Some(Align::TOP));
                        }
                        if folded {
                            let cut = fold_cut(blocks);
                            let r = ui.scope(|ui| markdown_lite_blocks(ui, &blocks[..cut], &pal)).response.rect;
                            ui.horizontal(|ui| {
                                if text_link(ui, &format!("Mostrar o resto ({})", plural(blocks.len() - cut, "bloco", "blocos")), theme::FS_SMALL, &p).clicked() {
                                    ui.data_mut(|d| d.insert_temp(fold_id, false));
                                }
                            });
                            mark(ui, i, r);
                            reply = Some((i, r));
                            ui.add_space(4.0);
                            i += 1;
                            continue;
                        }
                        if long {
                            ui.data_mut(|d| d.insert_temp(heading_sink_id(), Vec::<f32>::new()));
                        }
                        let avail_w = ui.available_width();
                        let len = text.len();
                        let sig = text_sig(text);
                        let r = if let Some(&(clen, csig, cw, ch)) = self.msg_heights.get(&(sid, i))
                            && clen == len
                            && csig == sig
                            && (cw - avail_w).abs() < 1.0
                            && !(focus_hit == Some(i) && scroll_hit)
                            && {
                                let top = ui.cursor().top();
                                let clip = ui.clip_rect().expand(160.0);
                                top > clip.bottom() || top + ch < clip.top()
                            }
                        {
                            ui.allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover()).0
                        } else {
                            let rect = ui.scope(|ui| markdown_lite_cached(ui, text, &pal, &mut self.md_cache)).response.rect;
                            if self.msg_heights.len() >= 2000 {
                                self.msg_heights.clear();
                            }
                            self.msg_heights.insert((sid, i), (len, sig, avail_w, rect.height()));
                            rect
                        };
                        // Onde ficou cada título (para o índice), relativo ao começo da resposta.
                        if long && let Some(tops) = ui.data_mut(|d| d.remove_temp::<Vec<f32>>(heading_sink_id())) && !tops.is_empty() {
                            let offs: Vec<f32> = tops.iter().map(|t| t - md_top).collect();
                            ui.data_mut(|d| d.insert_temp(tops_id, offs));
                        }
                        mark(ui, i, r);
                        reply = Some((i, r));
                    }
                    // Até o que vem embaixo (outro bloco de passos, a linha do fim): 10 px com os 6
                    // entre itens; o bloco fica a 2 px do texto que ele abre.
                    ui.add_space(4.0);
                    i += 1;
                }
                Msg::Status { text, is_error, at_ms } => {
                    // O que foi junto com a mensagem: etiquetas, uma por arquivo ou comando.
                    if !*is_error && let Some(items) = attachment_items(text) {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            ui.label(RichText::new("Anexos").size(theme::FS_SMALL).color(p.text3));
                            for (name, tip, shell) in &items {
                                attachment_chip(ui, &p, if *shell { ">_" } else { "📄" }, name).on_hover_text(tip);
                            }
                        });
                        ui.add_space(4.0);
                        i += 1;
                        continue;
                    }
                    // Aviso de um comando em segundo plano: uma linha de passo, nunca o fim do turno.
                    if !*is_error && let Some(job) = job_notice(text) {
                        let target = format!("{} · {}", job.id, job.outcome);
                        let took = job.secs.map(fmt_secs).unwrap_or_default();
                        // Recuado como os passos de um bloco (que ficam 8 px para dentro): o ícone cai na mesma coluna.
                        let step = StepRow { glyph: ">_", verb: "Segundo plano", target: &target, prose: false, error: job.failed, running: false, took: &took, stats: None, enter: 1.0, flash: 0.0, indent: 8.0, note: None, share: 0.0, slow: false };
                        if tool_row(ui, &p, step).on_hover_text("Comando que o agente deixou em segundo plano. Clique para ver a saída.").clicked() {
                            job_out = Some(job.id.to_string());
                        }
                        ui.add_space(4.0);
                        i += 1;
                        continue;
                    }
                    let c = if *is_error { p.danger } else { p.text3 };
                    // O mesmo erro repetido logo em seguida vira um cartão só, com a contagem.
                    let reps = if *is_error { msgs[i + 1..].iter().take_while(|m| matches!(m, Msg::Status { text: t, is_error: true, .. } if t == text)).count() } else { 0 };
                    // Os avisos de job que chegam depois não tiram do status o papel de fim do turno.
                    let last_of_turn = msgs[i + 1 + reps..]
                        .iter()
                        .take_while(|m| !matches!(m, Msg::User { .. }))
                        .all(|m| matches!(m, Msg::Status { text, is_error: false, .. } if is_aside(text)));
                    let ago = (*at_ms > 0).then(|| match store::relative_time(*at_ms, now).as_str() {
                        "agora" => "agora".to_string(),
                        t => format!("há {t}"),
                    });
                    // A linha do fim entra clareando; as ações aparecem por um instante e depois
                    // só com o mouse por perto.
                    let age = if *at_ms > 0 { now.saturating_sub(*at_ms) as f32 / 1000.0 } else { f32::MAX };
                    let enter = if reduce || age >= BUBBLE_ANIM_S { 1.0 } else { egui::emath::easing::cubic_out(age / BUBBLE_ANIM_S) };
                    let fresh = if age < ACTIONS_SHOWN_S { 1.0 } else { (1.0 - (age - ACTIONS_SHOWN_S) / theme::MOTION_PAGE).clamp(0.0, 1.0) };
                    if enter < 1.0 || fresh > 0.0 {
                        ui.ctx().request_repaint();
                    }
                    // Arquivos que este turno editou (sem os passos que falharam) e as linhas de cada um.
                    let mut files: Vec<TurnFile> = Vec::new();
                    if let Some(u) = turn_user {
                        for (k, m) in msgs.iter().enumerate().take(i).skip(u + 1) {
                            if let Msg::Tool { name, input, is_error: false, .. } = m {
                                let f = self.facts(sid, k, name, input);
                                add_turn_files(&mut files, &f.files, f.stats);
                            }
                        }
                    }
                    let row_w = ui.available_width();
                    // "Concluído" abre (ou fecha) os passos daquele turno; o tempo e a contagem ficam
                    // só no cabeçalho do bloco.
                    let shown = done_label(text, work_start.is_some());
                    let tip = match (&ago, work_start.is_some()) {
                        (Some(a), true) => format!("Mostra os passos. Terminou {a}."),
                        (None, true) => "Mostra os passos.".to_string(),
                        (Some(a), false) => format!("Terminou {a}"),
                        (None, false) => String::new(),
                    };
                    // Com arquivos mudados, o fim do turno vai no cabeçalho do cartão ("Concluído ·
                    // 1 arquivo alterado"), sem uma linha só para ele.
                    let in_card = !files.is_empty() && hosts_changes_card(&msgs, i, running);
                    // O estado do git de cada arquivo (A, M, D), quando já se sabe.
                    // Só perto da tela: o git não precisa ser lido para um cartão que ninguém vê.
                    let near = ui.clip_rect().expand(400.0).contains(ui.cursor().min);
                    let marks = if in_card && near { self.turn_file_marks(ui.ctx(), sid, &files) } else { Vec::new() };
                    let srow = if in_card && !*is_error {
                        let out = ui.scope(|ui| {
                            ui.multiply_opacity(enter);
                            let lead = CardLead { text: &shown, color: c, tip: &tip, toggles: work_start.is_some() };
                            changes_card(ui, &p, Id::unique(("mudancas-do-turno", sid, i)), &files, &marks, Some(lead))
                        });
                        let (pick, head) = out.inner;
                        match pick {
                            Some(CardPick::File(f)) => open_file = Some(f),
                            Some(CardPick::All) => open_changes = true,
                            Some(CardPick::Lead) => toggle_work = work_start,
                            None => {}
                        }
                        head
                    } else {
                        let row = ui.scope(|ui| {
                            ui.multiply_opacity(enter);
                            if *is_error {
                                // Erro: um cartão neutro na largura da conversa. No alto, o ícone (a única
                                // peça em cor), o título e há quanto tempo; embaixo, alinhados ao título,
                                // o detalhe técnico e "Tentar de novo".
                                let (title, detail) = error_parts(text);
                                let kind = error_kind(text);
                                let can_retry = last_of_turn && !running && turn_user.is_some();
                                let turn_model = turn_user.and_then(|u| match &msgs[u] {
                                    Msg::User { model, .. } => Some(model.as_str()),
                                    _ => None,
                                });
                                let right = match (reps, &ago) {
                                    (0, a) => a.clone(),
                                    (n, Some(a)) => Some(format!("{}× · {a}", n + 1)),
                                    (n, None) => Some(format!("{}×", n + 1)),
                                };
                                notice_card(ui, &p, |ui| {
                                    notice_head(ui, &p, "alert", p.danger, &title, right.as_deref());
                                    notice_body(ui, |ui| {
                                        if !detail.is_empty() {
                                            notice_detail(ui, &p, &detail);
                                        }
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            // A saída que cada tipo de erro pede, antes de tentar de novo. A
                                            // primeira ação do cartão é a principal (fundo cheio); as outras, contorno.
                                            let own_action = matches!(kind, ErrorKind::Login) || (matches!(kind, ErrorKind::Context) && can_retry);
                                            match kind {
                                                ErrorKind::Login if Btn::new("Conectar provedor", Kind::Primary).small().icon("plug", p.page).show(ui, &p).on_hover_text("Abre Configurações → Provedores").clicked() => {
                                                    open_providers = true;
                                                }
                                                ErrorKind::Context if can_retry && Btn::new("Resumir a conversa", Kind::Primary).small().show(ui, &p).on_hover_text("Roda /compact: resume o histórico para caber na janela do modelo").clicked() => {
                                                    retry = Some(COMPACT_COMMAND.to_string());
                                                }
                                                _ => {}
                                            }
                                            if can_retry {
                                                // Limite de uso: o botão espera o tempo que o provedor pediu.
                                                let wait = match kind {
                                                    ErrorKind::Limit(secs) if *at_ms > 0 => (*at_ms + secs * 1000).saturating_sub(now),
                                                    _ => 0,
                                                };
                                                let label = if wait > 0 { format!("Tentar de novo em {}", fmt_secs(wait.div_ceil(1000))) } else { "Tentar de novo".to_string() };
                                                if wait > 0 {
                                                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                                                }
                                                // Esperando o tempo do limite, o principal fica desligado (fundo neutro): o ícone acompanha o texto apagado.
                                                let (kind_btn, icon_c) = if own_action { (Kind::Secondary, p.text2) } else if wait > 0 { (Kind::Primary, p.text3) } else { (Kind::Primary, p.page) };
                                                let btn = Btn::new(&label, kind_btn).small().icon("↻", icon_c).enabled(wait == 0);
                                                if btn.show(ui, &p).on_hover_text("Manda a mesma mensagem outra vez").clicked()
                                                    && let Some(u) = turn_user
                                                    && let Msg::User { text: asked, .. } = &msgs[u]
                                                {
                                                    retry = Some(asked.clone());
                                                }
                                            }
                                            if icon_link(ui, "⧉", "Copiar detalhes", &p).on_hover_text("Copia o erro com o modelo e a hora, para colar numa issue").clicked() {
                                                ui.ctx().copy_text(error_report(text, turn_model.unwrap_or(""), *at_ms, now, offset));
                                                error_copied = true;
                                            }
                                        });
                                    });
                                });
                                return;
                            }
                            ui.horizontal(|ui| {
                                ui.set_min_height(20.0);
                                let label = ui.add(egui::Label::new(RichText::new(&shown).size(theme::FS_SMALL).color(c)).wrap().sense(if work_start.is_some() { Sense::click() } else { Sense::hover() }));
                                if let Some(ws) = work_start {
                                    if label.hovered() {
                                        let r = label.rect;
                                        ui.painter().hline(r.x_range(), r.bottom() - 1.0, Stroke::new(1.0, c));
                                    }
                                    if label.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&tip).clicked() {
                                        toggle_work = Some(ws);
                                    }
                                } else if !tip.is_empty() {
                                    label.on_hover_text(&tip);
                                }
                            });
                        });
                        egui::Rect::from_min_size(row.response.rect.min, Vec2::new(row_w, row.response.rect.height()))
                    };
                    // Turno que parou com erro depois de mudar arquivos: o cartão vem embaixo do erro.
                    if *is_error && in_card {
                        let out = ui.scope(|ui| {
                            ui.multiply_opacity(enter);
                            changes_card(ui, &p, Id::unique(("mudancas-do-turno", sid, i)), &files, &marks, None)
                        });
                        match out.inner.0 {
                            Some(CardPick::File(f)) => open_file = Some(f),
                            Some(CardPick::All) => open_changes = true,
                            Some(CardPick::Lead) => toggle_work = work_start,
                            None => {}
                        }
                    }
                    // Ações da resposta: aparecem ao passar o mouse pela resposta ou pelo status dela.
                    if let (false, true, false, Some((_, rr))) = (*is_error, last_of_turn, running, reply) {
                        let hover = anim(ui, Id::unique(("acoes-resposta", sid, i)), ui.rect_contains_pointer(rr.union(srow)));
                        let t = hover.max(if reduce { 0.0 } else { fresh * enter });
                        if t > 0.0 {
                            let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(srow).layout(Layout::right_to_left(Align::Center)));
                            bar.multiply_opacity(t);
                            bar.spacing_mut().item_spacing.x = 2.0;
                            if let Some(u) = turn_user
                                && let Msg::User { text: asked, .. } = &msgs[u]
                                && icon_link(&mut bar, "↻", "Tentar de novo", &p).on_hover_text("Manda a mesma mensagem outra vez").clicked()
                            {
                                retry = Some(asked.clone());
                            }
                            if let Some((ri, _)) = reply
                                && let Msg::Assistant { text: answer } = &msgs[ri]
                                && icon_link(&mut bar, "⧉", "Copiar resposta", &p).clicked()
                            {
                                bar.ctx().copy_text(answer.clone());
                                reply_copied = true;
                            }
                            // Quando a resposta chegou (a resposta não guarda a hora; vale o que veio logo depois).
                            if let Some((ri, _)) = reply
                                && let Some(at) = reply_time(&msgs, ri)
                            {
                                bar.add_space(6.0);
                                bar.label(RichText::new(format!("Respondida {}", when_label(at, now, offset))).size(theme::FS_CAPTION).color(p.text3));
                            }
                        }
                    }
                    ui.add_space(if *is_error || in_card { if compact { 8.0 } else { 12.0 } } else { 4.0 });
                    i += 1 + reps;
                }
                Msg::Tool { .. } | Msg::Thinking { .. } => {
                    // Passos seguidos viram um bloco "Trabalhou por Xs", como no original.
                    let start = i;
                    while i < msgs.len() && matches!(msgs[i], Msg::Tool { .. } | Msg::Thinking { .. }) {
                        i += 1;
                    }
                    let active = running && i == msgs.len();
                    work_start = Some(start);
                    self.work_group(ui, sid, start, &msgs[start..i], active, now, None);
                }
            }
        }
        // Sem passos ainda: o mesmo bloco "Trabalhando", já aberto, em vez de um "Pensando…" solto.
        if running && !matches!(msgs.last(), Some(Msg::Tool { .. } | Msg::Thinking { .. } | Msg::Assistant { .. })) {
            let since = turn_user.and_then(|u| match &msgs[u] {
                Msg::User { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                _ => None,
            });
            self.work_group(ui, sid, msgs.len(), &[], true, now, since);
        }
        // ⌥↑ / ⌥↓: o pedido anterior ou o próximo, a partir do alto da tela. Com o campo de mensagem
        // em foco, só se ele estiver vazio (lá o ⌥↑ anda pelo texto).
        let focus = ui.memory(|m| m.focused());
        if focus.is_none() || (focus == Some(composer_id()) && self.composer.trim().is_empty()) {
            let (up, down) = ui.input_mut(|inp| (inp.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp), inp.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown)));
            let top = ui.clip_rect().top() + 8.0;
            let to = if up {
                user_rects.iter().rev().find(|r| r.top() < top - 4.0)
            } else if down {
                user_rects.iter().find(|r| r.top() > top + 4.0)
            } else {
                None
            };
            if let Some(r) = to {
                ui.scroll_to_rect(r.expand(8.0), Some(Align::TOP));
            }
        }
        ui.spacing_mut().item_spacing = spacing_before;
        if let Some(s) = self.store.session_mut(sid) {
            s.messages = msgs;
        }
        if copied {
            self.toast_with("Mensagem copiada.", ToastIcon::Ok, None);
        }
        if reply_copied {
            self.toast_with("Resposta copiada.", ToastIcon::Ok, None);
        }
        if let Some(start) = toggle_work {
            // O mesmo id que o bloco de passos usa (desenhado neste mesmo Ui).
            let id = ui.make_persistent_id(("work", sid, start));
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
            state.toggle(ui);
            state.store(ui.ctx());
        }
        if let Some(text) = retry {
            self.send(sid, text);
        }
        if let Some(f) = open_file {
            self.show_file_diff(ui.ctx(), sid, &f);
        } else if open_changes {
            self.store.settings.show_workspace = true;
            self.ws.tab = Some(WsTab::Changes);
            self.ws.changes_at = None;
            self.mark_dirty();
        }
        if let Some(text) = edit {
            // O texto volta para o campo, pronto para ajustar e mandar de novo.
            self.composer = text;
            ui.memory_mut(|m| m.request_focus(composer_id()));
        }
        if let Some(cmd) = ui.data_mut(|d| d.remove_temp::<String>(terminal_request_id())) {
            self.take_to_terminal(ui.ctx(), cmd);
        }
        if let Some(file) = ui.data_mut(|d| d.remove_temp::<String>(file_request_id())) {
            self.open_project_file(ui.ctx(), sid, &file);
        }
        if open_providers {
            self.open_providers();
        }
        if error_copied {
            self.toast_with("Detalhes do erro copiados.", ToastIcon::Ok, None);
        }
        // "Ver saída" de um job: a resposta do Slim entra na conversa como um passo.
        if let Some(job) = job_out {
            let engine = self.store.session(sid).and_then(|s| Some((s.agent_session.clone()?, self.run_cwd(s)?)));
            if !engine.is_some_and(|(id, cwd)| crate::slim::job_output(&cwd, &id, &job)) {
                self.toast("O Slim desta conversa já fechou: a saída do job não está mais disponível.");
            }
        }
        // "Pedir para corrigir" num passo que falhou.
        if let Some(text) = ui.data_mut(|d| d.remove_temp::<String>(fix_request_id())) {
            self.send(sid, text);
        }
        ui.data_mut(|d| d.remove::<String>(find_highlight_id()));
    }

    /// Abre no painel do projeto (aba Arquivos) um arquivo citado na conversa, se estiver dentro
    /// da pasta do projeto.
    fn open_project_file(&mut self, ctx: &egui::Context, sid: u64, rel: &str) {
        let Some((pid, root)) = self.store.session(sid).and_then(|s| self.store.project(s.project_id)).map(|p| (p.id, p.path.clone())) else { return };
        let path = Path::new(rel);
        let full = if path.is_absolute() { path.to_path_buf() } else { root.join(rel.trim_start_matches("./")) };
        let inside = full.canonicalize().ok().zip(root.canonicalize().ok()).is_some_and(|(f, r)| f.starts_with(r));
        if !inside || !full.is_file() {
            self.toast(format!("Não achei {rel} na pasta do projeto."));
            return;
        }
        if self.ws.project != Some(pid) {
            self.ws = WsState { project: Some(pid), ..Default::default() };
        }
        self.store.settings.show_workspace = true;
        self.ws.tab = Some(WsTab::Files);
        self.open_preview(ctx, &full);
        self.mark_dirty();
    }

    /// Põe o comando no campo do terminal do painel do projeto, com o foco nele: a pessoa confere
    /// e roda com Enter (nada roda sozinho).
    fn take_to_terminal(&mut self, ctx: &egui::Context, cmd: String) {
        let Some(pid) = self.selected_project_id() else { return };
        if self.ws.project != Some(pid) {
            self.ws = WsState { project: Some(pid), ..Default::default() };
        }
        self.store.settings.show_workspace = true;
        self.swarm_ui.open = false;
        self.ws.tab = Some(WsTab::Terminal);
        self.ws.focus_term = true;
        self.ws.term_hist = None;
        let id = Id::unique("term-input");
        let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cmd.chars().count()))));
        st.store(ctx, id);
        self.ws.term_input = cmd;
        ctx.memory_mut(|m| m.request_focus(id));
        self.mark_dirty();
    }

    /// Bloco de passos do agente. `since` marca o começo quando ainda não há passo (o envio da mensagem).
    #[allow(clippy::too_many_arguments)]
    fn work_group(&mut self, ui: &mut Ui, sid: u64, start: usize, steps: &[Msg], active: bool, now: u64, since: Option<u64>) {
        let p = self.palette;
        let first = steps
            .iter()
            .find_map(|m| match m {
                Msg::Tool { started_ms, .. } if *started_ms > 0 => Some(*started_ms),
                Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                _ => None,
            })
            .or(since);
        let last = if active {
            Some(now)
        } else {
            steps.iter().rev().find_map(|m| match m {
                Msg::Tool { ended_ms, started_ms, .. } if *ended_ms > 0 || *started_ms > 0 => Some((*ended_ms).max(*started_ms)),
                Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                _ => None,
            })
        };
        let secs = match (first, last) {
            (Some(a), Some(b)) => Some(b.saturating_sub(a) / 1000),
            _ => None,
        };
        let n = steps.iter().filter(|m| matches!(m, Msg::Tool { .. })).count();
        let failed = steps.iter().filter(|m| matches!(m, Msg::Tool { is_error: true, .. })).count();
        let reduce = self.store.settings.reduce_motion;
        let waiting_on = if active && steps.is_empty() { self.turn_model(sid) } else { String::new() };
        let mut copied = false;
        let mut open_diff: Option<String> = None;
        let id = ui.make_persistent_id(("work", sid, start));
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, active);
        // Aberto sozinho enquanto trabalha; quando o agente segue adiante (a resposta começa a
        // chegar, ou ele termina), o bloco que abriu sozinho recolhe com a mesma animação.
        let key = (sid, start);
        if active {
            if self.auto_open.insert(key) && !state.is_open() {
                state.set_open(true);
            }
        } else if self.auto_open.contains(&key) && self.auto_closed.insert(key) {
            state.set_open(false);
        }
        // O tempo e a contagem do turno ficam só aqui (a linha "Concluído" não repete).
        // Sem passo para dizer (ou com o bloco aberto), vale o que o Slim informa agora
        // ("conectando ao provedor"), que passa e não fica na conversa.
        let doing = if active {
            let step = if state.is_open() { None } else { activity_label(steps) };
            step.or_else(|| self.activity.get(&sid).cloned()).map(|a| lower_first(&a))
        } else {
            None
        };
        let title = work_title(active, secs, n, doing.as_deref());
        // Fechado e pronto: os tipos de passo e o arquivo mais mexido, sem precisar abrir.
        let summary = if active || n == 0 { None } else { Some(self.work_summary(sid, start, steps)) };
        let header = ui.horizontal(|ui| {
            let font = FontId::proportional(theme::FS_UI);
            let small = FontId::proportional(theme::FS_SMALL);
            let text_w = if active { tabular_width(ui.painter(), &title, &font) } else { ui.painter().layout_no_wrap(title.clone(), font.clone(), Color32::PLACEHOLDER).size().x };
            // Passo que falhou: o título segue neutro e só o aviso no fim fica vermelho (falhar um
            // grep ou um teste é comum e não faz o bloco todo virar erro).
            let fail_g = (failed > 0).then(|| ui.painter().layout_no_wrap(format!(" · {}", plural(failed, "falhou", "falharam")), font.clone(), p.danger));
            let fail_w = fail_g.as_ref().map_or(0.0, |g| g.size().x);
            let file_g = summary.as_ref().and_then(|(_, f)| f.as_ref()).map(|f| ui.painter().layout_no_wrap(elide_middle(f, 32), small.clone(), Color32::PLACEHOLDER));
            let extra = summary.as_ref().map_or(0.0, |(g, _)| 8.0 + g.len() as f32 * SUMMARY_ICON_STEP + file_g.as_ref().map_or(0.0, |g| g.size().x + 4.0));
            let (r, resp) = ui.allocate_exact_size(Vec2::new((text_w + fail_w + 36.0 + extra).min(ui.available_width()), 22.0), Sense::click());
            let said = if failed > 0 { format!("{title}, {}", plural(failed, "passo falhou", "passos falharam")) } else { title.clone() };
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, state.is_open(), &said));
            let h = anim(ui, resp.id.with("hover"), resp.hovered());
            // Trabalhando: um fundo leve marca o bloco vivo; some quando o agente termina.
            let live = anim(ui, resp.id.with("vivo"), active);
            let fill = p.hover.gamma_multiply((0.7 * live).max(h));
            if fill.a() > 0 {
                ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), fill);
            }
            // A seta gira junto com o bloco que abre/fecha.
            paint_chevron(ui.painter(), r.left_center() + Vec2::new(10.0, 0.0), state.openness(ui.ctx()), p.text3.lerp_to_gamma(p.ink, h));
            let c = p.text3.lerp_to_gamma(p.text2, live).lerp_to_gamma(p.ink, h);
            let fail_at = |x: f32| {
                if let Some(g) = fail_g.clone() {
                    ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, p.danger);
                }
                x + fail_w
            };
            // Com o tempo correndo, algarismos de largura fixa: o texto não treme a cada segundo.
            if active {
                let w = paint_tabular(ui.painter(), r.left_center() + Vec2::new(24.0, 0.0), &title, &font, c);
                fail_at(r.left() + 24.0 + w);
            } else {
                let t = paint_elided(ui.painter(), r.left_center() + Vec2::new(24.0, 0.0), &title, font, c, r.width() - 30.0 - extra - fail_w);
                let t_right = fail_at(t.right());
                // O resumo some enquanto o bloco abre: aberto, os próprios passos dizem isso.
                let shut = 1.0 - state.openness(ui.ctx());
                if let Some((glyphs, _)) = &summary
                    && shut > 0.0
                {
                    // Os ícones um tom abaixo do nome do arquivo e com mais ar entre eles: leem como
                    // um resumo, não como uma fileira de botões.
                    let ink = p.text3.lerp_to_gamma(p.text2, h).gamma_multiply(shut);
                    let mut x = t_right + 8.0 + 9.0;
                    for g in glyphs {
                        paint_icon(ui.painter(), egui::pos2(x, r.center().y), g, 12.0, ink.gamma_multiply(0.75));
                        x += SUMMARY_ICON_STEP;
                    }
                    if let Some(g) = file_g {
                        ui.painter().galley(egui::pos2(x - 5.0, r.center().y - g.size().y / 2.0), g, ink);
                    }
                }
            }
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
            resp
        });
        if header.inner.clicked() {
            state.toggle(ui);
        }
        // Com o foco no cabeçalho: → abre, ← fecha (↑ ↓ andam entre as linhas).
        if header.inner.has_focus() {
            if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)) {
                state.set_open(true);
            }
            if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                state.set_open(false);
            }
        }
        // Trabalho longo: enquanto roda, só os últimos passos; o resto abre num clique.
        let drawn = steps.len();
        let all_id = id.with("todos");
        let show_all = ui.data(|d| d.get_temp::<bool>(all_id)).unwrap_or(false);
        let live_phase = if active {
            self.activity
                .get(&sid)
                .filter(|a| !a.starts_with("Conectando") && !a.starts_with("Esperando o primeiro byte") && !a.starts_with("Conexão aberta"))
                .map(|a| format!("{}…", a.trim_end_matches(['.', '…'])))
        } else {
            None
        };
        let hidden = if active && !show_all && drawn > KEEP_STEPS + 1 { drawn - KEEP_STEPS } else { 0 };
        state.show_body_unindented(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let top = ui.cursor().top();
                // A linha-guia vai do cabeçalho até o último passo, sem sobrar embaixo dele.
                let mut guide_end = top;
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    if hidden > 0 {
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            if text_link(ui, &format!("Mostrar mais {}", plural(hidden, "passo", "passos")), theme::FS_SMALL, &p).clicked() {
                                ui.data_mut(|d| d.insert_temp(all_id, true));
                            }
                        });
                        ui.add_space(4.0);
                    }
                    // Passos iguais em sequência viram uma linha ("Leu 6 arquivos") que abre.
                    let runs = step_runs(steps);
                    let mut skip_to = 0;
                    let mut group_end = 0;
                    // O mais demorado do bloco (com 3 passos ou mais e 2 s ou mais) marca a régua dos tempos.
                    let durs: Vec<u64> = steps.iter().map(|m| match m {
                        Msg::Tool { started_ms, ended_ms, output: Some(_), .. } if *started_ms > 0 => ended_ms.saturating_sub(*started_ms),
                        _ => 0,
                    }).collect();
                    let max_ms = durs.iter().copied().max().unwrap_or(0);
                    let ruler = n >= 3 && max_ms >= 2000;
                    let share_of = |d: u64| if ruler { d as f32 / max_ms as f32 } else { 0.0 };
                    let tail = if active { self.live_tail.get(&sid).cloned().unwrap_or_default() } else { Vec::new() };
                    let idle = !self.busy(sid);
                    let last_tool = steps.iter().rposition(|m| matches!(m, Msg::Tool { .. }));
                    for (k, m) in steps.iter().enumerate().take(drawn).skip(hidden) {
                        if k < skip_to {
                            continue;
                        }
                        if let Some(&(_, len)) = runs.iter().find(|(g, _)| *g == k) {
                            let gid = id.with(("grupo", k));
                            let open_g = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or(false);
                            let run = &steps[k..k + len];
                            let (glyph, verb) = match &run[0] {
                                Msg::Tool { name, .. } => tool_icon(name),
                                _ => ("•", String::new()),
                            };
                            let mut lines = Vec::new();
                            let mut stats: Option<(usize, usize)> = None;
                            for (j, m) in run.iter().enumerate() {
                                if let Msg::Tool { name, input, .. } = m {
                                    let f = self.facts(sid, start + k + j, name, input);
                                    lines.push(f.summary.clone());
                                    if let Some((a, d)) = f.stats {
                                        let (sa, sd) = stats.unwrap_or((0, 0));
                                        stats = Some((sa + a, sd + d));
                                    }
                                }
                            }
                            let total: u64 = durs[k..k + len].iter().sum();
                            let took = if total >= 1000 { fmt_ms(total) } else { String::new() };
                            let target = run_noun(&verb, len);
                            // "Executou 3 programas", não "Executou programa 3 programas".
                            let verb = verb.strip_suffix(" programa").unwrap_or(&verb).to_string();
                            let row = tool_row(ui, &p, StepRow { glyph, verb: &verb, target: &target, prose: true, error: false, running: false, took: &took, stats, enter: 1.0, flash: 0.0, indent: 0.0, note: None, share: share_of(total), slow: false });
                            guide_end = row.rect.center().y;
                            let focused = row.has_focus();
                            let tip = if row.hovered() { format!("{}\n\n{}", lines.join("\n"), if open_g { "Clique para juntar de novo" } else { "Clique para ver cada passo" }) } else { String::new() };
                            let mut flip = row.on_hover_text(tip).clicked();
                            if focused {
                                let (right, left) = ui.input_mut(|inp| (inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight), inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)));
                                flip |= (right && !open_g) || (left && open_g);
                            }
                            if flip {
                                ui.data_mut(|d| d.insert_temp(gid, !open_g));
                            }
                            if !open_g {
                                skip_to = k + len;
                                continue;
                            }
                            group_end = k + len;
                        }
                        match m {
                            Msg::Tool { name, input, output, is_error, started_ms, ended_ms, .. } => {
                                let (glyph, verb) = tool_icon(name);
                                let tid = ui.make_persistent_id(("tool", sid, start + k));
                                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), tid, false);
                                let running = output.is_none() && active;
                                let end = if running { now } else { *ended_ms };
                                let took = step_took(*started_ms, end);
                                let facts = self.facts(sid, start + k, name, input);
                                let todos = &facts.todos;
                                let mut target = match todos {
                                    Some(items) => format!("{} de {} feitas", items.iter().filter(|(_, s)| *s == TodoState::Done).count(), items.len()),
                                    None => elide_chars(&facts.summary, 80),
                                };
                                let verb = if running { running_verb(&verb).to_string() } else { verb };
                                if running {
                                    target.push('…');
                                }
                                // O passo novo entra; o que acabou de terminar mostra um ✓ por um instante.
                                let since = |at: u64| if at > 0 { now.saturating_sub(at) as f32 / 1000.0 } else { f32::MAX };
                                let enter = if reduce { 1.0 } else { egui::emath::easing::cubic_out((since(*started_ms) / theme::MOTION_PAGE).min(1.0)) };
                                let flash = if reduce || running { 0.0 } else { 1.0 - (since(*ended_ms) / STEP_FLASH_S).min(1.0) };
                                if enter < 1.0 || flash > 0.0 {
                                    ui.ctx().request_repaint();
                                }
                                let note = match output {
                                    Some(o) if !*is_error && verb == "Buscou" => search_hits(o).map(|n| if n == 0 { "nada encontrado".to_string() } else { plural(n, "resultado", "resultados") }),
                                    // O programa diz o que houve: o que ele devolveu ou a primeira linha do console.
                                    Some(o) if !*is_error && name == "codemode" => program_note(o),
                                    _ => None,
                                };
                                let d = durs[k];
                                let step = StepRow {
                                    glyph,
                                    verb: &verb,
                                    target: &target,
                                    prose: todos.is_some(),
                                    error: *is_error,
                                    running,
                                    took: &took,
                                    stats: facts.stats,
                                    enter,
                                    flash,
                                    indent: if k < group_end { 16.0 } else { 0.0 },
                                    note: note.as_deref(),
                                    share: share_of(d),
                                    slow: ruler && d == max_ms,
                                };
                                let row = tool_row(ui, &p, step);
                                guide_end = row.rect.center().y;
                                // Com o foco no passo: → abre a entrada e a saída, ← fecha.
                                if row.has_focus() {
                                    if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)) {
                                        st.set_open(true);
                                    }
                                    if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                                        st.set_open(false);
                                    }
                                }
                                let tip = if row.hovered() && *started_ms > 0 { format!("{name} · começou {}", when_label(*started_ms, now, store::local_offset_s())) } else { name.clone() };
                                if row.on_hover_text(tip).clicked() {
                                    st.toggle(ui);
                                }
                                // Comando rodando: as últimas linhas que ele escreveu, embaixo dele.
                                if running && Some(k) == last_tool && !tail.is_empty() {
                                    ui.add_space(-ui.spacing().item_spacing.y);
                                    for line in &tail {
                                        ui.horizontal(|ui| {
                                            ui.add_space(36.0);
                                            ui.add(egui::Label::new(RichText::new(line).font(FontId::monospace(theme::MONO_SMALL)).color(p.text3)).truncate());
                                        });
                                        ui.add_space(-4.0);
                                    }
                                    ui.add_space(4.0);
                                }
                                // Passo que falhou: o código de saída e a linha que explica, sem precisar abrir.
                                if *is_error
                                    && let Some((code, why)) = output.as_deref().map(|o| step_failure(name, o)).filter(|(c, w)| c.is_some() || w.is_some())
                                {
                                    // Colada ao passo: é a continuação dele, não outra linha da lista.
                                    ui.add_space(-ui.spacing().item_spacing.y);
                                    ui.horizontal(|ui| {
                                        ui.add_space(36.0);
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let mono = FontId::monospace(theme::MONO_SMALL);
                                        if let Some(code) = &code {
                                            ui.label(RichText::new(code).font(mono.clone()).color(p.danger));
                                        }
                                        // O pedido de correção fica na ponta direita, só com o agente parado.
                                        let fix = idle;
                                        if let Some(why) = &why {
                                            ui.scope(|ui| {
                                                if fix {
                                                    ui.set_max_width((ui.available_width() - 130.0).max(40.0));
                                                }
                                                ui.add(egui::Label::new(RichText::new(why).font(mono).color(p.text2)).truncate());
                                            });
                                        }
                                        if fix {
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.add_space(6.0);
                                                if text_link(ui, "Pedir para corrigir", theme::FS_SMALL, &p).on_hover_text("Manda a saída do erro ao agente e pede a correção").clicked() {
                                                    let ask = fix_request_text(&target, output.as_deref().unwrap_or(""));
                                                    ui.data_mut(|d| d.insert_temp(fix_request_id(), ask));
                                                }
                                            });
                                        }
                                    });
                                }
                                st.show_body_unindented(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add_space(30.0);
                                        ui.vertical(|ui| {
                                            // Edição: as linhas tiradas e acrescentadas, no lugar do JSON cru.
                                            match (&todos, edit_diff(name, input)) {
                                                (Some(items), _) => todo_list(ui, &p, items),
                                                (None, Some(lines)) => {
                                                    inline_diff(ui, &p, Id::unique(("diff-passo", sid, start + k)), &lines);
                                                    if let Some(f) = facts.files.first() {
                                                        ui.add_space(4.0);
                                                        if text_link(ui, "Ver no painel do projeto", theme::FS_SMALL, &p).clicked() {
                                                            open_diff = Some(f.clone());
                                                        }
                                                    }
                                                }
                                                (None, None) => tool_input_view(ui, input, &p),
                                            }
                                            if let Some(o) = output
                                                && !o.trim().is_empty()
                                            {
                                                // Saída longa rola dentro de uma caixa de até 240 px; o botão copia tudo.
                                                ui.add_space(2.0);
                                                let out = egui::ScrollArea::vertical().id_salt(("saida", sid, start + k)).max_height(240.0).auto_shrink([false, true]).show(ui, |ui| code_block(ui, o, None, &p));
                                                scroll_fades(ui, &out, p.code_bg);
                                                let r = out.inner_rect;
                                                let slot = egui::Rect::from_min_size(egui::pos2(r.right() - 32.0, r.top() + 4.0), Vec2::splat(26.0));
                                                let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(slot));
                                                if icon_button(&mut corner, "⧉", "Copiar a saída", &p).clicked() {
                                                    ui.ctx().copy_text(o.clone());
                                                    copied = true;
                                                }
                                            }
                                        });
                                    });
                                });
                            }
                            Msg::Thinking { text, at_ms } => {
                                let streaming_now = active && k + 1 == steps.len();
                                // Raciocínio: duas linhas (ao vivo, o trecho mais recente) que abrem num
                                // clique e, na coluna da direita como nos passos, quanto tempo levou.
                                let next = steps.get(k + 1).and_then(|m| match m {
                                    Msg::Tool { started_ms, .. } if *started_ms > 0 => Some(*started_ms),
                                    Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                                    _ => None,
                                });
                                let (live_t, took) = match next {
                                    Some(b) => (false, step_took(*at_ms, b)),
                                    None if streaming_now => (true, step_took(*at_ms, now)),
                                    None => (false, String::new()),
                                };
                                let more_id = ui.make_persistent_id(("pensou", sid, start + k));
                                let open: bool = ui.data(|d| d.get_temp(more_id)).unwrap_or(false);
                                let cap = FontId::proportional(theme::FS_CAPTION);
                                let took_w = match (took.is_empty(), live_t) {
                                    (true, _) => 0.0,
                                    (false, true) => tabular_width(ui.painter(), &took, &cap),
                                    (false, false) => ui.painter().layout_no_wrap(took.clone(), cap.clone(), Color32::PLACEHOLDER).size().x,
                                };
                                let right = ui.cursor().left() + ui.available_width();
                                // O respiro de uma linha de passo (24 px com o texto no meio), em cima e embaixo.
                                ui.add_space(4.0);
                                let mut first_row = 0.0;
                                ui.horizontal(|ui| {
                                    ui.add_space(12.0);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        let (preview, truncated) = if streaming_now && !open {
                                            thinking_tail(text, 240)
                                        } else {
                                            (text.trim().to_owned(), false)
                                        };
                                        let wrap_w = ui.available_width() - if took_w > 0.0 { took_w + 20.0 } else { 10.0 };
                                        let mut job = egui::text::LayoutJob::simple(preview, FontId::proportional(theme::FS_SMALL), p.text3, wrap_w.max(80.0));
                                        if !open && !streaming_now {
                                            job.wrap.max_rows = THINKING_ROWS;
                                        }
                                        let galley = ui.painter().layout_job(job);
                                        let row_h = galley.rows.first().map_or(galley.size().y, |r| r.rect().height());
                                        let cut = galley.elided || truncated;
                                        if open || !cut {
                                            let resp = ui.add(egui::Label::new(galley).selectable(true));
                                            first_row = resp.rect.top() + row_h / 2.0;
                                        } else {
                                            // Cortado: o próprio texto abre o resto (o "…" no fim avisa).
                                            let slot = ui.painter().add(egui::Shape::Noop);
                                            let resp = ui.add(egui::Label::new(galley).selectable(false).sense(Sense::click()));
                                            first_row = resp.rect.top() + row_h / 2.0;
                                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Mostrar o raciocínio inteiro"));
                                            let h = anim(ui, resp.id.with("hover"), resp.hovered());
                                            if h > 0.0 {
                                                ui.painter().set(slot, egui::Shape::rect_filled(resp.rect.expand2(Vec2::new(6.0, 3.0)), CornerRadius::same(theme::RADIUS_S), p.hover.gamma_multiply(h)));
                                            }
                                            focus_ring(ui, &resp, resp.rect.expand2(Vec2::new(6.0, 3.0)), theme::RADIUS_S, &p);
                                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Mostrar o raciocínio inteiro").clicked() {
                                                ui.data_mut(|d| d.insert_temp(more_id, true));
                                            }
                                        }
                                        if open && text_link(ui, "Mostrar menos", theme::FS_CAPTION, &p).clicked() {
                                            ui.data_mut(|d| d.insert_temp(more_id, false));
                                        }
                                    });
                                });
                                if took_w > 0.0 {
                                    let pos = egui::pos2(right - 10.0 - took_w, first_row);
                                    if live_t {
                                        paint_tabular(ui.painter(), pos, &took, &cap, p.text3);
                                    } else {
                                        ui.painter().text(pos, egui::Align2::LEFT_CENTER, &took, cap, p.text3.gamma_multiply(0.8));
                                    }
                                }
                                guide_end = first_row;
                                ui.add_space(4.0);
                            }
                            _ => {}
                        }
                    }
                    // Com o raciocínio correndo, ele mesmo (e o tempo dele) diz que o agente pensa: o
                    // "Pensando…" embaixo só repetiria. Outra fase ("Preparando ferramenta") aparece.
                    let thinking_now = matches!(steps.last(), Some(Msg::Thinking { .. })) && live_phase.as_deref().is_none_or(|ph| ph.starts_with("Pensando"));
                    if active && !thinking_now && steps.last().is_none_or(|m| !matches!(m, Msg::Tool { output: None, .. })) {
                        let r = ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            // Mostra a fase viva (pensando / preparando ferramenta) antes de cair no texto genérico.
                            let idle = if let Some(phase) = &live_phase {
                                phase.clone()
                            } else if !steps.is_empty() {
                                "Pensando…".to_string()
                            } else if waiting_on.is_empty() {
                                "Esperando o agente…".to_string()
                            } else {
                                format!("Esperando a resposta de {waiting_on}…")
                            };
                            shimmer(ui, &idle, theme::FS_UI, &p, reduce);
                        });
                        guide_end = r.response.rect.center().y;
                    }
                    ui.add_space(4.0);
                });
                let x = ui.min_rect().left() + 8.0;
                // A linha-guia cresce até o passo novo em vez de saltar.
                let end = top + ease_to(ui.ctx(), id.with("guia"), guide_end - top, theme::MOTION_MOVE);
                if end > top {
                    // Um tom acima da borda dos cartões: no escuro, a borda comum quase some.
                    ui.painter().vline(x, top..=end, Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, 0.6)));
                }
            });
        });
        // Colado ao texto que vem depois (2 px, com o espaço entre itens descontado): o bloco é o caminho até ele.
        ui.add_space(2.0 - ui.spacing().item_spacing.y);
        if copied {
            self.toast_with("Saída copiada.", ToastIcon::Ok, None);
        }
        if let Some(file) = open_diff {
            self.show_file_diff(ui.ctx(), sid, &file);
        }
    }

    /// Resumo de um bloco de passos pronto: os tipos de passo na ordem em que apareceram (até 5)
    /// e o arquivo mais editado (só o nome).
    fn work_summary(&mut self, sid: u64, start: usize, steps: &[Msg]) -> (Vec<&'static str>, Option<String>) {
        let mut glyphs = Vec::new();
        let mut edited = Vec::new();
        for (k, m) in steps.iter().enumerate() {
            let Msg::Tool { name, input, is_error, .. } = m else { continue };
            let g = tool_icon(name).0;
            if glyphs.len() < 5 && !glyphs.contains(&g) {
                glyphs.push(g);
            }
            if !*is_error && is_edit_tool(name) {
                edited.extend(self.facts(sid, start + k, name, input).files.iter().cloned());
            }
        }
        let main = main_file(&edited).map(|f| Path::new(&f).file_name().map_or(f.clone(), |n| n.to_string_lossy().into_owned()));
        (glyphs, main)
    }

    /// O estado do git de cada arquivo de um cartão de mudanças, quando já se sabe: o git é lido
    /// fora da tela (a cada 4 s), o mesmo que marca a árvore do painel.
    fn turn_file_marks(&mut self, ctx: &egui::Context, sid: u64, files: &[TurnFile]) -> Vec<Option<GitMark>> {
        let Some(proj) = self.store.session(sid).and_then(|s| self.store.project(s.project_id)).cloned() else { return vec![None; files.len()] };
        if self.ws.project != Some(proj.id) {
            let tab = self.ws.tab;
            self.ws = WsState { project: Some(proj.id), tab, ..Default::default() };
        }
        if proj.path.is_dir() {
            self.poll_changes(ctx, &proj);
        }
        let p = self.palette;
        files
            .iter()
            .map(|f| {
                let path = Path::new(&f.path);
                let abs = if path.is_absolute() { path.to_path_buf() } else { proj.path.join(f.path.trim_start_matches("./")) };
                self.ws.changed.get(&abs).map(|code| change_mark(code, &p))
            })
            .collect()
    }

    /// Abre a aba Mudanças do painel com o diff do arquivo (o caminho como o agente escreveu).
    fn show_file_diff(&mut self, ctx: &egui::Context, sid: u64, file: &str) {
        let Some(proj) = self.store.session(sid).and_then(|s| self.store.project(s.project_id)).cloned() else { return };
        // O git fala em caminhos relativos à pasta do projeto.
        let rel = Path::new(file).strip_prefix(&proj.path).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| file.trim_start_matches("./").to_string());
        self.store.settings.show_workspace = true;
        self.ws.tab = Some(WsTab::Changes);
        self.ws.changes_at = None;
        self.ws.diff = Ok(workspace::Diff::default());
        self.ws.diff_file = Some(rel.clone());
        self.load_diff(ctx, &proj, rel);
        self.mark_dirty();
    }

    // ---------- painel do projeto ----------

    fn workspace_panel(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.drawn.workspace = true;
        let Some(pid) = self.selected_project_id() else { return };
        let Some(proj) = self.store.project(pid).cloned() else { return };
        if self.ws.project != Some(pid) {
            let tab = self.ws.tab;
            self.ws = WsState { project: Some(pid), tab, ..Default::default() };
        }
        let tab = self.ws.tab.unwrap_or(WsTab::Files);
        // O git é lido em todas as abas: a árvore marca os arquivos mudados e a aba mostra quantos.
        if proj.path.is_dir() {
            self.poll_changes(ui.ctx(), &proj);
        }
        // Topo a 7 px: as abas (36 px) ficam na mesma altura do título da conversa ao lado.
        egui::Frame::new().inner_margin(Margin { left: 14, right: 14, top: 7, bottom: 10 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                // Abas no mesmo seletor das Configurações; "Mudanças" mostra quantas já foram lidas,
                // num número cinza à parte.
                let changes = match self.ws.changes.as_ref().map(Vec::len) {
                    Some(n) if n > 0 => format!("Mudanças\t{n}"),
                    _ => "Mudanças".to_string(),
                };
                let labels = ["Arquivos", changes.as_str(), "Terminal"];
                let items: Vec<(&str, Option<(&str, Color32)>)> = labels.iter().map(|l| (*l, None)).collect();
                let now = WS_TABS.iter().position(|t| *t == tab).unwrap_or(0);
                let w = seg_fit_width(ui, &items).clamp(220.0, (ui.available_width() * 0.65).max(220.0));
                if let Some(k) = segmented(ui, &p, Id::unique("ws-tabs"), w, &items, now) {
                    self.ws.tab = Some(WS_TABS[k]);
                    match WS_TABS[k] {
                        WsTab::Changes => self.ws.changes_at = None,
                        WsTab::Terminal => self.ws.focus_term = true,
                        WsTab::Files => {}
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "✕", "Fechar o painel do projeto", &p).clicked() {
                        self.store.settings.show_workspace = false;
                        self.mark_dirty();
                    }
                    // Em todas as abas, para o caminho não mudar de lugar nem de corte ao trocar.
                    if icon_button(ui, "↻", "Atualizar arquivos e mudanças", &p).clicked() {
                        self.ws.dir_cache.clear();
                        self.ws.all_files = None;
                        self.ws.changes_at = None;
                    }
                    // Em largura apertada, mostra a pasta final legível; o caminho inteiro fica na dica e copia ao clicar.
                    let full = agent::short_path(&proj.path);
                    let font = FontId::proportional(theme::FS_CAPTION);
                    let avail = (ui.available_width() - 8.0).max(40.0);
                    let shown = elide_path(&full, |t| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= avail);
                    let r = ui.add(egui::Label::new(RichText::new(&shown).font(font).color(p.text3)).sense(Sense::click()));
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{full}\nClique para copiar")).clicked() {
                        ui.ctx().copy_text(proj.path.display().to_string());
                        self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                    }
                });
            });
            ui.add_space(8.0);
            if !proj.path.is_dir() {
                ui.label(RichText::new("A pasta deste projeto não foi encontrada. Edite o projeto e escolha a pasta de novo.").color(p.danger));
                return;
            }
            tab_enter(ui, Id::unique("ws-tabs"), WS_TABS.iter().position(|t| *t == tab).unwrap_or(0), |ui| match tab {
                WsTab::Files => self.files_tab(ui, &proj),
                WsTab::Changes => self.changes_tab(ui, &proj),
                WsTab::Terminal => self.terminal_tab(ui, &proj),
            });
        });
    }

    fn poll_project_files(&mut self, ctx: &egui::Context, proj: &Project) {
        if let Some(rx) = &self.ws.all_files_rx {
            match rx.try_recv() {
                Ok(files) => {
                    self.ws.all_files = Some(files);
                    self.ws.all_files_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.ws.all_files_rx = None,
            }
            return;
        }
        if self.ws.all_files.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let (dir, ctx) = (proj.path.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(workspace::project_files(&dir, 5_000));
                ctx.request_repaint();
            });
            self.ws.all_files_rx = Some(rx);
        }
    }

    fn files_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.palette;
        let h = ui.available_height();
        let tree = |this: &mut Self, ui: &mut Ui| {
            ui.horizontal(|ui| {
                let collapse = !this.ws.open_dirs.is_empty() && this.ws.files_filter.is_empty();
                let reserve = if collapse { theme::ICON_BUTTON + 6.0 } else { 0.0 };
                ui.scope(|ui| {
                    ui.set_width((ui.available_width() - reserve).max(60.0));
                    ws_filter_box(ui, &p, Id::unique("ws-files-filter"), &mut this.ws.files_filter, "Filtrar arquivos…");
                });
                if collapse && icon_button(ui, "⌃", "Recolher todas as pastas", &p).clicked() {
                    this.ws.open_dirs.clear();
                }
            });
            ui.add_space(6.0);
            let q = this.ws.files_filter.trim().to_string();
            if !q.is_empty() {
                this.poll_project_files(ui.ctx(), proj);
            }
            let out = egui::ScrollArea::vertical().id_salt("tree").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if q.is_empty() {
                    this.tree(ui, &proj.path.clone(), 0);
                    return;
                }
                let Some(files) = this.ws.all_files.clone() else {
                    ui.horizontal(|ui| {
                        spinner_inline(ui, &p);
                        ui.label(RichText::new("Indexando arquivos…").size(theme::FS_SMALL).color(p.text3));
                    });
                    return;
                };
                let hits = workspace::match_files(&files, &q, 120);
                if hits.is_empty() {
                    empty_note(ui, &p, "⌕", "Nenhum arquivo encontrado.");
                    return;
                }
                let mut ctx_act: Option<(PathBuf, String, u8)> = None;
                for rel in hits {
                    let full = proj.path.join(&rel);
                    let selected = this.ws.file.as_ref() == Some(&full);
                    let change = this.ws.changed.get(&full).cloned();
                    let trail = if change.is_some() { 22.0 } else { 0.0 };
                    let tint = change.as_deref().map(|c| change_mark(c, &p).1);
                    let mut row = list_row_with(ui, &p, 0.0, ws_file_lead(&rel, false, false, &p), &rel, Some(&q), true, trail, selected, tint);
                    if let Some(code) = &change {
                        let (letter, color, what) = change_mark(code, &p);
                        ui.painter().text(row.rect.right_center() - Vec2::new(12.0, 0.0), egui::Align2::CENTER_CENTER, letter, FontId::monospace(theme::MONO_SMALL), color);
                        row = row.on_hover_text(format!("{rel}\n{what}"));
                    } else {
                        row = row.on_hover_text(&rel);
                    }
                    if row.clicked() {
                        this.open_preview(ui.ctx(), &full);
                    }
                    row.context_menu(|ui| {
                        ui.set_width(ACTION_MENU_W);
                        if menu_item(ui, &p, "⧉", "Copiar caminho relativo", "").clicked() {
                            ctx_act = Some((full.clone(), rel.clone(), 1));
                        }
                        if menu_item(ui, &p, "⧉", "Copiar caminho completo", "").clicked() {
                            ctx_act = Some((full.clone(), rel.clone(), 2));
                        }
                        if menu_item(ui, &p, "@", "Mencionar na mensagem", "").clicked() {
                            ctx_act = Some((full.clone(), rel.clone(), 3));
                        }
                        if menu_item(ui, &p, "📂", "Mostrar no Finder", "").clicked() {
                            ctx_act = Some((full.clone(), rel.clone(), 4));
                        }
                    });
                }
                if let Some((full, rel, kind)) = ctx_act {
                    match kind {
                        1 => {
                            ui.ctx().copy_text(rel);
                            this.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                        }
                        2 => {
                            ui.ctx().copy_text(full.display().to_string());
                            this.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                        }
                        3 => this.composer.push_str(&format!("@{rel} ")),
                        _ => reveal_in_finder(&full),
                    }
                }
            });
            scroll_fades(ui, &out, p.sidebar);
        };
        // Painel estreito: a árvore ou o arquivo, um de cada vez (o arquivo tem ← para voltar).
        if ui.available_width() < WS_SPLIT_MIN {
            if self.ws.file.is_some() { self.file_view(ui, proj, true) } else { tree(self, ui) }
            return;
        }
        let total = ui.available_width().max(1.0);
        let left_w = (total * self.ws.split_frac).clamp(180.0, (total - 240.0).max(180.0));
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(h);
                tree(self, ui);
            });
            ws_split_handle(ui, &p, h, left_w, total, &mut self.ws.split_frac);
            ui.vertical(|ui| {
                ui.set_height(h);
                if self.ws.file.is_some() {
                    self.file_view(ui, proj, false);
                } else {
                    empty_note(ui, &p, "📄", "Escolha um arquivo para ver o conteúdo.");
                }
            });
        });
    }

    /// O arquivo aberto no painel: nome, tamanho, ações e o conteúdo com números de linha (ou imagem PNG).
    /// `back` põe ← antes do nome (painel estreito, onde a árvore some enquanto o arquivo está aberto).
    fn file_view(&mut self, ui: &mut Ui, proj: &Project, back: bool) {
        let p = self.palette;
        let Some(f) = self.ws.file.clone() else { return };
        let rel = f.strip_prefix(&proj.path).unwrap_or(&f).display().to_string();
        let mut copied = false;
        let is_img = self.ws.file_image.is_some();
        let esc_back = back && self.dialog.is_none() && self.find.is_none() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Escape));
        ui.horizontal(|ui| {
            if (back && icon_button(ui, "←", "Voltar aos arquivos (Esc)", &p).clicked()) || esc_back {
                self.ws.file = None;
                self.ws.file_image = None;
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, "@", "Mencionar na mensagem", &p).clicked() {
                    self.composer.push_str(&format!("@{rel} "));
                }
                if let Ok(lines) = &self.ws.file_lines
                    && !is_img
                    && icon_button(ui, "⧉", "Copiar arquivo", &p).clicked()
                {
                    ui.ctx().copy_text(lines.join("\n"));
                    copied = true;
                }
                if icon_button(ui, "📂", "Mostrar no Finder", &p).clicked() {
                    reveal_in_finder(&f);
                }
                if !is_img
                    && self.ws.file_lines.is_ok()
                    && icon_toggle(ui, "☰", if self.ws.code_wrap { "Rolar linhas longas" } else { "Quebrar linhas longas" }, &p, self.ws.code_wrap).clicked()
                {
                    self.ws.code_wrap = !self.ws.code_wrap;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(egui::Label::new(RichText::new(&rel).font(theme::medium(theme::FS_SMALL))).truncate()).on_hover_text(&rel);
                    if !self.ws.file_meta.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&self.ws.file_meta).size(theme::FS_CAPTION).color(p.text3)).truncate());
                    }
                });
            });
        });
        if copied {
            self.toast_with("Arquivo copiado.", ToastIcon::Ok, None);
        }
        ui.add_space(8.0);
        if let Some((tex, [iw, ih])) = &self.ws.file_image {
            let avail = ui.available_size();
            let scale = ((avail.x - 24.0) / *iw as f32).min((avail.y - 24.0) / *ih as f32).clamp(0.05, 1.0);
            let size = Vec2::new(*iw as f32 * scale, *ih as f32 * scale);
            egui::Frame::new().fill(p.code_bg).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.add(egui::Image::new((tex.id(), size)).corner_radius(CornerRadius::same(theme::RADIUS_S)));
                });
            });
            return;
        }
        let lang = path_lang(&f);
        match &self.ws.file_lines {
            Ok(lines) => numbered_view(ui, &p, "preview", lines, lang, self.ws.code_wrap),
            Err(note) => empty_note(ui, &p, "📄", note),
        }
    }

    fn tree(&mut self, ui: &mut Ui, dir: &PathBuf, depth: usize) {
        let p = self.palette;
        let Some(root) = self.selected_project_id().and_then(|id| self.store.project(id)).map(|pr| pr.path.clone()) else { return };
        if depth > 12 {
            return;
        }
        if !self.ws.dir_cache.contains_key(dir) {
            let entries = workspace::list_dir(dir).unwrap_or_default();
            self.ws.dir_cache.insert(dir.clone(), entries.into());
        }
        let Some(entries) = self.ws.dir_cache.get(dir).cloned() else { return };
        let mut ctx_act: Option<(PathBuf, u8)> = None;
        for e in entries.iter() {
            let open = self.ws.open_dirs.contains(&e.path);
            let selected = self.ws.file.as_ref() == Some(&e.path);
            let icon = ws_file_icon(&e.name, e.is_dir, open);
            // Pastas ganham a seta (que gira ao abrir); arquivos ficam na mesma vertical do nome.
            let indent = depth as f32 * 14.0 + 14.0;
            let has_mark = if e.is_dir { self.ws.changed_dirs.contains(&e.path) } else { self.ws.changed.contains_key(&e.path) };
            let trail = if has_mark { 22.0 } else { 0.0 };
            // O arquivo mudado leva o nome na cor da letra do git (âmbar, verde ou vermelho).
            let tint = if e.is_dir { None } else { self.ws.changed.get(&e.path).map(|c| change_mark(c, &p).1) };
            let lead = if e.is_dir { Lead::Icon(icon) } else { ws_file_lead(&e.name, false, false, &p) };
            let mut row = list_row_with(ui, &p, indent, lead, &e.name, None, false, trail, selected, tint);
            if e.is_dir {
                let t = anim(ui, row.id.with("aberta"), open);
                paint_chevron(ui.painter(), egui::pos2(row.rect.left() + 8.0 + indent - 6.0, row.rect.center().y), t, p.text3);
                // Pasta com algo mudado dentro: um ponto discreto à direita.
                if self.ws.changed_dirs.contains(&e.path) {
                    ui.painter().circle_filled(row.rect.right_center() - Vec2::new(12.0, 0.0), 2.5, p.text3);
                    row = row.on_hover_text("Contém alterações");
                }
            } else if let Some(code) = self.ws.changed.get(&e.path) {
                let (letter, color, what) = change_mark(code, &p);
                ui.painter().text(row.rect.right_center() - Vec2::new(12.0, 0.0), egui::Align2::CENTER_CENTER, letter, FontId::monospace(theme::MONO_SMALL), color);
                row = row.on_hover_text(what);
            }
            if row.clicked() {
                if e.is_dir {
                    if open {
                        self.ws.open_dirs.remove(&e.path);
                    } else {
                        self.ws.open_dirs.insert(e.path.clone());
                    }
                } else {
                    self.open_preview(ui.ctx(), &e.path);
                }
            }
            row.context_menu(|ui| {
                ui.set_width(ACTION_MENU_W);
                if menu_item(ui, &p, "⧉", "Copiar caminho relativo", "").clicked() {
                    ctx_act = Some((e.path.clone(), 1));
                }
                if menu_item(ui, &p, "⧉", "Copiar caminho completo", "").clicked() {
                    ctx_act = Some((e.path.clone(), 2));
                }
                if !e.is_dir && menu_item(ui, &p, "@", "Mencionar na mensagem", "").clicked() {
                    ctx_act = Some((e.path.clone(), 3));
                }
                if menu_item(ui, &p, "📂", "Mostrar no Finder", "").clicked() {
                    ctx_act = Some((e.path.clone(), 4));
                }
            });
            if e.is_dir && open {
                // Guia da pasta aberta: um fio da seta dela até o último item de dentro.
                let x = row.rect.left() + 2.0 + indent;
                let from = row.rect.bottom() + 2.0;
                self.tree(ui, &e.path, depth + 1);
                let to = ui.cursor().top() - ui.spacing().item_spacing.y - 4.0;
                if to > from {
                    ui.painter().vline(x, from..=to, Stroke::new(1.0, p.border));
                }
            }
        }
        if let Some((path, kind)) = ctx_act {
            let rel = path.strip_prefix(&root).unwrap_or(&path).display().to_string();
            match kind {
                1 => {
                    ui.ctx().copy_text(rel);
                    self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                }
                2 => {
                    ui.ctx().copy_text(path.display().to_string());
                    self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                }
                3 => self.composer.push_str(&format!("@{rel} ")),
                _ => reveal_in_finder(&path),
            }
        }
    }

    /// Pergunta ao git o que mudou, fora da tela (num repositório grande ele leva segundos), e
    /// de novo a cada 4 s. Quando chega, atualiza as marcas da árvore e relê o diff aberto.
    fn poll_changes(&mut self, ctx: &egui::Context, proj: &Project) {
        if let Some(rx) = &self.ws.changes_rx {
            let got = match rx.try_recv() {
                Ok(found) => Some(found),
                // Quem lê acorda a tela quando termina: não precisa conferir antes disso.
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            };
            self.ws.changes_rx = None;
            self.ws.changes_loaded = true;
            self.ws.changes_at = Some(Instant::now());
            // Nada mudou desde a última leitura: as marcas e o diff aberto continuam valendo.
            if let Some(found) = got.filter(|f| *f != self.ws.changes) {
                let (changed, dirs) = changed_paths(&proj.path, found.as_deref().unwrap_or_default());
                self.ws.changed = changed;
                self.ws.changed_dirs = dirs;
                self.ws.changes = found;
                self.ws.all_files = None;
                self.ws.dir_cache.clear();
                if let Some(f) = self.ws.diff_file.clone() {
                    self.load_diff(ctx, proj, f);
                }
            }
        } else if self.ws.changes_at.is_none_or(|t| t.elapsed() > Duration::from_secs(4)) {
            let (tx, rx) = std::sync::mpsc::channel();
            let (dir, ctx) = (proj.path.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(workspace::git_status(&dir));
                ctx.request_repaint();
            });
            self.ws.changes_rx = Some(rx);
        }
    }

    /// Lê o diff de um arquivo fora da tela; o anterior continua à vista até o novo chegar.
    fn load_diff(&mut self, ctx: &egui::Context, proj: &Project, file: String) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (dir, ctx) = (proj.path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let text = workspace::git_diff(&dir, &file);
            let _ = tx.send((file, workspace::parse_diff(&text).ok_or(text)));
            ctx.request_repaint();
        });
        self.ws.diff_rx = Some(rx);
    }

    fn open_preview(&mut self, ctx: &egui::Context, path: &Path) {
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        self.ws.file_image = None;
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png"))
            && let Some(img) = png_full(path)
        {
            let size = img.size;
            let tex = ctx.load_texture(format!("previa:{}", path.display()), img, egui::TextureOptions::LINEAR);
            self.ws.file_image = Some((tex, size));
            self.ws.file_lines = Ok(Vec::new());
            self.ws.file_meta = format!("{}×{}, {}", size[0], size[1], fmt_size(bytes));
            self.ws.file = Some(path.to_path_buf());
            return;
        }
        self.ws.file_lines = workspace::preview_file(path).map(|t| t.lines().map(|l| l.replace('\t', "    ")).collect());
        self.ws.file_meta = match &self.ws.file_lines {
            Ok(l) if l.len() == 1 => format!("1 linha, {}", fmt_size(bytes)),
            Ok(l) => format!("{} linhas, {}", agent::int_br(l.len() as u64), fmt_size(bytes)),
            Err(_) => fmt_size(bytes),
        };
        self.ws.file = Some(path.to_path_buf());
    }

    fn changes_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.palette;
        if let Some(rx) = &self.ws.diff_rx {
            match rx.try_recv() {
                Ok((file, diff)) => {
                    if self.ws.diff_file.as_deref() == Some(file.as_str()) {
                        self.ws.diff = diff;
                    }
                    self.ws.diff_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.ws.diff_rx = None,
            }
        }
        if !self.ws.changes_loaded {
            ui.horizontal(|ui| {
                spinner_inline(ui, &p);
                ui.label(RichText::new("Lendo as mudanças…").color(p.text3));
            });
            return;
        }
        let Some(changes) = self.ws.changes.clone() else {
            empty_note(ui, &p, "⇄", "Esta pasta não é um repositório git.");
            return;
        };
        if changes.is_empty() {
            empty_note(ui, &p, "ok", "Nenhuma mudança desde o último commit.");
            return;
        }
        let list = |this: &mut Self, ui: &mut Ui| {
            ws_filter_box(ui, &p, Id::unique("ws-changes-filter"), &mut this.ws.changes_filter, "Filtrar mudanças…");
            ui.add_space(6.0);
            let q = this.ws.changes_filter.trim().to_lowercase();
            let filtered: Vec<&Change> = changes.iter().filter(|c| q.is_empty() || c.path.to_lowercase().contains(&q)).collect();
            let count = if q.is_empty() {
                plural(changes.len(), "arquivo alterado", "arquivos alterados")
            } else {
                format!("{} de {}", filtered.len(), plural(changes.len(), "arquivo alterado", "arquivos alterados"))
            };
            ui.label(RichText::new(count).size(theme::FS_SMALL).color(p.text3));
            if filtered.is_empty() {
                empty_note(ui, &p, "⌕", "Nenhuma mudança com esse filtro.");
                return;
            }
            // Agrupa alterações: Conflitos, Modificados/Renomeados e Novos/Apagados quando há mistura.
            let group_rank = |code: &str| match code {
                c if c.contains('U') => 0usize,
                "??" | "A" | "AM" => 2,
                _ => 1,
            };
            let mut grouped: Vec<(usize, &Change)> = filtered.iter().map(|c| (group_rank(&c.code), *c)).collect();
            grouped.sort_by_key(|(g, _)| *g);
            let show_groups = filtered.len() > 6 && grouped.first().map(|x| x.0) != grouped.last().map(|x| x.0);
            let out = egui::ScrollArea::vertical().id_salt("changes").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut cur_group: Option<usize> = None;
                for (grp, c) in grouped {
                    if show_groups && cur_group != Some(grp) {
                        if cur_group.is_some() {
                            ui.add_space(6.0);
                        }
                        cur_group = Some(grp);
                        let title = match grp {
                            0 => "Em conflito",
                            1 => "Modificados",
                            _ => "Novos e removidos",
                        };
                        ui.label(RichText::new(title).size(theme::FS_CAPTION).color(p.text3));
                    }
                    let (letter, color, what) = change_mark(&c.code, &p);
                    let sel = this.ws.diff_file.as_deref() == Some(c.path.as_str());
                    if list_row_with(ui, &p, 0.0, Lead::Code(letter, color), &c.path, (!q.is_empty()).then_some(q.as_str()), true, 0.0, sel, None)
                        .on_hover_text(format!("{}\n{what}", c.path))
                        .clicked()
                        && !sel
                    {
                        this.ws.diff = Ok(workspace::Diff::default());
                        this.ws.diff_file = Some(c.path.clone());
                        this.load_diff(ui.ctx(), proj, c.path.clone());
                    }
                }
            });
            scroll_fades(ui, &out, p.sidebar);
        };
        // Painel estreito: a lista ou o diff, um de cada vez (o diff tem ← para voltar).
        if ui.available_width() < WS_SPLIT_MIN {
            if self.ws.diff_file.is_some() { self.diff_pane(ui, proj, true) } else { list(self, ui) }
            return;
        }
        let h = ui.available_height();
        let total = ui.available_width().max(1.0);
        let left_w = (total * self.ws.split_frac).clamp(180.0, (total - 240.0).max(180.0));
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(h);
                list(self, ui);
            });
            ws_split_handle(ui, &p, h, left_w, total, &mut self.ws.split_frac);
            ui.vertical(|ui| {
                ui.set_height(h);
                if self.ws.diff_file.is_some() {
                    self.diff_pane(ui, proj, false);
                } else {
                    empty_note(ui, &p, "⇄", "Escolha um arquivo para ver o que mudou.");
                }
            });
        });
    }

    /// O diff do arquivo escolhido: nome, quanto mudou, ações e as linhas. `back` põe ← antes do nome.
    fn diff_pane(&mut self, ui: &mut Ui, proj: &Project, back: bool) {
        let p = self.palette;
        let Some(file) = self.ws.diff_file.clone() else { return };
        let full = proj.path.join(&file);
        let mut copied = false;
        let mut open_in_files = false;
        let esc_back = back && self.dialog.is_none() && self.find.is_none() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Escape));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if (back && icon_button(ui, "←", "Voltar às mudanças (Esc)", &p).clicked()) || esc_back {
                self.ws.diff_file = None;
                self.ws.diff = Ok(workspace::Diff::default());
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, "@", "Mencionar na mensagem", &p).clicked() {
                    self.composer.push_str(&format!("@{file} "));
                }
                if let Ok(d) = &self.ws.diff
                    && !d.lines.is_empty()
                    && icon_button(ui, "⧉", "Copiar diff", &p).clicked()
                {
                    let out: String = d
                        .lines
                        .iter()
                        .map(|l| match l.kind {
                            workspace::DiffKind::Add => format!("+{}", l.text),
                            workspace::DiffKind::Del => format!("-{}", l.text),
                            workspace::DiffKind::Hunk => format!("@@ {} @@", l.text),
                            workspace::DiffKind::Same => format!(" {}", l.text),
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.ctx().copy_text(out);
                    copied = true;
                }
                if full.is_file() && icon_button(ui, "📄", "Abrir arquivo inteiro", &p).clicked() {
                    open_in_files = true;
                }
                if full.exists() && icon_button(ui, "📂", "Mostrar no Finder", &p).clicked() {
                    reveal_in_finder(&full);
                }
                if icon_toggle(ui, "☰", if self.ws.code_wrap { "Rolar linhas longas" } else { "Quebrar linhas longas" }, &p, self.ws.code_wrap).clicked() {
                    self.ws.code_wrap = !self.ws.code_wrap;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(egui::Label::new(RichText::new(&file).font(theme::medium(theme::FS_SMALL))).truncate()).on_hover_text(&file);
                    if let Ok(d) = &self.ws.diff
                        && !d.lines.is_empty()
                    {
                        ui.label(RichText::new(format!("+{}", d.added)).monospace().size(theme::FS_CAPTION).color(p.success));
                        ui.label(RichText::new(format!("−{}", d.removed)).monospace().size(theme::FS_CAPTION).color(p.danger));
                    }
                });
            });
        });
        if copied {
            self.toast_with("Diff copiado.", ToastIcon::Ok, None);
        }
        if open_in_files {
            self.ws.tab = Some(WsTab::Files);
            self.open_preview(ui.ctx(), &full);
            return;
        }
        ui.add_space(8.0);
        match &self.ws.diff {
            Ok(d) if d.lines.is_empty() => {
                ui.horizontal(|ui| {
                    spinner_inline(ui, &p);
                    ui.label(RichText::new("Lendo o diff…").color(p.text3));
                });
            }
            Ok(d) => diff_view(ui, &p, &d.lines, path_lang(Path::new(&file)), self.ws.code_wrap),
            Err(note) => empty_note(ui, &p, "⇄", note.lines().next().unwrap_or("")),
        }
    }

    /// Roda um comando na pasta do projeto, fora da tela.
    fn term_start(&mut self, proj: &Project, cmd: String) {
        if self.ws.term_run.is_some() || cmd.trim().is_empty() {
            return;
        }
        if cmd.trim() == "clear" {
            self.ws.term_log.clear();
            self.ws.term_hist = None;
            return;
        }
        match workspace::run_shell(&proj.path, &cmd) {
            Ok(run) => self.ws.term_run = Some((cmd, run, Instant::now())),
            Err(e) => push_term_log(&mut self.ws.term_log, TermEntry { cmd, out: format!("Erro: {e}"), code: None, ms: 0 }),
        }
        self.ws.term_hist = None;
        // Um comando pode mudar arquivos: o git é relido logo.
        self.ws.changes_at = None;
    }

    /// O comando do terminal do painel terminou: o resultado entra no histórico (também com a
    /// aba fechada ou a janela escondida).
    fn pump_term(&mut self) {
        if let Some((cmd, run, at)) = &self.ws.term_run
            && let Ok((out, code)) = run.rx.try_recv()
        {
            push_term_log(&mut self.ws.term_log, TermEntry { cmd: cmd.clone(), out, code, ms: at.elapsed().as_millis() as u64 });
            self.ws.term_run = None;
        }
    }

    fn terminal_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.palette;
        let branch = self.project_branch(proj.id);
        let input_h = 66.0;
        let mut run_cmd: Option<String> = None;
        let mut copied = false;
        let ctrl_c = ui.input_mut(|i| i.modifiers.ctrl && !i.modifiers.mac_cmd && i.consume_key(egui::Modifiers::CTRL, Key::C));
        let out = egui::ScrollArea::vertical()
            .id_salt("term")
            .max_height((ui.available_height() - input_h).max(60.0))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.ws.term_log.is_empty() && self.ws.term_run.is_none() {
                    ui.vertical_centered(|ui| {
                        let top = ((ui.available_height() - 120.0) * 0.42).max(24.0);
                        ui.add_space(top);
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                        paint_icon(ui.painter(), r.center(), ">_", 20.0, p.text3);
                        ui.add_space(4.0);
                        ui.label(RichText::new("Rode comandos na pasta do projeto, como git status ou cargo test.").size(theme::FS_SMALL).color(p.text3));
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let s1 = Btn::new("git status", Kind::Secondary).small();
                            let s2 = Btn::new("git diff --stat", Kind::Secondary).small();
                            let row_w = s1.width(ui, &p) + 6.0 + s2.width(ui, &p);
                            ui.add_space(((ui.available_width() - row_w) / 2.0).max(0.0));
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if s1.show(ui, &p).clicked() {
                                run_cmd = Some("git status".to_string());
                            }
                            if s2.show(ui, &p).clicked() {
                                run_cmd = Some("git diff --stat".to_string());
                            }
                        });
                    });
                }
                for (k, e) in self.ws.term_log.iter().enumerate() {
                    // Cabeçalho do bloco: o comando à esquerda; resultado, tempo e ações à direita.
                    ui.push_id(("term-entry", k), |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if icon_button(ui, "↻", "Rodar de novo", &p).clicked() {
                                    run_cmd = Some(e.cmd.clone());
                                }
                                if !e.out.trim().is_empty() && icon_button(ui, "⧉", "Copiar a saída", &p).clicked() {
                                    ui.ctx().copy_text(e.out.clone());
                                    copied = true;
                                }
                                ui.add_space(4.0);
                                if e.ms > 0 {
                                    ui.label(RichText::new(fmt_ms(e.ms)).size(theme::FS_CAPTION).color(p.text3));
                                }
                                let (glyph, color, word) = match e.code {
                                    Some(0) => ("ok", p.success, String::new()),
                                    Some(c) => ("fail", p.danger, format!("código {c}")),
                                    None => ("fail", p.danger, "não rodou".to_string()),
                                };
                                if !word.is_empty() {
                                    ui.label(RichText::new(word).size(theme::FS_CAPTION).color(color));
                                }
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                paint_icon(ui.painter(), r.center(), glyph, 13.0, color);
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(RichText::new("$").monospace().color(p.text3));
                                    ui.add(egui::Label::new(RichText::new(&e.cmd).monospace().color(p.ink)).truncate());
                                });
                            });
                        });
                        if !e.out.trim().is_empty() {
                            terminal_output_block(ui, e.out.trim_end(), e.code != Some(0), &p);
                        }
                    });
                    ui.add_space(12.0);
                }
                if let Some((cmd, run, at)) = &self.ws.term_run {
                    if ctrl_c {
                        run.stop();
                    }
                    ui.horizontal(|ui| {
                        spinner_inline(ui, &p);
                        ui.label(RichText::new(format!("$ {cmd}")).monospace().color(p.text2));
                        ui.label(RichText::new(fmt_secs(at.elapsed().as_secs())).size(theme::FS_CAPTION).color(p.text3));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if Btn::new("Parar", Kind::Secondary).small().show(ui, &p).on_hover_text("Interrompe o comando (Ctrl+C)").clicked() {
                                run.stop();
                            }
                        });
                    });
                }
            });
        scroll_fades(ui, &out, p.sidebar);
        if copied {
            self.toast_with("Saída copiada.", ToastIcon::Ok, None);
        }
        if let Some(cmd) = run_cmd {
            self.term_start(proj, cmd);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let cwd_short = agent::short_path(&proj.path);
            let font = FontId::monospace(theme::MONO_SMALL);
            let branch_label = branch.as_deref().map(|b| format!("· {b}"));
            let branch_w = branch_label.as_deref().map_or(0.0, |b| ui.painter().layout_no_wrap(b.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x.min(180.0) + 6.0);
            let room = (ui.available_width() - branch_w - 4.0).max(80.0);
            let shown = elide_path(&cwd_short, |t| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= room);
            ui.label(RichText::new(shown).font(font.clone()).color(p.text3)).on_hover_text(proj.path.display().to_string());
            if let Some(b) = &branch_label {
                ui.add(egui::Label::new(RichText::new(b).font(font).color(p.text3)).truncate()).on_hover_text(branch.as_deref().unwrap_or(""));
            }
        });
        ui.horizontal(|ui| {
            let id = Id::unique("term-input");
            // ↑ ↓ andam pelos comandos já rodados, como num terminal.
            if ui.memory(|m| m.has_focus(id)) && !self.ws.term_log.is_empty() {
                let (up, down) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, Key::ArrowDown)));
                if up || down {
                    let n = self.ws.term_log.len();
                    self.ws.term_hist = hist_step(n, self.ws.term_hist, up);
                    self.ws.term_input = self.ws.term_hist.map(|h| self.ws.term_log[n - 1 - h].cmd.clone()).unwrap_or_default();
                    let end = self.ws.term_input.chars().count();
                    let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
                    st.store(ui.ctx(), id);
                }
            }
            let running = self.ws.term_run.is_some();
            let clear_w = if !self.ws.term_log.is_empty() && !running { theme::ICON_BUTTON + ui.spacing().item_spacing.x } else { 0.0 };
            let run = Btn::new("Rodar", Kind::Secondary).small().enabled(!running);
            let r = ui.add(
                TextEdit::singleline(&mut self.ws.term_input)
                    .id(id)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("comando… (ou clear)")
                    .desired_width((ui.available_width() - run.width(ui, &p) - ui.spacing().item_spacing.x - clear_w).max(60.0)),
            );
            if std::mem::take(&mut self.ws.focus_term) {
                r.request_focus();
            }
            if r.changed() {
                self.ws.term_hist = None;
            }
            let go = (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) || run.show(ui, &p).clicked();
            if !self.ws.term_log.is_empty() && !running && icon_button(ui, "🗑", "Limpar histórico do terminal", &p).clicked() {
                self.ws.term_log.clear();
                self.ws.term_hist = None;
            }
            if go && !running && !self.ws.term_input.trim().is_empty() {
                let cmd = self.ws.term_input.trim().to_string();
                self.ws.term_input.clear();
                self.term_start(proj, cmd);
                ui.memory_mut(|m| m.request_focus(id));
            }
        });
    }

    // ---------- diálogos ----------

    fn dialogs(&mut self, ctx: &egui::Context) {
        // O fundo escurece ao abrir e clareia ao fechar (em vez de sumir de uma vez).
        let dim = ctx.animate_bool_with_time(Id::unique("dialog-dim"), self.dialog.is_some(), MODAL_ANIM_S as f32);
        if dim > 0.0 {
            ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, Id::unique("dialog-backdrop")))
                .rect_filled(ctx.content_rect(), 0.0, Color32::from_black_alpha(((if self.palette.dark { 160.0 } else { 96.0 }) * dim) as u8));
        }
        self.dialog_leaving(ctx);
        let Some(mut dialog) = self.dialog.take() else {
            self.dialog_since = None;
            self.folder_pick = None;
            // O próximo diálogo abre na própria altura, sem deslizar da altura deste.
            eased_height_forget(ctx, Id::unique(DIALOG_HEIGHT_ID));
            return;
        };
        // Surgimento: a janela cresce de 96% a 100% subindo 10 px, em 200 ms.
        let since = *self.dialog_since.get_or_insert_with(|| ctx.input(|i| i.time));
        let t = anim_progress(ctx, since, MODAL_ANIM_S);
        let modal = egui::Modal::new(Id::unique("dialog")).backdrop_color(Color32::TRANSPARENT).frame(egui::Frame::NONE);
        let mut keep = true;
        let resp = modal.show(ctx, |ui| {
            ui.multiply_opacity(t);
            keep = self.dialog_card(ui, &mut dialog, DIALOG_HEIGHT_ID);
        });
        if t < 1.0 {
            ctx.transform_layer_shapes(resp.response.layer_id, modal_motion(resp.response.rect, t, 10.0));
        }
        if resp.should_close() {
            keep = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
            return;
        }
        // Fechou, ou outro diálogo abriu por cima (ele ganha a própria entrada): este sai
        // animado, cruzando com o novo.
        if self.dialog.is_some() {
            self.dialog_since = None;
        }
        if motion(ctx, 1.0) > 0.0 {
            eased_height_forget(ctx, Id::unique(DIALOG_EXIT_HEIGHT_ID));
            self.dialog_exit = Some((dialog, ctx.input(|i| i.time)));
        }
    }

    /// O diálogo que acabou de fechar, encolhendo e sumindo. Desenhado sem receber nada: fora
    /// dos cliques (área não interativa), do teclado (os eventos do quadro ficam de fora) e do
    /// foco (um campo dele que pede foco não tira o foco de quem tem).
    fn dialog_leaving(&mut self, ctx: &egui::Context) {
        let Some((mut dialog, since)) = self.dialog_exit.take() else { return };
        let t = 1.0 - anim_progress(ctx, since, MODAL_EXIT_S);
        if t <= 0.0 {
            return;
        }
        let events = ctx.input_mut(|i| std::mem::take(&mut i.events));
        let focused = ctx.memory(|m| m.focused());
        let out = egui::Area::new(Id::unique("dialog-exit")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO).interactable(false).show(ctx, |ui| {
            ui.multiply_opacity(t);
            self.dialog_card(ui, &mut dialog, DIALOG_EXIT_HEIGHT_ID);
        });
        ctx.input_mut(|i| i.events = events);
        ctx.memory_mut(|m| match (focused, m.focused()) {
            (Some(was), now) if now != Some(was) => m.request_focus(was),
            (None, Some(now)) => m.surrender_focus(now),
            _ => {}
        });
        ctx.transform_layer_shapes(out.response.layer_id, modal_motion(out.response.rect, t, -6.0));
        self.dialog_exit = Some((dialog, since));
    }

    /// O cartão do diálogo e o que ele mostra; devolve se continua aberto.
    fn dialog_card(&mut self, ui: &mut Ui, dialog: &mut Dialog, height: &'static str) -> bool {
        let p = self.palette;
        let mut keep = true;
        let card = egui::Frame::new()
            .fill(p.raised)
            // Nível janela: a sombra grande separa; a borda fica só como fio no escuro.
            .stroke(Stroke::new(1.0, if p.dark { p.border } else { p.border.gamma_multiply(0.5) }))
            .corner_radius(CornerRadius::same(theme::RADIUS_XL))
            .shadow(theme::shadow_modal(&p))
            .inner_margin(Margin::same(24));
        card.show(ui, |ui| {
            eased_height(ui, Id::unique(height), |ui| {
                ui.set_width(match *dialog {
                    // Cabe na janela (com zoom grande ela tem poucos pontos de largura).
                    Dialog::Settings => (ui.ctx().content_rect().width() - 96.0).clamp(480.0, 860.0),
                    Dialog::NewProject { .. } | Dialog::EditProject { .. } | Dialog::CommandPalette { .. } => 520.0,
                    _ => 420.0,
                });
                match dialog {
                    Dialog::NewProject { name, path, agent: kind, autonomy, error } => {
                        let sub = if path.trim().is_empty() { "O agente trabalha direto numa pasta do seu computador.".to_string() } else { agent::short_path(Path::new(path.trim())) };
                        // Sem nome digitado, vale o nome da pasta (mostrado no título e no campo).
                        let from_folder = if path.trim().is_empty() { String::new() } else { store::folder_name(Path::new(path.trim())) };
                        let title = if !name.trim().is_empty() { name.trim().to_string() } else if !from_folder.is_empty() { from_folder.clone() } else { "Novo projeto".to_string() };
                        plate(ui, &p, 40.0, false, |painter, r| project_tile(painter, r, &p), &title, &sub);
                        ui.add_space(16.0);
                        folder_field(ui, path, &mut self.folder_pick, &p);
                        let hint = if from_folder.is_empty() { "Fica com o nome da pasta se você não mudar" } else { from_folder.as_str() };
                        field_label(ui, "Nome", &p);
                        text_field(ui, name, hint);
                        self.mode_fields(ui, kind, autonomy);
                        ui.add_space(20.0);
                        let shown = error.clone();
                        let ready = !path.trim().is_empty();
                        // Enter cria (fora de um campo de várias linhas); Esc fecha pelo próprio diálogo.
                        let enter = ready && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                        footer(ui, &p, &shown, |ui| {
                            let create = Btn::new("Criar projeto", Kind::Primary).enabled(ready).show(ui, &p).on_disabled_hover_text("Escolha a pasta primeiro").clicked();
                            if create || enter {
                                let dir = PathBuf::from(path.trim());
                                if path.trim().is_empty() {
                                    *error = "Escolha a pasta do projeto.".into();
                                } else if !dir.is_dir() {
                                    *error = "Essa pasta não existe.".into();
                                } else {
                                    let n = if name.trim().is_empty() { from_folder.clone() } else { name.clone() };
                                    let (a, au) = (*kind, autonomy.shown_for(*kind));
                                    self.create_project(&n, dir, a, au);
                                    keep = false;
                                }
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                            if shown.is_empty() {
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    // "Enter cria" só quando dá para criar (com a pasta escolhida).
                                    if ready {
                                        key_hint(ui, "Enter", "cria", &p);
                                    }
                                    key_hint(ui, "Esc", "cancela", &p);
                                });
                            }
                        });
                    }
                    Dialog::EditProject { id, name, path, agent: kind, model, autonomy, error } => {
                        plate(ui, &p, 40.0, false, |painter, r| project_tile(painter, r, &p), "Editar projeto", &agent::short_path(Path::new(path.trim())));
                        ui.add_space(16.0);
                        folder_field(ui, path, &mut self.folder_pick, &p);
                        field_label(ui, "Nome", &p);
                        text_field(ui, name, "Nome do projeto");
                        self.mode_fields(ui, kind, autonomy);
                        field_label(ui, "Modelo", &p);
                        let pick_models: Vec<crate::accounts::Model> = self
                            .accounts
                            .active
                            .or_else(|| crate::accounts::PROVIDERS.iter().map(|m| m.login).find(|pr| self.accounts.is_connected(*pr)))
                            .and_then(|pr| self.accounts.catalog(pr))
                            .map(|c| c.models.clone())
                            .unwrap_or_default();
                        if pick_models.is_empty() {
                            text_field(ui, model, "padrão do agente");
                        } else {
                            ui.horizontal(|ui| {
                                let choose = Btn::new("Escolher", Kind::Secondary).chevron();
                                let w = (ui.available_width() - choose.width(ui, &p) - ui.spacing().item_spacing.x).max(120.0);
                                ui.add(TextEdit::singleline(model).desired_width(w).margin(FIELD_PAD).hint_text("padrão do agente"));
                                let resp = choose.show(ui, &p).on_hover_text("Escolher da lista de modelos conectados");
                                egui::Popup::menu(&resp).show(|ui| {
                                    ui.set_width(theme::MENU_WIDTH);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    if (MenuRow { title: "Modelo padrão", selected: model.trim().is_empty(), ..MenuRow::default() }).show(ui, &p).clicked() {
                                        model.clear();
                                    }
                                    menu_rule(ui, &p);
                                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                                        for m in &pick_models {
                                            let title = if m.name.is_empty() { &m.id } else { &m.name };
                                            let ctx_s = crate::accounts::context_label(m.context_tokens);
                                            if (MenuRow { title, trailing: &ctx_s, selected: model.trim() == m.id, ..MenuRow::default() }).show(ui, &p).clicked() {
                                                *model = m.id.clone();
                                            }
                                        }
                                    });
                                });
                            });
                        }
                        ui.add_space(20.0);
                        let shown = error.clone();
                        let ready = !name.trim().is_empty() && !path.trim().is_empty();
                        let enter = ready && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                        footer(ui, &p, &shown, |ui| {
                            if Btn::new("Salvar", Kind::Primary).show(ui, &p).clicked() || enter {
                                let dir = PathBuf::from(path.trim());
                                if name.trim().is_empty() {
                                    *error = "Dê um nome ao projeto.".into();
                                } else if !dir.is_dir() {
                                    *error = "Essa pasta não existe.".into();
                                } else if let Some(pr) = self.store.project_mut(*id) {
                                    pr.name = name.trim().to_string();
                                    if pr.path != dir || pr.agent != *kind {
                                        // Pasta ou agente novos: as conversas antigas não continuam no agente,
                                        // e o motor vivo de cada uma (com os jobs dela) fecha, para não seguir
                                        // trabalhando na pasta antiga sem ninguém ver.
                                        let (pid, old) = (pr.id, pr.path.clone());
                                        for s in self.store.sessions.iter_mut().filter(|s| s.project_id == pid) {
                                            if let Some(h) = self.runs.remove(&s.id) {
                                                h.stop();
                                            }
                                            self.waiting.remove(&s.id);
                                            self.activity.remove(&s.id);
                                            self.paused.remove(&s.id);
                                            if let Some(sess) = s.agent_session.take() {
                                                let cwd = s.cwd.clone().filter(|_| s.swarm.is_some()).unwrap_or_else(|| old.clone());
                                                crate::slim::close_engine(&cwd, &sess);
                                            }
                                            s.agent_session_kind = None;
                                        }
                                    }
                                    let pr = self.store.project_mut(*id).unwrap();
                                    pr.path = dir;
                                    pr.agent = *kind;
                                    pr.model = model.trim().to_string();
                                    pr.autonomy = autonomy.shown_for(*kind);
                                    self.ws.project = None;
                                    self.mark_dirty();
                                    self.sync_engine_modes(*id);
                                    keep = false;
                                }
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                            if shown.is_empty() {
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    if ready {
                                        key_hint(ui, "Enter", "salva", &p);
                                    }
                                    key_hint(ui, "Esc", "cancela", &p);
                                });
                            }
                        });
                    }
                    Dialog::RenameSession { id, title } => {
                        ui.label(RichText::new("Renomear sessão").font(theme::medium(theme::FS_TITLE)));
                        if let Some(name) = self.store.session(*id).and_then(|s| self.store.project(s.project_id)).map(|pr| pr.name.clone()) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (dot, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                                paint_icon(ui.painter(), dot.center(), "📁", 13.5, p.text3);
                                ui.label(RichText::new(name).size(theme::FS_SMALL).color(p.text3));
                            });
                        }
                        ui.add_space(12.0);
                        text_field(ui, title, "Título da sessão").request_focus();
                        ui.add_space(16.0);
                        button_row(ui, |ui| {
                            let enter = ui.input(|i| i.key_pressed(Key::Enter));
                            if (Btn::new("Salvar", Kind::Primary).show(ui, &p).clicked() || enter) && !title.trim().is_empty() {
                                if let Some(s) = self.store.session_mut(*id) {
                                    s.title = title.trim().to_string();
                                }
                                self.mark_dirty();
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::RemoveProject { id } => {
                        let (name, path) = self.store.project(*id).map(|pr| (pr.name.clone(), agent::short_path(&pr.path))).unwrap_or_default();
                        let n = self.store.sessions.iter().filter(|s| s.project_id == *id).count();
                        ui.label(RichText::new("Remover da lista?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(12.0);
                        plate(ui, &p, 32.0, true, |painter, r| project_tile(painter, r, &p), &name, &path);
                        ui.add_space(12.0);
                        let mut lose = match n {
                            0 => "Ele não tem sessões.".to_string(),
                            1 => "A sessão dele some do app.".to_string(),
                            n => format!("As {n} sessões dele somem do app."),
                        };
                        // Os comandos em segundo plano das sessões dele param junto.
                        let jobs: usize = self.store.sessions.iter().filter(|s| s.project_id == *id).map(|s| self.session_jobs(s.id)).sum();
                        if jobs > 0 {
                            lose = format!("{lose} {}", jobs_stop_text(jobs));
                        }
                        consequence(ui, &p, &lose, "A pasta e os arquivos no seu computador não são tocados.");
                        ui.add_space(16.0);
                        button_row(ui, |ui| {
                            if Btn::new("Remover", Kind::Danger).show(ui, &p).clicked() {
                                let sids: Vec<u64> = self.store.sessions.iter().filter(|s| s.project_id == *id).map(|s| s.id).collect();
                                for s in sids {
                                    self.drop_runs(s);
                                    self.swarm_session_deleted(s);
                                }
                                self.store.remove_project(*id);
                                if self.draft_project == Some(*id) {
                                    self.draft_project = None;
                                }
                                self.mark_dirty();
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::DeleteSession { id } => {
                        let (title, msgs, pid) = self.store.session(*id).map(|s| (s.title.clone(), s.messages.len(), s.project_id)).unwrap_or_default();
                        let pname = self.store.project(pid).map(|pr| pr.name.clone()).unwrap_or_default();
                        ui.label(RichText::new("Excluir esta sessão?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(12.0);
                        let sub = format!("{pname} · {}", if msgs == 1 { "1 mensagem".to_string() } else { format!("{msgs} mensagens") });
                        plate(ui, &p, 32.0, true, |painter, r| project_tile(painter, r, &p), &title, &sub);
                        ui.add_space(12.0);
                        let mut lose = match self.store.session(*id).and_then(|s| s.swarm.as_ref()).map(|l| l.member == crate::swarm::mentions::COORDINATOR) {
                            Some(true) => "A conversa some deste app e o swarm que ela coordena para.",
                            Some(false) => "A conversa some deste app e o agente sai do swarm (fica como removido).",
                            None => "A conversa some deste app.",
                        }
                        .to_string();
                        // O motor dela fecha junto, com os comandos em segundo plano.
                        let jobs = self.session_jobs(*id);
                        if jobs > 0 {
                            lose = format!("{lose} {}", jobs_stop_text(jobs));
                        }
                        consequence(ui, &p, &lose, "Os arquivos do projeto continuam como estão.");
                        ui.add_space(16.0);
                        button_row(ui, |ui| {
                            if Btn::new("Excluir", Kind::Danger).show(ui, &p).clicked() {
                                self.drop_runs(*id);
                                // Sessão de um agente de swarm: ele fica como removido no painel.
                                self.swarm_session_deleted(*id);
                                self.store.remove_session(*id);
                                self.mark_dirty();
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::RemoveAgent { swarm, name, lose } => {
                        ui.label(RichText::new(format!("Remover @{name} do swarm?")).font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(12.0);
                        consequence(ui, &p, lose, "A conversa dele continua na lista de sessões e o que já entrou na sua pasta fica.");
                        ui.add_space(16.0);
                        button_row(ui, |ui| {
                            if Btn::new("Remover", Kind::Danger).show(ui, &p).clicked() {
                                self.swarm_remove_agent(swarm, name);
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::Settings => {
                        if self.settings_ui(ui) {
                            keep = false;
                        }
                    }
                    Dialog::CommandPalette { query, focus } => {
                        if self.command_palette_ui(ui, query, focus) {
                            keep = false;
                        }
                    }
                    Dialog::CloseApp { jobs } => {
                        ui.label(RichText::new("Fechar o Slim Desktop?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(12.0);
                        consequence(ui, &p, &jobs_stop_text(*jobs), "As conversas ficam salvas e continuam quando o app abrir.");
                        ui.add_space(16.0);
                        button_row(ui, |ui| {
                            if Btn::new("Fechar mesmo assim", Kind::Danger).show(ui, &p).clicked() {
                                self.close_confirmed = true;
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                }
            });
        });
        keep
    }

    fn settings_ui(&mut self, ui: &mut Ui) -> bool {
        let p = self.palette;
        let mut close = false;
        // A janela cresce com a tela (até 720 px) e as abas longas rolam dentro dela.
        let height = (ui.ctx().content_rect().height() - 140.0).clamp(420.0, 720.0);
        ui.set_min_height(height);
        // Estreita, a coluna das abas fica só com os ícones (o nome vai na dica).
        let narrow = ui.available_width() < SETTINGS_WIDE;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(if narrow { theme::ICON_BUTTON + 2.0 * ROW_PAD } else { 190.0 });
                let top = ui.cursor().top();
                // Mesma altura da linha do título da página: os dois títulos na mesma linha.
                ui.horizontal(|ui| {
                    ui.set_min_height(theme::BUTTON_HEIGHT);
                    ui.add_space(ROW_PAD);
                    if !narrow {
                        ui.label(RichText::new("Configurações").font(theme::medium(theme::FS_TITLE)));
                    }
                });
                ui.add_space(12.0);
                // ⌘1 a ⌘4 pulam direto para uma aba.
                let pick = ui.input_mut(|i| SETTINGS_KEYS.iter().position(|k| i.consume_key(egui::Modifiers::COMMAND, *k)));
                if let Some(n) = pick {
                    self.settings_tab = SETTINGS_TABS[n].0;
                }
                let slot = ui.painter().add(egui::Shape::Noop);
                let mut active = None;
                let mut focused = None;
                let mut ids = Vec::with_capacity(SETTINGS_TABS.len());
                for (n, (t, g, l)) in SETTINGS_TABS.into_iter().enumerate() {
                    let mut r = sidebar_item(ui, g, if narrow { "" } else { l }, &p, self.settings_tab == t, false);
                    if narrow {
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.settings_tab == t, l));
                        r = r.on_hover_text(l);
                    }
                    if self.settings_tab == t {
                        active = Some(r.rect);
                    }
                    if r.has_focus() {
                        focused = Some(n);
                        // As setas ficam com a coluna, em vez de o egui pular o foco pela tela.
                        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
                    }
                    if r.clicked() {
                        self.settings_tab = t;
                    }
                    ids.push(r.id);
                }
                // Com o foco numa aba, ↑ e ↓ andam pela lista e já abrem a aba.
                if let Some(n) = focused {
                    let (up, down) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, Key::ArrowDown)));
                    let next = if up { n.saturating_sub(1) } else if down { (n + 1).min(ids.len() - 1) } else { n };
                    if next != n {
                        self.settings_tab = SETTINGS_TABS[next].0;
                        ui.memory_mut(|m| m.request_focus(ids[next]));
                    }
                }
                // Um só fundo de seleção, elevado, que desliza até a aba escolhida.
                if let Some(r) = active {
                    let y = top + ease_to(ui.ctx(), Id::unique("settings-tab-marker"), r.top() - top, theme::MOTION_MOVE);
                    let mark = egui::Rect::from_min_size(egui::pos2(r.left(), y), r.size());
                    ui.painter().set(slot, egui::Shape::Vec(theme::raised(mark, theme::ROW_RADIUS, &p)));
                }
                // Embaixo da coluna: como fechar pelo teclado.
                if !narrow {
                    ui.add_space((height - (ui.cursor().top() - top) - 18.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.add_space(ROW_PAD);
                        key_hint(ui, "Esc", "fecha", &p);
                    });
                }
            });
            ui.add_space(12.0);
            let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, height), Sense::hover());
            ui.painter().rect_filled(sep, CornerRadius::ZERO, p.border);
            ui.add_space(24.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                // Trocar de aba: a página nova entra subindo e clareando, como as telas do app.
                // Ao abrir as Configurações vale a entrada do próprio diálogo, sem animar duas vezes.
                let now = ui.input(|i| i.time);
                let since = match self.settings_shown {
                    Some((tab, since)) if tab == self.settings_tab => since,
                    Some(_) => now,
                    None => now - PAGE_ANIM_S,
                };
                self.settings_shown = Some((self.settings_tab, since));
                let t = if self.store.settings.reduce_motion { 1.0 } else { anim_progress(ui.ctx(), since, PAGE_ANIM_S) };
                // Onde fica a área que rola (a página da aba lê isso para a barra de seções presa no alto).
                let area = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height));
                ui.data_mut(|d| d.insert_temp(settings_area_id(), area));
                // Cada aba guarda a própria rolagem.
                let out = egui::ScrollArea::vertical().id_salt(("config", self.settings_tab as usize)).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    // Folga para a barra de rolagem não encostar nos cartões, e respiro no fim da página.
                    ui.set_max_width(ui.available_width() - SCROLL_GUTTER);
                    ui.multiply_opacity(t);
                    ui.add_space((1.0 - t) * PAGE_RISE_PX);
                    self.settings_page(ui);
                    ui.add_space(20.0);
                });
                scroll_fades_h(ui, &out, p.raised, BIG_FADE);
            });
        });
        // Fechar: o "×" na linha do título da página, encostado na direita dos cartões. O
        // cabeçalho guarda essa coluna (`HEADER_CLOSE_W`), e a ação dele fica à esquerda do ×.
        let card = ui.min_rect();
        let side = theme::ICON_BUTTON;
        let x = egui::Rect::from_min_size(egui::pos2(card.right() - SCROLL_GUTTER - side, card.top() + (theme::BUTTON_HEIGHT - side) / 2.0), Vec2::splat(side));
        let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(x));
        if icon_button(&mut corner, "✕", "Fechar (Esc)", &p).clicked() {
            close = true;
        }
        close
    }

    /// Paleta rápida (⌘ P): ações do app, sessões recentes e abas de Configurações.
    fn command_palette_ui(&mut self, ui: &mut Ui, query: &mut String, focus: &mut bool) -> bool {
        let p = self.palette;
        let (up, down, enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        if esc {
            return true;
        }
        let field = menu_search(ui, &p, query, "Buscar ações, sessões ou ajustes…");
        if std::mem::take(focus) {
            field.request_focus();
        }
        if field.changed() {
            self.palette_nav.cursor = Some(0);
        }
        menu_rule(ui, &p);
        ui.add_space(4.0);
        self.palette_nav.begin(up, down, enter);
        if self.palette_nav.cursor.is_none() && self.palette_nav.count > 0 {
            self.palette_nav.cursor = Some(0);
        }

        #[derive(Clone)]
        enum PalAct {
            NewSession(u64),
            NewProject,
            ToggleSidebar,
            ToggleWorkspace,
            WsTab(WsTab),
            FindInChat,
            RenameSession(u64),
            TogglePin(u64),
            ToggleArchive(u64),
            CycleTheme,
            OpenSettings(SettingsTab),
            SelectSession(u64),
        }

        let mut items: Vec<(&'static str, &'static str, String, String, PalAct)> = Vec::new();
        if let Some(pid) = self.selected_project_id() {
            items.push(("Ações", "＋", "Nova sessão".into(), "⌘ N".into(), PalAct::NewSession(pid)));
        }
        items.push(("Ações", "▣", "Novo projeto".into(), String::new(), PalAct::NewProject));
        items.push(("Ações", "▯", if self.store.settings.sidebar_collapsed { "Mostrar sidebar".into() } else { "Esconder sidebar".into() }, "⌘ B".into(), PalAct::ToggleSidebar));
        let next_theme = match self.store.settings.theme {
            ThemePref::System => "Alternar tema: Claro",
            ThemePref::Light => "Alternar tema: Escuro",
            ThemePref::Dark => "Alternar tema: Sistema",
        };
        items.push(("Ações", "◐", next_theme.into(), String::new(), PalAct::CycleTheme));
        if let Some(sid) = self.store.selected_session
            && let Some(s) = self.store.session(sid)
        {
            items.push(("Sessão atual", "⌕", "Buscar na conversa".into(), "⌘ F".into(), PalAct::FindInChat));
            items.push(("Sessão atual", "✏", "Renomear sessão".into(), "⌘ R".into(), PalAct::RenameSession(sid)));
            items.push(("Sessão atual", "📌", if s.pinned { "Desafixar sessão".into() } else { "Fixar sessão".into() }, "⌘ ⇧ P".into(), PalAct::TogglePin(sid)));
            items.push(("Sessão atual", "🗄", if s.archived { "Desarquivar sessão".into() } else { "Arquivar sessão".into() }, "⌘ ⇧ A".into(), PalAct::ToggleArchive(sid)));
            items.push(("Sessão atual", "◫", if self.store.settings.show_workspace { "Esconder painel do projeto".into() } else { "Mostrar painel do projeto".into() }, String::new(), PalAct::ToggleWorkspace));
            items.push(("Sessão atual", "📁", "Painel: Arquivos".into(), String::new(), PalAct::WsTab(WsTab::Files)));
            items.push(("Sessão atual", "⇄", "Painel: Mudanças".into(), String::new(), PalAct::WsTab(WsTab::Changes)));
            items.push(("Sessão atual", ">_", "Painel: Terminal".into(), String::new(), PalAct::WsTab(WsTab::Terminal)));
        }
        for (tab, glyph, name) in SETTINGS_TABS {
            items.push(("Configurações", glyph, format!("Configurações: {name}"), String::new(), PalAct::OpenSettings(tab)));
        }
        let mut sessions: Vec<_> = self.store.sessions.iter().filter(|s| !s.archived).collect();
        sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_ms));
        for s in sessions.into_iter().take(20) {
            let pname = self.store.project(s.project_id).map(|pr| pr.name.as_str()).unwrap_or("");
            items.push(("Sessões recentes", "💬", s.title.clone(), pname.to_string(), PalAct::SelectSession(s.id)));
        }

        let q = query.trim().to_lowercase();
        let filtered: Vec<_> = items.into_iter().filter(|(_, _, title, sub, _)| q.is_empty() || title.to_lowercase().contains(&q) || sub.to_lowercase().contains(&q)).collect();

        let mut picked: Option<PalAct> = None;
        let out = egui::ScrollArea::vertical().id_salt("command-palette").max_height(340.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if filtered.is_empty() {
                ui.horizontal(|ui| {
                    ui.set_height(theme::ROW_H);
                    ui.add_space(MENU_PAD);
                    ui.label(RichText::new("Nenhum comando encontrado.").size(theme::FS_SMALL).color(p.text3));
                });
            }
            let mut last_group: Option<&str> = None;
            for (group, glyph, title, trailing, act) in &filtered {
                if last_group != Some(*group) {
                    if last_group.is_some() {
                        ui.add_space(6.0);
                    }
                    last_group = Some(*group);
                    ui.horizontal(|ui| {
                        ui.add_space(MENU_PAD);
                        ui.label(RichText::new(*group).size(theme::FS_CAPTION).color(p.text3));
                    });
                }
                let row = MenuRow { lead: Some((*glyph, p.text2)), title, trailing, ..MenuRow::default() };
                if nav_row(ui, &p, &mut self.palette_nav, row).0 {
                    picked = Some(act.clone());
                }
            }
        });
        scroll_fades(ui, &out, p.raised);
        ui.add_space(4.0);
        menu_rule(ui, &p);
        menu_footer(ui, |ui| {
            key_hint(ui, "↑ ↓", "navegar", &p);
            ui.add_space(8.0);
            key_hint(ui, "Enter", "abrir", &p);
            ui.add_space(8.0);
            key_hint(ui, "Esc", "fechar", &p);
        });

        let Some(act) = picked else { return false };
        match act {
            PalAct::NewSession(pid) => self.new_session_in(pid),
            PalAct::NewProject => self.open_new_project(),
            PalAct::ToggleSidebar => {
                self.store.settings.sidebar_collapsed = !self.store.settings.sidebar_collapsed;
                self.mark_dirty();
            }
            PalAct::ToggleWorkspace => {
                self.store.settings.show_workspace = !self.store.settings.show_workspace;
                self.mark_dirty();
            }
            PalAct::WsTab(tab) => {
                self.store.settings.show_workspace = true;
                self.ws.tab = Some(tab);
                if tab == WsTab::Terminal {
                    self.ws.focus_term = true;
                }
                self.mark_dirty();
            }
            PalAct::FindInChat => {
                let query = self.find.take().map(|f| f.query).unwrap_or_default();
                self.find = Some(Find { query, current: 0, total: 0, focus: true, scroll: true });
            }
            PalAct::RenameSession(sid) => self.rename_session(sid),
            PalAct::TogglePin(sid) => self.toggle_pin(sid),
            PalAct::ToggleArchive(sid) => self.toggle_archive(sid),
            PalAct::CycleTheme => {
                self.store.settings.theme = match self.store.settings.theme {
                    ThemePref::System => ThemePref::Light,
                    ThemePref::Light => ThemePref::Dark,
                    ThemePref::Dark => ThemePref::System,
                };
                self.mark_dirty();
            }
            PalAct::OpenSettings(tab) => {
                self.settings_tab = tab;
                self.dialog = Some(Dialog::Settings);
            }
            PalAct::SelectSession(id) => self.select_session(id),
        }
        true
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        match self.settings_tab {
                    SettingsTab::General => self.settings_general(ui),
                    SettingsTab::Providers => self.settings_providers(ui),
                    SettingsTab::Projects => self.settings_projects(ui),
                    SettingsTab::About => {
                        // O nome do app é o título da página, com a marca e a versão ao lado.
                        page_header_with(ui, &p, "Seus agentes de código, nas pastas dos seus projetos.", |ui| {
                            wordmark_large(ui, &p);
                            ui.add_space(2.0);
                            providers::pill(ui, concat!("v", env!("CARGO_PKG_VERSION")), p.text2, 1.0);
                        }, |_| {});
                        card(ui, &p, |ui| {
                            info_row(ui, &p, "Plano", "Tudo liberado: sem assinatura, sem limites e sem recursos bloqueados.");
                            providers::hairline(ui, &p);
                            info_row(ui, &p, "Onde roda", "Só no seu computador, nas pastas dos seus projetos. Sem VM e sem nuvem própria.");
                            providers::hairline(ui, &p);
                            info_row(ui, &p, "Custo", "O uso de IA é cobrado só pela conta do provedor que você conecta ao Slim (Anthropic, OpenAI, OpenCode, Devin e outros).");
                        });
                        ui.add_space(GROUP_GAP);
                        settings_group(ui, &p, "Seus dados e suporte");
                        let copy_id = Id::unique("suporte-copiado");
                        let now = ui.input(|i| i.time);
                        let copied_fresh = ui.data(|d| d.get_temp::<f64>(copy_id)).is_some_and(|at| now - at < 1.8);
                        if copied_fresh {
                            ui.ctx().request_repaint_after(Duration::from_millis(200));
                        }
                        card(ui, &p, |ui| {
                            if let Some(path) = self.state_path.clone() {
                                let full = agent::short_path(&path);
                                // O texto usa tudo até o botão (uma reserva fixa quebrava a descrição cedo).
                                let open = Btn::new("Abrir pasta de dados", Kind::Secondary).small();
                                let reserve = open.width(ui, &p) + 16.0;
                                setting_row(ui, &p, "Sessões e ajustes", &elide_middle(&full, 56), reserve, |ui| {
                                    if open.show(ui, &p).on_hover_text(path.display().to_string()).clicked() {
                                        open_in_file_manager(path.parent().unwrap_or(&path));
                                    }
                                });
                                providers::hairline(ui, &p);
                            }
                            let copy = if copied_fresh {
                                Btn::new("Copiado", Kind::Secondary).small().icon("✓", p.success)
                            } else {
                                Btn::new("Copiar", Kind::Secondary).small()
                            };
                            let reserve = copy.width(ui, &p) + 16.0;
                            setting_row(ui, &p, "Informações para suporte", "Versão, sistema e quantos projetos e sessões há. Sem conversas nem contas.", reserve, |ui| {
                                if copy.show(ui, &p).clicked() {
                                    ui.ctx().copy_text(self.support_info());
                                    ui.data_mut(|d| d.insert_temp(copy_id, now));
                                }
                            });
                        });
                        ui.add_space(GROUP_GAP);
                        // Créditos: uma linha do cartão que abre a lista logo abaixo, no mesmo cartão.
                        card(ui, &p, |ui| {
                            let id = Id::unique("creditos");
                            let mut open: bool = ui.data(|d| d.get_temp(id)).unwrap_or(false);
                            ui.add_space(4.0);
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), SETTING_ROW_H), Sense::click());
                            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, "Créditos e licenças"));
                            let h = anim(ui, resp.id.with("hover"), resp.hovered());
                            let title = ui.painter().text(r.left_center() - Vec2::new(0.0, 8.0), egui::Align2::LEFT_CENTER, "Créditos e licenças", FontId::proportional(theme::FS_UI), p.ink);
                            ui.painter().text(egui::pos2(title.left(), r.center().y + 9.0), egui::Align2::LEFT_CENTER, "Fontes, ícones e logos usados no app.", FontId::proportional(theme::FS_SMALL), p.text3);
                            paint_chevron(ui.painter(), egui::pos2(r.right() - 8.0, r.center().y), anim(ui, id.with("seta"), open), p.text3.lerp_to_gamma(p.ink, h));
                            focus_ring(ui, &resp, r.expand(4.0), theme::RADIUS_S, &p);
                            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.clicked() {
                                open = !open;
                                ui.data_mut(|d| d.insert_temp(id, open));
                                if open {
                                    resp.scroll_to_me(Some(Align::Center));
                                }
                            }
                            ui.add_space(4.0);
                            providers::reveal(ui, id.with("painel"), open, |ui| {
                                for (what, license) in CREDITS.iter() {
                                    providers::hairline(ui, &p);
                                    info_row(ui, &p, what, license);
                                }
                            });
                        });
                    }
        }
    }

    fn settings_general(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let jump_id = Id::unique("geral-pular");
        let tops_id = jump_id.with("onde");
        let mut jump_to: Option<usize> = None;
        page_header(ui, &p, "Geral", "Aparência, avisos e atalhos do teclado.", |_| {});
        // As seções em links de texto; a que está à vista fica sublinhada (lida no quadro anterior).
        let area = ui.data(|d| d.get_temp::<egui::Rect>(settings_area_id())).unwrap_or_else(|| ui.clip_rect());
        let clip = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), area.y_range());
        let tops: [f32; 5] = ui.data(|d| d.get_temp(tops_id)).unwrap_or([f32::MAX; 5]);
        let current = section_in_view(&tops, clip.top(), clip.bottom());
        let nav = ui
            .horizontal(|ui| {
                if let Some(k) = section_links(ui, &p, &GENERAL_SECTIONS, current) {
                    jump_to = Some(k);
                    ui.data_mut(|d| d.insert_temp(jump_id, k));
                }
            })
            .response
            .rect;
        ui.add_space(10.0);
        let want_jump = jump_to.or_else(|| ui.data_mut(|d| d.remove_temp::<usize>(jump_id)));
        let mut seen = [0.0f32; 5];
        // Ao pular, a seção para logo abaixo da barra de links presa no alto.
        let mut anchor = |ui: &mut Ui, idx: usize| {
            let r = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover()).0;
            seen[idx] = r.top();
            if want_jump == Some(idx) {
                ui.scroll_to_rect(r.translate(Vec2::new(0.0, -SECTION_BAR_H)), Some(Align::TOP));
            }
        };
        anchor(ui, 0);
        settings_group(ui, &p, "Aparência");
        card(ui, &p, |ui| {
            // Cada seletor do tamanho do próprio texto, todos encostados na direita.
            let theme = self.store.settings.theme;
            let items = [("Sistema", Some(("◐", p.ink))), ("Claro", Some(("☀", p.ink))), ("Escuro", Some(("☾", p.ink)))];
            let w = seg_fit_width(ui, &items);
            setting_row(ui, &p, "Tema", "Claro, escuro ou igual ao sistema.", w + 12.0, |ui| {
                let all = [ThemePref::System, ThemePref::Light, ThemePref::Dark];
                let at = all.iter().position(|t| *t == theme).unwrap_or(0);
                if let Some(i) = segmented(ui, &p, Id::unique("tema"), w, &items, at) {
                    self.store.settings.theme = all[i];
                    self.dirty = true;
                }
            });
            providers::hairline(ui, &p);
            let two = self.store.settings.two_line_rows;
            let items = [("Uma linha", None), ("Duas linhas", None)];
            let w = seg_fit_width(ui, &items);
            setting_row(ui, &p, "Linhas da sessão", "Duas linhas mostram estado e hora.", w + 12.0, |ui| {
                if let Some(i) = segmented(ui, &p, Id::unique("linhas"), w, &items, two as usize) {
                    self.store.settings.two_line_rows = i == 1;
                    self.dirty = true;
                }
            });
            providers::hairline(ui, &p);
            let sort = self.store.settings.sort;
            let items: Vec<(&str, Option<(&str, Color32)>)> = SortOrder::ALL.iter().map(|s| (s.label(), None)).collect();
            let w = seg_fit_width(ui, &items);
            setting_row(ui, &p, "Ordem dos projetos", "Como os projetos aparecem na sidebar.", w + 12.0, |ui| {
                let at = SortOrder::ALL.iter().position(|s| *s == sort).unwrap_or(0);
                if let Some(i) = segmented(ui, &p, Id::unique("ordem"), w, &items, at) {
                    self.store.settings.sort = SortOrder::ALL[i];
                    self.dirty = true;
                }
            });
            providers::hairline(ui, &p);
            let scale = self.store.settings.text_scale;
            let items: Vec<(&str, Option<(&str, Color32)>)> = ["90%", "100%", "110%", "125%"].iter().map(|s| (*s, None)).collect();
            let w = seg_fit_width(ui, &items);
            setting_row(ui, &p, "Tamanho do texto", "Também muda com ⌘ + e ⌘ −.", w + 12.0, |ui| {
                if let Some(i) = segmented(ui, &p, Id::unique("tamanho"), w, &items, nearest_step(scale)) {
                    self.store.settings.text_scale = ZOOM_STEPS[i];
                    self.dirty = true;
                }
            });
            providers::hairline(ui, &p);
            let compact = self.store.settings.compact_chat;
            let items = [("Confortável", None), ("Compacta", None)];
            let w = seg_fit_width(ui, &items);
            setting_row(ui, &p, "Densidade da conversa", "Compacta põe menos espaço entre os passos e os turnos.", w + 12.0, |ui| {
                if let Some(i) = segmented(ui, &p, Id::unique("densidade"), w, &items, compact as usize) {
                    self.store.settings.compact_chat = i == 1;
                    self.dirty = true;
                }
            });
            providers::hairline(ui, &p);
            let show_thinking = self.store.settings.show_thinking;
            setting_row(ui, &p, "Mostrar o raciocínio", "Desligado, o modelo continua pensando, mas o resumo não aparece e a resposta começa mais cedo.", SWITCH_W + 12.0, |ui| {
                if switch(ui, &p, show_thinking, "Mostrar o raciocínio").clicked() {
                    self.store.settings.show_thinking = !show_thinking;
                    self.dirty = true;
                }
            });
            providers::hairline(ui, &p);
            let reduce = self.store.settings.reduce_motion;
            setting_row(ui, &p, "Reduzir animações", "Tira os movimentos, o brilho do “Pensando…” e o cursor piscando.", SWITCH_W + 12.0, |ui| {
                if switch(ui, &p, reduce, "Reduzir animações").clicked() {
                    self.store.settings.reduce_motion = !reduce;
                    self.dirty = true;
                }
            });
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 1);
        settings_group(ui, &p, "Projetos novos");
        card(ui, &p, |ui| {
            // A mesma linha das outras opções: título e descrição à esquerda, seletor à direita.
            // Só os níveis que o Slim distingue: "Editar" nele roda como acesso total.
            let all = AgentKind::Slim.autonomy_choices();
            let current = self.store.settings.default_autonomy.shown_for(AgentKind::Slim);
            let items: Vec<(&str, Option<(&str, Color32)>)> = all.iter().map(|a| (a.short(), Some(mode_icon(*a, &p)))).collect();
            let at = all.iter().position(|a| *a == current).unwrap_or(0);
            let w = seg_fit_width(ui, &items);
            let desc = format!("{} Cada projeto pode trocar o modo no campo de mensagem.", current.hint());
            setting_row(ui, &p, "Modo do agente", &desc, w + 12.0, |ui| {
                if let Some(i) = segmented(ui, &p, Id::unique("modo-padrao"), w, &items, at) {
                    self.store.settings.default_autonomy = all[i];
                    self.dirty = true;
                }
            });
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 2);
        settings_group(ui, &p, "Avisos");
        card(ui, &p, |ui| {
            let on = self.store.settings.notify_done;
            setting_row(ui, &p, "Avisar quando o agente terminar", "Com o app em segundo plano, o ícone pula no Dock e aparece uma notificação.", SWITCH_W + 12.0, |ui| {
                if switch(ui, &p, on, "Avisar quando o agente terminar").clicked() {
                    self.store.settings.notify_done = !on;
                    self.dirty = true;
                }
            });
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 3);
        settings_group(ui, &p, "Atalhos");
        card(ui, &p, |ui| {
            // Duas colunas temáticas: Janela/Navegação à esquerda, Conversa/Edição à direita.
            const NAV_KEYS: [(&str, &str); 9] = [
                ("⌘ N", "Nova sessão"),
                ("⌘ P", "Paleta rápida de comandos"),
                ("⌘ K", "Buscar sessões na sidebar"),
                ("⌘ B", "Mostrar ou esconder a sidebar"),
                ("⌘ ,", "Abrir as Configurações"),
                ("↑ ↓", "Andar nos menus"),
                ("Esc", "Fechar menu ou janela"),
                ("⌘ +", "Aumentar o texto"),
                ("⌘ −", "Diminuir o texto"),
            ];
            const CHAT_KEYS: [(&str, &str); 10] = [
                ("Enter", "Enviar a mensagem"),
                ("⌥ Enter", "Enviar agora enquanto trabalha"),
                ("⇧ Enter", "Nova linha"),
                ("⇧ Tab", "Trocar o modo do agente"),
                ("⌘ F", "Buscar na conversa"),
                ("⌘ ↓", "Ir para o fim da conversa"),
                ("⌥ ↑ ↓", "Pedido anterior ou seguinte"),
                ("⌘ R", "Renomear a sessão"),
                ("⌘ ⇧ P", "Fixar a sessão"),
                ("⌘ ⇧ A", "Arquivar a sessão"),
            ];
            let cap_w = NAV_KEYS
                .iter()
                .chain(CHAT_KEYS.iter())
                .map(|(k, _)| tracked(ui.painter(), &fmt_keys(k), FontId::proportional(theme::FS_CAPTION), p.text2, theme::TRACK_SMALL).size().x + 12.0)
                .fold(52.0, f32::max);
            ui.add_space(4.0);
            ui.columns(2, |cols| {
                for (col, title, list) in [(0, "Janela e navegação", &NAV_KEYS[..]), (1, "Conversa e sessão", &CHAT_KEYS[..])] {
                    let ui = &mut cols[col];
                    ui.label(RichText::new(title).size(theme::FS_CAPTION).color(p.text3));
                    ui.add_space(4.0);
                    for (k, d) in list {
                        ui.horizontal(|ui| {
                            ui.set_min_height(30.0);
                            let cap = egui::Rect::from_min_size(ui.cursor().min + Vec2::new(0.0, 5.0), Vec2::new(cap_w, 20.0));
                            ui.allocate_exact_size(Vec2::new(cap_w, 30.0), Sense::hover());
                            key_cap(ui.painter(), cap, k, &p);
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(RichText::new(*d).size(theme::FS_UI).color(p.text2)).truncate());
                        });
                    }
                }
            });
            ui.add_space(2.0);
        });
        seen[4] = ui.min_rect().bottom();
        ui.data_mut(|d| d.insert_temp(tops_id, seen));
        // Rolou para além dos links: uma cópia deles fica presa no alto da área, sobre a página.
        if nav.top() < clip.top() {
            let bar = egui::Rect::from_min_size(clip.left_top(), Vec2::new(clip.width(), SECTION_BAR_H));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, p.raised);
            ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.border));
            // A barra segura o clique: o que está embaixo dela na página não responde.
            ui.interact(bar, jump_id.with("barra"), Sense::click());
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(Layout::left_to_right(Align::Center)));
            if let Some(k) = section_links(&mut row, &p, &GENERAL_SECTIONS, current) {
                ui.data_mut(|d| d.insert_temp(jump_id, k));
            }
        }
    }

    /// Modo do projeto (segmentos com o ponto de cada modo), nos níveis que o Slim distingue.
    fn mode_fields(&mut self, ui: &mut Ui, kind: &mut AgentKind, autonomy: &mut Autonomy) {
        let p = self.palette;
        field_label(ui, "Modo", &p);
        let choices = kind.autonomy_choices();
        let shown = autonomy.shown_for(*kind);
        let items: Vec<(&str, Option<(&str, Color32)>)> = choices.iter().map(|a| (a.short(), Some(mode_icon(*a, &p)))).collect();
        let at = choices.iter().position(|a| *a == shown).unwrap_or(0);
        let width = ui.available_width();
        if let Some(i) = segmented(ui, &p, Id::unique("modo-projeto"), width, &items, at) {
            *autonomy = choices[i];
        }
        ui.add_space(2.0);
        ui.label(RichText::new(shown.hint()).size(theme::FS_SMALL).color(p.text3));
    }

    fn settings_projects(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut new_project = false;
        page_header(ui, &p, "Projetos", "Cada projeto é uma pasta do seu computador, com modelo e modo próprios.", |ui| {
            new_project = Btn::new("Novo projeto", Kind::Secondary).icon("＋", p.text2).show(ui, &p).clicked();
        });
        if self.store.projects.is_empty() {
            // Lista vazia: um convite no meio, com o mesmo botão do cabeçalho.
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_icon(ui.painter(), r.center(), "📁", 22.0, p.text3);
                ui.add_space(4.0);
                ui.label(RichText::new("Nenhum projeto ainda").font(theme::medium(theme::FS_UI)).color(p.text2));
                ui.label(RichText::new("Escolha uma pasta do seu computador para o agente trabalhar nela.").size(theme::FS_SMALL).color(p.text3));
                ui.add_space(12.0);
                new_project |= Btn::new("Novo projeto", Kind::Secondary).icon("＋", p.text2).show(ui, &p).clicked();
            });
        }
        if new_project {
            self.open_new_project();
        }
        if self.store.projects.is_empty() {
            return;
        }
        self.ensure_logos(ui.ctx());
        let projects: Vec<Project> = self.store.projects.clone();
        card(ui, &p, |ui| {
            for (n, proj) in projects.into_iter().enumerate() {
                if n > 0 {
                    providers::hairline(ui, &p);
                }
                let count = self.store.sessions.iter().filter(|s| s.project_id == proj.id).count();
                let sessions = if count == 1 { "1 sessão".to_string() } else { format!("{count} sessões") };
                let missing = !proj.path.is_dir();
                let shown_mode = proj.autonomy.shown_for(proj.agent).short();
                let shown_model = if proj.model.trim().is_empty() { "padrão".to_string() } else { elide_chars(proj.model.trim(), 22) };
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(SETTING_ROW_H);
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (tile, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    project_tile(ui.painter(), tile, &p);
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 200.0).max(120.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add(egui::Label::new(RichText::new(&proj.name).font(theme::medium(theme::FS_UI))).truncate());
                            ui.label(RichText::new(&sessions).size(theme::FS_SMALL).color(p.text3));
                            if missing {
                                providers::pill(ui, "Pasta ausente", p.danger, 1.0);
                            } else {
                                providers::pill(ui, shown_mode, p.text2, 1.0);
                                ui.label(RichText::new(&shown_model).size(theme::FS_CAPTION).color(p.text3));
                            }
                        });
                        ui.horizontal(|ui| {
                            // Só a pasta: o motor é sempre o Slim, repetir o nome em cada linha não diz nada.
                            // Corta por pasta ("~/…/app"), nunca no meio de um nome.
                            let full = agent::short_path(&proj.path);
                            let font = FontId::monospace(theme::MONO_SMALL);
                            let max_w = ui.available_width() - 4.0;
                            let shown = elide_path(&full, |t| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= max_w);
                            ui.add(egui::Label::new(RichText::new(shown).font(font.clone()).color(if missing { p.danger } else { p.text3 })).truncate()).on_hover_text(proj.path.display().to_string());
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Btn::new("Remover", Kind::Quiet).small().show(ui, &p).on_hover_text("Tira o projeto da lista (pede confirmação)").clicked() {
                            self.dialog = Some(Dialog::RemoveProject { id: proj.id });
                        }
                        if Btn::new("Editar", Kind::Ghost).small().show(ui, &p).clicked() {
                            self.dialog = Some(Dialog::EditProject {
                                id: proj.id,
                                name: proj.name.clone(),
                                path: proj.path.display().to_string(),
                                agent: proj.agent,
                                model: proj.model.clone(),
                                autonomy: proj.autonomy,
                                error: String::new(),
                            });
                        }
                        if !missing && icon_button(ui, "📂", "Abrir no Finder", &p).clicked() {
                            open_in_file_manager(&proj.path);
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.age() < t.life());
        if self.toasts.is_empty() {
            return;
        }
        let p = self.palette;
        // Logo acima do campo de mensagem, encostados na borda direita dele: empilhados, todos
        // terminam na mesma vertical (centrados, larguras diferentes formavam uma escada).
        let screen = ctx.content_rect();
        let (right_x, bottom) = match self.composer_rect {
            Some(r) => (r.right(), r.top() - 12.0),
            None => (screen.right() - 24.0, screen.bottom() - 96.0),
        };
        let reduce = self.store.settings.reduce_motion;
        let (mut act, mut close, mut held) = (None, None, Vec::new());
        // Cada aviso numa área própria, centrada no mesmo eixo, do mais novo (embaixo) para os
        // mais antigos; cada um desliza até o lugar dele na pilha quando outro entra ou sai.
        self.toast_layers.clear();
        let mut stack = 0.0;
        for (n, t) in self.toasts.iter().enumerate().rev() {
            // Entra subindo 10 px em 220 ms; sai descendo 6 px e clareando nos últimos 400 ms.
            let (age, life) = (t.age().as_secs_f32(), t.life().as_secs_f32());
            let enter = if reduce { 1.0 } else { egui::emath::easing::cubic_out((age / 0.22).min(1.0)) };
            let leave = ((life - age) / 0.4).clamp(0.0, 1.0);
            let alpha = enter * leave;
            let lift = ease_to(ctx, Id::unique(("toast-y", t.born)), stack, theme::MOTION_MOVE);
            let area = egui::Area::new(Id::unique(("toast", t.born)))
                .pivot(egui::Align2::RIGHT_BOTTOM)
                .fixed_pos(egui::pos2(right_x, bottom - lift))
                .order(egui::Order::Foreground)
                .interactable(alpha > 0.5)
                .show(ctx, |ui| {
                    ui.multiply_opacity(alpha);
                    announce(ui, Id::unique(("aviso-toast", t.born)), &t.msg);
                    egui::Frame::new()
                        .fill(p.raised)
                        .stroke(Stroke::new(1.0, p.border))
                        .shadow(theme::shadow_float(&p))
                        .corner_radius(CornerRadius::same(theme::MENU_RADIUS))
                        .inner_margin(Margin { left: 12, right: 8, top: 8, bottom: 8 })
                        .show(ui, |ui| {
                            ui.set_max_width(440.0);
                            ui.horizontal(|ui| {
                                ui.set_min_height(26.0);
                                ui.spacing_mut().item_spacing.x = 8.0;
                                // Só o erro leva cor; informação e confirmação ficam em cinza.
                                let (glyph, color) = match t.icon {
                                    ToastIcon::Info => ("ⓘ", p.text2),
                                    ToastIcon::Ok => ("ok", p.text2),
                                    ToastIcon::Error => ("alert", p.danger),
                                };
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                paint_icon(ui.painter(), r.center(), glyph, 14.5, color);
                                ui.add(egui::Label::new(RichText::new(&t.msg).color(p.ink).size(theme::FS_UI)).wrap());
                                if let Some((label, a)) = &t.action
                                    && Btn::new(label, Kind::Ghost).small().height(26.0).show(ui, &p).clicked()
                                {
                                    act = Some((n, a.clone()));
                                }
                                if icon_button(ui, "✕", "Fechar o aviso", &p).clicked() {
                                    close = Some(n);
                                }
                            });
                        });
                });
            // Com o mouse em cima, o aviso não corre para sumir.
            if alpha > 0.5 && area.response.contains_pointer() {
                held.push(n);
            }
            self.toast_layers.push(area.response.layer_id.id);
            let drop = if reduce { 0.0 } else { (1.0 - enter) * 10.0 + (1.0 - leave) * 6.0 };
            if drop > 0.0 {
                ctx.transform_layer_shapes(area.response.layer_id, egui::emath::TSTransform::from_translation(Vec2::new(0.0, drop)));
            }
            stack += area.response.rect.height() + 8.0;
        }
        // O tempo real desde o quadro anterior (com o mouse parado, os quadros vêm a cada 400 ms).
        let dt = Duration::from_secs_f32(ctx.input(|i| i.unstable_dt).clamp(0.0, 1.0));
        for n in held {
            self.toasts[n].paused += dt;
        }
        if let Some((n, a)) = act {
            match a {
                ToastAction::Unarchive(id) => self.undo_archive(id),
                ToastAction::RestoreModel { pid, agent, model, provider, effort, active } => self.restore_model(pid, agent, model, provider, effort, active),
            }
            self.toasts.remove(n);
        } else if let Some(n) = close {
            self.toasts.remove(n);
        }
        let animating = self.toasts.iter().any(|t| {
            let (a, life) = (t.age().as_secs_f32(), t.life().as_secs_f32());
            a < 0.22 || a > life - 0.4
        });
        ctx.request_repaint_after(Duration::from_millis(if animating { 16 } else { 400 }));
    }
}

/// Quanto um aviso fica na tela; uma falha fica mais, para dar tempo de ler.
const TOAST_LIFE: Duration = Duration::from_secs(6);
const TOAST_ERROR_LIFE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToastIcon {
    Info,
    Ok,
    Error,
}

/// O que o botão de um aviso faz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToastAction {
    Unarchive(u64),
    /// Volta o modelo do projeto e o provedor do Slim de antes da escolha no menu.
    RestoreModel { pid: u64, agent: AgentKind, model: String, provider: String, effort: String, active: Option<slim_tui::api::LoginProvider> },
}

struct Toast {
    msg: String,
    /// Quando entrou (também o nome dele na tela).
    born: Instant,
    /// Quanto tempo ficou parado com o mouse em cima (não conta para sumir).
    paused: Duration,
    icon: ToastIcon,
    action: Option<(&'static str, ToastAction)>,
}

impl Toast {
    fn age(&self) -> Duration {
        self.born.elapsed().saturating_sub(self.paused)
    }

    fn life(&self) -> Duration {
        if self.icon == ToastIcon::Error { TOAST_ERROR_LIFE } else { TOAST_LIFE }
    }
}

fn apply_event(s: &mut store::Session, ev: AgentEvent, kind: Option<AgentKind>, finished: &mut bool) {
    match ev {
        AgentEvent::SessionId(id) => {
            s.agent_session = Some(id);
            s.agent_session_kind = kind;
        }
        AgentEvent::Text(t) => s.messages.push(Msg::Assistant { text: t }),
        AgentEvent::TextDelta(t) => match s.messages.last_mut() {
            Some(Msg::Assistant { text }) => text.push_str(&t),
            _ => s.messages.push(Msg::Assistant { text: t }),
        },
        AgentEvent::ThinkingDelta(t) => match s.messages.last_mut() {
            Some(Msg::Thinking { text, .. }) => text.push_str(&t),
            _ => s.messages.push(Msg::Thinking { text: t, at_ms: store::now_ms() }),
        },
        AgentEvent::Thinking(t) => s.messages.push(Msg::Thinking { text: t, at_ms: store::now_ms() }),
        // Pedidos à pessoa não viram mensagem: ficam num cartão até a resposta. Mensagens em
        // trânsito, atividade e pausa também são tratadas em `App::pump`.
        AgentEvent::Beat | AgentEvent::Ask { .. } | AgentEvent::Steered(_) | AgentEvent::Requeue { .. } | AgentEvent::Paused(_) | AgentEvent::Activity(_) | AgentEvent::NeedsRecovery(_) => {}
        AgentEvent::ToolStart { id, name, input } => {
            // A lista de tarefas restaurada volta igual no começo da conversa retomada: não repete.
            let last_todo = s.messages.iter().rev().find_map(|m| match m {
                Msg::Tool { name: n, input: i, .. } if agent::is_todo_tool(n) => Some(i.as_str()),
                _ => None,
            });
            if agent::is_todo_tool(&name) && last_todo == Some(input.as_str()) {
                return;
            }
            s.messages.push(Msg::Tool { id, name, input, output: None, is_error: false, started_ms: store::now_ms(), ended_ms: 0 })
        }
        AgentEvent::ToolInput { id, input } => {
            if let Some(Msg::Tool { input: i, .. }) = s.messages.iter_mut().rev().find(|m| matches!(m, Msg::Tool { id: tid, .. } if *tid == id)) {
                *i = input;
            }
        }
        AgentEvent::Context { used, window } => s.context = (used, window),
        AgentEvent::ToolEnd { id, output, is_error } => {
            let open = s.messages.iter().rposition(|m| matches!(m, Msg::Tool { id: tid, output: None, .. } if *tid == id || id.is_empty()));
            // Um job em segundo plano que terminou publica a saída final no mesmo passo que o
            // lançou (como no terminal), no lugar do aviso de que ele começou.
            let launched = || s.messages.iter().rposition(|m| matches!(m, Msg::Tool { id: tid, .. } if !id.is_empty() && *tid == id));
            let slot = match open {
                Some(i) => Some(i),
                // Fim vazio de um passo que não apareceu (a lista repetida acima): nada a mostrar.
                None if output.is_empty() && !is_error => return,
                None => launched(),
            };
            match slot.and_then(|i| s.messages.get_mut(i)) {
                Some(Msg::Tool { output: o, is_error: e, ended_ms, .. }) => {
                    *o = Some(output);
                    *e = is_error;
                    *ended_ms = store::now_ms();
                }
                _ => {
                    let t = store::now_ms();
                    s.messages.push(Msg::Tool { id, name: "resultado".into(), input: String::new(), output: Some(output), is_error, started_ms: t, ended_ms: t })
                }
            }
        }
        AgentEvent::Done { summary, is_error } => {
            let text = if summary.is_empty() { "Concluído".to_string() } else { format!("Concluído: {summary}") };
            s.messages.push(Msg::Status { text, is_error, at_ms: store::now_ms() });
        }
        AgentEvent::Error(e) => s.messages.push(Msg::Status { text: e, is_error: true, at_ms: store::now_ms() }),
        AgentEvent::Raw(r) => s.messages.push(Msg::Status { text: agent::clip(&r, 2000), is_error: false, at_ms: store::now_ms() }),
        AgentEvent::Exited { code, stderr_tail } => {
            *finished = true;
            // Já concluiu, ou saiu sem erro logo depois de dizer o que deu errado: nada a acrescentar.
            let had_done = s.messages.iter().rev().take_while(|m| !matches!(m, Msg::User { .. })).any(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído")))
                || (code == Some(0) && matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. })));
            for m in s.messages.iter_mut().rev().take_while(|m| !matches!(m, Msg::User { .. })) {
                if let Msg::Tool { output: o @ None, ended_ms, .. } = m {
                    *o = Some(String::new());
                    *ended_ms = store::now_ms();
                }
            }
            if !had_done {
                let mut text = match code {
                    Some(0) => "O agente terminou.".to_string(),
                    Some(c) => format!("O agente parou com código {c}."),
                    None => "O agente foi interrompido.".to_string(),
                };
                if code != Some(0) && !stderr_tail.trim().is_empty() {
                    text.push('\n');
                    text.push_str(stderr_tail.trim());
                }
                s.messages.push(Msg::Status { text, is_error: code != Some(0), at_ms: store::now_ms() });
            }
        }
    }
}

// ---------- peças visuais ----------

/// O que vai junto com o app e sob qual licença (os textos completos ficam em `assets/`).
const CREDITS: [(&str, &str); 4] = [
    ("Figtree", "Erik Kennedy. SIL Open Font License 1.1."),
    ("JetBrains Mono", "JetBrains. SIL Open Font License 1.1."),
    ("Ícones Lucide", "Lucide Contributors. Licença ISC."),
    ("Logos dos provedores", "LobeHub Icons, licença MIT. As marcas pertencem a cada empresa."),
];

/// A logo no app: só o anel, na cor do texto do tema. O quadrado branco é só do ícone do Dock.
fn paint_logo_mark(ui: &mut Ui, p: &Palette, size: f32) {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Logo do Slim"));
    paint_logo(ui.painter(), r.center(), size * LOGO_MARK, p.ink);
}

fn wordmark_large(ui: &mut Ui, p: &Palette) {
    paint_logo_mark(ui, p, 28.0);
    ui.add_space(4.0);
    ui.label(RichText::new("Slim Desktop").font(theme::medium(theme::FS_PAGE)).extra_letter_spacing(theme::TRACK_PAGE).color(p.ink));
}

/// Proporção do anel no ícone (`assets/icon.png`), em fração do lado do quadrado branco: o raio
/// externo e a espessura. No app vale a mesma razão entre a linha e o raio.
const LOGO_RING: f32 = 0.425;
const LOGO_RING_W: f32 = 0.065;
/// Raio externo do anel no app, em fração do espaço reservado à logo (perto do tamanho do texto).
const LOGO_MARK: f32 = 0.34;

/// Marca do app: um anel com o miolo vazio. `r` é o raio externo; a linha não fica mais fina que
/// 1,3 px, para o anel não sumir nos tamanhos pequenos.
fn paint_logo(painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    let w = logo_ring_width(r);
    painter.circle_stroke(c, r - w / 2.0, Stroke::new(w, color));
}

/// Voltas por segundo do arco que gira sobre o anel enquanto o agente trabalha.
const LOGO_SPIN_HZ: f64 = 0.9;

/// Um arco de um quarto de volta sobre o anel do logo, começando em `turn` (0→1, uma volta).
fn paint_logo_arc(painter: &egui::Painter, c: egui::Pos2, r: f32, turn: f32, color: Color32) {
    let w = logo_ring_width(r);
    let start = turn * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    let pts: Vec<egui::Pos2> = (0..=12).map(|k| {
        let a = start + std::f32::consts::FRAC_PI_2 * (k as f32 / 12.0);
        c + Vec2::new(a.cos(), a.sin()) * (r - w / 2.0)
    }).collect();
    painter.add(egui::Shape::line(pts, Stroke::new(w, color)));
}

fn logo_ring_width(r: f32) -> f32 {
    (r * LOGO_RING_W / LOGO_RING).max(1.3)
}

/// Fundo da tela de nova sessão: um degradê vertical bem leve e um brilho radial suave atrás
/// do campo de mensagem (`glow_y` é a altura do centro do brilho, de 0 a 1).
fn paint_backdrop(ui: &mut Ui, p: &Palette, glow_y: f32) {
    let rect = ui.max_rect();
    let (top, bottom, glow, strength) = if p.dark {
        (Color32::from_rgb(0x15, 0x15, 0x1c), Color32::from_rgb(0x11, 0x11, 0x17), (0x8a, 0x90, 0xa8), 0.06)
    } else {
        (Color32::from_rgb(0xf3, 0xf4, 0xf7), Color32::from_rgb(0xfb, 0xfb, 0xfc), (0xff, 0xff, 0xff), 0.65)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().add(egui::Shape::mesh(radial_glow(
        egui::pos2(rect.center().x, rect.top() + rect.height() * glow_y),
        Vec2::new(rect.width() * 0.65, rect.height() * 0.55),
        glow,
        strength,
    )));
}

/// Elipse que some do centro para a borda (queda suave, sem degraus): anéis concêntricos com a
/// opacidade (1 − r²)², cada um ligado ao seguinte por triângulos.
fn radial_glow(c: egui::Pos2, radius: Vec2, (r, g, b): (u8, u8, u8), strength: f32) -> egui::Mesh {
    const RINGS: u32 = 14;
    const SEG: u32 = 64;
    let mut mesh = egui::Mesh::default();
    let color = |t: f32| {
        let a = (1.0 - t * t).max(0.0).powi(2) * strength;
        Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0).round() as u8)
    };
    mesh.colored_vertex(c, color(0.0));
    for k in 1..=RINGS {
        let t = k as f32 / RINGS as f32;
        for j in 0..SEG {
            let a = j as f32 / SEG as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(c + Vec2::new(a.cos() * radius.x * t, a.sin() * radius.y * t), color(t));
        }
    }
    let at = |k: u32, j: u32| 1 + (k - 1) * SEG + j % SEG;
    for j in 0..SEG {
        mesh.add_triangle(0, at(1, j), at(1, j + 1));
    }
    for k in 1..RINGS {
        for j in 0..SEG {
            mesh.add_triangle(at(k, j), at(k + 1, j), at(k + 1, j + 1));
            mesh.add_triangle(at(k, j), at(k + 1, j + 1), at(k, j + 1));
        }
    }
    mesh
}

/// Cartão das Configurações. No claro ele é branco sobre o branco do diálogo, só com o
/// contorno: o cinza parecia área desligada e escondia a trilha dos controles segmentados.
fn card(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(card_fill(p))
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn card_fill(p: &Palette) -> Color32 {
    if p.dark { p.surface } else { p.raised }
}

/// Cabeçalho de cada página das Configurações: título, ação à direita (se houver) e subtítulo.
/// A altura é a mesma com ou sem botão, e toda página tem subtítulo: o conteúdo começa no mesmo
/// lugar em todas as abas. A direita guarda a coluna do × de fechar.
fn page_header(ui: &mut Ui, p: &Palette, title: &str, sub: &str, action: impl FnOnce(&mut Ui)) {
    page_header_with(ui, p, sub, |ui| {
        ui.label(RichText::new(title).font(theme::medium(theme::FS_PAGE)).extra_letter_spacing(theme::TRACK_PAGE));
    }, action);
}

/// `page_header` com o título desenhado por quem chama (o "Sobre" põe a marca e a versão).
fn page_header_with(ui: &mut Ui, p: &Palette, sub: &str, title: impl FnOnce(&mut Ui), action: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(theme::BUTTON_HEIGHT);
        title(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(HEADER_CLOSE_W);
            action(ui);
        });
    });
    ui.add(egui::Label::new(RichText::new(sub).size(theme::FS_SMALL).color(p.text3)).wrap());
    ui.add_space(16.0);
}

/// Nome de um grupo de ajustes, logo acima do cartão: menor e em peso médio, para não se
/// confundir com o título das linhas.
fn settings_group(ui: &mut Ui, p: &Palette, title: &str) {
    ui.label(RichText::new(title).font(theme::medium(theme::FS_SMALL)).color(p.text2));
    ui.add_space(8.0);
}

/// Onde fica, na tela, a área que rola das Configurações (gravada a cada quadro).
fn settings_area_id() -> Id {
    Id::unique("configuracoes-area")
}

/// As seções da aba Geral, na ordem da página.
const GENERAL_SECTIONS: [&str; 4] = ["Aparência", "Projetos novos", "Avisos", "Atalhos"];

/// Altura da barra de links das seções quando ela fica presa no alto.
const SECTION_BAR_H: f32 = 36.0;

/// A seção à vista: a última cujo começo já passou do alto da área (`top`). No fim da página
/// (o fim dela à vista, depois de rolar), a última que começa dentro da área, que talvez nunca
/// chegue ao alto. `tops` traz o começo de cada seção e, por último, o fim da página.
fn section_in_view(tops: &[f32], top: f32, bottom: f32) -> usize {
    let (starts, end) = tops.split_at(tops.len().saturating_sub(1));
    let passed = starts.iter().rposition(|&y| y <= top + SECTION_BAR_H + 12.0).unwrap_or(0);
    let scrolled = starts.first().is_some_and(|&y| y < top);
    if scrolled && end.first().is_some_and(|&e| e <= bottom + 1.0) {
        return starts.iter().rposition(|&y| y < bottom).unwrap_or(passed).max(passed);
    }
    passed
}

/// Links de texto para as seções de uma página; a de `current` fica sublinhada, na cor do texto.
fn section_links(ui: &mut Ui, p: &Palette, labels: &[&str], current: usize) -> Option<usize> {
    let mut pick = None;
    ui.spacing_mut().item_spacing.x = 16.0;
    for (k, label) in labels.iter().enumerate() {
        let galley = ui.painter().layout_no_wrap((*label).to_owned(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
        let (r, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(0.0, 8.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Link, true, k == current, *label));
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        let on = k == current;
        let color = if on { p.ink } else { p.text3.lerp_to_gamma(p.ink, h) };
        let text_r = egui::Rect::from_center_size(r.center(), galley.size());
        ui.painter().galley(text_r.min, galley, color);
        if on {
            ui.painter().hline(text_r.x_range(), text_r.bottom() + 3.0, Stroke::new(1.5, p.ink));
        }
        focus_ring(ui, &resp, r.expand(2.0), theme::RADIUS_XS, p);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            pick = Some(k);
        }
    }
    pick
}

/// Medidas do interruptor.
const SWITCH_W: f32 = 36.0;
const SWITCH_H: f32 = 20.0;

/// Trilha do interruptor (`t`: 0 desligado → 1 ligado; `h`: mouse em cima). Desligado é neutra e
/// escurece com o mouse; ligado é a cor de destaque, que ganha contraste com o mouse.
fn switch_track(p: &Palette, t: f32, h: f32) -> Color32 {
    let off = p.border_strong.lerp_to_gamma(p.text3, 0.35 * h);
    let on = p.accent.lerp_to_gamma(p.ink, 0.12 * h);
    off.lerp_to_gamma(on, t)
}

/// Interruptor liga/desliga: trilha na cor de destaque quando ligado e bolinha que desliza;
/// pressionada, a bolinha estica para o lado para onde vai. Devolve a resposta; quem chama inverte
/// o valor no clique.
fn switch(ui: &mut Ui, p: &Palette, on: bool, label: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(SWITCH_W, SWITCH_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let t = ui.ctx().animate_bool_with_time_and_easing(resp.id.with("on"), on, motion(ui.ctx(), theme::MOTION_MOVE), egui::emath::easing::cubic_out);
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let down = anim(ui, resp.id.with("down"), resp.is_pointer_button_down_on());
    ui.painter().rect_filled(r, CornerRadius::same((SWITCH_H / 2.0) as u8), switch_track(p, t, h));
    let knob_r = SWITCH_H / 2.0 - 2.0;
    let stretch = 4.0 * down;
    let x = egui::lerp((r.left() + SWITCH_H / 2.0)..=(r.right() - SWITCH_H / 2.0), t) + stretch / 2.0 * (1.0 - 2.0 * t);
    let knob = egui::Rect::from_center_size(egui::pos2(x, r.center().y), Vec2::new(2.0 * knob_r + stretch, 2.0 * knob_r));
    let round = CornerRadius::same(knob_r as u8);
    ui.painter().add(egui::epaint::Shadow { offset: [0, 1], blur: 3, spread: 0, color: Color32::from_black_alpha(0x30) }.as_shape(knob, round));
    // No escuro a trilha ligada é clara: a bolinha escurece junto para não sumir nela.
    let knob_fill = if p.dark { Color32::WHITE.lerp_to_gamma(p.page, t) } else { Color32::WHITE };
    ui.painter().rect_filled(knob, round, knob_fill);
    focus_ring(ui, &resp, r, (SWITCH_H / 2.0) as u8, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Altura mínima de uma linha de ajuste (sem o respiro de 4 px em cima e embaixo).
const SETTING_ROW_H: f32 = 48.0;

/// Linha só de informação (sem controle): o texto usa a largura toda do cartão.
fn info_row(ui: &mut Ui, p: &Palette, title: &str, desc: &str) {
    ui.add_space(4.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).size(theme::FS_UI));
        ui.add(egui::Label::new(RichText::new(desc).size(theme::FS_SMALL).color(p.text3)).wrap());
    });
    ui.add_space(4.0);
}

/// Linha de ajuste: título e descrição à esquerda, controle à direita. `reserve` é a largura
/// guardada para o controle; a descrição quebra antes de encostar nele.
fn setting_row(ui: &mut Ui, p: &Palette, title: &str, desc: &str, reserve: f32, control: impl FnOnce(&mut Ui)) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        // Todas as linhas com a mesma altura, com ou sem descrição.
        ui.set_min_height(SETTING_ROW_H);
        if desc.is_empty() {
            // Só o título: fica centrado na altura do controle à direita.
            ui.label(RichText::new(title).size(theme::FS_UI));
        } else {
            // A coluna de texto começa no alto da linha; o respiro medido a centra na altura
            // mínima, como o controle à direita.
            let text_w = ui.available_width() - reserve;
            let painter = ui.painter();
            let h = painter.layout_no_wrap(title.to_owned(), FontId::proportional(theme::FS_UI), p.ink).size().y
                + 2.0
                + painter.layout(desc.to_owned(), FontId::proportional(theme::FS_SMALL), p.text3, text_w).size().y;
            ui.vertical(|ui| {
                ui.set_max_width(text_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(((SETTING_ROW_H - h) / 2.0).max(0.0));
                ui.label(RichText::new(title).size(theme::FS_UI));
                ui.add(egui::Label::new(RichText::new(desc).size(theme::FS_SMALL).color(p.text3)).wrap());
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    // Embaixo já entra o espaço entre itens do egui: o resto completa os 4 px de cima.
    ui.add_space((4.0 - ui.spacing().item_spacing.y).max(0.0));
}

/// Linha de escolha dos menus: texto (e descrição) à esquerda, ✓ à direita na escolhida e fundo
/// ao passar o mouse. `lead` é um ícone antes do texto.
fn pick_row(ui: &mut Ui, p: &Palette, lead: Option<(&str, Color32)>, title: &str, desc: &str, selected: bool) -> egui::Response {
    MenuRow { lead, title, desc, selected, ..MenuRow::default() }.show(ui, p)
}

/// Linha de menu: ícone, título, descrição opcional, um dado à direita (ex.: "200k") e o ✓ da
/// escolhida. Alturas fixas (32 ou 48 px) e o mesmo recuo em todos os menus. `hot` é o destaque
/// do teclado; quando vem, ele manda no fundo em vez do mouse.
#[derive(Default)]
struct MenuRow<'a> {
    lead: Option<(&'a str, Color32)>,
    title: &'a str,
    desc: &'a str,
    trailing: &'a str,
    selected: bool,
    hot: Option<bool>,
    /// Recuo extra à esquerda (modelos sob o provedor).
    indent: f32,
    /// Ação que apaga algo: texto em vermelho.
    danger: bool,
    /// O dado à direita é um identificador (ex.: o apelido do modelo): vai em mono.
    mono_trailing: bool,
}

/// Recuo do conteúdo das linhas de menu; o ícone da busca usa a mesma vertical.
const MENU_PAD: f32 = 10.0;

/// Largura de todos os menus de ações (⋯, clique direito, conta, filtros): a mesma em toda parte.
const ACTION_MENU_W: f32 = 260.0;

impl MenuRow<'_> {
    fn show(self, ui: &mut Ui, p: &Palette) -> egui::Response {
        let h = if self.desc.is_empty() { theme::ROW_H } else { theme::ROW_H_DESC };
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, self.selected, self.title));
        ax_clip(ui, &resp);
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let lit = anim(ui, resp.id.with("hover"), self.hot.unwrap_or(resp.hovered()));
        // A linha sob o mouse (ou o teclado) sobe um degrau; a escolhida não ganha fundo, só o ✓.
        let fill = if resp.is_pointer_button_down_on() {
            p.border
        } else {
            (if p.dark { theme::raised_fill(p) } else { p.highlight }).gamma_multiply(lit)
        };
        // Com recuo, o fundo começa no recuo: a linha fica visivelmente dentro do grupo.
        let shape = egui::Rect::from_min_max(egui::pos2(r.left() + self.indent, r.top()), r.max);
        ui.painter().rect_filled(shape, CornerRadius::same(theme::ROW_RADIUS), fill);
        let title_y = if self.desc.is_empty() { r.center().y } else { r.top() + 16.0 };
        let mut x = r.left() + MENU_PAD + self.indent;
        if let Some((glyph, color)) = self.lead {
            paint_icon(ui.painter(), egui::pos2(x + ICON / 2.0, title_y), glyph, ICON, color);
            x += ICON + 9.0;
        }
        let mut right = r.right() - MENU_PAD;
        if self.selected {
            paint_icon(ui.painter(), egui::pos2(right - 7.0, title_y), "✓", 14.0, p.ink);
            right -= 14.0 + 10.0;
        }
        if !self.trailing.is_empty() {
            let font = if self.mono_trailing { FontId::monospace(theme::MONO_SMALL) } else { FontId::proportional(theme::FS_CAPTION) };
            let t = ui.painter().layout_no_wrap(self.trailing.to_owned(), font, p.text3);
            ui.painter().galley(egui::pos2(right - t.size().x, title_y - t.size().y / 2.0), t.clone(), p.text3);
            right -= t.size().x + 10.0;
        }
        let max_w = right - x;
        // Hierarquia por tom: a escolhida e a do mouse em tinta, as outras um passo abaixo.
        let ink = if self.danger {
            p.danger
        } else if self.selected {
            p.ink
        } else {
            p.ink.lerp_to_gamma(p.text2, 0.4 * (1.0 - lit))
        };
        paint_elided(ui.painter(), egui::pos2(x, title_y), self.title, FontId::proportional(theme::FS_UI), ink, max_w);
        if !self.desc.is_empty() {
            paint_elided(ui.painter(), egui::pos2(x, r.top() + 33.0), self.desc, FontId::proportional(theme::FS_SMALL), p.text3, max_w);
        }
        focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
        resp
    }
}

/// Linhas roladas para fora de uma lista continuam no mapa de acessibilidade com o retângulo
/// inteiro, por cima do que está à vista (a busca, outras linhas): leitor de tela e automação
/// acertavam o item errado. Aqui o retângulo vira só a parte visível, e a linha escondida sai
/// do mapa. Vai depois do `widget_info`, que escreve o retângulo inteiro.
fn ax_clip(ui: &Ui, resp: &egui::Response) {
    let Some(shown) = ax_visible(resp.rect, ui.clip_rect()) else {
        ui.ctx().accesskit_node_builder(resp.id, |b| b.set_hidden());
        return;
    };
    if shown != resp.rect {
        ui.ctx().accesskit_node_builder(resp.id, |b| {
            b.set_bounds(egui::accesskit::Rect { x0: shown.min.x.into(), y0: shown.min.y.into(), x1: shown.max.x.into(), y1: shown.max.y.into() });
        });
    }
}

/// A parte de `r` dentro do recorte, ou None quando nada aparece.
fn ax_visible(r: egui::Rect, clip: egui::Rect) -> Option<egui::Rect> {
    let shown = r.intersect(clip);
    shown.is_positive().then_some(shown)
}

/// Navegação por teclado numa lista de menu: ↑/↓ movem o destaque, Enter escolhe. Cada linha
/// navegável pede o seu número com `row`; a contagem do quadro anterior limita o cursor.
#[derive(Default)]
struct ListNav {
    cursor: Option<usize>,
    /// Linhas contadas no quadro anterior e no atual.
    count: usize,
    next: usize,
    /// Enter neste quadro (vale para a linha do cursor).
    activate: bool,
    /// O cursor andou pelo teclado neste quadro: a linha dele rola para a vista.
    moved: bool,
}

impl ListNav {
    /// Começo do quadro, com as teclas já consumidas.
    fn begin(&mut self, up: bool, down: bool, enter: bool) {
        self.count = self.next;
        self.next = 0;
        if self.count == 0 {
            self.cursor = None;
        } else if let Some(c) = self.cursor
            && c >= self.count
        {
            self.cursor = Some(self.count - 1);
        }
        self.moved = false;
        if down && self.count > 0 {
            self.cursor = Some(self.cursor.map_or(0, |c| (c + 1).min(self.count - 1)));
            self.moved = true;
        }
        if up && self.count > 0 {
            self.cursor = Some(self.cursor.map_or(0, |c| c.saturating_sub(1)));
            self.moved = true;
        }
        self.activate = enter && self.cursor.is_some();
    }

    /// Reserva a próxima linha; devolve o número dela e se ela está com o destaque.
    fn row(&mut self) -> (usize, bool) {
        let i = self.next;
        self.next += 1;
        (i, self.cursor == Some(i))
    }

    /// Depois de desenhar a linha `i`: o mouse que se mexe sobre ela leva o cursor junto, e a
    /// linha do cursor rola para a vista quando ele andou pelo teclado. Devolve se ela foi escolhida.
    fn track(&mut self, ui: &Ui, i: usize, resp: &egui::Response) -> bool {
        ax_clip(ui, resp);
        if resp.hovered() && ui.input(|inp| inp.pointer.delta() != Vec2::ZERO) {
            self.cursor = Some(i);
        }
        let hot = self.cursor == Some(i);
        if hot && self.moved {
            resp.scroll_to_me(None);
        }
        resp.clicked() || (hot && self.activate)
    }
}

/// Campo de busca de menu, sem moldura: a lupa na mesma vertical dos ícones das linhas e uma
/// linha fina embaixo separando a busca da lista.
fn menu_search(ui: &mut Ui, p: &Palette, text: &mut String, hint: &str) -> egui::Response {
    let resp = ui.add(
        TextEdit::singleline(text)
            .frame(egui::Frame::NONE.inner_margin(Margin { left: (MENU_PAD + ICON + 9.0) as i8, right: 10, top: 10, bottom: 10 }))
            .desired_width(f32::INFINITY)
            .font(FontId::proportional(theme::FS_UI))
            .hint_text(RichText::new(hint).color(p.text3)),
    );
    paint_icon(ui.painter(), egui::pos2(resp.rect.left() + MENU_PAD + ICON / 2.0, resp.rect.center().y), "⌕", 15.0, p.text3.lerp_to_gamma(p.text2, if resp.has_focus() { 1.0 } else { 0.0 }));
    resp
}

/// Linha fina de lado a lado do menu, sem respiro (o respiro fica por conta de quem chama).
fn menu_rule(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let full = egui::Rect::from_x_y_ranges(r.left() - theme::MENU_MARGIN as f32..=r.right() + theme::MENU_MARGIN as f32, r.y_range());
    ui.painter().rect_filled(full, CornerRadius::ZERO, p.border);
}

/// Esmaecimento em cima e embaixo de uma lista que rola, só do lado em que ainda há conteúdo.
fn scroll_fades<R>(ui: &Ui, out: &egui::scroll_area::ScrollAreaOutput<R>, bg: Color32) {
    scroll_fades_h(ui, out, bg, 18.0);
}

/// Como `scroll_fades`, com a altura do degradê: as áreas grandes (a conversa, as Configurações)
/// pedem um mais longo, para o texto sumir aos poucos em vez de cortar.
fn scroll_fades_h<R>(ui: &Ui, out: &egui::scroll_area::ScrollAreaOutput<R>, bg: Color32, h: f32) {
    let r = out.inner_rect;
    let hidden_below = out.content_size.y - out.state.clamped_offset().y - r.height();
    let top = (out.state.clamped_offset().y / h).clamp(0.0, 1.0);
    let bottom = (hidden_below / h).clamp(0.0, 1.0);
    let painter = ui.painter_at(r);
    if top > 0.0 {
        paint_fade(&painter, egui::Rect::from_min_size(r.min, Vec2::new(r.width(), h)), bg.gamma_multiply(top), true);
    }
    if bottom > 0.0 {
        paint_fade(&painter, egui::Rect::from_min_size(egui::pos2(r.left(), r.bottom() - h), Vec2::new(r.width(), h)), bg.gamma_multiply(bottom), false);
    }
}

/// Retângulo em degradê: `color` de um lado, transparente do outro (`opaque_top` diz qual).
fn paint_fade(painter: &egui::Painter, r: egui::Rect, color: Color32, opaque_top: bool) {
    let (a, b) = if opaque_top { (color, Color32::TRANSPARENT) } else { (Color32::TRANSPARENT, color) };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), a);
    mesh.colored_vertex(r.right_top(), a);
    mesh.colored_vertex(r.right_bottom(), b);
    mesh.colored_vertex(r.left_bottom(), b);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// Esmaecimento nas pontas esquerda e direita de uma faixa horizontal que rola.
pub(super) fn scroll_fades_x<R>(ui: &Ui, out: &egui::scroll_area::ScrollAreaOutput<R>, bg: Color32) {
    const W: f32 = 18.0;
    let r = out.inner_rect;
    let hidden_right = out.content_size.x - out.state.clamped_offset().x - r.width();
    let left = (out.state.clamped_offset().x / W).clamp(0.0, 1.0);
    let right = (hidden_right / W).clamp(0.0, 1.0);
    let painter = ui.painter_at(r);
    if left > 0.0 {
        paint_fade_x(&painter, egui::Rect::from_min_size(r.min, Vec2::new(W, r.height())), bg.gamma_multiply(left), true);
    }
    if right > 0.0 {
        paint_fade_x(&painter, egui::Rect::from_min_size(egui::pos2(r.right() - W, r.top()), Vec2::new(W, r.height())), bg.gamma_multiply(right), false);
    }
}

fn paint_fade_x(painter: &egui::Painter, r: egui::Rect, color: Color32, opaque_left: bool) {
    let (a, b) = if opaque_left { (color, Color32::TRANSPARENT) } else { (Color32::TRANSPARENT, color) };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), a);
    mesh.colored_vertex(r.right_top(), b);
    mesh.colored_vertex(r.right_bottom(), b);
    mesh.colored_vertex(r.left_bottom(), a);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// Pílula discreta na divisória de um painel ao passar o mouse (indica arraste e duplo clique).
fn paint_splitter_pill(ui: &Ui, ctx: &egui::Context, resize_id: Id, p: &Palette) {
    let Some(resp) = ctx.read_response(resize_id) else { return };
    let h = anim(ui, resize_id.with("pill"), resp.hovered() || resp.dragged());
    if h <= 0.0 {
        return;
    }
    let c = resp.rect.center();
    let pill = egui::Rect::from_center_size(c, Vec2::new(3.0, 28.0));
    ui.painter().rect_filled(pill, CornerRadius::same(2), p.text3.lerp_to_gamma(p.ink, h * 0.5).gamma_multiply(h));
}

/// Multiplica a opacidade de um `Shape` já montado (usado na entrada suave da sessão escolhida).
fn fade_shape(shape: &mut egui::Shape, alpha: f32) {
    match shape {
        egui::Shape::Rect(s) => {
            s.fill = s.fill.gamma_multiply(alpha);
            s.stroke.color = s.stroke.color.gamma_multiply(alpha);
        }
        egui::Shape::LineSegment { stroke, .. } => {
            stroke.color = stroke.color.gamma_multiply(alpha);
        }
        _ => {}
    }
}

/// Anel discreto de uso da janela de contexto no cabeçalho.
fn paint_ctx_ring(painter: &egui::Painter, c: egui::Pos2, r: f32, share: f32, color: Color32, track: Color32) {
    painter.circle_stroke(c, r, Stroke::new(1.5, track));
    let n = ((share.clamp(0.0, 1.0) * 16.0).round() as usize).max(if share > 0.0 { 2 } else { 0 });
    if n < 2 {
        return;
    }
    let start = -std::f32::consts::FRAC_PI_2;
    let pts: Vec<egui::Pos2> = (0..=n).map(|k| {
        let a = start + std::f32::consts::TAU * share.clamp(0.0, 1.0) * (k as f32 / n as f32);
        c + Vec2::new(a.cos(), a.sin()) * r
    }).collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.6, color)));
}

/// Realce de `/comando` no início e `@arquivo` no texto do campo de mensagem.
fn composer_layout_job(text: &str, wrap_width: f32, font: &FontId, p: &Palette) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let base = TextFormat { font_id: font.clone(), color: p.ink, ..Default::default() };
    let token = TextFormat { font_id: font.clone(), color: p.ink, background: p.hover.gamma_multiply(1.8), underline: Stroke::new(1.0, p.border_strong), ..Default::default() };
    let mut at = 0usize;
    let bytes = text.as_bytes();
    // Comando "/" no começo do texto (após espaços).
    let lead = text.len() - text.trim_start().len();
    if bytes.get(lead) == Some(&b'/') {
        if lead > 0 {
            job.append(&text[..lead], 0.0, base.clone());
        }
        let end = text[lead..].find(char::is_whitespace).map_or(text.len(), |i| lead + i);
        job.append(&text[lead..end], 0.0, token.clone());
        at = end;
    }
    while at < text.len() {
        let rest = &text[at..];
        let Some(rel) = rest.find('@') else {
            job.append(rest, 0.0, base.clone());
            break;
        };
        let pos = at + rel;
        let boundary = pos == 0 || text[..pos].ends_with(char::is_whitespace);
        let tail = &text[pos + 1..];
        let len = tail.find(char::is_whitespace).unwrap_or(tail.len());
        if boundary && len > 0 {
            if pos > at {
                job.append(&text[at..pos], 0.0, base.clone());
            }
            let end = pos + 1 + len;
            job.append(&text[pos..end], 0.0, token.clone());
            at = end;
        } else {
            job.append(&text[at..pos + 1], 0.0, base.clone());
            at = pos + 1;
        }
    }
    if text.is_empty() {
        job.append("", 0.0, base);
    }
    job
}

/// Argumentos de ferramenta em JSON formatados como pares `chave: valor` legíveis; cai em
/// `code_block` se não for um objeto JSON simples.
fn tool_input_view(ui: &mut Ui, input: &str, p: &Palette) {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(input) else {
        code_block(ui, input, None, p);
        return;
    };
    let rows: Vec<(&str, String)> = map
        .iter()
        .filter_map(|(k, v)| {
            let val = match v {
                serde_json::Value::Null => return None,
                serde_json::Value::String(s) if s.trim().is_empty() => return None,
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(b) => b.to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                other => other.to_string(),
            };
            Some((k.as_str(), val))
        })
        .collect();
    if rows.is_empty() {
        code_block(ui, input, None, p);
        return;
    }
    egui::Frame::new().fill(p.code_bg).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        for (k, v) in rows {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(k).font(FontId::monospace(theme::MONO_SMALL)).color(p.text3));
                ui.add(egui::Label::new(RichText::new(v).font(FontId::monospace(theme::MONO_SMALL)).color(p.ink)).wrap().selectable(true));
            });
        }
    });
}

/// Extensão de arquivo para o realce de sintaxe de `code_tokens`.
fn path_lang(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "rs" => "rs",
        "js" | "mjs" | "cjs" => "js",
        "jsx" => "jsx",
        "ts" | "mts" | "cts" => "ts",
        "tsx" => "tsx",
        "py" => "py",
        "sh" | "bash" | "zsh" => "sh",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sql" => "sql",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" => "cpp",
        "java" => "java",
        "kt" => "kt",
        "swift" => "swift",
        "rb" => "rb",
        _ => "",
    }
}

/// Abas das Configurações: ícone e nome, na ordem da coluna e dos atalhos ⌘1 a ⌘4.
const SETTINGS_TABS: [(SettingsTab, &str, &str); 4] = [
    (SettingsTab::General, "⚌", "Geral"),
    (SettingsTab::Providers, "🌐", "Provedores"),
    (SettingsTab::Projects, "📁", "Projetos"),
    (SettingsTab::About, "ⓘ", "Sobre"),
];
/// Abaixo desta largura (do conteúdo do diálogo) a coluna das abas fica só com os ícones.
const SETTINGS_WIDE: f32 = 760.0;
const SETTINGS_KEYS: [Key; 4] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4];
/// Folga entre os cartões e a barra de rolagem das Configurações.
const SCROLL_GUTTER: f32 = 12.0;
/// Coluna que o cabeçalho de cada página deixa livre para o × de fechar.
const HEADER_CLOSE_W: f32 = theme::ICON_BUTTON + 8.0;
/// Respiro entre os grupos de uma página das Configurações.
const GROUP_GAP: f32 = 24.0;

/// Tecla num quadradinho, alinhada à esquerda da caixa e do tamanho do texto.
/// Formato único dos atalhos: cada símbolo é uma tecla, separada por espaço ("⌘ ⇧ P", "↑ ↓").
fn fmt_keys(keys: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in keys.chars() {
        if "⌘⇧⌥⌃↑↓←→".contains(ch) || ch.is_whitespace() {
            if !word.is_empty() {
                parts.push(std::mem::take(&mut word));
            }
            if !ch.is_whitespace() {
                parts.push(ch.to_string());
            }
        } else {
            word.push(ch);
        }
    }
    if !word.is_empty() {
        parts.push(word);
    }
    parts.join(" ")
}

fn key_cap(painter: &egui::Painter, r: egui::Rect, keys: &str, p: &Palette) {
    let key = tracked(painter, &fmt_keys(keys), FontId::proportional(theme::FS_CAPTION), p.text2, theme::TRACK_SMALL);
    let w = (key.size().x + 12.0).max(r.height());
    let kr = egui::Rect::from_min_size(r.min, Vec2::new(w.min(r.width()), r.height()));
    painter.rect(kr, CornerRadius::same(theme::RADIUS_XS), p.hover, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    painter.galley(kr.center() - key.size() / 2.0, key, p.text2);
}

/// Dica de atalho: a tecla num quadradinho de 18 px e o que ela faz, em texto apagado.
fn key_hint(ui: &mut Ui, keys: &str, what: &str, p: &Palette) {
    let key = tracked(ui.painter(), &fmt_keys(keys), FontId::proportional(theme::FS_CAPTION), p.text2, theme::TRACK_SMALL);
    let word = ui.painter().layout_no_wrap(what.to_owned(), FontId::proportional(theme::FS_CAPTION), p.text3);
    let kw = (key.size().x + 10.0).max(18.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(kw + 6.0 + word.size().x, 18.0), Sense::hover());
    let kr = egui::Rect::from_min_size(r.min, Vec2::new(kw, 18.0));
    ui.painter().rect(kr, CornerRadius::same(theme::RADIUS_XS), p.hover, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    ui.painter().galley(kr.center() - key.size() / 2.0, key, p.text2);
    ui.painter().galley(egui::pos2(kr.right() + 6.0, r.center().y - word.size().y / 2.0), word, p.text3);
}

/// Link com ícone do rodapé dos menus: clareia ao passar o mouse.
fn icon_link(ui: &mut Ui, glyph: &str, text: &str, p: &Palette) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
    let size = Vec2::new(ICON + 6.0 + galley.size().x + 12.0, 24.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    ui.painter().rect_filled(pressed(ui, &resp, r), CornerRadius::same(theme::RADIUS_S), p.hover.gamma_multiply(h));
    let c = p.text3.lerp_to_gamma(p.ink, h);
    let at = egui::pos2(r.left() + 6.0 + ICON / 2.0 - 1.0, r.center().y);
    match copy_check(ui, &resp, glyph) {
        Some(t) => paint_check(ui.painter(), at, 13.0, t, p.success),
        None => paint_icon(ui.painter(), at, glyph, 13.0, c),
    }
    ui.painter().galley(egui::pos2(r.left() + 6.0 + ICON + 4.0, r.center().y - galley.size().y / 2.0), galley, c);
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// Campo de mensagem: id do texto (o ⇧Tab é interceptado antes do egui quando ele tem o foco).
/// O branch do git no começo de `room` (o ícone e o nome, cortado se precisar); some quando não
/// cabe nem um pedaço legível.
fn branch_tag(ui: &mut Ui, p: &Palette, room: egui::Rect, name: &str) {
    if room.width() < 64.0 {
        return;
    }
    // Ícone discreto e nome do branch no meio cortável, liberando largura útil no compositor.
    let at = egui::pos2(room.left() + 6.0, room.center().y);
    paint_icon(ui.painter(), egui::pos2(at.x + 6.0, at.y), "repo", 13.0, p.text3);
    let font = FontId::monospace(theme::MONO_SMALL);
    let max_w = (room.right() - (at.x + 17.0) - 10.0).max(24.0);
    let shown = fit_middle(ui.painter(), name, &font, max_w);
    let r = paint_elided(ui.painter(), egui::pos2(at.x + 17.0, at.y), &shown, font, p.text2, max_w);
    let resp = ui.interact(egui::Rect::from_min_max(egui::pos2(at.x, r.top()), r.max), Id::unique("branch-do-projeto"), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Branch do git: {name}")));
    resp.on_hover_text(format!("Branch do git nesta pasta: {name}"));
}

/// `/compact [instruções]`: o Slim resume a conversa para liberar contexto (como no terminal).
const COMPACT_COMMAND: &str = "/compact";

/// Comandos do campo de mensagem que o app entende: (comando, o que faz).
const SLASH_COMMANDS: &[(&str, &str)] = &[
    (SWARM_COMMAND, "Monta uma equipe de agentes Slim para a tarefa; esta sessão vira o coordenador"),
    (COMPACT_COMMAND, "Resume a conversa para liberar contexto; o que vier depois orienta o resumo"),
    ("/mode", "Troca o modo do projeto: auto, read-only, plan ou code (o mesmo do ⇧ Tab)"),
];

/// As instruções de um `/compact` (vazias: o resumo padrão). None quando o texto não é esse comando.
fn compact_args(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(COMPACT_COMMAND)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// `!& comando` (true: em segundo plano) ou `!comando`, como no terminal; `!!…` continua texto
/// para o agente. O comando vem sem os espaços das pontas (vazio: falta o comando).
fn bang_command(text: &str) -> Option<(bool, &str)> {
    let body = text.strip_prefix('!')?;
    if let Some(background) = body.strip_prefix('&') {
        return Some((true, background.trim()));
    }
    (!body.starts_with('!')).then(|| (false, body.trim()))
}

/// Níveis de esforço que o próprio Slim conhece para um modelo fora do catálogo carregado (os
/// mesmos que ele confere ao abrir e ao trocar de modelo). `None`: o Slim não restringe (o
/// modelo foi digitado; a escolha é da pessoa). Vazio: o modelo não tem esse ajuste.
fn known_effort_levels(kind: slim_core::provider::ProviderKind, id: &str) -> Option<&'static [&'static str]> {
    use slim_core::provider::{ProviderKind as K, claude_reasoning_levels, gateway_reasoning_levels, open_code_model, zen_model};
    match kind {
        K::Anthropic => Some(claude_reasoning_levels(id)),
        K::OpenCodeGo => open_code_model(id).map(|m| m.reasoning_levels),
        K::OpenCodeZen => zen_model(id).map(|m| m.reasoning_levels),
        // Nos gateways, lista vazia é "aceita qualquer um".
        K::ClinePass | K::CommandCode | K::OpenDesign | K::Xai => Some(gateway_reasoning_levels(kind, id)).filter(|l| !l.is_empty()),
        _ => None,
    }
}

/// O esforço que fica ao trocar de modelo: o mesmo, se o novo modelo o aceita e ele não está
/// acima do padrão do modelo; senão vazio (o padrão). Evita herdar "Alto" de um GPT para um
/// Opus 5.5, cujo padrão é Médio.
fn effort_for_new_model(effort: &str, levels: &[&str], default: Option<&str>) -> String {
    let effort = effort.trim();
    if effort.is_empty() {
        return String::new();
    }
    let Some(index) = levels.iter().position(|level| *level == effort) else {
        return String::new();
    };
    if let Some(default) = default.and_then(|default| levels.iter().position(|level| *level == default)) {
        if index > default {
            return String::new();
        }
    }
    effort.to_string()
}

/// O aviso de que o esforço voltou ao padrão ao trocar de modelo.
fn effort_reset_note(default: Option<&str>) -> String {
    match default {
        Some(default) => format!("Esforço voltou ao padrão do modelo ({}).", AgentKind::effort_label(default)),
        None => "Esforço voltou ao padrão do modelo.".to_string(),
    }
}

/// Um texto que é comando (`/…` do app, do Slim ou uma skill; `!…` do shell): na fila ele é um
/// item próprio, porque o comando leva o texto inteiro (um "!ls" junto de uma mensagem rodaria a
/// mensagem no shell).
fn is_command(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('/') || bang_command(t).is_some()
}

/// Mais um texto no fim da fila: junta com o último se os dois forem texto comum.
fn queue_push(q: &mut Vec<String>, text: String) {
    match q.last_mut() {
        Some(last) if !is_command(last) && !is_command(&text) => {
            last.push_str("\n\n");
            last.push_str(&text);
        }
        _ => q.push(text),
    }
}

/// Comandos em segundo plano que terminaram mostrados na linha dos comandos, acima do campo (o
/// `/jobs` lista todos os que o motor guarda).
const JOBS_DONE_SHOWN: usize = 3;

/// O `/jobs`: os comandos em segundo plano que rodam e os que terminaram (do mais recente).
fn jobs_list(running: &[crate::slim::JobView], done: &[crate::slim::JobView]) -> String {
    if running.is_empty() && done.is_empty() {
        return "Nenhum comando em segundo plano nesta conversa.".to_string();
    }
    let line = |j: &crate::slim::JobView| {
        let mut l = format!("• {} · {} · {}", j.id, j.command.lines().next().unwrap_or(""), fmt_secs(j.elapsed_s));
        if let Some(outcome) = &j.outcome {
            l.push_str(&format!(" · {outcome}"));
        }
        l
    };
    let mut out = Vec::new();
    if running.is_empty() {
        out.push("Nenhum comando em segundo plano rodando nesta conversa.".to_string());
    } else {
        out.extend(running.iter().map(line));
    }
    if !done.is_empty() {
        out.push("Terminados:".to_string());
        out.extend(done.iter().map(line));
    }
    let hint = if running.is_empty() { "A saída dos últimos que terminaram fica na linha dos comandos, acima do campo." } else { "Ver a saída, interromper e parar ficam na linha dos comandos, acima do campo (com a saída dos últimos que terminaram)." };
    out.push(hint.to_string());
    out.join("\n")
}

/// Aviso de quem manda, com o agente trabalhando, uma mensagem com imagem ou `@arquivo`.
const ATTACHMENT_WAITS: &str = "Mensagem com anexo vai quando o agente terminar: o Slim só anexa arquivos e imagens no começo de uma resposta.";

/// "N comandos em segundo plano param." (fechar o app, excluir a conversa ou o projeto).
fn jobs_stop_text(n: usize) -> String {
    if n == 1 { "O comando em segundo plano que está rodando vai parar.".to_string() } else { format!("Os {n} comandos em segundo plano que estão rodando vão parar.") }
}

/// O modo de `/mode NOME`, com os nomes do terminal ("auto" é o Acesso total).
fn mode_arg(name: &str) -> Option<Autonomy> {
    match name.to_ascii_lowercase().as_str() {
        "auto" => Some(Autonomy::Full),
        "read-only" | "readonly" => Some(Autonomy::ReadOnly),
        "plan" => Some(Autonomy::Plan),
        "code" => Some(Autonomy::Code),
        _ => None,
    }
}

/// O nome de um comando do próprio Slim no começo do texto ("/mcp trust" → "mcp"). `/compact`
/// tem caminho próprio; skills e o `/swarm` do desktop não são comandos do Slim.
fn native_slash(text: &str) -> Option<&str> {
    let name = text.split_whitespace().next()?.strip_prefix('/')?;
    (name != "compact" && slim_tui::reducer::is_native_slash_command(name)).then_some(name)
}

/// Arquivos que o "@" lista de cada vez, quantos o índice guarda e por quanto tempo ele vale.
const MENTION_ROWS: usize = 8;
const FILES_INDEX_MAX: usize = 20_000;
const FILES_INDEX_TTL: Duration = Duration::from_secs(30);

/// O que o menu do campo mostra.
enum ComposerMenu {
    /// (comando, o que faz): os do app e as skills do projeto.
    Slash(Vec<(String, String)>),
    /// `range` é o "@busca" no texto (em bytes); `loading` enquanto os arquivos não chegam.
    Mention { range: std::ops::Range<usize>, query: String, hits: Vec<String>, loading: bool },
}

impl ComposerMenu {
    fn rows(&self) -> usize {
        match self {
            ComposerMenu::Slash(c) => c.len(),
            ComposerMenu::Mention { hits, .. } => hits.len(),
        }
    }

    /// Muda quando a lista muda: o destaque volta para a primeira linha.
    fn key(&self) -> String {
        match self {
            ComposerMenu::Slash(c) => format!("/{}", c.len()),
            ComposerMenu::Mention { query, hits, .. } => format!("@{query}\0{}", hits.len()),
        }
    }
}

enum MenuPick {
    Command(String),
    File(String),
}

/// Título e detalhe de um erro na conversa. O erro cru do provedor ("provider error: …") ganha
/// um título em português e o texto dele vira o detalhe; os outros usam a primeira linha como
/// título e o resto como detalhe.
fn error_parts(text: &str) -> (String, String) {
    const PROVIDER: &str = "provider error:";
    let text = text.trim();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    if first.get(..PROVIDER.len()).is_some_and(|s| s.eq_ignore_ascii_case(PROVIDER)) {
        let detail: Vec<&str> = [first[PROVIDER.len()..].trim(), rest.trim()].into_iter().filter(|s| !s.is_empty()).collect();
        return ("O provedor devolveu um erro".into(), detail.join("\n"));
    }
    (first.trim().to_string(), rest.trim().to_string())
}

/// Põe o foco no campo de mensagem com o cursor no fim de `text` (o que acabou de ir para ele).
fn focus_composer_at_end(ctx: &egui::Context, text: &str) {
    let mut st = egui::text_edit::TextEditState::load(ctx, composer_id()).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
    st.store(ctx, composer_id());
    ctx.memory_mut(|m| m.request_focus(composer_id()));
}

/// Coluna do ícone dos avisos da conversa e o vão até o título: o corpo começa onde o título começa.
const NOTICE_ICON: f32 = 18.0;
const NOTICE_GAP: f32 = 8.0;

/// Moldura comum aos avisos da conversa (erro, pedido do agente, pausa, recuperação, agente
/// parado, contexto): neutra, sem fundo colorido; só o ícone do erro leva cor.
fn notice_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new().fill(p.surface).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::CARD_RADIUS)).inner_margin(Margin::symmetric(14, 12))
}

/// Um aviso na largura da conversa: `notice_head` e, se houver, `notice_body` vão dentro.
fn notice_card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    notice_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(NOTICE_GAP, 4.0);
        add(ui)
    })
}

/// Cabeçalho de um aviso: o ícone, o título (quebra se precisar) e, na ponta direita, um dado
/// curto (ex.: há quanto tempo).
fn notice_head(ui: &mut Ui, p: &Palette, icon: &str, tint: Color32, title: &str, right: Option<&str>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = NOTICE_GAP;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(NOTICE_ICON), Sense::hover());
        paint_icon(ui.painter(), r.center(), icon, 15.0, tint);
        let right_g = right.map(|a| ui.painter().layout_no_wrap(a.to_owned(), FontId::proportional(theme::FS_CAPTION), p.text3));
        let right_w = right_g.as_ref().map_or(0.0, |g| g.size().x + 12.0);
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width() - right_w);
            ui.add(egui::Label::new(RichText::new(title).font(theme::medium(theme::FS_UI)).color(p.ink)).wrap().selectable(true));
        });
        if let Some(g) = right_g {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x, NOTICE_ICON), Sense::hover());
                ui.painter().galley(egui::pos2(r.left(), r.center().y - g.size().y / 2.0), g, p.text3);
            });
        }
    });
}

/// Corpo de um aviso, recuado até a vertical do título.
fn notice_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|ui| {
        // `add_space` não soma o vão entre peças: o corpo começa onde o título começa.
        ui.add_space(NOTICE_ICON + NOTICE_GAP);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui)
        })
        .inner
    })
    .inner
}

/// Texto de apoio de um aviso (o motivo, o que cada botão faz).
fn notice_detail(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(theme::FS_SMALL).color(p.text2)).wrap().selectable(true));
}

/// Opção de uma pergunta do agente: uma linha na largura do cartão, com o título e, embaixo, a
/// descrição inteira (quebra em vez de cortar ou de ficar escondida numa dica).
fn option_row(ui: &mut Ui, p: &Palette, title: &str, desc: &str) -> egui::Response {
    const PAD: Vec2 = Vec2::new(12.0, 8.0);
    let w = ui.available_width();
    let inner = (w - PAD.x * 2.0).max(40.0);
    let t = ui.painter().layout(title.to_owned(), FontId::proportional(theme::FS_UI), p.ink, inner);
    let d = (!desc.is_empty()).then(|| ui.painter().layout(desc.to_owned(), FontId::proportional(theme::FS_SMALL), p.text3, inner));
    let content = t.size().y + d.as_ref().map_or(0.0, |d| 2.0 + d.size().y);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, (content + PAD.y * 2.0).max(theme::ROW_H)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if desc.is_empty() { title.to_owned() } else { format!("{title}. {desc}") }));
    if ui.is_rect_visible(r) {
        let lit = anim(ui, resp.id.with("hover"), resp.hovered());
        let fill = if resp.is_pointer_button_down_on() {
            p.border
        } else {
            (if p.dark { theme::raised_fill(p) } else { p.highlight }).gamma_multiply(lit)
        };
        ui.painter().rect(r, CornerRadius::same(theme::ROW_RADIUS), fill, Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, lit)), egui::StrokeKind::Inside);
        let top = r.top() + (r.height() - content) / 2.0;
        let x = r.left() + PAD.x;
        let th = t.size().y;
        ui.painter().galley(egui::pos2(x, top), t, p.ink);
        if let Some(d) = d {
            ui.painter().galley(egui::pos2(x, top + th + 2.0), d, p.text3);
        }
    }
    focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    resp
}

/// O comando sendo digitado: o texto começa com "/" e ainda não tem espaço.
fn slash_query(text: &str) -> Option<&str> {
    let q = text.strip_prefix('/')?;
    (!q.contains(char::is_whitespace)).then_some(q)
}

/// A palavra que termina no cursor (em letras), quando ela começa com "@": o começo dela em bytes
/// e o que vem depois do "@". O cursor tem que estar no fim da palavra, e um "@" no meio dela
/// (um e-mail) não conta.
fn mention_at(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let end = text.char_indices().nth(cursor).map_or(text.len(), |(b, _)| b);
    if text[end..].chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let before = &text[..end];
    let start = before.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(b, c)| b + c.len_utf8());
    let q = before[start..].strip_prefix('@')?;
    (!q.contains('@')).then_some((start, q))
}

pub(crate) fn composer_id() -> Id {
    Id::unique("composer")
}

/// Largura reservada aos controles da pílula de uma linha (anexar, modo, modelo, enviar).
const COMPOSER_CONTROLS_W: f32 = 360.0;
/// Do fim do ícone "+" até o texto: o texto e os anexos começam 16 px depois da borda.
const TEXT_INSET: f32 = 9.0;
/// O campo cresce com o texto até umas 8 linhas; depois rola.
const COMPOSER_MAX_H: f32 = 160.0;
/// Altura máxima da lista de modelos.
const MODEL_LIST_H: f32 = 320.0;

/// Botão de ícone da barra do campo de mensagem, na altura dos chips.
fn control_button(ui: &mut Ui, glyph: &str, tip: &str, p: &Palette) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let bg = if resp.is_pointer_button_down_on() { p.border } else { p.hover.gamma_multiply(h) };
    if bg.a() > 0 {
        ui.painter().rect_filled(r, CornerRadius::same(theme::BUTTON_RADIUS), bg);
    }
    // Mesmo tamanho dos outros ícones da barra; o traço fino do Lucide já basta.
    paint_icon(ui.painter(), r.center(), glyph, 16.0, p.text3.lerp_to_gamma(p.ink, h));
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Pílula de um anexo: ícone, nome do arquivo e o "×" que tira o anexo. Devolve a resposta do "×".
/// Pasta das imagens coladas no campo (fora do projeto, para não sujar o repositório).
fn pasted_dir() -> PathBuf {
    std::env::temp_dir().join("slim-desktop-anexos")
}

/// Grava a imagem colada como PNG e devolve o caminho.
fn save_pasted_image(img: &egui::ColorImage) -> Result<PathBuf, String> {
    if img.size[0] == 0 || img.size[1] == 0 {
        return Err("a imagem está vazia".into());
    }
    let path = pasted_dir().join(format!("imagem-colada-{}.png", store::now_ms()));
    crate::save_png(&path, img)?;
    Ok(path)
}

/// Lado maior da miniatura dos anexos de imagem, em pixels da imagem.
const THUMB_PX: usize = 96;
/// Imagens maiores que isto não ganham miniatura (ler tudo travaria a tela).
const THUMB_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Lê um PNG, reduzindo opcionalmente ao maior lado `max_side` (amostra simples, sem suavizar).
fn decode_png(path: &Path, max_side: Option<usize>) -> Option<egui::ColorImage> {
    if std::fs::metadata(path).ok()?.len() > THUMB_MAX_BYTES {
        return None;
    }
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = info.color_type.samples();
    if w == 0 || h == 0 || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let step = max_side.map_or(1, |m| w.max(h).div_ceil(m).max(1));
    let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
    let mut pixels = Vec::with_capacity(tw * th);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * channels;
            let px = &buf[i..i + channels];
            pixels.push(match channels {
                1 => Color32::from_gray(px[0]),
                2 => Color32::from_rgba_unmultiplied(px[0], px[0], px[0], px[1]),
                3 => Color32::from_rgb(px[0], px[1], px[2]),
                _ => Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]),
            });
        }
    }
    Some(egui::ColorImage { size: [tw, th], source_size: Vec2::new(tw as f32, th as f32), pixels })
}

fn png_thumbnail(path: &Path) -> Option<egui::ColorImage> {
    decode_png(path, Some(THUMB_PX))
}

fn png_full(path: &Path) -> Option<egui::ColorImage> {
    decode_png(path, Some(1600))
}

/// Miniatura de um anexo PNG, lida uma vez e guardada.
fn attachment_thumb(ui: &Ui, path: &str, thumbs: &mut HashMap<String, Option<egui::TextureHandle>>) -> Option<egui::TextureHandle> {
    if !path.to_lowercase().ends_with(".png") {
        return None;
    }
    thumbs
        .entry(path.to_string())
        .or_insert_with(|| png_thumbnail(Path::new(path)).map(|img| ui.ctx().load_texture(format!("anexo:{path}"), img, egui::TextureOptions::LINEAR)))
        .clone()
}

fn attachment_pill(ui: &mut Ui, p: &Palette, path: &str, thumbs: &mut HashMap<String, Option<egui::TextureHandle>>) -> egui::Response {
    const H: f32 = 28.0;
    const X: f32 = 18.0;
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
    let galley = ui.painter().layout_no_wrap(elide_chars(&name, 32), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
    let w = 8.0 + 14.0 + 6.0 + galley.size().x + 4.0 + X + 5.0;
    let (r, body) = ui.allocate_exact_size(Vec2::new(w, H), Sense::hover());
    ui.painter().rect(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(1.4), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    // Imagem: a miniatura no lugar do ícone de arquivo.
    let icon = egui::Rect::from_center_size(egui::pos2(r.left() + 8.0 + 7.0, r.center().y), Vec2::splat(18.0));
    match attachment_thumb(ui, path, thumbs) {
        Some(tex) => {
            let fit = tex.size_vec2() * (icon.width() / tex.size_vec2().max_elem());
            let at = egui::Rect::from_center_size(icon.center(), fit);
            egui::Image::new((tex.id(), fit)).corner_radius(CornerRadius::same(3)).paint_at(ui, at);
        }
        None => paint_icon(ui.painter(), icon.center(), "📄", 13.5, p.text2),
    }
    ui.painter().galley(egui::pos2(r.left() + 8.0 + 14.0 + 6.0, r.center().y - galley.size().y / 2.0), galley, p.ink);
    let xr = egui::Rect::from_center_size(egui::pos2(r.right() - 5.0 - X / 2.0, r.center().y), Vec2::splat(X));
    let x = ui.interact(xr, body.id.with("tirar"), Sense::click());
    x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Tirar {name}")));
    let h = anim(ui, x.id.with("hover"), x.hovered());
    ui.painter().rect_filled(xr, CornerRadius::same(theme::RADIUS_S), p.hover.gamma_multiply(1.6 * h));
    paint_icon(ui.painter(), xr.center(), "✕", 12.0, p.text3.lerp_to_gamma(p.ink, h));
    focus_ring(ui, &x, xr, theme::RADIUS_S, p);
    body.on_hover_text(path);
    x.on_hover_text("Tirar o anexo")
}

/// Linha de menu que participa da navegação por teclado. Devolve se foi escolhida (clique ou
/// Enter com o destaque nela) e a resposta, para dicas.
fn nav_row(ui: &mut Ui, p: &Palette, nav: &mut ListNav, row: MenuRow) -> (bool, egui::Response) {
    let (i, hot) = nav.row();
    let resp = MenuRow { hot: Some(hot), ..row }.show(ui, p);
    (nav.track(ui, i, &resp), resp)
}

/// Rodapé dos menus do campo: uma faixa de 30 px com o recuo das linhas.
fn menu_footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.add_space(MENU_PAD - 2.0);
        add(ui);
    });
}

/// Tecla de atalho num quadradinho.
fn kbd(ui: &mut Ui, key: &str, p: &Palette) {
    egui::Frame::new()
        .fill(p.highlight)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_S))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(key).size(theme::FS_SMALL).color(p.text2));
        });
}


/// Ícone e verbo de cada ferramenta dos agentes.
fn tool_icon(name: &str) -> (&'static str, String) {
    let n = name.to_lowercase();
    let (g, v) = match n.as_str() {
        "read" | "notebookread" => ("📄", "Leu"),
        "edit" | "multiedit" | "write" | "notebookedit" | "apply_patch" | "patch" | "edição" => ("✏", "Editou"),
        "bash" | "shell" | "exec" | "command" => (">_", "Rodou"),
        // A saída de um comando em segundo plano (o Slim chama de `shell_job`).
        "shell_job" | "bashoutput" | "bash_output" | "job_output" => (">_", "Leu a saída"),
        "grep" | "glob" | "ls" | "list" | "find" | "search" => ("⌕", "Buscou"),
        "webfetch" | "websearch" | "fetch" | "web_search" => ("🌐", "Web"),
        "task" | "agent" => ("◇", "Subagente"),
        // O programa do modo Code: as chamadas que ele faz vêm logo abaixo, cada uma com o verbo dela.
        "codemode" => ("code", "Executou programa"),
        "code_intel" => ("⌕", "Analisou"),
        // Uma ferramenta MCP chamada de dentro de um programa (o alvo é "servidor.tool").
        "mcp" => ("plug", "Chamou"),
        "todowrite" | "todoread" | "update_plan" | "write_todos" | "todo_write" => ("☑", "Tarefas"),
        _ => ("•", ""),
    };
    let verb = if v.is_empty() { name.to_string() } else { v.to_string() };
    (g, verb)
}


/// O verbo de um passo ainda em andamento ("Leu" → "Lendo").
fn running_verb(done: &str) -> &str {
    match done {
        "Leu" => "Lendo",
        "Leu a saída" => "Lendo a saída",
        "Editou" => "Editando",
        "Rodou" => "Rodando",
        "Buscou" => "Buscando",
        "Web" => "Na web",
        "Executou programa" => "Executando programa",
        "Analisou" => "Analisando",
        "Chamou" => "Chamando",
        other => other,
    }
}

/// Alvo curto de um passo para frases de andamento: o nome do arquivo (sem a pasta) ou o
/// começo do comando.
fn short_target(input: &str) -> String {
    let sum = tool_summary(input);
    let sum = sum.trim();
    let looks_like_path = sum.contains('/') && !sum.contains(' ');
    let short = if looks_like_path { sum.rsplit('/').find(|p| !p.is_empty()).unwrap_or(sum) } else { sum };
    elide_chars(short, 40)
}

/// O que o agente está fazendo agora, para a sidebar e o cabeçalho dos passos: o passo em
/// andamento ("Editando app.rs"), "Pensando" ou "Escrevendo a resposta". Olha só o turno atual.
fn activity_label(msgs: &[Msg]) -> Option<String> {
    match msgs.last()? {
        Msg::Tool { name, input, output: None, .. } => {
            let (_, verb) = tool_icon(name);
            let target = short_target(input);
            Some(if target.is_empty() { running_verb(&verb).to_string() } else { format!("{} {target}", running_verb(&verb)) })
        }
        Msg::Thinking { .. } => Some("Pensando".to_string()),
        Msg::Assistant { .. } => Some("Escrevendo a resposta".to_string()),
        _ => None,
    }
}

/// Texto da linha de fim do turno. Com passos, o tempo e a contagem já estão no cabeçalho do
/// bloco ("Trabalhou por 48 s, 3 passos"): aqui sobra "Concluído" e o custo, se houver.
fn done_label(text: &str, has_steps: bool) -> String {
    let Some(rest) = text.strip_prefix("Concluído: ") else { return text.to_string() };
    if !has_steps {
        return text.to_string();
    }
    let cost: Vec<&str> = rest.split(", ").filter(|part| part.starts_with("US$")).collect();
    if cost.is_empty() { "Concluído".to_string() } else { format!("Concluído: {}", cost.join(", ")) }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

fn is_edit_tool(name: &str) -> bool {
    matches!(tool_icon(name).1.as_str(), "Editou")
}

/// Pedido do agente na tela, esperando a pessoa.
struct PendingAsk {
    id: String,
    kind: AskKind,
    text: String,
    options: Vec<String>,
    /// Resposta escrita (perguntas e informações).
    draft: String,
}

/// Mensagens mandadas até as dicas de teclado da tela inicial saírem.
const HINTS_UNTIL: u32 = 5;

/// Intervalo entre salvamentos com mudanças pendentes; maior com um agente escrevendo.
const SAVE_EVERY: Duration = Duration::from_millis(1500);
const SAVE_EVERY_RUNNING: Duration = Duration::from_secs(5);
/// Depois de uma gravação que falhou, quanto esperar para tentar de novo.
const SAVE_RETRY: Duration = Duration::from_secs(30);

/// Quantos resultados ficam guardados no terminal do painel.
const MAX_TERM_LOG: usize = 100;

fn push_term_log(log: &mut Vec<TermEntry>, entry: TermEntry) {
    if log.len() >= MAX_TERM_LOG {
        log.drain(..=log.len() - MAX_TERM_LOG);
    }
    log.push(entry);
}

fn text_sig(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

#[derive(Clone, Default)]
struct WrapRows {
    key: (usize, u64, i32),
    offsets: Vec<f32>,
}

impl WrapRows {
    fn prepare(&mut self, n: usize, sig: u64, text_w: f32, digit: f32, line_chars: impl Fn(usize) -> usize) {
        let key = (n, sig, (text_w * 2.0) as i32);
        if self.key == key && self.offsets.len() == n + 1 {
            return;
        }
        self.key = key;
        self.offsets.clear();
        self.offsets.reserve(n + 1);
        let cols = (text_w / digit.max(1.0)).floor().max(1.0) as usize;
        let mut acc = 0.0f32;
        for i in 0..n {
            self.offsets.push(acc);
            let wraps = line_chars(i).max(1).div_ceil(cols);
            acc += (wraps as f32 * CODE_ROW_H).max(CODE_ROW_H);
        }
        self.offsets.push(acc);
    }

    fn range(&self, n: usize, vp: egui::Rect) -> std::ops::Range<usize> {
        let start = self.offsets[1..].partition_point(|&bottom| bottom < vp.min.y).min(n);
        let end = self.offsets[..n].partition_point(|&top| top <= vp.max.y).min(n);
        start..end.max(start)
    }

    fn apply_fixes(&mut self, fixes: &[(usize, f32)]) {
        if fixes.is_empty() {
            return;
        }
        let n = self.offsets.len().saturating_sub(1);
        let mut shift = 0.0f32;
        let mut fi = 0;
        let mut prev_old = self.offsets[0];
        for idx in 0..n {
            let cur_old = self.offsets[idx + 1];
            let old_h = cur_old - prev_old;
            prev_old = cur_old;
            if fi < fixes.len() && fixes[fi].0 == idx {
                shift += fixes[fi].1 - old_h;
                fi += 1;
            }
            self.offsets[idx + 1] += shift;
        }
    }
}

enum SaveTask {
    #[cfg_attr(not(test), allow(dead_code))]
    Bytes(Vec<u8>),
    Store(Box<Store>),
}

/// Grava o estado em outra thread. Se chegarem vários salvamentos enquanto um grava, só o
/// mais novo é escrito.
struct Saver {
    tx: Option<std::sync::mpsc::Sender<SaveTask>>,
    errors: std::sync::mpsc::Receiver<String>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Saver {
    fn start(path: PathBuf) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<SaveTask>();
        let (err_tx, errors) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("slim-desktop-salvar".into())
            .spawn(move || {
                while let Ok(mut task) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        task = newer;
                    }
                    let res = match task {
                        SaveTask::Bytes(bytes) => store::write_atomic(&path, &bytes),
                        SaveTask::Store(snapshot) => serde_json::to_vec(&*snapshot)
                            .map_err(std::io::Error::other)
                            .and_then(|bytes| store::write_atomic(&path, &bytes)),
                    };
                    if let Err(e) = res {
                        let _ = err_tx.send(e.to_string());
                        crate::agent::wake();
                    }
                }
            })
            .ok();
        Saver { tx: Some(tx), errors, thread }
    }

    /// Entrega bytes já serializados para gravar (usado nos testes); devolve-os se não há quem grave.
    #[cfg_attr(not(test), allow(dead_code))]
    fn write(&self, bytes: Vec<u8>) -> Result<(), Vec<u8>> {
        match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(SaveTask::Bytes(bytes)).map_err(|e| match e.0 {
                SaveTask::Bytes(b) => b,
                SaveTask::Store(_) => unreachable!(),
            }),
            _ => Err(bytes),
        }
    }

    /// Entrega o estado para serializar e gravar em segundo plano; devolve-o se não há quem grave.
    fn write_store(&self, snapshot: Store) -> Result<(), Box<Store>> {
        let boxed = Box::new(snapshot);
        match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(SaveTask::Store(boxed)).map_err(|e| match e.0 {
                SaveTask::Store(s) => s,
                SaveTask::Bytes(_) => unreachable!(),
            }),
            _ => Err(boxed),
        }
    }

    fn failed(&self) -> Option<String> {
        self.errors.try_iter().last()
    }

    /// Termina o que estiver na fila e devolve o último erro, se houve.
    fn finish(mut self) -> Option<Result<(), String>> {
        drop(self.tx.take());
        let thread = self.thread.take()?;
        let _ = thread.join();
        Some(self.errors.try_iter().last().map_or(Ok(()), Err))
    }
}

/// Quantos passos guardar lidos antes de recomeçar a lista (cada um é pequeno).
const TOOL_FACTS_MAX: usize = 50_000;

/// O que a tela usa da entrada de um passo.
struct ToolFacts {
    /// Tamanho do nome e da entrada: confere que o índice ainda é o mesmo passo.
    key: (usize, usize),
    summary: String,
    files: Vec<String>,
    stats: Option<(usize, usize)>,
    todos: Option<Vec<(String, TodoState)>>,
}

impl ToolFacts {
    fn read(name: &str, input: &str) -> Self {
        ToolFacts { key: (name.len(), input.len()), summary: tool_summary(input), files: edited_files(name, input), stats: edit_stats(name, input), todos: todo_items(name, input) }
    }
}

/// Linhas acrescentadas e tiradas por um passo de edição, quando a entrada diz: Edit (antes e
/// depois), MultiEdit, Write (o arquivo todo) e patches (linhas com + e −).
fn edit_stats(name: &str, input: &str) -> Option<(usize, usize)> {
    if !is_edit_tool(name) {
        return None;
    }
    let lines = |s: &str| if s.is_empty() { 0 } else { s.lines().count() };
    let patch = |t: &str| {
        let add = t.lines().filter(|l| l.starts_with('+') && !l.starts_with("+++")).count();
        let del = t.lines().filter(|l| l.starts_with('-') && !l.starts_with("---")).count();
        (add > 0 || del > 0).then_some((add, del))
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(input) else { return patch(input) };
    // O Slim informa as contas da edição (mesmo quando o diff mostrado foi cortado).
    let count = |k: &str| v.get(k).and_then(|x| x.as_u64()).and_then(|n| usize::try_from(n).ok());
    if let (Some(added), Some(removed)) = (count("added"), count("removed")) {
        return Some((added, removed));
    }
    let text = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    if let (Some(old), Some(new)) = (text(&v, "old_string"), text(&v, "new_string")) {
        return Some((lines(&new), lines(&old)));
    }
    if let Some(edits) = v.get("edits").and_then(|e| e.as_array()) {
        return Some(edits.iter().fold((0, 0), |(a, d), e| (a + lines(&text(e, "new_string").unwrap_or_default()), d + lines(&text(e, "old_string").unwrap_or_default()))));
    }
    if let Some(content) = text(&v, "content") {
        return Some((lines(&content), 0));
    }
    ["patch", "input"].iter().find_map(|k| text(&v, k)).and_then(|t| patch(&t))
}

/// Arquivos mexidos por um passo de edição (o caminho como o agente escreveu).
fn edited_files(name: &str, input: &str) -> Vec<String> {
    if !is_edit_tool(name) {
        return Vec::new();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
        if let Some(p) = ["file_path", "path", "notebook_path"].iter().find_map(|k| v.get(*k).and_then(|x| x.as_str())) {
            return vec![p.to_string()];
        }
        let patch = ["patch", "input"].iter().find_map(|k| v.get(*k).and_then(|x| x.as_str())).unwrap_or("");
        return patch_files(patch);
    }
    // Codex manda "update caminho" por linha; patches crus, "*** Update File: caminho".
    let files = patch_files(input);
    if !files.is_empty() {
        return files;
    }
    input.lines().filter_map(|l| l.split_once(' ').map(|(_, path)| path.trim().to_string())).filter(|p| !p.is_empty()).collect()
}

fn patch_files(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|k| l.strip_prefix(k)))
        .map(|p| p.trim().to_string())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TodoState {
    Done,
    Doing,
    Todo,
}

/// Itens de uma lista de tarefas do agente (TodoWrite do Claude Code e do OpenCode, update_plan
/// do Codex, write_todos do Gemini). Os cancelados saem: não são mais parte do plano.
fn todo_items(name: &str, input: &str) -> Option<Vec<(String, TodoState)>> {
    if tool_icon(name).1 != "Tarefas" {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let list = v.get("todos").or_else(|| v.get("plan"))?.as_array()?;
    let items: Vec<(String, TodoState)> = list
        .iter()
        .filter_map(|t| {
            let text = ["content", "step", "text", "description"].iter().find_map(|k| t.get(*k).and_then(|x| x.as_str()))?;
            let state = match t.get("status").and_then(|x| x.as_str()).unwrap_or("") {
                "cancelled" | "canceled" => return None,
                "completed" | "done" => TodoState::Done,
                "in_progress" | "active" => TodoState::Doing,
                _ => TodoState::Todo,
            };
            Some((text.to_string(), state))
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Quantas letras da resposta mostrar no próximo quadro: um ritmo mínimo constante que acelera
/// quando o texto que chegou fica para trás (alcança o atraso em cerca de 0,12 s).
fn reveal_step(shown: f32, total: usize, dt: f32) -> f32 {
    let total = total as f32;
    if shown >= total {
        return total;
    }
    let rate = REVEAL_MIN_CPS.max((total - shown) * REVEAL_CATCH_UP);
    (shown + rate * dt.max(0.0)).min(total)
}

/// Tira do fim um começo de cerca de código ainda incompleto ("`" ou "``" sozinhos na última
/// linha), que apareceria como texto por um instante antes de virar bloco.
fn trim_partial_fence(text: &str) -> &str {
    let start = text.rfind('\n').map_or(0, |n| n + 1);
    let last = text[start..].trim();
    if !last.is_empty() && last.len() < 3 && last.chars().all(|c| c == '`') { &text[..start] } else { text }
}

/// Primeira letra em minúscula ("Editando app.rs" → "editando app.rs").
fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Altura máxima (px) da lista aberta no plano fixo acima do campo.
const PLAN_LIST_MAX_H: f32 = 180.0;

/// Lista de tarefas do agente num passo da conversa.
fn todo_list(ui: &mut Ui, p: &Palette, items: &[(String, TodoState)]) {
    egui::Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| todo_rows(ui, p, items));
}

/// Itens da lista: feita (✓, apagada), em andamento (em destaque) e por fazer (○).
fn todo_rows(ui: &mut Ui, p: &Palette, items: &[(String, TodoState)]) {
    ui.set_width(ui.available_width());
    ui.spacing_mut().item_spacing.y = 4.0;
    for (text, state) in items {
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            // As três marcas no mesmo tamanho: ✓ feita, anel com miolo na atual, anel vazio na que falta.
            let rich = match state {
                TodoState::Done => RichText::new(text).size(theme::FS_SMALL).color(p.text3).strikethrough(),
                TodoState::Doing => RichText::new(text).font(theme::medium(theme::FS_SMALL)).color(p.ink),
                TodoState::Todo => RichText::new(text).size(theme::FS_SMALL).color(p.text2),
            };
            match state {
                TodoState::Done => paint_icon(ui.painter(), icon.center(), "✓", 13.0, p.text3),
                TodoState::Doing => {
                    ui.painter().circle_stroke(icon.center(), 4.5, Stroke::new(1.2, p.ink));
                    ui.painter().circle_filled(icon.center(), 2.2, p.ink);
                }
                TodoState::Todo => {
                    ui.painter().circle_stroke(icon.center(), 4.5, Stroke::new(1.2, p.text3));
                }
            }
            ui.add(egui::Label::new(rich).wrap());
        });
    }
}

/// Ritmo mínimo da resposta chegando (letras por segundo) e quanto do atraso some por segundo:
/// com 8, um texto que chega inteiro (sem pedaços) aparece quase todo em ~0,3 s.
const REVEAL_MIN_CPS: f32 = 90.0;
const REVEAL_CATCH_UP: f32 = 8.0;

fn wordmark(ui: &mut Ui, p: &Palette) {
    paint_logo_mark(ui, p, 20.0);
    ui.add_space(2.0);
    ui.label(RichText::new("Slim Desktop").font(theme::medium(theme::FS_UI)).color(p.ink.gamma_multiply(0.92)));
}

/// Título de seção da sidebar ("Fixadas", "Projetos"), no mesmo recuo das linhas.
fn section_label(ui: &mut Ui, t: &str, p: &Palette) -> (egui::Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    let g = tracked(ui.painter(), t, FontId::proportional(theme::FS_CAPTION), p.text3.gamma_multiply(0.85), theme::TRACK_SMALL);
    ui.painter().galley(rect.left_center() + Vec2::new(ROW_PAD, -g.size().y / 2.0), g, Color32::PLACEHOLDER);
    (rect, resp)
}

/// Texto numa linha com espaço extra entre as letras (ver `theme::TRACK_SMALL`).
fn tracked(painter: &egui::Painter, text: &str, font: FontId, color: Color32, spacing: f32) -> std::sync::Arc<egui::Galley> {
    let format = egui::text::TextFormat { font_id: font, color, extra_letter_spacing: spacing, ..Default::default() };
    painter.layout_job(egui::text::LayoutJob::single_section(text.to_owned(), format))
}

/// Altura das etiquetas em pílula.
const TAG_H: f32 = 18.0;

fn tag_width(painter: &egui::Painter, text: &str) -> f32 {
    (tracked(painter, text, FontId::proportional(theme::FS_CAPTION), Color32::PLACEHOLDER, theme::TRACK_SMALL).size().x + 14.0).max(TAG_H)
}

/// Etiqueta em pílula ("Padrão", "em uso", contagens), a partir do meio da borda esquerda.
fn paint_tag(painter: &egui::Painter, left_center: egui::Pos2, text: &str, ink: Color32, fill: Color32) -> egui::Rect {
    let g = tracked(painter, text, FontId::proportional(theme::FS_CAPTION), ink, theme::TRACK_SMALL);
    let r = egui::Rect::from_min_size(egui::pos2(left_center.x, left_center.y - TAG_H / 2.0), Vec2::new((g.size().x + 14.0).max(TAG_H), TAG_H));
    painter.rect_filled(r, CornerRadius::same((TAG_H / 2.0) as u8), fill);
    painter.galley(r.center() - g.size() / 2.0, g, ink);
    r
}

/// Rótulo de campo: 20 px acima (separa os grupos) e os 6 px do egui até o campo.
fn field_label(ui: &mut Ui, t: &str, p: &Palette) {
    ui.add_space(14.0);
    ui.label(RichText::new(t).font(theme::medium(theme::FS_SMALL)).color(p.text2));
}

/// Recuo dos campos de formulário: com uma linha de texto dá a altura dos botões (36).
const FIELD_PAD: Margin = Margin { left: 12, right: 12, top: 9, bottom: 9 };

/// Campo de texto de formulário: 38 px, largura toda.
fn text_field(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY).margin(FIELD_PAD).hint_text(hint))
}

/// Campo da pasta: ícone à esquerda e o botão de escolher dentro do próprio campo, à direita.
/// A janela do Finder abre sem travar o app; `pending` recebe a pasta quando a pessoa escolhe.
fn folder_field(ui: &mut Ui, path: &mut String, pending: &mut Option<std::sync::mpsc::Receiver<Option<PathBuf>>>, p: &Palette) {
    field_label(ui, "Pasta", p);
    if let Some(rx) = pending {
        match rx.try_recv() {
            Ok(got) => {
                *pending = None;
                // O nome não é preenchido: o campo mostra o nome da pasta como sugestão.
                if let Some(dir) = got {
                    *path = dir.display().to_string();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => *pending = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    let busy = pending.is_some();
    let pick_w = Btn::new("Escolher", Kind::Secondary).small().width(ui, p);
    let mut pick = Btn::new(if busy { "Abrindo" } else { "Escolher" }, Kind::Secondary).small();
    pick.min.x = pick_w;
    let pad = Margin { left: 36, right: (pick_w + 14.0) as i8, ..FIELD_PAD };
    let r = ui.add(TextEdit::singleline(path).desired_width(f32::INFINITY).margin(pad).font(egui::TextStyle::Monospace).hint_text("Escolha a pasta ou cole o caminho dela")).rect;
    paint_icon(ui.painter(), egui::pos2(r.left() + 20.0, r.center().y), "📁", 15.0, p.text3);
    let slot = egui::Rect::from_min_max(egui::pos2(r.right() - pick_w - 5.0, r.top()), egui::pos2(r.right() - 5.0, r.bottom()));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(slot).layout(Layout::right_to_left(Align::Center)));
    if pick.show(&mut inner, p).on_hover_text("Escolher a pasta no Finder").clicked() && !busy {
        let start = PathBuf::from(path.trim());
        let mut dlg = rfd::AsyncFileDialog::new();
        if start.is_dir() {
            dlg = dlg.set_directory(&start);
        }
        // Criado aqui (na thread da interface) o painel já começa a abrir; a espera fica noutra thread.
        let choice = dlg.pick_folder();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _ = tx.send(block_on(choice).map(|h| h.path().to_path_buf()));
            ctx.request_repaint();
        });
        *pending = Some(rx);
    }
}

/// Espera um futuro terminar, dormindo a thread até ser acordada (sem executor externo).
fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::sync::Arc::new(Unpark(std::thread::current())).into();
    let mut cx = std::task::Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let std::task::Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::park();
    }
}

/// Placa do projeto: neutra, só a pasta em cinza. O projeto se reconhece pelo nome ao lado.
fn project_tile(painter: &egui::Painter, r: egui::Rect, p: &Palette) {
    painter.rect(r, CornerRadius::same((r.width() * 0.26) as u8), p.hover, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    paint_glyph(painter, r.shrink(r.width() * 0.24), "📁", p.text2);
}


/// Contorno de um retângulo arredondado como linha fechada (para o tracejado).
fn rounded_rect_points(r: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let corners = [
        (egui::pos2(r.right() - rad, r.top() + rad), -90.0_f32),
        (egui::pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (egui::pos2(r.left() + rad, r.bottom() - rad), 90.0),
        (egui::pos2(r.left() + rad, r.top() + rad), 180.0),
    ];
    let mut pts = Vec::with_capacity(4 * 7 + 1);
    for (c, start) in corners {
        for k in 0..=6 {
            let a = (start + 15.0 * k as f32).to_radians();
            pts.push(c + rad * Vec2::new(a.cos(), a.sin()));
        }
    }
    pts.push(pts[0]);
    pts
}

/// Até duas iniciais de um nome: "slim-desktop" → "SD", "Thiago Santos" → "TS", "app" → "A".
fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split(|c: char| c.is_whitespace() || "-_./".contains(c)).filter(|w| w.chars().next().is_some_and(char::is_alphanumeric)).collect();
    let first = |w: &str| w.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one),
        [a, .., b] if words.len() > 2 && name.contains(' ') => format!("{}{}", first(a), first(b)),
        [a, b, ..] => format!("{}{}", first(a), first(b)),
    }
}

/// Caminho que cabe na largura, cortado por pasta: mantém o começo ("~") e as últimas pastas
/// que couberem ("~/…/projetos/app"). Se nem a última pasta couber, corta o meio dela.
fn elide_path(full: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(full) {
        return full.to_string();
    }
    let parts: Vec<&str> = full.trim_end_matches('/').split('/').collect();
    if parts.len() < 3 {
        return elide_middle(full, full.chars().count() * 2 / 3);
    }
    let head = parts[0];
    let mut best = None;
    for k in (2..parts.len()).rev() {
        let t = format!("{head}/…/{}", parts[k..].join("/"));
        if fits(&t) {
            best = Some(t);
        } else {
            break;
        }
    }
    best.unwrap_or_else(|| {
        let last = format!("…/{}", parts[parts.len() - 1]);
        if fits(&last) { last } else { elide_middle(&last, 24) }
    })
}

/// Opção de "Tamanho do texto" mais perto do zoom atual.
fn nearest_step(scale: f32) -> usize {
    ZOOM_STEPS.iter().enumerate().min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs())).map_or(1, |(i, _)| i)
}

/// Ícone de cada modo: olho (só lê), lista (planeja), lápis (edita), `</>` (código: acesso total
/// por programas) e cadeado aberto (acesso total). Todos na cor do texto: o modo se lê pelo
/// ícone, não por uma cor de alerta.
fn mode_icon(a: Autonomy, p: &Palette) -> (&'static str, Color32) {
    let glyph = match a {
        Autonomy::ReadOnly => "eye",
        Autonomy::Plan => "☑",
        Autonomy::Edit => "✏",
        Autonomy::Full => "lock-open",
        Autonomy::Code => "code",
    };
    (glyph, p.text2)
}

/// Placa de um objeto (projeto ou sessão): a marca dele, o nome e uma linha de detalhe.
/// `well` põe a placa num quadro, para mostrar o que um diálogo de exclusão vai remover.
fn plate(ui: &mut Ui, p: &Palette, tile: f32, well: bool, paint: impl FnOnce(&egui::Painter, egui::Rect), title: &str, sub: &str) {
    let frame = if well {
        egui::Frame::new().fill(if p.dark { p.highlight } else { p.surface }).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::BUTTON_RADIUS)).inner_margin(Margin::same(10))
    } else {
        egui::Frame::NONE
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(tile), Sense::hover());
            paint(ui.painter(), r);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(egui::Label::new(RichText::new(title).font(theme::medium(if well { 14.0 } else { 17.0 }))).truncate());
                ui.add(egui::Label::new(RichText::new(sub).size(theme::FS_SMALL).color(p.text3)).truncate());
            });
        });
    });
}

/// O que um diálogo de exclusão faz: a perda em tinta e, em cinza, o que continua como está.
fn consequence(ui: &mut Ui, p: &Palette, lose: &str, keep: &str) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add(egui::Label::new(RichText::new(lose).size(theme::FS_UI)).wrap());
    ui.add(egui::Label::new(RichText::new(keep).size(theme::FS_UI).color(p.text3)).wrap());
}

/// Rodapé de um formulário: o erro (se houver) à esquerda e os botões à direita.
fn footer(ui: &mut Ui, p: &Palette, error: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT), Layout::right_to_left(Align::Center), |ui| {
        buttons(ui);
        if !error.is_empty() {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (dot, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                paint_icon(ui.painter(), dot.center(), "alert", 13.5, p.danger);
                ui.add(egui::Label::new(RichText::new(error).color(p.danger).size(theme::FS_SMALL)).truncate());
            });
        }
    });
}

/// Respiro de cada lado do texto num segmento, e o vão entre a trilha e a pastilha.
const SEG_PAD: f32 = 14.0;
const SEG_INSET: f32 = 3.0;

/// Largura do texto (e do ícone) de cada opção, medida no peso da escolhida: a trilha não
/// muda de tamanho quando a escolha muda.
fn seg_contents(ui: &Ui, items: &[(&str, Option<(&str, Color32)>)]) -> Vec<f32> {
    items
        .iter()
        .map(|(label, dot)| seg_galley(ui, label, theme::medium(theme::FS_UI), Color32::PLACEHOLDER, Color32::PLACEHOLDER).size().x + if dot.is_some() { ICON + ICON_GAP } else { 0.0 })
        .collect()
}

/// Texto de uma opção dos seletores segmentados. "Rótulo\tnúmero" mostra o número menor e em
/// cinza, à parte do rótulo (ex.: "Mudanças\t11").
fn seg_galley(ui: &Ui, label: &str, font: FontId, ink: Color32, count: Color32) -> std::sync::Arc<egui::Galley> {
    let (name, num) = label.split_once('\t').unwrap_or((label, ""));
    let mut job = egui::text::LayoutJob::default();
    job.append(name, 0.0, egui::TextFormat { valign: Align::Center, ..egui::TextFormat::simple(font, ink) });
    if !num.is_empty() {
        job.append(num, 6.0, egui::TextFormat { valign: Align::Center, ..egui::TextFormat::simple(FontId::proportional(theme::FS_SMALL), count) });
    }
    ui.painter().layout_job(job)
}

/// Largura justa para um controle segmentado: o texto de cada opção com o mesmo respiro.
fn seg_fit_width(ui: &Ui, items: &[(&str, Option<(&str, Color32)>)]) -> f32 {
    (seg_contents(ui, items).iter().map(|c| c + 2.0 * SEG_PAD).sum::<f32>() + 2.0 * SEG_INSET).ceil()
}

/// Conteúdo de uma aba das `segmented`: ao trocar de aba, o novo esmaece por `MOTION_FAST` e
/// chega 4 px do lado da aba de onde veio.
fn tab_enter<R>(ui: &mut Ui, id: Id, tab: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
    let key = id.with("entrada");
    let now = ui.input(|i| i.time);
    let (last, mut since, mut sign) = ui.data(|d| d.get_temp::<(usize, f64, f32)>(key)).unwrap_or((tab, f64::NEG_INFINITY, 0.0));
    if last != tab {
        (since, sign) = (now, if tab > last { 1.0 } else { -1.0 });
    }
    ui.data_mut(|d| d.insert_temp(key, (tab, since, sign)));
    let dur = motion(ui.ctx(), theme::MOTION_FAST);
    let t = if dur > 0.0 { anim_progress(ui.ctx(), since, dur as f64) } else { 1.0 };
    let rect = ui.available_rect_before_wrap().translate(Vec2::new((1.0 - t) * 4.0 * sign, 0.0));
    // Id fixo: as áreas de rolagem e animações dentro não dependem do que veio antes na tela.
    ui.scope_builder(egui::UiBuilder::new().id_salt(key).max_rect(rect).layout(*ui.layout()), |ui| {
        ui.multiply_opacity(t);
        add(ui)
    })
    .inner
}

/// Fundo de uma opção não escolhida com o mouse em cima (`h`) ou pressionada: uma pastilha
/// fantasma que mostra onde o clique vai cair.
fn seg_ghost(p: &Palette, h: f32, down: bool) -> Color32 {
    if down { p.border_strong.gamma_multiply(0.7) } else { p.border.gamma_multiply(h) }
}

/// Cor do ícone de uma opção: aceso na escolhida; nas outras, apagado até o mouse chegar.
fn seg_icon_color(p: &Palette, on: bool, h: f32) -> Color32 {
    if on { p.ink } else { p.text3.lerp_to_gamma(p.text2, h) }
}

/// Controle segmentado: uma trilha com as opções lado a lado e uma pastilha que desliza até a
/// escolhida. Cada segmento tem o tamanho do texto, com a sobra da trilha dividida por igual.
/// `items` são o texto e, se houver, um ícone. Devolve o índice clicado.
fn segmented(ui: &mut Ui, p: &Palette, id: Id, width: f32, items: &[(&str, Option<(&str, Color32)>)], selected: usize) -> Option<usize> {
    let (track, _) = ui.allocate_exact_size(Vec2::new(width, theme::BUTTON_HEIGHT), Sense::hover());
    let contents = seg_contents(ui, items);
    let extra = ((track.width() - 2.0 * SEG_INSET - contents.iter().sum::<f32>()) / items.len().max(1) as f32).max(0.0);
    let mut x = SEG_INSET;
    // Posições relativas ao começo da trilha: rolar a página não arrasta a pastilha.
    let spans: Vec<(f32, f32)> = contents
        .iter()
        .map(|c| {
            let span = (x, c + extra);
            x += c + extra;
            span
        })
        .collect();
    let rect = |(left, w): (f32, f32)| egui::Rect::from_min_size(track.min + Vec2::new(left, SEG_INSET), Vec2::new(w, track.height() - 2.0 * SEG_INSET));
    let radius = theme::BUTTON_RADIUS - 3;
    // Trilha funda e pastilha elevada: a escolhida se destaca pela profundidade, não pela cor.
    ui.painter().add(theme::well(track, theme::BUTTON_RADIUS, p));
    // As pastilhas fantasmas (mouse em cima) ficam embaixo da escolhida.
    let ghosts = ui.painter().add(egui::Shape::Noop);
    let sel = selected.min(spans.len().saturating_sub(1));
    if let Some(&(left, w)) = spans.get(sel) {
        let left = ease_to(ui.ctx(), id.with("l"), left, theme::MOTION_MOVE);
        let w = ease_to(ui.ctx(), id.with("w"), w, theme::MOTION_MOVE);
        let pill = rect((left, w));
        ui.painter().extend(theme::raised(pill, radius, p));
    }
    let mut clicked = None;
    let mut under = Vec::new();
    for (i, (label, dot)) in items.iter().enumerate() {
        let r = rect(spans[i]);
        let resp = ui.interact(r, id.with(i), Sense::click());
        let on = i == selected;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label.replace('\t', " ")));
        if resp.clicked() && !on {
            clicked = Some(i);
        }
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        if !on {
            let fill = seg_ghost(p, h, resp.is_pointer_button_down_on());
            if fill.a() > 0 {
                under.push(egui::Shape::rect_filled(pressed(ui, &resp, r), CornerRadius::same(radius), fill));
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        let font = if on { theme::medium(theme::FS_UI) } else { FontId::proportional(theme::FS_UI) };
        let ink = if on { p.ink } else { p.text2.lerp_to_gamma(p.ink, h) };
        let galley = seg_galley(ui, label, font, ink, p.text3);
        let content = galley.size().x + if dot.is_some() { ICON + ICON_GAP } else { 0.0 };
        let mut at = r.center().x - content / 2.0;
        if let Some((glyph, _)) = dot {
            paint_icon(ui.painter(), egui::pos2(at + ICON / 2.0, r.center().y), glyph, ICON, seg_icon_color(p, on, h));
            at += ICON + ICON_GAP;
        }
        ui.painter().galley(egui::pos2(at, r.center().y - galley.size().y / 2.0), galley, ink);
        focus_ring(ui, &resp, r, radius, p);
    }
    ui.painter().set(ghosts, egui::Shape::Vec(under));
    clicked
}

/// Controle segmentado dos menus: cada segmento do tamanho do texto (com a sobra dividida por
/// igual) e uma pastilha que desliza até o escolhido. `mark_w` > 0 reserva uma marca antes do
/// texto, desenhada por `mark(painter, caixa, índice, cor)`. Devolve o índice clicado.
fn fit_segmented(ui: &mut Ui, p: &Palette, id: Id, labels: &[&str], selected: usize, mark_w: f32, mark: impl Fn(&egui::Painter, egui::Rect, usize, Color32)) -> Option<usize> {
    const INSET: f32 = 3.0;
    const H: f32 = 32.0;
    let n = labels.len().max(1);
    let (track, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), H), Sense::hover());
    let font = FontId::proportional(theme::FS_SMALL);
    let galleys: Vec<_> = labels.iter().map(|l| ui.painter().layout_no_wrap((*l).to_owned(), font.clone(), Color32::PLACEHOLDER)).collect();
    let lead = if mark_w > 0.0 { mark_w + 6.0 } else { 0.0 };
    let contents: Vec<f32> = galleys.iter().map(|g| lead + g.size().x).collect();
    let extra = ((track.width() - 2.0 * INSET - contents.iter().sum::<f32>()) / n as f32).max(0.0);
    let mut x = track.left() + INSET;
    let rects: Vec<egui::Rect> = contents
        .iter()
        .map(|c| {
            let r = egui::Rect::from_min_size(egui::pos2(x, track.top() + INSET), Vec2::new(c + extra, H - 2.0 * INSET));
            x += c + extra;
            r
        })
        .collect();
    ui.painter().add(theme::well(track, theme::ROW_RADIUS, p));
    let ghosts = ui.painter().add(egui::Shape::Noop);
    let sel = selected.min(rects.len().saturating_sub(1));
    let target = rects.get(sel)?;
    let left = track.left() + ease_to(ui.ctx(), id.with("l"), target.left() - track.left(), theme::MOTION_MOVE);
    let width = ease_to(ui.ctx(), id.with("w"), target.width(), theme::MOTION_MOVE);
    let pill = egui::Rect::from_min_size(egui::pos2(left, target.top()), Vec2::new(width, target.height()));
    let radius = theme::ROW_RADIUS - 2;
    ui.painter().extend(theme::raised(pill, radius, p));
    let mut clicked = None;
    let mut under = Vec::new();
    for (i, galley) in galleys.into_iter().enumerate() {
        let r = rects[i];
        let resp = ui.interact(r, id.with(i), Sense::click());
        let on = i == sel;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, labels[i]));
        if resp.clicked() && !on {
            clicked = Some(i);
        }
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        if !on {
            let fill = seg_ghost(p, h, resp.is_pointer_button_down_on());
            if fill.a() > 0 {
                under.push(egui::Shape::rect_filled(pressed(ui, &resp, r), CornerRadius::same(radius), fill));
            }
        }
        let color = if on { p.ink } else { p.text2.lerp_to_gamma(p.ink, h) };
        let mut at = r.center().x - contents[i] / 2.0;
        if mark_w > 0.0 {
            mark(ui.painter(), egui::Rect::from_min_size(egui::pos2(at, r.center().y - mark_w / 2.0), Vec2::splat(mark_w)), i, color);
            at += lead;
        }
        ui.painter().galley(egui::pos2(at, r.center().y - galley.size().y / 2.0), galley, color);
        focus_ring(ui, &resp, r, radius, p);
    }
    ui.painter().set(ghosts, egui::Shape::Vec(under));
    clicked
}

/// Ícone da interface. Os nomes curtos ("＋", "⌕"…) apontam para ícones Lucide (traço fino,
/// cantos arredondados), desenhados pela fonte de ícones embutida; o centro do ícone fica no
/// centro de `r`. "■" (parar) é desenhado como quadrado cheio.
fn paint_glyph(painter: &egui::Painter, r: egui::Rect, glyph: &str, c: Color32) {
    let size = (r.width().min(r.height()) * 0.66).clamp(14.0, 16.5);
    // Os desenhos que a fonte de ícones não tem.
    if matches!(glyph, "dot-ring" | "lock-open" | "code") {
        paint_icon(painter, r.center(), glyph, size, c);
        return;
    }
    if glyph == "■" {
        let q = egui::Rect::from_center_size(r.center(), Vec2::splat(size * 0.6));
        painter.rect_filled(q, CornerRadius::same(2), c);
        return;
    }
    // Mencionar (@arquivo): o próprio caractere, no tamanho do ícone.
    if glyph == "@" {
        painter.text(r.center(), egui::Align2::CENTER_CENTER, "@", FontId::proportional(size), c);
        return;
    }
    let Some(ch) = lucide(glyph) else {
        painter.circle_filled(r.center(), 2.0, c);
        return;
    };
    painter.text(r.center(), egui::Align2::CENTER_CENTER, ch, theme::icons(size), c);
}

/// Ícone Lucide num tamanho exato, centrado em `c` (o `paint_glyph` escolhe o tamanho pela caixa).
pub(crate) fn paint_icon(painter: &egui::Painter, c: egui::Pos2, glyph: &str, size: f32, color: Color32) {
    // Desenhos que a fonte de ícones não tem: o anel com ponto (não lida), o cadeado aberto e o
    // `</>` (o modo Code e o programa que ele roda).
    match glyph {
        "dot-ring" => {
            painter.circle_stroke(c, size * 0.36, Stroke::new(1.3, color));
            painter.circle_filled(c, size * 0.14, color);
            return;
        }
        // O "lock-open" do Lucide (grade de 24, traço 2): a caixa e a haste aberta à direita.
        "lock-open" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            painter.rect_stroke(egui::Rect::from_min_max(at(3.0, 11.0), at(21.0, 22.0)), CornerRadius::same((2.0 * u).round() as u8), stroke, egui::StrokeKind::Middle);
            // Sobe do lado esquerdo e faz o arco (raio 5, centro em 12,7) até o ponto (16,9, 6).
            let (from, to) = (std::f32::consts::PI, (-1.0f32).atan2(4.9) + std::f32::consts::TAU);
            let mut pts = vec![at(7.0, 11.0)];
            pts.extend((0..=16).map(|k| from + (to - from) * k as f32 / 16.0).map(|a| at(12.0 + 5.0 * a.cos(), 7.0 + 5.0 * a.sin())));
            painter.add(egui::Shape::line(pts, stroke));
            return;
        }
        // O "code" do Lucide (grade de 24, traço 2): `<` de (8,6) a (8,18) e `>` de (16,6) a (16,18).
        "code" => {
            let u = size / 24.0;
            let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
            let stroke = Stroke::new((2.0 * u).max(1.1), color);
            painter.add(egui::Shape::line(vec![at(8.0, 6.0), at(2.0, 12.0), at(8.0, 18.0)], stroke));
            painter.add(egui::Shape::line(vec![at(16.0, 6.0), at(22.0, 12.0), at(16.0, 18.0)], stroke));
            return;
        }
        _ => {}
    }
    if let Some(ch) = lucide(glyph) {
        painter.text(c, egui::Align2::CENTER_CENTER, ch, theme::icons(size), color);
    }
}

/// Duração das animações de entrada (s) e quanto a página sobe ao aparecer (px).
const PAGE_ANIM_S: f64 = theme::MOTION_PAGE as f64;
/// Limites do zoom (tamanho do texto).
const ZOOM_MIN: f32 = 0.8;
const ZOOM_MAX: f32 = 1.5;
/// Opções de "Tamanho do texto".
const ZOOM_STEPS: [f32; 4] = [0.9, 1.0, 1.1, 1.25];
const MODAL_ANIM_S: f64 = theme::MOTION_MOVE as f64;
const MODAL_EXIT_S: f64 = theme::MOTION_FAST as f64;
const DIALOG_HEIGHT_ID: &str = "dialog-height";
const DIALOG_EXIT_HEIGHT_ID: &str = "dialog-exit-height";
/// Troca de tema, entrada dos menus e saída de uma linha arquivada.
const THEME_FADE_S: f64 = theme::MOTION_PAGE as f64;
const POPUP_ANIM_S: f64 = theme::MOTION_FAST as f64;
const BUBBLE_ANIM_S: f32 = theme::MOTION_PAGE;
const ROW_ANIM_S: f64 = theme::MOTION_MOVE as f64;
const PAGE_RISE_PX: f32 = 12.0;

/// Progresso 0→1 com desaceleração (cubic-out) de uma animação que começou em `since`
/// (tempo do egui). Enquanto não termina, pede o próximo quadro.
fn anim_progress(ctx: &egui::Context, since: f64, dur: f64) -> f32 {
    let x = ((ctx.input(|i| i.time) - since) / dur).clamp(0.0, 1.0) as f32;
    if x < 1.0 {
        ctx.request_repaint();
    }
    egui::emath::easing::cubic_out(x)
}

/// Altura da faixa da barra de título e largura dos botões da janela, em pontos (somem em tela
/// cheia, onde o macOS esconde a barra).
fn titlebar(ctx: &egui::Context) -> (f32, f32) {
    if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        return (0.0, 0.0);
    }
    let z = ctx.zoom_factor();
    (theme::TITLEBAR_PX / z, theme::TRAFFIC_LIGHTS_PX / z)
}

/// A faixa do alto arrasta a janela e, com dois cliques, amplia (como a barra de título do
/// macOS). Registrada antes de tudo: botões e campos desenhados depois nela ganham o clique.
fn titlebar_drag(ui: &mut Ui) {
    let (bar, _) = titlebar(ui.ctx());
    if bar <= 0.0 {
        return;
    }
    let strip = egui::Rect::from_min_size(ui.ctx().content_rect().min, Vec2::new(ui.ctx().content_rect().width(), bar));
    let resp = ui.interact(strip, Id::unique("barra-de-titulo"), Sense::click_and_drag());
    if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if resp.double_clicked() {
        let zoomed = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!zoomed));
    }
}

/// Movimento de um diálogo em `t` (0 → 1): de 96% a 100% em volta do centro, deslocado `rise`
/// px no começo (positivo: vem de baixo).
fn modal_motion(rect: egui::Rect, t: f32, rise: f32) -> egui::emath::TSTransform {
    let s = 0.96 + 0.04 * t;
    egui::emath::TSTransform::new(rect.center().to_vec2() * (1.0 - s) + Vec2::new(0.0, (1.0 - t) * rise), s)
}

/// Conteúdo cuja altura desliza até a nova quando ele cresce ou encolhe (um erro que aparece, um
/// campo a mais), em vez de saltar; o que passa da altura do momento fica cortado.
fn eased_height(ui: &mut Ui, id: Id, add: impl FnOnce(&mut Ui)) {
    let measured = id.with("medida");
    let top = ui.cursor().min;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(top, ui.available_size())).layout(*ui.layout()));
    if let Some(h) = ui.data(|d| d.get_temp::<f32>(measured)) {
        let shown = ease_to(ui.ctx(), id, h, theme::MOTION_MOVE);
        child.shrink_clip_rect(egui::Rect::from_min_size(top, Vec2::new(f32::INFINITY, shown)));
    }
    add(&mut child);
    let size = child.min_rect().size();
    ui.data_mut(|d| d.insert_temp(measured, size.y));
    let shown = ease_to(ui.ctx(), id, size.y, theme::MOTION_MOVE);
    ui.allocate_exact_size(Vec2::new(size.x, shown), Sense::hover());
}

/// Esquece a altura de `eased_height`: a próxima vez começa na altura do conteúdo.
fn eased_height_forget(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<f32>(id.with("medida"));
        d.remove::<(f32, f32, f64)>(id);
    });
}

fn reduce_motion_id() -> Id {
    Id::unique("reduzir-animacoes")
}

/// Duração de um movimento: zero com "Reduzir animações" ligado (as cores ainda esmaecem).
fn motion(ctx: &egui::Context, dur: f32) -> f32 {
    if ctx.data(|d| d.get_temp::<bool>(reduce_motion_id())).unwrap_or(false) { 0.0 } else { dur }
}

/// Valor que desliza até `target` com desaceleração (cubic-out), em `dur` segundos. Se o alvo
/// muda no meio, o movimento recomeça de onde está. Para posições, passe medidas relativas
/// (ex.: ao começo da trilha), para a rolagem da página não arrastar o desenho.
fn ease_to(ctx: &egui::Context, id: Id, target: f32, dur: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let dur = motion(ctx, dur);
    let Some((from, to, since)) = ctx.data(|d| d.get_temp::<(f32, f32, f64)>(id)) else {
        ctx.data_mut(|d| d.insert_temp(id, (target, target, now)));
        return target;
    };
    let x = if dur <= 0.0 { 1.0 } else { (((now - since) as f32) / dur).clamp(0.0, 1.0) };
    let current = from + (to - from) * egui::emath::easing::cubic_out(x);
    if to != target {
        ctx.data_mut(|d| d.insert_temp(id, (current, target, now)));
        if dur > 0.0 {
            ctx.request_repaint();
            return current;
        }
        return target;
    }
    if x < 1.0 {
        ctx.request_repaint();
    }
    current
}

/// Recuo do conteúdo das linhas da sidebar: tudo começa na mesma vertical.
const ROW_PAD: f32 = 10.0;

/// Passo entre os ícones do resumo de um bloco de passos fechado.
const SUMMARY_ICON_STEP: f32 = 20.0;

/// Altura do degradê nas pontas das áreas grandes que rolam.
const BIG_FADE: f32 = 32.0;

/// Vão do ponto de cor do projeto até o nome dele (o ponto mais o respiro).
const PROJECT_DOT_W: f32 = 14.0;

/// O tom do projeto: vem da pasta, que não muda quando o projeto é renomeado.
fn project_tone(proj: &Project, p: &Palette) -> Color32 {
    theme::hue(theme::tag_hue(&proj.path.to_string_lossy()), p)
}

/// Tempo (s) das respostas ao mouse: fundo, cor do ícone, giro das setas.
const HOVER_ANIM_S: f32 = theme::MOTION_FAST;

/// 0→1 suave para um estado liga/desliga (mouse em cima, escolhido, aberto) em vez de piscar.
fn anim(ui: &Ui, id: Id, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(id, on, HOVER_ANIM_S)
}

/// O ícone como caractere, para pôr no meio de um texto (a fonte de ícones é reserva das outras).
fn ic(glyph: &str) -> char {
    lucide(glyph).unwrap_or('•')
}

/// Código do ícone Lucide (lucide-static 1.72) para cada nome curto usado na interface.
fn lucide(glyph: &str) -> Option<char> {
    let code = match glyph {
        "＋" => 0xe13d,  // plus
        "✎" => 0xe172,  // square-pen (nova sessão)
        "⌕" => 0xe151,  // search
        "⚙" => 0xe154,  // settings
        "☀" => 0xe178,  // sun
        "☾" => 0xe11e,  // moon
        "◐" => 0xe2b2,  // sun-moon (tema do sistema)
        "⏱" => 0xe087,  // clock (mais recentes)
        "⋯" => 0xe0b6,  // ellipsis
        "▯" => 0xe12a,  // panel-left (sidebar)
        "◫" => 0xe431,  // panel-right (painel do projeto)
        "▣" => 0xe0d9,  // folder-plus (novo projeto)
        "💻" => 0xe1cd, // laptop (sessão local)
        "⌄" => 0xe06d,  // chevron-down
        "⌃" => 0xe070,  // chevron-up
        "›" => 0xe06f,  // chevron-right
        "📄" => 0xe0cc, // file-text
        "✏" => 0xe1f9,  // pencil
        ">_" => 0xe20a, // square-terminal
        "🌐" => 0xe0e8, // globe
        "◇" => 0xe1bb,  // bot (agentes)
        "☑" => 0xe1d0,  // list-checks
        "•" => 0xe44f,  // dot
        "ⓘ" => 0xe0f9,  // info
        "☰" => 0xe106,  // list (ordem manual)
        "A–Z" => 0xe415, // arrow-down-a-z
        "↑" => 0xe04a,  // arrow-up (enviar)
        "📁" => 0xe0d7, // folder
        "📂" => 0xe247, // folder-open
        "⇄" => 0xe359,  // git-compare
        "↻" => 0xe145,  // refresh-cw
        "✕" => 0xe1b2,  // x
        "✓" => 0xe06c,  // check
        "←" => 0xe048,  // arrow-left
        "📌" => 0xe259, // pin
        "🗄" => 0xe041, // archive
        "🗑" => 0xe18e, // trash-2
        "↗" => 0xe0b9,  // external-link
        "📎" => 0xe12d, // paperclip
        "⧉" => 0xe09e,  // copy
        "⚌" => 0xe29a,  // sliders-horizontal
        "🖥" => 0xe11d, // monitor
        "eye" => 0xe0ba,   // eye (read-only)
        "ok" => 0xe226,    // circle-check
        "fail" => 0xe084,  // circle-x
        "alert" => 0xe077, // circle-alert
        "key" => 0xe4a3,   // key-round
        "spark" => 0xe412, // sparkles
        "updown" => 0xe211, // chevrons-up-down
        "cpu" => 0xe0a9,   // cpu (modelo)
        "plug" => 0xe37f,  // plug
        "repo" => 0xe40a,  // folder-git-2
        _ => return None,
    };
    char::from_u32(code)
}

/// Nó de acessibilidade que o leitor de tela anuncia quando aparece (região "polite"), para
/// avisos que surgem sem a pessoa pedir. Não ocupa espaço nem desenha nada.
fn announce(ui: &mut Ui, id: Id, text: &str) {
    let resp = ui.interact(egui::Rect::from_min_size(ui.cursor().min, Vec2::ZERO), id, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, text));
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
}

fn icon_button(ui: &mut Ui, glyph: &str, tip: &str, p: &Palette) -> egui::Response {
    icon_toggle(ui, glyph, tip, p, false)
}

/// Botão de ícone; `active` deixa o fundo de seleção (ex.: painel do projeto aberto).
fn icon_toggle(ui: &mut Ui, glyph: &str, tip: &str, p: &Palette, active: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, tip));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let bg = if resp.is_pointer_button_down_on() {
        p.border
    } else if active {
        p.highlight
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        ui.painter().rect_filled(pressed(ui, &resp, r), CornerRadius::same(theme::BUTTON_RADIUS), bg);
    }
    match copy_check(ui, &resp, glyph) {
        Some(t) => paint_check(ui.painter(), r.center(), 15.0, t, p.success),
        None => paint_glyph(ui.painter(), r, glyph, if active { p.ink } else { p.text2.lerp_to_gamma(p.ink, h) }),
    }
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Filtro em pílula (busca da sidebar): contorno quando desligado, fundo marcado quando ligado.
fn filter_chip(ui: &mut Ui, label: &str, on: bool, p: &Palette) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 20.0, 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let radius = CornerRadius::same(12);
    let fill = if resp.is_pointer_button_down_on() { p.border } else if on { p.highlight } else { p.hover.gamma_multiply(h) };
    let stroke = Stroke::new(1.0, if on { p.border_strong } else { p.border });
    ui.painter().rect(pressed(ui, &resp, r), radius, fill, stroke, egui::StrokeKind::Inside);
    let color = if on { p.ink } else { p.text2.lerp_to_gamma(p.ink, h) };
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, color);
    focus_ring(ui, &resp, r, 12, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn sidebar_action_key(ui: &mut Ui, glyph: &str, label: &str, keys: &str, p: &Palette, active: bool) -> egui::Response {
    let resp = sidebar_item(ui, glyph, label, p, active, true);
    if !keys.is_empty() {
        ui.painter().text(resp.rect.right_center() - Vec2::new(ROW_PAD, 0.0), egui::Align2::RIGHT_CENTER, keys, FontId::proportional(theme::FS_CAPTION), p.text3);
    }
    resp
}

#[allow(dead_code)]
fn sidebar_action(ui: &mut Ui, glyph: &str, label: &str, p: &Palette, active: bool) -> egui::Response {
    sidebar_item(ui, glyph, label, p, active, true)
}

/// Linha de ação. Com `sel_bg` falso a linha ativa não pinta o próprio fundo: quem chama desenha
/// um marcador único que desliza entre as linhas.
fn sidebar_item(ui: &mut Ui, glyph: &str, label: &str, p: &Palette, active: bool, sel_bg: bool) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let sel = anim(ui, resp.id.with("sel"), active);
    let bg = if resp.is_pointer_button_down_on() && !active {
        p.border
    } else if sel_bg {
        p.hover.gamma_multiply(h).lerp_to_gamma(p.highlight, sel)
    } else {
        // Sobre o fundo do diálogo, o cinza de passar o mouse do app quase não aparece.
        p.border.gamma_multiply(0.8 * h * (1.0 - sel))
    };
    if bg.a() > 0 {
        ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), bg);
    }
    let ir = egui::Rect::from_center_size(r.left_center() + Vec2::new(ROW_PAD + 7.0, 0.0), Vec2::splat(18.0));
    // Com o marcador deslizante (abas das Configurações), a aba escolhida ganha o nome em peso médio.
    let icon = p.text2.lerp_to_gamma(p.ink, h.max(sel));
    let font = if !sel_bg && active { theme::medium(theme::FS_UI) } else { FontId::proportional(theme::FS_UI) };
    paint_glyph(ui.painter(), ir, glyph, icon);
    ui.painter().text(r.left_center() + Vec2::new(ROW_PAD + 22.0, 0.0), egui::Align2::LEFT_CENTER, label, font, p.ink);
    focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    resp
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Ação principal: fundo cheio na cor do texto.
    Primary,
    /// Ação secundária: contorno, fundo só ao passar o mouse.
    Secondary,
    /// Ação que apaga ou encerra algo.
    Danger,
    /// Sem contorno: só texto, com fundo ao passar o mouse.
    Ghost,
    /// Ação destrutiva discreta (Remover, Desconectar): texto apagado que fica vermelho ao passar
    /// o mouse. A confirmação vem depois, num diálogo ou num botão `Danger`.
    Quiet,
}

/// Botão de texto do app. Todos têm a mesma altura (34 px; 28 px no `small`), o mesmo raio e a
/// mesma resposta ao mouse: a cor muda suavemente ao passar, escurece ao pressionar e ganha um
/// anel quando está com o foco do teclado.
#[derive(Clone, Copy)]
struct Btn<'a> {
    label: &'a str,
    kind: Kind,
    small: bool,
    selected: bool,
    min: Vec2,
    /// Marca do agente desenhada antes do texto (chip do modelo).
    agent: Option<AgentKind>,
    /// Ícone antes do texto (chip do modo, seletor de projeto).
    icon: Option<(&'static str, Color32)>,
    /// Segunda parte do texto, mais apagada (o modelo no chip "agente modelo").
    detail: Option<&'a str>,
    /// Seta no fim que vira para cima enquanto o menu do botão está aberto.
    chevron: bool,
    /// Barrinhas de nível depois do texto: (acesas, total). O esforço no chip do modelo.
    bars: Option<(usize, usize)>,
    /// Desligado: apagado e sem clique (ex.: "Criar projeto" antes de escolher a pasta).
    enabled: bool,
}

/// Tamanho do ícone antes do texto e o vão até ele.
const ICON: f32 = 14.0;
const ICON_GAP: f32 = 6.0;

/// Lado da marca do agente e o vão até o texto, nos botões e menus.
const MARK: f32 = 15.0;
const MARK_GAP: f32 = 7.0;

impl<'a> Btn<'a> {
    fn new(label: &'a str, kind: Kind) -> Self {
        Btn { label, kind, small: false, selected: false, min: Vec2::new(0.0, theme::BUTTON_HEIGHT), agent: None, icon: None, detail: None, chevron: false, bars: None, enabled: true }
    }

    fn small(mut self) -> Self {
        self.small = true;
        self.min.y = theme::BUTTON_HEIGHT_SM;
        self
    }

    /// Marcado (aba escolhida). Hoje só os testes usam; os chips marcam sozinhos com o menu aberto.
    #[cfg(test)]
    fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    fn agent(mut self, kind: AgentKind) -> Self {
        self.agent = Some(kind);
        self
    }

    fn icon(mut self, glyph: &'static str, color: Color32) -> Self {
        self.icon = Some((glyph, color));
        self
    }

    fn detail(mut self, text: &'a str) -> Self {
        self.detail = Some(text).filter(|t| !t.is_empty());
        self
    }

    fn chevron(mut self) -> Self {
        self.chevron = true;
        self
    }

    fn bars(mut self, lit: usize, total: usize) -> Self {
        self.bars = (total > 0).then_some((lit.min(total), total));
        self
    }

    fn height(mut self, h: f32) -> Self {
        self.min.y = h;
        self
    }

    fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Largura do conteúdo: a marca ou o ponto (se houver), o texto e a seta.
    fn content_w(&self, galley: &egui::Galley) -> f32 {
        galley.size().x
            + if self.agent.is_some() { MARK + MARK_GAP } else { 0.0 }
            + if self.icon.is_some() { ICON + ICON_GAP } else { 0.0 }
            + if self.chevron { CHEVRON_GAP + CHEVRON_W } else { 0.0 }
            + self.bars.map_or(0.0, |(_, n)| BARS_GAP + bars_w(n))
    }

    /// O texto; com `detail`, a segunda parte vem em cor própria (a primeira usa a cor do estado).
    fn galley(&self, ui: &Ui, p: &Palette) -> std::sync::Arc<egui::Galley> {
        // Botões de ação em peso médio; os chips (com seta de menu) ficam no peso normal.
        let size = if self.small { theme::FS_SMALL } else { theme::FS_UI };
        let font = if self.chevron { FontId::proportional(size) } else { theme::medium(size) };
        let Some(detail) = self.detail else {
            return ui.painter().layout_no_wrap(self.label.to_owned(), font, Color32::PLACEHOLDER);
        };
        let mut job = egui::text::LayoutJob::default();
        job.append(self.label, 0.0, egui::TextFormat::simple(font.clone(), Color32::PLACEHOLDER));
        job.append(detail, 8.0, egui::TextFormat::simple(font, p.text3));
        ui.painter().layout_job(job)
    }

    fn size(&self, galley: &egui::Galley) -> Vec2 {
        let pad = if self.small { 10.0 } else { 14.0 };
        // Com seta, o lado dela fica mais curto: o vazio da seta já faz o respiro.
        let right = if self.chevron { pad - 3.0 } else { pad };
        Vec2::new((self.content_w(galley) + pad + right).ceil().max(self.min.x), self.min.y)
    }

    /// Largura que o botão vai ocupar (para reservar espaço ao lado de um campo).
    fn width(&self, ui: &Ui, p: &Palette) -> f32 {
        self.size(&self.galley(ui, p)).x
    }

    /// Fundo, contorno e texto para o estado dado (`h`: mouse em cima, 0→1).
    fn colors(&self, p: &Palette, h: f32, down: bool) -> (Color32, Color32, Color32) {
        let h = if down { 1.0 } else { h };
        match self.kind {
            Kind::Primary => (p.ink.lerp_to_gamma(p.page, if down { 0.26 } else { 0.14 * h }), Color32::TRANSPARENT, p.page),
            Kind::Danger => (p.danger.lerp_to_gamma(p.ink, if down { 0.24 } else { 0.12 * h }), Color32::TRANSPARENT, if p.dark { p.page } else { Color32::WHITE }),
            Kind::Quiet => (p.danger.gamma_multiply(if down { 0.18 } else { 0.10 * h }), Color32::TRANSPARENT, p.text3.lerp_to_gamma(p.danger, h)),
            Kind::Secondary | Kind::Ghost => {
                let fill = if self.selected {
                    p.highlight.lerp_to_gamma(p.ink, if down { 0.12 } else { 0.06 * h })
                } else if down {
                    p.border
                } else {
                    // Mais forte que o cinza de passar o mouse das linhas: sobre os cartões, o
                    // botão precisa mostrar que vai responder.
                    p.border.gamma_multiply(0.75 * h)
                };
                let stroke = if self.kind == Kind::Ghost { Color32::TRANSPARENT } else { p.border.lerp_to_gamma(p.border_strong, h) };
                // Secundário com texto cheio (não parece desligado); o fantasma fica mais apagado.
                let text = if self.selected || self.kind == Kind::Secondary { p.ink } else { p.text2.lerp_to_gamma(p.ink, h) };
                (fill, stroke, text)
            }
        }
    }

    fn show(mut self, ui: &mut Ui, p: &Palette) -> egui::Response {
        let galley = self.galley(ui, p);
        let (r, resp) = ui.allocate_exact_size(self.size(&galley), if self.enabled { Sense::click() } else { Sense::hover() });
        let label = match self.detail {
            Some(d) => format!("{} {d}", self.label),
            None => self.label.to_owned(),
        };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, self.enabled, self.selected, &label));
        if ui.is_rect_visible(r) {
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(r));
            // Principal ou de apagar desligado: fundo neutro e texto apagado, legível (a 40% de
            // opacidade o texto branco some no cinza). Os outros só esmaecem.
            let solid = matches!(self.kind, Kind::Primary | Kind::Danger);
            if !self.enabled {
                if !solid {
                    ui.multiply_opacity(0.45);
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                }
            }
            // Menu do botão aberto: fica marcado e a seta vira para cima.
            let open = self.chevron && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let open_t = anim(ui, resp.id.with("open"), open);
            self.selected |= open;
            let h = anim(ui, resp.id.with("hover"), self.enabled && resp.hovered());
            let (mut fill, mut stroke, mut text) = self.colors(p, h, self.enabled && resp.is_pointer_button_down_on());
            if !self.enabled && solid {
                (fill, stroke, text) = disabled_solid(p);
            }
            let radius = CornerRadius::same(theme::BUTTON_RADIUS);
            ui.painter().rect(pressed(ui, &resp, r), radius, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
            let pad = if self.small { 10.0 } else { 14.0 };
            let mut x = if self.chevron { r.left() + pad } else { r.center().x - self.content_w(&galley) / 2.0 };
            if let Some(kind) = self.agent {
                paint_agent_mark(ui.painter(), egui::Rect::from_min_size(egui::pos2(x, r.center().y - MARK / 2.0), Vec2::splat(MARK)), kind, p.ink);
                x += MARK + MARK_GAP;
            }
            if let Some((glyph, color)) = self.icon {
                let at = egui::pos2(x + ICON / 2.0, r.center().y);
                match copy_check(ui, &resp, glyph) {
                    Some(t) => paint_check(ui.painter(), at, ICON, t, p.success),
                    None => paint_icon(ui.painter(), at, glyph, ICON, color),
                }
                x += ICON + ICON_GAP;
            }
            let mut end = x + galley.size().x;
            ui.painter().galley(egui::pos2(x, r.center().y - galley.size().y / 2.0), galley, text);
            if let Some((lit, n)) = self.bars {
                paint_bars(ui.painter(), egui::pos2(end + BARS_GAP, r.center().y), lit, n, p.text2.lerp_to_gamma(p.ink, h), p.border_strong);
                end += BARS_GAP + bars_w(n);
            }
            if self.chevron {
                let c = egui::pos2(end + CHEVRON_GAP + CHEVRON_W / 2.0, r.center().y);
                paint_flip_chevron(ui.painter(), c, open_t, p.text3.lerp_to_gamma(text, 0.5 * h));
            }
            focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
        }
        resp
    }
}

/// Barrinhas de nível: largura, vão entre elas e vão até o texto.
const BAR_W: f32 = 2.0;
const BAR_STEP: f32 = 3.5;
const BARS_GAP: f32 = 8.0;

fn bars_w(n: usize) -> f32 {
    n as f32 * BAR_STEP - (BAR_STEP - BAR_W)
}

/// `n` barrinhas crescentes (de 4 a 11 px), as `lit` primeiras acesas; `left_center` é o meio da
/// borda esquerda.
fn paint_bars(painter: &egui::Painter, left_center: egui::Pos2, lit: usize, n: usize, on: Color32, off: Color32) {
    let base = left_center.y + 5.5;
    for i in 0..n {
        let h = 4.0 + 7.0 * if n > 1 { i as f32 / (n - 1) as f32 } else { 1.0 };
        let x = left_center.x + i as f32 * BAR_STEP;
        let r = egui::Rect::from_min_max(egui::pos2(x, base - h), egui::pos2(x + BAR_W, base));
        painter.rect_filled(r, CornerRadius::same(1), if i < lit { on } else { off });
    }
}

/// Seta dos chips: largura e vão até o texto.
const CHEVRON_W: f32 = 8.0;
const CHEVRON_GAP: f32 = 6.0;

/// Seta "⌄" que vira "⌃" conforme `up` vai de 0 a 1 (menu do chip aberto).
fn paint_flip_chevron(painter: &egui::Painter, c: egui::Pos2, up: f32, color: Color32) {
    let dy = 1.6 * (1.0 - 2.0 * up.clamp(0.0, 1.0));
    let pts = vec![c + Vec2::new(-3.6, -dy), c + Vec2::new(0.0, dy), c + Vec2::new(3.6, -dy)];
    painter.add(egui::Shape::line(pts, Stroke::new(1.4, color)));
}

/// Marca do agente: o anel do app para o Slim; o losango para o agente de teste e para o que
/// sobrou de um programa antigo.
fn paint_agent_mark(painter: &egui::Painter, r: egui::Rect, kind: AgentKind, color: Color32) {
    if kind == AgentKind::Slim {
        paint_logo(painter, r.center(), r.width() * 0.5, color);
    } else {
        paint_glyph(painter, r.expand(3.0), "◇", color);
    }
}

/// Linha de botões de um diálogo, alinhada à direita (o primeiro que entra fica na ponta).
fn button_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
    });
}

/// Anel de foco do teclado (Tab), para quem navega sem mouse.
fn focus_ring(ui: &Ui, resp: &egui::Response, r: egui::Rect, radius: u8, p: &Palette) {
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), CornerRadius::same(radius + 2), Stroke::new(1.5, p.accent), egui::StrokeKind::Outside);
    }
}

/// Texto clicável discreto: clareia ao passar o mouse.
/// Cursor no fim da resposta que está chegando, e o espaço que fica no lugar dele ao piscar.
const CARET: &str = "\u{258D}";
/// O cursor fica aceso enquanto o texto corre e por mais este tempo (s); depois pisca devagar.
const CARET_HOLD_S: f64 = 0.6;
/// Por quanto tempo (s) as ações da resposta ficam à vista depois que o agente termina.
const ACTIONS_SHOWN_S: f32 = 2.0;
/// Depois do "Concluído", quanto o motor do agente pode levar para desligar antes do pedido de fim.
const CLOSING_GRACE: Duration = Duration::from_secs(10);
/// Passos à vista enquanto o agente trabalha (os anteriores ficam em "Mostrar mais").
const KEEP_STEPS: usize = 5;
/// Linhas de raciocínio à vista antes do "Mostrar mais".
const THINKING_ROWS: usize = 2;
/// Quanto tempo (s) o ✓ verde fica no passo que acabou de terminar.
const STEP_FLASH_S: f32 = 0.6;
const CARET_BLINK_HZ: f64 = 0.9;
const CARET_OFF: &str = "\u{2002}";

/// Últimos `max_chars` caracteres do raciocínio em streaming, alinhados a uma quebra de palavra.
fn thinking_tail(text: &str, max_chars: usize) -> (String, bool) {
    let trimmed = text.trim();
    let total = trimmed.chars().count();
    if total <= max_chars {
        return (trimmed.to_string(), false);
    }
    let skip = total - max_chars;
    let byte = trimmed.char_indices().nth(skip).map_or(0, |(b, _)| b);
    let slice = &trimmed[byte..];
    let aligned = slice.find(char::is_whitespace).map_or(slice, |ws| slice[ws..].trim_start());
    let body = if aligned.is_empty() { slice } else { aligned };
    (format!("… {body}"), true)
}

/// "Pensando…" com um brilho que corre pelas letras. Com animações reduzidas, texto parado.
fn shimmer(ui: &mut Ui, text: &str, size: f32, p: &Palette, reduced: bool) {
    if reduced {
        ui.label(RichText::new(text).size(size).color(p.text3));
        return;
    }
    let t = ui.input(|i| i.time) as f32;
    let n = text.chars().count() as f32;
    // O brilho atravessa o texto e some um pouco além das pontas antes de voltar.
    let x = (t * 8.0) % (n + 10.0) - 5.0;
    let font = FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    let mut buf = [0u8; 4];
    for (i, ch) in text.chars().enumerate() {
        let d = i as f32 - x;
        let k = (-d * d / 5.0).exp();
        job.append(ch.encode_utf8(&mut buf), 0.0, egui::TextFormat::simple(font.clone(), p.text3.lerp_to_gamma(p.ink, 0.8 * k)));
    }
    ui.label(job);
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

/// Texto com algarismos tabulares na fonte do texto: cada dígito fica centrado numa célula da
/// largura do mais largo, e contadores que mudam ao vivo não fazem o resto da linha andar. O
/// `LayoutJob` serve tanto para pintar quanto para um `Label` que corta. Devolve também a folga
/// depois do último dígito, que o `LayoutJob` não guarda (não há espaço no fim de um trecho).
pub(crate) fn tabular_job(painter: &egui::Painter, text: &str, font: &FontId, color: Color32) -> (egui::text::LayoutJob, f32) {
    let widths: [f32; 10] = std::array::from_fn(|d| painter.layout_no_wrap(d.to_string(), font.clone(), color).size().x);
    let cell = widths.iter().copied().fold(0.0, f32::max);
    let fmt = egui::TextFormat::simple(font.clone(), color);
    let mut job = egui::text::LayoutJob::default();
    let mut slack = 0.0;
    for (run, digit) in tabular_runs(text) {
        if !digit {
            job.append(run, slack, fmt.clone());
            slack = 0.0;
            continue;
        }
        for (k, d) in run.bytes().enumerate() {
            let half = (cell - widths[(d - b'0') as usize]) / 2.0;
            job.append(&run[k..k + 1], slack + half, fmt.clone());
            slack = half;
        }
    }
    (job, slack)
}

/// Largura que `paint_tabular` vai ocupar.
fn tabular_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    let (job, slack) = tabular_job(painter, text, font, Color32::PLACEHOLDER);
    painter.layout_job(job).size().x + slack
}

/// Trechos seguidos de algarismos e de não algarismos.
fn tabular_runs(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let digit = first.is_ascii_digit();
        let end = rest.find(|c: char| c.is_ascii_digit() != digit).unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        rest = tail;
        Some((run, digit))
    })
}

/// Texto numa linha com algarismos tabulares; devolve a largura ocupada.
fn paint_tabular(painter: &egui::Painter, left_center: egui::Pos2, text: &str, font: &FontId, color: Color32) -> f32 {
    let (job, slack) = tabular_job(painter, text, font, color);
    let g = painter.layout_job(job);
    let w = g.size().x + slack;
    painter.galley(egui::pos2(left_center.x, left_center.y - g.size().y / 2.0), g, color);
    w
}

/// Linha de uma ferramenta: ícone (ou o spinner no lugar dele, enquanto roda), o que fez e,
/// à direita, quanto tempo levou.
/// Um passo do agente como aparece na linha.
struct StepRow<'a> {
    glyph: &'a str,
    /// Verbo apagado: no presente enquanto roda ("Lendo"), no passado depois ("Leu").
    verb: &'a str,
    /// O alvo em mono (o arquivo, o comando).
    target: &'a str,
    /// Alvo que é frase, não código ("2 de 5 feitas"): na fonte do texto.
    prose: bool,
    error: bool,
    running: bool,
    took: &'a str,
    /// Linhas acrescentadas e tiradas (edições).
    stats: Option<(usize, usize)>,
    /// Entrada do passo novo (0→1): sobe 4 px e clareia.
    enter: f32,
    /// Logo depois de terminar (1→0): um ✓ verde que dá lugar ao ícone do passo.
    flash: f32,
    /// Recuo (os passos dentro de um grupo aberto).
    indent: f32,
    /// Um dado curto depois do alvo ("12 resultados").
    note: Option<&'a str>,
    /// Quanto do passo mais demorado do bloco este levou (0 = sem barra).
    share: f32,
    /// É o passo mais demorado do bloco.
    slow: bool,
}

/// Passo do agente: ícone, verbo, alvo, o que mudou (edições) e a duração logo depois do texto.
fn tool_row(ui: &mut Ui, p: &Palette, step: StepRow) -> egui::Response {
    let StepRow { glyph, verb, target, prose, error, running, took, stats, enter, flash, indent, note, share, slow } = step;
    let (slot, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{verb} {target}")));
    // Navegando com o teclado (↑ ↓), o passo em foco fica à vista.
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(slot) {
        return resp;
    }
    let mut r = slot.translate(Vec2::new(0.0, (1.0 - enter) * 4.0));
    r.min.x += indent;
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(slot.union(r)));
    ui.multiply_opacity(enter);
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    if h > 0.0 {
        ui.painter().rect_filled(r, CornerRadius::same(theme::RADIUS_S), p.hover.gamma_multiply(h));
    }
    let x = r.left() + 12.0;
    // Passo que falhou: só o ícone em vermelho (o detalhe vem embaixo); o texto fica legível.
    let color = p.text2.lerp_to_gamma(p.ink, h);
    let icon = egui::pos2(x + 8.0, r.center().y);
    if running {
        // Na cor do texto, como o resto dos passos.
        spinner(ui, icon, 5.0, p.text2);
    } else if error {
        paint_icon(ui.painter(), icon, "fail", 14.0, p.danger);
    } else {
        let ir = egui::Rect::from_center_size(icon, Vec2::splat(16.0));
        paint_glyph(ui.painter(), ir, glyph, color.gamma_multiply(1.0 - flash));
        if flash > 0.0 {
            paint_icon(ui.painter(), icon, "ok", 14.0, p.success.gamma_multiply(flash));
        }
    }
    let verb_c = p.text3.lerp_to_gamma(p.text2, h);
    let mut at = x + 24.0;
    let room = r.right() - 10.0 - at;
    let vr = paint_elided(ui.painter(), egui::pos2(at, r.center().y), verb, FontId::proportional(theme::FS_SMALL), verb_c, room);
    at = vr.right() + 5.0;
    // O tempo e o que mudou ficam reservados no fim; o alvo corta antes deles.
    let font = FontId::proportional(theme::FS_CAPTION);
    let took_w = match (took.is_empty(), running) {
        (true, _) => 0.0,
        (false, true) => tabular_width(ui.painter(), took, &font),
        (false, false) => ui.painter().layout_no_wrap(took.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x,
    };
    let stats_text = stats.filter(|(a, d)| *a > 0 || *d > 0).map(|(a, d)| (format!("+{a}"), format!("−{d}")));
    let stats_w = stats_text.as_ref().map_or(0.0, |(a, d)| {
        ui.painter().layout_no_wrap(format!("{a} {d}"), font.clone(), Color32::PLACEHOLDER).size().x + 10.0
    });
    // A régua dos tempos: uma barra numa coluna fixa antes da coluna dos tempos (alinha de cima a baixo).
    const BAR_W: f32 = 28.0;
    const TIME_COL: f32 = 36.0;
    let ruler = share > 0.0 && !running && took_w > 0.0;
    const RULER_MIN: f32 = 0.34;
    let took_room = if took_w > 0.0 { took_w.max(if ruler { TIME_COL } else { 0.0 }) + 10.0 + if ruler { BAR_W + 8.0 } else { 0.0 } } else { 0.0 };
    let note_g = note.map(|n| ui.painter().layout_no_wrap(format!("· {n}"), font.clone(), p.text3));
    let note_w = note_g.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    if !target.is_empty() {
        let room = r.right() - 10.0 - took_room - stats_w - note_w - at;
        let font = if prose { FontId::proportional(theme::FS_SMALL) } else { FontId::monospace(theme::MONO_SMALL) };
        let tr = paint_elided(ui.painter(), egui::pos2(at, r.center().y), target, font, color, room);
        at = tr.right();
    }
    if let Some((a, d)) = stats_text {
        let ar = ui.painter().text(egui::pos2(at + 10.0, r.center().y), egui::Align2::LEFT_CENTER, a, font.clone(), p.success);
        let dr = ui.painter().text(egui::pos2(ar.right() + 4.0, r.center().y), egui::Align2::LEFT_CENTER, d, font.clone(), p.danger);
        at = dr.right();
    }
    if let Some(g) = note_g {
        let x = at + 8.0;
        at = x + g.size().x;
        ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, p.text3);
    }
    if took_w > 0.0 {
        // Numa coluna encostada à direita (a mesma do raciocínio): os tempos alinham de cima a baixo.
        let pos = egui::pos2((r.right() - 10.0 - took_w).max(at + 10.0), r.center().y);
        if running {
            paint_tabular(ui.painter(), pos, took, &font, p.text3);
        } else {
            // O mais demorado do bloco se destaca um tom acima dos outros.
            let c = if slow { p.text2 } else { p.text3.gamma_multiply(0.8) };
            ui.painter().text(pos, egui::Align2::LEFT_CENTER, took, font, c);
        }
        // Antes do tempo, uma barra do tamanho do passo perto do mais demorado. Abaixo de um terço dele
        // ela viraria um tracinho que lê como hífen: a coluna fica vazia.
        if ruler && (slow || share >= RULER_MIN) {
            let right = r.right() - 10.0 - TIME_COL - 8.0;
            let w = BAR_W * share.min(1.0);
            let bar = egui::Rect::from_min_max(egui::pos2(right - w, r.center().y - 1.5), egui::pos2(right, r.center().y + 1.5));
            ui.painter().rect_filled(bar, CornerRadius::same(2), if slow { p.text3 } else { p.border_strong });
        }
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// A resposta `i` é narração: depois dela, ainda no mesmo turno, o agente deu outro passo ou
/// escreveu de novo. Para no próximo pedido da pessoa (e quase sempre na mensagem seguinte).
fn is_narration(msgs: &[Msg], i: usize) -> bool {
    msgs.iter().skip(i + 1).take_while(|m| !matches!(m, Msg::User { .. })).any(|m| matches!(m, Msg::Tool { .. } | Msg::Thinking { .. } | Msg::Assistant { .. }))
}

/// Guarda uma linha do comando que roda (até 3, sem repetir a anterior).
fn push_tail(tail: &mut Vec<String>, line: &str) {
    let line = line.trim();
    if line.is_empty() || tail.last().is_some_and(|l| l == line) {
        return;
    }
    if tail.len() == 3 {
        tail.remove(0);
    }
    tail.push(elide_chars(line, 200));
}

/// Sequências de 3 ou mais passos terminados, sem erro, do mesmo tipo e seguidos (o raciocínio
/// no meio quebra): (onde começa, quantos). Tarefas ficam de fora (cada uma diz outra coisa).
fn step_runs(steps: &[Msg]) -> Vec<(usize, usize)> {
    let kind = |m: &Msg| match m {
        Msg::Tool { name, output: Some(_), is_error: false, .. } => Some(tool_icon(name).1).filter(|v| v != "Tarefas"),
        _ => None,
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < steps.len() {
        let Some(v) = kind(&steps[k]) else {
            k += 1;
            continue;
        };
        let len = steps[k..].iter().take_while(|m| kind(m).as_deref() == Some(v.as_str())).count();
        if len >= 3 {
            out.push((k, len));
        }
        k += len;
    }
    out
}

/// O que um grupo de passos iguais fez, contado ("6 arquivos", "3 comandos").
fn run_noun(verb: &str, n: usize) -> String {
    match verb {
        "Leu" | "Editou" => plural(n, "arquivo", "arquivos"),
        "Rodou" => plural(n, "comando", "comandos"),
        "Buscou" => plural(n, "busca", "buscas"),
        "Executou programa" => plural(n, "programa", "programas"),
        "Analisou" => plural(n, "análise", "análises"),
        "Chamou" => plural(n, "ferramenta", "ferramentas"),
        _ => plural(n, "vez", "vezes"),
    }
}

/// Quantos resultados uma busca do Slim achou: as linhas de acerto ("12: texto", com ou sem
/// "[padrão N] " antes) ou, numa lista de arquivos, as linhas da lista. `None`: não deu para ler.
fn search_hits(output: &str) -> Option<usize> {
    if output.contains("[no matches") {
        return Some(0);
    }
    let hit = |l: &str| {
        let l = if l.starts_with('[') { l.split_once("] ").map_or(l, |(_, r)| r) } else { l };
        let digits = l.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && l[digits..].starts_with(':')
    };
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let hits = lines.iter().filter(|l| hit(l)).count();
    if hits > 0 {
        return Some(hits);
    }
    // Lista de arquivos (glob, list): as linhas que não são aviso entre colchetes.
    let listed = lines.iter().filter(|l| !l.starts_with('[')).count();
    (listed > 0).then_some(listed)
}

/// Pedido de correção de um passo que falhou: o comando e o fim da saída (até 40 linhas).
fn fix_request_text(target: &str, output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    let tail = lines[lines.len().saturating_sub(40)..].join("\n");
    let what = target.trim_end_matches('…');
    format!("O passo `{what}` falhou:\n```\n{tail}\n```\nVeja o que deu errado e corrija.")
}

/// Pedido de "Pedir para corrigir" (o passo que falhou); quem desenha a conversa manda.
fn fix_request_id() -> Id {
    Id::unique("pedir-para-corrigir")
}

/// Que tipo de erro é, pelo texto: muda a ação que o cartão oferece.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ErrorKind {
    /// Sem login ou chave recusada: conectar o provedor.
    Login,
    /// Limite de uso (429): tentar de novo depois de tantos segundos.
    Limit(u64),
    /// A conversa passou da janela do modelo: resumir.
    Context,
    Other,
}

fn error_kind(text: &str) -> ErrorKind {
    let low = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| low.contains(w));
    // Um código HTTP solto ("401"), não dentro de outro número ("1401").
    let code = |c: &str| {
        low.match_indices(c).any(|(at, _)| {
            let before = low[..at].chars().next_back().is_none_or(|ch| !ch.is_ascii_digit());
            let after = low[at + c.len()..].chars().next().is_none_or(|ch| !ch.is_ascii_digit());
            before && after
        })
    };
    if code("401") || any(&["unauthorized", "invalid api key", "invalid_api_key", "invalid x-api-key", "authentication", "não está conectado", "sem login", "not logged in", "faça login", "token expirado", "expired token"]) {
        return ErrorKind::Login;
    }
    if code("429") || code("529") || any(&["rate limit", "rate_limit", "too many requests", "quota", "limite de uso", "overloaded"]) {
        return ErrorKind::Limit(retry_after_secs(&low).unwrap_or(20));
    }
    if any(&["context length", "context window", "context_length", "maximum context", "too many tokens", "prompt is too long", "janela de contexto"]) {
        return ErrorKind::Context;
    }
    ErrorKind::Other
}

/// O tempo de espera que o provedor pediu ("retry after 30", "try again in 12s"), até 5 min.
fn retry_after_secs(low: &str) -> Option<u64> {
    ["retry after ", "retry-after: ", "retry-after ", "try again in ", "tente de novo em ", "tente novamente em "].iter().find_map(|cue| {
        let rest = &low[low.find(cue)? + cue.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let n: u64 = digits.parse().ok()?;
        // "500ms" não é segundo.
        (!rest[digits.len()..].trim_start().starts_with("ms")).then_some(n.clamp(1, 300))
    })
}

/// O erro para colar numa issue: o texto inteiro, o modelo, quando e a versão do app.
fn error_report(text: &str, model: &str, at_ms: u64, now: u64, offset: i64) -> String {
    let mut out = format!("Erro no Slim Desktop {}\n\n{}\n", env!("CARGO_PKG_VERSION"), text.trim());
    if !model.is_empty() {
        out.push_str(&format!("\nModelo: {model}"));
    }
    if at_ms > 0 {
        out.push_str(&format!("\nQuando: {}, {}", store::day_label(at_ms, now, offset), store::clock(at_ms, offset)));
    }
    out
}

/// A mensagem `i` é onde entra o "Novas mensagens" (que começa em `f`): já passou de `f` ou
/// abre o bloco de passos onde `f` cai.
fn starts_new(msgs: &[Msg], i: usize, f: usize) -> bool {
    f <= i || msgs.get(i..=f).is_some_and(|run| run.iter().all(|m| matches!(m, Msg::Tool { .. } | Msg::Thinking { .. })))
}

/// "Novas mensagens": um divisor na cor de destaque, no lugar onde a pessoa parou de ler.
fn new_separator(ui: &mut Ui, p: &Palette) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Novas mensagens"));
    let g = ui.painter().layout_no_wrap("Novas mensagens".into(), theme::medium(theme::FS_CAPTION), p.accent);
    let y = r.center().y;
    let line = Stroke::new(1.0, p.accent.gamma_multiply(0.5));
    ui.painter().hline(r.left()..=r.right() - g.size().x - 12.0, y, line);
    ui.painter().galley(egui::pos2(r.right() - g.size().x, y - g.size().y / 2.0), g, p.accent);
}

/// Resposta longa o bastante para ganhar índice e "Recolher": mais de 60 linhas ou 24 blocos.
fn long_reply(text: &str, blocks: &[MdBlock]) -> bool {
    blocks.len() > 24 || text.lines().count() > 60
}

/// Até onde vai uma resposta recolhida: antes do segundo título ou nos 6 primeiros blocos.
fn fold_cut(blocks: &[MdBlock]) -> usize {
    let second_head = blocks.iter().enumerate().filter(|(_, b)| matches!(b, MdBlock::Heading(_))).nth(1).map(|(k, _)| k);
    second_head.unwrap_or(6).clamp(1, 6).min(blocks.len())
}

/// Onde `markdown_lite_blocks` anota a altura de cada título, quando alguém pediu.
fn heading_sink_id() -> Id {
    Id::unique("titulos-anotados")
}

/// Quando a resposta `i` terminou de chegar: a hora do que veio logo depois dela no mesmo turno
/// (um passo, o raciocínio, a linha do fim). A resposta não guarda a própria hora.
fn reply_time(msgs: &[Msg], i: usize) -> Option<u64> {
    msgs.iter().skip(i + 1).take_while(|m| !matches!(m, Msg::User { .. })).find_map(|m| match m {
        Msg::Tool { started_ms: at, .. } | Msg::Thinking { at_ms: at, .. } | Msg::Status { at_ms: at, .. } if *at > 0 => Some(*at),
        _ => None,
    })
}

/// "às 14:32" no mesmo dia; "ontem, 14:32" (ou a data) antes.
fn when_label(at: u64, now: u64, offset: i64) -> String {
    let clock = store::clock(at, offset);
    if store::local_day(at, offset) == store::local_day(now, offset) { format!("às {clock}") } else { format!("{}, {clock}", store::day_label(at, now, offset).to_lowercase()) }
}

/// O pedido `i` foi com outro modelo que o pedido anterior (os dois com modelo): o nome do novo.
fn model_switch(msgs: &[Msg], i: usize) -> Option<&str> {
    let Msg::User { model, .. } = msgs.get(i)? else { return None };
    if model.is_empty() {
        return None;
    }
    let before = msgs[..i].iter().rev().find_map(|m| match m {
        Msg::User { model, .. } if !model.is_empty() => Some(model.as_str()),
        _ => None,
    })?;
    (before != model).then_some(model.as_str())
}

/// Começo de uma mensagem longa da pessoa (10 linhas ou 700 letras, cortando num espaço), ou
/// `None` se ela cabe inteira: só recolhe quando sobra bastante para esconder.
fn user_preview(text: &str) -> Option<&str> {
    const LINES: usize = 10;
    const CHARS: usize = 700;
    if text.lines().count() <= LINES + 4 && text.chars().count() <= CHARS + 300 {
        return None;
    }
    let mut end = text.match_indices('\n').nth(LINES - 1).map_or(text.len(), |(b, _)| b);
    if let Some((b, _)) = text.char_indices().nth(CHARS)
        && b < end
    {
        // Sem partir uma palavra, se houver um espaço perto.
        end = text[..b].rfind(char::is_whitespace).filter(|&w| b - w < 60).unwrap_or(b);
    }
    Some(text[..end].trim_end())
}

/// O que foi junto com a mensagem (o aviso "Foi junto com a mensagem:"), item por item: o nome
/// curto, a linha inteira (para a dica) e se é a saída de um comando.
fn attachment_items(text: &str) -> Option<Vec<(String, String, bool)>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "Foi junto com a mensagem:" {
        return None;
    }
    let items: Vec<(String, String, bool)> = lines
        .filter_map(|l| l.trim().strip_prefix("• "))
        .map(|item| match item.strip_prefix("a saída de ") {
            Some(cmd) => (elide_chars(cmd, 40), item.to_string(), true),
            None => {
                let path = item.split(" (").next().unwrap_or(item);
                (path.rsplit('/').next().unwrap_or(path).to_string(), item.to_string(), false)
            }
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Etiqueta de um anexo: ícone e nome, numa borda leve.
fn attachment_chip(ui: &mut Ui, p: &Palette, glyph: &str, name: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(name.to_owned(), FontId::proportional(theme::FS_SMALL), p.text2);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 32.0, 24.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Anexo: {name}")));
    ui.painter().rect_stroke(r, CornerRadius::same(theme::RADIUS_S), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    paint_icon(ui.painter(), egui::pos2(r.left() + 14.0, r.center().y), glyph, 12.0, p.text3);
    ui.painter().galley(egui::pos2(r.left() + 24.0, r.center().y - g.size().y / 2.0), g, p.text2);
    resp
}

/// Linha que não é o fim do turno: o que foi junto com a mensagem ou o aviso de um job.
fn is_aside(text: &str) -> bool {
    job_notice(text).is_some() || attachment_items(text).is_some()
}

/// Marca, no endereço de um link do texto, um arquivo do projeto (não sai de dentro do app).
const FILE_LINK: &str = "\u{0}arquivo:";

/// Pedido para abrir um arquivo no painel (de um `caminho` no texto ou de um bloco de código);
/// quem desenha a conversa atende.
fn file_request_id() -> Id {
    Id::unique("abrir-arquivo-do-texto")
}

/// O `código` é um caminho de arquivo ("src/app.rs", "Cargo.toml", "src/a.rs:42"): devolve o
/// caminho sem a linha. Precisa de uma barra ou de uma extensão conhecida ("self.store" não é).
fn file_ref(code: &str) -> Option<&str> {
    const EXTS: [&str; 30] = [
        "rs", "toml", "md", "json", "lock", "ts", "tsx", "js", "jsx", "mjs", "py", "go", "swift", "kt", "java", "c", "h", "cpp", "hpp", "css", "scss", "html", "sh", "yaml", "yml", "txt", "sql", "rb", "php", "vue",
    ];
    let s = code.trim();
    if s.is_empty() || s.len() > 200 || s.contains("://") || !s.chars().all(|c| c.is_alphanumeric() || "/._-@+:".contains(c)) {
        return None;
    }
    // Sem o ":42" (ou ":42:7") do fim.
    let mut path = s;
    for _ in 0..2 {
        if let Some((head, n)) = path.rsplit_once(':')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            path = head;
        }
    }
    if path.contains(':') || path.ends_with('/') || path.starts_with('@') {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    let ext_ok = EXTS.contains(&ext.to_ascii_lowercase().as_str());
    let looks = !stem.is_empty() && (ext_ok || (path.contains('/') && (1..=6).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())));
    looks.then_some(path)
}

/// A linha de informação de um bloco de código ("rust", "rust:src/app.rs", "src/app.rs"): a
/// linguagem e o arquivo, se vier um.
fn code_info(info: &str) -> (&str, Option<&str>) {
    let info = info.trim();
    if let Some((lang, path)) = info.split_once(':')
        && let Some(f) = file_ref(path)
    {
        return (lang, Some(f));
    }
    match file_ref(info) {
        Some(f) => (f.rsplit('.').next().unwrap_or(""), Some(f)),
        None => (info, None),
    }
}

/// O que dizer embaixo de um passo que falhou, sem abri-lo: o código de saída do shell
/// ("exit 1") e a linha que explica. Procura primeiro uma linha de erro (no stderr, depois no
/// resto); sem nenhuma, fica a última do stderr ou a primeira de uma mensagem solta.
/// `failure_line` de um passo. O programa do modo Code que falhou abre com um recado para o
/// modelo ("codemode failed after N tool call(s); …"): a linha que explica é o erro depois dele,
/// como o terminal mostra.
fn step_failure(name: &str, output: &str) -> (Option<String>, Option<String>) {
    if name == "codemode" {
        let why = slim_tui::api::tool_output_preview(name, output);
        let why = why.trim();
        return (None, (!why.is_empty()).then(|| elide_chars(why, 200)));
    }
    failure_line(output)
}

/// O que o programa do modo Code devolveu, curto, para a linha dele: o `return` ou, se ele não
/// devolveu nada, a primeira linha do console (a prévia do terminal). Nada com "null" ou vazio.
fn program_note(output: &str) -> Option<String> {
    let preview = slim_tui::api::tool_output_preview("codemode", output);
    let preview = preview.trim();
    (!matches!(preview, "" | "null" | "undefined")).then(|| elide_chars(preview, 60))
}

fn failure_line(output: &str) -> (Option<String>, Option<String>) {
    #[derive(PartialEq)]
    enum Part { Loose, Out, Err }
    let mut lines = output.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
    let code = lines
        .next_if(|l| l.strip_prefix("exit ").is_some_and(|n| n.trim_start_matches('-').parse::<u32>().is_ok()))
        .map(str::to_string);
    let mut part = Part::Loose;
    let (mut loose, mut out, mut err) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        // "stderr:" pode vir colado na última linha do stdout.
        let (body, next) = match line {
            "stdout:" => ("", Some(Part::Out)),
            "stderr:" => ("", Some(Part::Err)),
            l if l.ends_with("stderr:") => (l.trim_end_matches("stderr:").trim_end(), Some(Part::Err)),
            l => (l, None),
        };
        if !body.is_empty() && !body.starts_with("capture_complete=") {
            match part {
                Part::Loose => loose.push(body),
                Part::Out => out.push(body),
                Part::Err => err.push(body),
            }
        }
        if let Some(n) = next {
            part = n;
        }
    }
    // "erro" pega "error" também.
    const MARKS: [&str; 8] = ["erro", "fatal", "panic", "failed", "falhou", "denied", "not found", "err!"];
    let is_error = |l: &str| {
        let low = l.to_lowercase();
        MARKS.iter().any(|m| low.contains(m))
    };
    let why = err
        .iter()
        .find(|l| is_error(l))
        .or_else(|| loose.iter().find(|l| is_error(l)))
        .or_else(|| out.iter().find(|l| is_error(l)))
        .or_else(|| err.last())
        .or_else(|| loose.first())
        .or_else(|| out.last())
        .map(|l| elide_chars(l, 200));
    (code, why)
}

/// Aviso de um comando que o agente deixou em segundo plano, como o Slim manda ("shell-183 ·
/// falhou · exit 1 · 4s").
struct JobNotice<'a> {
    id: &'a str,
    /// Como terminou, com o código se não foi zero ("falhou · exit 1").
    outcome: String,
    secs: Option<u64>,
    failed: bool,
}

fn job_notice(text: &str) -> Option<JobNotice<'_>> {
    let text = text.trim();
    if text.contains('\n') {
        return None;
    }
    let mut parts: Vec<&str> = text.split(" · ").collect();
    let id = parts.first().copied().filter(|id| id.strip_prefix("shell-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))?;
    let secs = parts.last().and_then(|t| t.strip_suffix('s')).and_then(|n| n.parse::<u64>().ok());
    if secs.is_some() {
        parts.pop();
    }
    let outcome = parts.get(1..).filter(|rest| !rest.is_empty())?.join(" · ");
    let failed = ["falhou", "perdido", "interrompido"].iter().any(|s| outcome.starts_with(s));
    Some(JobNotice { id, outcome, secs, failed })
}

/// O status `i` leva o cartão de mudanças do turno: ele está no bloco de status que fecha o
/// turno (só status até o próximo pedido) e é o "Concluído" desse bloco ou, sem um, o primeiro
/// que não é erro nem aviso (e, sem nenhum desses, o primeiro erro). Com o agente ainda rodando, só o "Concluído" leva: um aviso no
/// meio do turno não vira o cabeçalho do cartão.
fn hosts_changes_card(msgs: &[Msg], i: usize, running: bool) -> bool {
    let fits = |m: &Msg| matches!(m, Msg::Status { text, is_error: false, .. } if !is_aside(text));
    let err = |m: &Msg| matches!(m, Msg::Status { is_error: true, .. });
    if !msgs.get(i).is_some_and(|m| fits(m) || err(m)) {
        return false;
    }
    let is_status = |m: &&Msg| matches!(m, Msg::Status { .. });
    let end = i + msgs[i..].iter().take_while(is_status).count();
    if msgs.get(end).is_some_and(|m| !matches!(m, Msg::User { .. })) {
        return false;
    }
    let begin = i - msgs[..i].iter().rev().take_while(is_status).count();
    let run = &msgs[begin..end];
    let done = run.iter().position(|m| fits(m) && matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído")));
    match done {
        Some(k) => begin + k == i,
        None if running && end == msgs.len() => false,
        // Sem um fim que não seja erro, o erro leva: os arquivos mudados não somem.
        None => run.iter().position(fits).or_else(|| run.iter().position(err)).is_some_and(|k| begin + k == i),
    }
}

/// Quanto um passo levou, a partir de 1 s: abaixo disso ("0,1 s") é ruído em quase toda linha.
fn step_took(started_ms: u64, end_ms: u64) -> String {
    match end_ms.checked_sub(started_ms) {
        Some(d) if started_ms > 0 && d >= 1000 => fmt_ms(d),
        _ => String::new(),
    }
}

/// Título do bloco de passos. Sem tempo para dizer (menos de 1 s), só a contagem; sem passo de
/// ferramenta, o bloco foi só raciocínio.
fn work_title(active: bool, secs: Option<u64>, tools: usize, doing: Option<&str>) -> String {
    let secs = secs.filter(|s| *s > 0);
    match (active, secs, doing) {
        (true, Some(s), Some(a)) => format!("Trabalhando há {}: {a}", fmt_secs(s)),
        (true, Some(s), None) => format!("Trabalhando há {}", fmt_secs(s)),
        (true, None, Some(a)) => format!("Trabalhando: {a}"),
        (true, None, None) => "Trabalhando…".to_string(),
        (false, Some(s), _) if tools == 0 => format!("Pensou por {}", fmt_secs(s)),
        (false, None, _) if tools == 0 => "Pensou".to_string(),
        (false, Some(s), _) => format!("Trabalhou por {}, {}", fmt_secs(s), plural(tools, "passo", "passos")),
        (false, None, _) => plural(tools, "passo", "passos"),
    }
}

fn text_link(ui: &mut Ui, text: &str, size: f32, p: &Palette) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    ui.painter().galley(r.min, galley, p.text3.lerp_to_gamma(p.ink, h));
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// O que vem antes do nome numa linha de lista: um ícone ou o código do git colorido.
enum Lead<'a> {
    Icon(&'a str),
    /// Ícone na cor do tipo de arquivo.
    Tinted(&'a str, Color32),
    Code(&'a str, Color32),
}

/// Ícone da linha no painel do projeto conforme pasta ou extensão.
fn ws_file_icon(name: &str, is_dir: bool, open: bool) -> &'static str {
    if is_dir {
        return if open { "📂" } else { "📁" };
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "json" | "toml" | "yaml" | "yml" | "ini" | "env" | "lock" => "⚙",
        "sh" | "bash" | "zsh" | "fish" | "ps1" => ">_",
        "html" | "htm" | "css" | "scss" | "svg" => "🌐",
        _ => "📄",
    }
}

/// O tom do tipo de arquivo (um dos oito da paleta), para o ícone dele no painel. None nos tipos
/// sem tom próprio, que ficam na cor do texto.
fn ws_file_tone(name: &str, p: &Palette) -> Option<Color32> {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let n = match ext.as_str() {
        "swift" | "kt" | "java" | "go" | "c" | "h" | "cpp" | "hpp" | "cs" | "rb" => 0,
        "rs" => 1,
        "json" | "jsonc" | "toml" | "yaml" | "yml" | "ini" | "env" | "lock" => 2,
        "py" | "sh" | "bash" | "zsh" | "fish" | "ps1" => 3,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" => 4,
        "md" | "mdx" | "txt" | "rst" => 5,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "icns" | "pdf" => 6,
        "html" | "htm" | "css" | "scss" | "svg" | "vue" | "svelte" => 7,
        _ => return None,
    };
    Some(theme::hue(n, p))
}

/// O que vem antes do nome de um arquivo no painel: o ícone, na cor do tipo quando ele tem uma.
fn ws_file_lead<'a>(name: &str, is_dir: bool, open: bool, p: &Palette) -> Lead<'a> {
    let icon = ws_file_icon(name, is_dir, open);
    match (is_dir, ws_file_tone(name, p)) {
        (false, Some(c)) => Lead::Tinted(icon, c),
        _ => Lead::Icon(icon),
    }
}

/// Caixa de filtro compacto compartilhada entre as abas Arquivos e Mudanças.
fn ws_filter_box(ui: &mut Ui, p: &Palette, id: Id, query: &mut String, hint: &str) {
    let focused = ui.memory(|m| m.has_focus(id));
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .stroke(Stroke::new(1.0, if focused { p.border_strong } else { p.border }))
        .inner_margin(Margin { left: 8, right: 4, top: 0, bottom: 0 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (ir, _) = ui.allocate_exact_size(Vec2::new(13.0, 26.0), Sense::hover());
                paint_icon(ui.painter(), ir.center(), "⌕", 13.0, if focused { p.ink } else { p.text3 });
                let clear_w = if query.is_empty() { 4.0 } else { 26.0 };
                ui.add(
                    TextEdit::singleline(query)
                        .id(id)
                        .hint_text(RichText::new(hint).color(p.text3))
                        .frame(egui::Frame::NONE)
                        .desired_width((ui.available_width() - clear_w).max(40.0))
                        .min_size(Vec2::new(0.0, 26.0))
                        .font(FontId::proportional(theme::FS_SMALL))
                        .align(egui::Align2::LEFT_CENTER),
                );
                if !query.is_empty() && icon_button(ui, "✕", "Limpar filtro", p).clicked() {
                    query.clear();
                }
            });
        });
}

/// Divisória arrastável do painel dividido do projeto (duplo clique restaura 36%).
fn ws_split_handle(ui: &mut Ui, p: &Palette, h: f32, left_w: f32, total: f32, frac: &mut f32) {
    let (sep, drag) = ui.allocate_exact_size(Vec2::new(7.0, h), Sense::click_and_drag());
    let active = drag.hovered() || drag.dragged();
    let line_c = if active { p.border_strong } else { p.border };
    ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(if active { 2.0 } else { 1.0 }, line_c));
    if drag.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if drag.dragged() {
        *frac = ((left_w + drag.drag_delta().x) / total).clamp(0.22, 0.60);
    }
    if drag.double_clicked() {
        *frac = 0.36;
    }
}

/// Bloco de saída de comando no terminal do painel (sem barra de copiar duplicada).
fn terminal_output_block(ui: &mut Ui, text: &str, failed: bool, p: &Palette) {
    let stroke = if failed { p.danger.gamma_multiply(0.55) } else { p.border };
    egui::Frame::new().fill(p.code_bg).stroke(Stroke::new(1.0, stroke)).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let job = code_job(text, "", p);
        egui::ScrollArea::horizontal().id_salt(ui.next_auto_id()).auto_shrink([false, true]).show(ui, |ui| {
            egui::Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| ui.add(egui::Label::new(job).extend().selectable(true)));
        });
    });
}

/// Linha das listas do painel do projeto (arquivos, mudanças): reserva margem opcional à direita
/// (`trail`) para marcadores git, opcionalmente destaca a busca (`query`) e corta caminhos no meio.
/// `tint` pinta o nome (o arquivo mudado, na cor da letra do git).
#[allow(clippy::too_many_arguments)]
fn list_row_with(ui: &mut Ui, p: &Palette, indent: f32, lead: Lead, text: &str, query: Option<&str>, middle_path: bool, trail: f32, selected: bool, tint: Option<Color32>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, text));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let bg = if selected { p.highlight } else { p.hover.gamma_multiply(h) };
    if bg.a() > 0 {
        ui.painter().rect_filled(r, CornerRadius::same(theme::RADIUS_S), bg);
    }
    let x = r.left() + 8.0 + indent;
    let color = match tint {
        Some(c) => c,
        None if selected => p.ink,
        None => p.text2.lerp_to_gamma(p.ink, h),
    };
    match lead {
        Lead::Icon(g) => paint_glyph(ui.painter(), egui::Rect::from_center_size(egui::pos2(x + 8.0, r.center().y), Vec2::splat(16.0)), g, color),
        Lead::Tinted(g, c) => paint_glyph(ui.painter(), egui::Rect::from_center_size(egui::pos2(x + 8.0, r.center().y), Vec2::splat(16.0)), g, c),
        Lead::Code(code, c) => {
            ui.painter().text(egui::pos2(x + 8.0, r.center().y), egui::Align2::CENTER_CENTER, code, FontId::monospace(theme::MONO), c);
        }
    }
    let font = FontId::proportional(theme::FS_SMALL);
    let max_w = (r.right() - 8.0 - trail - (x + 24.0)).max(24.0);
    let pos = egui::pos2(x + 24.0, r.center().y);
    if let Some(q) = query.filter(|s| !s.is_empty()) {
        let shown = if middle_path { elide_path(text, |t| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= max_w) } else { text.to_string() };
        paint_match(ui.painter(), pos, &shown, q, font, color, search_mark(p), max_w);
    } else if middle_path {
        let shown = elide_path(text, |t| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= max_w);
        paint_elided(ui.painter(), pos, &shown, font, color, max_w);
    } else {
        paint_elided(ui.painter(), pos, text, font, color, max_w);
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// Texto de uma linha, cortado com "…" na largura dada (medida real, não estimada).
/// `left_center` é o meio da borda esquerda; devolve o retângulo ocupado.
fn paint_elided(painter: &egui::Painter, left_center: egui::Pos2, text: &str, font: FontId, color: Color32, max_w: f32) -> egui::Rect {
    // A cor vai na hora de pintar: o mesmo texto com outra cor (passar o mouse, tema) reaproveita
    // a galley guardada em vez de montar outra a cada quadro.
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    let galley = painter.layout_job(job);
    let rect = egui::Rect::from_min_size(left_center - Vec2::new(0.0, galley.size().y / 2.0), galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

/// A conversa em Markdown, para colar em outro lugar: título, mensagens da pessoa e do agente
/// e as linhas de status. Os passos do agente (ferramentas, raciocínio) ficam de fora.
fn conversation_markdown(s: &store::Session) -> String {
    let mut out = format!("# {}\n", s.title.trim());
    for m in &s.messages {
        match m {
            Msg::User { text, .. } => out.push_str(&format!("\n## Você\n\n{}\n", text.trim())),
            Msg::Assistant { text } => out.push_str(&format!("\n## Agente\n\n{}\n", text.trim())),
            Msg::Status { text, .. } => out.push_str(&format!("\n_{}_\n", text.trim())),
            Msg::Tool { .. } | Msg::Thinking { .. } => {}
        }
    }
    out
}

/// Onde `q` aparece em `text`, sem diferenciar maiúsculas (posições em bytes de `text`).
/// Só procura quando a versão minúscula tem o mesmo tamanho; senão as posições não batem.
fn match_range(text: &str, q: &str) -> Option<std::ops::Range<usize>> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let start = lower.find(&q)?;
    let end = start + q.len();
    (text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(start..end)
}

/// Principal (ou de apagar) desligado: a forma cheia do principal, só apagada e sem contorno
/// (com borda ele virava um botão secundário comum). Fundo, contorno e texto.
fn disabled_solid(p: &Palette) -> (Color32, Color32, Color32) {
    (p.ink.gamma_multiply(if p.dark { 0.10 } else { 0.07 }), Color32::TRANSPARENT, p.text3)
}

/// Fundo do trecho que bate com a busca: um cinza da própria tinta, sem cor de destaque.
fn search_mark(p: &Palette) -> Color32 {
    p.ink.gamma_multiply(if p.dark { 0.18 } else { 0.11 })
}

/// Como `paint_elided`, com o trecho buscado (`q`) com fundo marcado.
#[allow(clippy::too_many_arguments)]
fn paint_match(painter: &egui::Painter, left_center: egui::Pos2, text: &str, q: &str, font: FontId, color: Color32, mark: Color32, max_w: f32) -> egui::Rect {
    let Some(m) = match_range(text, q) else { return paint_elided(painter, left_center, text, font, color, max_w) };
    let plain = egui::TextFormat { font_id: font.clone(), color: Color32::PLACEHOLDER, ..Default::default() };
    let marked = egui::TextFormat { background: mark, ..plain.clone() };
    let mut job = egui::text::LayoutJob::default();
    job.append(&text[..m.start], 0.0, plain.clone());
    job.append(&text[m.clone()], 0.0, marked);
    job.append(&text[m.end..], 0.0, plain);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    let galley = painter.layout_job(job);
    let rect = egui::Rect::from_min_size(left_center - Vec2::new(0.0, galley.size().y / 2.0), galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

/// Nome curto para a sidebar: primeiro e último nome ("Ana Maria Souza Lima" → "Ana Lima").
fn short_name(full: &str) -> String {
    let words: Vec<&str> = full.split_whitespace().collect();
    match words.as_slice() {
        [] => String::new(),
        [first, .., last] if words.len() > 2 => format!("{first} {last}"),
        _ => words.join(" "),
    }
}

/// Item de menu com ícone à esquerda e atalho (ou nada) à direita.
fn menu_item(ui: &mut Ui, p: &Palette, glyph: &str, label: &str, keys: &str) -> egui::Response {
    let keys = fmt_keys(keys);
    MenuRow { lead: Some((glyph, p.text2)), title: label, trailing: &keys, ..MenuRow::default() }.show(ui, p)
}

/// Item de menu que apaga algo: ícone e texto em vermelho.
fn menu_danger(ui: &mut Ui, p: &Palette, glyph: &str, label: &str) -> egui::Response {
    MenuRow { lead: Some((glyph, p.danger)), title: label, danger: true, ..MenuRow::default() }.show(ui, p)
}

/// Seta "›" que gira até "⌄" conforme `open` vai de 0 a 1 (mesmo desenho do chevron Lucide a 14 px).
fn paint_chevron(painter: &egui::Painter, c: egui::Pos2, open: f32, color: Color32) {
    painter.line(chevron_points(c, open).to_vec(), Stroke::new(1.3, color));
}

fn chevron_points(c: egui::Pos2, open: f32) -> [egui::Pos2; 3] {
    let rot = egui::emath::Rot2::from_angle(open.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2);
    [Vec2::new(-1.75, -3.5), Vec2::new(1.75, 0.0), Vec2::new(-1.75, 3.5)].map(|v| c + rot * v)
}

/// Botão redondo do campo de mensagem (enviar / parar). Apagado quando não há o que enviar;
/// cresce um pouco ao passar o mouse e encolhe ao pressionar.
fn round_button(ui: &mut Ui, glyph: &str, tip: &str, p: &Palette, enabled: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let on = anim(ui, resp.id.with("on"), enabled);
    let h = anim(ui, resp.id.with("hover"), enabled && resp.hovered());
    let down = enabled && resp.is_pointer_button_down_on();
    let radius = theme::CONTROL_H / 2.0 - if down { 1.0 } else { 0.0 };
    // Apagado: um disco discreto com a seta fraca, claramente "ainda não". Pronto: cheio na cor do texto.
    let off = p.ink.gamma_multiply(if p.dark { 0.09 } else { 0.07 });
    let ready = p.ink.lerp_to_gamma(p.page, 0.14 * h);
    ui.painter().circle_filled(r.center(), radius, off.lerp_to_gamma(ready, on));
    paint_glyph(ui.painter(), r, glyph, p.text3.lerp_to_gamma(p.page, on));
    if resp.has_focus() {
        ui.painter().circle_stroke(r.center(), radius + 3.0, Stroke::new(1.5, p.accent));
    }
    resp.on_hover_text(tip)
}

fn spinner(ui: &mut Ui, center: egui::Pos2, radius: f32, color: Color32) {
    use std::f32::consts::TAU;
    const CYCLE_S: f64 = 1.4;
    const REACH: f32 = 0.75;
    // Arco que estica e encolhe enquanto gira: a ponta corre na primeira metade do ciclo, a cauda
    // alcança na segunda; cada ciclo começa onde o outro parou (o giro não salta).
    let t = ui.input(|i| i.time);
    let (laps, cycle) = ((t / CYCLE_S).floor() as f32, (t / CYCLE_S).fract() as f32);
    let ease = egui::emath::easing::cubic_in_out;
    let base = t as f32 * 2.2 + laps * REACH * TAU;
    let (tail, head) = (base + ease((cycle * 2.0 - 1.0).max(0.0)) * REACH * TAU, base + (0.06 + ease((cycle * 2.0).min(1.0)) * REACH) * TAU);
    let steps = 24;
    let at = |a: f32| center + Vec2::new(a.cos(), a.sin()) * radius;
    let pts: Vec<egui::Pos2> = (0..=steps).map(|k| at(tail + (head - tail) * k as f32 / steps as f32)).collect();
    let width = 1.6;
    ui.painter().add(egui::Shape::line(pts, Stroke::new(width, color)));
    // Pontas redondas.
    ui.painter().circle_filled(at(tail), width / 2.0, color);
    ui.painter().circle_filled(at(head), width / 2.0, color);
    ui.ctx().request_repaint_after(Duration::from_millis(16));
}

fn spinner_inline(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    spinner(ui, r.center(), 5.0, p.accent);
}

/// Bloco de código. Com `copy: Some(lang)` ganha uma faixa no alto com a linguagem e o botão de
/// copiar; `None` desenha só o código (onde já há outro botão de copiar, como na saída das
/// ferramentas). Linhas longas rolam na horizontal em vez de quebrar; blocos muito longos recolhem.
fn code_block(ui: &mut Ui, text: &str, copy: Option<&str>, p: &Palette) {
    const COLLAPSE_AT: usize = 28;
    const PREVIEW_LINES: usize = 20;
    // "```rust:src/app.rs" (ou só "```src/app.rs"): a linguagem e o arquivo de onde o trecho veio.
    let (lang, file) = code_info(copy.unwrap_or(""));
    let base_id = ui.next_auto_id();
    let wrap_id = base_id.with("quebra-linhas");
    let exp_id = base_id.with("expandido");
    let mut wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);
    let total_lines = text.lines().count();
    let can_fold = total_lines > COLLAPSE_AT;
    let mut expanded = ui.data(|d| d.get_temp::<bool>(exp_id)).unwrap_or(false);
    let shown_text: std::borrow::Cow<'_, str> = if can_fold && !expanded {
        let mut end = 0usize;
        for (idx, line) in text.split_inclusive('\n').enumerate() {
            end += line.len();
            if idx + 1 >= PREVIEW_LINES {
                break;
            }
        }
        std::borrow::Cow::Borrowed(text[..end].trim_end_matches('\n'))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    egui::Frame::new().fill(p.code_bg).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        if copy.is_some() {
            let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), CODE_BAR_H), Sense::hover());
            ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.border));
            let name = if lang.is_empty() { "código" } else { lang };
            let name = if total_lines > 1 { format!("{name} · {total_lines} linhas") } else { name.to_string() };
            ui.painter().text(bar.left_center() + Vec2::new(10.0, 0.0), egui::Align2::LEFT_CENTER, name, FontId::proportional(theme::FS_CAPTION), p.text3);
            let mut slot = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(4.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
            slot.spacing_mut().item_spacing.x = 2.0;
            if icon_link(&mut slot, "⧉", "Copiar", p).on_hover_text("Copiar conteúdo").clicked() {
                ui.ctx().copy_text(text.to_owned());
            }
            // A quebra só aparece quando alguma linha não cabe (ou já está quebrando).
            let font = FontId::monospace(theme::FS_SMALL);
            let longest = shown_text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
            let cell = slot.painter().layout_no_wrap("0".repeat(10), font, Color32::PLACEHOLDER).size().x / 10.0;
            if (wrap || longest as f32 * cell + 20.0 > bar.width()) && icon_link(&mut slot, "☰", if wrap { "Rolar" } else { "Quebrar" }, p).on_hover_text(if wrap { "Rolar linhas longas de lado" } else { "Quebrar linhas longas" }).clicked() {
                wrap = !wrap;
                ui.data_mut(|d| d.insert_temp(wrap_id, wrap));
            }
            if let Some(cmd) = shell_command(lang, text)
                && icon_link(&mut slot, ">_", "Terminal", p).on_hover_text("Leva o comando ao terminal do projeto; Enter roda").clicked()
            {
                ui.data_mut(|d| d.insert_temp(terminal_request_id(), cmd));
            }
            if let Some(f) = file
                && icon_link(&mut slot, "↗", "Abrir", p).on_hover_text(format!("Abrir {f} no painel")).clicked()
            {
                ui.data_mut(|d| d.insert_temp(file_request_id(), f.to_string()));
            }
        }
        let mut job = code_job(&shown_text, lang, p);
        // Bloco da resposta com 5 linhas ou mais: números numa calha à esquerda, fora da rolagem
        // de lado e da seleção (copiar leva só o código). Quebrando linhas, a contagem não alinha.
        let rows = shown_text.lines().count();
        if wrap {
            egui::Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                job.wrap.max_width = ui.available_width();
                ui.add(egui::Label::new(job).wrap().selectable(true));
            });
        } else if copy.is_some() && rows >= CODE_NUMBERS_FROM {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                egui::Frame::new().inner_margin(Margin { left: 10, right: 0, top: 8, bottom: 8 }).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(line_numbers(rows)).font(FontId::monospace(theme::FS_SMALL)).color(p.text3.gamma_multiply(0.7))).selectable(false));
                });
                egui::ScrollArea::horizontal().id_salt(base_id.with("h")).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Frame::new().inner_margin(Margin { left: 12, right: 10, top: 8, bottom: 8 }).show(ui, |ui| ui.add(egui::Label::new(job).extend().selectable(true)));
                });
            });
        } else {
            egui::ScrollArea::horizontal().id_salt(base_id.with("h")).auto_shrink([false, true]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| ui.add(egui::Label::new(job).extend().selectable(true)));
            });
        }
        if can_fold {
            let (foot, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
            ui.painter().hline(foot.x_range(), foot.top() + 0.5, Stroke::new(1.0, p.border));
            let label = if expanded { "Recolher".to_string() } else { format!("Mostrar todas as {total_lines} linhas") };
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(Vec2::new(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
            if text_link(&mut inner, &label, theme::FS_CAPTION, p).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                expanded = !expanded;
                ui.data_mut(|d| d.insert_temp(exp_id, expanded));
            }
        }
    });
}

/// Pedido de um bloco de código para levar um comando ao terminal do painel (o app atende
/// depois de desenhar a conversa).
fn terminal_request_id() -> Id {
    Id::unique("levar-comando-ao-terminal")
}

/// O comando de um bloco de shell, pronto para o campo do terminal (de uma linha só): sem o
/// "$ " do prompt, sem comentários e com as linhas que terminam em barra invertida juntas. Quando o bloco mostra
/// prompts "$ ", só essas linhas são comando (o resto é saída). None quando não é shell, está
/// vazio ou tem mais de um comando.
fn shell_command(lang: &str, text: &str) -> Option<String> {
    let lang = lang.trim().to_ascii_lowercase();
    if !matches!(lang.as_str(), "bash" | "sh" | "shell" | "zsh" | "fish" | "console" | "terminal") {
        return None;
    }
    let prompts = lang == "console" || text.lines().any(|l| l.trim_start().starts_with("$ "));
    let mut cmds: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        let l = line.trim();
        let l = if cur.is_empty() {
            match l.strip_prefix("$ ") {
                Some(c) => c.trim(),
                None if prompts || l.is_empty() || l.starts_with('#') => continue,
                None => l,
            }
        } else {
            l
        };
        match l.strip_suffix('\\') {
            Some(head) => {
                cur.push_str(head.trim_end());
                cur.push(' ');
            }
            None => {
                cur.push_str(l);
                cmds.push(std::mem::take(&mut cur).trim().to_string());
            }
        }
    }
    if !cur.trim().is_empty() {
        cmds.push(cur.trim().to_string());
    }
    cmds.retain(|c| !c.is_empty());
    if cmds.len() == 1 { cmds.pop() } else { None }
}

/// Altura da faixa da linguagem no alto dos blocos de código.
const CODE_BAR_H: f32 = 28.0;

/// A partir de quantas linhas um bloco de código da resposta ganha os números.
const CODE_NUMBERS_FROM: usize = 5;

/// "1" a "n", um por linha, alinhados pela direita (" 9", "10").
fn line_numbers(n: usize) -> String {
    let w = n.to_string().len();
    (1..=n).map(|k| format!("{k:>w$}")).collect::<Vec<_>>().join("\n")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    Keyword,
    Str,
    Comment,
    Number,
    /// Tipo: nome com inicial maiúscula e os primitivos (famílias do C e Python).
    Type,
    /// Função chamada (`nome(`, `macro!(`) e, no shell, o comando de cada linha.
    Func,
}

/// Primitivos que leem como tipo nas famílias do C.
const PRIMITIVES: &[&str] = &["bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16", "u32", "u64", "u128", "usize", "int", "long", "short", "float", "double", "string", "number", "boolean", "any", "unknown"];

/// Realce leve das linguagens comuns (famílias do C, do `#` e SQL): palavras-chave, textos entre
/// aspas (até o fim da linha), números, comentários, tipos e funções (no shell, o comando).
/// Devolve só os trechos coloridos, em bytes; linguagem desconhecida não tem realce.
fn code_tokens(lang: &str, code: &str) -> Vec<(std::ops::Range<usize>, Tok)> {
    const C: &[&str] = &["as", "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "do", "else", "enum", "export", "extends", "false", "fn", "for", "from", "func", "function", "if", "impl", "import", "in", "interface", "let", "loop", "match", "mod", "mut", "new", "nil", "null", "package", "pub", "return", "self", "Self", "static", "struct", "super", "switch", "this", "throw", "trait", "true", "try", "type", "typeof", "use", "var", "void", "where", "while", "yield"];
    const HASH: &[&str] = &["and", "as", "case", "class", "def", "do", "done", "elif", "else", "esac", "except", "export", "false", "False", "fi", "finally", "for", "from", "function", "if", "import", "in", "is", "lambda", "local", "None", "not", "or", "pass", "raise", "return", "then", "true", "True", "try", "while", "with", "yield"];
    const SQL: &[&str] = &["and", "as", "by", "create", "delete", "from", "group", "having", "insert", "into", "join", "left", "limit", "not", "null", "on", "or", "order", "select", "set", "table", "update", "values", "where"];
    let lang = lang.trim().to_ascii_lowercase();
    // (comentário de linha, tem /* */, aspas, palavras-chave, a inicial maiúscula é tipo)
    let (line, block, quotes, words, typed): (&str, bool, &str, &[&str], bool) = match lang.as_str() {
        "rust" | "rs" => ("//", true, "\"", C, true),
        "json" | "jsonc" => ("//", true, "\"'`", C, false),
        "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "c" | "h" | "cpp" | "c++" | "java" | "kotlin" | "kt" | "swift" | "go" | "cs" | "csharp" | "dart" | "scala" => ("//", true, "\"'`", C, true),
        "py" | "python" => ("#", false, "\"'`", HASH, true),
        "sh" | "bash" | "zsh" | "shell" | "console" | "toml" | "yaml" | "yml" | "ruby" | "rb" | "dockerfile" | "makefile" | "make" => ("#", false, "\"'`", HASH, false),
        "sql" => ("--", false, "\"'", SQL, false),
        _ => return Vec::new(),
    };
    let shell = matches!(lang.as_str(), "sh" | "bash" | "zsh" | "shell" | "console");
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let b = code.as_bytes();
    // No shell, a palavra que abre um comando: no começo da linha (depois do "$ " do prompt) ou
    // depois de `|`, `&`, `;` e `(`.
    let opens_command = |at: usize| {
        let mut j = at;
        while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
            j -= 1;
        }
        if j > 0 && b[j - 1] == b'$' {
            j -= 1;
            while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
                j -= 1;
            }
        }
        j == 0 || matches!(b[j - 1], b'\n' | b'|' | b'&' | b';' | b'(')
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let rest = &code[i..];
        let start = i;
        // `#` só abre comentário no começo de uma palavra (no shell, `$#` não é comentário).
        let tok = if rest.starts_with(line) && (line != "#" || i == 0 || b[i - 1].is_ascii_whitespace()) {
            i += rest.find('\n').unwrap_or(rest.len());
            Tok::Comment
        } else if block && rest.starts_with("/*") {
            i += rest[2..].find("*/").map_or(rest.len(), |k| k + 4);
            Tok::Comment
        } else if quotes.as_bytes().contains(&b[i]) {
            let q = b[i];
            i += 1;
            while i < b.len() && b[i] != q && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            if b.get(i) == Some(&q) {
                i += 1;
            }
            Tok::Str
        } else if ident(b[i]) {
            let number = b[i].is_ascii_digit();
            while i < b.len() && (ident(b[i]) || (number && b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit))) {
                i += 1;
            }
            let w = &code[start..i];
            let rest = &code[i..];
            if number {
                Tok::Number
            } else if words.iter().any(|k| if lang == "sql" { k.eq_ignore_ascii_case(w) } else { *k == w }) {
                Tok::Keyword
            } else if rest.starts_with('(') || rest.starts_with("!(") || (shell && opens_command(start)) {
                Tok::Func
            } else if typed && (w.starts_with(|c: char| c.is_ascii_uppercase()) || PRIMITIVES.contains(&w)) {
                Tok::Type
            } else {
                continue;
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        // Escape no fim do texto pode pular além do fim.
        i = i.min(b.len());
        out.push((start..i, tok));
    }
    out
}

/// A cor de cada tipo de trecho do realce (o comentário fica no cinza do texto).
fn tok_color(tok: Tok, p: &Palette) -> Color32 {
    let syn = theme::syntax(p);
    match tok {
        Tok::Keyword => syn.keyword,
        Tok::Str => syn.string,
        Tok::Comment => p.text3,
        Tok::Number => syn.number,
        Tok::Type => syn.ty,
        Tok::Func => syn.func,
    }
}

/// O código em monoespaçada, com as cores do realce.
fn code_job(text: &str, lang: &str, p: &Palette) -> egui::text::LayoutJob {
    let fmt = |color| egui::TextFormat::simple(FontId::monospace(theme::FS_SMALL), color);
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for (r, tok) in code_tokens(lang, text) {
        job.append(&text[at..r.start], 0.0, fmt(p.ink));
        job.append(&text[r.clone()], 0.0, fmt(tok_color(tok, p)));
        at = r.end;
    }
    job.append(&text[at..], 0.0, fmt(p.ink));
    job
}

/// Por quanto tempo (s) um botão de copiar mostra o ✓ depois do clique, e quanto leva para o ✓
/// se desenhar.
const COPIED_S: f64 = 1.5;
const CHECK_DRAW_S: f32 = 0.25;

/// Progresso (0→1) do ✓ que um botão de copiar (ícone ⧉) mostra por um instante depois do clique.
fn copy_check(ui: &Ui, resp: &egui::Response, glyph: &str) -> Option<f32> {
    if glyph != "⧉" {
        return None;
    }
    let id = resp.id.with("copiado");
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let age = now - ui.data(|d| d.get_temp::<f64>(id))?;
    if age >= COPIED_S {
        return None;
    }
    let draw = motion(ui.ctx(), CHECK_DRAW_S) as f64;
    if age < draw {
        ui.ctx().request_repaint();
    } else {
        ui.ctx().request_repaint_after(Duration::from_secs_f64(COPIED_S - age));
    }
    Some(if age < draw { egui::emath::easing::cubic_out((age / draw) as f32) } else { 1.0 })
}

/// ✓ que se desenha até `t` (0→1): a perna curta primeiro, depois a longa.
fn paint_check(painter: &egui::Painter, c: egui::Pos2, size: f32, t: f32, color: Color32) {
    let [a, b, d] = [Vec2::new(-0.34, 0.02), Vec2::new(-0.1, 0.26), Vec2::new(0.36, -0.24)].map(|v| c + v * size);
    let short = (t / 0.35).min(1.0);
    let mut pts = vec![a, a.lerp(b, short)];
    if t > 0.35 {
        pts.push(b.lerp(d, (t - 0.35) / 0.65));
    }
    painter.add(egui::Shape::line(pts, Stroke::new((size * 0.12).max(1.5), color)));
}

/// Fundo de um botão sob o clique: encolhe 2% (o conteúdo fica no lugar).
fn pressed(ui: &Ui, resp: &egui::Response, r: egui::Rect) -> egui::Rect {
    let t = anim(ui, resp.id.with("press"), resp.is_pointer_button_down_on());
    r.shrink2(r.size() * 0.01 * t)
}

fn empty_note(ui: &mut Ui, p: &Palette, glyph: &str, text: &str) {
    empty_state(ui, p, glyph, text, None);
}

/// Aviso de painel vazio: ícone e frase (em linhas curtas, centradas) no centro do espaço que
/// sobra; com `action`, um botão logo abaixo. Diz se o botão foi clicado.
fn empty_state(ui: &mut Ui, p: &Palette, glyph: &str, text: &str, action: Option<&str>) -> bool {
    let r = ui.available_rect_before_wrap();
    let c = egui::pos2(r.center().x, r.top() + (r.height() * 0.4).min(220.0));
    paint_icon(ui.painter(), c - Vec2::new(0.0, 16.0), glyph, 22.0, p.text3.gamma_multiply(0.7));
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), FontId::proportional(theme::FS_UI), p.text3, (r.width() - 48.0).clamp(120.0, 320.0));
    job.halign = Align::Center;
    let g = ui.painter().layout_job(job);
    let bottom = c.y + 3.0 + g.size().y;
    ui.painter().galley(egui::pos2(c.x, c.y + 3.0), g, p.text3);
    let Some(label) = action else { return false };
    let b = Btn::new(label, Kind::Secondary).small();
    let at = egui::Rect::from_min_size(egui::pos2(c.x - b.width(ui, p) / 2.0, bottom + 14.0), Vec2::new(b.width(ui, p), theme::BUTTON_HEIGHT_SM));
    ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| b.show(ui, p).clicked()).inner
}

/// Uma notificação para os avisos de um quadro: um só vira "título da sessão / o que houve";
/// vários viram uma contagem.
fn notice_text(notices: &[(String, String)]) -> Option<(String, String)> {
    match notices {
        [] => None,
        [(title, body)] => Some((title.clone(), body.clone())),
        many => {
            let names: Vec<&str> = many.iter().map(|(t, _)| t.as_str()).collect();
            Some((format!("{} sessões pedem atenção", many.len()), elide_chars(&names.join(", "), 120)))
        }
    }
}

/// Notificação do sistema. No macOS vai pelo `osascript` (o texto entra como argumento, sem
/// virar código AppleScript); clicar nela não abre o app, que não é um pacote .app.
fn notify_system(title: &str, body: &str) {
    // Nos testes nada aparece na tela de quem está usando o computador.
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let _ = std::process::Command::new("osascript")
            .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run", title, body])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(any(not(target_os = "macos"), test))]
    let _ = (title, body);
}

/// Onde uma sessão bate com a busca (ver `store::session_match`).
type SearchMatch = Option<Option<String>>;

/// Filtros da busca da sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SearchFilter {
    /// O agente está trabalhando (ou terminando) nela.
    Running,
    Unread,
    /// Do projeto aberto.
    Project,
}

/// Busca na conversa (⌘F).
struct Find {
    query: String,
    /// Qual resultado está em foco (0 = o primeiro).
    current: usize,
    /// Quantos resultados há (contado ao desenhar a conversa).
    total: usize,
    /// Pôr o foco no campo no próximo quadro.
    focus: bool,
    /// Rolar até o resultado em foco no próximo quadro.
    scroll: bool,
}

/// Mensagens (da pessoa, do agente e linhas de status) que contêm o texto, sem diferenciar
/// maiúsculas, em ordem.
fn find_hits(msgs: &[Msg], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    msgs.iter()
        .enumerate()
        .filter(|(_, m)| match m {
            Msg::User { text, .. } | Msg::Assistant { text } | Msg::Status { text, .. } => text.to_lowercase().contains(&q),
            _ => false,
        })
        .map(|(i, _)| i)
        .collect()
}

/// A partir de que parte do contexto ocupada o app avisa.
const CONTEXT_WARN: f32 = 0.8;
/// Tamanho máximo da conversa levada para a sessão nova (o fim fica; o começo é cortado).
const HANDOFF_MAX: usize = 12_000;

/// Texto para começar a sessão nova: o título da anterior e a conversa em Markdown, com o
/// começo cortado se passar de `HANDOFF_MAX`.
fn handoff_text(s: &store::Session) -> String {
    let md = conversation_markdown(s);
    let body = if md.len() > HANDOFF_MAX {
        let mut start = md.len() - HANDOFF_MAX;
        while !md.is_char_boundary(start) {
            start += 1;
        }
        format!("(começo cortado)\n…{}", &md[start..])
    } else {
        md
    };
    format!("Continuação da sessão \"{}\". A conversa até aqui:\n\n{}\n\nSiga de onde paramos.", s.title.trim(), body.trim())
}

/// O arquivo que mais aparece (no empate, o que apareceu primeiro).
fn main_file(files: &[String]) -> Option<String> {
    let mut best: Option<(&String, usize)> = None;
    for f in files {
        let n = files.iter().filter(|x| *x == f).count();
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((f, n));
        }
    }
    best.map(|(f, _)| f.clone())
}

/// Um arquivo que o turno mudou e as linhas somadas. `counted` cai quando algum passo não diz
/// quanto mexeu nele (um patch de vários arquivos dá só o total).
#[derive(Debug, PartialEq)]
struct TurnFile {
    path: String,
    added: usize,
    removed: usize,
    counted: bool,
}

fn add_turn_files(out: &mut Vec<TurnFile>, files: &[String], stats: Option<(usize, usize)>) {
    let single = if files.len() == 1 { stats } else { None };
    for f in files {
        let at = match out.iter().position(|t| &t.path == f) {
            Some(n) => n,
            None => {
                out.push(TurnFile { path: f.clone(), added: 0, removed: 0, counted: true });
                out.len() - 1
            }
        };
        match single {
            Some((a, d)) => {
                out[at].added += a;
                out[at].removed += d;
            }
            None => out[at].counted = false,
        }
    }
}

/// Quantos arquivos o cartão de mudanças lista antes do "e mais N".
const CARD_FILES: usize = 5;

enum CardPick {
    File(String),
    All,
    /// O "Concluído" do cabeçalho: abre (ou fecha) os passos do turno.
    Lead,
}

/// O fim do turno no cabeçalho do cartão, antes da contagem de arquivos.
struct CardLead<'a> {
    text: &'a str,
    color: Color32,
    tip: &'a str,
    /// Clicar abre os passos do turno.
    toggles: bool,
}

/// Cartão no fim do turno com os arquivos que ele mudou: cada linha abre o diff do arquivo no
/// painel; "Ver todas" abre a aba Mudanças.
/// Devolve também o trecho livre do cabeçalho (antes de "Ver todas"), onde entram as ações da resposta.
/// `marks` traz o estado do git de cada arquivo (na mesma ordem), quando já se sabe.
fn changes_card(ui: &mut Ui, p: &Palette, id: Id, files: &[TurnFile], marks: &[Option<GitMark>], lead: Option<CardLead>) -> (Option<CardPick>, egui::Rect) {
    let mut pick = None;
    let mut free = egui::Rect::NOTHING;
    egui::Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::CARD_RADIUS)).inner_margin(Margin::same(4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let font = FontId::proportional(theme::FS_SMALL);
        // Cabeçalho: quantos arquivos, o total de linhas (quando se sabe) e "Ver todas".
        let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
        let title = plural(files.len(), "arquivo alterado", "arquivos alterados");
        let mut x = head.left() + 10.0;
        if let Some(lead) = &lead {
            let g = ui.painter().layout_no_wrap(lead.text.to_owned(), font.clone(), lead.color);
            let lr = egui::Rect::from_min_size(egui::pos2(x, head.center().y - g.size().y / 2.0), g.size());
            let resp = ui.interact(lr, id.with("fim"), if lead.toggles { Sense::click() } else { Sense::hover() });
            ui.painter().galley(lr.min, g, lead.color);
            if lead.toggles {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: mostrar os passos", lead.text)));
                if resp.hovered() {
                    ui.painter().hline(lr.x_range(), lr.bottom() - 1.0, Stroke::new(1.0, lead.color));
                }
                focus_ring(ui, &resp, lr.expand(2.0), theme::RADIUS_XS, p);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(lead.tip).clicked() {
                    pick = Some(CardPick::Lead);
                }
            } else if !lead.tip.is_empty() {
                resp.on_hover_text(lead.tip);
            }
            let dot = ui.painter().text(egui::pos2(lr.right() + 6.0, head.center().y), egui::Align2::LEFT_CENTER, "·", font.clone(), p.text3);
            x = dot.right() + 6.0;
        }
        let t = ui.painter().text(egui::pos2(x, head.center().y), egui::Align2::LEFT_CENTER, &title, theme::medium(theme::FS_SMALL), p.text2);
        if files.iter().all(|f| f.counted) {
            // O total em números só com mais de um arquivo (com um, a linha dele já diz); a
            // minibarra mostra de relance quanto foi acrescentado e quanto foi tirado.
            let (a, d) = files.iter().fold((0, 0), |(a, d), f| (a + f.added, d + f.removed));
            let mut sx = t.right() + 8.0;
            if files.len() > 1 {
                sx += paint_line_stats(ui.painter(), egui::pos2(sx, head.center().y), a, d, &font, p) + 8.0;
            }
            let bar = paint_diffstat(ui.painter(), egui::pos2(sx, head.center().y), a, d, p);
            ui.interact(bar, id.with("minibarra"), Sense::hover()).on_hover_text(format!("+{a} −{d} linhas"));
        }
        let mut link = ui.new_child(egui::UiBuilder::new().max_rect(head.shrink2(Vec2::new(6.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
        let all = text_link(&mut link, "Ver todas", theme::FS_SMALL, p);
        free = egui::Rect::from_min_max(head.min, egui::pos2(all.rect.left() - 6.0, head.max.y));
        if all.on_hover_text("Abre a aba Mudanças do painel do projeto").clicked() {
            pick = Some(CardPick::All);
        }
        for (k, f) in files.iter().take(CARD_FILES).enumerate() {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Ver o diff de {}", f.path)));
            let h = anim(ui, id.with(("arquivo", k)), resp.hovered());
            let fill = if resp.is_pointer_button_down_on() { p.border } else { p.hover.gamma_multiply(h) };
            if fill.a() > 0 {
                ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), fill);
            }
            // A letra do git (como na árvore do painel) quando já se sabe; antes disso, o ícone.
            let mark = marks.get(k).copied().flatten();
            match mark {
                Some((letter, color, _)) => {
                    ui.painter().text(r.left_center() + Vec2::new(17.0, 0.0), egui::Align2::CENTER_CENTER, letter, FontId::monospace(theme::MONO), color);
                }
                None => paint_icon(ui.painter(), r.left_center() + Vec2::new(17.0, 0.0), "📄", 13.0, p.text3.lerp_to_gamma(p.text2, h)),
            }
            // As linhas à direita; o caminho corta no meio para manter o nome do arquivo.
            let stats_w = if f.counted { line_stats_width(ui.painter(), f.added, f.removed, &font) + 12.0 } else { 0.0 };
            let right = r.right() - 28.0;
            if f.counted {
                paint_line_stats(ui.painter(), egui::pos2(right - stats_w + 12.0, r.center().y), f.added, f.removed, &font, p);
            }
            let max_w = (right - stats_w - (r.left() + 32.0)).max(40.0);
            let shown = fit_middle(ui.painter(), &f.path, &font, max_w);
            ui.painter().text(r.left_center() + Vec2::new(32.0, 0.0), egui::Align2::LEFT_CENTER, shown, font.clone(), p.text2.lerp_to_gamma(p.ink, h));
            paint_chevron(ui.painter(), egui::pos2(r.right() - 14.0, r.center().y), 0.0, p.text3.gamma_multiply(0.4 + 0.6 * h));
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
            let tip = match mark {
                Some((_, _, what)) => format!("{what}. Ver o diff no painel do projeto"),
                None => "Ver o diff no painel do projeto".to_string(),
            };
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                pick = Some(CardPick::File(f.path.clone()));
            }
        }
        if files.len() > CARD_FILES {
            ui.horizontal(|ui| {
                ui.set_height(26.0);
                ui.add_space(10.0);
                if text_link(ui, &format!("e mais {}", plural(files.len() - CARD_FILES, "arquivo", "arquivos")), theme::FS_SMALL, p).clicked() {
                    pick = Some(CardPick::All);
                }
            });
        }
    });
    (pick, free)
}

/// Quantos dos 5 quadradinhos da minibarra ficam verdes e quantos vermelhos (os dois lados
/// aparecem sempre que houver linha daquele lado). Sem linha nenhuma, nenhum se acende.
fn diffstat_blocks(added: usize, removed: usize) -> (usize, usize) {
    let total = added + removed;
    if total == 0 {
        return (0, 0);
    }
    let mut green = ((added as f64 / total as f64) * DIFFSTAT_BLOCKS as f64).round() as usize;
    if added > 0 && green == 0 {
        green = 1;
    }
    if removed > 0 && green == DIFFSTAT_BLOCKS {
        green -= 1;
    }
    (green, DIFFSTAT_BLOCKS - green)
}

const DIFFSTAT_BLOCKS: usize = 5;

/// A minibarra do diff (verdes, vermelhos, o resto apagado); devolve onde ela ficou.
fn paint_diffstat(painter: &egui::Painter, left_center: egui::Pos2, added: usize, removed: usize, p: &Palette) -> egui::Rect {
    const SIDE: f32 = 7.0;
    const GAP: f32 = 2.0;
    let (green, red) = diffstat_blocks(added, removed);
    for k in 0..DIFFSTAT_BLOCKS {
        let c = if k < green { p.success } else if k < green + red { p.danger } else { p.border_strong };
        let r = egui::Rect::from_min_size(egui::pos2(left_center.x + k as f32 * (SIDE + GAP), left_center.y - SIDE / 2.0), Vec2::splat(SIDE));
        painter.rect_filled(r, CornerRadius::same(2), c);
    }
    egui::Rect::from_min_size(egui::pos2(left_center.x, left_center.y - SIDE / 2.0), Vec2::new(DIFFSTAT_BLOCKS as f32 * (SIDE + GAP) - GAP, SIDE))
}

/// Letra, cor e nome de um estado do git (ver `change_mark`).
type GitMark = (&'static str, Color32, &'static str);

/// "+12 −3" com as cores do diff; devolve a largura.
fn paint_line_stats(painter: &egui::Painter, left_center: egui::Pos2, added: usize, removed: usize, font: &FontId, p: &Palette) -> f32 {
    let a = painter.text(left_center, egui::Align2::LEFT_CENTER, format!("+{added}"), font.clone(), p.success);
    let d = painter.text(egui::pos2(a.right() + 4.0, left_center.y), egui::Align2::LEFT_CENTER, format!("−{removed}"), font.clone(), p.danger);
    d.right() - left_center.x
}

fn line_stats_width(painter: &egui::Painter, added: usize, removed: usize, font: &FontId) -> f32 {
    let w = |t: String| painter.layout_no_wrap(t, font.clone(), Color32::PLACEHOLDER).size().x;
    w(format!("+{added}")) + 4.0 + w(format!("−{removed}"))
}

/// Pausa entre duas mensagens suas que ganha a hora no meio da conversa (no mesmo dia).
const TURN_BREAK_MS: u64 = 30 * 60 * 1000;

/// A mensagem de `at` chegou depois de uma pausa longa desde a anterior (`prev`).
fn turn_break(prev: Option<u64>, at: u64) -> bool {
    prev.is_some_and(|p| p > 0 && at.saturating_sub(p) >= TURN_BREAK_MS)
}

/// Dia no meio da conversa: o nome centrado entre duas linhas finas.
fn day_separator(ui: &mut Ui, label: &str, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(theme::FS_CAPTION), p.text3);
    let half = g.size().x / 2.0 + 10.0;
    let y = r.center().y;
    ui.painter().hline(r.left()..=r.center().x - half, y, Stroke::new(1.0, p.border));
    ui.painter().hline(r.center().x + half..=r.right(), y, Stroke::new(1.0, p.border));
    ui.painter().galley(r.center() - g.size() / 2.0, g, p.text3);
}

/// Custo somado da sessão, lido das linhas "Concluído: …, US$ 0,0615".
fn session_cost(msgs: &[Msg]) -> f64 {
    msgs.iter()
        .filter_map(|m| match m {
            Msg::Status { text, .. } => text.split("US$ ").nth(1),
            _ => None,
        })
        // Só o número logo depois de "US$" (vírgula decimal), sem o que vier depois dele.
        .filter_map(|c| c.split(|ch: char| !(ch.is_ascii_digit() || ch == ',')).next())
        .filter_map(|n| n.trim_end_matches(',').replacen(',', ".", 1).parse::<f64>().ok())
        .sum()
}

/// Tokens somados da sessão, lidos das linhas "Concluído: 12.345 tokens de entrada, 678 de saída"
/// que o Codex deixa ao fim de cada turno.
fn session_tokens(msgs: &[Msg]) -> u64 {
    // O número (com ponto de milhar) logo antes de `tail`.
    fn before(text: &str, tail: &str) -> u64 {
        let Some(at) = text.find(tail) else { return 0 };
        let num = text[..at].rsplit(' ').next().unwrap_or("");
        if num.is_empty() || num.len() > 32 || !num.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return 0;
        }
        num.replace('.', "").parse().unwrap_or(0)
    }
    msgs.iter()
        .filter_map(|m| match m {
            Msg::Status { text, .. } => text.strip_prefix("Concluído: "),
            _ => None,
        })
        .map(|t| before(t, " tokens de entrada").saturating_add(before(t, " de saída")))
        .fold(0, u64::saturating_add)
}

/// Texto do cabeçalho à direita do título: o modelo que responde e o que a sessão já gastou
/// (tokens e, nas conversas dos CLIs antigos, o custo em US$).
/// Com o anel de contexto à vista (`with_tokens` falso), os tokens vão para a dica dele.
fn header_info(model: &str, msgs: &[Msg], with_tokens: bool) -> String {
    let mut out = if model.trim().is_empty() { "modelo padrão".to_string() } else { model.trim().to_string() };
    let tokens = session_tokens(msgs);
    if with_tokens && tokens > 0 {
        out.push_str(&format!("  ·  {}", fmt_tokens(tokens)));
    }
    let cost = session_cost(msgs);
    if cost > 0.0 {
        out.push_str(&format!("  ·  US$ {}", agent::decimal_br(cost, 2)));
    }
    out
}

/// "850 tokens", "13,3 mil tokens", "1,2 mi tokens".
fn fmt_tokens(n: u64) -> String {
    let short = |x: f64| agent::decimal_br(x, 1).trim_end_matches(",0").to_string();
    match n {
        0..1_000 => format!("{n} tokens"),
        1_000..999_950 => format!("{} mil tokens", short(n as f64 / 1e3)),
        _ => format!("{} mi tokens", short(n as f64 / 1e6)),
    }
}

/// Diff de um passo de edição, montado da entrada: Edit (antes e depois), MultiEdit, Write (o
/// arquivo todo, como acrescentado) e patches. None quando não é edição ou não há linhas.
fn edit_diff(name: &str, input: &str) -> Option<Vec<workspace::DiffLine>> {
    if !is_edit_tool(name) {
        return None;
    }
    let mut out = Vec::new();
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(v) => {
            let text = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
            let pairs: Vec<(String, String)> = if let (Some(old), Some(new)) = (text(&v, "old_string"), text(&v, "new_string")) {
                vec![(old, new)]
            } else if let Some(edits) = v.get("edits").and_then(|e| e.as_array()) {
                edits.iter().map(|e| (text(e, "old_string").unwrap_or_default(), text(e, "new_string").unwrap_or_default())).collect()
            } else if let Some(content) = text(&v, "content") {
                vec![(String::new(), content)]
            } else {
                return ["patch", "input"].iter().find_map(|k| text(&v, k)).map(|t| patch_lines(&t)).filter(|l| !l.is_empty());
            };
            for (k, (old, new)) in pairs.iter().enumerate() {
                if k > 0 {
                    out.push(diff_line(workspace::DiffKind::Hunk, ""));
                }
                out.extend(pair_diff(old, new));
            }
        }
        Err(_) => out = patch_lines(input),
    }
    (!out.is_empty()).then_some(out)
}

fn diff_line(kind: workspace::DiffKind, text: &str) -> workspace::DiffLine {
    workspace::DiffLine { kind, old: None, new: None, text: text.to_string() }
}

/// Linhas de contexto mantidas em volta da mudança de um Edit.
const EDIT_CONTEXT: usize = 2;

/// Antes e depois de um Edit: o começo e o fim iguais viram contexto (até `EDIT_CONTEXT`
/// linhas), o meio sai como tirado e acrescentado.
fn pair_diff(old: &str, new: &str) -> Vec<workspace::DiffLine> {
    use workspace::DiffKind;
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let mut out: Vec<workspace::DiffLine> = a[head.saturating_sub(EDIT_CONTEXT)..head].iter().map(|l| diff_line(DiffKind::Same, l)).collect();
    out.extend(a[head..a.len() - tail].iter().map(|l| diff_line(DiffKind::Del, l)));
    out.extend(b[head..b.len() - tail].iter().map(|l| diff_line(DiffKind::Add, l)));
    out.extend(a[a.len() - tail..].iter().take(EDIT_CONTEXT).map(|l| diff_line(DiffKind::Same, l)));
    out
}

/// Linhas de um patch (formato unificado ou o do Codex, "*** Update File: …").
fn patch_lines(t: &str) -> Vec<workspace::DiffLine> {
    use workspace::DiffKind;
    t.lines()
        .filter_map(|l| {
            if let Some(f) = ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|k| l.strip_prefix(k)) {
                Some(diff_line(DiffKind::Hunk, f.trim()))
            } else if l.starts_with("@@") {
                Some(diff_line(DiffKind::Hunk, l.trim_start_matches('@').trim_end_matches('@').trim()))
            } else if l.starts_with("+++") || l.starts_with("---") || l.starts_with("***") {
                None
            } else if let Some(r) = l.strip_prefix('+') {
                Some(diff_line(DiffKind::Add, r))
            } else if let Some(r) = l.strip_prefix('-') {
                Some(diff_line(DiffKind::Del, r))
            } else {
                l.strip_prefix(' ').map(|r| diff_line(DiffKind::Same, r))
            }
        })
        .collect()
}

/// Diff curto dentro da conversa: fundo de código, linhas tingidas e "+"/"−" na margem. Rola
/// dentro de uma caixa quando é grande.
fn inline_diff(ui: &mut Ui, p: &Palette, id: Id, lines: &[workspace::DiffLine]) {
    use workspace::DiffKind;
    let font = FontId::monospace(theme::MONO_SMALL);
    egui::Frame::new().fill(p.code_bg).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).inner_margin(Margin::symmetric(0, 6)).show(ui, |ui| {
        let out = egui::ScrollArea::both().id_salt(id).max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            for l in lines {
                let (bg, mark, ink) = match l.kind {
                    DiffKind::Add => (p.success.gamma_multiply(0.12), "+", p.ink),
                    DiffKind::Del => (p.danger.gamma_multiply(0.12), "−", p.ink),
                    DiffKind::Hunk => (Color32::TRANSPARENT, "", p.text3),
                    DiffKind::Same => (Color32::TRANSPARENT, "", p.text2),
                };
                let text = if l.kind == DiffKind::Hunk { if l.text.is_empty() { "⋯".to_string() } else { format!("⋯  {}", l.text) } } else { l.text.replace('\t', "    ") };
                let galley = ui.painter().layout_no_wrap(text, font.clone(), ink);
                let (r, _) = ui.allocate_exact_size(Vec2::new(width.max(28.0 + galley.size().x + 12.0), 18.0), Sense::hover());
                if bg.a() > 0 {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
                }
                let mark_c = if l.kind == DiffKind::Add { p.success } else { p.danger };
                ui.painter().text(egui::pos2(r.left() + 14.0, r.center().y), egui::Align2::CENTER_CENTER, mark, font.clone(), mark_c);
                ui.painter().galley(egui::pos2(r.left() + 28.0, r.center().y - galley.size().y / 2.0), galley, ink);
            }
        });
        scroll_fades(ui, &out, p.code_bg);
    });
}

/// Diff com calha de números (versão antiga e nova) e "+"/"−" na calha. Só as linhas à vista
/// são desenhadas: um diff grande não pesa.
fn diff_view(ui: &mut Ui, p: &Palette, lines: &[workspace::DiffLine], lang: &str, wrap: bool) {
    use workspace::DiffKind;
    let font = FontId::monospace(theme::MONO);
    let digit = ui.painter().layout_no_wrap("0".into(), font.clone(), Color32::PLACEHOLDER).size().x;
    let top = lines.iter().filter_map(|l| l.old.max(l.new)).max().unwrap_or(1);
    let num_w = digit * top.to_string().len() as f32 + 12.0;
    // Coluna estreita: um número só (o novo; o antigo nas linhas apagadas), e o código fica com o resto.
    let cols = if ui.available_width() < 520.0 { num_w } else { num_w * 2.0 };
    let gutter = cols + 16.0;
    let paint_numbers = |painter: &egui::Painter, r: egui::Rect, l: &workspace::DiffLine, bg: Color32| {
        if bg.a() > 0 && l.kind != DiffKind::Hunk {
            painter.rect_filled(egui::Rect::from_min_size(r.min, Vec2::new(gutter, r.height())), CornerRadius::ZERO, bg);
        }
        let num = |n: Option<u32>, x: f32| {
            if let Some(n) = n {
                painter.text(egui::pos2(x, r.top() + CODE_ROW_H / 2.0), egui::Align2::RIGHT_CENTER, n.to_string(), font.clone(), p.text3.gamma_multiply(0.8));
            }
        };
        if cols > num_w {
            num(l.old, r.left() + num_w - 4.0);
            num(l.new, r.left() + num_w * 2.0 - 4.0);
        } else {
            num(l.new.or(l.old), r.left() + num_w - 4.0);
        }
        let mark = match l.kind {
            DiffKind::Add => "+",
            DiffKind::Del => "−",
            _ => "",
        };
        let mark_c = if l.kind == DiffKind::Add { p.success } else { p.danger };
        painter.text(egui::pos2(r.left() + cols + 8.0, r.top() + CODE_ROW_H / 2.0), egui::Align2::CENTER_CENTER, mark, font.clone(), mark_c);
    };
    if wrap {
        let sig = lines.iter().fold(lines.len() as u64, |acc, l| acc.wrapping_mul(0x100000001b3) ^ text_sig(&l.text) ^ (l.kind as u64));
        let out = egui::ScrollArea::vertical().id_salt("diff-wrap").auto_shrink([false, false]).show_viewport(ui, |ui, vp| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            let text_w = (width - gutter - 16.0).max(60.0);
            let cache_id = Id::unique(("diff-wrap-rows", lang));
            let mut cache = ui.data(|d| d.get_temp::<WrapRows>(cache_id)).unwrap_or_default();
            cache.prepare(lines.len(), sig, text_w, digit, |i| lines[i].text.len());
            let range = cache.range(lines.len(), vp);
            if cache.offsets[range.start] > 0.0 {
                ui.allocate_space(Vec2::new(1.0, cache.offsets[range.start]));
            }
            let mut fixes: Vec<(usize, f32)> = Vec::new();
            for i in range.clone() {
                let l = &lines[i];
                let (bg, ink) = match l.kind {
                    DiffKind::Add => (p.success.gamma_multiply(0.12), p.ink),
                    DiffKind::Del => (p.danger.gamma_multiply(0.12), p.ink),
                    DiffKind::Hunk => (p.hover, p.text3),
                    DiffKind::Same => (Color32::TRANSPARENT, p.text2),
                };
                let text = if l.kind == DiffKind::Hunk { if l.text.is_empty() { "⋯".to_string() } else { format!("⋯  {}", l.text) } } else { l.text.replace('\t', "    ") };
                let mut job = if l.kind != DiffKind::Hunk && !lang.is_empty() {
                    code_job_sized(&text, lang, p, theme::MONO, ink)
                } else {
                    egui::text::LayoutJob::simple(text, font.clone(), ink, text_w)
                };
                job.wrap.max_width = text_w;
                let galley = ui.painter().layout_job(job);
                let row_h = (galley.size().y + 4.0).max(CODE_ROW_H);
                let (r, _) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::hover());
                let painter = ui.painter();
                if bg.a() > 0 {
                    painter.rect_filled(r, CornerRadius::ZERO, bg);
                }
                paint_numbers(painter, r, l, bg);
                painter.galley(egui::pos2(r.left() + gutter + 8.0, r.top() + 2.0), galley, ink);
                if (row_h - (cache.offsets[i + 1] - cache.offsets[i])).abs() > 0.5 {
                    fixes.push((i, row_h));
                }
            }
            let rem = (cache.offsets[lines.len()] - cache.offsets[range.end]).max(0.0);
            if rem > 0.0 {
                ui.allocate_space(Vec2::new(1.0, rem));
            }
            cache.apply_fixes(&fixes);
            ui.data_mut(|d| d.insert_temp(cache_id, cache));
        });
        scroll_fades(ui, &out, p.sidebar);
        return;
    }
    let out = egui::ScrollArea::both().id_salt("diff").auto_shrink([false, false]).show_rows(ui, CODE_ROW_H, lines.len(), |ui, range| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let width = ui.available_width();
        for l in &lines[range] {
            let (bg, ink) = match l.kind {
                DiffKind::Add => (p.success.gamma_multiply(0.12), p.ink),
                DiffKind::Del => (p.danger.gamma_multiply(0.12), p.ink),
                DiffKind::Hunk => (p.hover, p.text3),
                DiffKind::Same => (Color32::TRANSPARENT, p.text2),
            };
            let text = if l.kind == DiffKind::Hunk { if l.text.is_empty() { "⋯".to_string() } else { format!("⋯  {}", l.text) } } else { l.text.replace('\t', "    ") };
            let galley = if l.kind != DiffKind::Hunk && !lang.is_empty() {
                ui.painter().layout_job(code_job_sized(&text, lang, p, theme::MONO, ink))
            } else {
                ui.painter().layout_no_wrap(text, font.clone(), ink)
            };
            let (r, _) = ui.allocate_exact_size(Vec2::new(width.max(gutter + 8.0 + galley.size().x + 12.0), CODE_ROW_H), Sense::hover());
            let painter = ui.painter();
            if bg.a() > 0 {
                painter.rect_filled(r, CornerRadius::ZERO, bg);
            }
            paint_numbers(painter, r, l, bg);
            painter.galley(egui::pos2(r.left() + gutter + 8.0, r.center().y - galley.size().y / 2.0), galley, ink);
        }
    });
    scroll_fades(ui, &out, p.sidebar);
    scroll_fades_x(ui, &out, p.sidebar);
}

/// Altura das linhas de código no painel (prévia e diff).
const CODE_ROW_H: f32 = 20.0;
/// Largura do conteúdo do painel a partir da qual a lista e o arquivo ficam lado a lado; abaixo
/// disso aparece um de cada vez, e o código ganha a largura toda.
const WS_SPLIT_MIN: f32 = 640.0;

/// Arquivo com números de linha numa calha apagada e realce de sintaxe. Só as linhas à vista são
/// desenhadas; o texto continua selecionável.
fn numbered_view(ui: &mut Ui, p: &Palette, id: &str, lines: &[String], lang: &str, wrap: bool) {
    let font = FontId::monospace(theme::MONO);
    let digit = ui.painter().layout_no_wrap("0".into(), font.clone(), Color32::PLACEHOLDER).size().x;
    let gutter = digit * lines.len().max(1).to_string().len() as f32 + 16.0;
    if wrap {
        let sig = lines.iter().fold(lines.len() as u64, |acc, s| acc.wrapping_mul(0x100000001b3) ^ text_sig(s));
        let out = egui::ScrollArea::vertical().id_salt((id, "wrap")).auto_shrink([false, false]).show_viewport(ui, |ui, vp| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
            let text_w = (ui.available_width() - gutter - 18.0).max(60.0);
            let cache_id = Id::unique((id, "wrap-rows"));
            let mut cache = ui.data(|d| d.get_temp::<WrapRows>(cache_id)).unwrap_or_default();
            cache.prepare(lines.len(), sig, text_w, digit, |i| lines[i].len());
            let range = cache.range(lines.len(), vp);
            if cache.offsets[range.start] > 0.0 {
                ui.allocate_space(Vec2::new(1.0, cache.offsets[range.start]));
            }
            let mut fixes: Vec<(usize, f32)> = Vec::new();
            for i in range.clone() {
                let line = &lines[i];
                let row_h = ui
                    .horizontal_top(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(gutter, CODE_ROW_H), Sense::hover());
                        ui.painter().text(egui::pos2(r.right() - 6.0, r.center().y), egui::Align2::RIGHT_CENTER, (i + 1).to_string(), font.clone(), p.text3.gamma_multiply(0.7));
                        let mut job = if line.is_empty() || lang.is_empty() {
                            egui::text::LayoutJob::simple(if line.is_empty() { " ".into() } else { line.clone() }, font.clone(), p.ink, text_w)
                        } else {
                            code_job_sized(line, lang, p, theme::MONO, p.ink)
                        };
                        job.wrap.max_width = text_w;
                        ui.add(egui::Label::new(job).wrap());
                    })
                    .response
                    .rect
                    .height()
                    .max(CODE_ROW_H);
                if (row_h - (cache.offsets[i + 1] - cache.offsets[i])).abs() > 0.5 {
                    fixes.push((i, row_h));
                }
            }
            let rem = (cache.offsets[lines.len()] - cache.offsets[range.end]).max(0.0);
            if rem > 0.0 {
                ui.allocate_space(Vec2::new(1.0, rem));
            }
            cache.apply_fixes(&fixes);
            ui.data_mut(|d| d.insert_temp(cache_id, cache));
        });
        scroll_fades(ui, &out, p.sidebar);
        return;
    }
    let out = egui::ScrollArea::both().id_salt(id).auto_shrink([false, false]).show_rows(ui, CODE_ROW_H, lines.len(), |ui, range| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
        for (i, line) in lines[range.clone()].iter().enumerate() {
            ui.horizontal(|ui| {
                ui.set_height(CODE_ROW_H);
                let (r, _) = ui.allocate_exact_size(Vec2::new(gutter, CODE_ROW_H), Sense::hover());
                ui.painter().text(egui::pos2(r.right() - 6.0, r.center().y), egui::Align2::RIGHT_CENTER, (range.start + i + 1).to_string(), font.clone(), p.text3.gamma_multiply(0.7));
                if line.is_empty() || lang.is_empty() {
                    ui.add(egui::Label::new(RichText::new(if line.is_empty() { " " } else { line }).font(font.clone()).color(p.ink)).extend());
                } else {
                    ui.add(egui::Label::new(code_job_sized(line, lang, p, theme::MONO, p.ink)).extend());
                }
            });
        }
    });
    scroll_fades(ui, &out, p.sidebar);
    scroll_fades_x(ui, &out, p.sidebar);
}

fn code_job_sized(text: &str, lang: &str, p: &Palette, size: f32, default_ink: Color32) -> egui::text::LayoutJob {
    let fmt = |color| egui::TextFormat::simple(FontId::monospace(size), color);
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for (r, tok) in code_tokens(lang, text) {
        job.append(&text[at..r.start], 0.0, fmt(default_ink));
        job.append(&text[r.clone()], 0.0, fmt(tok_color(tok, p)));
        at = r.end;
    }
    job.append(&text[at..], 0.0, fmt(default_ink));
    job
}

/// Letra, cor e nome de um estado do git ("M", "A", "D"…), iguais na árvore e na lista de mudanças.
fn change_mark(code: &str, p: &Palette) -> (&'static str, Color32, &'static str) {
    match code {
        "??" | "A" | "AM" => ("A", p.success, "Novo"),
        "D" | "AD" | "MD" => ("D", p.danger, "Apagado"),
        c if c.starts_with('R') => ("R", p.accent, "Renomeado"),
        // Conflito pede ação (vermelho); modificado fica em âmbar, entre o novo e o apagado.
        c if c.contains('U') => ("U", p.danger, "Em conflito"),
        _ => ("M", p.warning, "Modificado"),
    }
}

/// Caminhos absolutos dos arquivos mudados (com o código do git) e todas as pastas acima deles,
/// até a pasta do projeto.
fn changed_paths(root: &Path, changes: &[Change]) -> (HashMap<PathBuf, String>, HashSet<PathBuf>) {
    let mut files = HashMap::new();
    let mut dirs = HashSet::new();
    for c in changes {
        let abs = root.join(&c.path);
        for dir in abs.ancestors().skip(1) {
            if dir == root || !dir.starts_with(root) || !dirs.insert(dir.to_path_buf()) {
                break;
            }
        }
        files.insert(abs, c.code.clone());
    }
    (files, dirs)
}

/// Próxima posição no histórico do terminal (0 = último comando). ↓ depois do mais novo sai do histórico.
fn hist_step(len: usize, cur: Option<usize>, up: bool) -> Option<usize> {
    match (cur, up) {
        _ if len == 0 => None,
        (None, true) => Some(0),
        (None, false) => None,
        (Some(i), true) => Some((i + 1).min(len - 1)),
        (Some(0), false) => None,
        (Some(i), false) => Some(i - 1),
    }
}

/// Tamanho de arquivo do jeito brasileiro: "820 B", "4,2 KB", "1,3 MB".
fn fmt_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", agent::decimal_br(bytes as f64 / 1024.0, 1)),
        _ => format!("{} MB", agent::decimal_br(bytes as f64 / 1_048_576.0, 1)),
    }
}

/// Abre um endereço web no navegador. Só http(s): o endereço vem de um servidor MCP. `false`:
/// não deu para abrir.
fn open_url(url: &str) -> bool {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return false;
    }
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    std::process::Command::new(opener).arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok()
}

/// Abre o Finder com o arquivo selecionado.
fn reveal_in_finder(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(not(target_os = "macos"))]
    open_in_file_manager(path.parent().unwrap_or(path));
}

/// Bloco de Markdown que o app sabe mostrar.
#[derive(Debug, PartialEq)]
enum MdBlock {
    Para(String),
    Heading(String),
    /// Item de lista: nível (recuo), marcador ("•" ou "3.") e texto, com as linhas de continuação.
    Item { level: usize, marker: String, text: String },
    /// Caixa de tarefa (`- [ ]` ou `- [x]`).
    Check { level: usize, done: bool, text: String },
    Quote(String),
    Code { lang: String, text: String },
    /// Linha divisória (`---`, `***`).
    Rule,
    /// Tabela em Markdown (`| a | b |`).
    Table { rows: Vec<Vec<String>>, header: bool },
}

fn is_md_rule(t: &str) -> bool {
    let t = t.trim_end();
    t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_'))
}

fn check_marker(t: &str) -> Option<(bool, &str)> {
    for prefix in ["- [ ] ", "* [ ] "] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Some((false, rest));
        }
    }
    for prefix in ["- [x] ", "- [X] ", "* [x] ", "* [X] "] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Some((true, rest));
        }
    }
    None
}

fn parse_table_row(t: &str) -> Option<Vec<String>> {
    let t = t.trim();
    if !(t.starts_with('|') && t.ends_with('|') && t.len() >= 3) {
        return None;
    }
    Some(t[1..t.len() - 1].split('|').map(|c| c.trim().to_string()).collect())
}

fn is_table_sep(cells: &[String]) -> bool {
    !cells.is_empty() && cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

/// Marcador de lista no começo da linha (sem o recuo): "- ", "* ", "+ ", "1. " ou "1) ".
fn list_marker(t: &str) -> Option<(String, &str)> {
    for b in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(b) {
            return Some(("•".to_string(), rest));
        }
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((format!("{}.", &t[..digits]), r));
        }
    }
    None
}

/// Separa o texto em blocos: parágrafos, títulos, itens de lista, checkboxes, citações, tabelas,
/// divisores e código.
fn md_blocks(text: &str) -> Vec<MdBlock> {
    let mut out = Vec::new();
    let mut cur: Option<MdBlock> = None;
    let mut code: Option<(String, String)> = None;
    for line in text.lines() {
        let t = line.trim_start();
        if let Some(fence) = t.strip_prefix("```") {
            match code.take() {
                Some((lang, body)) => out.push(MdBlock::Code { lang, text: body.trim_end().to_string() }),
                None => {
                    out.extend(cur.take());
                    code = Some((fence.trim().chars().take(24).collect(), String::new()));
                }
            }
            continue;
        }
        if let Some((_, body)) = &mut code {
            body.push_str(line);
            body.push('\n');
            continue;
        }
        if t.is_empty() {
            out.extend(cur.take());
            continue;
        }
        if is_md_rule(t) {
            out.extend(cur.take());
            out.push(MdBlock::Rule);
            continue;
        }
        if let Some(cells) = parse_table_row(t) {
            match &mut cur {
                Some(MdBlock::Table { rows, header }) => {
                    if rows.len() == 1 && !*header && is_table_sep(&cells) {
                        *header = true;
                    } else {
                        rows.push(cells);
                    }
                }
                _ => {
                    out.extend(cur.take());
                    cur = Some(MdBlock::Table { rows: vec![cells], header: false });
                }
            }
            continue;
        }
        if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("## ")).or_else(|| t.strip_prefix("# ")) {
            out.extend(cur.take());
            out.push(MdBlock::Heading(h.replace("**", "")));
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            let q = q.strip_prefix(' ').unwrap_or(q);
            match &mut cur {
                Some(MdBlock::Quote(acc)) => {
                    acc.push('\n');
                    acc.push_str(q);
                }
                _ => {
                    out.extend(cur.take());
                    cur = Some(MdBlock::Quote(q.to_string()));
                }
            }
            continue;
        }
        if let Some((done, rest)) = check_marker(t) {
            out.extend(cur.take());
            let level = ((line.len() - t.len()) / 2).min(3);
            cur = Some(MdBlock::Check { level, done, text: rest.to_string() });
            continue;
        }
        if let Some((marker, rest)) = list_marker(t) {
            out.extend(cur.take());
            let level = ((line.len() - t.len()) / 2).min(3);
            cur = Some(MdBlock::Item { level, marker, text: rest.to_string() });
            continue;
        }
        // Linha comum: continua o bloco aberto (no item e na citação, como continuação do texto).
        match &mut cur {
            Some(MdBlock::Item { text, .. }) | Some(MdBlock::Check { text, .. }) => {
                text.push(' ');
                text.push_str(t);
            }
            Some(MdBlock::Quote(acc)) => {
                acc.push(' ');
                acc.push_str(t);
            }
            Some(MdBlock::Para(acc)) => {
                acc.push('\n');
                acc.push_str(line);
            }
            _ => {
                out.extend(cur.take());
                cur = Some(MdBlock::Para(line.to_string()));
            }
        }
    }
    // Bloco aberto e ainda sem fecho (a resposta está chegando): já é código, mesmo vazio, para
    // não aparecer como texto e pular para bloco quando o fecho chegar.
    if let Some((lang, body)) = code {
        out.push(MdBlock::Code { lang, text: body.trim_end().to_string() });
    }
    out.extend(cur);
    out
}

const MD_CACHE_MAX: usize = 512;

fn md_blocks_cached(cache: &mut HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>, text: &str) -> std::sync::Arc<[MdBlock]> {
    let key = text_sig(text);
    if let Some((cached_text, blocks)) = cache.get(&key)
        && cached_text == text
    {
        return std::sync::Arc::clone(blocks);
    }
    if cache.len() >= MD_CACHE_MAX {
        cache.clear();
    }
    let blocks: std::sync::Arc<[MdBlock]> = md_blocks(text).into();
    cache.insert(key, (text.to_string(), std::sync::Arc::clone(&blocks)));
    blocks
}

/// Texto do agente com o básico de Markdown: títulos, listas (com recuo nas linhas que quebram),
/// checkboxes, citações, tabelas, divisores, blocos de código, `código`, **negrito**, *itálico* e links.
fn markdown_lite_cached(ui: &mut Ui, text: &str, p: &Palette, cache: &mut HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>) {
    let blocks = md_blocks_cached(cache, text);
    markdown_lite_blocks(ui, &blocks, p);
}

fn markdown_lite_blocks(ui: &mut Ui, blocks: &[MdBlock], p: &Palette) {
    const SIZE: f32 = theme::FS_READ;
    // Ritmo do texto (somado aos 6 px entre itens do egui): 14 entre blocos, 6 entre itens de
    // lista e 18 antes de um título. Depois do último bloco, nada (nem `add_space(0.0)`, que
    // estica o retângulo até o espaço entre itens): quem desenha a mensagem decide o que vem embaixo.
    const BLOCK: f32 = 8.0;
    for (k, b) in blocks.iter().enumerate() {
        let next_is_item = matches!(blocks.get(k + 1), Some(MdBlock::Item { .. } | MdBlock::Check { .. }));
        let gap = if k + 1 == blocks.len() { 0.0 } else { BLOCK };
        let space = |ui: &mut Ui, s: f32| {
            if s > 0.0 {
                ui.add_space(s);
            }
        };
        match b {
            MdBlock::Para(t) => {
                md_text(ui, t.trim_end(), p, p.ink);
                space(ui, gap);
            }
            MdBlock::Heading(h) => {
                if k > 0 {
                    ui.add_space(4.0);
                }
                let r = ui.label(RichText::new(h).font(theme::semibold(theme::FS_TITLE))).rect;
                // Quem desenha uma resposta longa recolhe onde fica cada título (o índice no alto).
                ui.data_mut(|d| {
                    if let Some(mut tops) = d.get_temp::<Vec<f32>>(heading_sink_id()) {
                        tops.push(r.top());
                        d.insert_temp(heading_sink_id(), tops);
                    }
                });
            }
            MdBlock::Code { lang, text } => {
                code_block(ui, text, Some(lang), p);
                space(ui, gap);
            }
            MdBlock::Rule => {
                ui.add_space(4.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, p.border));
                space(ui, gap);
            }
            MdBlock::Check { level, done, text } => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(*level as f32 * 20.0 + 4.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, SIZE * 1.5), Sense::hover());
                    let box_r = egui::Rect::from_center_size(r.left_center() + Vec2::new(7.0, 0.0), Vec2::splat(13.0));
                    if *done {
                        ui.painter().rect_filled(box_r, CornerRadius::same(3), p.accent);
                        paint_icon(ui.painter(), box_r.center(), "✓", 10.0, if p.dark { p.page } else { Color32::WHITE });
                    } else {
                        ui.painter().rect_stroke(box_r, CornerRadius::same(3), Stroke::new(1.2, p.border_strong), egui::StrokeKind::Inside);
                    }
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        md_text(ui, text, p, if *done { p.text2 } else { p.ink });
                    });
                });
                space(ui, if next_is_item { 0.0 } else { gap });
            }
            MdBlock::Item { level, marker, text } => {
                // O marcador fica numa coluna própria: as linhas que quebram alinham com o texto.
                let font = FontId::proportional(SIZE);
                let mark_w = ui.painter().layout_no_wrap(marker.clone(), font.clone(), Color32::PLACEHOLDER).size().x.max(8.0) + 8.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(*level as f32 * 20.0 + 4.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(mark_w, SIZE * 1.5), Sense::hover());
                    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, marker, font, p.text2);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        md_text(ui, text, p, p.ink);
                    });
                });
                space(ui, if next_is_item { 0.0 } else { gap });
            }
            MdBlock::Quote(t) => {
                let r = ui
                    .horizontal_top(|ui| {
                        ui.add_space(16.0);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            md_text(ui, t, p, p.text2);
                        });
                    })
                    .response
                    .rect;
                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(r.left() + 2.0, r.top() + 3.0), egui::pos2(r.left() + 5.0, r.bottom() - 3.0)), CornerRadius::same(2), p.border_strong);
                space(ui, gap);
            }
            MdBlock::Table { rows, header } => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                if cols > 0 {
                    egui::Frame::new().fill(p.code_bg).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).show(ui, |ui| {
                        egui::ScrollArea::horizontal().id_salt(("md-table", k)).auto_shrink([false, true]).show(ui, |ui| {
                            egui::Grid::new(("md-grid", k)).num_columns(cols).spacing(Vec2::new(16.0, 6.0)).show(ui, |ui| {
                                for (ri, row) in rows.iter().enumerate() {
                                    let is_head = *header && ri == 0;
                                    for ci in 0..cols {
                                        let cell = row.get(ci).map(String::as_str).unwrap_or("");
                                        let rt = if is_head {
                                            RichText::new(cell).font(theme::medium(theme::FS_SMALL)).color(p.ink)
                                        } else {
                                            RichText::new(cell).size(theme::FS_SMALL).color(p.text2)
                                        };
                                        egui::Frame::NONE.inner_margin(Margin::symmetric(10, 5)).show(ui, |ui| {
                                            ui.add(egui::Label::new(rt).selectable(true));
                                        });
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                    });
                }
                space(ui, gap);
            }
        }
    }
}

fn find_highlight_id() -> Id {
    Id::unique("busca-conversa-ativa")
}

/// Um parágrafo com marcação no meio do texto. Os links abrem no navegador (só http, https e mailto).
fn md_text(ui: &mut Ui, text: &str, p: &Palette, color: Color32) {
    let (mut job, links) = inline_job(text, p, 14.5, color);
    job.wrap.max_width = ui.available_width();
    let galley = ui.painter().layout_job(job);
    // O fundo do `código` e dos trechos buscados vão por baixo do texto, com cantos arredondados.
    let slot = ui.painter().add(egui::Shape::Noop);
    let resp = ui.add(egui::Label::new(galley.clone()).selectable(true));
    let at = resp.rect.min.to_vec2();
    let fill = p.page.lerp_to_gamma(p.highlight, 0.75);
    let mut shapes: Vec<egui::Shape> = inline_code_rects(&galley).into_iter().map(|r| egui::Shape::rect_filled(r.translate(at), CornerRadius::same(theme::RADIUS_XS), fill)).collect();
    if let Some(q) = ui.data(|d| d.get_temp::<String>(find_highlight_id())) {
        let mark = search_mark(p);
        shapes.extend(find_match_rects(&galley, &q).into_iter().map(|r| egui::Shape::rect_filled(r.translate(at), CornerRadius::same(theme::RADIUS_XS), mark)));
    }
    ui.painter().set(slot, egui::Shape::Vec(shapes));
    if links.is_empty() {
        return;
    }
    let Some(pos) = resp.hover_pos() else { return };
    let local = pos - at;
    if !galley.rect.contains(local) {
        return;
    }
    let ci = galley.cursor_from_pos(local.to_vec2()).index.0;
    if let Some((range, url)) = links.iter().find(|(r, _)| r.contains(&ci)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let clicked = resp.clicked();
        // Caminho de arquivo no `código`: abre no painel do projeto (quem desenha a conversa atende).
        if let Some(file) = url.strip_prefix(FILE_LINK) {
            // O sublinhado aparece agora (com o caminho numa linha só; quebrado, basta a mãozinha).
            let a = galley.pos_from_cursor(egui::text::CCursor::new(range.start));
            let b = galley.pos_from_cursor(egui::text::CCursor::new(range.end));
            if (a.center().y - b.center().y).abs() < 1.0 {
                let y = at.y + a.center().y + theme::MONO * 0.6;
                ui.painter().hline(at.x + a.left()..=at.x + b.left(), y, Stroke::new(1.0, p.text2));
            }
            resp.on_hover_text(format!("Abrir {file} no painel"));
            if clicked {
                ui.data_mut(|d| d.insert_temp(file_request_id(), file.to_string()));
            }
            return;
        }
        resp.on_hover_text(url);
        if clicked {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
}

/// Estilo de um trecho do texto: negrito, itálico e, nos links, o endereço.
#[derive(Clone, Debug, Default, PartialEq)]
struct Span {
    text: String,
    bold: bool,
    italic: bool,
    link: Option<String>,
}

/// Endereço que pode virar link: só http, https e mailto, sem espaços.
fn safe_url(u: &str) -> Option<String> {
    let ok = ["http://", "https://", "mailto:"].iter().any(|s| u.starts_with(s)) && !u.contains(char::is_whitespace);
    ok.then(|| u.to_string())
}

/// Lê **negrito**, *itálico*, [texto](url) e endereços soltos (https://…) num trecho sem código.
fn inline_spans(seg: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let (mut bold, mut italic) = (false, false);
    let mut buf = String::new();
    let flush = |out: &mut Vec<Span>, buf: &mut String, bold: bool, italic: bool| {
        if !buf.is_empty() {
            out.push(Span { text: std::mem::take(buf), bold, italic, link: None });
        }
    };
    let mut i = 0;
    while i < seg.len() {
        let rest = &seg[i..];
        if rest.starts_with("**") {
            flush(&mut out, &mut buf, bold, italic);
            bold = !bold;
            i += 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix('*') {
            // Itálico só com texto colado no asterisco e um asterisco que feche: "2 * 3" fica como está.
            let opens = !italic && after.starts_with(|c: char| !c.is_whitespace() && c != '*') && after.contains('*');
            if italic || opens {
                flush(&mut out, &mut buf, bold, italic);
                italic = !italic;
                i += 1;
                continue;
            }
        }
        if rest.starts_with('[')
            && let Some(mid) = rest.find("](")
            && let Some(end) = rest[mid + 2..].find(')')
            && let Some(url) = safe_url(&rest[mid + 2..mid + 2 + end])
            && mid > 1
        {
            flush(&mut out, &mut buf, bold, italic);
            out.push(Span { text: rest[1..mid].to_string(), bold, italic, link: Some(url) });
            i += mid + 3 + end;
            continue;
        }
        if (rest.starts_with("https://") || rest.starts_with("http://")) && (i == 0 || seg[..i].ends_with(|c: char| c.is_whitespace() || c == '(')) {
            let len = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
            // Pontuação no fim fica fora do link ("veja https://x.com.").
            let url = rest[..len].trim_end_matches(['.', ',', ';', ':', ')', '!', '?']);
            if let Some(u) = safe_url(url) {
                flush(&mut out, &mut buf, bold, italic);
                out.push(Span { text: url.to_string(), bold, italic, link: Some(u) });
                i += url.len();
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or(' ');
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut out, &mut buf, bold, italic);
    out
}

/// Monta o texto com `código` em fonte fixa (o fundo vem de `inline_code_rects`), **negrito**,
/// *itálico* e links. Devolve também onde está cada link, em índices de letra.
fn inline_job(text: &str, p: &Palette, size: f32, color: Color32) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, String)>) {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    let mut chars = 0;
    let normal = TextFormat { font_id: FontId::proportional(size), color, line_height: Some(size * 1.5), ..Default::default() };
    let strong = if p.dark { Color32::WHITE } else { Color32::BLACK };
    // Mono no tamanho único de código (12,5), um pouco menor que o texto.
    let code = TextFormat { font_id: FontId::monospace(theme::MONO), color: p.ink, line_height: Some(size * 1.5), ..Default::default() };
    let mut after_code = false;
    for (seg, is_code) in split_inline_code(text) {
        // Respiro dos dois lados do código, onde o fundo arredondado cabe.
        let pad = if is_code || after_code { CODE_PAD_X * 2.0 } else { 0.0 };
        after_code = is_code;
        if is_code {
            let n = seg.chars().count();
            match file_ref(&seg) {
                // Caminho de arquivo: abre no painel. O sublinhado só vem com o mouse em cima
                // (`md_text`); parado, é código como os outros.
                Some(path) => {
                    links.push((chars..chars + n, format!("{FILE_LINK}{path}")));
                    job.append(&seg, pad, code.clone());
                }
                None => job.append(&seg, pad, code.clone()),
            }
            chars += n;
            continue;
        }
        for (k, sp) in inline_spans(&seg).into_iter().enumerate() {
            let mut f = normal.clone();
            if sp.bold {
                f.color = strong;
            }
            f.italics = sp.italic;
            if sp.link.is_some() {
                f.color = p.accent;
                f.underline = Stroke::new(1.0, p.accent.gamma_multiply(0.5));
            }
            let n = sp.text.chars().count();
            if let Some(url) = sp.link {
                links.push((chars..chars + n, url));
            }
            job.append(&sp.text, if k == 0 { pad } else { 0.0 }, f);
            chars += n;
        }
    }
    (job, links)
}

/// Folga horizontal do fundo do código no meio do texto.
const CODE_PAD_X: f32 = 3.0;

/// Retângulos (relativos à galley) do fundo de cada trecho de código, linha a linha.
fn inline_code_rects(galley: &egui::Galley) -> Vec<egui::Rect> {
    // Trechos mono do texto, em índices de letra (a galley numera as letras, não os bytes).
    let sections = &galley.job.sections;
    let is_mono = |s: &egui::text::LayoutSection| s.format.font_id.family == egui::FontFamily::Monospace;
    if !sections.iter().any(is_mono) {
        return Vec::new();
    }
    // Uma passada só: os trechos vêm em ordem, então a contagem de letras anda junto com eles.
    let text = &galley.job.text;
    let mut mono: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut byte, mut chars) = (0, 0);
    for s in sections.iter() {
        let (a, b) = (s.byte_range.start.0, s.byte_range.end.0);
        chars += text[byte..a].chars().count();
        let len = text[a..b].chars().count();
        if is_mono(s) {
            mono.push(chars..chars + len);
        }
        chars += len;
        byte = b;
    }
    galley_span_rects(galley, &mono, Vec2::new(CODE_PAD_X, 1.0))
}

fn find_match_rects(galley: &egui::Galley, q: &str) -> Vec<egui::Rect> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let text = &galley.job.text;
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let (mut from, mut chars, mut last_b) = (0, 0, 0);
    while let Some(rel) = lower[from..].find(&q) {
        let start_b = from + rel;
        let end_b = start_b + q.len();
        if text.is_char_boundary(start_b) && text.is_char_boundary(end_b) {
            chars += text[last_b..start_b].chars().count();
            let len = text[start_b..end_b].chars().count();
            spans.push(chars..chars + len);
            chars += len;
            last_b = end_b;
        }
        from = end_b;
    }
    if spans.is_empty() {
        return Vec::new();
    }
    galley_span_rects(galley, &spans, Vec2::new(1.5, 1.0))
}

fn galley_span_rects(galley: &egui::Galley, spans: &[std::ops::Range<usize>], pad: Vec2) -> Vec<egui::Rect> {
    let mut out = Vec::new();
    let mut ci = 0;
    let mut at = 0;
    for placed in &galley.rows {
        let mut run: Option<egui::Rect> = None;
        for g in &placed.row.glyphs {
            while at < spans.len() && spans[at].end <= ci {
                at += 1;
            }
            let hit = spans.get(at).is_some_and(|r| r.contains(&ci));
            ci += 1;
            if hit {
                let top = g.pos.y - g.font_ascent;
                let r = egui::Rect::from_min_max(egui::pos2(g.pos.x, top), egui::pos2(g.pos.x + g.advance_width, top + g.font_height)).translate(placed.pos.to_vec2());
                run = Some(run.map_or(r, |a| a.union(r)));
            } else if let Some(r) = run.take() {
                out.push(r.expand2(pad));
            }
        }
        if let Some(r) = run {
            out.push(r.expand2(pad));
        }
        ci += usize::from(placed.ends_with_newline);
    }
    out
}

/// Divide o texto em trechos normais e trechos entre crases.
fn split_inline_code(text: &str) -> Vec<(String, bool)> {
    let parts: Vec<&str> = text.split('`').collect();
    // Número ímpar de crases: a última fica como texto normal.
    let balanced = parts.len() % 2 == 1;
    let mut out = Vec::new();
    for (k, part) in parts.iter().enumerate() {
        let is_code = k % 2 == 1 && (balanced || k + 1 < parts.len());
        if part.is_empty() {
            continue;
        }
        if k % 2 == 1 && !is_code {
            out.push((format!("`{part}"), false));
        } else {
            out.push((part.to_string(), is_code));
        }
    }
    out
}

fn tool_summary(input: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(v) => agent::tool_input_summary(&v),
        Err(_) => input.lines().next().unwrap_or("").to_string(),
    }
}

/// Corta o meio de um texto longo (ex.: caminhos): o começo e, maior, o fim ficam à vista.
fn elide_middle(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len <= n || n < 5 {
        return if len <= n { s.to_string() } else { elide_chars(s, n) };
    }
    let keep = n - 1;
    let head = keep / 3;
    let tail = keep - head;
    let start: String = s.chars().take(head).collect();
    let end: String = s.chars().skip(len - tail).collect();
    format!("{start}…{end}")
}

/// `elide_middle` na largura dada, medindo o texto de verdade (busca binária no número de letras).
fn fit_middle(painter: &egui::Painter, s: &str, font: &FontId, max_w: f32) -> String {
    let fits = |t: &str| painter.layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= max_w;
    if fits(s) {
        return s.to_string();
    }
    let (mut lo, mut hi) = (5, s.chars().count());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&elide_middle(s, mid)) { lo = mid } else { hi = mid - 1 }
    }
    elide_middle(s, lo)
}

fn elide_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

fn open_in_file_manager(path: &std::path::Path) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> store::Session {
        let mut st = Store::default();
        let p = st.add_project("A", "/tmp".into(), AgentKind::Slim, Autonomy::Edit);
        let id = st.add_session(p);
        st.session(id).unwrap().clone()
    }

    #[test]
    fn tool_end_fills_matching_tool_and_exit_closes_open_ones() {
        let mut s = session();
        let mut fin = false;
        s.messages.push(Msg::User { text: "x".into(), at_ms: 0, model: String::new() });
        apply_event(&mut s, AgentEvent::ToolStart { id: "a".into(), name: "Bash".into(), input: "{}".into() }, Some(AgentKind::Slim), &mut fin);
        apply_event(&mut s, AgentEvent::ToolStart { id: "b".into(), name: "Read".into(), input: "{}".into() }, Some(AgentKind::Slim), &mut fin);
        apply_event(&mut s, AgentEvent::ToolEnd { id: "a".into(), output: "ok".into(), is_error: true }, Some(AgentKind::Slim), &mut fin);
        assert!(matches!(&s.messages[1], Msg::Tool { output: Some(o), is_error: true, .. } if o == "ok"));
        assert!(matches!(&s.messages[2], Msg::Tool { output: None, .. }));
        apply_event(&mut s, AgentEvent::Exited { code: Some(1), stderr_tail: "boom".into() }, Some(AgentKind::Slim), &mut fin);
        assert!(fin);
        assert!(matches!(&s.messages[2], Msg::Tool { output: Some(_), .. }));
        assert!(matches!(s.messages.last(), Some(Msg::Status { is_error: true, text, .. }) if text.contains("boom")));
    }

    #[test]
    fn slim_steps_take_their_diff_skip_a_repeated_plan_and_keep_the_context() {
        let mut s = session();
        let mut fin = false;
        let todo = r#"{"todos":[{"content":"Ler","status":"pending"}]}"#;
        for ev in [
            AgentEvent::ToolStart { id: "t1".into(), name: "TodoWrite".into(), input: todo.into() },
            // A mesma lista de novo (sessão retomada): não repete, e o fim vazio dela não vira passo.
            AgentEvent::ToolStart { id: "t2".into(), name: "TodoWrite".into(), input: todo.into() },
            AgentEvent::ToolEnd { id: "t2".into(), output: String::new(), is_error: false },
            AgentEvent::ToolStart { id: "e".into(), name: "edit".into(), input: r#"{"path":"a.rs"}"#.into() },
            AgentEvent::ToolInput { id: "e".into(), input: r#"{"path":"a.rs","added":2,"removed":1}"#.into() },
            AgentEvent::ToolInput { id: "nenhum".into(), input: "x".into() },
            AgentEvent::Context { used: 1200, window: 200_000 },
            // O mesmo passo sem a lista igual: entra.
            AgentEvent::ToolStart { id: "t3".into(), name: "TodoWrite".into(), input: r#"{"todos":[]}"#.into() },
            // Fim com conteúdo de um passo que não apareceu: continua visível.
            AgentEvent::ToolEnd { id: "zz".into(), output: "saiu".into(), is_error: false },
        ] {
            apply_event(&mut s, ev, Some(AgentKind::Slim), &mut fin);
        }
        let tools: Vec<(&str, &str)> = s.messages.iter().filter_map(|m| if let Msg::Tool { id, input, .. } = m { Some((id.as_str(), input.as_str())) } else { None }).collect();
        assert_eq!(tools.iter().map(|t| t.0).collect::<Vec<_>>(), ["t1", "e", "t3", "zz"], "{tools:?}");
        assert_eq!(tools[1].1, r#"{"path":"a.rs","added":2,"removed":1}"#);
        assert_eq!(edit_stats("edit", tools[1].1), Some((2, 1)), "as contas do Slim valem mais que o texto");
        assert_eq!(s.context, (1200, 200_000));
        assert!(!fin);
    }

    #[test]
    fn compact_reads_its_instructions_and_without_an_engine_says_so() {
        assert_eq!(compact_args("/compact"), Some(""));
        assert_eq!(compact_args("/compact  foque nos testes "), Some("foque nos testes"));
        assert_eq!(compact_args("/compactar"), None);
        assert_eq!(compact_args("faça /compact"), None);
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.send(sid, "/compact".into());
        assert!(!app.runs.contains_key(&sid), "sem motor aberto não começa nada");
        let msgs = &app.store.session(sid).unwrap().messages;
        assert!(matches!(&msgs[0], Msg::User { text, .. } if text == "/compact"));
        assert!(matches!(msgs.last(), Some(Msg::Status { text, is_error: false, .. }) if text.contains("/compact depois")), "{msgs:?}");
    }

    #[test]
    fn bang_and_native_slash_commands_stay_out_of_the_agent() {
        assert_eq!(bang_command("!ls -la"), Some((false, "ls -la")));
        assert_eq!(bang_command("!& npm run build "), Some((true, "npm run build")));
        assert_eq!(bang_command("!"), Some((false, "")));
        assert_eq!(bang_command("!!"), None, "\"!!\" é texto");
        assert_eq!(bang_command("oi !ls"), None);
        assert_eq!(native_slash("/mcp trust"), Some("mcp"));
        assert_eq!(native_slash("/jobs"), Some("jobs"));
        assert_eq!(native_slash("/models"), Some("models"));
        for text in ["/compact", "/revisar-pr x", "leia /mcp", "/", "/mcpx"] {
            assert_eq!(native_slash(text), None, "{text:?}");
        }
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::ReadOnly);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        let last = |app: &App| match app.store.session(sid).unwrap().messages.last() {
            Some(Msg::Status { text, .. }) => text.clone(),
            other => format!("{other:?}"),
        };
        app.send(sid, "!ls".into());
        assert!(last(&app).contains("Acesso total"), "{}", last(&app));
        app.store.project_mut(pid).unwrap().autonomy = Autonomy::Full;
        app.send(sid, "!ls".into());
        assert!(last(&app).contains("antes de usar o !"), "{}", last(&app));
        app.send(sid, "!& ".into());
        assert_eq!(last(&app), "Use !& COMANDO.");
        app.send(sid, "/jobs".into());
        assert_eq!(last(&app), "Nenhum comando em segundo plano nesta conversa.");
        app.send(sid, "/mcp".into());
        assert!(last(&app).contains("use o /mcp depois"), "{}", last(&app));
        // O modo Código também roda o "!" (ele tem acesso total).
        app.store.project_mut(pid).unwrap().autonomy = Autonomy::Code;
        app.send(sid, "!ls".into());
        assert!(last(&app).contains("antes de usar o !"), "{}", last(&app));
        app.store.project_mut(pid).unwrap().autonomy = Autonomy::Plan;
        app.send(sid, "!ls".into());
        assert!(last(&app).contains("Acesso total e Código"), "{}", last(&app));
        assert!(!app.runs.contains_key(&sid), "nenhum deles começou o agente");
    }

    #[test]
    fn mode_command_switches_the_project_mode_like_the_terminal() {
        assert_eq!(mode_arg("code"), Some(Autonomy::Code));
        assert_eq!(mode_arg("auto"), Some(Autonomy::Full));
        assert_eq!(mode_arg("Read-Only"), Some(Autonomy::ReadOnly));
        assert_eq!(mode_arg("readonly"), Some(Autonomy::ReadOnly));
        assert_eq!(mode_arg("plan"), Some(Autonomy::Plan));
        assert_eq!(mode_arg(""), None);
        assert_eq!(mode_arg("edit"), None);
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Full);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        let mode = |app: &App| app.store.project(pid).unwrap().autonomy;
        app.send(sid, "/mode code".into());
        assert_eq!(mode(&app), Autonomy::Code);
        assert_eq!(app.session_mode(sid), slim_core::OperatingMode::Code);
        app.send(sid, "/mode auto".into());
        assert_eq!(mode(&app), Autonomy::Full);
        app.send(sid, "/mode turbo".into());
        assert_eq!(mode(&app), Autonomy::Full, "modo que não existe não muda nada");
        assert!(matches!(app.store.session(sid).unwrap().messages.last(), Some(Msg::Status { text, .. }) if text == "Uso: /mode auto|read-only|plan|code"));
        // Num agente sem o modo Code, "/mode code" só explica o uso.
        app.store.project_mut(pid).unwrap().agent = AgentKind::Mock;
        app.send(sid, "/mode code".into());
        assert_eq!(mode(&app), Autonomy::Full);
        assert!(!app.runs.contains_key(&sid), "trocar de modo não começa o agente");
    }

    #[test]
    fn notices_from_an_engine_reach_only_their_conversation() {
        use crate::slim::Notice;
        let dir = PathBuf::from("/tmp/proj-avisos");
        let mut st = Store::default();
        let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Full);
        let sid = st.add_session(pid);
        let s = st.session_mut(sid).unwrap();
        s.agent_session = Some("tui-avisos".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        let mut app = App::new(st, None, None);
        app.apply_notice(&dir, "tui-avisos", Notice::Text { text: "mcp: docs falhou".into(), is_error: true });
        app.apply_notice(&dir, "tui-avisos", Notice::JobOutput { id: "job_1".into(), command: "npm run dev".into(), text: "pronto".into() });
        app.apply_notice(&dir, "tui-avisos", Notice::JobOutput { id: "job_2".into(), command: String::new(), text: " ".into() });
        // O navegador já abriu (o Slim abriu): não abre de novo. Endereço que não é web nunca abre.
        app.apply_notice(&dir, "tui-avisos", Notice::McpLogin { name: "web".into(), url: "https://exemplo.invalid/login".into(), opened: true });
        app.apply_notice(&dir, "tui-avisos", Notice::McpLogin { name: "web".into(), url: "file:///etc/passwd".into(), opened: false });
        app.apply_notice(&dir, "outra-sessao", Notice::Text { text: "de ninguém".into(), is_error: false });
        app.apply_notice(Path::new("/outra/pasta"), "tui-avisos", Notice::Text { text: "de outra pasta".into(), is_error: false });
        let msgs = &app.store.session(sid).unwrap().messages;
        assert_eq!(msgs.len(), 5, "{msgs:?}");
        assert!(matches!(&msgs[0], Msg::Status { text, is_error: true, .. } if text == "mcp: docs falhou"));
        assert!(matches!(&msgs[1], Msg::Tool { name, input, output: Some(o), .. } if name == "shell" && input == r#"{"command":"npm run dev"}"# && o == "pronto"));
        assert!(matches!(&msgs[2], Msg::Tool { input, output: Some(o), .. } if input == r#"{"command":"job_2"}"# && o == "(sem saída até agora)"));
        assert!(matches!(&msgs[3], Msg::Status { text, .. } if text.contains("página que abriu")));
        assert!(matches!(&msgs[4], Msg::Status { text, .. } if text.ends_with("abra no navegador: file:///etc/passwd")));
        assert!(!open_url("file:///etc/passwd") && !open_url("javascript:alert(1)"));
    }

    #[test]
    fn a_finished_background_job_replaces_the_step_that_launched_it() {
        let mut s = session();
        let mut fin = false;
        let outputs = |s: &store::Session| -> Vec<Option<String>> { s.messages.iter().filter_map(|m| if let Msg::Tool { output, .. } = m { Some(output.clone()) } else { None }).collect() };
        apply_event(&mut s, AgentEvent::ToolStart { id: "j".into(), name: "shell".into(), input: r#"{"command":"sleep 5"}"#.into() }, Some(AgentKind::Slim), &mut fin);
        apply_event(&mut s, AgentEvent::ToolEnd { id: "j".into(), output: "job_1 iniciado".into(), is_error: false }, Some(AgentKind::Slim), &mut fin);
        apply_event(&mut s, AgentEvent::ToolEnd { id: "j".into(), output: "pronto".into(), is_error: true }, Some(AgentKind::Slim), &mut fin);
        assert_eq!(outputs(&s), [Some("pronto".to_string())], "a saída final fica no mesmo passo");
        assert!(matches!(s.messages.last(), Some(Msg::Tool { is_error: true, .. })));
        // Um fim vazio depois não apaga a saída.
        apply_event(&mut s, AgentEvent::ToolEnd { id: "j".into(), output: String::new(), is_error: false }, Some(AgentKind::Slim), &mut fin);
        assert_eq!(outputs(&s), [Some("pronto".to_string())]);
    }

    #[test]
    fn steered_and_returned_messages_move_between_the_chat_and_the_queue() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        let (h, tx) = crate::slim::scripted_run();
        app.runs.insert(sid, h);
        let user_texts = |app: &App| -> Vec<String> {
            app.store.session(sid).unwrap().messages.iter().filter_map(|m| if let Msg::User { text, .. } = m { Some(text.clone()) } else { None }).collect()
        };
        tx.send(AgentEvent::Activity("Conferindo o login".into())).unwrap();
        tx.send(AgentEvent::Paused(Some("sem rede".into()))).unwrap();
        tx.send(AgentEvent::Steered("mais curto".into())).unwrap();
        app.pump();
        assert_eq!(user_texts(&app), ["mais curto"]);
        assert_eq!(app.activity.get(&sid).map(String::as_str), Some("Conferindo o login"));
        assert_eq!(app.paused.get(&sid).map(String::as_str), Some("sem rede"));
        // O que já estava na fila vai depois do que o Slim devolveu.
        app.queued.insert(sid, vec!["depois".into()]);
        tx.send(AgentEvent::Paused(None)).unwrap();
        tx.send(AgentEvent::TextDelta("ok".into())).unwrap();
        tx.send(AgentEvent::Requeue { text: "mais curto".into(), shown: true }).unwrap();
        tx.send(AgentEvent::Requeue { text: "e em pt".into(), shown: false }).unwrap();
        app.pump();
        assert!(user_texts(&app).is_empty(), "a devolvida sai da conversa");
        assert_eq!(app.queued.get(&sid).cloned(), Some(vec!["mais curto\n\ne em pt\n\ndepois".to_string()]));
        assert!(!app.activity.contains_key(&sid), "o conteúdo que chega substitui a atividade");
        assert!(!app.paused.contains_key(&sid));
        assert!(app.runs.contains_key(&sid));
    }

    #[test]
    fn commands_written_while_the_agent_works_run_now_or_wait_and_stay_apart_in_the_queue() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        let (h, _tx) = crate::slim::scripted_run();
        app.runs.insert(sid, h);
        let user_texts = |app: &App| -> Vec<String> {
            app.store.session(sid).unwrap().messages.iter().filter_map(|m| if let Msg::User { text, .. } = m { Some(text.clone()) } else { None }).collect()
        };
        // Um `!` comum espera o fim da execução: o texto fica no campo.
        assert_eq!(app.command_while_running(sid, "!ls"), Some(false));
        assert!(!app.steer(sid, "!ls".into()));
        assert!(user_texts(&app).is_empty());
        // `!&` roda já, na conversa (aqui o modo recusa), sem entrar na fila.
        assert_eq!(app.command_while_running(sid, "!& sleep 1"), Some(true));
        assert_eq!(user_texts(&app), ["!& sleep 1"]);
        // `/compact` antes de o Slim abrir a sessão: espera.
        assert_eq!(app.command_while_running(sid, "/compact"), Some(false));
        // Texto e skills seguem como mensagem.
        assert_eq!(app.command_while_running(sid, "oi"), None);
        assert_eq!(app.command_while_running(sid, "/revisar"), None);
        assert!(app.queued.is_empty() && app.runs.contains_key(&sid));
        // Na fila, textos seguidos vão juntos e um comando vai sozinho.
        for t in ["um", "dois", "/revisar", "três"] {
            app.enqueue(sid, t.into());
        }
        assert_eq!(app.queued[&sid], ["um\n\ndois", "/revisar", "três"]);
        // O que o Slim devolveu vai na frente.
        app.queue_front(sid, vec!["devolvida".into(), "!& ls".into()]);
        assert_eq!(app.queued[&sid], ["devolvida", "!& ls", "um\n\ndois", "/revisar", "três"]);
        app.queue_front(sid, vec!["outra".into()]);
        assert_eq!(app.queued[&sid][0], "outra\n\ndevolvida", "texto com texto junta");
        assert!(is_command("  /mcp") && is_command("!ls") && is_command("!& ls") && !is_command("oi /mcp"));
    }

    #[test]
    fn after_a_stop_the_queue_waits_for_the_person() {
        let (mut app, sid, dir) = mock_app("parada");
        app.store.selected_session = Some(sid);
        let (h, tx) = crate::slim::scripted_run();
        app.runs.insert(sid, h);
        app.enqueue(sid, "depois".into());
        app.stop(sid);
        tx.send(AgentEvent::Requeue { text: "em trânsito".into(), shown: false }).unwrap();
        tx.send(AgentEvent::Exited { code: None, stderr_tail: String::new() }).unwrap();
        app.pump();
        app.send_queued();
        assert!(!app.busy(sid), "parada pela pessoa, a fila não anda sozinha");
        assert_eq!(app.queued[&sid], ["em trânsito\n\ndepois"]);
        // A pessoa manda outra mensagem: a fila volta a andar depois dela.
        app.composer = "agora".into();
        app.submit_composer();
        assert!(app.busy(sid) && !app.queue_held.contains(&sid));
        let replies = |a: &App| -> Vec<String> { a.store.session(sid).unwrap().messages.iter().filter_map(|m| if let Msg::Assistant { text } = m { Some(text.clone()) } else { None }).filter(|t| t.starts_with("Recebi")).collect() };
        let t0 = Instant::now();
        while (replies(&app).len() < 2 || app.busy(sid)) && t0.elapsed() < Duration::from_secs(10) {
            app.pump();
            app.send_queued();
            std::thread::sleep(Duration::from_millis(5));
        }
        // O agente de teste responde com a primeira linha; a mensagem inteira está na conversa.
        assert_eq!(replies(&app), ["Recebi: agora", "Recebi: em trânsito"]);
        assert!(app.store.session(sid).unwrap().messages.iter().any(|m| matches!(m, Msg::User { text, .. } if text == "em trânsito\n\ndepois")));
        assert!(app.queued.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_that_needs_recovery_offers_it_and_sends_the_message_again() {
        use crate::slim::Recovery;
        let (mut app, sid, dir) = mock_app("recuperar");
        let push_user = |app: &mut App, text: &str| app.store.session_mut(sid).unwrap().messages.push(Msg::User { text: text.into(), at_ms: 0, model: String::new() });
        let statuses = |app: &App| -> Vec<(String, bool)> { app.store.session(sid).unwrap().messages.iter().filter_map(|m| if let Msg::Status { text, is_error, .. } = m { Some((text.clone(), *is_error)) } else { None }).collect() };
        let refused = |app: &mut App, kind| {
            let (h, tx) = crate::slim::scripted_run();
            app.runs.insert(sid, h);
            tx.send(AgentEvent::NeedsRecovery(kind)).unwrap();
            tx.send(AgentEvent::Error("resume requires explicit recovery".into())).unwrap();
            tx.send(AgentEvent::Exited { code: Some(1), stderr_tail: String::new() }).unwrap();
            app.pump();
        };
        push_user(&mut app, "a pergunta");
        refused(&mut app, Recovery::Repair);
        let r = &app.recover[&sid];
        assert_eq!((r.kind, r.resend.as_deref(), r.confirm, r.rx.is_none()), (Recovery::Repair, Some("a pergunta"), false, true));
        assert!(!app.busy(sid));
        // Recuperada: a mensagem que não foi vai de novo.
        let (ok, rx) = std::sync::mpsc::channel();
        app.recover.get_mut(&sid).unwrap().rx = Some(rx);
        ok.send(Ok(())).unwrap();
        app.poll_recovery();
        assert!(app.recover.is_empty() && app.busy(sid));
        assert!(statuses(&app).contains(&("Sessão recuperada; a mensagem foi de novo.".to_string(), false)));
        let t0 = Instant::now();
        while app.busy(sid) && t0.elapsed() < Duration::from_secs(10) {
            app.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.busy(sid));
        // Um comando a pessoa repete; a falha da recuperação fica na conversa.
        push_user(&mut app, "/mcp");
        refused(&mut app, Recovery::AbandonPending);
        assert_eq!(app.recover[&sid].resend, None);
        let (fail, rx) = std::sync::mpsc::channel();
        app.recover.get_mut(&sid).unwrap().rx = Some(rx);
        fail.send(Err("arquivo travado".into())).unwrap();
        app.poll_recovery();
        assert!(app.recover.is_empty() && !app.busy(sid));
        assert_eq!(statuses(&app).last(), Some(&("Não consegui recuperar a sessão: arquivo travado".to_string(), true)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn closing_the_app_with_background_commands_asks_first() {
        let mut app = App::new(Store::default(), None, None);
        let ctx = headless();
        let close = || {
            let mut raw = input(0.0, vec![]);
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            raw
        };
        let cancelled = |out: &egui::FullOutput| out.viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::CancelClose));
        let jobs = crate::slim::FakeJobs::new(2);
        // Sem pedido de fechar, nada muda.
        let out = ctx.run_ui(input(0.0, vec![]), |ui| app.guard_close(ui.ctx()));
        assert!(!cancelled(&out) && app.dialog.is_none());
        // Fechar com comandos rodando: o app pergunta antes (eles param junto).
        let out = ctx.run_ui(close(), |ui| app.guard_close(ui.ctx()));
        assert!(cancelled(&out));
        assert!(matches!(app.dialog, Some(Dialog::CloseApp { jobs }) if jobs >= 2), "pelo menos os dois deste teste");
        // Confirmado: fecha sem perguntar de novo.
        app.dialog = None;
        app.close_confirmed = true;
        let out = ctx.run_ui(close(), |ui| app.guard_close(ui.ctx()));
        assert!(!cancelled(&out) && app.dialog.is_none());
        drop(jobs);
    }

    #[test]
    fn effort_levels_of_a_model_outside_the_catalog_come_from_slim() {
        use slim_core::provider::ProviderKind as K;
        assert_eq!(known_effort_levels(K::ClinePass, "deepseek-v4-pro"), Some(&["high", "max"][..]));
        assert_eq!(known_effort_levels(K::OpenDesign, "vendor/deepseek-v4-flash"), Some(&["high", "max"][..]));
        assert_eq!(known_effort_levels(K::ClinePass, "modelo-digitado"), None, "sem ajuste conhecido, a escolha é da pessoa");
        assert_eq!(known_effort_levels(K::Anthropic, "claude-opus-4-6"), Some(&["low", "medium", "high", "max"][..]));
        assert_eq!(known_effort_levels(K::Anthropic, "claude-haiku-4-5"), Some(&[][..]), "o modelo não tem esse ajuste");
        assert_eq!(known_effort_levels(K::OpenCodeGo, "nao-existe"), None);
        assert_eq!(known_effort_levels(K::OpenAiCompatible, "qualquer"), None);
        let app = App::new(Store::default(), None, None);
        let p = Some(slim_tui::api::LoginProvider::ClinePass);
        assert_eq!(app.effort_levels_for(AgentKind::Slim, p, "vendor-x/deepseek-v4-pro"), ["high", "max"]);
        assert_eq!(app.effort_levels_for(AgentKind::Slim, p, "modelo-digitado-x"), AgentKind::Slim.effort_levels());
        assert_eq!(jobs_stop_text(1), "O comando em segundo plano que está rodando vai parar.");
        assert_eq!(jobs_stop_text(3), "Os 3 comandos em segundo plano que estão rodando vão parar.");
    }

    #[test]
    fn session_id_records_agent_kind_and_done_suppresses_exit_note() {
        let mut s = session();
        let mut fin = false;
        apply_event(&mut s, AgentEvent::SessionId("z".into()), Some(AgentKind::Slim), &mut fin);
        assert_eq!(s.agent_session.as_deref(), Some("z"));
        assert_eq!(s.agent_session_kind, Some(AgentKind::Slim));
        apply_event(&mut s, AgentEvent::Done { summary: "1 s".into(), is_error: false }, None, &mut fin);
        apply_event(&mut s, AgentEvent::Exited { code: Some(0), stderr_tail: String::new() }, None, &mut fin);
        assert_eq!(s.messages.iter().filter(|m| matches!(m, Msg::Status { .. })).count(), 1);
    }

    #[test]
    fn live_deltas_grow_the_last_message_and_a_clean_exit_after_an_error_adds_nothing() {
        let mut s = session();
        let mut fin = false;
        s.messages.push(Msg::User { text: "x".into(), at_ms: 0, model: String::new() });
        for ev in [
            AgentEvent::ThinkingDelta("pen".into()),
            AgentEvent::ThinkingDelta("sando".into()),
            AgentEvent::TextDelta("Olá".into()),
            AgentEvent::Beat,
            AgentEvent::TextDelta(", mundo".into()),
            AgentEvent::ToolStart { id: "a".into(), name: "read".into(), input: "a.txt".into() },
            AgentEvent::TextDelta("Fim".into()),
        ] {
            apply_event(&mut s, ev, Some(AgentKind::Slim), &mut fin);
        }
        assert!(matches!(&s.messages[1], Msg::Thinking { text, .. } if text == "pensando"));
        assert!(matches!(&s.messages[2], Msg::Assistant { text } if text == "Olá, mundo"));
        assert!(matches!(&s.messages[4], Msg::Assistant { text } if text == "Fim"));
        assert_eq!(s.messages.len(), 5);
        apply_event(&mut s, AgentEvent::Error("sem login".into()), None, &mut fin);
        apply_event(&mut s, AgentEvent::Exited { code: Some(0), stderr_tail: String::new() }, None, &mut fin);
        assert!(fin);
        assert!(matches!(s.messages.last(), Some(Msg::Status { text, is_error: true, .. }) if text == "sem login"));
        assert_eq!(s.messages.len(), 6);
    }

    #[test]
    fn submit_without_project_does_not_create_session() {
        let mut app = App::new(Store::default(), None, None);
        app.composer = "oi".into();
        app.submit_composer();
        assert!(app.store.sessions.is_empty());
        assert_eq!(app.composer, "oi");
    }

    #[test]
    fn submit_with_missing_folder_reports_error_in_session() {
        let mut st = Store::default();
        let pid = st.add_project("A", PathBuf::from("/nao/existe/projeto"), AgentKind::Mock, Autonomy::Edit);
        let mut app = App::new(st, None, None);
        app.draft_project = Some(pid);
        app.composer = "olá".into();
        app.submit_composer();
        let s = &app.store.sessions[0];
        assert_eq!(s.title, "olá");
        assert!(matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. })));
        assert!(app.runs.is_empty());
    }

    #[test]
    fn inline_code_split_handles_unbalanced_backticks() {
        assert_eq!(split_inline_code("use `ls` agora"), vec![("use ".into(), false), ("ls".into(), true), (" agora".into(), false)]);
        assert_eq!(split_inline_code("a `b"), vec![("a ".into(), false), ("`b".into(), false)]);
        assert_eq!(split_inline_code("``"), Vec::<(String, bool)>::new());
    }

    #[test]
    fn tool_icons_and_durations() {
        assert_eq!(tool_icon("Bash").1, "Rodou");
        assert_eq!(tool_icon("shell_job"), (">_", "Leu a saída".to_string()));
        assert_eq!(running_verb("Leu a saída"), "Lendo a saída");
        assert_eq!(tool_icon("mcp__x__y").1, "mcp__x__y");
        // O programa do modo Code e as chamadas que ele faz, com os verbos do terminal.
        assert_eq!(tool_icon("codemode"), ("code", "Executou programa".to_string()));
        assert_eq!(running_verb("Executou programa"), "Executando programa");
        assert_eq!(run_noun("Executou programa", 3), "3 programas");
        assert_eq!(tool_icon("code_intel"), ("⌕", "Analisou".to_string()));
        assert_eq!(running_verb("Analisou"), "Analisando");
        assert_eq!(tool_icon("mcp"), ("plug", "Chamou".to_string()));
        assert_eq!(running_verb("Chamou"), "Chamando");
        assert!(!is_edit_tool("codemode"), "o programa não é edição: as edições dele são passos próprios");
        assert_eq!(fmt_secs(5), "5 s");
        assert_eq!(fmt_secs(125), "2 min 5 s");
    }

    #[test]
    fn the_logo_ring_keeps_its_proportion_and_a_visible_line() {
        // Grande: a mesma razão linha/raio do ícone (6,5 para 42,5).
        assert!((logo_ring_width(42.5) - 6.5).abs() < 1e-4);
        // Pequeno (a marca de 14 px ao lado do modelo): a linha não afina abaixo de 1,3 px.
        assert_eq!(logo_ring_width(7.0), 1.3);
    }

    #[test]
    fn step_times_start_at_one_second() {
        assert_eq!(step_took(1_000, 1_999), "", "menos de 1 s é ruído");
        assert_eq!(step_took(1_000, 2_000), "1,0 s");
        assert_eq!(step_took(1_000, 5_200), "4,2 s");
        assert_eq!(step_took(0, 9_000), "", "sem começo conhecido");
        assert_eq!(step_took(5_000, 1_000), "", "relógio voltou");
    }

    #[test]
    fn work_titles_skip_zero_seconds_and_name_thinking_only_blocks() {
        assert_eq!(work_title(false, Some(42), 4, None), "Trabalhou por 42 s, 4 passos");
        assert_eq!(work_title(false, Some(0), 2, None), "2 passos");
        assert_eq!(work_title(false, None, 1, None), "1 passo");
        assert_eq!(work_title(false, Some(3), 0, None), "Pensou por 3 s");
        assert_eq!(work_title(false, Some(0), 0, None), "Pensou");
        assert_eq!(work_title(true, Some(53), 3, None), "Trabalhando há 53 s");
        assert_eq!(work_title(true, Some(13), 3, Some("conectando ao provedor")), "Trabalhando há 13 s: conectando ao provedor");
        assert_eq!(work_title(true, Some(0), 0, None), "Trabalhando…");
        assert_eq!(work_title(true, None, 0, Some("lendo app.rs")), "Trabalhando: lendo app.rs");
    }

    #[test]
    fn narration_is_a_reply_the_agent_kept_working_after() {
        let user = || Msg::User { text: "oi".into(), at_ms: 1, model: String::new() };
        let said = |t: &str| Msg::Assistant { text: t.into() };
        let step = || Msg::Tool { id: "1".into(), name: "Read".into(), input: "{}".into(), output: Some("ok".into()), is_error: false, started_ms: 1, ended_ms: 2 };
        let done = || Msg::Status { text: "Concluído".into(), is_error: false, at_ms: 3 };
        let thought = || Msg::Thinking { text: "hm".into(), at_ms: 2 };
        let msgs = vec![user(), said("vou ler"), step(), said("agora"), thought(), said("pronto"), done(), user(), said("só isso"), user(), said("ao vivo")];
        let narr: Vec<bool> = (0..msgs.len()).map(|i| matches!(msgs[i], Msg::Assistant { .. }) && is_narration(&msgs, i)).collect();
        assert!(narr[1] && narr[3], "seguiu trabalhando depois");
        assert!(!narr[5], "a última do turno, mesmo com o status depois");
        assert!(!narr[8], "o próximo pedido encerra o turno");
        assert!(!narr[10], "a que ainda chega é a última até aqui");
    }

    #[test]
    fn a_failed_step_shows_its_exit_code_and_the_line_that_explains() {
        let own = |(c, w): (Option<&str>, Option<&str>)| (c.map(String::from), w.map(String::from));
        // Shell: o código e a linha de erro do stderr, não o "exit 1" sozinho.
        let shell = "exit 1\nstdout:\ncompilando\nstderr:\nwarning: x\nerror[E0425]: cannot find value `y`\n  --> src/a.rs:3\n";
        assert_eq!(failure_line(shell), own((Some("exit 1"), Some("error[E0425]: cannot find value `y`"))));
        // "stderr:" colado na última linha do stdout e a linha de captura ficam de fora.
        let glued = "exit 2\nstdout:\nok 1stderr:\nsem saída útil\ncapture_complete=true\n";
        assert_eq!(failure_line(glued), own((Some("exit 2"), Some("sem saída útil"))));
        // Sem linha de erro: a última do stderr; sem stderr, a última com erro do stdout.
        assert_eq!(failure_line("exit 1\nstdout:\n\nstderr:\na\nb\n"), own((Some("exit 1"), Some("b"))));
        assert_eq!(failure_line("exit 1\nstdout:\nnpm ERR! missing script\nfim\nstderr:\n"), own((Some("exit 1"), Some("npm ERR! missing script"))));
        // Mensagem solta (outra ferramenta): a linha de erro, senão a primeira.
        assert_eq!(failure_line("Traceback:\n  File x\nValueError: ruim"), own((None, Some("ValueError: ruim"))));
        assert_eq!(failure_line("arquivo sumiu\ndetalhe"), own((None, Some("arquivo sumiu"))));
        // Só o código, e nada.
        assert_eq!(failure_line("exit 127\nstdout:\nstderr:\n"), own((Some("exit 127"), None)));
        assert_eq!(failure_line("  \n"), (None, None));
        // "exit" que não é código fica como mensagem; linha enorme corta.
        assert_eq!(failure_line("exit now please"), own((None, Some("exit now please"))));
        // O programa que falhou: o erro dele, sem o recado para o modelo.
        let failed = "codemode failed after 0 tool call(s); stored values and prior tool effects remain, do not replay the cell automatically.\nError: Unexpected identifier 'pathsFound'\n    at eval_script:44:22";
        assert_eq!(step_failure("codemode", failed), own((None, Some("Unexpected identifier 'pathsFound'"))));
        assert_eq!(step_failure("shell", "exit 1\nstdout:\nstderr:\nruim\n"), own((Some("exit 1"), Some("ruim"))));
        assert_eq!(program_note("null\nconsole:\n\npatched a.swift; 2 edits applied").as_deref(), Some("patched a.swift; 2 edits applied"));
        assert_eq!(program_note("{\"ok\":true}\nconsole:\nlog").as_deref(), Some("{\"ok\":true}"));
        assert_eq!(program_note("null"), None);
        assert_eq!(program_note(""), None);
        assert_eq!(program_note(&"x".repeat(200)).map(|n| n.chars().count()), Some(61));
        let long = "e".repeat(300);
        assert_eq!(failure_line(&long).1.map(|w| w.chars().count()), Some(201));
    }

    #[test]
    fn job_notices_read_as_background_steps() {
        let j = job_notice("shell-183 · falhou · exit 1 · 4s").expect("aviso de job");
        assert_eq!((j.id, j.outcome.as_str(), j.secs, j.failed), ("shell-183", "falhou · exit 1", Some(4), true));
        let j = job_notice(" shell-7 · cancelado ").expect("sem tempo");
        assert_eq!((j.outcome.as_str(), j.secs, j.failed), ("cancelado", None, false));
        assert!(job_notice("shell-9 · perdido · 12s").is_some_and(|j| j.failed && j.secs == Some(12)));
        for not in ["shell-183", "shell-x · falhou", "shell- · falhou", "Concluído", "shell-1 · falhou\nmais", "Resumindo · shell-1 · falhou"] {
            assert!(job_notice(not).is_none(), "{not:?}");
        }
    }

    #[test]
    fn the_changes_card_only_closes_the_turn() {
        let user = || Msg::User { text: "oi".into(), at_ms: 1, model: String::new() };
        let step = || Msg::Tool { id: "1".into(), name: "Edit".into(), input: "{}".into(), output: Some("ok".into()), is_error: false, started_ms: 1, ended_ms: 2 };
        let said = || Msg::Assistant { text: "pronto".into() };
        let status = |t: &str| Msg::Status { text: t.into(), is_error: false, at_ms: 3 };
        let error = || Msg::Status { text: "caiu".into(), is_error: true, at_ms: 3 };
        let hosts = |msgs: &[Msg], running: bool| -> Vec<usize> { (0..msgs.len()).filter(|&i| hosts_changes_card(msgs, i, running)).collect() };
        // Um aviso no meio do turno (job, compactação) não leva; o "Concluído" do fim leva.
        let msgs = vec![user(), step(), status("shell-1 · falhou · exit 1 · 4s"), status("Resumindo"), step(), said(), status("Concluído: US$ 0,01")];
        assert_eq!(hosts(&msgs, false), vec![6]);
        // Avisos de job depois do fim e antes dele não mudam quem leva.
        let msgs = vec![user(), step(), said(), status("shell-1 · falhou · 4s"), status("Concluído"), status("shell-2 · cancelado")];
        assert_eq!(hosts(&msgs, false), vec![4]);
        // Sem "Concluído": o primeiro status do fim que não é erro, e só depois que o agente parou.
        let msgs = vec![user(), step(), said(), error(), status("O agente terminou."), status("outra")];
        assert_eq!(hosts(&msgs, false), vec![4]);
        assert!(hosts(&msgs, true).is_empty(), "rodando, um aviso no fim ainda não fecha o turno");
        // Rodando mas com um turno novo depois: o turno antigo já fechou.
        let msgs = vec![user(), step(), status("O agente terminou."), user(), step()];
        assert_eq!(hosts(&msgs, true), vec![2]);
        // Só erro no fim: o erro leva o cartão (os arquivos mudados não somem).
        assert_eq!(hosts(&[user(), step(), error(), error()], false), vec![2]);
    }

    #[test]
    fn replies_take_the_time_of_what_came_next_and_turns_mark_a_model_switch() {
        let user = |m: &str| Msg::User { text: "oi".into(), at_ms: 1, model: m.into() };
        let said = || Msg::Assistant { text: "ok".into() };
        let step = |at: u64| Msg::Tool { id: "1".into(), name: "Read".into(), input: "{}".into(), output: Some("ok".into()), is_error: false, started_ms: at, ended_ms: at + 1 };
        let done = |at: u64| Msg::Status { text: "Concluído".into(), is_error: false, at_ms: at };
        let msgs = vec![user("A"), said(), step(0), step(50), done(90), user("A"), said(), user("B"), said(), done(0), user(""), user("B")];
        assert_eq!(reply_time(&msgs, 1), Some(50), "o primeiro com hora (o passo sem hora fica de fora)");
        assert_eq!(reply_time(&msgs, 6), None, "o próximo pedido encerra a busca");
        assert_eq!(reply_time(&msgs, 8), None);
        assert_eq!(model_switch(&msgs, 0), None, "o primeiro pedido não troca");
        assert_eq!(model_switch(&msgs, 5), None, "o mesmo modelo");
        assert_eq!(model_switch(&msgs, 7), Some("B"));
        assert_eq!(model_switch(&msgs, 10), None, "sem modelo");
        assert_eq!(model_switch(&msgs, 11), None, "compara com o último que tinha modelo");
        assert_eq!(model_switch(&msgs, 1), None, "não é pedido");
    }

    #[test]
    fn long_messages_fold_and_attachments_read_as_chips() {
        assert_eq!(user_preview("curta"), None);
        let lines: String = (1..=30).map(|n| format!("linha {n}\n")).collect();
        let head = user_preview(&lines).expect("30 linhas recolhem");
        assert_eq!(head.lines().count(), 10);
        assert!(head.ends_with("linha 10"));
        assert_eq!(user_preview(&(1..=14).map(|n| format!("l{n}\n")).collect::<String>()), None, "pouco a esconder");
        let words = "palavra ".repeat(200);
        let head = user_preview(&words).expect("1600 letras recolhem");
        assert!(head.chars().count() <= 700 && head.ends_with("palavra"), "corta num espaço: {head:?}");
        let note = "Foi junto com a mensagem:\n• src/app.rs (12 KB)\n• a saída de !cargo test\n• notas.md (3 KB: cortado, o modelo recebeu só o começo do arquivo)";
        let items = attachment_items(note).expect("anexos");
        assert_eq!(items.iter().map(|(n, _, sh)| (n.as_str(), *sh)).collect::<Vec<_>>(), vec![("app.rs", false), ("!cargo test", true), ("notas.md", false)]);
        assert_eq!(items[0].1, "src/app.rs (12 KB)");
        assert!(attachment_items("Foi junto com a mensagem:").is_none());
        assert!(attachment_items("Concluído").is_none());
        assert!(is_aside(note) && is_aside("shell-1 · falhou") && !is_aside("Concluído"));
    }

    #[test]
    fn file_paths_in_code_spans_and_code_blocks_open_in_the_panel() {
        for (code, path) in [("src/app.rs", "src/app.rs"), ("Cargo.toml", "Cargo.toml"), ("src/a.rs:42", "src/a.rs"), ("src/a.rs:42:7", "src/a.rs"), ("./web/index.tsx", "./web/index.tsx"), ("assets/logo.svg", "assets/logo.svg")] {
            assert_eq!(file_ref(code), Some(path), "{code}");
        }
        for not in ["self.store", "cargo test", "https://x.com/a.rs", "src/", "v1.2", "fmt_ms", "a.b.c()", "@types/node", "x:y.rs", ""] {
            assert_eq!(file_ref(not), None, "{not:?}");
        }
        assert_eq!(code_info("rust"), ("rust", None));
        assert_eq!(code_info("rust:src/app.rs"), ("rust", Some("src/app.rs")));
        assert_eq!(code_info("src/app.rs"), ("rs", Some("src/app.rs")));
        assert_eq!(code_info(" bash "), ("bash", None));
        // O link de arquivo fica marcado no texto montado, com o caminho sem a linha.
        let (_, links) = inline_job("veja `src/app.rs:10` e `self.x`", &theme::DARK, 14.0, Color32::BLACK);
        assert_eq!(links, vec![(5..18, format!("{FILE_LINK}src/app.rs"))]);
    }

    #[test]
    fn same_steps_in_a_row_group_and_searches_count_their_hits() {
        let tool = |name: &str, err: bool, out: Option<&str>| Msg::Tool { id: "1".into(), name: name.into(), input: "{}".into(), output: out.map(String::from), is_error: err, started_ms: 1, ended_ms: 2 };
        let ok = |name: &str| tool(name, false, Some("ok"));
        let thought = Msg::Thinking { text: "hm".into(), at_ms: 1 };
        let steps = vec![ok("Read"), ok("read"), ok("Read"), ok("Bash"), ok("Read"), ok("Read"), thought, ok("Read"), ok("Grep"), ok("Glob"), ok("grep"), tool("Read", true, Some("x")), ok("TodoWrite"), ok("TodoWrite"), ok("TodoWrite"), tool("Read", false, None)];
        assert_eq!(step_runs(&steps), vec![(0, 3), (8, 3)], "só 3 ou mais; erro, raciocínio e passo rodando quebram; tarefas ficam de fora");
        assert_eq!(run_noun("Leu", 6), "6 arquivos");
        assert_eq!(run_noun("Rodou", 1), "1 comando");
        assert_eq!(run_noun("Web", 3), "3 vezes");
        assert_eq!(search_hits("[src/a.rs]\n3: x\n4- contexto\n9: y\n[src/b.rs]\n1: z"), Some(3));
        assert_eq!(search_hits("[pattern 1] 12: x\n[pattern 2] 3: y"), Some(2));
        assert_eq!(search_hits("[no matches after full scan]"), Some(0));
        assert_eq!(search_hits("src/a.rs\nsrc/b.rs\n[skipped: node_modules]"), Some(2), "lista de arquivos");
        assert_eq!(search_hits("  \n"), None);
        let mut tail = Vec::new();
        for l in ["a", "a", " ", "b", "c", "d"] {
            push_tail(&mut tail, l);
        }
        assert_eq!(tail, ["b", "c", "d"], "até 3, sem repetir e sem linha vazia");
        let out: String = (1..=50).map(|n| format!("l{n}\n")).collect();
        let ask = fix_request_text("cargo test…", &out);
        assert!(ask.starts_with("O passo `cargo test` falhou:\n```\nl11\n") && ask.contains("l50\n```\n"), "{ask}");
    }

    #[test]
    fn errors_get_the_action_their_kind_needs() {
        assert_eq!(error_kind("provider error: 401 Unauthorized"), ErrorKind::Login);
        assert_eq!(error_kind("xAI não está conectado"), ErrorKind::Login);
        assert_eq!(error_kind("HTTP 429: rate limit, retry after 30"), ErrorKind::Limit(30));
        assert_eq!(error_kind("Too Many Requests. Try again in 12s"), ErrorKind::Limit(12));
        assert_eq!(error_kind("overloaded"), ErrorKind::Limit(20), "sem tempo, 20 s");
        assert_eq!(error_kind("429 retry after 500ms"), ErrorKind::Limit(20), "milissegundo não é segundo");
        assert_eq!(error_kind("429 retry after 9999"), ErrorKind::Limit(300), "até 5 min");
        assert_eq!(error_kind("prompt is too long: 210000 tokens"), ErrorKind::Context);
        assert_eq!(error_kind("falha na linha 1401"), ErrorKind::Other, "401 dentro de outro número");
        assert_eq!(error_kind("connection reset"), ErrorKind::Other);
        let report = error_report(" caiu \n", "GPT-5.6 Sol", 0, 0, 0);
        assert!(report.starts_with("Erro no Slim Desktop ") && report.contains("\n\ncaiu\n") && report.ends_with("Modelo: GPT-5.6 Sol"), "{report}");
        assert!(!error_report("x", "", 0, 0, 0).contains("Modelo"));
    }

    #[test]
    fn new_messages_start_where_the_person_stopped_and_long_replies_fold() {
        let user = || Msg::User { text: "oi".into(), at_ms: 1, model: String::new() };
        let said = || Msg::Assistant { text: "ok".into() };
        let step = || Msg::Tool { id: "1".into(), name: "Read".into(), input: "{}".into(), output: Some("ok".into()), is_error: false, started_ms: 1, ended_ms: 2 };
        let msgs = vec![user(), step(), step(), step(), said()];
        assert!(starts_new(&msgs, 1, 2), "o bloco de passos onde a novidade cai");
        assert!(!starts_new(&msgs, 0, 2), "o pedido antes dele não");
        assert!(starts_new(&msgs, 4, 4) && starts_new(&msgs, 4, 2));
        assert!(!starts_new(&msgs, 1, 4), "a resposta depois do bloco não está nele");
        let blocks = |n: usize, heads: &[usize]| (0..n).map(|k| if heads.contains(&k) { MdBlock::Heading("t".into()) } else { MdBlock::Para("p".into()) }).collect::<Vec<_>>();
        assert_eq!(fold_cut(&blocks(30, &[0, 3, 9])), 3, "antes do segundo título");
        assert_eq!(fold_cut(&blocks(30, &[])), 6);
        assert_eq!(fold_cut(&blocks(30, &[0, 20])), 6, "no máximo 6 blocos");
        assert_eq!(fold_cut(&blocks(2, &[])), 2);
        assert!(long_reply("x", &blocks(25, &[])) && !long_reply("x", &blocks(24, &[])));
        assert!(long_reply(&"l\n".repeat(61), &[]));
    }

    #[test]
    fn animations_ease_out_and_finish() {
        let ctx = egui::Context::default();
        let at = |t: f64| {
            let mut out = 0.0;
            let mut full = ctx.run_ui(egui::RawInput { time: Some(t), ..Default::default() }, |ui| out = anim_progress(ui.ctx(), 1.0, 0.2));
            full.textures_delta.clear();
            out
        };
        assert_eq!(at(0.5), 0.0, "antes de começar");
        let mid = at(1.1);
        assert!(mid > 0.5 && mid < 1.0, "desacelera: na metade do tempo já passou da metade ({mid})");
        assert_eq!(at(1.2), 1.0);
        assert_eq!(at(9.0), 1.0);
    }

    #[test]
    fn markdown_leaves_no_space_after_the_last_block() {
        let ctx = egui::Context::default();
        // A altura do markdown e a do mesmo texto como um parágrafo solto, sem o ritmo de blocos.
        let measure = |text: &str| {
            let blocks = md_blocks(text);
            let (mut md, mut bare, mut gap) = (0.0, 0.0, 0.0);
            let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(400.0);
                gap = ui.spacing().item_spacing.y;
                md = ui.scope(|ui| markdown_lite_blocks(ui, &blocks, &theme::DARK)).response.rect.height();
                bare = ui.scope(|ui| md_text(ui, text, &theme::DARK, theme::DARK.ink)).response.rect.height();
            });
            full.textures_delta.clear();
            (md, bare, gap)
        };
        let (one, bare_one, gap) = measure("um");
        assert!(one > 0.0);
        assert_eq!(one, bare_one, "um parágrafo só: nada embaixo dele");
        let (two, _, _) = measure("um\n\ndois");
        let (_, bare_two, _) = measure("dois");
        // Entre parágrafos continua o espaço entre itens mais os 8 do bloco.
        assert!((two - (bare_one + gap + 8.0 + bare_two)).abs() < 0.5, "um: {one}, dois: {bare_two}, juntos: {two}");
    }

    #[test]
    fn every_icon_name_has_a_glyph() {
        for g in ["＋", "✎", "⌕", "⚙", "☀", "☾", "◐", "⏱", "⋯", "▯", "◫", "▣", "💻", "⌄", "⌃", "›", "📄", "✏", ">_", "🌐", "◇", "☑", "•", "ⓘ", "☰", "A–Z", "↑", "📁", "📂", "↻", "←"] {
            assert!(lucide(g).is_some(), "{g}");
        }
        for name in ["Bash", "Read", "Edit", "Grep", "WebFetch", "Task", "TodoWrite"] {
            assert!(lucide(tool_icon(name).0).is_some(), "{name}");
        }
    }

    #[test]
    fn chevron_turns_from_right_to_down() {
        let c = egui::pos2(10.0, 10.0);
        let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 1e-4;
        // Fechado: ponta para a direita. Aberto: ponta para baixo. Fora de 0..1 fica preso nas pontas.
        assert!(near(chevron_points(c, 0.0)[1], egui::pos2(11.75, 10.0)));
        assert!(near(chevron_points(c, 1.0)[1], egui::pos2(10.0, 11.75)));
        assert_eq!(chevron_points(c, -3.0), chevron_points(c, 0.0));
        assert_eq!(chevron_points(c, 9.0), chevron_points(c, 1.0));
    }

    #[test]
    fn button_colors_follow_hover_press_and_selection() {
        let p = theme::DARK;
        let primary = Btn::new("x", Kind::Primary);
        assert_eq!(primary.colors(&p, 0.0, false).0, p.ink);
        assert_ne!(primary.colors(&p, 1.0, false).0, p.ink, "muda ao passar o mouse");
        assert_ne!(primary.colors(&p, 1.0, true).0, primary.colors(&p, 1.0, false).0, "muda ao pressionar");
        let tab = Btn::new("x", Kind::Secondary);
        assert_eq!(tab.colors(&p, 0.0, false).0.a(), 0, "sem fundo em repouso");
        assert_eq!(tab.selected(true).colors(&p, 0.0, false), (p.highlight, p.border, p.ink));
        assert_eq!(Btn::new("x", Kind::Ghost).colors(&p, 1.0, false).1, Color32::TRANSPARENT, "ghost não tem contorno");
        assert!(tab.colors(&p, 1.0, false).0.a() > p.hover.a(), "o mouse deixa um fundo mais forte que o das linhas");
    }

    #[test]
    fn settings_controls_light_up_when_chosen_or_hovered() {
        for p in [theme::LIGHT, theme::DARK] {
            // Interruptor: neutro desligado, a cor de destaque ligado; o mouse muda os dois.
            assert_eq!(switch_track(&p, 1.0, 0.0), p.accent);
            assert_ne!(switch_track(&p, 0.0, 0.0), p.accent);
            assert_ne!(switch_track(&p, 0.0, 1.0), switch_track(&p, 0.0, 0.0), "desligado responde ao mouse");
            assert_ne!(switch_track(&p, 1.0, 1.0), p.accent, "ligado responde ao mouse");
            // Segmentado: a opção sob o mouse ganha fundo; pressionada, um fundo mais forte.
            assert_eq!(seg_ghost(&p, 0.0, false).a(), 0, "sem mouse, sem fundo");
            assert!(seg_ghost(&p, 1.0, false).a() > 0);
            assert!(seg_ghost(&p, 0.0, true).a() > seg_ghost(&p, 1.0, false).a());
            // Ícone: aceso na escolhida, sem cor de destaque; o mouse acende os outros.
            assert_eq!(seg_icon_color(&p, true, 0.0), p.ink);
            assert_ne!(seg_icon_color(&p, false, 0.0), seg_icon_color(&p, false, 1.0), "o mouse acende o ícone");
            // A peça elevada fica um degrau acima do fundo de seleção comum.
            assert_ne!(theme::raised_fill(&p), p.highlight);
        }
    }

    /// Contexto do egui sem janela, com as fontes e o tema do app.
    fn headless() -> egui::Context {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        theme::apply(&ctx, &theme::DARK);
        ctx
    }

    fn input(time: f64, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1360.0, 860.0))),
            time: Some(time),
            events,
            ..Default::default()
        }
    }

    #[test]
    fn activity_says_what_the_agent_is_doing_now() {
        let tool = |name: &str, input: &str, output: Option<&str>| Msg::Tool { id: "1".into(), name: name.into(), input: input.into(), output: output.map(Into::into), is_error: false, started_ms: 1, ended_ms: 0 };
        let user = Msg::User { text: "x".into(), at_ms: 0, model: String::new() };
        assert_eq!(activity_label(&[user.clone(), tool("Edit", r#"{"file_path":"/repo/src/app.rs"}"#, None)]).as_deref(), Some("Editando app.rs"));
        assert_eq!(activity_label(&[tool("Bash", r#"{"command":"cargo test --release"}"#, None)]).as_deref(), Some("Rodando cargo test --release"));
        assert_eq!(activity_label(&[tool("mcp__x__y", "", None)]).as_deref(), Some("mcp__x__y"));
        assert_eq!(activity_label(&[Msg::Thinking { text: "hm".into(), at_ms: 0 }]).as_deref(), Some("Pensando"));
        assert_eq!(activity_label(&[Msg::Assistant { text: "Pronto".into() }]).as_deref(), Some("Escrevendo a resposta"));
        assert_eq!(activity_label(&[tool("Read", "{}", Some("ok"))]), None, "passo terminado não é andamento");
        assert_eq!(activity_label(&[user]), None);
        assert_eq!(running_verb("Leu"), "Lendo");
        assert_eq!(running_verb("Subagente"), "Subagente");
        assert_eq!(lower_first("Editando app.rs"), "editando app.rs");
        assert_eq!(lower_first(""), "");
    }

    #[test]
    fn done_line_keeps_only_what_the_header_does_not_say() {
        assert_eq!(done_label("Concluído: 48 s, 9 passos", true), "Concluído");
        assert_eq!(done_label("Concluído: 48 s, 9 passos, US$ 0,0123", true), "Concluído: US$ 0,0123");
        assert_eq!(done_label("Concluído: 48 s, 9 passos", false), "Concluído: 48 s, 9 passos", "sem passos, o resumo fica");
        assert_eq!(done_label("Concluído", true), "Concluído");
        assert_eq!(done_label("O agente terminou.", true), "O agente terminou.");
        assert_eq!(plural(1, "passo", "passos"), "1 passo");
        assert_eq!(plural(0, "passo", "passos"), "0 passos");
    }

    #[test]
    fn edits_count_lines_and_files() {
        let edit = r#"{"file_path":"src/a.rs","old_string":"a\nb","new_string":"a\nb\nc"}"#;
        assert_eq!(edit_stats("Edit", edit), Some((3, 2)));
        assert_eq!(edit_stats("Write", r#"{"file_path":"b.rs","content":"1\n2\n3\n4\n"}"#), Some((4, 0)));
        let multi = r#"{"file_path":"c.rs","edits":[{"old_string":"x","new_string":"y\nz"},{"old_string":"","new_string":"w"}]}"#;
        assert_eq!(edit_stats("MultiEdit", multi), Some((3, 1)));
        let patch = "*** Begin Patch\n*** Update File: src/m.rs\n@@\n-old\n+new\n+more\n*** End Patch";
        assert_eq!(edit_stats("apply_patch", &serde_json::json!({ "input": patch }).to_string()), Some((2, 1)));
        assert_eq!(edit_stats("Read", edit), None, "só passos de edição");
        assert_eq!(edit_stats("Edit", "{}"), None);
        assert_eq!(edited_files("Edit", edit), vec!["src/a.rs".to_string()]);
        assert_eq!(edited_files("apply_patch", &serde_json::json!({ "input": patch }).to_string()), vec!["src/m.rs".to_string()]);
        assert_eq!(edited_files("Edição", "update src/a.rs\nadd src/b.rs"), vec!["src/a.rs".to_string(), "src/b.rs".to_string()]);
        assert!(edited_files("Bash", edit).is_empty());
    }

    #[test]
    fn todo_lists_from_claude_and_codex() {
        let claude = r#"{"todos":[{"content":"Ler","status":"completed"},{"content":"Editar","status":"in_progress"},{"content":"Testar","status":"pending"}]}"#;
        assert_eq!(
            todo_items("TodoWrite", claude),
            Some(vec![("Ler".to_string(), TodoState::Done), ("Editar".to_string(), TodoState::Doing), ("Testar".to_string(), TodoState::Todo)])
        );
        let codex = r#"{"plan":[{"step":"Ler","status":"completed"}]}"#;
        assert_eq!(todo_items("update_plan", codex), Some(vec![("Ler".to_string(), TodoState::Done)]));
        assert_eq!(todo_items("TodoWrite", r#"{"todos":[]}"#), None);
        assert_eq!(todo_items("TodoWrite", "não é json"), None);
        assert_eq!(todo_items("Edit", claude), None);
    }

    #[test]
    fn todo_lists_drop_cancelled_items_and_read_other_agents() {
        let open = r#"{"todos":[{"content":"Ler","status":"completed"},{"content":"Velho","status":"cancelled"},{"content":"Editar","status":"pending"}]}"#;
        assert_eq!(todo_items("todowrite", open), Some(vec![("Ler".to_string(), TodoState::Done), ("Editar".to_string(), TodoState::Todo)]));
        let gemini = r#"{"todos":[{"description":"Testar","status":"in_progress"}]}"#;
        assert_eq!(todo_items("write_todos", gemini), Some(vec![("Testar".to_string(), TodoState::Doing)]));
        assert_eq!(todo_items("TodoWrite", r#"{"todos":[{"content":"x","status":"cancelled"}]}"#), None, "só cancelados: sem plano");
    }

    #[test]
    fn the_fixed_plan_is_the_latest_list_since_your_last_message() {
        let mut store = Store::default();
        let pid = store.add_project("p", "/tmp".into(), AgentKind::Slim, Autonomy::ReadOnly);
        let sid = store.add_session(pid);
        let mut app = App::new(store, None, None);
        let todo = |id: &str, state: &str| Msg::Tool { id: id.into(), name: "TodoWrite".into(), input: format!(r#"{{"todos":[{{"content":"Ler","status":"completed"}},{{"content":"{id}","status":"{state}"}}]}}"#), output: Some("ok".into()), is_error: false, started_ms: 0, ended_ms: 0 };
        let user = Msg::User { text: "oi".into(), at_ms: 0, model: String::new() };
        let set = |app: &mut App, msgs: Vec<Msg>| app.store.session_mut(sid).unwrap().messages = msgs;
        assert_eq!(app.current_plan(sid), None, "sem mensagens");
        set(&mut app, vec![user.clone(), todo("a", "in_progress"), Msg::Assistant { text: "…".into() }, todo("b", "pending")]);
        assert_eq!(app.current_plan(sid).unwrap()[1], ("b".to_string(), TodoState::Todo), "a versão mais nova");
        set(&mut app, vec![user.clone(), todo("a", "in_progress"), user.clone()]);
        assert_eq!(app.current_plan(sid), None, "o plano de antes da sua mensagem não volta");
        set(&mut app, vec![user.clone(), todo("cc", "in_progress")]);
        assert_eq!(app.current_plan(sid).unwrap()[1].0, "cc", "mesmo índice, entrada nova: lê de novo");
        assert_eq!(app.current_plan(sid + 1), None, "sessão que não existe");
    }

    #[test]
    fn reply_reveals_at_a_steady_pace_and_catches_up() {
        assert_eq!(reveal_step(0.0, 100, 0.1), 80.0, "atraso grande: alcança em ~0,12 s");
        // Resposta de 2.000 letras que chega inteira: à vista em menos de 0,8 s a 60 quadros/s.
        let (mut shown, mut t) = (0.0, 0.0);
        while shown < 2000.0 {
            shown = reveal_step(shown, 2000, 1.0 / 60.0);
            t += 1.0 / 60.0;
        }
        assert!(t < 0.8, "{t}");
        assert_eq!(reveal_step(98.0, 100, 0.1), 100.0, "nunca passa do texto que chegou");
        assert!((reveal_step(0.0, 10, 0.01) - REVEAL_MIN_CPS * 0.01).abs() < 1e-4, "atraso pequeno: o ritmo mínimo");
        assert_eq!(reveal_step(120.0, 100, 0.1), 100.0);
        assert_eq!(reveal_step(5.0, 100, -1.0), 5.0, "relógio para trás não volta letras");
        assert_eq!(trim_partial_fence("Veja:\n``"), "Veja:\n");
        assert_eq!(trim_partial_fence("Veja:\n```"), "Veja:\n```");
        assert_eq!(trim_partial_fence("Use `x`"), "Use `x`");
        assert_eq!(trim_partial_fence("`"), "");
        assert_eq!(md_blocks("Texto\n```rust"), vec![MdBlock::Para("Texto".into()), MdBlock::Code { lang: "rust".into(), text: String::new() }]);
    }

    #[test]
    fn eased_values_slow_down_and_reduced_motion_jumps() {
        let ctx = headless();
        let id = Id::unique("ease-test");
        let at = |t: f64, target: f32, reduce: bool| {
            let mut v = f32::NAN;
            let _ = ctx.run_ui(input(t, vec![]), |ui| {
                ui.data_mut(|d| d.insert_temp(reduce_motion_id(), reduce));
                v = ease_to(ui.ctx(), id, target, 0.2);
            });
            v
        };
        assert_eq!(at(0.0, 0.0, false), 0.0, "o primeiro valor já é o alvo");
        assert_eq!(at(1.0, 100.0, false), 0.0, "o movimento começa de onde estava");
        let mid = at(1.1, 100.0, false);
        assert!((mid - 87.5).abs() < 0.5, "na metade do tempo, 87,5% do caminho (cubic-out): {mid}");
        assert_eq!(at(1.5, 100.0, false), 100.0);
        assert_eq!(at(2.0, 0.0, true), 0.0, "com animações reduzidas vai direto");
        let _ = ctx.run_ui(input(3.0, vec![]), |ui| {
            ui.data_mut(|d| d.insert_temp(reduce_motion_id(), true));
            assert_eq!(motion(ui.ctx(), 0.18), 0.0);
            ui.data_mut(|d| d.insert_temp(reduce_motion_id(), false));
            assert_eq!(motion(ui.ctx(), 0.18), 0.18);
        });
    }

    #[test]
    fn segments_fit_their_text_and_a_switch_reports_its_click() {
        let ctx = headless();
        let items = [("a", None), ("Mais recentes", None)];
        let mut w = 0.0;
        ctx.run_ui(input(0.0, vec![]), |ui| {
            let c = seg_contents(ui, &items);
            w = seg_fit_width(ui, &items);
            assert!((w - (c[0] + c[1] + 4.0 * SEG_PAD + 2.0 * SEG_INSET)).abs() <= 1.0, "{w} {c:?}");
            assert!(c[1] > 3.0 * c[0]);
        }).textures_delta.clear();
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let run = |at: egui::Pos2, show: &mut dyn FnMut(&mut Ui) -> bool| {
            let ctx = headless();
            let mut hit = false;
            for (k, events) in [vec![egui::Event::PointerMoved(at)], vec![press(at, true)], vec![press(at, false)], vec![]].into_iter().enumerate() {
                ctx.run_ui(input(k as f64 * 0.03, events), |ui| hit |= show(ui)).textures_delta.clear();
            }
            hit
        };
        // O segmento do texto curto é estreito: 60 px já cai no segundo.
        let mut second = |ui: &mut Ui| segmented(ui, &theme::DARK, Id::unique("fit"), w, &items, 0) == Some(1);
        assert!(run(egui::pos2(60.0, 18.0), &mut second));
        let mut toggled = |ui: &mut Ui| switch(ui, &theme::DARK, false, "teste").clicked();
        assert!(run(egui::pos2(18.0, 10.0), &mut toggled));
        assert!(!run(egui::pos2(80.0, 10.0), &mut toggled), "fora do interruptor não liga");
    }

    #[test]
    fn settings_tabs_follow_command_numbers_and_arrows() {
        let ctx = headless();
        let mut app = App::new(Store::default(), None, None);
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
            ctx.run_ui(input(t, events), |ui| {
                app.settings_ui(ui);
            }).textures_delta.clear();
        };
        frame(&mut app, 0.0, vec![key(Key::Num2, egui::Modifiers::COMMAND)]);
        assert!(app.settings_tab == SettingsTab::Providers);
        frame(&mut app, 0.1, vec![key(Key::Num4, egui::Modifiers::COMMAND)]);
        assert!(app.settings_tab == SettingsTab::About);
        frame(&mut app, 0.2, vec![key(Key::Num1, egui::Modifiers::COMMAND)]);
        assert!(app.settings_tab == SettingsTab::General);
        // Tab leva o foco à primeira aba da coluna; ↓ e ↑ andam por ela e abrem a aba.
        frame(&mut app, 0.3, vec![key(Key::Tab, egui::Modifiers::NONE)]);
        frame(&mut app, 0.4, vec![]);
        frame(&mut app, 0.5, vec![key(Key::ArrowDown, egui::Modifiers::NONE)]);
        assert!(app.settings_tab == SettingsTab::Providers);
        frame(&mut app, 0.6, vec![key(Key::ArrowUp, egui::Modifiers::NONE)]);
        frame(&mut app, 0.7, vec![key(Key::ArrowUp, egui::Modifiers::NONE)]);
        assert!(app.settings_tab == SettingsTab::General, "não passa da primeira");
    }

    #[test]
    fn segmented_reports_only_a_click_on_another_option() {
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        // Trilha de 300 px a partir da borda: três segmentos de ~98 px.
        let click = |x: f32| {
            let ctx = headless();
            let at = egui::pos2(x, 20.0);
            let mut got = None;
            for (k, events) in [vec![egui::Event::PointerMoved(at)], vec![press(at, true)], vec![press(at, false)], vec![]].into_iter().enumerate() {
                let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| {
                    got = got.or(segmented(ui, &theme::DARK, Id::unique(("seg", x as i32)), 300.0, &[("a", None), ("b", Some(("eye", Color32::RED))), ("c", None)], 0));
                });
                out.textures_delta.clear();
            }
            got
        };
        assert_eq!(click(160.0), Some(1));
        assert_eq!(click(280.0), Some(2));
        assert_eq!(click(40.0), None, "a opção já escolhida não dispara de novo");
    }

    #[test]
    fn full_access_reads_as_a_choice_not_an_alert() {
        // Acesso total é uma escolha, não um alerta: cadeado aberto na cor do texto.
        assert_eq!(mode_icon(Autonomy::Full, &theme::DARK), ("lock-open", theme::DARK.text2));
        assert_eq!(mode_icon(Autonomy::Code, &theme::DARK), ("code", theme::DARK.text2));
    }

    #[test]
    fn list_nav_moves_clamps_and_activates_only_with_a_cursor() {
        let mut nav = ListNav::default();
        let frame = |nav: &mut ListNav, rows: usize, up, down, enter| {
            nav.begin(up, down, enter);
            (0..rows).map(|_| nav.row().1).collect::<Vec<bool>>()
        };
        // Primeiro quadro: ainda sem contagem, as setas não fazem nada e Enter não escolhe.
        assert_eq!(frame(&mut nav, 3, false, true, true), vec![false; 3]);
        assert!(!nav.activate);
        assert_eq!(frame(&mut nav, 3, false, true, false), vec![true, false, false]);
        assert_eq!(frame(&mut nav, 3, false, true, false), vec![false, true, false]);
        assert!(nav.moved);
        frame(&mut nav, 3, false, true, false);
        assert_eq!(frame(&mut nav, 3, false, true, true), vec![false, false, true], "para no fim");
        assert!(nav.activate);
        assert_eq!(frame(&mut nav, 3, true, false, false), vec![false, true, false]);
        // A lista encolheu (grupo fechado): o cursor volta para a última linha que existe.
        frame(&mut nav, 1, false, false, false);
        assert_eq!(frame(&mut nav, 1, false, false, false), vec![true]);
        frame(&mut nav, 0, false, false, false);
        frame(&mut nav, 0, false, false, true);
        assert_eq!(nav.cursor, None);
        assert!(!nav.activate);
    }

    #[test]
    fn attachments_go_first_as_at_paths_and_mode_cycles_per_agent() {
        let mut st = Store::default();
        let pid = st.add_project("p", PathBuf::from("/tmp/proj"), AgentKind::Mock, Autonomy::ReadOnly);
        let mut app = App::new(st, None, None);
        app.composer = "  revise isto  ".into();
        app.attach_paths(pid, [PathBuf::from("/tmp/proj/src/a.rs"), PathBuf::from("/outro/b.txt"), PathBuf::from("/tmp/proj/src/a.rs")]);
        assert_eq!(app.attachments, vec!["src/a.rs".to_string(), "/outro/b.txt".to_string()], "relativo ao projeto e sem repetir");
        assert_eq!(app.message_text(), "@src/a.rs @/outro/b.txt revise isto");
        app.composer.clear();
        assert_eq!(app.message_text(), "@src/a.rs @/outro/b.txt", "só anexos também envia");
        app.attachments.clear();
        assert_eq!(app.message_text(), "");
        let modes = |app: &mut App| {
            (0..3)
                .map(|_| {
                    app.cycle_autonomy(pid);
                    let pr = app.store.project(pid).unwrap();
                    pr.autonomy.shown_for(pr.agent)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(modes(&mut app), vec![Autonomy::Edit, Autonomy::Full, Autonomy::ReadOnly]);
        app.store.project_mut(pid).unwrap().agent = AgentKind::Slim;
        assert_eq!(modes(&mut app), vec![Autonomy::Plan, Autonomy::Code, Autonomy::Full], "o Slim não tem \"Editar\" e tem os modos Plan e Code, na ordem do ⇧Tab do terminal");
        assert_eq!(modes(&mut app), vec![Autonomy::ReadOnly, Autonomy::Plan, Autonomy::Code]);
    }

    #[test]
    fn model_chip_shows_full_names() {
        let mut st = Store::default();
        let pid = st.add_project("p", PathBuf::from("/tmp/proj"), AgentKind::Slim, Autonomy::Edit);
        let mut app = App::new(st, None, None);
        let detail = |app: &App| app.model_detail(app.store.project(pid).unwrap());
        assert_eq!(detail(&app), "", "sem provedor nem modelo: só o nome do agente");
        app.store.project_mut(pid).unwrap().model = "claude-x-1".into();
        assert_eq!(detail(&app), "claude-x-1", "id desconhecido aparece como foi digitado");
        app.accounts = crate::accounts::Accounts::demo("");
        let pr = app.store.project_mut(pid).unwrap();
        pr.agent = AgentKind::Slim;
        pr.model = String::new();
        assert_eq!(detail(&app), "GPT-5.6 Sol", "padrão do Slim: o nome do modelo padrão do provedor");
        app.store.project_mut(pid).unwrap().model = "gpt-5.6-luna".into();
        assert_eq!(detail(&app), "GPT-5.6 Luna");
        assert_eq!(app.effort_levels(app.store.project(pid).unwrap()), vec!["low", "medium", "high", "xhigh", "max"], "níveis do modelo, não todos os do Slim");
        // Modelo de um provedor conectado que não está em uso: o nome vem da lista dele.
        let pr = app.store.project_mut(pid).unwrap();
        pr.provider = "anthropic".into();
        pr.model = "claude-opus-5-5".into();
        assert_eq!(detail(&app), "Claude Opus 5.5");
        assert_eq!(app.effort_levels(app.store.project(pid).unwrap()), vec!["low", "medium", "high", "xhigh", "max"], "Claude: os níveis da geração, sem o Ultra que a Anthropic recusa");
        app.store.project_mut(pid).unwrap().model.clear();
        assert_eq!(detail(&app), "Anthropic", "padrão de outro provedor: só o nome dele");
        app.store.project_mut(pid).unwrap().provider = "nao-existe".into();
        assert_eq!(detail(&app), "GPT-5.6 Sol", "provedor desconhecido: vale o que está em uso");
    }

    #[test]
    fn a_model_from_a_disconnected_provider_does_not_run_on_another_one() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.accounts = crate::accounts::Accounts::demo("");
        let pr = app.store.project_mut(pid).unwrap();
        pr.provider = "xai".into();
        pr.model = "grok-4.5".into();
        app.start_run(sid, "oi".into());
        assert!(app.runs.is_empty(), "nada roda no provedor errado");
        let last = app.store.session(sid).unwrap().messages.last().cloned();
        assert!(matches!(&last, Some(Msg::Status { text, is_error: true, .. }) if text.contains("xAI") && text.contains("não está conectado")), "{last:?}");
        assert_eq!(app.accounts.active, Some(slim_tui::api::LoginProvider::OpenAiCodex), "o provedor em uso não muda");
    }

    #[test]
    fn button_clicks_and_hover_fades_in() {
        let ctx = headless();
        let at = egui::pos2(30.0, 20.0);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut clicks = 0;
        let mut hover = Vec::new();
        let frames = [vec![], vec![egui::Event::PointerMoved(at)], vec![], vec![press(true)], vec![press(false)], vec![]];
        for (k, events) in frames.into_iter().enumerate() {
            let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| {
                let r = Btn::new("Salvar", Kind::Primary).show(ui, &theme::DARK);
                clicks += r.clicked() as u32;
                hover.push(ui.ctx().animate_bool_with_time(r.id.with("hover"), r.hovered(), HOVER_ANIM_S));
            });
            out.textures_delta.clear();
        }
        assert_eq!(clicks, 1);
        assert_eq!(hover[0], 0.0);
        assert!(hover.windows(2).all(|w| w[1] >= w[0]), "o fundo só cresce enquanto o mouse fica em cima: {hover:?}");
        assert!(hover.iter().any(|h| *h > 0.0 && *h < 1.0), "passa por valores intermediários: {hover:?}");
        assert_eq!(*hover.last().unwrap(), 1.0);
    }

    #[test]
    fn every_screen_draws_headless_with_the_mouse_over_it() {
        let dir = std::env::temp_dir();
        let mut st = Store::default();
        let pid = st.add_project("Projeto com um nome bem comprido para cortar", dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let other = st.add_project("fechado", dir, AgentKind::Slim, Autonomy::Edit);
        st.add_session(other);
        st.project_mut(other).unwrap().collapsed = true;
        let sid = st.add_session(pid);
        let s = st.session_mut(sid).unwrap();
        s.title = "Uma sessão com título comprido o bastante para ganhar reticências".into();
        s.messages = vec![
            Msg::User { text: "oi".into(), at_ms: 1, model: "GPT-5.6 Sol".into() },
            Msg::Tool { id: "1".into(), name: "Bash".into(), input: "{\"command\":\"ls\"}".into(), output: Some("ok".into()), is_error: true, started_ms: 1, ended_ms: 2 },
            Msg::Tool { id: "2".into(), name: "Edit".into(), input: r#"{"file_path":"src/a.rs","old_string":"a","new_string":"b\nc"}"#.into(), output: Some("ok".into()), is_error: false, started_ms: 2, ended_ms: 3 },
            Msg::Assistant { text: "**Pronto** com `código`\n\n```bash\ncargo test --release -- --nocapture uma linha comprida o bastante para não caber na coluna do bloco de código\n```".into() },
            Msg::Status { text: "Concluído: 10 tokens de entrada, 2 de saída".into(), is_error: false, at_ms: 3 },
            // Pausa longa no mesmo dia: ganha a hora no meio da conversa.
            Msg::User { text: "e agora?".into(), at_ms: 1 + TURN_BREAK_MS, model: String::new() },
        ];
        st.selected_session = Some(sid);
        st.settings.two_line_rows = true;
        let ctx = headless();
        let mut app = App::new(st, None, None);
        let mut t = 0.0;
        // Em cada tela o mouse passa pela sidebar, pelo cabeçalho, pelo meio e pelo campo de mensagem.
        let mut sweep = |app: &mut App| {
            for pos in [(150.0, 70.0), (150.0, 215.0), (150.0, 250.0), (270.0, 250.0), (800.0, 24.0), (800.0, 400.0), (1100.0, 820.0)] {
                t += 0.05;
                let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(egui::pos2(pos.0, pos.1))]), |ui| app.frame(ui));
                out.textures_delta.clear();
            }
        };
        sweep(&mut app);
        assert!(app.drawn.sidebar && app.drawn.header && app.drawn.composer);
        assert_eq!((app.drawn.project_rows, app.drawn.session_rows), (2, 1), "o projeto recolhido esconde a sessão dele");
        app.store.settings.show_workspace = true;
        for tab in [WsTab::Files, WsTab::Changes, WsTab::Terminal] {
            app.ws.tab = Some(tab);
            sweep(&mut app);
            assert!(app.drawn.workspace);
        }
        app.store.selected_session = None;
        sweep(&mut app);
        app.open_settings();
        for tab in [SettingsTab::General, SettingsTab::Providers, SettingsTab::Projects, SettingsTab::About] {
            app.settings_tab = tab;
            sweep(&mut app);
        }
        app.open_new_project();
        sweep(&mut app);
        assert!(app.dialog.is_some(), "passar o mouse não fecha o diálogo");
    }

    #[test]
    fn the_project_panel_slides_in_from_the_right_and_keeps_its_width() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        st.settings.show_workspace = true;
        let ctx = headless();
        let mut app = App::new(st, None, None);
        let mut panel = Id::NULL;
        let mut frame = |app: &mut App, t: f64| {
            app.drawn.workspace = false;
            let mut out = ctx.run_ui(input(t, Vec::new()), |ui| {
                app.frame(ui);
                panel = ui.scope_id().with("painel");
            });
            out.textures_delta.clear();
            let st = egui::PanelState::load(&ctx, panel);
            (st.map_or(0.0, |s| s.size().x), app.drawn.workspace, st.map_or(0.0, |s| s.outer_rect.right()))
        };
        let (w, shown, right) = frame(&mut app, 0.0);
        assert_eq!((w, shown), (theme::PANEL_WIDTH, true));
        assert_eq!(right, 1360.0, "o painel encosta na borda direita; a conversa fica no centro");
        app.store.settings.show_workspace = false;
        frame(&mut app, 1.0);
        // No meio do deslize o painel ainda aparece, mais estreito.
        let (mid, shown, _) = frame(&mut app, 1.0 + theme::MOTION_PAGE as f64 / 2.0);
        assert!(shown && mid > 10.0 && mid < theme::PANEL_WIDTH - 100.0, "{mid}");
        frame(&mut app, 2.0);
        assert!(!frame(&mut app, 2.1).1, "fechado, o painel some");
        app.store.settings.show_workspace = true;
        frame(&mut app, 3.0);
        assert!(frame(&mut app, 3.05).0 < theme::PANEL_WIDTH - 100.0);
        frame(&mut app, 4.0);
        let (w, shown, _) = frame(&mut app, 4.1);
        assert_eq!((w, shown), (theme::PANEL_WIDTH, true), "a largura de antes volta");
        // Trocar de aba não mexe na largura: o conteúdo mais largo (o terminal) não empurra o painel.
        for (n, tab) in WS_TABS.into_iter().enumerate() {
            app.ws.tab = Some(tab);
            frame(&mut app, 5.0 + n as f64);
            let (w, _, right) = frame(&mut app, 5.5 + n as f64);
            assert_eq!((w, right), (theme::PANEL_WIDTH, 1360.0), "aba {n}");
        }
    }

    #[test]
    fn a_double_click_on_the_divider_slides_the_panel_back_to_its_width() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        st.settings.show_workspace = true;
        let ctx = headless();
        let mut app = App::new(st, None, None);
        let mut panel = Id::NULL;
        let mut frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(input(t, events), |ui| {
                app.frame(ui);
                panel = ui.scope_id().with("painel");
            });
            out.textures_delta.clear();
            egui::PanelState::load(&ctx, panel).map_or(0.0, |s| s.size().x)
        };
        let at = |x: f32| egui::Event::PointerMoved(egui::pos2(x, 400.0));
        let button = |x: f32, pressed: bool| egui::Event::PointerButton { pos: egui::pos2(x, 400.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let edge = 1360.0 - theme::PANEL_WIDTH;
        assert_eq!(frame(&mut app, 0.0, vec![at(edge)]), theme::PANEL_WIDTH);
        frame(&mut app, 0.1, vec![button(edge, true)]);
        frame(&mut app, 0.2, vec![at(edge - 50.0)]);
        frame(&mut app, 0.3, vec![at(edge - 100.0)]);
        let wide = frame(&mut app, 0.4, vec![button(edge - 100.0, false)]);
        assert!((wide - (theme::PANEL_WIDTH + 100.0)).abs() < 2.0, "{wide}");
        // Dois cliques na divisória: ela desliza de volta, sem pular.
        let edge = 1360.0 - wide;
        frame(&mut app, 1.0, vec![button(edge, true), button(edge, false)]);
        frame(&mut app, 1.1, vec![button(edge, true), button(edge, false)]);
        let mid = frame(&mut app, 1.15, Vec::new());
        assert!(mid > theme::PANEL_WIDTH + 1.0 && mid < wide, "{mid}");
        frame(&mut app, 1.1 + theme::MOTION_MOVE as f64 + 0.05, Vec::new());
        assert_eq!(frame(&mut app, 1.5, Vec::new()), theme::PANEL_WIDTH);
        assert_eq!(frame(&mut app, 1.6, Vec::new()), theme::PANEL_WIDTH, "depois do deslize a largura fica");
    }

    #[test]
    fn a_provider_error_gets_a_title_and_keeps_the_raw_text_as_detail() {
        let raw = "provider error: tools.2.custom.input_schema: no anyOf at the top level\nTask remains pending verification.";
        assert_eq!(error_parts(raw), ("O provedor devolveu um erro".into(), "tools.2.custom.input_schema: no anyOf at the top level\nTask remains pending verification.".into()));
        assert_eq!(error_parts("Provider Error: 529 overloaded"), ("O provedor devolveu um erro".into(), "529 overloaded".into()));
        assert_eq!(error_parts("provider error:"), ("O provedor devolveu um erro".into(), String::new()));
        assert_eq!(error_parts("  Não consegui criar o swarm: disco cheio  "), ("Não consegui criar o swarm: disco cheio".into(), String::new()));
        assert_eq!(error_parts("Sem conexão\n\n detalhe "), ("Sem conexão".into(), "detalhe".into()));
        assert_eq!(error_parts("ok"), ("ok".into(), String::new()), "texto curto não quebra o corte do prefixo");
    }

    #[test]
    fn a_closed_dialog_fades_out_without_taking_keys_or_focus() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let ctx = headless();
        let mut app = App::new(st, None, None);
        let enter = || vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        let frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(input(t, events), |ui| app.frame(ui));
            out.textures_delta.clear();
        };
        let title = |app: &App| app.store.session(sid).unwrap().title.clone();
        app.dialog = Some(Dialog::RenameSession { id: sid, title: "novo".into() });
        frame(&mut app, 0.0, Vec::new());
        frame(&mut app, 0.4, Vec::new());
        // Enter salva e fecha; o cartão continua na tela, saindo.
        frame(&mut app, 0.45, enter());
        assert_eq!(title(&app), "novo");
        assert!(app.dialog.is_none() && app.dialog_exit.is_some());
        // Saindo, ele não recebe teclas: outro Enter não salva de novo.
        app.store.session_mut(sid).unwrap().title = "outro".into();
        let focused = ctx.memory(|m| m.focused());
        frame(&mut app, 0.5, enter());
        assert_eq!(title(&app), "outro");
        let now = ctx.memory(|m| m.focused());
        assert!(now.is_none() || now == focused, "o campo dele não pega o foco: {now:?}");
        frame(&mut app, 0.45 + MODAL_EXIT_S + 0.05, Vec::new());
        frame(&mut app, 0.45 + MODAL_EXIT_S + 0.1, Vec::new());
        assert!(app.dialog_exit.is_none());
    }

    #[test]
    fn middle_elision_keeps_both_ends_and_the_length() {
        assert_eq!(elide_middle("~/curto", 20), "~/curto");
        let long = "~/Documents/Projetos/cliente-grande/servicos/api";
        let cut = elide_middle(long, 24);
        assert_eq!(cut.chars().count(), 24);
        assert_eq!(cut, "~/Docum…nde/servicos/api");
        assert!(cut.ends_with("servicos/api"), "{cut}");
        assert!(cut.contains('…'));
        // Larguras pequenas demais caem no corte do fim, sem entrar em pânico.
        assert_eq!(elide_middle("abcdefgh", 3), "abc…");
        assert_eq!(elide_middle("", 0), "");
        let ctx = headless();
        let _ = ctx.run_ui(input(0.0, vec![]), |ui| {
            let font = FontId::monospace(theme::MONO);
            let fit = fit_middle(ui.painter(), long, &font, 150.0);
            assert!(fit.contains('…') && fit.ends_with("api"), "{fit}");
            assert!(ui.painter().layout_no_wrap(fit.clone(), font.clone(), Color32::WHITE).size().x <= 150.0);
            assert_eq!(fit_middle(ui.painter(), "~/a", &font, 150.0), "~/a");
        });
    }

    #[test]
    fn a_copy_button_draws_a_check_for_a_moment_after_the_click() {
        let ctx = headless();
        let at = egui::pos2(14.0, 14.0);
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let probe = |t: f64, events: Vec<egui::Event>| {
            let mut got = (false, None);
            let _ = ctx.run_ui(input(t, events), |ui| {
                let resp = icon_button(ui, "⧉", "Copiar", &theme::DARK);
                got = (resp.clicked(), ui.data(|d| d.get_temp::<f64>(resp.id.with("copiado"))));
                // Outro ícone nunca vira ✓.
                assert_eq!(copy_check(ui, &resp, "↻"), None);
            });
            got
        };
        assert_eq!(probe(0.0, vec![egui::Event::PointerMoved(at)]), (false, None));
        assert_eq!(probe(0.1, vec![click(true), click(false)]), (true, Some(0.1)));
        let check = |t: f64| {
            let mut got = None;
            let _ = ctx.run_ui(input(t, Vec::new()), |ui| {
                let resp = icon_button(ui, "⧉", "Copiar", &theme::DARK);
                got = copy_check(ui, &resp, "⧉");
            });
            got
        };
        let mid = check(0.2).unwrap();
        assert!(mid > 0.0 && mid < 1.0, "o ✓ ainda se desenha: {mid}");
        assert_eq!(check(0.1 + COPIED_S - 0.1), Some(1.0));
        assert_eq!(check(0.1 + COPIED_S + 0.1), None, "e some depois de `COPIED_S`");
    }

    #[test]
    fn a_new_tab_fades_in_from_the_side_of_the_old_one() {
        let ctx = headless();
        let probe = |t: f64, tab: usize| {
            let mut got = (0.0, 0.0);
            let _ = ctx.run_ui(input(t, Vec::new()), |ui| {
                let x0 = ui.available_rect_before_wrap().left();
                got = tab_enter(ui, Id::unique("abas"), tab, |ui| (ui.opacity(), ui.max_rect().left() - x0));
            });
            got
        };
        assert_eq!(probe(0.0, 0), (1.0, 0.0), "a primeira aba não anima");
        assert_eq!(probe(1.0, 2), (0.0, 4.0), "indo para a direita, chega da direita");
        let (o, dx) = probe(1.0 + theme::MOTION_FAST as f64 / 2.0, 2);
        assert!(o > 0.3 && o < 1.0 && dx > 0.0 && dx < 4.0, "{o} {dx}");
        assert_eq!(probe(2.0, 2), (1.0, 0.0));
        assert_eq!(probe(3.0, 0), (0.0, -4.0));
    }

    #[test]
    fn tabular_digits_take_the_same_cell_in_the_text_font() {
        let ctx = headless();
        let _ = ctx.run_ui(input(0.0, Vec::new()), |ui| {
            let font = FontId::proportional(theme::FS_SMALL);
            let w = |t: &str| tabular_width(ui.painter(), t, &font);
            // Iguais até o arredondamento do subpixel e o kerning entre a vírgula e o dígito.
            assert!((w("US$ 1,11") - w("US$ 8,88")).abs() < 0.5);
            assert!((w("1") - w("0")).abs() < 0.1 && (w("11") - w("88")).abs() < 0.1);
            assert!(w("10 s") > w("10"));
            let (job, _) = tabular_job(ui.painter(), "1.234 de 5", &font, Color32::WHITE);
            assert_eq!(job.text, "1.234 de 5");
            assert!(job.sections.iter().all(|x| x.format.font_id == font));
        });
    }

    #[test]
    fn tabular_runs_split_digits_from_text() {
        let runs: Vec<(&str, bool)> = tabular_runs("Trabalhando há 2 min 15 s").collect();
        assert_eq!(runs, vec![("Trabalhando há ", false), ("2", true), (" min ", false), ("15", true), (" s", false)]);
        assert_eq!(tabular_runs("").count(), 0);
        assert_eq!(tabular_runs("42").collect::<Vec<_>>(), vec![("42", true)]);
    }

    #[test]
    fn code_blocks_color_keywords_strings_numbers_and_comments() {
        let spans = |lang: &str, code: &str| -> Vec<(String, Tok)> { code_tokens(lang, code).into_iter().map(|(r, t)| (code[r].to_string(), t)).collect() };
        let own = |v: &[(&str, Tok)]| -> Vec<(String, Tok)> { v.iter().map(|(s, t)| (s.to_string(), *t)).collect() };
        use Tok::*;
        assert_eq!(spans("Rust", "let x = \"a\\\"b\"; // fim\nfn f(n: u8) -> u8 { 1.5 + 0x1F + n.max(2) }"),
            own(&[("let", Keyword), ("\"a\\\"b\"", Str), ("// fim", Comment), ("fn", Keyword), ("f", Func), ("u8", Type), ("u8", Type), ("1.5", Number), ("0x1F", Number), ("max", Func), ("2", Number)]));
        // Tipo pela inicial maiúscula, macro como função; no shell, o comando de cada trecho.
        assert_eq!(spans("ts", "const a: Foo = bar(1)"), own(&[("const", Keyword), ("Foo", Type), ("bar", Func), ("1", Number)]));
        assert_eq!(spans("rust", "println!(\"{}\", Vec::with_capacity(2))"), own(&[("println", Func), ("\"{}\"", Str), ("Vec", Type), ("with_capacity", Func), ("2", Number)]));
        assert_eq!(spans("bash", "$ cargo test | grep ok && ls -la"), own(&[("cargo", Func), ("grep", Func), ("ls", Func)]));
        assert_eq!(spans("yaml", "Name: Ana"), own(&[]), "no YAML, maiúscula não é tipo");
        // `'` não abre texto em Rust (tempo de vida); comentário de bloco atravessa linhas.
        assert_eq!(spans("rs", "fn f<'a>() /* um\ndois */ x2"), own(&[("fn", Keyword), ("/* um\ndois */", Comment)]));
        // Aspas sem fechar param no fim da linha; `$#` no shell não é comentário.
        assert_eq!(spans("sh", "echo 'oi\nif [ $# -gt 0 ]; then # sim"), own(&[("echo", Func), ("'oi", Str), ("if", Keyword), ("0", Number), ("then", Keyword), ("# sim", Comment)]));
        assert_eq!(spans("SQL", "SELECT nome FROM t -- x"), own(&[("SELECT", Keyword), ("FROM", Keyword), ("-- x", Comment)]));
        // Escape no fim, texto não ASCII e linguagem desconhecida não quebram.
        assert_eq!(spans("py", "\"ç\\"), own(&[("\"ç\\", Str)]));
        assert!(spans("brainfuck", "let x = 1").is_empty());
        assert!(spans("", "let x = 1").is_empty());
        let job = code_job("let ç = 1;", "js", &theme::LIGHT);
        assert_eq!(job.text, "let ç = 1;");
        assert_eq!(job.sections.iter().filter(|s| !s.byte_range.is_empty()).count(), 4);
    }

    #[test]
    fn toasts_pick_an_icon_and_undo_unarchives() {
        let mut app = App::new(Store::default(), None, None);
        app.toast("Mensagem na fila.");
        app.toast_with("Não consegui salvar: disco cheio", ToastIcon::Error, None);
        assert_eq!((app.toasts[0].icon, app.toasts[1].icon), (ToastIcon::Info, ToastIcon::Error), "o ícone é o pedido, não adivinhado do texto");
        assert!(app.toasts[1].life() > app.toasts[0].life(), "a falha fica mais na tela");
        // O tempo com o mouse em cima não conta.
        app.toasts[0].paused = Duration::from_secs(3600);
        assert_eq!(app.toasts[0].age(), Duration::ZERO);
        app.toasts.clear();
        let pid = app.store.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = app.store.add_session(pid);
        app.store.session_mut(sid).unwrap().archived = true;
        app.toast_with("Sessão arquivada.", ToastIcon::Ok, Some(("Desfazer", ToastAction::Unarchive(sid))));
        assert_eq!(app.toasts[0].action, Some(("Desfazer", ToastAction::Unarchive(sid))));
    }

    #[test]
    fn archiving_waits_for_the_row_and_undo_cancels_it() {
        let mut app = App::new(Store::default(), None, None);
        let pid = app.store.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let (a, b) = (app.store.add_session(pid), app.store.add_session(pid));
        app.toggle_archive(a);
        app.toggle_archive(b);
        let at = app.archiving[&a];
        app.finish_archiving(at + ROW_ANIM_S / 2.0);
        assert!(!app.store.session(a).unwrap().archived, "a linha ainda está encolhendo");
        app.undo_archive(b);
        app.finish_archiving(at + ROW_ANIM_S + 0.01);
        assert!(app.store.session(a).unwrap().archived);
        assert!(!app.store.session(b).unwrap().archived, "o Desfazer cancela a saída");
        assert!(app.archiving.is_empty());
        // Desarquivar é na hora; com animações reduzidas, arquivar também.
        app.toggle_archive(a);
        assert!(!app.store.session(a).unwrap().archived);
        app.store.settings.reduce_motion = true;
        app.toggle_archive(a);
        assert!(app.store.session(a).unwrap().archived && app.archiving.is_empty());
    }

    #[test]
    fn theme_mix_hits_both_ends() {
        assert_eq!(theme::mix(&theme::DARK, &theme::LIGHT, 0.0).page, theme::DARK.page);
        assert_eq!(theme::mix(&theme::DARK, &theme::LIGHT, 1.0), theme::LIGHT);
        let mid = theme::mix(&theme::DARK, &theme::LIGHT, 0.5);
        assert!(mid.page != theme::DARK.page && mid.page != theme::LIGHT.page && !mid.dark);
    }

    #[test]
    fn keys_use_one_format() {
        assert_eq!(fmt_keys("⌘⇧P"), "⌘ ⇧ P");
        assert_eq!(fmt_keys("⇧Tab"), "⇧ Tab");
        assert_eq!(fmt_keys("⇧ Enter"), "⇧ Enter");
        assert_eq!(fmt_keys("↑↓"), "↑ ↓");
        assert_eq!(fmt_keys("⌘,"), "⌘ ,");
        assert_eq!(fmt_keys("Esc"), "Esc");
        assert_eq!(fmt_keys("›"), "›");
        assert_eq!(fmt_keys(""), "");
    }

    #[test]
    fn inline_code_background_covers_only_the_code() {
        let ctx = headless();
        let mut found = Vec::new();
        let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
            for text in ["leia `a.rs` e `b`", "sem código", "`só`"] {
                let g = ui.painter().layout_job(inline_job(text, &theme::DARK, 14.5, theme::DARK.ink).0);
                let words: Vec<f32> = g.rows[0].row.glyphs.iter().filter(|c| c.chr == 'e').map(|c| c.pos.x).collect();
                found.push((inline_code_rects(&g), words));
            }
        });
        out.textures_delta.clear();
        let (rects, e_x) = &found[0];
        assert_eq!(rects.len(), 2, "um fundo por trecho");
        // O "e" do meio fica fora dos dois fundos.
        let mid_e = e_x[1];
        assert!(rects.iter().all(|r| !(r.left()..=r.right()).contains(&mid_e)));
        assert!(rects[0].right() < rects[1].left());
        assert!(found[1].0.is_empty());
        assert_eq!(found[2].0.len(), 1);
    }

    #[test]
    fn markdown_blocks_lists_quotes_and_code() {
        let text = "Oi\nlinha 2\n\n- um\n  continua\n  - dentro\n2. dois\n10) dez\n\n> citado\n> mais\n\n```rs\nlet x = 1;\n- não é lista\n```\n## Título";
        let b = md_blocks(text);
        assert_eq!(b[0], MdBlock::Para("Oi\nlinha 2".into()));
        assert_eq!(b[1], MdBlock::Item { level: 0, marker: "•".into(), text: "um continua".into() });
        assert_eq!(b[2], MdBlock::Item { level: 1, marker: "•".into(), text: "dentro".into() });
        assert_eq!(b[3], MdBlock::Item { level: 0, marker: "2.".into(), text: "dois".into() });
        assert_eq!(b[4], MdBlock::Item { level: 0, marker: "10.".into(), text: "dez".into() });
        assert_eq!(b[5], MdBlock::Quote("citado\nmais".into()));
        assert_eq!(b[6], MdBlock::Code { lang: "rs".into(), text: "let x = 1;\n- não é lista".into() });
        assert_eq!(b[7], MdBlock::Heading("Título".into()));
        assert_eq!(b.len(), 8);
        // Código sem fechar ainda aparece; números grandes demais não viram lista.
        assert_eq!(md_blocks("```\nfn a()"), vec![MdBlock::Code { lang: String::new(), text: "fn a()".into() }]);
        assert_eq!(list_marker("2024. ano"), None);
        assert_eq!(list_marker("-sem espaço"), None);
    }

    #[test]
    fn inline_spans_read_bold_italic_and_safe_links() {
        let s = inline_spans("**forte** e *leve* veja [docs](https://x.dev/a) ou https://y.com.");
        let texts: Vec<(&str, bool, bool, Option<&str>)> = s.iter().map(|x| (x.text.as_str(), x.bold, x.italic, x.link.as_deref())).collect();
        assert_eq!(
            texts,
            vec![
                ("forte", true, false, None),
                (" e ", false, false, None),
                ("leve", false, true, None),
                (" veja ", false, false, None),
                ("docs", false, false, Some("https://x.dev/a")),
                (" ou ", false, false, None),
                ("https://y.com", false, false, Some("https://y.com")),
                (".", false, false, None),
            ]
        );
        // Conta com asterisco e link perigoso ficam como texto.
        assert_eq!(inline_spans("2 * 3 = 6").len(), 1);
        let bad = inline_spans("[x](javascript:alert(1))");
        assert!(bad.iter().all(|x| x.link.is_none()));
        assert_eq!(safe_url("mailto:a@b.c"), Some("mailto:a@b.c".into()));
        assert_eq!(safe_url("file:///etc/passwd"), None);
    }

    #[test]
    fn inline_job_reports_link_ranges_in_letters() {
        let (job, links) = inline_job("ação `x` [aqui](https://a.b)", &theme::DARK, 14.5, theme::DARK.ink);
        assert_eq!(links.len(), 1);
        let chars: Vec<char> = job.text.chars().collect();
        let got: String = chars[links[0].0.clone()].iter().collect();
        assert_eq!(got, "aqui");
    }

    #[test]
    fn git_marks_reach_files_and_parent_folders() {
        let root = Path::new("/p");
        let changes = vec![Change { code: "M".into(), path: "src/app/x.rs".into() }, Change { code: "??".into(), path: "novo.txt".into() }];
        let (files, dirs) = changed_paths(root, &changes);
        assert_eq!(files.get(Path::new("/p/src/app/x.rs")).map(String::as_str), Some("M"));
        assert!(dirs.contains(Path::new("/p/src")) && dirs.contains(Path::new("/p/src/app")));
        assert!(!dirs.contains(root), "a raiz não ganha ponto");
        let p = theme::DARK;
        assert_eq!(change_mark("??", &p).0, "A");
        assert_eq!(change_mark("D", &p).0, "D");
        assert_eq!(change_mark("R", &p).0, "R");
        assert_eq!(change_mark("UU", &p).0, "U");
        assert_eq!(change_mark("M", &p).0, "M");
        // Novo em verde, apagado e conflito em vermelho, modificado em âmbar (só ele).
        assert_eq!(change_mark("UU", &p).1, p.danger);
        assert_eq!(change_mark("M", &p).1, p.warning);
        assert_eq!(change_mark("??", &p).1, p.success);
        assert!(["??", "D", "R", "UU", "AM"].iter().all(|c| change_mark(c, &p).1 != p.warning));
    }

    #[test]
    fn the_diffstat_bar_shows_both_sides_and_section_links_follow_the_scroll() {
        assert_eq!(diffstat_blocks(0, 0), (0, 0), "sem linha nenhuma, nada aceso");
        assert_eq!(diffstat_blocks(15, 3), (4, 1));
        assert_eq!(diffstat_blocks(10, 0), (5, 0));
        assert_eq!(diffstat_blocks(0, 7), (0, 5));
        assert_eq!(diffstat_blocks(1, 99), (1, 4), "um lado pequeno ainda aparece");
        assert_eq!(diffstat_blocks(99, 1), (4, 1));
        // Começo de cada seção e, por último, o fim da página (em pontos da tela).
        let tops = [100.0, 400.0, 700.0, 900.0, 1500.0];
        assert_eq!(section_in_view(&tops, 100.0, 600.0), 0, "no alto, a primeira");
        assert_eq!(section_in_view(&tops, 420.0, 920.0), 1, "a que já passou do alto (com a barra presa)");
        assert_eq!(section_in_view(&tops, 380.0, 880.0), 1, "a que está logo abaixo da barra presa");
        // No fim da página, a última que começa à vista (ela nunca chega ao alto).
        assert_eq!(section_in_view(&[-300.0, 0.0, 300.0, 500.0, 760.0], 0.0, 800.0), 3);
        // Página que cabe inteira: sem rolar, fica a primeira.
        assert_eq!(section_in_view(&[0.0, 100.0, 200.0, 300.0, 400.0], 0.0, 800.0), 0);
        assert_eq!(section_in_view(&[f32::MAX; 5], 0.0, 800.0), 0, "antes do primeiro quadro");
    }

    #[test]
    fn names_get_a_steady_hue_and_files_a_tone_by_type() {
        assert_eq!(theme::tag_hue("slim-desktop"), theme::tag_hue(" Slim-Desktop "), "mesmo nome, mesmo tom");
        assert!(["a", "b", "site", "api-estoque", ""].iter().all(|n| theme::tag_hue(n) < 8));
        let tones: HashSet<usize> = ["slim-desktop", "site-portfolio", "api-estoque", "outro", "mais um"].iter().map(|n| theme::tag_hue(n)).collect();
        assert!(tones.len() >= 3, "nomes diferentes espalham pelos tons: {tones:?}");
        let p = theme::DARK;
        assert_eq!(ws_file_tone("main.rs", &p), Some(theme::hue(1, &p)));
        assert_eq!(ws_file_tone("README.MD", &p), Some(theme::hue(5, &p)), "a extensão vale em maiúscula");
        assert_eq!(ws_file_tone("Makefile", &p), None);
        assert!(matches!(ws_file_lead("src", true, false, &p), Lead::Icon("📁")), "pasta fica neutra");
        assert!(matches!(ws_file_lead("a.ts", false, false, &p), Lead::Tinted(_, _)));
        assert_eq!(line_numbers(3), "1\n2\n3");
        assert_eq!(line_numbers(10).lines().next(), Some(" 1"), "alinhados pela direita");
        assert_eq!(line_numbers(10).lines().last(), Some("10"));
    }

    #[test]
    fn terminal_history_walks_back_and_forth() {
        assert_eq!(hist_step(0, None, true), None);
        assert_eq!(hist_step(3, None, true), Some(0));
        assert_eq!(hist_step(3, Some(0), true), Some(1));
        assert_eq!(hist_step(3, Some(2), true), Some(2), "para no mais antigo");
        assert_eq!(hist_step(3, Some(1), false), Some(0));
        assert_eq!(hist_step(3, Some(0), false), None, "depois do mais novo, campo vazio");
        assert_eq!(hist_step(3, None, false), None);
    }

    #[test]
    fn sizes_initials_and_paths_read_well() {
        assert_eq!(fmt_size(820), "820 B");
        assert_eq!(fmt_size(4300), "4,2 KB");
        assert_eq!(fmt_size(1_363_149), "1,3 MB");
        assert_eq!(initials("slim-desktop"), "SD");
        assert_eq!(initials("Thiago Emanuel Veloso Santos"), "TS");
        assert_eq!(initials("app"), "A");
        assert_eq!(initials("  "), "");
        assert_eq!(initials("ação"), "A");
        // Medida falsa: cabe com até 20 letras.
        let fits = |t: &str| t.chars().count() <= 20;
        assert_eq!(elide_path("~/a/b", fits), "~/a/b");
        assert_eq!(elide_path("~/Documents/Craft/reason/app", fits), "~/…/Craft/reason/app");
        assert_eq!(elide_path("~/Documents/Craft/reasonable/app", fits), "~/…/reasonable/app");
        let settings: store::Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.text_scale == 1.0 && settings.notify_done, "ajustes antigos ganham os padrões novos");
        assert_eq!(elide_path("~/x/um-nome-de-pasta-enorme", fits).chars().count() <= 24, true);
        assert_eq!(elide_path("/var/folders/ab/cdefghijklmnop/T/", fits), "/…/cdefghijklmnop/T");
        assert_eq!(nearest_step(1.0), 1);
        assert_eq!(nearest_step(1.21), 3);
        assert_eq!(nearest_step(0.5), 0);
    }

    #[test]
    fn dashed_outline_closes_on_itself() {
        let pts = rounded_rect_points(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 40.0)), 10.0);
        assert_eq!(pts.first(), pts.last());
        assert!(pts.iter().all(|p| (-0.01..=100.01).contains(&p.x) && (-0.01..=40.01).contains(&p.y)));
    }

    #[test]
    fn type_scale_and_control_heights_stay_in_order() {
        let fs = [theme::FS_CAPTION, theme::FS_SMALL, theme::FS_UI, theme::FS_READ, theme::FS_TITLE, theme::FS_PAGE];
        assert!(fs.windows(2).all(|w| w[0] < w[1]), "escala crescente");
        assert!(theme::MONO_SMALL < theme::MONO && theme::MONO < theme::FS_READ);
        // Três alturas: ícone/pequeno, barra do campo, campo/botão; o campo é tão alto quanto o botão.
        assert_eq!((theme::ICON_BUTTON, theme::BUTTON_HEIGHT_SM), (28.0, 28.0));
        assert_eq!(theme::CONTROL_H, 32.0);
        assert_eq!(theme::BUTTON_HEIGHT, 36.0);
        // 9 + 18 (uma linha de texto) + 9 = 36.
        assert_eq!(FIELD_PAD.top + FIELD_PAD.bottom, 18);
    }

    #[test]
    fn secondary_reads_as_enabled_and_disabled_primary_stays_legible() {
        let p = theme::LIGHT;
        let (_, _, text) = Btn::new("Cancelar", Kind::Secondary).colors(&p, 0.0, false);
        assert_eq!(text, p.ink, "secundário em repouso com o texto cheio");
        let (_, _, ghost) = Btn::new("Editar", Kind::Ghost).colors(&p, 0.0, false);
        assert_eq!(ghost, p.text2, "fantasma continua mais apagado");
        // O principal desligado não tem contorno (não vira um secundário) e o texto apagado ainda
        // se lê sobre o fundo dele, nos dois temas. O fundo é translúcido (pré-multiplicado): soma
        // com a página por baixo.
        let lum = |c: Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
        for p in [theme::LIGHT, theme::DARK] {
            let (fill, stroke, text) = disabled_solid(&p);
            assert_eq!(stroke, Color32::TRANSPARENT, "sem contorno no {}", if p.dark { "escuro" } else { "claro" });
            let bg = lum(fill) + lum(p.page) * (1.0 - fill.a() as f32 / 255.0);
            assert!((bg - lum(text)).abs() > 50.0, "contraste {bg} × {}", lum(text));
            assert!((bg - lum(p.page)).abs() > 8.0, "o fundo apagado ainda aparece na página");
        }
    }

    #[test]
    fn question_options_show_the_whole_description_and_answer_the_click() {
        let ctx = headless();
        let at = egui::pos2(30.0, 20.0);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let long = "Uma descrição comprida que não cabe numa linha só e precisa quebrar, em vez de sumir numa dica";
        let (mut clicks, mut heights) = (0, (0.0, 0.0));
        let frames = [vec![], vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)], vec![]];
        for (k, events) in frames.into_iter().enumerate() {
            let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| {
                ui.set_max_width(260.0);
                let a = option_row(ui, &theme::DARK, "Seguir o sistema", long);
                let b = option_row(ui, &theme::DARK, "Sempre escuro", "");
                clicks += a.clicked() as u32;
                heights = (a.rect.height(), b.rect.height());
            });
            out.textures_delta.clear();
        }
        assert_eq!(clicks, 1, "a opção responde ao clique");
        assert!(heights.0 > heights.1 + 30.0, "a descrição longa quebra e a linha cresce: {heights:?}");
        assert!(heights.1 >= theme::ROW_H, "sem descrição, ao menos a altura de uma linha de menu");
    }

    #[test]
    fn tags_are_pills_at_least_as_wide_as_tall() {
        let ctx = headless();
        let mut widths = Vec::new();
        let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
            for t in ["1", "Padrão", ""] {
                widths.push(tag_width(ui.painter(), t));
            }
        });
        out.textures_delta.clear();
        assert!(widths.iter().all(|w| *w >= TAG_H));
        assert!(widths[1] > widths[0]);
    }

    #[test]
    fn disabled_button_ignores_clicks() {
        let ctx = headless();
        let at = egui::pos2(30.0, 20.0);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut clicks = [0, 0];
        for (n, on) in [false, true].into_iter().enumerate() {
            let frames = [vec![], vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)], vec![]];
            for (k, events) in frames.into_iter().enumerate() {
                let mut out = ctx.run_ui(input((n * 10 + k) as f64 * 0.03, events), |ui| {
                    clicks[n] += Btn::new("Criar projeto", Kind::Primary).enabled(on).show(ui, &theme::DARK).clicked() as u32;
                });
                out.textures_delta.clear();
            }
        }
        assert_eq!(clicks, [0, 1], "desligado não clica; o mesmo clique no ligado funciona");
    }

    #[test]
    fn short_name_keeps_first_and_last() {
        assert_eq!(short_name("Ana Maria Souza Lima"), "Ana Lima");
        assert_eq!(short_name("  Ana   Lima "), "Ana Lima");
        assert_eq!(short_name("Ana"), "Ana");
        assert_eq!(short_name(""), "");
    }

    #[test]
    fn search_match_ignores_case_and_refuses_shifting_text() {
        assert_eq!(match_range("Corrigir testes do Parser", "parser"), Some(19..25));
        assert_eq!(match_range("Configurações", "AÇÕ"), Some(8..13));
        assert_eq!(match_range("abc", "  "), None);
        assert_eq!(match_range("abc", "x"), None);
        // "İ" vira dois caracteres em minúsculas: as posições deixariam de bater, então não marca.
        assert_eq!(match_range("İstanbul", "stan"), None);
    }

    #[test]
    fn conversation_markdown_keeps_messages_and_skips_steps() {
        let mut s = session();
        s.title = "Tema escuro".into();
        s.messages = vec![
            Msg::User { text: "Faça o tema".into(), at_ms: 1, model: String::new() },
            Msg::Thinking { text: "pensando".into(), at_ms: 1 },
            Msg::Tool { id: "1".into(), name: "Read".into(), input: String::new(), output: None, is_error: false, started_ms: 0, ended_ms: 0 },
            Msg::Assistant { text: "Pronto.".into() },
            Msg::Status { text: "Concluído".into(), is_error: false, at_ms: 2 },
        ];
        let md = conversation_markdown(&s);
        assert_eq!(md, "# Tema escuro\n\n## Você\n\nFaça o tema\n\n## Agente\n\nPronto.\n\n_Concluído_\n");
    }

    #[test]
    fn radial_glow_fades_to_nothing_at_the_edge() {
        let m = radial_glow(egui::pos2(100.0, 100.0), Vec2::new(50.0, 30.0), (255, 255, 255), 0.5);
        assert_eq!(m.vertices[0].color.a(), 128, "centro com a força pedida");
        let edge = m.vertices.last().unwrap();
        assert_eq!(edge.color.a(), 0, "a borda some");
        assert!((edge.pos - egui::pos2(100.0, 100.0)).length() <= 50.01);
        assert!(m.indices.iter().all(|i| (*i as usize) < m.vertices.len()));
    }

    #[test]
    fn status_from_old_saves_loads_without_time() {
        let m: Msg = serde_json::from_str(r#"{"Status":{"text":"Concluído","is_error":false}}"#).unwrap();
        assert!(matches!(m, Msg::Status { at_ms: 0, .. }));
    }

    #[test]
    fn elide_keeps_short_text() {
        assert_eq!(elide_chars("abc", 5), "abc");
        assert_eq!(elide_chars("abcdef", 3), "abc…");
    }

    #[test]
    fn done_frees_the_session_and_the_next_message_waits_for_the_exit() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-done-{}", store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut st = Store::default();
        let pid = st.add_project("p", dir.clone(), AgentKind::Mock, crate::agent::Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        let until = |app: &mut App, done: &dyn Fn(&App) -> bool| {
            let t0 = Instant::now();
            while !done(app) && t0.elapsed() < Duration::from_secs(10) {
                app.pump();
                app.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        app.send(sid, "um".into());
        assert!(app.runs.contains_key(&sid));
        // O "Concluído" libera a sessão mesmo que o processo ainda não tenha saído.
        until(&mut app, &|a| !a.runs.contains_key(&sid));
        assert!(!app.busy(sid));
        let msgs = &app.store.session(sid).unwrap().messages;
        assert!(matches!(msgs.last(), Some(Msg::Status { text, is_error: false, .. }) if text.starts_with("Concluído")), "{msgs:?}");
        // Mensagem nova logo em seguida: entra na conversa já e começa quando o anterior sai.
        app.closing.entry(sid).or_insert_with(|| (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())));
        app.send(sid, "dois".into());
        assert!(app.busy(sid) && !app.runs.contains_key(&sid), "espera o anterior sair");
        assert!(matches!(app.store.session(sid).unwrap().messages.last(), Some(Msg::User { text, .. }) if text == "dois"));
        if let Some((h, _)) = app.closing.remove(&sid) {
            h.stop();
        }
        until(&mut app, &|a| a.runs.contains_key(&sid));
        until(&mut app, &|a| !a.busy(a.store.sessions[0].id) && a.closing.is_empty());
        let msgs = &app.store.session(sid).unwrap().messages;
        let replies: Vec<&str> = msgs.iter().filter_map(|m| if let Msg::Assistant { text } = m { Some(text.as_str()) } else { None }).collect();
        assert!(replies.contains(&"Recebi: um") && replies.contains(&"Recebi: dois"), "{replies:?}");
        let done = msgs.iter().filter(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído"))).count();
        assert_eq!(done, 2, "a saída depois do Concluído não acrescenta nada: {msgs:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Uma volta do `background` sem tela, como o eframe faz com a janela coberta ou minimizada.
    fn hidden_tick(ctx: &egui::Context, app: &mut App, focused: bool) -> egui::LogicOutput {
        ctx.run_logic(&egui::RawInput { focused, ..Default::default() }, |ctx| app.background(ctx))
    }

    /// As esperas pedidas ao egui (`request_repaint*`) enquanto `f` roda.
    fn repaint_delays(ctx: &egui::Context, f: impl FnOnce()) -> Vec<Duration> {
        // Um pedido de repintura vale por duas voltas: as pendentes saem antes de medir.
        for _ in 0..3 {
            let _ = ctx.run_logic(&egui::RawInput::default(), |_| {});
        }
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = seen.clone();
        ctx.set_request_repaint_callback(move |info| sink.lock().unwrap().push(info.delay));
        f();
        ctx.set_request_repaint_callback(|_| {});
        std::mem::take(&mut *seen.lock().unwrap())
    }

    fn asks_attention(out: &egui::LogicOutput) -> bool {
        out.viewport_commands.iter().any(|(_, cmds)| cmds.iter().any(|c| matches!(c, egui::ViewportCommand::RequestUserAttention(_))))
    }

    #[test]
    fn a_message_with_an_attachment_waits_for_the_agent_to_finish() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-steer-anexo-{}", store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tela.png"), b"png").unwrap();
        std::fs::write(dir.join("notas.txt"), b"notas").unwrap();
        let mut st = Store::default();
        let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        let (h, _tx, steers) = crate::slim::scripted_run_with_steers();
        app.runs.insert(sid, h);
        // Com imagem ou `@arquivo`: vai para a fila, com o aviso, e não entra na resposta em curso.
        assert!(app.steer(sid, "veja @tela.png".into()));
        assert!(app.steer(sid, "e leia @notas.txt".into()));
        assert_eq!(app.queued[&sid], ["veja @tela.png\n\ne leia @notas.txt"], "texto com texto junta, como na fila");
        assert!(app.toasts.iter().any(|t| t.msg == ATTACHMENT_WAITS));
        assert!(steers().is_empty());
        // Texto puro (e um `@` que não é arquivo) vai para a resposta em curso.
        assert!(app.steer(sid, "mais curto, @todos".into()));
        assert_eq!(steers(), ["mais curto, @todos"]);
        assert_eq!(app.queued[&sid].len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_queue_is_saved_with_the_conversation_and_comes_back_paused() {
        let (mut app, sid, dir) = mock_app("fila-salva");
        let other = app.store.add_session(app.store.sessions[0].project_id);
        app.waiting.insert(sid, "esperando o anterior".into());
        app.queued.insert(sid, vec!["um".into(), "/revisar".into()]);
        app.dirty = false;
        app.sync_saved_queues();
        assert!(app.dirty);
        assert_eq!(app.store.session(sid).unwrap().queued, ["esperando o anterior", "um", "/revisar"]);
        assert!(app.store.session(other).unwrap().queued.is_empty());
        app.dirty = false;
        app.sync_saved_queues();
        assert!(!app.dirty, "sem mudança, nada a salvar");
        // Guardada no arquivo: volta igual; a conversa sem fila não grava o campo.
        let json = serde_json::to_string(&app.store).unwrap();
        assert_eq!(json.matches("\"queued\"").count(), 1, "{json}");
        let saved: Store = serde_json::from_str(&json).unwrap();
        // O app reabre: a fila volta pausada e a conversa diz por quê.
        let reopened = App::new(saved, None, None);
        assert_eq!(reopened.queued[&sid], ["esperando o anterior", "um", "/revisar"]);
        assert!(reopened.queue_held.contains(&sid) && !reopened.queued.contains_key(&other));
        assert!(reopened.store.session(sid).unwrap().messages.iter().any(|m| matches!(m, Msg::Status { text, is_error: false, .. } if text.starts_with("A fila desta conversa voltou pausada (3 mensagens)"))));
        assert!(reopened.store.session(other).unwrap().messages.is_empty());
        // A fila esvaziou: some do arquivo.
        app.waiting.clear();
        app.queued.clear();
        app.sync_saved_queues();
        assert!(app.dirty && app.store.session(sid).unwrap().queued.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_paused_connection_calls_the_person_and_is_not_a_stalled_agent() {
        let (mut app, sid, dir) = mock_app("pausa");
        let (h, tx) = crate::slim::scripted_run();
        app.runs.insert(sid, h);
        app.store.settings.notify_done = true;
        tx.send(AgentEvent::Paused(Some("HTTP 529 overloaded".into()))).unwrap();
        app.pump();
        assert!(app.attention);
        assert!(app.notices.iter().any(|(_, text)| text == "A conexão com o provedor pausou: tente de novo ou pare"), "{:?}", app.notices);
        // Esperando a pessoa: o vigia não conta o tempo como agente parado.
        let long_ago = app.now_s() - crate::watchdog::PROMPT_S - 5.0;
        app.watch.insert(sid, crate::watchdog::Watch::new(long_ago));
        app.tick_watch(true);
        assert!(app.watch[&sid].stall(app.now_s()) < 1.0 && !app.watch[&sid].prompt_open());
        // A pessoa desligou o aviso: a pausa não chama.
        app.attention = false;
        app.notices.clear();
        app.store.settings.notify_done = false;
        tx.send(AgentEvent::Paused(None)).unwrap();
        tx.send(AgentEvent::Paused(Some("sem rede".into()))).unwrap();
        app.pump();
        assert!(!app.attention && app.notices.is_empty());
        assert_eq!(app.paused.get(&sid).map(String::as_str), Some("sem rede"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_jobs_command_lists_running_and_finished_commands() {
        let job = |id: &str, command: &str, elapsed_s, outcome: Option<&str>| crate::slim::JobView { id: id.into(), command: command.into(), state: String::new(), elapsed_s, user: true, outcome: outcome.map(str::to_string) };
        assert_eq!(jobs_list(&[], &[]), "Nenhum comando em segundo plano nesta conversa.");
        let running = [job("job_3", "npm test\n--watch", 75, None)];
        let done = [job("job_2", "cargo build", 4, Some("falhou · exit 2")), job("job_1", "ls", 0, Some("concluído"))];
        assert_eq!(
            jobs_list(&running, &done),
            "• job_3 · npm test · 1 min 15 s\nTerminados:\n• job_2 · cargo build · 4 s · falhou · exit 2\n• job_1 · ls · 0 s · concluído\nVer a saída, interromper e parar ficam na linha dos comandos, acima do campo (com a saída dos últimos que terminaram)."
        );
        assert_eq!(
            jobs_list(&[], &done[1..]),
            "Nenhum comando em segundo plano rodando nesta conversa.\nTerminados:\n• job_1 · ls · 0 s · concluído\nA saída dos últimos que terminaram fica na linha dos comandos, acima do campo."
        );
    }

    #[test]
    fn a_new_thinking_cycle_opens_a_new_block() {
        let mut s = session();
        let mut fin = false;
        for ev in [AgentEvent::ThinkingDelta("vou editar".into()), AgentEvent::ThinkingDelta(" o arquivo".into()), AgentEvent::Thinking("Preciso corrigir".into()), AgentEvent::ThinkingDelta(" o JSON".into())] {
            apply_event(&mut s, ev, Some(AgentKind::Slim), &mut fin);
        }
        let blocks: Vec<&str> = s.messages.iter().filter_map(|m| if let Msg::Thinking { text, .. } = m { Some(text.as_str()) } else { None }).collect();
        assert_eq!(blocks, ["vou editar o arquivo", "Preciso corrigir o JSON"]);
    }

    fn mock_app(tag: &str) -> (App, u64, PathBuf) {
        let dir = std::env::temp_dir().join(format!("slim-desktop-{tag}-{}", store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut st = Store::default();
        let pid = st.add_project("p", dir.clone(), AgentKind::Mock, crate::agent::Autonomy::Edit);
        let sid = st.add_session(pid);
        (App::new(st, None, None), sid, dir)
    }

    #[test]
    fn painting_alone_does_no_background_work_and_the_hidden_window_does_it_all() {
        let (mut app, sid, dir) = mock_app("hidden");
        let other = app.store.add_session(app.store.sessions[0].project_id);
        app.store.selected_session = Some(other);
        let ctx = headless();
        app.send(sid, "um".into());
        app.queued.insert(sid, vec!["dois".into()]);
        // Só a pintura: o agente de teste responde em milissegundos, mas ninguém lê.
        for k in 0..40 {
            let mut out = ctx.run_ui(input(k as f64 * 0.016, vec![]), |ui| app.frame(ui));
            out.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.runs.contains_key(&sid), "`frame` não lê os eventos dos agentes");
        // Fila de uma sessão livre e uma sessão acabando de ser arquivada: o desenho não mexe.
        app.queued.insert(other, vec!["para a outra".into()]);
        app.archiving.insert(other, app.now_s() - 10.0);
        let mut out = ctx.run_ui(input(1.0, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
        assert!(app.queued.contains_key(&other) && app.archiving.contains_key(&other), "`frame` não manda a fila nem arquiva");
        app.queued.remove(&other);
        assert!(!app.store.session(sid).unwrap().messages.iter().any(|m| matches!(m, Msg::Assistant { .. })));
        // Janela escondida: só o `background`, sem passar pelo `ui`.
        app.drawn = Drawn::default();
        let replies = |a: &App| a.store.session(sid).unwrap().messages.iter().filter(|m| matches!(m, Msg::Assistant { text } if text.starts_with("Recebi"))).count();
        let mut attention = 0;
        let t0 = Instant::now();
        while (replies(&app) < 2 || app.busy(sid)) && t0.elapsed() < Duration::from_secs(10) {
            attention += asks_attention(&hidden_tick(&ctx, &mut app, false)) as u32;
            std::thread::sleep(Duration::from_millis(2));
        }
        let msgs = &app.store.session(sid).unwrap().messages;
        let texts: Vec<&str> = msgs.iter().filter_map(|m| if let Msg::Assistant { text } = m { Some(text.as_str()) } else { None }).filter(|t| t.starts_with("Recebi")).collect();
        assert_eq!(texts, ["Recebi: um", "Recebi: dois"], "o turno e a mensagem da fila rodaram sem tela");
        assert!(app.queued.is_empty() && !app.busy(sid));
        assert_eq!(attention, 2, "um pedido de atenção por turno terminado, com a janela escondida");
        assert!(app.notices.is_empty() && !app.attention, "os avisos saem na mesma volta");
        assert!(app.store.session(sid).unwrap().unread, "a sessão que não está aberta fica como não lida");
        assert!(app.archiving.is_empty() && app.store.session(other).unwrap().archived, "o arquivamento termina sem tela");
        let statuses = msgs.iter().filter(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído"))).count();
        assert_eq!(statuses, 2, "cada evento é lido uma vez só: {msgs:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn attention_is_asked_only_when_the_person_is_not_looking() {
        let (mut app, _, dir) = mock_app("attention");
        let ctx = headless();
        let notice = |app: &mut App| {
            app.attention = true;
            app.notices.push(("Sessão".into(), "O agente terminou".into()));
        };
        notice(&mut app);
        assert!(!asks_attention(&hidden_tick(&ctx, &mut app, true)), "com a janela na frente não pede atenção");
        assert!(app.notices.is_empty() && !app.attention, "e o aviso não fica guardado para depois");
        notice(&mut app);
        assert!(asks_attention(&hidden_tick(&ctx, &mut app, false)));
        // Minimizada, mesmo que o sistema ainda a diga em foco.
        notice(&mut app);
        let mut raw = egui::RawInput { focused: true, ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(true);
        let out = ctx.run_logic(&raw, |ctx| app.background(ctx));
        assert!(asks_attention(&out), "minimizada conta como fora de vista");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_background_keeps_itself_called_while_there_is_work() {
        let (mut app, sid, dir) = mock_app("poll");
        let ctx = headless();
        assert_eq!(app.next_poll(), None, "parado, espera alguém acordar a tela");
        assert!(repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false))).is_empty(), "e não pede volta nenhuma");
        // Um agente saindo: uma volta por segundo, pedida de dentro do `background`.
        app.closing.insert(sid, (crate::agent::spawn_silent(5).unwrap(), Some(Instant::now())));
        assert_eq!(app.next_poll(), Some(Duration::from_secs(1)));
        let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false)));
        assert_eq!(asked, [Duration::from_secs(1)]);
        assert_eq!(app.poll, Some(Duration::from_secs(1)));
        // Um aviso do swarm na fila: o quadro é conferido várias vezes por segundo.
        app.swarm_rings.insert(sid, "ring".into());
        assert_eq!(app.next_poll(), Some(SWARM_POLL));
        app.swarm_rings.clear();
        // A tela mudou o que há para acompanhar (o agente saiu): pede outra volta já, e ela
        // acerta a espera.
        if let Some((h, _)) = app.closing.remove(&sid) {
            h.stop();
        }
        // (Os primeiros quadros de um contexto pedem repintura de qualquer jeito: saem antes.)
        let paint = |app: &mut App, t: f64| {
            let mut out = ctx.run_ui(input(t, vec![]), |ui| app.frame(ui));
            out.textures_delta.clear();
        };
        let keep = app.poll;
        app.poll = app.next_poll();
        for k in 0..4 {
            paint(&mut app, k as f64);
        }
        assert!(repaint_delays(&ctx, || paint(&mut app, 5.0)).is_empty(), "nada mudou: o desenho não pede volta");
        app.poll = keep;
        let asked = repaint_delays(&ctx, || paint(&mut app, 6.0));
        assert!(asked.contains(&Duration::ZERO), "{asked:?}");
        hidden_tick(&ctx, &mut app, false);
        assert_eq!(app.poll, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_hidden_window_still_saves() {
        let (mut app, _, dir) = mock_app("save");
        let path = dir.join("state.json");
        app.state_path = Some(path.clone());
        let ctx = headless();
        app.mark_dirty();
        // Ainda não é hora: pede para voltar quando for, em vez de esperar a janela aparecer.
        let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false)));
        assert!(app.dirty && !path.exists());
        assert!(asked.iter().any(|d| *d > Duration::ZERO && *d <= SAVE_EVERY + Duration::from_millis(20)), "{asked:?}");
        app.last_save = Instant::now() - SAVE_EVERY - Duration::from_millis(50);
        hidden_tick(&ctx, &mut app, false);
        assert!(!app.dirty);
        app.save_now();
        let saved: Store = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.sessions.len(), 1);
        // Depois de uma falha a nova tentativa espera bem mais (o aviso não se repete sem parar),
        // mas acontece sozinha.
        app.mark_dirty();
        app.save_failed = true;
        app.last_save = Instant::now();
        let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false)));
        assert!(asked.len() == 1 && asked[0] > SAVE_RETRY - Duration::from_secs(1) && app.dirty, "{asked:?}");
        app.last_save = Instant::now() - SAVE_RETRY - Duration::from_millis(50);
        hidden_tick(&ctx, &mut app, false);
        assert!(!app.dirty && !app.save_failed, "a nova tentativa deu certo");
        // O que o desenho suja (um ajuste clicado) também é salvo sem esperar outro evento.
        for k in 0..4 {
            let mut out = ctx.run_ui(input(k as f64, vec![]), |ui| {
                app.background(ui.ctx());
                app.frame(ui);
            });
            out.textures_delta.clear();
        }
        let asked = repaint_delays(&ctx, || {
            let mut out = ctx.run_ui(input(9.0, vec![]), |ui| {
                app.background(ui.ctx());
                app.frame(ui);
                app.mark_dirty();
            });
            out.textures_delta.clear();
        });
        assert!(asked.is_empty(), "sujo depois do desenho deste quadro: quem pede a volta é o quadro seguinte ({asked:?})");
        let asked = repaint_delays(&ctx, || {
            let mut out = ctx.run_ui(input(9.1, vec![]), |ui| app.frame(ui));
            out.textures_delta.clear();
        });
        assert!(asked.contains(&SAVE_EVERY), "{asked:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_stalled_agent_prompt_needs_the_window_in_front() {
        let (mut app, sid, dir) = mock_app("watch");
        let ctx = headless();
        app.store.selected_session = Some(sid);
        app.runs.insert(sid, crate::agent::spawn_silent(5).unwrap());
        let long_ago = app.now_s() - crate::watchdog::PROMPT_S - 5.0;
        let stalled = |app: &mut App| {
            let mut w = crate::watchdog::Watch::new(long_ago);
            // Conferido a cada segundo até agora há pouco: sem salto de relógio (computador dormindo).
            let mut t = long_ago;
            while t < app.now_s() - 2.0 {
                w.tick(t, false);
                t += 1.0;
            }
            app.watch.insert(sid, w);
        };
        stalled(&mut app);
        hidden_tick(&ctx, &mut app, false);
        assert!(!app.watch[&sid].prompt_open(), "sem ninguém olhando, o aviso não abre");
        // Em foco, mas coberta por outra janela: também não há ninguém olhando.
        stalled(&mut app);
        let mut raw = egui::RawInput { focused: true, ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().occluded = Some(true);
        let _ = ctx.run_logic(&raw, |ctx| app.background(ctx));
        assert!(!app.watch[&sid].prompt_open());
        stalled(&mut app);
        let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, true)));
        assert!(app.watch[&sid].prompt_open(), "o foco vem da janela de agora, não do último quadro desenhado");
        assert!(asked.contains(&Duration::ZERO), "o aviso que abriu pede o desenho: {asked:?}");
        if let Some(h) = app.runs.remove(&sid) {
            h.stop();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saver_writes_the_newest_state_and_reports_failures() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-saver-{}", store::now_ms()));
        let path = dir.join("state.json");
        let saver = Saver::start(path.clone());
        for k in 0..20 {
            saver.write(format!("{{\"v\":{k}}}").into_bytes()).unwrap();
        }
        assert_eq!(saver.finish(), Some(Ok(())));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"v\":19}", "o último sempre chega ao disco");
        // Um arquivo no lugar da pasta: a gravação falha e o erro volta para a tela.
        let blocked = dir.join("arquivo");
        std::fs::write(&blocked, "x").unwrap();
        let saver = Saver::start(blocked.join("state.json"));
        saver.write(b"{}".to_vec()).unwrap();
        assert!(matches!(saver.finish(), Some(Err(_))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn app_saves_in_the_background_and_flushes_on_exit() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-app-save-{}", store::now_ms()));
        let path = dir.join("state.json");
        let mut st = Store::default();
        st.add_project("p", dir.clone(), AgentKind::Slim, crate::agent::Autonomy::Edit);
        let mut app = App::new(st, Some(path.clone()), None);
        app.mark_dirty();
        app.save_soon();
        assert!(!app.dirty);
        app.store.projects[0].name = "renomeado".into();
        app.save_now();
        let (loaded, _) = store::load(&path);
        assert_eq!(loaded.projects[0].name, "renomeado", "o salvamento ao sair vem depois do de fundo");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn term_log_caps_entries_and_wrap_rows_tracks_fixes() {
        let mut log = Vec::new();
        for i in 0..(MAX_TERM_LOG + 15) {
            push_term_log(&mut log, TermEntry { cmd: format!("cmd {i}"), out: String::new(), code: Some(0), ms: 1 });
        }
        assert_eq!(log.len(), MAX_TERM_LOG);
        assert_eq!(log.first().unwrap().cmd, "cmd 15");
        assert_eq!(log.last().unwrap().cmd, format!("cmd {}", MAX_TERM_LOG + 14));

        let mut rows = WrapRows::default();
        rows.prepare(4, 1, 80.0, 8.0, |_| 5);
        assert_eq!(rows.offsets, vec![0.0, 20.0, 40.0, 60.0, 80.0]);
        rows.apply_fixes(&[(0, 30.0), (1, 35.0)]);
        assert_eq!(rows.offsets, vec![0.0, 30.0, 65.0, 85.0, 105.0]);
        let r = rows.range(4, egui::Rect::from_min_max(egui::pos2(0.0, 31.0), egui::pos2(100.0, 66.0)));
        assert_eq!(r, 1..3);

        let mut cache = HashMap::new();
        let a = md_blocks_cached(&mut cache, "hello **world**");
        let b = md_blocks_cached(&mut cache, "hello **world**");
        assert!(std::sync::Arc::ptr_eq(&a, &b));

        assert_eq!(thinking_tail("curto", 20), ("curto".into(), false));
        let (tail, cut) = thinking_tail("primeira palavra segunda terceira quarta quinta", 18);
        assert!(cut && tail.starts_with("… ") && tail.contains("quinta") && !tail.contains("primeira"));
    }

    /// Sessão grande de exemplo: 240 mensagens com texto em markdown, código, edições e comandos.
    fn big_store(sessions: usize) -> Store {
        let mut st = Store::default();
        let here = std::env::temp_dir();
        let pid = st.add_project("bench", here, AgentKind::Slim, crate::agent::Autonomy::Edit);
        let mut main = 0;
        for k in 0..sessions {
            let id = st.add_session(pid);
            st.session_mut(id).unwrap().title = format!("Sessão de exemplo número {k} com um título longo");
            main = id;
        }
        let s = st.session_mut(main).unwrap();
        for i in 0..40 {
            s.messages.push(Msg::User { text: format!("Pedido {i}: ajuste o parser e rode os testes."), at_ms: 1, model: String::new() });
            s.messages.push(Msg::Thinking { text: "Vou olhar o parser primeiro. ".repeat(20), at_ms: 1 });
            s.messages.push(Msg::Tool { id: format!("e{i}"), name: "Edit".into(), input: format!("{{\"file_path\":\"src/parser{i}.rs\",\"old_string\":\"{}\",\"new_string\":\"{}\"}}", "a\\n".repeat(30), "b\\n".repeat(45)), output: Some("ok".into()), is_error: false, started_ms: 1, ended_ms: 2 });
            s.messages.push(Msg::Tool { id: format!("b{i}"), name: "Bash".into(), input: "{\"command\":\"cargo test --release\"}".into(), output: Some("test result: ok".into()), is_error: false, started_ms: 1, ended_ms: 2 });
            s.messages.push(Msg::Assistant { text: format!("Pronto. Mudei `parse_line` em **src/parser{i}.rs**:\n\n- trata `null`\n- aceita `\\r\\n`\n\n```rust\nfn parse(x: &str) -> Option<u32> {{\n    x.trim().parse().ok()\n}}\n```\n\nOs {} testes passaram.", i * 3) });
            s.messages.push(Msg::Status { text: "Concluído: 48 s, 9 passos".into(), is_error: false, at_ms: 1 });
        }
        st.selected_session = Some(main);
        st
    }

    /// Mede o custo de um quadro com uma sessão grande aberta. Rode com
    /// `cargo test --release perf_frame -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn perf_frame_with_a_big_session() {
        let t_start = std::time::Instant::now();
        let ctx = headless();
        let fonts = t_start.elapsed().as_secs_f64() * 1000.0;
        let mut app = App::new(big_store(150), None, None);
        let frame = |app: &mut App, t: f64| {
            let mut out = ctx.run_ui(input(t, vec![]), |ui| app.frame(ui));
            out.textures_delta.clear();
        };
        frame(&mut app, 0.0);
        let first = t_start.elapsed().as_secs_f64() * 1000.0;
        println!("partida: fontes {fonts:.1} ms, primeiro quadro pronto em {first:.1} ms");
        for k in 1..30 {
            frame(&mut app, k as f64);
        }
        let n = 300;
        let t0 = std::time::Instant::now();
        for k in 0..n {
            frame(&mut app, 100.0 + k as f64);
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let t1 = std::time::Instant::now();
        let msgs = &app.store.session(app.store.selected_session.unwrap()).unwrap().messages;
        for _ in 0..n {
            for m in msgs {
                if let Msg::Tool { name, input, .. } = m {
                    std::hint::black_box((edited_files(name, input), edit_stats(name, input), tool_summary(input)));
                }
            }
            std::hint::black_box(activity_label(msgs));
        }
        let scan = t1.elapsed().as_secs_f64() * 1e6 / n as f64;
        // Busca na sidebar: ler todas as sessões de novo contra a lembrança da busca anterior.
        let t3 = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(app.store.sessions.iter().filter(|s| store::session_matches(s, "parser")).count());
        }
        let raw = t3.elapsed().as_secs_f64() * 1e6 / n as f64;
        let t4 = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(app.search_hits("parser").len());
        }
        let memo = t4.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!("busca: lendo tudo {raw:.1} µs, com a lembrança {memo:.1} µs");
        // Salvar: montar o JSON (fica na tela) e gravar o arquivo (vai para outra thread).
        let path = std::env::temp_dir().join(format!("slim-desktop-bench-{}.json", store::now_ms()));
        let t5 = std::time::Instant::now();
        let bytes = serde_json::to_vec(&app.store).unwrap();
        let json = t5.elapsed().as_secs_f64() * 1000.0;
        let t6 = std::time::Instant::now();
        store::write_atomic(&path, &bytes).unwrap();
        let write = t6.elapsed().as_secs_f64() * 1000.0;
        let _ = std::fs::remove_file(&path);
        println!("salvar: JSON {json:.2} ms ({} KB), gravar {write:.2} ms", bytes.len() / 1024);
        assert_eq!(app.drawn.messages, 240);
        // Resposta chegando aos pedaços com o agente rodando: o último texto muda a cada quadro.
        let sid = app.store.selected_session.unwrap();
        app.runs.insert(sid, crate::agent::spawn_silent(60).unwrap());
        app.store.session_mut(sid).unwrap().messages.push(Msg::Assistant { text: String::new() });
        let t2 = std::time::Instant::now();
        for k in 0..n {
            if let Some(Msg::Assistant { text }) = app.store.session_mut(sid).unwrap().messages.last_mut() {
                text.push_str(if k % 40 == 39 { "\n\n```rust\nlet x = 1;\n```\n\n" } else { "palavra `código` e **forte** " });
            }
            frame(&mut app, 400.0 + k as f64 * 0.016);
        }
        let live = t2.elapsed().as_secs_f64() * 1000.0 / n as f64;
        if let Some(h) = app.runs.remove(&sid) {
            h.stop();
        }
        println!("quadro: {per:.3} ms; com resposta chegando: {live:.3} ms; ler as entradas dos passos sem guardar: {scan:.1} µs");
    }

    #[test]
    fn find_in_conversation_matches_text_messages_only() {
        let msgs = vec![
            Msg::User { text: "Arrume o Parser".into(), at_ms: 1, model: String::new() },
            Msg::Tool { id: "1".into(), name: "Read".into(), input: "parser.rs".into(), output: None, is_error: false, started_ms: 0, ended_ms: 0 },
            Msg::Assistant { text: "O parser está certo agora.".into() },
            Msg::Status { text: "Concluído".into(), is_error: false, at_ms: 2 },
            Msg::Assistant { text: "Outra coisa".into() },
        ];
        assert_eq!(find_hits(&msgs, "parser"), vec![0, 2], "sem diferenciar maiúsculas e sem passos");
        assert_eq!(find_hits(&msgs, "  concluído "), vec![3], "linhas de status contam; espaços em volta não");
        assert!(find_hits(&msgs, "").is_empty() && find_hits(&msgs, "   ").is_empty());
        assert!(find_hits(&msgs, "nada disso").is_empty());
    }

    #[test]
    fn edit_steps_become_diffs() {
        use workspace::DiffKind::*;
        let kinds = |l: &[workspace::DiffLine]| l.iter().map(|d| (d.kind, d.text.clone())).collect::<Vec<_>>();
        // Edit: o começo e o fim iguais viram contexto (até 2 linhas), o meio sai e entra.
        let old = "a\nb\nc\nd\nvelho\ne\nf\ng";
        let new = "a\nb\nc\nd\nnovo\ne\nf\ng";
        assert_eq!(kinds(&pair_diff(old, new)), vec![(Same, "c".into()), (Same, "d".into()), (Del, "velho".into()), (Add, "novo".into()), (Same, "e".into()), (Same, "f".into())]);
        assert!(pair_diff("igual", "igual").iter().all(|d| d.kind == Same), "sem mudança, só contexto");
        assert_eq!(kinds(&pair_diff("", "x\ny")), vec![(Add, "x".into()), (Add, "y".into())]);
        let input = serde_json::json!({"file_path": "a.rs", "old_string": "x", "new_string": "y"}).to_string();
        assert_eq!(kinds(&edit_diff("Edit", &input).unwrap()), vec![(Del, "x".into()), (Add, "y".into())]);
        // MultiEdit: um separador entre as edições.
        let multi = serde_json::json!({"edits": [{"old_string": "a", "new_string": "b"}, {"old_string": "c", "new_string": "d"}]}).to_string();
        assert_eq!(kinds(&edit_diff("MultiEdit", &multi).unwrap()), vec![(Del, "a".into()), (Add, "b".into()), (Hunk, String::new()), (Del, "c".into()), (Add, "d".into())]);
        // Write: o arquivo todo como acrescentado.
        let write = serde_json::json!({"file_path": "n.txt", "content": "um\ndois"}).to_string();
        assert_eq!(kinds(&edit_diff("Write", &write).unwrap()), vec![(Add, "um".into()), (Add, "dois".into())]);
        // Patch do Codex (texto puro ou dentro do JSON).
        let patch = "*** Begin Patch\n*** Update File: src/x.rs\n@@ fn main\n-antes\n+depois\n ctx\n*** End Patch";
        assert_eq!(kinds(&edit_diff("apply_patch", patch).unwrap()), vec![(Hunk, "src/x.rs".into()), (Hunk, "fn main".into()), (Del, "antes".into()), (Add, "depois".into()), (Same, "ctx".into())]);
        let in_json = serde_json::json!({"patch": patch}).to_string();
        assert_eq!(edit_diff("apply_patch", &in_json).unwrap().len(), 5);
        assert_eq!(kinds(&patch_lines("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b")), vec![(Hunk, "-1 +1".into()), (Del, "a".into()), (Add, "b".into())]);
        // O diff que o Slim cortou termina com o aviso, e o aviso não conta como linha mudada.
        let cut = serde_json::json!({"path": "a.rs", "patch": "@@ -1,1 +1,1 @@\n-a\n+b\n@@ diff cortado: linhas omitidas @@\n"}).to_string();
        assert_eq!(kinds(&edit_diff("patch", &cut).unwrap()).last(), Some(&(Hunk, "diff cortado: linhas omitidas".into())));
        assert!(edit_diff("Read", &input).is_none(), "só passos de edição");
        assert!(edit_diff("Edit", "{}").is_none(), "sem linhas, sem diff");
    }

    #[test]
    fn header_shows_model_and_summed_cost() {
        let status = |t: &str| Msg::Status { text: t.into(), is_error: false, at_ms: 0 };
        let msgs = vec![status("Concluído: 4 s, 2 passos, US$ 0,0615"), Msg::Assistant { text: "custa US$ 9".into() }, status("Concluído: US$ 1,50 (cache)"), status("Concluído: 3 s")];
        assert!((session_cost(&msgs) - 1.5615).abs() < 1e-9, "{}", session_cost(&msgs));
        assert_eq!(session_cost(&[status("US$ 2 no total")]), 2.0, "o número sem a palavra depois");
        assert_eq!(session_cost(&[status("US$ ,")]), 0.0, "lixo não conta");
        let codex = vec![status("Concluído: 1.234.567 tokens de entrada, 8.901 de saída"), status("Concluído: 10 tokens de entrada, 0 de saída"), Msg::Assistant { text: "Concluído: 5 tokens de entrada".into() }];
        assert_eq!(session_tokens(&codex), 1_243_478);
        assert_eq!(session_tokens(&[status("Concluído: x.1 tokens de entrada, .. de saída")]), 0, "lixo não conta");
        assert_eq!(session_tokens(&[status("Concluído: 4 s, 2 passos, US$ 0,06")]), 0);
        assert_eq!(session_tokens(&[status("Erro: 5 tokens de entrada")]), 0, "só as linhas de fim de turno");
        assert_eq!(header_info("", &msgs, true), "modelo padrão  ·  US$ 1,56");
        assert_eq!(header_info(" GPT-5.6 Sol ", &[], true), "GPT-5.6 Sol", "sem gasto, só o modelo");
        assert_eq!(header_info("GPT-5.6 Sol", &codex, true), "GPT-5.6 Sol  ·  1,2 mi tokens");
        assert_eq!(header_info("GPT-5.6 Sol", &codex, false), "GPT-5.6 Sol", "com o anel de contexto, os tokens vão para a dica dele");
        assert_eq!(fmt_tokens(0), "0 tokens");
        assert_eq!(fmt_tokens(999), "999 tokens");
        assert_eq!(fmt_tokens(1_000), "1 mil tokens");
        assert_eq!(fmt_tokens(13_345), "13,3 mil tokens");
        assert_eq!(fmt_tokens(999_949), "999,9 mil tokens");
        assert_eq!(fmt_tokens(999_950), "1 mi tokens", "não vira 1000 mil");
        assert_eq!(fmt_tokens(u64::MAX).ends_with(" mi tokens"), true);
    }

    #[test]
    fn handoff_keeps_the_end_of_long_conversations() {
        let mut s = session();
        s.title = "Tema".into();
        s.messages = vec![Msg::User { text: "oi".into(), at_ms: 1, model: String::new() }, Msg::Assistant { text: "olá".into() }];
        let t = handoff_text(&s);
        assert!(t.starts_with("Continuação da sessão \"Tema\"") && t.contains("olá") && t.ends_with("Siga de onde paramos."), "{t}");
        assert!(!t.contains("começo cortado"));
        // Longa (com letras de 2 bytes para testar o corte): o começo sai, o fim fica.
        s.messages = vec![Msg::User { text: format!("INÍCIO {}", "ã".repeat(HANDOFF_MAX)), at_ms: 1, model: String::new() }, Msg::Assistant { text: "FIM".into() }];
        let t = handoff_text(&s);
        assert!(t.contains("(começo cortado)") && t.contains("FIM") && !t.contains("INÍCIO"));
        assert!(t.len() < HANDOFF_MAX + 200);
    }

    #[test]
    fn pasted_images_round_trip_to_a_thumbnail() {
        let mut img = egui::ColorImage::filled([300, 150], Color32::from_rgb(200, 10, 10));
        img.pixels[0] = Color32::from_rgb(0, 0, 255);
        let path = save_pasted_image(&img).unwrap();
        assert!(path.starts_with(pasted_dir()) && path.extension().is_some_and(|e| e == "png"));
        let thumb = png_thumbnail(&path).unwrap();
        assert!(thumb.size[0] <= THUMB_PX && thumb.size[1] <= THUMB_PX, "{:?}", thumb.size);
        assert!(thumb.size[0].abs_diff(2 * thumb.size[1]) <= 2, "mantém a proporção: {:?}", thumb.size);
        assert_eq!(thumb.pixels[0], Color32::from_rgb(0, 0, 255));
        assert_eq!(thumb.pixels[thumb.pixels.len() - 1], Color32::from_rgb(200, 10, 10));
        let _ = std::fs::remove_file(&path);
        assert!(save_pasted_image(&egui::ColorImage::filled([0, 0], Color32::WHITE)).is_err());
        assert!(png_thumbnail(Path::new("/não/existe.png")).is_none());
        // Arquivo que não é PNG.
        let junk = pasted_dir().join("nao-e-png.png");
        std::fs::write(&junk, b"texto").unwrap();
        assert!(png_thumbnail(&junk).is_none());
        let _ = std::fs::remove_file(&junk);
    }

    #[test]
    fn drafts_stay_with_their_session() {
        let mut app = App::new(Store::default(), None, None);
        app.composer = "meio escrito".into();
        app.attachments = vec!["a.png".into()];
        app.swap_draft(Some(Some(1)), Some(2));
        assert!(app.composer.is_empty() && app.attachments.is_empty(), "a sessão 2 abre com o campo vazio");
        app.composer = "outra".into();
        app.swap_draft(Some(Some(2)), Some(1));
        assert_eq!((app.composer.as_str(), app.attachments.len()), ("meio escrito", 1), "volta o rascunho da 1");
        app.composer = "  ".into();
        app.attachments.clear();
        app.swap_draft(Some(Some(1)), None);
        assert!(!app.drafts.contains_key(&Some(1)), "rascunho em branco não fica guardado");
        assert_eq!(app.drafts.get(&Some(2)).map(|d| d.0.as_str()), Some("outra"));
        // Primeiro quadro (sem tela anterior): só traz o rascunho da que abriu.
        app.composer.clear();
        app.swap_draft(None, Some(2));
        assert_eq!(app.composer, "outra");
    }

    #[test]
    fn notices_collapse_into_one_notification() {
        assert_eq!(notice_text(&[]), None);
        let one = [("Tema".to_string(), "O agente terminou".to_string())];
        assert_eq!(notice_text(&one), Some(("Tema".into(), "O agente terminou".into())));
        let two = [one[0].clone(), ("Parser".to_string(), "Esperando sua resposta".to_string())];
        assert_eq!(notice_text(&two), Some(("2 sessões pedem atenção".into(), "Tema, Parser".into())));
    }

    #[test]
    fn a_long_pause_on_the_same_day_gets_the_time() {
        assert!(!turn_break(None, TURN_BREAK_MS * 3), "a primeira mensagem não");
        assert!(!turn_break(Some(0), TURN_BREAK_MS * 3), "hora desconhecida não");
        assert!(!turn_break(Some(10), 10 + TURN_BREAK_MS - 1));
        assert!(turn_break(Some(10), 10 + TURN_BREAK_MS));
        assert!(!turn_break(Some(500), 100), "relógio que volta não");
    }

    #[test]
    fn turn_files_sum_lines_per_file_and_main_file_wins_ties_by_order() {
        let mut files = Vec::new();
        add_turn_files(&mut files, &["a.rs".into()], Some((3, 1)));
        add_turn_files(&mut files, &["a.rs".into()], Some((2, 0)));
        add_turn_files(&mut files, &["b.rs".into(), "c.rs".into()], Some((9, 9)));
        add_turn_files(&mut files, &["d.rs".into()], None);
        assert_eq!(files[0], TurnFile { path: "a.rs".into(), added: 5, removed: 1, counted: true });
        assert!(!files[1].counted && !files[2].counted, "um patch de vários arquivos não diz quanto foi de cada um");
        assert_eq!((files[1].added, files[2].path.as_str()), (0, "c.rs"));
        assert!(!files[3].counted);
        assert_eq!(files.len(), 4);
        assert_eq!(main_file(&[]), None);
        assert_eq!(main_file(&["x".into(), "y".into(), "y".into()]), Some("y".into()));
        assert_eq!(main_file(&["x".into(), "y".into()]), Some("x".into()), "no empate, o primeiro");
    }

    #[test]
    fn shell_blocks_give_one_command_for_the_terminal() {
        assert_eq!(shell_command("bash", "cargo test\n"), Some("cargo test".into()));
        assert_eq!(shell_command(" Shell ", "# comentário\n\n  ls -la  \n"), Some("ls -la".into()));
        assert_eq!(shell_command("sh", "cargo build \\\n  --release"), Some("cargo build --release".into()), "continuações juntas");
        assert_eq!(shell_command("console", "$ git status\nOn branch main\nnothing to commit"), Some("git status".into()), "a saída não é comando");
        assert_eq!(shell_command("bash", "$ ls\nfoo bar\n$ pwd"), None, "dois comandos");
        assert_eq!(shell_command("bash", "cd app\ncargo test"), None);
        assert_eq!(shell_command("rust", "fn main() {}"), None);
        assert_eq!(shell_command("bash", "\n# só comentário\n"), None);
        assert_eq!(shell_command("", "ls"), None, "sem linguagem não é shell");
    }

    #[test]
    fn slash_and_mention_read_what_is_being_typed() {
        assert_eq!(slash_query("/sw"), Some("sw"));
        assert_eq!(slash_query("/"), Some(""));
        assert_eq!(slash_query("/swarm tarefa"), None, "depois do espaço já é a tarefa");
        assert_eq!(slash_query("oi /swarm"), None);
        assert_eq!(mention_at("veja @src/a", 11), Some((5, "src/a")));
        assert_eq!(mention_at("@", 1), Some((0, "")));
        assert_eq!(mention_at("veja @src/a depois", 11), Some((5, "src/a")), "o cursor no fim da palavra");
        assert_eq!(mention_at("veja @src/a", 8), None, "o cursor no meio da palavra");
        assert_eq!(mention_at("mande para a@b.com", 18), None, "e-mail não é citação");
        assert_eq!(mention_at("ação @ç", 7), Some((7, "ç")), "o cursor conta letras; o começo vem em bytes");
        assert_eq!(mention_at("veja ", 5), None);
        assert_eq!(mention_at("x", 99), None, "cursor além do texto");
    }

    #[test]
    fn picking_in_the_composer_menu_replaces_what_was_typed() {
        let ctx = headless();
        let mut app = App::new(Store::default(), None, None);
        app.composer = "mude @ap depois".into();
        let menu = ComposerMenu::Mention { range: 5..8, query: "ap".into(), hits: vec!["src/app.rs".into()], loading: false };
        app.apply_menu_pick(&ctx, &menu, MenuPick::File("src/app.rs".into()));
        assert_eq!(app.composer, "mude @src/app.rs  depois");
        let caret = egui::text_edit::TextEditState::load(&ctx, composer_id()).and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0);
        assert_eq!(caret, Some("mude @src/app.rs ".chars().count()), "o cursor vai para depois do arquivo");
        app.apply_menu_pick(&ctx, &ComposerMenu::Slash(vec![]), MenuPick::Command(SWARM_COMMAND.into()));
        assert_eq!(app.composer, "/swarm ");
        // Texto que mudou por baixo (a faixa não cabe mais): nada é cortado.
        app.composer = "@x".into();
        app.apply_menu_pick(&ctx, &menu, MenuPick::File("a".into()));
        assert_eq!(app.composer, "@x");
        let keys = (ComposerMenu::Slash(vec![]).key(), menu.key());
        assert_ne!(keys.0, keys.1);
        assert_eq!(menu.rows(), 1);
    }

    #[test]
    fn the_composer_menu_offers_swarm_only_where_it_does_something() {
        let ctx = headless();
        let mut app = App::new(Store::default(), None, None);
        let pid = app.store.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        // Sem skills neste projeto (a lista já lida, para nada ser lido do disco aqui).
        app.skills_index = Some((std::env::temp_dir(), Instant::now(), std::sync::Arc::new(Vec::new())));
        app.composer = "/sw".into();
        assert!(matches!(app.composer_menu(&ctx, None, pid), Some(ComposerMenu::Slash(c)) if c.len() == 1));
        app.composer = "/xyz".into();
        assert!(app.composer_menu(&ctx, None, pid).is_none(), "nenhum comando com esse começo");
        let sid = app.store.add_session(pid);
        app.store.session_mut(sid).unwrap().swarm = Some(store::SwarmLink { role: Default::default(), id: "s1".into(), member: "coordenador".into() });
        app.composer = "/".into();
        assert!(matches!(app.composer_menu(&ctx, Some(sid), pid), Some(ComposerMenu::Slash(c)) if c.iter().map(|(n, _)| n.as_str()).eq([COMPACT_COMMAND])), "numa sessão de swarm o /swarm não faz nada");
        // Esc fecha até o texto mudar.
        app.cmd_hidden = Some("/".into());
        assert!(app.composer_menu(&ctx, None, pid).is_none());
        app.composer = "/s".into();
        assert!(app.composer_menu(&ctx, None, pid).is_some());
        assert!(app.cmd_hidden.is_none());
    }

    #[test]
    fn rows_scrolled_out_of_a_list_leave_the_accessibility_map() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(200.0, 300.0));
        let row = |y: f32| egui::Rect::from_min_size(egui::pos2(0.0, y), Vec2::new(200.0, 32.0));
        assert_eq!(ax_visible(row(150.0), clip), Some(row(150.0)), "à vista, igual");
        assert_eq!(ax_visible(row(80.0), clip), Some(egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(200.0, 112.0))), "metade: só a parte visível");
        assert_eq!(ax_visible(row(20.0), clip), None, "acima da busca: some");
        assert_eq!(ax_visible(row(300.0), clip), None, "encostada na borda: some");
    }

    #[test]
    fn undoing_a_provider_switch_puts_the_project_model_back() {
        let mut app = App::new(Store::default(), None, None);
        let pid = app.store.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        {
            let pr = app.store.project_mut(pid).unwrap();
            pr.model = "gpt-5.6-sol".into();
            pr.provider = "openai".into();
        }
        // O provedor de antes é o que já está em uso: só o projeto volta.
        let active = app.accounts.active;
        app.restore_model(pid, AgentKind::Slim, "claude-sonnet".into(), "anthropic".into(), "high".into(), active);
        let pr = app.store.project(pid).unwrap();
        assert_eq!((pr.model.as_str(), pr.provider.as_str(), pr.effort.as_str()), ("claude-sonnet", "anthropic", "high"));
        assert_eq!(app.accounts.active, active);
        let undo = ToastAction::RestoreModel { pid, agent: AgentKind::Slim, model: String::new(), provider: String::new(), effort: "high".into(), active: None };
        app.toast_with("O Slim passou a usar OpenAI, também no terminal.", ToastIcon::Info, Some(("Desfazer", undo.clone())));
        assert_eq!(app.toasts[0].action, Some(("Desfazer", undo)));
    }

    #[test]
    fn old_messages_load_without_a_model_and_empty_models_are_not_saved() {
        let old: Msg = serde_json::from_str(r#"{"User":{"text":"oi","at_ms":5}}"#).unwrap();
        assert_eq!(old, Msg::User { text: "oi".into(), at_ms: 5, model: String::new() });
        assert!(!serde_json::to_string(&old).unwrap().contains("model"));
        let new = Msg::User { text: "oi".into(), at_ms: 5, model: "GPT-5.6 Sol".into() };
        assert_eq!(serde_json::from_str::<Msg>(&serde_json::to_string(&new).unwrap()).unwrap(), new);
    }

    #[test]
    fn effort_follows_what_each_model_accepts() {
        use slim_tui::api::LoginProvider as L;
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let mut app = App::new(st, None, None);
        app.accounts = crate::accounts::Accounts::demo("");
        let five = ["low", "medium", "high", "xhigh", "max"];
        assert_eq!(app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), "claude-opus-5-5"), five, "a Anthropic não tem Ultra");
        assert_eq!(app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), "claude-sonnet-4-6"), ["low", "medium", "high", "max"]);
        assert!(app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), "claude-haiku-5-5").is_empty(), "o Haiku não tem o ajuste");
        assert_eq!(app.effort_levels_for(AgentKind::Slim, Some(L::OpenAiCodex), "gpt-5.6-sol"), five, "o que o catálogo diz");
        assert_eq!(app.effort_levels_for(AgentKind::Slim, Some(L::OpenAiCodex), "nome-digitado").len(), 6, "fora do catálogo: a escolha é da pessoa");
        assert_eq!(app.default_effort_for(Some(L::Anthropic), "claude-opus-5-5"), Some("medium"), "o padrão do Opus 5.5");
        assert_eq!(app.default_effort_for(Some(L::Anthropic), "claude-sonnet-4-6"), Some("high"));
        assert_eq!(app.default_effort_for(Some(L::Anthropic), "claude-haiku-5-5"), None, "o Haiku não tem o ajuste");
        assert_eq!(app.default_effort_for(Some(L::OpenAiCodex), "gpt-5.6-sol"), None, "sem padrão documentado");
        let mut proj = app.store.project(pid).unwrap().clone();
        proj.provider = crate::accounts::meta(L::Anthropic).store_key.to_string();
        proj.effort = "ultra".into();
        assert_eq!(app.run_effort(&proj, "claude-opus-5-5"), "", "o Ultra do GPT não quebra o Claude");
        proj.effort = "xhigh".into();
        assert_eq!(app.run_effort(&proj, "claude-opus-5-5"), "xhigh");
        assert_eq!(app.run_effort(&proj, "claude-haiku-5-5"), "");
        // Sem modelo escolhido no provedor em uso: vale o padrão dele (gpt-5.6-sol na demonstração).
        proj.provider = crate::accounts::meta(L::OpenAiCodex).store_key.to_string();
        proj.effort = " max ".into();
        assert_eq!(app.run_effort(&proj, ""), "max");
        proj.effort = "ultra".into();
        assert_eq!(app.run_effort(&proj, ""), "");
        proj.effort = String::new();
        assert_eq!(app.run_effort(&proj, "gpt-5.6-sol"), "", "padrão continua padrão");
    }

    #[test]
    fn effort_above_the_new_models_default_falls_back_to_it() {
        let five = ["low", "medium", "high", "xhigh", "max"];
        assert_eq!(effort_for_new_model("high", &five, Some("medium")), "", "Alto num Opus 5.5 volta ao Médio");
        assert_eq!(effort_for_new_model("medium", &five, Some("medium")), "medium");
        assert_eq!(effort_for_new_model("low", &five, Some("medium")), "low");
        assert_eq!(effort_for_new_model("ultra", &five, Some("medium")), "", "nível que o modelo não aceita some");
        assert_eq!(effort_for_new_model("", &five, Some("medium")), "");
        assert_eq!(effort_for_new_model("high", &five, None), "high", "sem padrão documentado, a escolha fica");
        assert_eq!(effort_reset_note(Some("medium")), "Esforço voltou ao padrão do modelo (Médio).");
        assert_eq!(effort_reset_note(None), "Esforço voltou ao padrão do modelo.");
    }

    #[test]
    fn markdown_blocks_cover_rules_checklists_and_tables() {
        let src = "---\n- [ ] pendente\n- [x] feito\n\n| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n";
        let blocks = md_blocks(src);
        assert!(matches!(blocks.first(), Some(MdBlock::Rule)), "{blocks:?}");
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Check { done: false, text, .. } if text == "pendente")));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Check { done: true, text, .. } if text == "feito")));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Table { header: true, rows } if rows == &[vec!["Col A", "Col B"], vec!["1", "2"]])));
    }

    #[test]
    fn path_lang_and_composer_tokens_are_recognized() {
        assert_eq!(path_lang(Path::new("src/main.rs")), "rs");
        assert_eq!(path_lang(Path::new("Cargo.toml")), "toml");
        assert_eq!(path_lang(Path::new("README")), "");
        let job = composer_layout_job("/compact leia @src/main.rs", 400.0, &FontId::proportional(theme::FS_UI), &theme::DARK);
        assert!(job.sections.iter().any(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == "/compact" && s.format.underline != Stroke::NONE));
        assert!(job.sections.iter().any(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == "@src/main.rs" && s.format.background != Color32::TRANSPARENT));
    }

    #[test]
    fn command_palette_opens_with_cmd_p_and_draws_headless() {
        let mut st = Store::default();
        let pid = st.add_project("Projeto", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        let ctx = headless();
        let cmd_p = egui::Event::Key { key: Key::P, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        let mut out = ctx.run_ui(input(0.0, vec![cmd_p]), |ui| app.frame(ui));
        out.textures_delta.clear();
        assert!(matches!(app.dialog, Some(Dialog::CommandPalette { .. })));
        let mut out = ctx.run_ui(input(0.05, vec![egui::Event::Text("config".into())]), |ui| app.frame(ui));
        out.textures_delta.clear();
        let esc = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut out = ctx.run_ui(input(0.10, vec![esc]), |ui| app.frame(ui));
        out.textures_delta.clear();
        assert!(app.dialog.is_none());
    }

    #[test]
    fn workspace_helpers_handle_icons_terminal_clear_and_inline_find() {
        assert_eq!(ws_file_icon("app", true, false), "📁");
        assert_eq!(ws_file_icon("app", true, true), "📂");
        assert_eq!(ws_file_icon("Cargo.toml", false, false), "⚙");
        assert_eq!(ws_file_icon("run.sh", false, false), ">_");
        assert_eq!(ws_file_icon("index.html", false, false), "🌐");
        assert_eq!(ws_file_icon("main.rs", false, false), "📄");

        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let proj = st.project(pid).unwrap().clone();
        let mut app = App::new(st, None, None);
        app.ws.term_log.push(TermEntry { cmd: "echo ok".into(), out: "ok".into(), code: Some(0), ms: 5 });
        app.term_start(&proj, "clear".into());
        assert!(app.ws.term_log.is_empty());

        let ctx = headless();
        let mut hits = 0usize;
        ctx.run_ui(input(0.0, vec![]), |ui| {
            let job = egui::text::LayoutJob::simple("Tema claro e tema escuro".into(), FontId::proportional(14.0), Color32::WHITE, 400.0);
            let galley = ui.painter().layout_job(job);
            hits = find_match_rects(&galley, "tema").len();
        }).textures_delta.clear();
        assert_eq!(hits, 2);
    }
}
