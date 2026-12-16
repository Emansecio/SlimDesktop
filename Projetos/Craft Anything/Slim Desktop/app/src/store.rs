//! Projetos, sessões e configurações, salvos em um único arquivo JSON local.

use crate::agent::{AgentKind, Autonomy};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub agent: AgentKind,
    #[serde(default)]
    pub model: String,
    /// Provedor do Slim de onde vem o modelo (nome do arquivo de login, como "anthropic");
    /// vazio = o provedor em uso no Slim.
    #[serde(default)]
    pub provider: String,
    /// Esforço de raciocínio escolhido no campo de mensagem ("" = padrão do agente).
    #[serde(default)]
    pub effort: String,
    #[serde(default)]
    pub autonomy: Autonomy,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub created_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Msg {
    User {
        text: String,
        at_ms: u64,
        /// Nome do modelo que respondeu a este turno ("GPT-5.6 Sol"); vazio nas conversas antigas.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        model: String,
    },
    Assistant {
        text: String,
    },
    Thinking {
        text: String,
        #[serde(default)]
        at_ms: u64,
    },
    Tool {
        id: String,
        name: String,
        input: String,
        output: Option<String>,
        is_error: bool,
        #[serde(default)]
        started_ms: u64,
        #[serde(default)]
        ended_ms: u64,
    },
    Status {
        text: String,
        is_error: bool,
        /// Quando a linha apareceu (0 nas conversas salvas antes deste campo existir).
        #[serde(default)]
        at_ms: u64,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    pub id: u64,
    pub project_id: u64,
    pub title: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// Quando a pessoa escreveu por último nesta conversa (0: ainda não, ou conversa de antes deste
    /// campo). É o que ordena a lista: o que o agente devolve muda só o `updated_ms`.
    #[serde(default)]
    pub acted_ms: u64,
    /// Id da conversa no próprio agente, para continuar de onde parou.
    #[serde(default)]
    pub agent_session: Option<String>,
    /// Agente que criou `agent_session` (trocar de agente começa uma conversa nova nele).
    #[serde(default)]
    pub agent_session_kind: Option<AgentKind>,
    #[serde(default)]
    pub messages: Vec<Msg>,
    /// Mensagens herdadas de um fork (não entram novamente na contagem de gasto desta sessão).
    #[serde(default)]
    pub spend_msg_offset: usize,
    /// Tokens efetivos ponderados acumulados entre reinícios do processo (usado no teto do swarm).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub weighted_tokens: u64,
    /// Tokens totais consumidos por subagentes nativos nesta sessão (persistido entre reinícios).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub subagent_tokens: u64,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    /// Quanto do contexto do modelo a conversa usava na última resposta: (tokens, limite).
    /// (0, 0) quando o agente não informa.
    #[serde(default)]
    pub context: (u64, u64),
    /// Agente de um swarm (ver `swarm/`): de qual swarm e com que nome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm: Option<SwarmLink>,
    /// Swarms anteriores já encerrados que esta conversa coordenou (mantém os workers antigos
    /// agrupados sob ela na sidebar após voltar ao modo normal).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub past_swarms: Vec<String>,
    /// Modelo e autonomia desta sessão quando diferem dos do projeto (agentes de um swarm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy_override: Option<Autonomy>,
    /// Pasta de trabalho própria do agente de swarm (cópia ou clone do projeto).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<crate::swarm::worktree::Work>,
    /// Onde o agente roda quando não é a pasta do projeto: a cópia dele ou a de outro agente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Mensagem já na conversa que aguardava o agente anterior sair antes de fechar: volta
    /// pausada ao reabrir e é retomada com `start_run` (sem passar por `send`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    /// As mensagens na fila desta conversa, para não se perderem se o app fechar ou cair: voltam
    /// pausadas ao reabrir, como a fila do Slim no terminal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<String>,
    /// Quantas mensagens a pessoa já viu: ao voltar, "Novas mensagens" marca onde parou.
    #[serde(default)]
    pub seen: usize,
    /// Sessão de origem quando esta conversa foi aberta com contexto herdado (handoff).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_from: Option<ContinuedFrom>,
    /// A pessoa renomeou esta sessão manualmente (o título automático não sobrescreve).
    #[serde(default)]
    pub title_custom: bool,
    /// Já pedimos um título automático para esta sessão uma vez.
    #[serde(default)]
    pub title_asked: bool,
    /// Conta cada acesso para alterar a sessão (`Store::session_mut`). Não é salvo: a tela usa
    /// para saber, sem reler as mensagens, que o que ela guardou desta conversa ainda vale.
    #[serde(skip)]
    pub rev: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

impl Session {
    /// O instante que ordena a conversa em "mais recentes": a última vez que a pessoa escreveu, não
    /// a última coisa que o agente devolveu (senão duas conversas rodando ao mesmo tempo trocam de
    /// lugar na lista a cada evento).
    pub fn order_ms(&self) -> u64 {
        if self.acted_ms != 0 {
            self.acted_ms
        } else {
            self.updated_ms
        }
    }

    /// A pessoa escreveu aqui: a conversa sobe na lista.
    pub fn acted(&mut self, at: u64) {
        self.acted_ms = at;
        self.updated_ms = at;
    }

    /// Atividade que não veio da pessoa (agente, aviso, comando em segundo plano): muda o "há
    /// quanto tempo" e deixa a conversa onde está na lista.
    pub fn touch(&mut self, at: u64) {
        if self.acted_ms == 0 {
            self.acted_ms = self.updated_ms.max(1);
        }
        self.updated_ms = at;
    }
}

/// Referência leve à sessão anterior de onde esta conversa herdou contexto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuedFrom {
    pub session_id: u64,
    pub title: String,
    #[serde(default)]
    pub files: usize,
}

fn is_worker(r: &crate::swarm::roster::Role) -> bool {
    *r == crate::swarm::roster::Role::Worker
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwarmLink {
    /// Papel do agente (decide as instruções e as permissões de cada execução).
    #[serde(default, skip_serializing_if = "is_worker")]
    pub role: crate::swarm::roster::Role,
    pub id: String,
    pub member: String,
    /// `true` até o primeiro turno deste swarm ser aceito pelo modelo: injeta o prompt de papel
    /// uma única vez mesmo em sessões retomadas (coordenador promovido ou worker forkado).
    #[serde(default, skip_serializing_if = "is_false")]
    pub role_prompt_pending: bool,
    /// Tokens ponderados já gastos na conversa antes deste swarm começar (não descontam do teto).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub tokens_baseline: u64,
}

impl SwarmLink {
    pub fn new(
        id: impl Into<String>,
        member: impl Into<String>,
        role: crate::swarm::roster::Role,
    ) -> Self {
        Self {
            role,
            id: id.into(),
            member: member.into(),
            role_prompt_pending: false,
            tokens_baseline: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackdropScope {
    NewSessionOnly,
    #[default]
    Everywhere,
}

impl BackdropScope {
    pub const ALL: [BackdropScope; 2] = [BackdropScope::NewSessionOnly, BackdropScope::Everywhere];
    pub fn label(self) -> &'static str {
        match self {
            BackdropScope::NewSessionOnly => "Tela inicial",
            BackdropScope::Everywhere => "Inicial e conversas",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackdropBlur {
    #[default]
    None,
    Soft,
    Strong,
}

impl BackdropBlur {
    pub const ALL: [BackdropBlur; 3] =
        [BackdropBlur::None, BackdropBlur::Soft, BackdropBlur::Strong];
    pub fn label(self) -> &'static str {
        match self {
            BackdropBlur::None => "Nenhum",
            BackdropBlur::Soft => "Leve",
            BackdropBlur::Strong => "Forte",
        }
    }
}

/// Preferências do plano de fundo (id estável para o catálogo escalar sem migrações).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackdropSettings {
    #[serde(default = "default_backdrop_id")]
    pub id: String,
    #[serde(default)]
    pub scope: BackdropScope,
    /// Presença visual do fundo (0.2..=1.0). Na conversa o app aplica um véu extra de leitura.
    #[serde(default = "default_backdrop_intensity")]
    pub intensity: f32,
    /// Permite pausar fundos animados individualmente mesmo sem ativar "Reduzir animações".
    #[serde(default = "default_true")]
    pub animate: bool,
    /// Velocidade dos fundos animados (0.5 = calma, 1.0 = normal).
    #[serde(default = "default_backdrop_speed")]
    pub speed: f32,
    /// Desfoque aplicado sobre imagens estáticas ou importadas.
    #[serde(default)]
    pub blur: BackdropBlur,
}

pub const DEFAULT_BACKDROP_ID: &str = "classic";

fn default_backdrop_id() -> String {
    DEFAULT_BACKDROP_ID.to_string()
}

fn default_backdrop_intensity() -> f32 {
    0.75
}

fn default_backdrop_speed() -> f32 {
    1.0
}

impl Default for BackdropSettings {
    fn default() -> Self {
        BackdropSettings {
            id: default_backdrop_id(),
            scope: BackdropScope::Everywhere,
            intensity: default_backdrop_intensity(),
            animate: true,
            speed: default_backdrop_speed(),
            blur: BackdropBlur::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SortOrder {
    #[default]
    Recent,
    Alphabetical,
    /// A ordem em que a pessoa arrumou (Mover para cima/baixo).
    Manual,
}

impl SortOrder {
    pub const ALL: [SortOrder; 3] = [
        SortOrder::Recent,
        SortOrder::Alphabetical,
        SortOrder::Manual,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SortOrder::Recent => "Mais recentes",
            SortOrder::Alphabetical => "Alfabética",
            SortOrder::Manual => "Manual",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub theme: ThemePref,
    #[serde(default)]
    pub default_autonomy: Autonomy,
    #[serde(default)]
    pub sort: SortOrder,
    #[serde(default)]
    pub show_workspace: bool,
    /// Largura salva do painel direito do projeto.
    #[serde(default)]
    pub workspace_panel_width: Option<f32>,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default)]
    pub two_line_rows: bool,
    /// Menos movimento: sem brilho no "Pensando…", sem cursor piscando e sem rolagem suave.
    #[serde(default)]
    pub reduce_motion: bool,
    /// Tamanho do texto e da interface (1.0 = 100%). Também muda com ⌘ + e ⌘ −.
    #[serde(default = "default_scale")]
    pub text_scale: f32,
    /// Pede atenção (o ícone pula no Dock) quando um agente termina com a janela em segundo plano.
    #[serde(default = "default_true")]
    pub notify_done: bool,
    /// Quantas mensagens a pessoa já mandou: as dicas de teclado da tela inicial somem depois de algumas.
    #[serde(default)]
    pub sent_count: u32,
    /// Conversa compacta: menos espaço entre as linhas, os passos e os turnos.
    #[serde(default)]
    pub compact_chat: bool,
    /// Mostra o resumo do raciocínio do modelo. Desligado, o modelo continua
    /// pensando, mas o resumo não aparece e a resposta começa mais cedo.
    #[serde(default = "default_true")]
    pub show_thinking: bool,
    /// Anthropic Fast Mode (`"speed": "fast"`, opt-in): até 2,5× mais tokens/s
    /// em modelos Claude compatíveis na API oficial, com custo 2× por token.
    #[serde(default)]
    pub anthropic_fast: bool,
    /// Plano de fundo da tela inicial e das conversas (ver `backdrop/`).
    #[serde(default)]
    pub backdrop: BackdropSettings,
    /// Já garantiu o servidor MCP global `chrome-devtools` uma vez no `slim.toml` global.
    #[serde(default)]
    pub chrome_devtools_mcp_bootstrapped: bool,
    /// Já gravou a skill global `agent-browser` uma vez (ver `skills.rs`).
    #[serde(default)]
    pub agent_browser_skill_bootstrapped: bool,
    /// Impede o computador de hibernar enquanto há trabalho rodando (com folga após terminar).
    #[serde(default = "default_true")]
    pub keep_awake: bool,
    /// Gera um título curto e descritivo automaticamente após o primeiro turno da conversa.
    #[serde(default = "default_true")]
    pub auto_titles: bool,
    /// Agrupa frases curtas de transição antes de blocos de ferramentas.
    #[serde(default = "default_true")]
    pub collapse_lead_ins: bool,
    /// Cria um worktree isolado automaticamente ao abrir uma conversa paralela no mesmo projeto.
    #[serde(default)]
    pub auto_lanes: bool,
    /// Usa provedor e modelo próprios como padrão para subagentes nativos.
    #[serde(default)]
    pub subagent_custom_enabled: bool,
    /// Chave do provedor padrão dos subagentes (`anthropic`, `devin`, `openai-codex`, etc.).
    #[serde(default)]
    pub subagent_provider: String,
    /// Identificador do modelo padrão dos subagentes no catálogo do provedor escolhido.
    #[serde(default)]
    pub subagent_model: String,
}

fn default_scale() -> f32 {
    1.0
}

fn default_sidebar_width() -> f32 {
    crate::theme::SIDEBAR_WIDTH
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemePref::System,
            default_autonomy: Autonomy::Edit,
            sort: SortOrder::Recent,
            show_workspace: false,
            workspace_panel_width: None,
            sidebar_collapsed: false,
            sidebar_width: default_sidebar_width(),
            two_line_rows: false,
            reduce_motion: false,
            text_scale: 1.0,
            notify_done: true,
            sent_count: 0,
            compact_chat: false,
            show_thinking: true,
            anthropic_fast: false,
            backdrop: BackdropSettings::default(),
            chrome_devtools_mcp_bootstrapped: false,
            agent_browser_skill_bootstrapped: false,
            keep_awake: true,
            auto_titles: true,
            collapse_lead_ins: true,
            auto_lanes: false,
            subagent_custom_enabled: false,
            subagent_provider: String::new(),
            subagent_model: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Store {
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub sessions: Vec<Arc<Session>>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub selected_session: Option<u64>,
    #[serde(skip)]
    project_idx: std::collections::HashMap<u64, usize>,
    #[serde(skip)]
    session_idx: std::collections::HashMap<u64, usize>,
    #[serde(skip)]
    protected_shard_ids: HashSet<u64>,
}

impl Store {
    pub fn rebuild_indices(&mut self) {
        self.project_idx.clear();
        self.project_idx.reserve(self.projects.len());
        for (i, p) in self.projects.iter().enumerate() {
            self.project_idx.insert(p.id, i);
        }
        self.session_idx.clear();
        self.session_idx.reserve(self.sessions.len());
        for (i, s) in self.sessions.iter().enumerate() {
            self.session_idx.insert(s.id, i);
        }
    }

    #[inline]
    fn find_project_pos(&self, id: u64) -> Option<usize> {
        if let Some(&i) = self.project_idx.get(&id)
            && self.projects.get(i).is_some_and(|p| p.id == id)
        {
            return Some(i);
        }
        self.projects.iter().position(|p| p.id == id)
    }

    #[inline]
    fn find_session_pos(&self, id: u64) -> Option<usize> {
        if let Some(&i) = self.session_idx.get(&id)
            && self.sessions.get(i).is_some_and(|s| s.id == id)
        {
            return Some(i);
        }
        self.sessions.iter().position(|s| s.id == id)
    }

    fn new_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1) + 1;
        self.next_id
    }

    pub fn project(&self, id: u64) -> Option<&Project> {
        let i = self.find_project_pos(id)?;
        self.projects.get(i)
    }
    pub fn project_mut(&mut self, id: u64) -> Option<&mut Project> {
        let i = self.find_project_pos(id)?;
        self.projects.get_mut(i)
    }
    pub fn session(&self, id: u64) -> Option<&Session> {
        let i = self.find_session_pos(id)?;
        self.sessions.get(i).map(Arc::as_ref)
    }
    pub fn session_mut(&mut self, id: u64) -> Option<&mut Session> {
        let i = self.find_session_pos(id)?;
        let s = Arc::make_mut(self.sessions.get_mut(i)?);
        s.rev = s.rev.wrapping_add(1);
        Some(s)
    }
    /// A sessão compartilhada, para ler durante o desenho sem copiar nem tirar as mensagens dela.
    /// Enquanto este `Arc` vive, um `session_mut` copia a sessão inteira: solte-o antes de alterar.
    pub fn session_arc(&self, id: u64) -> Option<Arc<Session>> {
        let i = self.find_session_pos(id)?;
        self.sessions.get(i).cloned()
    }

    /// O Slim é o único harness: projetos que rodavam num programa de fora (Claude Code, Codex,
    /// OpenCode) passam a rodar no Slim. O modelo volta ao padrão (os apelidos desses programas
    /// não valem no Slim, nem os escolhidos para agentes de swarm) e as conversas deles não
    /// continuam: a próxima mensagem abre uma nova.
    fn migrate_to_slim(&mut self) -> bool {
        let mut moved = HashSet::new();
        for p in self
            .projects
            .iter_mut()
            .filter(|p| p.agent == AgentKind::Legacy)
        {
            p.agent = AgentKind::Slim;
            p.model.clear();
            p.provider.clear();
            moved.insert(p.id);
        }
        for s in self
            .sessions
            .iter_mut()
            .filter(|s| moved.contains(&s.project_id))
        {
            let s = Arc::make_mut(s);
            s.model_override = None;
            s.rev = s.rev.wrapping_add(1);
        }
        !moved.is_empty()
    }

    /// Limpa referências legadas a modelos removidos do catálogo (como os `fusion-*` do Devin),
    /// preservando o provedor do projeto para cair no modelo padrão sem quebrar a sessão.
    fn migrate_removed_models(&mut self) -> bool {
        let mut changed = false;
        for p in &mut self.projects {
            if crate::accounts::is_fusion_model_id(&p.model) {
                p.model.clear();
                p.effort.clear();
                changed = true;
            }
        }
        for s in &mut self.sessions {
            if s.model_override
                .as_deref()
                .is_some_and(crate::accounts::is_fusion_model_id)
            {
                let s = Arc::make_mut(s);
                s.model_override = None;
                s.rev = s.rev.wrapping_add(1);
                changed = true;
            }
        }
        if crate::accounts::is_fusion_model_id(&self.settings.subagent_model) {
            self.settings.subagent_model.clear();
            changed = true;
        }
        changed
    }

    pub fn add_project(
        &mut self,
        name: &str,
        path: PathBuf,
        agent: AgentKind,
        autonomy: Autonomy,
    ) -> u64 {
        let id = self.new_id();
        let name = if name.trim().is_empty() {
            folder_name(&path)
        } else {
            name.trim().to_string()
        };
        let pos = self.projects.len();
        self.projects.push(Project {
            id,
            name,
            path,
            agent,
            model: String::new(),
            provider: String::new(),
            effort: String::new(),
            autonomy,
            collapsed: false,
            created_ms: now_ms(),
        });
        self.project_idx.insert(id, pos);
        id
    }

    pub fn add_session(&mut self, project_id: u64) -> u64 {
        let id = self.new_id();
        let t = now_ms();
        let pos = self.sessions.len();
        self.sessions.push(Arc::new(Session {
            id,
            project_id,
            title: "Nova sessão".into(),
            created_ms: t,
            updated_ms: t,
            ..Default::default()
        }));
        self.session_idx.insert(id, pos);
        if let Some(p) = self.project_mut(project_id) {
            p.collapsed = false;
        }
        id
    }

    /// Remove o projeto da lista e as sessões dele; a pasta no disco não é tocada.
    pub fn remove_project(&mut self, id: u64) {
        self.projects.retain(|p| p.id != id);
        self.sessions.retain(|s| s.project_id != id);
        self.rebuild_indices();
        if self
            .selected_session
            .is_some_and(|s| self.session(s).is_none())
        {
            self.selected_session = None;
        }
    }

    pub fn remove_session(&mut self, id: u64) {
        self.sessions.retain(|s| s.id != id);
        self.rebuild_indices();
        if self.selected_session == Some(id) {
            self.selected_session = None;
        }
    }

    /// Sessões visíveis de um projeto, na ordem escolhida e filtradas pela busca.
    pub fn project_sessions(&self, project_id: u64, query: &str, archived: bool) -> Vec<&Session> {
        let q = query.trim().to_lowercase();
        let mut v: Vec<&Session> = self
            .sessions
            .iter()
            .map(Arc::as_ref)
            // Fixadas aparecem na seção própria; arquivadas só na lista de arquivadas.
            .filter(|s| {
                s.project_id == project_id && s.archived == archived && (archived || !s.pinned)
            })
            .filter(|s| q.is_empty() || session_matches(s, &q))
            .collect();
        match self.settings.sort {
            SortOrder::Recent | SortOrder::Manual => {
                v.sort_by_key(|s| std::cmp::Reverse(s.order_ms()))
            }
            SortOrder::Alphabetical => v.sort_by_key(|s| s.title.to_lowercase()),
        }
        v
    }

    pub fn sorted_project_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.projects.len()).collect();
        match self.settings.sort {
            SortOrder::Recent => {
                // Uma única passada O(S) pelas sessões em vez de O(P * S).
                let mut latest_by_project: std::collections::HashMap<u64, u64> =
                    std::collections::HashMap::with_capacity(self.projects.len());
                for s in &self.sessions {
                    let ord = s.order_ms();
                    latest_by_project
                        .entry(s.project_id)
                        .and_modify(|m| *m = (*m).max(ord))
                        .or_insert(ord);
                }
                order.sort_by_cached_key(|&i| {
                    let p = &self.projects[i];
                    std::cmp::Reverse(
                        latest_by_project
                            .get(&p.id)
                            .copied()
                            .unwrap_or(p.created_ms),
                    )
                });
            }
            SortOrder::Alphabetical => {
                order.sort_by_cached_key(|&i| self.projects[i].name.to_lowercase());
            }
            SortOrder::Manual => {}
        }
        order
    }

    pub fn sorted_projects(&self) -> Vec<&Project> {
        self.sorted_project_order()
            .into_iter()
            .map(|i| &self.projects[i])
            .collect()
    }

    pub fn move_project(&mut self, id: u64, delta: isize) {
        let Some(i) = self.find_project_pos(id) else {
            return;
        };
        let j = i as isize + delta;
        if j >= 0 && (j as usize) < self.projects.len() {
            let j = j as usize;
            self.projects.swap(i, j);
            self.project_idx.insert(self.projects[i].id, i);
            self.project_idx.insert(self.projects[j].id, j);
        }
    }

    pub fn move_project_to(&mut self, id: u64, target: usize) {
        let Some(from) = self.find_project_pos(id) else {
            return;
        };
        let to = target.min(self.projects.len().saturating_sub(1));
        if from != to {
            let p = self.projects.remove(from);
            self.projects.insert(to, p);
            self.rebuild_indices();
        }
    }

    /// Reordena `self.projects` de acordo com a permutação `order` (índices em `0..len`).
    pub fn reorder_projects(&mut self, order: &[usize]) {
        let n = self.projects.len();
        if order.len() != n {
            return;
        }
        let mut seen = vec![false; n];
        for &i in order {
            if i >= n || seen[i] {
                return;
            }
            seen[i] = true;
        }
        if order.iter().enumerate().all(|(pos, &i)| pos == i) {
            return;
        }
        let mut slots: Vec<Option<Project>> = self.projects.drain(..).map(Some).collect();
        self.projects = order.iter().filter_map(|&i| slots[i].take()).collect();
        self.rebuild_indices();
    }
}

pub(crate) fn session_matches(s: &Session, q_lower: &str) -> bool {
    session_match(s, q_lower).is_some()
}

/// Onde a sessão bate com a busca (`q_lower` já em minúsculas): `Some(None)` no título,
/// `Some(Some(trecho))` numa mensagem (o trecho em volta do achado), `None` em nenhum lugar.
pub(crate) fn session_match(s: &Session, q_lower: &str) -> Option<Option<String>> {
    session_match_from(s, q_lower, 0).0
}

/// Igual a [`session_match`], permitindo pular mensagens `< start_msg` (quando um prefixo menor
/// já falhou nelas) e retornando o índice (`1`-based) da mensagem onde ocorreu o match.
pub fn session_match_from(
    s: &Session,
    q_lower: &str,
    start_msg: usize,
) -> (Option<Option<String>>, usize) {
    if contains_ci(&s.title, q_lower) {
        return (Some(None), 0);
    }
    for (rel_idx, m) in s.messages.iter().skip(start_msg).enumerate() {
        let found = match m {
            Msg::User { text, .. } | Msg::Assistant { text } => snippet(text, q_lower),
            _ => None,
        };
        if let Some(snip) = found {
            return (Some(Some(snip)), start_msg + rel_idx + 1);
        }
    }
    (None, 0)
}

#[inline]
fn match_rest_ci(haystack: &[u8], at: usize, rest: &[u8]) -> bool {
    haystack[at + 1..at + 1 + rest.len()]
        .iter()
        .zip(rest)
        .all(|(&hb, &nb)| hb.to_ascii_lowercase() == nb)
}

#[inline]
fn check_word_lanes<const ALPHA: bool>(
    haystack: &[u8],
    base: usize,
    mut zero_lanes: u64,
    first: u8,
    rest: &[u8],
) -> Option<usize> {
    let matches_at = |pos: usize| {
        let b = haystack[pos];
        let ok = if ALPHA {
            (b | 0x20) == first
        } else {
            b == first
        };
        ok && match_rest_ci(haystack, pos, rest)
    };
    if cfg!(target_endian = "little") {
        while zero_lanes != 0 {
            let lane = (zero_lanes.trailing_zeros() / 8) as usize;
            zero_lanes &= zero_lanes - 1;
            let pos = base + lane;
            if matches_at(pos) {
                return Some(pos);
            }
        }
    } else {
        for lane in 0..8 {
            let pos = base + lane;
            if matches_at(pos) {
                return Some(pos);
            }
        }
    }
    None
}

#[inline(always)]
fn find_ci_ascii_impl<const ALPHA: bool>(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    let first = needle_lower[0];
    let limit = haystack.len() - needle_lower.len() + 1;
    let rest = &needle_lower[1..];
    let splat_first = u64::from_ne_bytes([first; 8]);
    const MASK_20: u64 = 0x2020_2020_2020_2020;
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;

    let mut i = 0;
    while i + 16 <= limit {
        let w0 = u64::from_ne_bytes(haystack[i..i + 8].try_into().unwrap());
        let w1 = u64::from_ne_bytes(haystack[i + 8..i + 16].try_into().unwrap());
        let x0 = (if ALPHA { w0 | MASK_20 } else { w0 }) ^ splat_first;
        let x1 = (if ALPHA { w1 | MASK_20 } else { w1 }) ^ splat_first;
        let z0 = x0.wrapping_sub(LO) & !x0 & HI;
        let z1 = x1.wrapping_sub(LO) & !x1 & HI;
        if (z0 | z1) != 0 {
            if z0 != 0
                && let Some(pos) = check_word_lanes::<ALPHA>(haystack, i, z0, first, rest)
            {
                return Some(pos);
            }
            if z1 != 0
                && let Some(pos) = check_word_lanes::<ALPHA>(haystack, i + 8, z1, first, rest)
            {
                return Some(pos);
            }
        }
        i += 16;
    }
    while i + 8 <= limit {
        let w = u64::from_ne_bytes(haystack[i..i + 8].try_into().unwrap());
        let x = (if ALPHA { w | MASK_20 } else { w }) ^ splat_first;
        let z = x.wrapping_sub(LO) & !x & HI;
        if z != 0
            && let Some(pos) = check_word_lanes::<ALPHA>(haystack, i, z, first, rest)
        {
            return Some(pos);
        }
        i += 8;
    }
    while i < limit {
        let ok = if ALPHA {
            (haystack[i] | 0x20) == first
        } else {
            haystack[i] == first
        };
        if ok && match_rest_ci(haystack, i, rest) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Busca `needle_lower` (ASCII já em minúsculas) dentro de `haystack` ignorando maiúsculas
/// ASCII, sem alocar memória.
fn find_ci_ascii(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    let &first = needle_lower.first()?;
    if needle_lower.len() > haystack.len() {
        return None;
    }
    if first.is_ascii_lowercase() {
        find_ci_ascii_impl::<true>(haystack, needle_lower)
    } else {
        find_ci_ascii_impl::<false>(haystack, needle_lower)
    }
}

/// Apenas `\u{0130}` (`İ` → `"i\u{307}"`) e `\u{212a}` (`K` → `"k"`) dobram para ASCII no
/// `to_lowercase()`; `\u{017f}` (`ſ`) é incluído por precaução quando a busca tem `'i'`/`'k'`.
#[inline]
fn needs_unicode_fallback(text: &str, q_lower: &str) -> bool {
    if !q_lower.is_ascii() {
        return true;
    }
    let has_fold_target = q_lower
        .bytes()
        .any(|b| matches!(b, b'i' | b'I' | b'k' | b'K'));
    has_fold_target
        && !text.is_ascii()
        && (text.contains('\u{212a}') || text.contains('\u{017f}') || text.contains('\u{0130}'))
}

#[inline]
fn contains_ci(haystack: &str, q_lower: &str) -> bool {
    if q_lower.is_empty() {
        return true;
    }
    if needs_unicode_fallback(haystack, q_lower) {
        return haystack.to_lowercase().contains(q_lower);
    }
    find_ci_ascii(haystack.as_bytes(), q_lower.as_bytes()).is_some()
}

/// Quantas letras o trecho mostra antes do achado.
const SNIPPET_LEAD: usize = 24;
/// Tamanho máximo do trecho, em letras.
const SNIPPET_MAX: usize = 90;

/// O trecho de `text` em volta da primeira ocorrência de `q_lower`, numa linha só, com "…"
/// onde corta. `None` se não houver ocorrência.
#[inline]
pub fn snippet(text: &str, q_lower: &str) -> Option<String> {
    if q_lower.is_empty() {
        return None;
    }
    if needs_unicode_fallback(text, q_lower) {
        return snippet_unicode(text, q_lower);
    }
    let pos = find_ci_ascii(text.as_bytes(), q_lower.as_bytes())?;
    let win_start = text.floor_char_boundary(pos.saturating_sub(SNIPPET_LEAD * 4));
    let win_end = text.ceil_char_boundary((pos + q_lower.len() + SNIPPET_MAX * 4).min(text.len()));
    let win = &text[win_start..win_end];
    let rel_pos = pos - win_start;
    let prefix_chars = win[..rel_pos].chars().count();
    let start_in_win = prefix_chars.saturating_sub(SNIPPET_LEAD);
    let has_prefix = win_start > 0 || start_in_win > 0;

    let mut out = String::with_capacity(SNIPPET_MAX + 6);
    if has_prefix {
        out.push('…');
    }
    let mut iter = win.chars().skip(start_in_win);
    let mut taken = 0usize;
    let mut need_space = false;
    let mut any_word = false;
    while taken < SNIPPET_MAX {
        let Some(c) = iter.next() else {
            break;
        };
        taken += 1;
        if c.is_whitespace() {
            if any_word {
                need_space = true;
            }
        } else {
            if need_space {
                out.push(' ');
                need_space = false;
            }
            out.push(c);
            any_word = true;
        }
    }
    let has_suffix = win_end < text.len() || (taken == SNIPPET_MAX && iter.next().is_some());
    if has_suffix {
        out.push('…');
    }
    Some(out)
}

fn snippet_unicode(text: &str, q_lower: &str) -> Option<String> {
    // Sem achado, sai cedo e sem alocar (é o caso de quase todas as mensagens).
    if !text.to_lowercase().contains(q_lower) {
        return None;
    }
    // Compara letra a letra em minúsculas: `to_lowercase` do texto inteiro pode mudar o
    // tamanho em bytes (İ, ẞ) e desalinhar a posição achada.
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let q: Vec<char> = q_lower.chars().collect();
    let at = lower
        .windows(q.len())
        .position(|w| w == q.as_slice())
        .unwrap_or(0);
    let start = at.saturating_sub(SNIPPET_LEAD);
    let end = (start + SNIPPET_MAX).min(chars.len());
    let body: String = chars[start..end].iter().collect();
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(&body);
    if end < chars.len() {
        out.push('…');
    }
    Some(out)
}

pub fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

/// Título curto a partir da primeira mensagem.
pub fn title_from(text: &str) -> String {
    let first = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let mut t: String = first.chars().take(60).collect();
    if first.chars().count() > 60 {
        t.push('…');
    }
    if t.is_empty() {
        "Nova sessão".into()
    } else {
        t
    }
}

pub use crate::fmt::{compact_relative_time, relative_time};

/// Diferença do fuso local para o UTC, em segundos (lida uma vez do sistema).
pub fn local_offset_s() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        #[cfg(unix)]
        {
            unsafe {
                let t = libc::time(std::ptr::null_mut());
                let mut tm: libc::tm = std::mem::zeroed();
                if !libc::localtime_r(&t, &mut tm).is_null() {
                    return tm.tm_gmtoff as i64;
                }
            }
            0
        }
        #[cfg(not(unix))]
        {
            let out = std::process::Command::new("/bin/date")
                .arg("+%z")
                .output()
                .ok();
            out.and_then(|o| parse_offset(String::from_utf8_lossy(&o.stdout).trim()))
                .unwrap_or(0)
        }
    })
}

/// "-0300" → -10800. None se não estiver no formato ±HHMM.
#[cfg(not(unix))]
fn parse_offset(s: &str) -> Option<i64> {
    let (sign, rest) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    if rest.len() != 4 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (i64, i64) = (rest[..2].parse().ok()?, rest[2..].parse().ok()?);
    Some(sign * (h * 3600 + m * 60))
}

/// Dia local (dias desde 1970) de um instante em ms.
pub fn local_day(ms: u64, offset_s: i64) -> i64 {
    (ms as i64 / 1000 + offset_s).div_euclid(86_400)
}

/// Hora local "14:05".
pub fn clock(ms: u64, offset_s: i64) -> String {
    let s = (ms as i64 / 1000 + offset_s).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// Ano, mês e dia de um dia contado desde 1970 (algoritmo de Howard Hinnant).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Nome do dia para separar a conversa: "Hoje", "Ontem", "12 de nov." (com o ano se for outro).
pub fn day_label(ms: u64, now: u64, offset_s: i64) -> String {
    const MONTHS: [&str; 12] = [
        "jan.", "fev.", "mar.", "abr.", "maio", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
        "dez.",
    ];
    let (day, today) = (local_day(ms, offset_s), local_day(now, offset_s));
    match today - day {
        0 => "Hoje".into(),
        1 => "Ontem".into(),
        _ => {
            let (y, m, d) = civil(day);
            let year = if civil(today).0 == y {
                String::new()
            } else {
                format!(" de {y}")
            };
            format!("{d} de {}{year}", MONTHS[m as usize - 1])
        }
    }
}

/// Pasta de dados do app (macOS: ~/Library/Application Support/Slim Desktop).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SLIM_DESKTOP_HOME") {
        return PathBuf::from(dir);
    }
    let home = crate::util::home_dir().unwrap_or_else(std::env::temp_dir);
    let (base, name, old) = if cfg!(target_os = "macos") {
        (
            home.join("Library/Application Support"),
            "Slim Desktop",
            "Bancada",
        )
    } else if cfg!(windows) {
        (
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or(home),
            "Slim Desktop",
            "Bancada",
        )
    } else {
        (
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".local/share")),
            "slim-desktop",
            "bancada",
        )
    };
    adopt_legacy_dir(base.join(old), base.join(name))
}

