//! As ferramentas que cada agente usa pelo servidor MCP (`slim-desktop --swarm-mcp <pasta>
//! <agente>`): `board_post`, `board_read` e `team`. Este processo só lê e escreve arquivos; o que
//! precisa do app (criar agente, trocar modelo, estado de cada um) vira um pedido no quadro, que o
//! motor do app responde (`engine.rs`).
//!
//! Textos em inglês: são lidos pelo modelo.

use super::board::{Board, Entry, Kind, POST_MAX, RateLimit};
use super::cursors;
use super::engine::int_arg;
use super::inprocess::SharedBoardCache;
use super::mcp::ToolHost;
use super::mentions::{self, COORDINATOR, Via};
use super::roster::{
    APP, Act, ChannelState, Control, LandState, Role, Roster, RosterError, Workspace,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Quanto esperar a resposta do app a um pedido.
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(not(test))]
const REQUEST_POLL: Duration = Duration::from_millis(100);
#[cfg(test)]
const REQUEST_POLL: Duration = Duration::from_millis(1);
const TEAM_ACTIONS: &str = "add, bootstrap, remove, land, steer, model, models, status, title, done, channels, channel_create, channel_archive, subscribe or unsubscribe";
/// Posts por leitura: padrão e máximo.
const READ_DEFAULT: usize = 20;
const READ_MAX: usize = 100;

/// O lado de um agente: o quadro em memória, lido só no que foi acrescentado e compartilhado
/// entre todos os membros do mesmo swarm no processo.
pub struct MemberTools {
    dir: PathBuf,
    me: String,
    board: Board,
    shared: Arc<Mutex<SharedBoardCache>>,
    seen_restarts: u64,
    rate: RateLimit,
    team_rate: RateLimit,
    cursor: u64,
    restart_epoch: u64,
    requests: u32,
    timeout: Duration,
}

impl MemberTools {
    pub fn open(dir: PathBuf, me: &str) -> MemberTools {
        let board = Board::at(&dir);
        let cursor = cursors::load(&dir, me);
        let restart_epoch = super::inprocess::swarm_epoch(&dir);
        let shared = super::inprocess::shared_board(&dir);
        let seen_restarts = crate::util::lock_unpoisoned(&shared).restarts;
        MemberTools {
            board,
            shared,
            seen_restarts,
            cursor,
            restart_epoch,
            me: me.to_string(),
            dir,
            rate: RateLimit::default(),
            team_rate: RateLimit::default(),
            requests: 0,
            timeout: REQUEST_TIMEOUT,
        }
    }

    #[cfg(test)]
    pub fn with_timeout(mut self, t: Duration) -> MemberTools {
        self.timeout = t;
        self
    }

    fn sync_local_cursor(&mut self, cache_restarts: u64, head: u64, board_matched: bool) {
        if cache_restarts != self.seen_restarts {
            self.seen_restarts = cache_restarts;
            self.cursor = 0;
            if !board_matched {
                super::inprocess::clear_member_cursor(&self.dir, &self.me);
                let _ = cursors::save(&self.dir, &self.me, 0);
            }
        }
        self.restart_epoch = super::inprocess::swarm_epoch(&self.dir);
        self.cursor = self.cursor.max(cursors::effective(&self.dir, &self.me));
        if self.cursor > head {
            self.cursor = 0;
            super::inprocess::clear_member_cursor(&self.dir, &self.me);
            let _ = cursors::save(&self.dir, &self.me, 0);
        }
    }

    /// Lê novas linhas do quadro fora do `Mutex<SharedBoardCache>`, adquirindo a trava apenas para
    /// mesclar em RAM e sincronizar o cursor local.
    fn refresh_shared(&mut self) -> Result<(), String> {
        merge_shared_from_disk(&self.board, &self.shared)?;
        let (restarts, head, matched) = {
            let cache = crate::util::lock_unpoisoned(&self.shared);
            let matched = cache.restarts == self.seen_restarts
                || super::inprocess::matches_swarm_board(
                    &self.dir,
                    self.restart_epoch,
                    &cache.entries,
                );
            (cache.restarts, cache.roster.head, matched)
        };
        self.sync_local_cursor(restarts, head, matched);
        Ok(())
    }

    fn check_me(&self, roster: &Roster) -> Result<(), String> {
        match roster.get(&self.me) {
            None => Err(format!("@{} is not a member of this swarm", self.me)),
            Some(m) if m.removed => Err(
                "you were removed from this swarm and can no longer use its tools; end your turn"
                    .into(),
            ),
            Some(_) => Ok(()),
        }
    }

    fn footer(&self, roster: &Roster) -> String {
        mentions::board_footer(roster.head, self.cursor)
    }

    fn set_cursor(&mut self, n: u64) {
        if n > self.cursor {
            self.cursor = n;
            // Se falhar, só a posição de leitura se perde (a próxima leitura repete posts).
            cursors::mark_read(&self.dir, &self.me, n);
        }
    }

