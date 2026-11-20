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
#[cfg(test)]
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    list_dir_counted(dir).map(|(v, _)| v)
}

/// As entradas da pasta (pastas primeiro, por nome) e quantas ficaram de fora do limite por
/// pasta: quem mostra a lista diz que há mais, em vez de a pasta parecer menor do que é.
pub fn list_dir_counted(dir: &Path) -> std::io::Result<(Vec<Entry>, usize)> {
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
    let more = v.len().saturating_sub(MAX_ENTRIES_PER_DIR);
    v.truncate(MAX_ENTRIES_PER_DIR);
    Ok((v, more))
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
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl TermRun {
    /// Pede o encerramento do comando em execução.
    pub fn stop(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn run_shell(dir: &Path, command: &str) -> std::io::Result<TermRun> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-lc", command])
        .current_dir(dir)
        .env("PATH", crate::agent::child_path_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let cap = 4 * MAX_PREVIEW;
        let t_out = read_pipe_capped(stdout, cap);
        let t_err = read_pipe_capped(stderr, cap);
        let status = loop {
            if stop_flag.load(Ordering::Relaxed) {
                let _ = child.kill();
                break child.wait();
            }
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(30)),
                Err(e) => break Err(e),
            }
        };
        let out_b = t_out.join().unwrap_or_default();
        let err_b = t_err.join().unwrap_or_default();
        let res = match status {
            Ok(st) => {
                let mut t = String::from_utf8_lossy(&out_b).to_string();
                t.push_str(&String::from_utf8_lossy(&err_b));
                if stop_flag.load(Ordering::Relaxed) && !st.success() {
                    if !t.is_empty() && !t.ends_with('\n') {
                        t.push('\n');
                    }
                    t.push_str("(comando interrompido)");
                }
                (crate::agent::clip(&t, MAX_PREVIEW), st.code())
            }
            Err(e) => (format!("Erro: {e}"), None),
        };
        let _ = tx.send(res);
        crate::agent::wake();
    });
    Ok(TermRun { rx, stop })
}

/// Lê um pipe de saída até o fim para não travar o processo filho, retendo no máximo `cap` bytes
/// (primeira metade + fim mais recente) para evitar pico de memória.
fn read_pipe_capped(pipe: Option<impl std::io::Read + Send + 'static>, cap: usize) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let Some(p) = pipe else {
            return Vec::new();
        };
        read_capped(p, cap)
    })
}

fn read_capped(mut p: impl std::io::Read, cap: usize) -> Vec<u8> {
    let half = cap / 2;
    let mut head = Vec::new();
    let mut tail: std::collections::VecDeque<u8> = std::collections::VecDeque::new();
    let mut dropped = false;
    let mut chunk = [0u8; 8192];
    while let Ok(n) = p.read(&mut chunk) {
        if n == 0 {
            break;
        }
        let mut rest = &chunk[..n];
        if !dropped && head.len() < half {
            let take = (half - head.len()).min(rest.len());
            head.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
        if !rest.is_empty() {
            tail.extend(rest);
            while tail.len() > half {
                tail.pop_front();
                dropped = true;
            }
        }
    }
    if dropped {
        head.extend_from_slice(b"\n...\n");
    }
    head.extend(tail);
    head
}

/// Branch atual do repositório git que contém `dir`: o nome curto, ou os 7 primeiros caracteres
/// do commit com o HEAD solto. Lê os arquivos do `.git` direto (também o `.git` em arquivo das
/// worktrees), sem rodar o git, então dá para chamar a cada poucos segundos. None fora de um repositório.
pub fn git_branch(dir: &Path) -> Option<String> {
    let mut at = Some(dir);
    while let Some(d) = at {
        let dot = d.join(".git");
        let git_dir = if dot.is_dir() {
            dot
        } else if dot.is_file() {
            let link = std::fs::read_to_string(&dot).ok()?;
            let target = Path::new(link.trim().strip_prefix("gitdir:")?.trim());
            if target.is_absolute() { target.to_path_buf() } else { d.join(target) }
        } else {
            at = d.parent();
            continue;
        };
        return head_name(&std::fs::read_to_string(git_dir.join("HEAD")).ok()?);
    }
    None
}

/// O nome que o arquivo HEAD do git aponta ("ref: refs/heads/main" vira "main").
pub fn head_name(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref:") {
        let r = r.trim();
        return (!r.is_empty()).then(|| r.strip_prefix("refs/heads/").unwrap_or(r).to_string());
    }
    (head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| head[..7].to_string())
}