/// O app se chamava Bancada. Na primeira abertura com o nome novo, a pasta antiga vira a nova;
/// se não der para mover, o app continua na antiga em vez de abrir vazio.
fn adopt_legacy_dir(old: PathBuf, new: PathBuf) -> PathBuf {
    if new.exists() || !old.is_dir() {
        return new;
    }
    match std::fs::rename(&old, &new) {
        Ok(()) => new,
        Err(e) => {
            eprintln!(
                "não consegui mover {} para {}: {e}",
                old.display(),
                new.display()
            );
            old
        }
    }
}

pub enum LoadOutcome {
    Fresh,
    Loaded,
    /// O arquivo estava ilegível; foi guardado com este nome e o app começou do zero.
    Recovered(PathBuf),
    /// Erro de leitura do SO (ex.: permissão negada); o app não sobrescreve o disco.
    ReadError(String),
}

#[derive(Serialize, Deserialize)]
struct StateFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    projects: Vec<Project>,
    #[serde(default)]
    sessions: Vec<Arc<Session>>,
    #[serde(default)]
    session_ids: Vec<u64>,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    selected_session: Option<u64>,
}

#[derive(Serialize)]
struct StateFileWrite<'a> {
    version: u32,
    next_id: u64,
    projects: &'a [Project],
    sessions: &'a [Arc<Session>],
    session_ids: Vec<u64>,
    settings: &'a Settings,
    selected_session: Option<u64>,
}

