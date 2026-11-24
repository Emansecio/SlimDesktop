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

/// Grava `agent-browser/SKILL.md` em `root`. Uma skill que já esteja lá fica como está.
fn write_agent_browser_skill(root: &Path) -> std::io::Result<()> {
    let dir = root.join(AGENT_BROWSER);
    std::fs::create_dir_all(&dir)?;
    // `create_new` não passa por cima do arquivo de ninguém, nem numa corrida entre duas janelas.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("SKILL.md"))
    {
        Ok(mut file) => std::io::Write::write_all(&mut file, AGENT_BROWSER_SKILL.as_bytes()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "slim-desktop-skills-{tag}-{}-{}",
            std::process::id(),
            crate::store::now_ms()
        ))
    }

    #[test]
    fn the_skill_is_one_the_slim_finds_and_loads() {
        let root = temp_root("nova");
        write_agent_browser_skill(&root).expect("grava a skill");
        let found = slim_core::skills::discover(&[slim_core::skills::SkillRoot::new(&root, 0)])
            .expect("descoberta");
        let entry = found
            .active(AGENT_BROWSER)
            .expect("o Slim acha a skill pelo nome");
        assert!(entry.metadata.description.contains("agent-browser CLI"));
        // Sem `run.sh`, carregar a skill devolve as instruções.
        let body = slim_core::skills::fallback_skill_body(
            &entry.path,
            slim_core::skills::DEFAULT_SKILL_SCRIPT,
        )
        .expect("instruções");
        assert!(body.contains("agent-browser skills get core"));
        std::fs::remove_dir_all(root).expect("limpeza");
    }

    #[test]
    fn a_skill_already_there_is_left_alone() {
        let root = temp_root("existente");
        let file = root.join(AGENT_BROWSER).join("SKILL.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "a minha versão").unwrap();
        write_agent_browser_skill(&root).expect("não é erro");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a minha versão");
        std::fs::remove_dir_all(root).expect("limpeza");
    }

    #[test]
    fn nothing_is_written_again_once_bootstrapped() {
        let mut settings = crate::store::Settings {
            agent_browser_skill_bootstrapped: true,
            ..Default::default()
        };
        assert!(
            !ensure_agent_browser(&mut settings),
            "já feito: não grava nem pede para salvar"
        );
    }
}