    fn post(&mut self, args: &Value) -> Result<String, String> {
        let text = args
            .get("text")
            .and_then(Value::as_str)
            .ok_or("board_post needs `text`")?;
        self.refresh_shared()?;
        let (channel, resolved, narrator) = {
            let shared = Arc::clone(&self.shared);
            let cache = crate::util::lock_unpoisoned(&shared);
            self.check_me(&cache.roster)?;
            // Sem `channel`, o post vai para a casa do agente (se ele tem uma); `main` é o quadro aberto.
            let channel = match args
                .get("channel")
                .and_then(Value::as_str)
                .map(mentions::clean_channel)
                .filter(|c| !c.is_empty())
            {
                // O coordenador fala com todos: sem `channel`, o post dele é sempre do quadro aberto.
                None if self.me == COORDINATOR => None,
                None => cache.roster.home(&self.me).map(str::to_string),
                Some("main") => None,
                Some(c) => {
                    match cache.roster.channel(c) {
                        None => {
                            return Err(format!(
                                "there is no channel #{c}; list them with team channels, or post without `channel`"
                            ));
                        }
                        Some(ch) if ch.archived => {
                            return Err(format!(
                                "channel #{c} is archived; post without `channel` or pick another one"
                            ));
                        }
                        Some(_) => {}
                    }
                    if self.me != COORDINATOR
                        && !cache
                            .roster
                            .get(&self.me)
                            .is_some_and(|m| m.spec.channels.iter().any(|x| x == c))
                    {
                        return Err(format!(
                            "you are not in channel #{c}; join it with team subscribe, or post without `channel`"
                        ));
                    }
                    Some(c.to_string())
                }
            };
            let mut resolved =
                mentions::resolve(text, &self.me, &cache.roster).map_err(|e| e.to_string())?;
            // O resumo do narrador cita agentes como `@nome` sem chamá-los: ninguém acorda por ele.
            // O monitor só pode mencionar `@coordinator` (evita acordar ou despausar workers).
            let sender_role = cache.roster.get(&self.me).map(|m| m.spec.role);
            let narrator = sender_role == Some(Role::Narrator);
            if narrator {
                resolved.mentions.clear();
                resolved.unknown.clear();
            } else if sender_role == Some(Role::Monitor) {
                resolved
                    .mentions
                    .retain(|m| m.to == COORDINATOR && m.via == Via::Name);
                resolved.unknown.clear();
            }
            // `@all` dentro de um canal chama quem está nele (e o coordenador), não o swarm inteiro.
            if let Some(c) = &channel {
                let roster = &cache.roster;
                resolved.mentions.retain(|m| {
                    m.via != Via::All
                        || m.to == COORDINATOR
                        || roster
                            .get(&m.to)
                            .is_some_and(|x| x.spec.channels.contains(c))
                });
            }
            (channel, resolved, narrator)
        };
        if !self.rate.allow(Instant::now()) {
            return Err("posting too fast; slow down and retry in a few seconds".into());
        }
        let place = channel.as_ref().map_or(String::new(), |c| {
            format!(" in #{c} (only its members read it)")
        });
        let e = self
            .board
            .append(Entry {
                channel,
                ..Entry::post(&self.me, text, resolved.mentions.clone())
            })
            .map_err(|e| e.to_string())?;
        let footer = mentions::board_footer(e.n, self.cursor);
        let calls = if narrator {
            " A narrator's post calls nobody: `@name` in it is only a citation.".to_string()
        } else if resolved.mentions.is_empty() {
            " It calls nobody, so it will only be read when members wake up for something else."
                .to_string()
        } else {
            format!(
                " It calls {}.",
                mentions::format_members(resolved.mentions.iter().map(|m| m.to.as_str()))
            )
        };
        let unknown = if resolved.unknown.is_empty() {
            String::new()
        } else {
            format!(
                " No member matches {}.",
                mentions::format_members(resolved.unknown.iter().map(String::as_str))
            )
        };
        Ok(format!("Posted #{}{place}.{calls}{unknown} {footer}", e.n))
    }