fn sessions_dir(state_path: &Path) -> PathBuf {
    state_path.with_file_name("sessions")
}

fn session_file_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn backup_unreadable(path: &Path) -> PathBuf {
    let backup = path.with_extension(format!("json.ilegivel-{}", now_ms()));
    let _ = std::fs::rename(path, &backup);
    backup
}

fn fresh_store() -> Store {
    Store::default()
}

pub fn load(path: &Path) -> (Store, LoadOutcome) {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (fresh_store(), LoadOutcome::Fresh),
        Err(e) => (fresh_store(), LoadOutcome::ReadError(e.to_string())),
        Ok(bytes) => match serde_json::from_slice::<StateFile>(&bytes) {
            Ok(mut f) => {
                let mut protected_shard_ids = HashSet::new();
                let mut sessions = if f.version >= 2
                    || (!f.session_ids.is_empty() && f.sessions.is_empty())
                {
                    let dir = sessions_dir(path);
                    let ids = f.session_ids;
                    enum ShardLoad {
                        Loaded(Arc<Session>),
                        Protected(u64),
                        Missing,
                    }
                    let load_shard = |dir: &Path, id: u64| -> ShardLoad {
                        let s_path = session_file_path(dir, id);
                        let s_bytes = match std::fs::read(&s_path) {
                            Ok(b) => b,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                return ShardLoad::Missing;
                            }
                            Err(_) => {
                                return ShardLoad::Protected(id);
                            }
                        };
                        match serde_json::from_slice::<Session>(&s_bytes) {
                            Ok(sess) => ShardLoad::Loaded(Arc::new(sess)),
                            Err(_) => {
                                backup_unreadable(&s_path);
                                ShardLoad::Missing
                            }
                        }
                    };
                    let outcomes: Vec<ShardLoad> = if ids.len() <= 2 {
                        ids.into_iter().map(|id| load_shard(&dir, id)).collect()
                    } else {
                        let threads = std::thread::available_parallelism()
                            .map(|n| n.get())
                            .unwrap_or(4)
                            .min(ids.len())
                            .clamp(1, 8);
                        let chunk_size = ids.len().div_ceil(threads);
                        let mut slots: Vec<ShardLoad> =
                            std::iter::repeat_with(|| ShardLoad::Missing)
                                .take(ids.len())
                                .collect();
                        std::thread::scope(|scope| {
                            let dir_ref = &dir;
                            for (id_chunk, slot_chunk) in
                                ids.chunks(chunk_size).zip(slots.chunks_mut(chunk_size))
                            {
                                scope.spawn(move || {
                                    for (id, slot) in id_chunk.iter().zip(slot_chunk.iter_mut()) {
                                        *slot = load_shard(dir_ref, *id);
                                    }
                                });
                            }
                        });
                        slots
                    };
                    let mut loaded = Vec::with_capacity(outcomes.len());
                    for item in outcomes {
                        match item {
                            ShardLoad::Loaded(sess) => loaded.push(sess),
                            ShardLoad::Protected(id) => {
                                protected_shard_ids.insert(id);
                            }
                            ShardLoad::Missing => {}
                        }
                    }
                    // Fallback para o caso de existir sessão inline residual na transição v1->v2.
                    if loaded.is_empty() && !f.sessions.is_empty() {
                        std::mem::take(&mut f.sessions)
                    } else {
                        loaded
                    }
                } else {
                    f.sessions
                };
                for s in &mut sessions {
                    if let Some(inner) = Arc::get_mut(s) {
                        inner.rev = 0;
                    }
                }
                let mut s = Store {
                    next_id: f.next_id,
                    projects: f.projects,
                    sessions,
                    settings: f.settings,
                    selected_session: f.selected_session,
                    protected_shard_ids,
                    ..Default::default()
                };
                s.rebuild_indices();
                s.migrate_to_slim();
                s.migrate_removed_models();
                // Garante que ids novos nunca colidam com os antigos.
                let max = s
                    .projects
                    .iter()
                    .map(|p| p.id)
                    .chain(s.sessions.iter().map(|x| x.id))
                    .max()
                    .unwrap_or(0);
                s.next_id = s.next_id.max(max);
                (s, LoadOutcome::Loaded)
            }
            Err(_) => {
                let ts = now_ms();
                let backup = path.with_extension(format!("json.ilegivel-{ts}"));
                let _ = std::fs::rename(path, &backup);
                let sdir = sessions_dir(path);
                if sdir.exists() {
                    let sdir_backup = sdir.with_file_name(format!("sessions.ilegivel-{ts}"));
                    let _ = std::fs::rename(&sdir, &sdir_backup);
                }
                (fresh_store(), LoadOutcome::Recovered(backup))
            }
        },
    }
}

