//! Nomes de agentes e menções nos posts (`@nome`, `@grupo`, `@all`, `@#canal`).
//!
//! As menções são resolvidas uma vez, na hora do post, contra o registro daquele momento, e
//! gravadas no quadro já expandidas (um destinatário por agente). Assim, um `@all` antigo não
//! chama quem entrou depois, e o grafo sabe por onde cada menção veio.

use super::roster::Roster;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Nome do coordenador (dado pelo app; nenhum agente pode escolher).
pub const COORDINATOR: &str = "coordinator";
/// Nomes que nenhum agente pode ter. `app` assina os avisos do próprio Slim Desktop.
pub const RESERVED: [&str; 6] = ["all", "app", "coordinator", "here", "main", "you"];
/// Tamanho máximo de um nome ou canal.
pub const NAME_MAX: usize = 24;

#[derive(Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    BadStart,
    BadChar(char),
    Reserved,
}

// Mensagens em inglês: são lidas pelo modelo nas respostas das ferramentas.
impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NameError::Empty => write!(f, "the name is empty"),
            NameError::TooLong => write!(f, "the name is longer than {NAME_MAX} characters"),
            NameError::BadStart => write!(f, "the name must start with a lowercase letter"),
            NameError::BadChar(c) => write!(
                f,
                "the name may only use lowercase letters, digits and '-', not {c:?}"
            ),
            NameError::Reserved => write!(f, "that name is reserved; pick another"),
        }
    }
}

/// Remove espaços e o `#` inicial de um nome de canal.
pub fn clean_channel(raw: &str) -> &str {
    raw.trim().trim_start_matches('#')
}

/// Nome de agente ou de canal: `^[a-z][a-z0-9-]{0,23}$`, sem `-` no fim.
pub fn check_name(name: &str) -> Result<(), NameError> {
    let mut chars = name.chars();
    match chars.next() {
        None => return Err(NameError::Empty),
        Some(c) if !c.is_ascii_lowercase() => return Err(NameError::BadStart),
        _ => {}
    }
    if name.len() > NAME_MAX {
        return Err(NameError::TooLong);
    }
    if let Some(c) = chars.find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')) {
        return Err(NameError::BadChar(c));
    }
    if name.ends_with('-') {
        return Err(NameError::BadChar('-'));
    }
    if RESERVED.contains(&name) {
        return Err(NameError::Reserved);
    }
    Ok(())
}

/// Por onde a menção chegou ao agente (o grafo desenha `@all` tracejado).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// `@nome`.
    Name,
    /// `@grupo` (todos os `grupo-1` … `grupo-k`).
    Group,
    /// `@#canal`.
    Channel,
    /// `@all`.
    All,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mention {
    pub to: String,
    pub via: Via,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Token {
    Member(String),
    Channel(String),
}

/// `@` que começa uma palavra: no início ou depois de algo que não faz parte de nome, e-mail,
/// caminho ou URL (`a@b.com` e `x.com/@fulano` não são menções).
fn starts_word(prev: Option<char>) -> bool {
    prev.is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@' | '#')))
}

/// As menções escritas no texto, em minúsculas e na ordem em que aparecem.
pub fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut prev = None;
    for (i, c) in text.char_indices() {
        if c == '@' && starts_word(prev) {
            let rest = &text[i + 1..];
            let (channel, body) = match rest.strip_prefix('#') {
                Some(b) => (true, b),
                None => (false, rest),
            };
            let len = body
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'))
                .unwrap_or(body.len());
            let word = body[..len].trim_end_matches('-');
            // "@joão" ou "@fix_bug" não são "@jo" nem "@fix": a palavra continua além do nome.
            let cut = body[len..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
            if !cut && word.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
                let word = word.to_ascii_lowercase();
                out.push(if channel {
                    Token::Channel(word)
                } else {
                    Token::Member(word)
                });
            }
        }
        prev = Some(c);
    }
    out
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub mentions: Vec<Mention>,
    /// Menções que não acharam ninguém (para a ferramenta avisar quem postou).
    pub unknown: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MentionError {
    /// `@#main`: todo mundo já está no principal; mencioná-lo seria um `@all` disfarçado.
    Main,
}

impl fmt::Display for MentionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MentionError::Main => {
                write!(f, "@#main cannot be mentioned; use @all to call everyone")
            }
        }
    }
}

/// `nome` é `base-<algarismos>` (uma cópia do grupo `base`).
pub fn in_group(name: &str, base: &str) -> bool {
    split_group(name).is_some_and(|(stem, _)| stem == base)
}

/// `fix-12` → `("fix", 12)`; nomes sem número no fim → `None`.
pub fn split_group(name: &str) -> Option<(&str, u64)> {
    let (stem, digits) = name.rsplit_once('-')?;
    if stem.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((stem, digits.parse().ok()?))
}

/// Resolve as menções de um post contra o registro: quem foi removido e o próprio autor ficam de
/// fora; um agente chamado de vários jeitos fica com o mais direto (nome, grupo, canal, all).
pub fn resolve(text: &str, author: &str, roster: &Roster) -> Result<Resolved, MentionError> {
    let mut out = Resolved::default();
    let add = |to: &str, via: Via, out: &mut Resolved| {
        if to == author {
            return;
        }
        match out.mentions.iter_mut().find(|m| m.to == to) {
            Some(m) => m.via = m.via.min(via),
            None => out.mentions.push(Mention {
                to: to.to_string(),
                via,
            }),
        }
    };
    for token in tokens(text) {
        match token {
            Token::Member(w) if w == "all" => {
                for m in roster.active() {
                    add(&m.spec.name, Via::All, &mut out);
                }
            }
            Token::Member(w) => {
                // O nome exato e as cópias do grupo com essa base (o substituto de `backend`,
                // `backend-2`, atende pelo nome antigo).
                let exact = roster.active().any(|m| m.spec.name == w);
                if exact {
                    add(&w, Via::Name, &mut out);
                }
                let group: Vec<String> = roster
                    .active()
                    .filter(|m| in_group(&m.spec.name, &w))
                    .map(|m| m.spec.name.clone())
                    .collect();
                if !exact && group.is_empty() && !out.unknown.contains(&w) {
                    out.unknown.push(w);
                }
                for name in group {
                    add(&name, Via::Group, &mut out);
                }
            }
            Token::Channel(c) if c == "main" => return Err(MentionError::Main),
            Token::Channel(c) => {
                let inside: Vec<String> = roster
                    .active()
                    .filter(|m| m.spec.channels.contains(&c))
                    .map(|m| m.spec.name.clone())
                    .collect();
                if inside.is_empty() {
                    let tag = format!("#{c}");
                    if !out.unknown.contains(&tag) {
                        out.unknown.push(tag);
                    }
                }
                for name in inside {
                    add(&name, Via::Channel, &mut out);
                }
            }
        }
    }
    Ok(out)
}

/// Formata uma lista de membros como "@a, @b and @c".
pub(super) fn format_members<'a>(list: impl Iterator<Item = &'a str>) -> String {
    let v: Vec<String> = list.map(|n| format!("@{n}")).collect();
    match v.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Rodapé padrão de posição no quadro devolvido às ferramentas de swarm.
pub(super) fn board_footer(head: u64, cursor: u64) -> String {
    format!("Board head is #{head}; you have read up to #{cursor}.")
}