    fn read(&mut self, args: &Value) -> Result<String, String> {
        self.refresh_shared()?;
        let (body, advance_cursor, head) = {
            let shared = Arc::clone(&self.shared);
            let cache = crate::util::lock_unpoisoned(&shared);
            self.check_me(&cache.roster)?;
            let head = cache.roster.head;
            if args.get("roster").and_then(Value::as_bool).unwrap_or(false) {
                return Ok(roster_table(&cache.roster));
            }
            if let Some(only) = args.get("only").and_then(Value::as_array) {
                let wanted: Vec<u64> = only.iter().filter_map(int_arg).take(READ_MAX).collect();
                if wanted.is_empty() {
                    return Err("`only` needs post numbers, like [12]".into());
                }
                let mut out = Vec::with_capacity(wanted.len());
                for &n in &wanted {
                    let found = cache
                        .entries
                        .binary_search_by_key(&n, |e| e.n)
                        .ok()
                        .map(|i| &cache.entries[i])
                        .filter(|e| shown(e));
                    match found {
                        Some(e) if !cache.roster.sees(&self.me, e) => {
                            out.push(format!("#{n}: posted in a channel you are not in."))
                        }
                        Some(e) => out.push(render(e)),
                        None => out.push(format!("#{n}: no such post.")),
                    }
                }
                // Os pedidos logo depois do cursor contam como lidos (sem pular nada que ele não leu).
                let wanted_set: std::collections::HashSet<u64> = wanted.iter().copied().collect();
                let mut to = self.cursor;
                let start_idx = cache.entries.partition_point(|e| e.n <= self.cursor);
                for e in &cache.entries[start_idx..] {
                    if e.n != to + 1
                        || (shown(e)
                            && cache.roster.sees(&self.me, e)
                            && !wanted_set.contains(&e.n))
                    {
                        break;
                    }
                    to = e.n;
                }
                (out.join("\n\n"), (to > self.cursor).then_some(to), head)
            } else {
                let read_opt = |k: &str, err: &str| match args.get(k) {
                    Some(v) if !v.is_null() => int_arg(v).ok_or_else(|| err.to_string()).map(Some),
                    _ => Ok(None),
                };
                let start =
                    read_opt("since", "`since` must be a post number")?.unwrap_or(self.cursor);
                let limit = read_opt("limit", "`limit` must be a number")?
                    .map_or(READ_DEFAULT, |n| (n as usize).clamp(1, READ_MAX));
                // Ler a partir de depois do cursor pularia o que ele não leu: aí o cursor não anda.
                let moves = start <= self.cursor;
                // O que foi postado num canal em que ele não está não aparece (nem segura o cursor).
                let start_idx = cache.entries.partition_point(|e| e.n <= start);
                let visible: Vec<&Entry> = cache.entries[start_idx..]
                    .iter()
                    .filter(|e| shown(e) && cache.roster.sees(&self.me, e))
                    .collect();
                if visible.is_empty() {
                    (
                        format!(
                            "Nothing new after #{start}. End your turn; you will be called when someone mentions you."
                        ),
                        moves.then_some(head),
                        head,
                    )
                } else {
                    let page = &visible[..visible.len().min(limit)];
                    let text: Vec<String> = page.iter().map(|e| render(e)).collect();
                    let more = visible.len() - page.len();
                    let last = page.last().map_or(start, |e| e.n);
                    let tail = if more > 0 {
                        format!("\n\n{more} more after #{last}: call board_read again.")
                    } else {
                        String::new()
                    };
                    let next = moves.then_some(if more == 0 { head } else { last });
                    (format!("{}{tail}", text.join("\n\n")), next, head)
                }
            }
        };
        if let Some(n) = advance_cursor {
            self.set_cursor(n);
        }
        let sep = if body.starts_with("Nothing new after #") {
            " "
        } else {
            "\n\n"
        };
        Ok(format!(
            "{body}{sep}{}",
            mentions::board_footer(head, self.cursor)
        ))
    }