/// Grava de forma sharded e incremental: `state.json` (índice leve + projetos + configurações) e
/// `sessions/<id>.json` apenas para as sessões cujo `rev` mudou desde `saved_revs`.
fn save_sharded(
    path: &Path,
    store: &Store,
    saved_revs: &mut std::collections::HashMap<u64, u64>,
    buf: &mut Vec<u8>,
) -> std::io::Result<()> {
    let mut header_hash = None;
    save_sharded_with_header_hash(path, store, saved_revs, &mut header_hash, buf)
}

fn hash_f32(h: &mut crate::util::Fnv64, v: f32) {
    h.u64(u64::from(v.to_bits()));
}

fn hash_opt_f32(h: &mut crate::util::Fnv64, v: Option<f32>) {
    match v {
        None => h.byte(0),
        Some(x) => {
            h.byte(1);
            hash_f32(h, x);
        }
    }
}

fn hash_opt_u64(h: &mut crate::util::Fnv64, v: Option<u64>) {
    match v {
        None => h.byte(0),
        Some(x) => {
            h.byte(1);
            h.u64(x);
        }
    }
}

fn hash_autonomy(h: &mut crate::util::Fnv64, a: Autonomy) {
    h.byte(match a {
        Autonomy::ReadOnly => 0,
        Autonomy::Edit => 1,
        Autonomy::Full => 2,
        Autonomy::Plan => 3,
        Autonomy::Code => 4,
    });
}

