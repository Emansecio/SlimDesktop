//! Registro dos agentes de um swarm, reconstruído aplicando o quadro em ordem. Não há arquivo
//! próprio: o quadro é a fonte, e quem precisa do registro (o app e cada servidor MCP) o mantém
//! em memória, lendo só o que foi acrescentado.

use super::board::{Entry, Kind};
use super::mentions::{self, COORDINATOR, Via};

/// Quem assina as linhas do próprio app (registro, respostas, avisos).
pub const APP: &str = "app";
use crate::agent::AgentKind;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Cópias num grupo (`n` em `team add`).
pub const GROUP_MAX: usize = 16;
/// Máximo de canais de um swarm (arquivados inclusive).
pub const CHANNEL_MAX: usize = 16;
/// Salto máximo aceito entre uma linha e a seguinte. O quadro não pula números (só linhas
/// cortadas somem); um número absurdo é lixo e não pode travar o registro.
const MAX_GAP: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Coordinator,
    #[default]
    Worker,
    Verifier,
    Monitor,
    Narrator,
}

impl Role {
    /// Acorda para qualquer post, não só quando é mencionado. O monitor não: ele dorme até ser
    /// mencionado ou até o motor chamá-lo porque todos ficaram quietos (`Engine::idle_tick`).
    pub fn hears_everything(self) -> bool {
        matches!(self, Role::Narrator)
    }

    /// Apenas coordenador e workers podem invocar a ferramenta `team`.
    pub fn can_use_team(self) -> bool {
        matches!(self, Role::Coordinator | Role::Worker)
    }

    /// Como o papel aparece nos textos lidos pelos modelos.
    pub fn word(self) -> &'static str {
        match self {
            Role::Coordinator => "coordinator",
            Role::Worker => "worker",
            Role::Verifier => "verifier",
            Role::Monitor => "monitor",
            Role::Narrator => "narrator",
        }
    }

    pub fn parse(s: &str) -> Result<Role, String> {
        match s {
            "" | "worker" => Ok(Role::Worker),
            "verifier" => Ok(Role::Verifier),
            "monitor" => Ok(Role::Monitor),
            "narrator" => Ok(Role::Narrator),
            "coordinator" => Ok(Role::Coordinator),
            other => Err(format!(
                "unknown role {other:?}; use worker, verifier, monitor or narrator"
            )),
        }
    }
}

/// Onde o agente trabalha: a pasta do coordenador, uma cópia própria (worktree) ou um clone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Workspace {
    #[default]
    Same,
    Copy,
    Clone,
}