    pub(crate) fn validate_team_call(&mut self, args: &Value) -> Result<(), String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("team needs `action`: {TEAM_ACTIONS}"))?;
        self.refresh_shared()?;
        {
            let shared = Arc::clone(&self.shared);
            let cache = crate::util::lock_unpoisoned(&shared);
            self.check_me(&cache.roster)?;
            let target = args.get("name").and_then(Value::as_str).unwrap_or(&self.me);
            let check = |act, who| {
                cache
                    .roster
                    .check(&self.me, act, who)
                    .map_err(|e| e.to_string())
            };
            match action {
                "status" | "models" | "channels" => {}
                "channel_create" | "channel_archive" => {
                    str_arg(args, "channel")?;
                }
                "subscribe" | "unsubscribe" => {
                    str_arg(args, "channel")?;
                    check(Act::Subscribe, target)?;
                }
                "add" => self
                    .check_add_inner(&cache.roster, args, &[], &[])
                    .map(|_| ())?,
                "bootstrap" => self.check_bootstrap(&cache.roster, args)?,
                "remove" => check(Act::Remove, str_arg(args, "name")?)?,
                "model" => {
                    str_arg(args, "model")?;
                    check(Act::Model, target)?;
                }
                "land" => {
                    if args.get("force").and_then(Value::as_bool).unwrap_or(false)
                        && self.me != COORDINATOR
                    {
                        return Err(
                            "only @coordinator may pass `force: true` to override a verifier failure"
                                .into(),
                        );
                    }
                    check(Act::Land, target)?;
                }
                "steer" => {
                    let target = str_arg(args, "name")?;
                    super::engine::validate_steer_text(str_arg(args, "text")?)?;
                    check(Act::Steer, target)?;
                }
                "done" => {
                    if self.me != COORDINATOR {
                        return Err("only @coordinator marks the work as done; tell @coordinator on the board that your part is finished".into());
                    }
                }
                "title" => {
                    if self.me != COORDINATOR {
                        return Err("only @coordinator names the swarm".into());
                    }
                    str_arg(args, "title")?;
                }
                other => return Err(format!("unknown action {other:?}; use {TEAM_ACTIONS}")),
            }
        }
        if !matches!(action, "status" | "models" | "channels")
            && !self.team_rate.allow(Instant::now())
        {
            return Err(
                "too many team changes in a row; slow down and retry in a few seconds".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn sync_after_rpc(&mut self) -> Result<(), String> {
        self.refresh_shared()
    }

    fn team(&mut self, args: &Value) -> Result<String, String> {
        self.validate_team_call(args)?;
        self.request(args.clone())
    }

    fn check_bootstrap(&self, roster: &Roster, args: &Value) -> Result<(), String> {
        if self.me != COORDINATOR {
            return Err("only @coordinator may bootstrap a team in batch".into());
        }
        let pending_channels = super::engine::validate_bootstrap_channels(args, roster)?;
        let members = args
            .get("members")
            .and_then(Value::as_array)
            .filter(|m| !m.is_empty())
            .ok_or("bootstrap needs a non-empty `members` list")?;
        let mut seen_names: Vec<String> = Vec::new();
        for spec in members {
            let names = self.check_add_inner(roster, spec, &pending_channels, &seen_names)?;
            for n in names {
                if seen_names.contains(&n) {
                    return Err(format!("duplicate member name @{n} in bootstrap"));
                }
                if seen_names.iter().any(|prev| {
                    mentions::split_group(prev).is_some_and(|(stem, _)| stem == n)
                        || mentions::split_group(&n).is_some_and(|(stem, _)| stem == prev)
                }) {
                    return Err(format!(
                        "member name @{n} conflicts with a group prefix already in this bootstrap"
                    ));
                }
                seen_names.push(n);
            }
        }
        Ok(())
    }

    fn check_add_inner(
        &self,
        roster: &Roster,
        args: &Value,
        pending_channels: &[String],
        pending_members: &[String],
    ) -> Result<Vec<String>, String> {
        let name = str_arg(args, "name")?;
        let brief = str_arg(args, "brief")?;
        if brief.trim().is_empty() {
            return Err("the brief is empty; say what the member owns, what it must not touch and what done looks like".into());
        }
        if brief.len() > POST_MAX {
            return Err(format!(
                "the brief is too long ({} bytes, limit {POST_MAX}); put the details in a file and cite it",
                brief.len()
            ));
        }
        let parsed = super::engine::ParsedAdd::parse(
            args,
            roster,
            &self.me,
            pending_channels,
            pending_members,
        )?;
        let names = parsed.names(roster, name)?;
        // O limite de agentes é do app; aqui só nomes e permissão.
        roster
            .check_add(&self.me, &names, parsed.role, usize::MAX)
            .map_err(|e| match &e {
                // Nome de quem saiu fica reservado: sugere o substituto.
                RosterError::NameTaken(n) => format!("{e}; @{} is free", roster.fresh_name(n)),
                _ => e.to_string(),
            })?;
        Ok(names)
    }

    /// Escreve o pedido e espera a resposta do app.
    fn request(&mut self, data: Value) -> Result<String, String> {
        self.requests += 1;
        let id = format!(
            "{}-{}-{}-{}",
            self.me,
            std::process::id(),
            crate::store::now_ms(),
            self.requests
        );
        let req = Entry {
            kind: Kind::Request,
            request_id: Some(id.clone()),
            data: Some(data),
            ..Entry::post(&self.me, "", Vec::new())
        };
        self.board.append(req).map_err(|e| e.to_string())?;
        let until = Instant::now() + self.timeout;
        loop {
            self.refresh_shared()?;
            let found = {
                let shared = Arc::clone(&self.shared);
                let cache = crate::util::lock_unpoisoned(&shared);
                cache
                    .entries
                    .iter()
                    .rev()
                    .find(|e| e.kind == Kind::Response && e.request_id.as_deref() == Some(&id))
                    .map(|r| {
                        let ok = r
                            .data
                            .as_ref()
                            .and_then(|d| d.get("ok"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let text = format!("{} {}", r.text, self.footer(&cache.roster));
                        if ok { Ok(text) } else { Err(text) }
                    })
            };
            if let Some(res) = found {
                return res;
            }
            if Instant::now() >= until {
                return Err(
                    "Slim Desktop did not answer in time (is it open?). Try again in a moment."
                        .into(),
                );
            }
            std::thread::sleep(REQUEST_POLL);
        }
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing `{key}`"))
}

/// Pedidos e respostas são conversa entre os processos e o app; o agente não os vê.
fn shown(e: &Entry) -> bool {
    !matches!(e.kind, Kind::Request | Kind::Response)
}

fn age(at_ms: u64) -> String {
    let s = crate::store::now_ms().saturating_sub(at_ms) / 1000;
    match s {
        0..10 => "just now".into(),
        10..60 => format!("{s}s ago"),
        60..3600 => format!("{}m ago", s / 60),
        _ => format!("{}h ago", s / 3600),
    }
}

/// Uma linha do quadro como o agente a lê.
pub fn render(e: &Entry) -> String {
    render_entry(e, true)
}

/// Renderização determinística (sem carimbo relativo "just now" / "12s ago"), usada no brief
/// inicial (`intro`) para preservar o prefixo de KV-cache.
pub fn render_deterministic(e: &Entry) -> String {
    render_entry(e, false)
}

fn render_entry(e: &Entry, include_age: bool) -> String {
    match (&e.kind, &e.control) {
        (Kind::Control, Some(c)) => format!("#{} {}", e.n, describe(c)),
        _ => {
            let to = if e.mentions.is_empty() {
                String::new()
            } else {
                let direct: Vec<&str> = e
                    .mentions
                    .iter()
                    .filter(|m| m.via != Via::All)
                    .map(|m| m.to.as_str())
                    .collect();
                if e.mentions.iter().any(|m| m.via == Via::All) {
                    if direct.is_empty() {
                        " → @all".into()
                    } else {
                        format!(" → @all, {}", mentions::format_members(direct.into_iter()))
                    }
                } else {
                    format!(" → {}", mentions::format_members(direct.into_iter()))
                }
            };
            let who = if e.kind == Kind::Note {
                "Slim Desktop (note)".to_string()
            } else {
                format!("@{}", e.from)
            };
            let place = e
                .channel
                .as_ref()
                .map_or(String::new(), |c| format!(" in #{c}"));
            if include_age {
                format!("#{} {who}{place}{to} · {}\n{}", e.n, age(e.at_ms), e.text)
            } else {
                format!("#{} {who}{place}{to}\n{}", e.n, e.text)
            }
        }
    }
}

/// As mudanças vêm todas do app; quem pediu fica em `created_by` (entrada) ou no post de antes.
fn describe(c: &Control) -> String {
    match c {
        Control::Add { member } => {
            let role = member.role.word();
            let line = if member.role_line.is_empty() {
                String::new()
            } else {
                format!(": {}", member.role_line)
            };
            let by = if member.created_by == APP {
                String::new()
            } else {
                format!(" (added by @{})", member.created_by)
            };
            let place = match (member.workspace, member.with.is_empty()) {
                (Workspace::Same, true) => String::new(),
                (Workspace::Same, false) => format!(", working in @{}'s folder", member.with),
                _ => ", working in its own copy of the project".into(),
            };
            format!("@{} joined as {role}{line}{by}{place}", member.name)
        }
        Control::Remove { name } => format!("@{name} was removed from the swarm"),
        Control::Model { name, model, .. } => format!("@{name} now runs on {model}"),
        Control::Title { title } => format!("the swarm is now called {title:?}"),
        Control::Pause { name } => format!(
            "@{name} ran out of quota and is paused until it is mentioned or its model changes"
        ),
        Control::Resume { name } => format!("@{name} is back from its quota pause"),
        Control::Land {
            name,
            state,
            detail,
            ..
        } => match state {
            LandState::Asked => {
                format!("the person was asked to integrate @{name}'s work ({detail})")
            }
            LandState::Done => format!(
                "@{name}'s work was integrated into the person's checkout (now at {detail})"
            ),
            LandState::Refused => format!("the person declined to integrate @{name}'s work"),
            LandState::Failed => format!("integrating @{name}'s work failed: {detail}"),
            LandState::Unknown => format!(
                "a change to the integration of @{name}'s work that this version of the app does not know"
            ),
        },
        Control::Channel { name, state, by } => match state {
            ChannelState::Created => format!(
                "channel #{name} was created{}",
                if by.is_empty() {
                    String::new()
                } else {
                    format!(" by @{by}")
                }
            ),
            ChannelState::Archived => {
                format!("channel #{name} was archived: nobody posts in it anymore")
            }
            ChannelState::Unknown => {
                format!("a change to channel #{name} that this version of the app does not know")
            }
        },
        Control::Subscribe {
            name,
            channel,
            on: true,
        } => format!("@{name} joined channel #{channel}"),
        Control::Subscribe {
            name,
            channel,
            on: false,
        } => format!("@{name} left channel #{channel}"),
        Control::Done => "the coordinator marked the work as done".into(),
        Control::Unknown => "a change this version of the app does not know".into(),
    }
}

fn roster_table(r: &Roster) -> String {
    let mut out =
        String::from("| member | role | model | added by | last post |\n|---|---|---|---|---|\n");
    for m in &r.members {
        let state = if m.removed {
            " (removed)"
        } else if m.paused {
            " (paused: quota)"
        } else {
            ""
        };
        let last = if m.last_post_n > 0 {
            format!("#{}", m.last_post_n)
        } else {
            "-".into()
        };
        let model = if m.spec.model.is_empty() {
            "default"
        } else {
            &m.spec.model
        };
        out.push_str(&format!(
            "| @{}{state} | {} | {model} | @{} | {last} |\n",
            m.spec.name,
            m.spec.role.word(),
            m.spec.created_by
        ));
    }
    out
}

fn merge_shared_from_disk(
    board: &Board,
    shared: &std::sync::Arc<std::sync::Mutex<SharedBoardCache>>,
) -> Result<(), String> {
    loop {
        let (start_offset, start_restarts) = {
            let cache = crate::util::lock_unpoisoned(shared);
            (cache.offset, cache.restarts)
        };
        let mut cur_offset = start_offset;
        let mut any_restarted = false;
        let mut new_entries = Vec::new();
        loop {
            let batch = board
                .read_from(cur_offset)
                .map_err(|e| format!("could not read the board: {e}"))?;
            if batch.restarted {
                any_restarted = true;
                new_entries.clear();
            }
            new_entries.extend(batch.entries);
            let advanced = batch.offset != cur_offset;
            cur_offset = batch.offset;
            if !advanced {
                break;
            }
        }
        let mut cache = crate::util::lock_unpoisoned(shared);
        if cache.offset == start_offset && cache.restarts == start_restarts {
            if any_restarted {
                cache.entries.clear();
                cache.roster = Roster::default();
                cache.restarts = cache.restarts.wrapping_add(1);
            }
            for e in &new_entries {
                cache.roster.apply(e);
            }
            cache.entries.extend(new_entries);
            cache.offset = cur_offset;
            return Ok(());
        } else if !any_restarted && new_entries.is_empty() && cache.restarts == start_restarts {
            return Ok(());
        }
    }
}

impl MemberTools {
    fn resolve_role(&self) -> Role {
        if self.me == COORDINATOR {
            return Role::Coordinator;
        }
        {
            let cache = crate::util::lock_unpoisoned(&self.shared);
            if let Some(m) = cache
                .live_roster
                .get(&self.me)
                .or_else(|| cache.roster.get(&self.me))
            {
                return m.spec.role;
            }
        }
        let _ = merge_shared_from_disk(&self.board, &self.shared);
        let cache = crate::util::lock_unpoisoned(&self.shared);
        cache
            .live_roster
            .get(&self.me)
            .or_else(|| cache.roster.get(&self.me))
            .map_or(Role::Worker, |m| m.spec.role)
    }
}

fn board_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "board_post",
            "description": "Post to the shared swarm board. Mention @name, @group, @#channel, or @all to wake members (no mention wakes nobody). Keep posts concise and result-focused.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "Message body (<=4096 B)."},
                    "channel": {"type": "string", "description": "Target channel; omit for home/open board, `main` for open board."}
                },
                "required": ["text"]
            }
        }),
        json!({
            "name": "board_read",
            "description": "Read board posts oldest-first. No args reads unread posts; `since` reads after a number; `only` reads exact posts; `roster` lists members.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "since": {"type": "integer", "description": "Read posts after this number."},
                    "only": {"type": "array", "items": {"type": "integer"}, "description": "Exact post numbers."},
                    "limit": {"type": "integer", "description": "Max posts (1..100, default 20)."},
                    "roster": {"type": "boolean", "description": "List members instead of posts."}
                }
            }
        }),
    ]
}

