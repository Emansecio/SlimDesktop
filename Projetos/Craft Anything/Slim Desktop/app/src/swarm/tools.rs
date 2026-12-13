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

    fn refresh_into(&mut self, cache: &mut SharedBoardCache) -> Result<(), String> {
        loop {
            let before = cache.offset;
            let batch = self
                .board
                .read_from(cache.offset)
                .map_err(|e| format!("could not read the board: {e}"))?;
            if batch.restarted {
                cache.entries.clear();
                cache.roster = Roster::default();
                cache.restarts = cache.restarts.wrapping_add(1);
            }
            for e in &batch.entries {
                cache.roster.apply(e);
            }
            cache.entries.extend(batch.entries);
            cache.offset = batch.offset;
            if cache.offset == before {
                break;
            }
        }
        if cache.restarts != self.seen_restarts {
            self.seen_restarts = cache.restarts;
            self.cursor = 0;
            if !super::inprocess::matches_swarm_board(&self.dir, self.restart_epoch, &cache.entries)
            {
                super::inprocess::clear_member_cursor(&self.dir, &self.me);
                let _ = cursors::save(&self.dir, &self.me, 0);
            }
        }
        self.restart_epoch = super::inprocess::swarm_epoch(&self.dir);
        self.cursor = self.cursor.max(cursors::effective(&self.dir, &self.me));
        if self.cursor > cache.roster.head {
            self.cursor = 0;
            super::inprocess::clear_member_cursor(&self.dir, &self.me);
            let _ = cursors::save(&self.dir, &self.me, 0);
        }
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
        let (channel, resolved, narrator) = {
            let shared = Arc::clone(&self.shared);
            let mut cache = crate::util::lock_unpoisoned(&shared);
            self.refresh_into(&mut cache)?;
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
            let narrator = cache
                .roster
                .get(&self.me)
                .is_some_and(|m| m.spec.role == Role::Narrator);
            if narrator {
                resolved.mentions.clear();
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
        let footer = {
            let shared = Arc::clone(&self.shared);
            let mut cache = crate::util::lock_unpoisoned(&shared);
            self.refresh_into(&mut cache)?;
            self.footer(&cache.roster)
        };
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
        let (body, advance_cursor, head) = {
            let shared = Arc::clone(&self.shared);
            let mut cache = crate::util::lock_unpoisoned(&shared);
            self.refresh_into(&mut cache)?;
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
                let mut out = Vec::new();
                for n in &wanted {
                    match cache.entries.iter().find(|e| e.n == *n && shown(e)) {
                        Some(e) if !cache.roster.sees(&self.me, e) => {
                            out.push(format!("#{n}: posted in a channel you are not in."))
                        }
                        Some(e) => out.push(render(e)),
                        None => out.push(format!("#{n}: no such post.")),
                    }
                }
                // Os pedidos logo depois do cursor contam como lidos (sem pular nada que ele não leu).
                let mut to = self.cursor;
                for e in cache.entries.iter().filter(|e| e.n > self.cursor) {
                    if e.n != to + 1
                        || (shown(e) && cache.roster.sees(&self.me, e) && !wanted.contains(&e.n))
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
                let visible: Vec<&Entry> = cache
                    .entries
                    .iter()
                    .filter(|e| e.n > start && shown(e) && cache.roster.sees(&self.me, e))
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
        {
            let shared = Arc::clone(&self.shared);
            let mut cache = crate::util::lock_unpoisoned(&shared);
            self.refresh_into(&mut cache)?;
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
        let shared = Arc::clone(&self.shared);
        let mut cache = crate::util::lock_unpoisoned(&shared);
        self.refresh_into(&mut cache)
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
            let found = {
                let shared = Arc::clone(&self.shared);
                let mut cache = crate::util::lock_unpoisoned(&shared);
                self.refresh_into(&mut cache)?;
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
            format!("#{} {who}{place}{to} · {}\n{}", e.n, age(e.at_ms), e.text)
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

impl ToolHost for MemberTools {
    fn tools(&self) -> Value {
        json!([
            {
                "name": "board_post",
                "description": "Post a message to the swarm board that every member reads. Mention members to call them: @name calls one member, @group calls every copy in a group (name-1, name-2…), @all calls everyone. A post that mentions nobody wakes nobody. Keep posts short and about results; put long details in a file and post its path.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": {"type": "string", "description": "The message, up to 4096 bytes."},
                        "channel": {"type": "string", "description": "Optional. Post inside this channel: only its members (plus the coordinator) read it. Leave out to post in your home channel if you have one, else on the open board; `main` forces the open board."}
                    },
                    "required": ["text"]
                }
            },
            {
                "name": "board_read",
                "description": "Read the swarm board, oldest first. With no arguments you get what you have not read yet. `since` reads after a post number, `only` reads exact posts, `roster` lists the members instead of posts.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "since": {"type": "integer", "description": "Read posts after this number."},
                        "only": {"type": "array", "items": {"type": "integer"}, "description": "Read exactly these posts."},
                        "limit": {"type": "integer", "description": "How many posts, 1 to 100 (default 20)."},
                        "roster": {"type": "boolean", "description": "List the members instead of posts."}
                    }
                }
            },
            {
                "name": "team",
                "description": "Manage swarm members. `add` creates a member (or a group: `n` identical copies, one copy per item of `tasks`, or `n` copies sharing the `tasks` list) and posts its `brief` on the board; a new member remembers nothing else, so the brief must say what it owns, what it must not touch and what done looks like. Use `bootstrap` (coordinator only) to set title/channels and create several members in one call. A member normally works in the person's own folder; `workspace: \"copy\"` gives it its own copy of the project on its own branch, so members that edit the same files do not collide, `with` puts a member inside another member's copy, and `fork` clones a waiting member's settled conversation and prefix cache (`start: \"on_mention\"` registers a lazy verifier without burning turns until `@mentioned`). `land` asks the person to integrate the work of a member that has its own copy. `steer` sends a real-time course correction (`text`) to a working member mid-turn without killing it. `remove` ends a member for good and deletes its copy. `model` switches the model of a waiting member; `models` lists available models. `status` shows each member's state and folder.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": {"type": "string", "enum": ["add", "bootstrap", "remove", "land", "steer", "model", "models", "status", "title", "done", "channels", "channel_create", "channel_archive", "subscribe", "unsubscribe"]},
                        "name": {"type": "string", "description": "Member name: lowercase letters, digits and '-', starting with a letter (for a group, the base name)."},
                        "text": {"type": "string", "description": "For steer: concise mid-turn correction delivered to the working member (up to 4096 bytes)."},
                        "force": {"type": "boolean", "description": "For land or done: explicitly override an unresolved verifier `fail` verdict."},
                        "role": {"type": "string", "enum": ["worker", "verifier", "monitor", "narrator"], "description": "For add (default worker). A verifier reads, runs the usual test and check commands without asking, and cannot edit files. A monitor sleeps and is called only when everyone goes quiet before the work is done."},
                        "role_line": {"type": "string", "description": "For add: one line about the member's job, shown to the person."},
                        "brief": {"type": "string", "description": "For add: the assignment, posted on the board."},
                        "model": {"type": "string", "description": "For add or model: one of the models listed by `models`; leave out for the default."},
                        "n": {"type": "integer", "description": "For add: number of copies (name-1..name-n). With `tasks`, item j of the list goes to copy j mod n."},
                        "tasks": {"type": "array", "items": {"type": "string"}, "description": "For add: slices of the work, appended to each copy's brief. Without `n`, one copy per item."},
                        "workspace": {"type": "string", "enum": ["same", "copy", "clone"], "description": "For add: `same` (default) is the person's folder; `copy` is the member's own git worktree and branch; `clone` is a full separate clone."},
                        "with": {"type": "string", "description": "For add: work inside this member's copy instead of the person's folder (to verify its work before it is integrated)."},
                        "fork": {"type": "string", "description": "For add: copy the settled conversation and KV prefix from this waiting member (Slim engine only; leave `workspace` and `with` out)."},
                        "start": {"type": "string", "enum": ["now", "on_mention"], "description": "For add: `now` (default) wakes the member immediately; `on_mention` keeps a lazy member sleeping until someone mentions it on the board."},
                        "lazy": {"type": "boolean", "description": "Alias for `start: \"on_mention\"`."},
                        "readonly": {"type": "boolean", "description": "For add: the member may read and run checks but not edit files."},
                        "members": {"type": "array", "items": {"type": "object"}, "description": "For bootstrap: list of `add` specs created together (each with name, brief, and optional role/model/channels/start/fork/workspace)."},
                        "discard": {"type": "boolean", "description": "For remove: delete the member's copy even if its work was not integrated."},
                        "title": {"type": "string", "description": "For title or bootstrap. `done` (coordinator only, no other field) marks the whole work as finished once it is verified: the app stops calling anyone for silence; a new result from a worker or verifier reopens it."},
                        "channel": {"type": "string", "description": "For channel_create, channel_archive, subscribe and unsubscribe: the channel name (lowercase letters, digits and '-'). A channel is a slice of the board that only its members read; `@#channel` in a post calls all of them. subscribe and unsubscribe act on `name` (default: yourself). `channels` lists them."},
                        "channels": {"type": "array", "items": {"type": "string"}, "description": "For add or bootstrap: channels the new member joins (or created upfront in bootstrap). The first one is its home: its brief is posted there and its posts go there by default."}
                    },
                    "required": ["action"]
                }
            }
        ])
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<String, String> {
        match name {
            "board_post" => self.post(args),
            "board_read" => self.read(args),
            "team" => self.team(args),
            other => Err(format!("unknown tool {other:?}")),
        }
    }

    fn instructions(&self) -> String {
        format!(
            "You are @{} on a swarm board shared with other agents. Your brief and new messages calling you are delivered inline; use board_read when you need older context or truncated history, board_post to report results, and end your turn when you have nothing to do: you are called back when someone mentions you.",
            self.me
        )
    }
}