impl Workspace {
    pub fn parse(s: &str) -> Result<Workspace, String> {
        match s {
            "" | "same" => Ok(Workspace::Same),
            "copy" => Ok(Workspace::Copy),
            "clone" => Ok(Workspace::Clone),
            other => Err(format!(
                "unknown workspace {other:?}; use same, copy or clone"
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemberSpec {
    pub name: String,
    #[serde(default, deserialize_with = "lenient")]
    pub role: Role,
    /// Uma linha sobre o papel, mostrada no painel ("Auditoria de injeção e dados sensíveis").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role_line: String,
    /// Sessão do app que é este agente (0 enquanto não existe).
    #[serde(default)]
    pub session_id: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub agent: AgentKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// Quem criou (o coordenador ou o agente de quem este é ajudante).
    #[serde(default)]
    pub created_by: String,
    #[serde(default, deserialize_with = "lenient")]
    pub workspace: Workspace,
    #[serde(default)]
    pub readonly: bool,
    /// Trabalha na pasta deste outro agente (um verificador conferindo a cópia de quem escreveu).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub with: String,
    /// Canais além do principal; o primeiro é a casa do agente (fase 5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<String>,
}

/// Valor desconhecido (papel, agente ou pasta gravados por uma versão mais nova) vira o padrão em
/// vez de descartar a linha inteira (e com ela a entrada do agente no registro).
fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

/// Mudanças no registro, gravadas no quadro como linhas `control` (só o app as escreve).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Control {
    Add {
        member: MemberSpec,
    },
    /// Permanente: o nome fica reservado e o agente perde o acesso às ferramentas.
    Remove {
        name: String,
    },
    Model {
        name: String,
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<AgentKind>,
    },
    Title {
        title: String,
    },
    /// Sem cota: o agente para até ser mencionado, ter o modelo trocado ou receber mensagem sua.
    Pause {
        name: String,
    },
    Resume {
        name: String,
    },
    /// Integração do trabalho de um agente (pasta própria) ao checkout da pessoa.
    Land {
        name: String,
        #[serde(default, deserialize_with = "lenient")]
        state: LandState,
        /// O que há para integrar, o commit integrado ou o motivo da falha.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
        /// No pedido: o commit da cópia que a pessoa vai confirmar (só ele entra).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        head: String,
    },
    /// Um canal criado ou arquivado. Canal é um recorte do quadro: só quem está inscrito lê o
    /// que é postado nele (o coordenador e o narrador leem tudo).
    Channel {
        name: String,
        #[serde(default, deserialize_with = "lenient")]
        state: ChannelState,
        /// Quem criou.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        by: String,
    },
    /// Um agente entra num canal (`on`) ou sai dele.
    Subscribe {
        name: String,
        channel: String,
        on: bool,
    },
    /// O coordenador deu o trabalho como pronto (`team done`).
    Done,
    /// Mudança de uma versão mais nova do app: ignorada, sem perder a linha.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ChannelState {
    Created,
    /// Ninguém mais posta nele; o que foi dito continua legível.
    Archived,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub name: String,
    pub archived: bool,
    pub created_by: String,
}

/// Em que pé está a integração do trabalho de um agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LandState {
    /// Pedida; espera a confirmação da pessoa.
    Asked,
    Done,
    Refused,
    Failed,
    /// Estado de uma versão mais nova do app (ou linha sem estado): não muda nada. Nunca vira um
    /// pedido esperando o sim da pessoa.
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub spec: MemberSpec,
    /// Linha do quadro em que entrou.
    pub added_n: u64,
    /// Post com a atribuição dele.
    pub brief_n: Option<u64>,
    pub last_post_n: u64,
    pub posts: u32,
    pub removed: bool,
    pub paused: bool,
    /// Última integração pedida para o trabalho dele e o que ela diz.
    pub land: Option<(LandState, String)>,
    /// Commit da cópia no último pedido de integração: o que a pessoa confirma.
    pub land_head: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roster {
    pub title: String,
    /// Na ordem em que entraram; os removidos continuam (o nome fica reservado).
    pub members: Vec<Member>,
    /// Na ordem em que foram criados; os arquivados continuam.
    pub channels: Vec<Channel>,
    /// Linha do último `team done` do coordenador (0: nunca).
    pub done_n: u64,
    /// Última linha aplicada.
    pub head: u64,
}

/// O que um agente quer fazer com outro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Remove,
    Model,
    /// Pedir a integração do trabalho (o próprio agente também pode).
    Land,
    /// Nascer com o histórico de outro (o próprio agente também pode ser copiado por si mesmo).
    Fork,
    /// Pôr um agente novo para trabalhar na pasta de outro (na própria também).
    Join,
    /// Inscrever ou tirar de um canal (o próprio agente também pode).
    Subscribe,
    /// Redirecionar um membro durante o turno em andamento (`team steer`).
    Steer,
}

impl Act {
    fn verb(self) -> &'static str {
        match self {
            Act::Remove => "remove",
            Act::Model => "change the model of",
            Act::Land => "integrate the work of",
            Act::Fork => "fork",
            Act::Join => "put a member in the folder of",
            Act::Subscribe => "change the channels of",
            Act::Steer => "steer",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RosterError {
    NotMember(String),
    YouWereRemoved,
    NoSuchMember(String),
    Removed(String),
    NotYours {
        act: Act,
        target: String,
        creator: String,
    },
    Coordinator,
    NameTaken(String),
    BadName(String, mentions::NameError),
    GroupSize,
    Full(usize),
    SecondCoordinator,
    GroupName(String),
}

// Mensagens em inglês: são lidas pelo modelo nas respostas das ferramentas.
impl fmt::Display for RosterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RosterError::NotMember(n) => write!(f, "@{n} is not a member of this swarm"),
            RosterError::YouWereRemoved => write!(
                f,
                "you were removed from this swarm and can no longer use its tools"
            ),
            RosterError::NoSuchMember(n) => {
                write!(f, "there is no member named @{n}; check team status")
            }
            RosterError::Removed(n) => write!(
                f,
                "@{n} was removed and cannot come back; add a new member instead"
            ),
            RosterError::NotYours {
                act,
                target,
                creator,
            } => {
                write!(
                    f,
                    "you may only {} members you added, and @{target} was added by @{creator}; ask @{creator} on the board",
                    act.verb()
                )
            }
            RosterError::Coordinator => write!(f, "the coordinator cannot be removed"),
            RosterError::NameTaken(n) => write!(
                f,
                "the swarm already has (or had) a member named @{n}; pick another name"
            ),
            RosterError::BadName(n, e) => write!(f, "invalid name {n:?}: {e}"),
            RosterError::GroupSize => write!(f, "a group has from 1 to {GROUP_MAX} copies"),
            RosterError::Full(max) => write!(
                f,
                "the swarm already has {max} active members, the limit; remove one first"
            ),
            RosterError::SecondCoordinator => write!(
                f,
                "a swarm has one coordinator; use role worker, verifier, monitor or narrator"
            ),
            RosterError::GroupName(n) => write!(
                f,
                "@{n} already names a group (@{n}-1, @{n}-2…); pick another name"
            ),
        }
    }
}

impl Roster {
    #[cfg(test)]
    pub fn rebuild<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Roster {
        let mut r = Roster::default();
        for e in entries {
            r.apply(e);
        }
        r
    }

    /// Aplica uma linha do quadro. Linhas já aplicadas (número menor ou igual) são ignoradas,
    /// então reaplicar um trecho não muda nada.
    pub fn apply(&mut self, e: &Entry) {
        if e.n <= self.head || e.n > self.head.saturating_add(MAX_GAP) {
            return;
        }
        self.head = e.n;
        match e.kind {
            // Só o app muda o registro (ele confere permissões e limites antes).
            Kind::Control if e.from == APP => {
                if let Some(c) = &e.control {
                    self.apply_control(e.n, c);
                }
            }
            Kind::Post | Kind::Note => {
                if let Some(m) = self.get_mut(&e.from) {
                    m.last_post_n = e.n;
                    m.posts += 1;
                }
                if let Some(m) = e.brief_for.as_deref().and_then(|b| self.get_mut(b)) {
                    m.brief_n = Some(e.n);
                }
                // Ser chamado pelo nome (ou pelo grupo) tira da pausa por cota; `@all` não.
                for to in e
                    .mentions
                    .iter()
                    .filter(|m| matches!(m.via, Via::Name | Via::Group))
                {
                    if let Some(m) = self.get_mut(&to.to) {
                        m.paused = false;
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_control(&mut self, n: u64, c: &Control) {
        match c {
            Control::Add { member } => {
                // Nome repetido no quadro (dois pedidos ao mesmo tempo): vale o primeiro. Só o
                // coordenador tem nome reservado.
                let valid = if member.role == Role::Coordinator {
                    member.name == COORDINATOR
                } else {
                    mentions::check_name(&member.name).is_ok()
                };
                if valid && !self.is_taken(&member.name) {
                    // Um swarm não cruza provedores: todo agente roda no programa do coordenador,
                    // diga o que disser a linha.
                    let mut member = member.clone();
                    if let Some(c) = self.get(COORDINATOR) {
                        member.agent = c.spec.agent;
                    }
                    // Só canais que existem e estão abertos, sem repetir.
                    let mut chans = Vec::new();
                    for ch in member.channels.drain(..) {
                        if self.open_channel(&ch) && !chans.contains(&ch) {
                            chans.push(ch);
                        }
                    }
                    member.channels = chans;
                    self.members.push(Member {
                        spec: member,
                        added_n: n,
                        brief_n: None,
                        last_post_n: 0,
                        posts: 0,
                        removed: false,
                        paused: false,
                        land: None,
                        land_head: String::new(),
                    });
                }
            }
            Control::Remove { name } => {
                if let Some(m) = self
                    .get_mut(name)
                    .filter(|m| m.spec.role != Role::Coordinator)
                {
                    m.removed = true;
                    m.paused = false;
                }
            }
            Control::Model { name, model, agent } => {
                if let Some(m) = self.get_mut(name) {
                    m.spec.model = model.clone();
                    // `agent` (de um plano antigo de swarm misto) é lido e ignorado: trocar o
                    // modelo nunca troca o provedor.
                    let _ = agent;
                    // Trocar o modelo é uma das saídas da pausa por cota.
                    m.paused = false;
                }
            }
            Control::Title { title } => self.title = title.clone(),
            Control::Pause { name } => {
                if let Some(m) = self.get_mut(name).filter(|m| !m.removed) {
                    m.paused = true;
                }
            }
            Control::Resume { name } => {
                if let Some(m) = self.get_mut(name) {
                    m.paused = false;
                }
            }
            Control::Land {
                name,
                state,
                detail,
                head,
            } => {
                // Só quem tem pasta própria tem o que integrar.
                if let Some(m) = self
                    .get_mut(name)
                    .filter(|m| *state != LandState::Unknown && m.spec.workspace != Workspace::Same)
                {
                    m.land = Some((*state, detail.clone()));
                    m.land_head = head.clone();
                }
            }
            Control::Channel { name, state, by } => match state {
                ChannelState::Created => {
                    if mentions::check_name(name).is_ok()
                        && self.channel(name).is_none()
                        && self.channels.len() < CHANNEL_MAX
                    {
                        self.channels.push(Channel {
                            name: name.clone(),
                            archived: false,
                            created_by: by.clone(),
                        });
                    }
                }
                ChannelState::Archived => {
                    if let Some(c) = self.channels.iter_mut().find(|c| c.name == *name) {
                        c.archived = true;
                    }
                }
                ChannelState::Unknown => {}
            },
            Control::Subscribe { name, channel, on } => {
                let open = self.open_channel(channel);
                if let Some(m) = self.get_mut(name) {
                    let inside = m.spec.channels.contains(channel);
                    if *on && open && !inside && !m.removed {
                        m.spec.channels.push(channel.clone());
                    } else if !*on && inside {
                        m.spec.channels.retain(|c| c != channel);
                    }
                }
            }
            Control::Done => self.done_n = n,
            Control::Unknown => {}
        }
    }

    pub fn channel(&self, name: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.name == name)
    }

    /// O canal existe e aceita posts.
    pub fn open_channel(&self, name: &str) -> bool {
        self.channel(name).is_some_and(|c| !c.archived)
    }

    /// A casa do agente: o primeiro canal dele que ainda está aberto. É onde cai o brief e onde
    /// ele posta quando não diz o canal.
    pub fn home(&self, name: &str) -> Option<&str> {
        self.get(name)?
            .spec
            .channels
            .iter()
            .map(String::as_str)
            .find(|c| self.open_channel(c))
    }

    /// `me` lê esta linha? Fora de canal, todos leem. Num canal: quem está inscrito, quem
    /// postou, quem foi chamado nela, o dono do brief, o coordenador, o narrador e o monitor.
    /// É organização, não segredo: qualquer agente pode se inscrever num canal aberto.
    pub fn sees(&self, me: &str, e: &Entry) -> bool {
        let Some(c) = e.channel.as_deref() else {
            return true;
        };
        if me == COORDINATOR
            || e.from == me
            || e.brief_for.as_deref() == Some(me)
            || e.mentions.iter().any(|m| m.to == me)
        {
            return true;
        }
        // O monitor também: ele é chamado para dizer o que está parado, esteja onde estiver.
        self.get(me).is_some_and(|m| {
            m.spec.role.hears_everything()
                || m.spec.role == Role::Monitor
                || m.spec.channels.iter().any(|x| x == c)
        })
    }

    pub fn get(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.spec.name == name)
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.spec.name == name)
    }

    pub fn active(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|m| !m.removed)
    }

    /// O nome já foi usado, inclusive por quem foi removido.
    pub fn is_taken(&self, name: &str) -> bool {
        self.members.iter().any(|m| m.spec.name == name)
    }

    /// `base` se estiver livre; senão `base-2`, `base-3`… (substituto de quem foi removido). Uma
    /// cópia de grupo (`fix-2`) ganha o próximo número do grupo (`fix-3`), para continuar nele.
    pub fn fresh_name(&self, base: &str) -> String {
        if !self.is_taken(base) {
            return base.to_string();
        }
        let (raw_stem, start) = match mentions::split_group(base) {
            Some((stem, k)) => (stem, k.checked_add(1).unwrap_or(2)),
            None => (base, 2),
        };
        for delta in 0..10_000u64 {
            let Some(i) = start.checked_add(delta) else {
                break;
            };
            let suffix = format!("-{i}");
            let max_stem = mentions::NAME_MAX.saturating_sub(suffix.len());
            if max_stem == 0 {
                break;
            }
            let stem = raw_stem[..raw_stem.len().min(max_stem)].trim_end_matches('-');
            if stem.is_empty() {
                break;
            }
            let candidate = format!("{stem}{suffix}");
            if candidate.len() <= mentions::NAME_MAX
                && mentions::check_name(&candidate).is_ok()
                && !self.is_taken(&candidate)
            {
                return candidate;
            }
        }
        raw_stem[..raw_stem.len().min(mentions::NAME_MAX)]
            .trim_end_matches('-')
            .to_string()
    }

    /// Nomes de um grupo de `k` cópias: `base-1` … `base-k`, todos livres.
    pub fn group_names(&self, base: &str, k: usize) -> Result<Vec<String>, RosterError> {
        if k == 0 || k > GROUP_MAX {
            return Err(RosterError::GroupSize);
        }
        let names: Vec<String> = (1..=k).map(|i| format!("{base}-{i}")).collect();
        for n in &names {
            mentions::check_name(n).map_err(|e| RosterError::BadName(n.clone(), e))?;
            if self.is_taken(n) {
                return Err(RosterError::NameTaken(n.clone()));
            }
        }
        Ok(names)
    }

    /// Confere se `actor` pode criar agentes com estes nomes e este papel num swarm de até
    /// `max` agentes ativos.
    pub fn check_add(
        &self,
        actor: &str,
        names: &[String],
        role: Role,
        max: usize,
    ) -> Result<(), RosterError> {
        self.check_actor(actor)?;
        if role == Role::Coordinator {
            return Err(RosterError::SecondCoordinator);
        }
        for (i, n) in names.iter().enumerate() {
            mentions::check_name(n).map_err(|e| RosterError::BadName(n.clone(), e))?;
            if self.is_taken(n) || names[..i].contains(n) {
                return Err(RosterError::NameTaken(n.clone()));
            }
            // `fix` com `fix-1` (ou vice-versa) colidiria na resolução de grupo `@fix`.
            if self
                .members
                .iter()
                .any(|m| mentions::in_group(&m.spec.name, n) || mentions::in_group(n, &m.spec.name))
                || names[..i]
                    .iter()
                    .any(|prev| mentions::in_group(prev, n) || mentions::in_group(n, prev))
            {
                return Err(RosterError::GroupName(n.clone()));
            }
        }
        if self.active().count() + names.len() > max {
            return Err(RosterError::Full(max));
        }
        Ok(())
    }

    /// Quem pode remover ou trocar o modelo de quem: o coordenador, qualquer um; um agente, só
    /// os ajudantes que ele criou (e o próprio modelo). Ninguém remove o coordenador.
    pub fn check(&self, actor: &str, act: Act, target: &str) -> Result<(), RosterError> {
        self.check_actor(actor)?;
        let t = self
            .get(target)
            .ok_or_else(|| RosterError::NoSuchMember(target.to_string()))?;
        if t.removed {
            return Err(RosterError::Removed(target.to_string()));
        }
        if matches!(act, Act::Remove | Act::Steer) && t.spec.role == Role::Coordinator {
            return Err(RosterError::Coordinator);
        }
        let own = matches!(
            act,
            Act::Model | Act::Land | Act::Fork | Act::Join | Act::Subscribe
        ) && actor == target;
        if actor == COORDINATOR || own || t.spec.created_by == actor {
            return Ok(());
        }
        Err(RosterError::NotYours {
            act,
            target: target.to_string(),
            creator: t.spec.created_by.clone(),
        })
    }

    fn check_actor(&self, actor: &str) -> Result<(), RosterError> {
        match self.get(actor) {
            None => Err(RosterError::NotMember(actor.to_string())),
            Some(m) if m.removed => Err(RosterError::YouWereRemoved),
            Some(_) => Ok(()),
        }
    }
}