/// Resumo rápido e exaustivo em tempo de compilação de todos os campos gravados no cabeçalho
/// (`state.json`): adicionar qualquer campo novo em `Project`, `Settings` ou `BackdropSettings`
/// sem atualizar esta função gera erro de compilação.
fn hash_header_fast(store: &Store) -> (u64, u64) {
    use std::hash::Hash;
    let mut h = crate::util::Fnv64::new();
    h.u64(store.next_id);
    hash_opt_u64(&mut h, store.selected_session);

    h.u64(store.projects.len() as u64);
    for p in &store.projects {
        let Project {
            id,
            name,
            path,
            agent,
            model,
            provider,
            effort,
            autonomy,
            collapsed,
            created_ms,
        } = p;
        h.u64(*id);
        h.str_fast(name);
        path.hash(&mut h);
        agent.hash(&mut h);
        h.str_fast(model);
        h.str_fast(provider);
        h.str_fast(effort);
        hash_autonomy(&mut h, *autonomy);
        h.byte(u8::from(*collapsed));
        h.u64(*created_ms);
    }

    let Settings {
        theme,
        default_autonomy,
        sort,
        show_workspace,
        workspace_panel_width,
        sidebar_collapsed,
        sidebar_width,
        two_line_rows,
        reduce_motion,
        text_scale,
        notify_done,
        sent_count,
        compact_chat,
        show_thinking,
        anthropic_fast,
        backdrop,
        chrome_devtools_mcp_bootstrapped,
        agent_browser_skill_bootstrapped,
        keep_awake,
        auto_titles,
        collapse_lead_ins,
        auto_lanes,
        subagent_custom_enabled,
        subagent_provider,
        subagent_model,
    } = &store.settings;

    h.byte(match theme {
        ThemePref::System => 0,
        ThemePref::Light => 1,
        ThemePref::Dark => 2,
    });
    hash_autonomy(&mut h, *default_autonomy);

    let BackdropSettings {
        id,
        scope,
        intensity,
        animate,
        speed,
        blur,
    } = backdrop;

    let mut flags = match sort {
        SortOrder::Recent => 0u64,
        SortOrder::Alphabetical => 1,
        SortOrder::Manual => 2,
    };
    flags |= match scope {
        BackdropScope::NewSessionOnly => 0u64,
        BackdropScope::Everywhere => 1,
    } << 10;
    flags |= match blur {
        BackdropBlur::None => 0u64,
        BackdropBlur::Soft => 1,
        BackdropBlur::Strong => 2,
    } << 12;
    for (bit, &val) in [
        (2, show_workspace),
        (3, sidebar_collapsed),
        (4, two_line_rows),
        (5, reduce_motion),
        (6, notify_done),
        (7, compact_chat),
        (8, show_thinking),
        (9, anthropic_fast),
        (11, animate),
        (14, chrome_devtools_mcp_bootstrapped),
        (15, agent_browser_skill_bootstrapped),
        (16, keep_awake),
        (17, auto_titles),
        (18, collapse_lead_ins),
        (19, auto_lanes),
        (20, subagent_custom_enabled),
    ] {
        flags |= u64::from(val) << bit;
    }
    h.u64(flags);
    h.str_fast(subagent_provider);
    h.str_fast(subagent_model);

    hash_opt_f32(&mut h, *workspace_panel_width);
    hash_f32(&mut h, *sidebar_width);
    hash_f32(&mut h, *text_scale);
    h.u64(u64::from(*sent_count));
    h.str_fast(id);
    hash_f32(&mut h, *intensity);
    hash_f32(&mut h, *speed);

    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    h.u64(store.sessions.len() as u64);
    h.u64(store.protected_shard_ids.len() as u64);
    let mut prot_mix = 0u64;
    for &id in &store.protected_shard_ids {
        prot_mix ^= id.wrapping_mul(K).rotate_left((id & 63) as u32);
    }
    h.u64(prot_mix);
    let mut h0 = h.finish_u64();
    let mut h1 = h0 ^ 0x517c_c1b7_2722_0a95;
    let mut r0 = 0xcbf2_9ce4_8422_2325u64 ^ (store.sessions.len() as u64);
    let mut r1 = r0 ^ 0x94d0_49bb_1331_11eb;
    let (pairs, tail) = store.sessions.as_chunks::<2>();
    for [s0, s1] in pairs {
        h0 = (h0 ^ s0.id).wrapping_mul(K);
        h1 = (h1 ^ s1.id).wrapping_mul(K);
        r0 = (r0 ^ s0.id ^ s0.rev.rotate_left(17)).wrapping_mul(K);
        r1 = (r1 ^ s1.id ^ s1.rev.rotate_left(17)).wrapping_mul(K);
    }
    for s in tail {
        h0 = (h0 ^ s.id).wrapping_mul(K);
        r0 = (r0 ^ s.id ^ s.rev.rotate_left(17)).wrapping_mul(K);
    }
    let mut header_raw = h0 ^ h1.rotate_left(23);
    header_raw = (header_raw ^ (header_raw >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let header32 = (header_raw ^ (header_raw >> 32)) & 0xffff_ffff;
    let mut revs_raw = r0 ^ r1.rotate_left(29);
    revs_raw = (revs_raw ^ (revs_raw >> 30)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let revs32 = (revs_raw ^ (revs_raw >> 32)) & 0xffff_ffff;
    (header32, (header32 << 32) | revs32)
}

pub struct PreparedShardedSave {
    dir: PathBuf,
    files: Vec<(PathBuf, Vec<u8>)>,
    prune_ids: Vec<u64>,
    orphan_files: Vec<PathBuf>,
    header: Option<Vec<u8>>,
    packed_hash: u64,
    new_revs: Vec<(u64, u64)>,
}

/// Serializa em memória apenas as sessões alteradas (e o cabeçalho se necessário) para que o
/// chamador possa soltar `Store` (`Arc<Session>`) antes de executar `fsync` em disco.
pub fn prepare_sharded_save(
    path: &Path,
    store: &Store,
    saved_revs: &std::collections::HashMap<u64, u64>,
    last_header_hash: Option<u64>,
    buf: &mut Vec<u8>,
) -> std::io::Result<Option<PreparedShardedSave>> {
    let (header32, packed) = hash_header_fast(store);
    if last_header_hash == Some(packed) && saved_revs.len() == store.sessions.len() {
        return Ok(None);
    }

    let dir = sessions_dir(path);
    let mut active_ids = HashSet::with_capacity(store.sessions.len());
    let mut session_ids = Vec::with_capacity(store.sessions.len());
    let mut files = Vec::new();
    let mut new_revs = Vec::new();
    let check_exists = last_header_hash.is_none();
    for s in &store.sessions {
        active_ids.insert(s.id);
        session_ids.push(s.id);
        let dirty = saved_revs.get(&s.id) != Some(&s.rev)
            || (check_exists && !session_file_path(&dir, s.id).exists());
        if dirty {
            let s_path = session_file_path(&dir, s.id);
            let mut bytes = Vec::with_capacity(4096);
            serde_json::to_writer(&mut bytes, s.as_ref()).map_err(std::io::Error::other)?;
            files.push((s_path, bytes));
            new_revs.push((s.id, s.rev));
        }
    }

    for &id in &store.protected_shard_ids {
        if active_ids.insert(id) {
            session_ids.push(id);
        }
    }
    session_ids.sort_unstable();

    let mut orphan_files = Vec::new();
    if last_header_hash.is_none()
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("json")
                && let Some(id) = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.parse::<u64>().ok())
                && !active_ids.contains(&id)
                && !store.protected_shard_ids.contains(&id)
            {
                orphan_files.push(p);
            }
        }
    }

    let prune_ids: Vec<u64> = saved_revs
        .keys()
        .copied()
        .filter(|id| !active_ids.contains(id) && !store.protected_shard_ids.contains(id))
        .collect();

    let header = if last_header_hash.is_some_and(|h| (h >> 32) == header32) && path.exists() {
        None
    } else {
        buf.clear();
        let header = StateFileWrite {
            version: 2,
            next_id: store.next_id,
            projects: &store.projects,
            sessions: &[],
            session_ids,
            settings: &store.settings,
            selected_session: store.selected_session,
        };
        serde_json::to_writer(&mut *buf, &header).map_err(std::io::Error::other)?;
        Some(buf.clone())
    };

    Ok(Some(PreparedShardedSave {
        dir,
        files,
        prune_ids,
        orphan_files,
        header,
        packed_hash: packed,
        new_revs,
    }))
}