/// Arquivos do projeto para citar com "@", com caminhos relativos à pasta e no máximo `limit`:
/// num repositório, os que o git conhece e os novos não ignorados (respeita o .gitignore); fora
/// dele, uma varredura que pula pastas ocultas e as de build mais comuns.
pub fn project_files(dir: &Path, limit: usize) -> Vec<String> {
    let git = Command::new("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "."])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(out) = git
        && out.status.success()
    {
        return out.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()).take(limit).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    }
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if out.len() >= limit {
                return out;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(ft) = e.file_type() else { continue };
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_ref()) {
                continue;
            }
            if ft.is_dir() && depth < 12 {
                stack.push((e.path(), depth + 1));
            } else if ft.is_file()
                && let Ok(rel) = e.path().strip_prefix(dir)
            {
                out.push(rel.to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// Até `n` arquivos que casam com `q`, sem diferenciar maiúsculas: primeiro os de nome que começa
/// com `q`, depois os que têm `q` no nome e, por fim, no caminho; dentro de cada grupo, os
/// caminhos mais curtos. Com `q` vazio, os mais curtos.
pub fn match_files(files: &[String], q: &str, n: usize) -> Vec<String> {
    if n == 0 {
        return Vec::new();
    }
    let q = q.to_lowercase();
    let mut hits: Vec<(u8, usize, &str)> = files
        .iter()
        .filter_map(|f| {
            let lower = f.to_lowercase();
            let name = lower.rsplit('/').next().unwrap_or(&lower);
            let rank = if name.starts_with(&q) {
                0
            } else if name.contains(&q) {
                1
            } else if lower.contains(&q) {
                2
            } else {
                return None;
            };
            Some((rank, f.len(), f.as_str()))
        })
        .collect();
    if hits.len() > n {
        hits.select_nth_unstable(n - 1);
        hits.truncate(n);
    }
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, f)| f.to_string()).collect()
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
    fn list_dir_counts_what_the_limit_left_out() {
        let d = std::env::temp_dir().join(format!("slim-desktop-ws-many-{}", crate::store::now_ms()));
        std::fs::create_dir_all(&d).unwrap();
        for k in 0..MAX_ENTRIES_PER_DIR + 3 {
            std::fs::write(d.join(format!("f{k:04}.txt")), "").unwrap();
        }
        let (shown, more) = list_dir_counted(&d).unwrap();
        assert_eq!((shown.len(), more), (MAX_ENTRIES_PER_DIR, 3));
        assert_eq!(shown[0].name, "f0000.txt", "ficam os primeiros pela ordem da lista");
        std::fs::remove_file(d.join("f0000.txt")).unwrap();
        std::fs::remove_file(d.join("f0001.txt")).unwrap();
        std::fs::remove_file(d.join("f0002.txt")).unwrap();
        assert_eq!(list_dir_counted(&d).unwrap().1, 0, "no limite exato, nada ficou de fora");
        let _ = std::fs::remove_dir_all(d);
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

    #[test]
    fn head_names_branches_and_detached_commits() {
        assert_eq!(head_name("ref: refs/heads/main\n"), Some("main".into()));
        assert_eq!(head_name("ref: refs/heads/feat/x"), Some("feat/x".into()));
        assert_eq!(head_name("ref: refs/remotes/o/y"), Some("refs/remotes/o/y".into()));
        assert_eq!(head_name("0123456789abcdef0123456789abcdef01234567\n"), Some("0123456".into()));
        assert_eq!(head_name("ref:"), None);
        assert_eq!(head_name("lixo"), None);
        assert_eq!(head_name(""), None);
    }

    #[test]
    fn git_branch_walks_up_and_follows_worktree_links() {
        let root = std::env::temp_dir().join(format!("slim-desktop-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sub = root.join("repo/app/src");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        std::fs::write(root.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(git_branch(&sub), Some("main".into()), "a pasta do projeto pode ser uma subpasta");
        // Worktree: `.git` é um arquivo que aponta para a pasta de verdade.
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::create_dir_all(root.join("repo/.git/worktrees/wt")).unwrap();
        std::fs::write(root.join("repo/.git/worktrees/wt/HEAD"), "ref: refs/heads/outro\n").unwrap();
        std::fs::write(root.join("wt/.git"), "gitdir: ../repo/.git/worktrees/wt\n").unwrap();
        assert_eq!(git_branch(&root.join("wt")), Some("outro".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mention_matches_rank_names_before_paths() {
        let files: Vec<String> = ["src/app.rs", "src/app/providers.rs", "docs/mapa.md", "Cargo.toml", "tests/APP_test.rs"].iter().map(|s| s.to_string()).collect();
        assert_eq!(match_files(&files, "app", 10), ["src/app.rs", "tests/APP_test.rs", "src/app/providers.rs"], "nome que começa, depois caminho; sem diferenciar maiúsculas");
        assert_eq!(match_files(&files, "ma", 10), ["docs/mapa.md"]);
        assert_eq!(match_files(&files, "", 2), ["Cargo.toml", "src/app.rs"], "sem busca, os mais curtos (no empate, pelo caminho)");
        assert!(match_files(&files, "xyz", 10).is_empty());
        assert!(match_files(&files, "a", 0).is_empty());
    }

    #[test]
    fn project_files_outside_git_skip_hidden_and_build_folders() {
        let root = std::env::temp_dir().join(format!("slim-desktop-arquivos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["src", "target/debug", ".hidden", "node_modules/x"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["src/a.rs", "README.md", "target/debug/b", ".hidden/c", "node_modules/x/d.js", ".env"] {
            std::fs::write(root.join(f), "").unwrap();
        }
        let mut got = project_files(&root, 100);
        got.sort();
        assert_eq!(got, ["README.md", "src/a.rs"]);
        assert_eq!(project_files(&root, 1).len(), 1, "o limite vale");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_capped_preserves_small_streams_and_bounds_large_ones() {
        let small = b"ola mundo";
        assert_eq!(read_capped(&small[..], 100), small);
        let big: Vec<u8> = (0..5000).map(|i| b'a' + (i % 26) as u8).collect();
        let got = read_capped(&big[..], 200);
        assert!(got.len() <= 210);
        assert!(got.starts_with(&big[..100]));
        assert!(got.ends_with(&big[big.len() - 100..]));
    }
}
