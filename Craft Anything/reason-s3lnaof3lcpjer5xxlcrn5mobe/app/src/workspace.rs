//! Painel lateral do projeto: arquivos, mudanças (git) e um terminal simples.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

pub const SKIP_DIRS: [&str; 9] = [".git", "node_modules", "target", ".next", "dist", "build", ".venv", "__pycache__", ".DS_Store"];
const MAX_ENTRIES_PER_DIR: usize = 500;
pub const MAX_PREVIEW: usize = 200_000;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Lista uma pasta: pastas primeiro, depois arquivos, em ordem alfabética.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if SKIP_DIRS.contains(&name.as_str()) {
                return None;
            }
            // Não segue links simbólicos de pasta (evita ciclos).
            let ft = e.file_type().ok()?;
            Some(Entry { is_dir: ft.is_dir(), path: e.path(), name })
        })
        .collect();
    v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v.truncate(MAX_ENTRIES_PER_DIR);
    Ok(v)
}

/// Lê o começo de um arquivo de texto para pré-visualização. Err traz o aviso de que não há o que
/// mostrar (binário, sem acesso).
pub fn preview_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else { return Err("Não foi possível abrir o arquivo.".into()) };
    let mut buf = Vec::new();
    if f.take(MAX_PREVIEW as u64 + 1).read_to_end(&mut buf).is_err() {
        return Err("Não foi possível ler o arquivo.".into());
    }
    if buf.iter().take(8000).any(|&b| b == 0) {
        return Err("Arquivo binário, sem pré-visualização.".into());
    }
    let cut = buf.len() > MAX_PREVIEW;
    buf.truncate(MAX_PREVIEW);
    let mut s = String::from_utf8_lossy(&buf).to_string();
    if cut {
        s.push_str("\n… (arquivo cortado na pré-visualização)");
    }
    Ok(s)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub code: String,
    pub path: String,
}

/// Mudanças do git dentro da pasta do projeto. None quando ela não está num repositório git.
/// Formato curto com caminhos relativos à pasta (o `--porcelain` os daria a partir da raiz do
/// repositório) e `-- .` para o git não varrer o repositório inteiro quando o projeto é uma subpasta.
pub fn git_status(dir: &Path) -> Option<Vec<Change>> {
    let out = Command::new("git")
        .args(["-c", "status.relativePaths=true", "-c", "color.status=false", "status", "--short", "-uall", "--", "."])
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_porcelain(&String::from_utf8_lossy(&out.stdout)))
}

pub fn parse_porcelain(s: &str) -> Vec<Change> {
    s.lines()
        .filter(|l| l.len() > 3)
        .map(|l| {
            let path = l[3..].rsplit(" -> ").next().unwrap_or(&l[3..]).trim_matches('"').to_string();
            Change { code: l[..2].trim().to_string(), path }
        })
        .collect()
}

pub fn git_diff(dir: &Path, file: &str) -> String {
    let run = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default()
    };
    let d = run(&["diff", "--no-color", "HEAD", "--", file]);
    if !d.trim().is_empty() {
        return crate::agent::clip(&d, MAX_PREVIEW);
    }
    // Arquivo novo, ainda fora do git: mostra o conteúdo como adição, num trecho só.
    let p = dir.join(file);
    if p.is_file() {
        return match preview_file(&p) {
            Ok(text) => {
                let lines: Vec<String> = text.lines().map(|l| format!("+{l}")).collect();
                format!("@@ -0,0 +1,{} @@\n{}", lines.len(), lines.join("\n"))
            }
            Err(e) => e,
        };
    }
    "Sem diferenças.".into()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DiffKind {
    /// Começo de um trecho (`@@ … @@`); o texto é o contexto que o git põe depois.
    Hunk,
    Add,
    Del,
    Same,
}

/// Linha de um diff com os números da versão antiga e da nova.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

/// Diff já lido: as linhas e quantas foram adicionadas e removidas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
}