fn worker_team_tool() -> Value {
    json!({
        "name": "team",
        "description": "Manage your own helpers, model, channels, or integration (`land` for your copy). `add` creates helpers; `remove`/`steer`/`model` apply to helpers you added (or self for `model`/`land`/`subscribe`).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["add", "remove", "land", "steer", "model", "models", "status", "channels", "channel_create", "channel_archive", "subscribe", "unsubscribe"]},
                "name": {"type": "string", "description": "Member/group name (a-z,0-9,'-')."},
                "text": {"type": "string", "description": "Steer text (<=4096 B)."},
                "role": {"type": "string", "enum": ["worker", "verifier", "monitor", "narrator"]},
                "role_line": {"type": "string", "description": "One-line job (add)."},
                "brief": {"type": "string", "description": "Assignment (add)."},
                "model": {"type": "string", "description": "Model from `models`."},
                "n": {"type": "integer", "description": "Group copies."},
                "tasks": {"type": "array", "items": {"type": "string"}, "description": "Task slices (add)."},
                "workspace": {"type": "string", "enum": ["same", "copy", "clone"]},
                "with": {"type": "string", "description": "Member copy to share."},
                "fork": {"type": "string", "description": "Member to fork."},
                "start": {"type": "string", "enum": ["now", "on_mention"]},
                "lazy": {"type": "boolean", "description": "start=on_mention alias."},
                "readonly": {"type": "boolean", "description": "Read-only (add)."},
                "discard": {"type": "boolean", "description": "Drop unlanded copy."},
                "channel": {"type": "string", "description": "Channel name."},
                "channels": {"type": "array", "items": {"type": "string"}, "description": "Channels; 1st is home."}
            },
            "required": ["action"]
        }
    })
}