pub fn commit_prepared_sharded_save(
    path: &Path,
    prep: PreparedShardedSave,
    saved_revs: &mut std::collections::HashMap<u64, u64>,
    last_header_hash: &mut Option<u64>,
) -> std::io::Result<()> {
    std::fs::create_dir_all(&prep.dir)?;
    for (s_path, bytes) in prep.files {
        write_atomic_mode(&s_path, &bytes, true)?;
    }
    for (sid, rev) in prep.new_revs {
        saved_revs.insert(sid, rev);
    }
    if let Some(bytes) = prep.header {
        write_atomic_mode(path, &bytes, true)?;
    }
    *last_header_hash = Some(prep.packed_hash);
    for p in prep.orphan_files {
        let _ = std::fs::remove_file(p);
    }
    for id in prep.prune_ids {
        let _ = std::fs::remove_file(session_file_path(&prep.dir, id));
        saved_revs.remove(&id);
    }
    Ok(())
}

/// Igual a [`save_sharded`], mas também evita reescrever `state.json` quando o cabeçalho
/// serializado (projetos, configurações, `session_ids`, `selected_session`, `next_id`) não mudou.
pub(crate) fn save_sharded_with_header_hash(
    path: &Path,
    store: &Store,
    saved_revs: &mut std::collections::HashMap<u64, u64>,
    last_header_hash: &mut Option<u64>,
    buf: &mut Vec<u8>,
) -> std::io::Result<()> {
    if let Some(prep) = prepare_sharded_save(path, store, saved_revs, *last_header_hash, buf)? {
        commit_prepared_sharded_save(path, prep, saved_revs, last_header_hash)?;
    }
    Ok(())
}

