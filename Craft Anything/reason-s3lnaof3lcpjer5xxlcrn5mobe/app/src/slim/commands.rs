use super::*;

pub(super) fn command_words(input: &str) -> Result<Vec<String>, &'static str> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => current.push(inner),
                        None => return Err("aspas não fechadas"),
                    }
                }
            }
            '"' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if chars.peek() == Some(&'"') => {
                            chars.next();
                            current.push('"');
                        }
                        Some(inner) => current.push(inner),
                        None => return Err("aspas não fechadas"),
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_token {
                    words.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }
    if in_token {
        words.push(current);
    }
    Ok(words)
}

/// O comando do Slim para um `/mcp …` digitado (a mesma gramática do terminal, com aspas).
/// `Err`: o jeito de usar.
pub fn mcp_command(text: &str) -> Result<UiCommand, String> {
    const USAGE: &str = "Use /mcp, /mcp add NOME COMANDO [ARGUMENTOS…] [--global], /mcp add NOME --url URL [--global], /mcp remove NOME, /mcp reconnect NOME, /mcp disconnect NOME, /mcp enable NOME, /mcp disable NOME, /mcp login NOME [URL-DE-REDIRECIONAMENTO], /mcp logout NOME, /mcp trust, /mcp untrust ou /mcp reload.";
    let words = command_words(text).map_err(|e| format!("/mcp: {e}"))?;
    let mut words = words.into_iter();
    if words.next().as_deref() != Some("/mcp") {
        return Err(USAGE.into());
    }
    let verb = words.next();
    let rest: Vec<String> = words.collect();
    // Os que levam um nome e nada mais.
    let named = |f: fn(String) -> UiCommand| match rest.as_slice() {
        [name] => Ok(f(name.clone())),
        _ => Err(USAGE.to_string()),
    };
    match verb.as_deref() {
        None | Some("list") if rest.is_empty() => Ok(UiCommand::McpRefresh),
        Some("reload") if rest.is_empty() => Ok(UiCommand::McpRefresh),
        Some(verb @ ("trust" | "untrust")) if rest.len() <= 1 => Ok(UiCommand::McpTrust {
            trust: verb == "trust",
            name: rest.first().cloned(),
        }),
        Some("login") => match rest.as_slice() {
            [name] => Ok(UiCommand::McpLogin {
                name: name.clone(),
                redirect_url: None,
            }),
            [name, url] => Ok(UiCommand::McpLogin {
                name: name.clone(),
                redirect_url: Some(url.clone()),
            }),
            _ => Err(USAGE.into()),
        },
        Some("logout") => named(|name| UiCommand::McpLogout { name }),
        Some("reconnect") => named(|name| UiCommand::McpReconnect { name }),
        Some("disconnect") => named(|name| UiCommand::McpDisconnect { name }),
        Some("remove" | "rm") => named(|name| UiCommand::McpRemove { name }),
        Some("enable") => named(|name| UiCommand::McpEnable {
            name,
            enabled: true,
        }),
        Some("disable") => named(|name| UiCommand::McpEnable {
            name,
            enabled: false,
        }),
        Some("add") => {
            let Some((name, rest)) = rest.split_first() else {
                return Err(USAGE.into());
            };
            let global = rest.iter().any(|w| w == "--global");
            let rest: Vec<&String> = rest.iter().filter(|w| *w != "--global").collect();
            let (command, url, args) = match rest.as_slice() {
                [flag, url] if flag.as_str() == "--url" => (None, Some((*url).clone()), Vec::new()),
                [command, args @ ..] if !command.is_empty() && !command.starts_with('-') => (
                    Some((*command).clone()),
                    None,
                    args.iter().map(|a| (*a).clone()).collect(),
                ),
                _ => return Err(USAGE.into()),
            };
            // O mesmo nome que o terminal aceita.
            let valid = !name.is_empty()
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !valid {
                return Err(
                    "Nome de servidor inválido (use letras, dígitos, _ e -, até 64).".into(),
                );
            }
            Ok(UiCommand::McpAdd {
                name: name.clone(),
                command,
                args,
                url,
                global,
            })
        }
        _ => Err(USAGE.into()),
    }
}

/// `/mcp …` no motor da conversa (as mudanças só com ele parado; o Slim recusa durante uma
/// resposta); sem motor aberto, abre um que retoma a sessão. A resposta chega como aviso.
pub fn mcp(base: RunRequest, text: &str) -> Result<(), String> {
    let command = mcp_command(text)?;
    route(move || {
        open(
            base.clone(),
            HostMsg::Command {
                base: Some(base),
                command,
                mode: None,
            },
        )
    });
    Ok(())
}

/// `/compact [instruções]` no motor da conversa; sem motor aberto, abre um que retoma a sessão.
pub fn compact(base: RunRequest, instructions: String) -> RunHandle {
    let (handle, sub) = pair();
    route(move || {
        open(
            base.clone(),
            HostMsg::Compact {
                base,
                instructions,
                sub,
            },
        )
    });
    handle
}

/// `!comando` da pessoa no motor da conversa (só no automático, como no terminal): roda no
/// shell do projeto e a saída vai para o agente com a mensagem seguinte.
pub fn user_shell(base: RunRequest, command: String) -> RunHandle {
    let (handle, sub) = pair();
    route(move || open(base.clone(), HostMsg::Shell { base, command, sub }));
    handle
}