fn coordinator_team_tool() -> Value {
    json!({
        "name": "team",
        "description": "Manage swarm members, channels, and lifecycle. Use `bootstrap` to set title/channels and spawn the initial team in one call; `add` for later members; `steer` to redirect mid-turn; `land` to integrate a copy; `done` when all work is verified.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["add", "bootstrap", "remove", "land", "steer", "model", "models", "status", "title", "done", "channels", "channel_create", "channel_archive", "subscribe", "unsubscribe"]},
                "name": {"type": "string", "description": "Member/group name (a-z,0-9,'-')."},
                "text": {"type": "string", "description": "Steer text (<=4096 B)."},
                "force": {"type": "boolean", "description": "Override verifier fail."},
                "role": {"type": "string", "enum": ["worker", "verifier", "monitor", "narrator"]},
                "role_line": {"type": "string", "description": "One-line job (add)."},
                "brief": {"type": "string", "description": "Assignment (add)."},
                "model": {"type": "string", "description": "Model from `models`."},
                "n": {"type": "integer", "description": "Group copies."},
                "tasks": {"type": "array", "items": {"type": "string"}, "description": "Task slices (add)."},
                "workspace": {"type": "string", "enum": ["same", "copy", "clone"]},
                "with": {"type": "string", "description": "Member copy to share."},
                "fork": {"type": "string", "description": "Member to fork."},
                "start": {"type": "string", "enum": ["now", "on_mention"]},
                "lazy": {"type": "boolean", "description": "start=on_mention alias."},
                "readonly": {"type": "boolean", "description": "Read-only (add)."},
                "members": {"type": "array", "items": {"type": "object"}, "description": "Batch specs (bootstrap)."},
                "discard": {"type": "boolean", "description": "Drop unlanded copy."},
                "title": {"type": "string", "description": "Swarm title."},
                "channel": {"type": "string", "description": "Channel name."},
                "channels": {"type": "array", "items": {"type": "string"}, "description": "Channels; 1st is home."}
            },
            "required": ["action"]
        }
    })
}