/// Lê um diff unificado. O cabeçalho do git (diff, index, ---, +++) fica de fora. None quando não
/// há nenhum trecho (ex.: "Sem diferenças.", arquivo binário).
pub fn parse_diff(text: &str) -> Option<Diff> {
    let mut d = Diff::default();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            // "@@ -12,5 +12,7 @@ fn exemplo()"
            let (ranges, ctx) = rest.split_once(" @@").unwrap_or((rest, ""));
            let start = |sign: char| {
                ranges.split_whitespace().find_map(|r| r.strip_prefix(sign)).and_then(|r| r.split(',').next()).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0)
            };
            old = start('-').max(1);
            new = start('+').max(1);
            in_hunk = true;
            d.lines.push(DiffLine { kind: DiffKind::Hunk, old: None, new: None, text: ctx.trim().to_string() });
            continue;
        }
        if !in_hunk || line.starts_with('\\') {
            continue;
        }
        let (kind, body) = match line.chars().next() {
            Some('+') => (DiffKind::Add, &line[1..]),
            Some('-') => (DiffKind::Del, &line[1..]),
            Some(' ') => (DiffKind::Same, &line[1..]),
            _ => (DiffKind::Same, line),
        };
        let (o, n) = match kind {
            DiffKind::Add => {
                d.added += 1;
                new += 1;
                (None, Some(new - 1))
            }
            DiffKind::Del => {
                d.removed += 1;
                old += 1;
                (Some(old - 1), None)
            }
            _ => {
                old += 1;
                new += 1;
                (Some(old - 1), Some(new - 1))
            }
        };
        d.lines.push(DiffLine { kind, old: o, new: n, text: body.to_string() });
    }
    in_hunk.then_some(d)
}

/// Um comando de terminal rodando em segundo plano na pasta do projeto. Chega a saída
/// (stdout e stderr juntos) e o código de saída (None quando o comando nem chegou a rodar).
pub struct TermRun {
    pub rx: Receiver<(String, Option<i32>)>,
}

pub fn run_shell(dir: &Path, command: &str) -> std::io::Result<TermRun> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let child = Command::new(shell)
        .args(["-lc", command])
        .current_dir(dir)
        .env("PATH", crate::agent::child_path_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let out = child.wait_with_output();
        let res = match out {
            Ok(o) => {
                let mut t = String::from_utf8_lossy(&o.stdout).to_string();
                t.push_str(&String::from_utf8_lossy(&o.stderr));
                (crate::agent::clip(&t, MAX_PREVIEW), o.status.code())
            }
            Err(e) => (format!("Erro: {e}"), None),
        };
        let _ = tx.send(res);
        crate::agent::wake();
    });
    Ok(TermRun { rx })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_parsing_handles_renames_and_untracked() {
        let c = parse_porcelain(" M src/a.rs\n?? novo.txt\nR  velho.rs -> novo.rs\n");
        assert_eq!(c.len(), 3);
        assert_eq!(c[0], Change { code: "M".into(), path: "src/a.rs".into() });
        assert_eq!(c[1].code, "??");
        assert_eq!(c[2].path, "novo.rs");
    }

    #[test]
    fn list_dir_sorts_dirs_first_and_skips_heavy_folders() {
        let d = std::env::temp_dir().join(format!("slim-desktop-ws-{}", crate::store::now_ms()));
        std::fs::create_dir_all(d.join("zpasta")).unwrap();
        std::fs::create_dir_all(d.join("node_modules")).unwrap();
        std::fs::write(d.join("a.txt"), "oi").unwrap();
        let v = list_dir(&d).unwrap();
        assert_eq!(v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["zpasta", "a.txt"]);
        assert_eq!(preview_file(&d.join("a.txt")), Ok("oi".to_string()));
        std::fs::write(d.join("b.bin"), [0u8, 1, 2]).unwrap();
        assert!(preview_file(&d.join("b.bin")).unwrap_err().contains("binário"));
        assert!(preview_file(&d.join("b.bin")).is_err() && preview_file(&d.join("nada")).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn diff_numbers_both_sides_and_skips_the_header() {
        let text = "diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -10,3 +10,4 @@ fn main()\n a\n-b\n+c\n+d\n e\n\\ No newline at end of file\n";
        let d = parse_diff(text).unwrap();
        assert_eq!((d.added, d.removed), (2, 1));
        assert_eq!(d.lines[0], DiffLine { kind: DiffKind::Hunk, old: None, new: None, text: "fn main()".into() });
        let nums: Vec<(Option<u32>, Option<u32>)> = d.lines[1..].iter().map(|l| (l.old, l.new)).collect();
        assert_eq!(nums, vec![(Some(10), Some(10)), (Some(11), None), (None, Some(11)), (None, Some(12)), (Some(12), Some(13))]);
        assert_eq!(d.lines[2].text, "b");
        // Arquivo novo (fora do git): um trecho só, tudo adição a partir da linha 1.
        let d = parse_diff("@@ -0,0 +1,2 @@\n+um\n+dois").unwrap();
        assert_eq!(d.lines[2].new, Some(2));
        assert_eq!(parse_diff("Sem diferenças."), None);
        assert_eq!(parse_diff("Binary files a/x and b/x differ"), None);
    }

    #[test]
    fn shell_runs_in_folder() {
        let d = std::env::temp_dir();
        let r = run_shell(&d, "echo ola; exit 3").unwrap();
        let (out, code) = r.rx.recv().unwrap();
        assert!(out.contains("ola"));
        assert_eq!(code, Some(3));
    }
}
