//! Skills que o Slim Desktop instala para o agente, na pasta global de skills do Slim
//! (`~/.slim/skills`). O agente as acha pela ferramenta `skill`, só quando precisa.

use std::path::{Path, PathBuf};

const AGENT_BROWSER: &str = "agent-browser";

/// Curta de propósito: o guia de uso vem do próprio `agent-browser`, na versão instalada, em
/// vez de uma cópia aqui que envelheceria a cada atualização dele. A descrição é o que o agente
/// lê na lista de skills, e fica numa linha só (o Slim lê `chave: valor` por linha).
const AGENT_BROWSER_SKILL: &str = "---
name: agent-browser
description: Browser automation from the shell with the agent-browser CLI. Open pages, click, fill forms, read page snapshots, take screenshots and test web apps. Prefer it for navigating and automating flows; a chrome-devtools MCP server, if configured, is for debugging (network, console, performance).
---

# agent-browser

`agent-browser` is a CLI installed on this machine. Run it with the shell tool.

Before the first command of a task, read its usage guide. It ships with the installed version, so it always matches the CLI:

    agent-browser skills get core

`agent-browser skills list` shows the other bundled guides (Electron apps, dogfooding a web app and more).

It opens its own browser. Do not attach it to a browser another tool is driving (`agent-browser connect`) unless the user asks for that: two clients on the same tabs get in each other's way.
";

/// Pasta global de skills do Slim, pela mesma regra dele (`USERPROFILE`, depois `HOME`).
fn global_skills_dir() -> Option<PathBuf> {
    Some(crate::util::home_dir()?.join(".slim").join("skills"))
}

/// Grava a skill `agent-browser` uma única vez, quando o `agent-browser` está instalado. Sem
/// ele, não grava nem marca: tenta de novo na próxima abertura, para valer assim que for
/// instalado. Depois de gravada, quem editar ou apagar a skill fica com a própria escolha.
/// Devolve `true` quando as preferências mudaram e devem ser salvas.
pub fn ensure_agent_browser(settings: &mut crate::store::Settings) -> bool {
    if settings.agent_browser_skill_bootstrapped || !crate::agent::in_path(AGENT_BROWSER) {
        return false;
    }
    let Some(root) = global_skills_dir() else {
        return false;
    };
    if write_agent_browser_skill(&root).is_err() {
        return false;
    }
    settings.agent_browser_skill_bootstrapped = true;
    true
}

/// Grava `agent-browser/SKILL.md` em `root` de forma atômica. Uma skill existente fica intacta.
fn write_agent_browser_skill(root: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let dir = root.join(AGENT_BROWSER);
    let skill_md = dir.join("SKILL.md");
    if skill_md.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".SKILL.md.tmp-{}-{nanos}", std::process::id()));
    let res = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(AGENT_BROWSER_SKILL.as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            match std::fs::hard_link(&tmp, &skill_md) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(_) if skill_md.exists() => Ok(()),
                Err(_) => std::fs::rename(&tmp, &skill_md),
            }
        }
        #[cfg(not(unix))]
        {
            if skill_md.exists() {
                Ok(())
            } else {
                std::fs::rename(&tmp, &skill_md)
            }
        }
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}