impl ToolHost for MemberTools {
    fn tools(&self) -> Value {
        let mut list = board_tools();
        match self.resolve_role() {
            Role::Coordinator => list.push(coordinator_team_tool()),
            Role::Worker => list.push(worker_team_tool()),
            Role::Verifier | Role::Monitor | Role::Narrator => {}
        }
        Value::Array(list)
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<String, String> {
        match name {
            "board_post" => self.post(args),
            "board_read" => self.read(args),
            "team" => {
                let role = self.resolve_role();
                if !role.can_use_team() {
                    return Err(format!(
                        "{} role does not have access to the `team` tool",
                        role.word()
                    ));
                }
                self.team(args)
            }
            other => Err(format!("unknown tool {other:?}")),
        }
    }

    fn instructions(&self) -> String {
        // Keep MCP instructions member-name-free so parallel workers share an identical
        // system prompt and KV-cache prefix.
        "Shared swarm board. Your brief and posts calling you arrive inline; use board_read for older or truncated history, board_post to report results, and end your turn when idle (you wake on mention).".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::roster::MemberSpec;

    #[test]
    fn tools_schemas_stay_below_slim_core_direct_limit_and_scope_by_role() {
        let dir = crate::util::TestDir::new("swarm-tools-schema");
        let board = Board::at(dir.path());
        let add = |name: &str, role: Role| {
            board
                .append(Entry::control(
                    APP,
                    Control::Add {
                        member: MemberSpec {
                            name: name.into(),
                            role,
                            role_line: String::new(),
                            session_id: 0,
                            agent: crate::agent::AgentKind::Slim,
                            model: String::new(),
                            created_by: APP.into(),
                            workspace: Workspace::Same,
                            readonly: false,
                            with: String::new(),
                            channels: Vec::new(),
                        },
                    },
                ))
                .unwrap();
        };
        add(COORDINATOR, Role::Coordinator);
        add("api", Role::Worker);
        add("ui", Role::Worker);
        add("check", Role::Verifier);
        add("watch", Role::Monitor);
        add("scribe", Role::Narrator);

        for (member, expect_names) in [
            (COORDINATOR, vec!["board_post", "board_read", "team"]),
            ("api", vec!["board_post", "board_read", "team"]),
            ("check", vec!["board_post", "board_read"]),
            ("watch", vec!["board_post", "board_read"]),
            ("scribe", vec!["board_post", "board_read"]),
        ] {
            let host = MemberTools::open(dir.path().to_path_buf(), member);
            let tools = host.tools();
            let arr = tools.as_array().expect("tools array");
            let names: Vec<&str> = arr
                .iter()
                .map(|t| t["name"].as_str().expect("tool name"))
                .collect();
            assert_eq!(names, expect_names, "role tool scoping for @{member}");
            for t in arr {
                let schema_bytes = serde_json::to_string(&t["inputSchema"]).unwrap().len();
                assert!(
                    schema_bytes <= 1_700,
                    "@{member} tool {} inputSchema is {schema_bytes} B (must stay <= 1700 B, below slim-core 2048 B direct cap)",
                    t["name"]
                );
            }
        }

        // Parallel workers must receive byte-identical tool schemas and MCP instructions for KV cache sharing.
        let w1 = MemberTools::open(dir.path().to_path_buf(), "api");
        let w2 = MemberTools::open(dir.path().to_path_buf(), "ui");
        assert_eq!(w1.instructions(), w2.instructions());
        assert_eq!(w1.tools(), w2.tools());

        // Worker `team` must omit coordinator-only actions (`bootstrap`, `title`, `done`).
        let w1_tools = w1.tools();
        let worker_team = &w1_tools.as_array().unwrap()[2];
        let worker_actions: Vec<&str> = worker_team["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for forbidden in ["bootstrap", "title", "done"] {
            assert!(
                !worker_actions.contains(&forbidden),
                "worker team schema must omit coordinator-only action {forbidden}"
            );
        }
        assert!(
            worker_team["inputSchema"]["properties"]
                .get("members")
                .is_none()
        );
        assert!(
            worker_team["inputSchema"]["properties"]
                .get("force")
                .is_none()
        );
        assert!(
            worker_team["inputSchema"]["properties"]
                .get("title")
                .is_none()
        );

        super::super::inprocess::evict_swarm(dir.path());
    }

    #[test]
    fn render_deterministic_omits_relative_age_while_render_keeps_it() {
        let mut e = Entry::post(COORDINATOR, "Check src/auth.rs", Vec::new());
        e.n = 7;
        e.at_ms = crate::store::now_ms();
        let det = render_deterministic(&e);
        let live = render(&e);
        assert_eq!(det, "#7 @coordinator\nCheck src/auth.rs");
        assert!(
            !det.contains(" · ") && !det.contains("just now") && !det.contains("ago"),
            "deterministic render must omit volatile relative age: {det}"
        );
        assert!(
            live.contains(" · "),
            "incremental render should keep relative age: {live}"
        );
    }

    #[test]
    fn board_read_since_binary_search_and_resolve_role_and_restart_cas() {
        let dir = crate::util::TestDir::new("swarm-tools-lote9");
        let board = Board::at(dir.path());
        let add_member = |name: &str, role: Role| {
            board
                .append(Entry::control(
                    APP,
                    Control::Add {
                        member: MemberSpec {
                            name: name.into(),
                            role,
                            role_line: String::new(),
                            session_id: 0,
                            agent: crate::agent::AgentKind::Slim,
                            model: String::new(),
                            created_by: APP.into(),
                            workspace: Workspace::Same,
                            readonly: false,
                            with: String::new(),
                            channels: Vec::new(),
                        },
                    },
                ))
                .unwrap();
        };
        add_member(COORDINATOR, Role::Coordinator);
        add_member("check", Role::Verifier);
        board
            .append(Entry::post(COORDINATOR, "post one", Vec::new()))
            .unwrap();
        board
            .append(Entry::post(COORDINATOR, "post two", Vec::new()))
            .unwrap();

        let mut host = MemberTools::open(dir.path().to_path_buf(), "check");
        assert_eq!(host.resolve_role(), Role::Verifier);

        let after_reg = host.call("board_read", &json!({"since": 2})).unwrap();
        assert!(after_reg.contains("post one") && after_reg.contains("post two"));
        assert!(!after_reg.contains("control"));

        let past_end = host.call("board_read", &json!({"since": 99})).unwrap();
        assert!(past_end.contains("Nothing new after #99"));

        // Simula truncamento + reinício e valida CAS com `restarts` + reset de estado em RAM.
        std::fs::write(board.path(), "").unwrap();
        add_member(COORDINATOR, Role::Coordinator);
        add_member("check", Role::Verifier);
        board
            .append(Entry::post(COORDINATOR, "after restart", Vec::new()))
            .unwrap();

        host.refresh_shared().unwrap();
        let after_restart = host.call("board_read", &json!({"since": 0})).unwrap();
        assert!(after_restart.contains("after restart"));
        assert!(!after_restart.contains("post one"));

        super::super::inprocess::evict_swarm(dir.path());
    }
}