/// Grava em arquivo temporário e troca de nome: uma queda no meio não corrompe o arquivo.
pub fn save(path: &Path, store: &Store) -> std::io::Result<()> {
    let mut saved_revs = std::collections::HashMap::new();
    let mut buf = Vec::with_capacity(4096);
    save_sharded(path, store, &mut saved_revs, &mut buf)
}

/// A parte de `save` que mexe no disco (pode rodar fora da tela).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_mode(path, bytes, true)
}

/// Escrita atômica (arquivo temporário + `rename`) sem `fsync`/`F_FULLFSYNC`, para caches ou
/// cursores efêmeros gravados na thread de UI.
pub fn write_atomic_nosync(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_mode(path, bytes, false)
}

#[cfg(not(test))]
fn sync_file_barrier(f: &std::fs::File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: `f` é um descritor de arquivo aberto válido durante esta chamada.
        let rc = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_BARRIERFSYNC) };
        if rc == 0 {
            return Ok(());
        }
    }
    f.sync_data()
}

fn write_atomic_mode(path: &Path, bytes: &[u8], sync_disk: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = std::path::PathBuf::from(tmp);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        #[cfg(not(test))]
        if sync_disk {
            sync_file_barrier(&f)?;
        }
        #[cfg(test)]
        let _ = sync_disk;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TestDir;

    #[test]
    fn save_and_load_round_trip_and_recover_from_garbage() {
        let d = TestDir::new("store");
        let f = d.join("state.json");
        let mut s = Store::default();
        let p = s.add_project("A", "/a".into(), AgentKind::Slim, Autonomy::ReadOnly);
        s.add_session(p);
        save(&f, &s).unwrap();
        let (l, out) = load(&f);
        assert!(matches!(out, LoadOutcome::Loaded));
        assert_eq!(l.projects[0].agent, AgentKind::Slim);
        assert!(l.next_id >= 3);
        std::fs::write(&f, b"{quebrado").unwrap();
        let (l, out) = load(&f);
        assert!(l.projects.is_empty());
        let LoadOutcome::Recovered(b) = out else {
            panic!("esperava recuperação")
        };
        assert!(b.exists());
    }
}
