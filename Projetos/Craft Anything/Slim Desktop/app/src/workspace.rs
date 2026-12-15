//! Painel lateral do projeto: arquivos, mudanças (git) e um terminal simples.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SKIP_DIRS: [&str; 9] = [
    ".git",
    "node_modules",
    "target",
    ".next",
    "dist",
    "build",
    ".venv",
    "__pycache__",
    ".DS_Store",
];
pub const MAX_ENTRIES_PER_DIR: usize = 500;
pub const MAX_PREVIEW: usize = 200_000;
const NO_DIFF: &str = "Sem diferenças.";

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
            Some(Entry {
                is_dir: ft.is_dir(),
                path: e.path(),
                name,
            })
        })
        .collect();
    v.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let more = v.len().saturating_sub(MAX_ENTRIES_PER_DIR);
    v.truncate(MAX_ENTRIES_PER_DIR);
    Ok((v, more))
}

fn trim_incomplete_utf8_tail(bytes: &[u8]) -> &[u8] {
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes,
        Err(e) if e.error_len().is_none() => &bytes[..e.valid_up_to()],
        Err(_) => {
            let len = bytes.len();
            let start = len.saturating_sub(3);
            for i in (start..len).rev() {
                let b = bytes[i];
                if b & 0b1100_0000 != 0b1000_0000 {
                    let expected = match b {
                        0x00..=0x7F => 1,
                        0xC2..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF4 => 4,
                        _ => 1,
                    };
                    if len - i < expected {
                        return &bytes[..i];
                    }
                    break;
                }
            }
            bytes
        }
    }
}

fn preview_file_raw(path: &Path) -> Result<(String, bool, u64), String> {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else {
        return Err("Não foi possível abrir o arquivo.".into());
    };
    let file_len = f.metadata().map(|m| m.len()).ok();
    let mut buf = Vec::new();
    if f.take(MAX_PREVIEW as u64 + 1)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Err("Não foi possível ler o arquivo.".into());
    }
    if buf.iter().take(8000).any(|&b| b == 0) {
        return Err("Arquivo binário, sem pré-visualização.".into());
    }
    let cut = buf.len() > MAX_PREVIEW;
    let slice = if cut {
        trim_incomplete_utf8_tail(&buf[..MAX_PREVIEW])
    } else {
        &buf[..]
    };
    let s = String::from_utf8_lossy(slice).to_string();
    let omitted = if cut {
        file_len
            .unwrap_or(buf.len() as u64)
            .saturating_sub(slice.len() as u64)
            .max(1)
    } else {
        0
    };
    Ok((s, cut, omitted))
}

/// Lê o começo de um arquivo de texto para pré-visualização. Err traz o aviso de que não há o que
/// mostrar (binário, sem acesso).
pub fn preview_file(path: &Path) -> Result<String, String> {
    let (mut s, cut, _) = preview_file_raw(path)?;
    if cut {
        s.push_str("\n… (arquivo cortado na pré-visualização)");
    }
    Ok(s)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub code: String,
    pub path: String,
    /// Linhas somadas e tiradas desde o último commit. None quando o git não conta: arquivo
    /// ainda fora dele, binário.
    pub lines: Option<(usize, usize)>,
    pub staged: bool,
    pub unstaged: bool,
    pub untracked: bool,
}

pub(crate) fn git_cmd(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(["-c", "core.quotepath=false"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    cmd
}

fn git_output_err(out: &std::process::Output, fallback: &str) -> String {
    for raw in [&out.stderr, &out.stdout] {
        let s = String::from_utf8_lossy(raw).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    fallback.to_string()
}

pub(crate) fn run_git_stdout(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_cmd(dir)
        .args(args)
        .output()
        .map_err(|e| format!("Falha ao executar git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(git_output_err(
            &out,
            &format!("git {} falhou.", args.first().copied().unwrap_or("")),
        ))
    }
}

/// Mudanças do git dentro da pasta do projeto. None quando ela não está num repositório git.
/// Formato curto com caminhos relativos à pasta (o `--porcelain` os daria a partir da raiz do
/// repositório) e `-- .` para o git não varrer o repositório inteiro quando o projeto é uma subpasta.
pub fn git_status(dir: &Path) -> Option<Vec<Change>> {
    let mut changes = git_status_changes(dir)?;
    if changes.is_empty() || changes.iter().all(|c| c.untracked) {
        return Some(changes);
    }
    // `--relative` dá os caminhos a partir da pasta, como o status; `--no-renames`, um caminho
    // por linha. Sem commit ainda (ou se falhar), as mudanças só ficam sem a contagem.
    if let Ok(counted) = run_git_stdout(
        dir,
        &[
            "diff",
            "--numstat",
            "--no-renames",
            "--relative",
            "HEAD",
            "--",
            ".",
        ],
    ) {
        apply_numstat(&mut changes, &counted);
    }
    Some(changes)
}

fn git_status_changes(dir: &Path) -> Option<Vec<Change>> {
    let out = git_cmd(dir)
        .args([
            "-c",
            "status.relativePaths=true",
            "-c",
            "color.status=false",
            "-c",
            "status.branch=false",
            "-c",
            "status.showStash=false",
            "status",
            "--short",
            "-uall",
            "--",
            ".",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_porcelain(&String::from_utf8_lossy(&out.stdout)))
}

/// Junta às mudanças a contagem do `git diff --numstat`: "somadas<TAB>tiradas<TAB>caminho" por
/// linha (binário vem "-<TAB>-", sem contagem).
fn apply_numstat(changes: &mut [Change], numstat: &str) {
    let counts: HashMap<&str, (usize, usize)> = numstat
        .lines()
        .filter_map(|l| {
            let mut cols = l.splitn(3, '\t');
            let (added, removed) = (cols.next()?.parse().ok()?, cols.next()?.parse().ok()?);
            Some((cols.next()?.trim_matches('"'), (added, removed)))
        })
        .collect();
    for c in changes {
        c.lines = counts.get(c.path.as_str()).copied();
    }
}

fn parse_porcelain(s: &str) -> Vec<Change> {
    s.lines()
        .filter_map(|l| {
            let b = l.as_bytes();
            if b.len() <= 3 || b[2] != b' ' || !b[0].is_ascii() || !b[1].is_ascii() {
                return None;
            }
            let xy = &l[..2];
            if xy == "##" {
                return None;
            }
            let x = b[0] as char;
            let y = b[1] as char;
            let untracked = xy == "??";
            let staged = !untracked && x != ' ';
            let unstaged = untracked || y != ' ';
            let raw_path = &l[3..];
            let path = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
                raw_path.rsplit(" -> ").next().unwrap_or(raw_path)
            } else {
                raw_path
            }
            .trim_matches('"')
            .to_string();
            Some(Change {
                code: xy.trim().to_string(),
                path,
                lines: None,
                staged,
                unstaged,
                untracked,
            })
        })
        .collect()
}

fn git_stdout_bounded(dir: &Path, args: &[&str], max_bytes: usize) -> (String, bool) {
    use std::io::Read;
    let Ok(mut child) = git_cmd(dir)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return (String::new(), false);
    };
    let mut buf = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let mut reader = stdout.take(max_bytes as u64 + 1);
        if reader.read_to_end(&mut buf).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return (String::new(), false);
        }
    }
    let truncated = buf.len() > max_bytes;
    if truncated {
        let _ = child.kill();
    }
    let _ = child.wait();
    if truncated {
        let slice = trim_incomplete_utf8_tail(&buf[..max_bytes]);
        (String::from_utf8_lossy(slice).into_owned(), true)
    } else {
        (String::from_utf8_lossy(&buf).into_owned(), false)
    }
}

fn nonempty_clip(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| crate::agent::clip(s, MAX_PREVIEW))
}

fn nonempty_bounded_clip(s: &str, truncated: bool) -> Option<String> {
    if truncated {
        (!s.trim().is_empty()).then(|| format!("{s}\n… (1 caracteres omitidos)"))
    } else {
        nonempty_clip(s)
    }
}

pub fn git_diff(dir: &Path, file: &str) -> String {
    let (d, truncated) = git_stdout_bounded(
        dir,
        &["diff", "--no-color", "HEAD", "--", file],
        MAX_PREVIEW,
    );
    nonempty_bounded_clip(&d, truncated).unwrap_or_else(|| untracked_diff_preview(dir, file))
}

enum RawDiff {
    Git(String),
    Untracked(String),
    None,
}

fn raw_git_diff_mode(dir: &Path, file: &str, staged: bool) -> RawDiff {
    if staged {
        let (d, truncated) = git_stdout_bounded(
            dir,
            &["diff", "--no-color", "--cached", "--", file],
            MAX_PREVIEW,
        );
        return nonempty_bounded_clip(&d, truncated).map_or(RawDiff::None, RawDiff::Git);
    }
    let (d, truncated) = git_stdout_bounded(dir, &["diff", "--no-color", "--", file], MAX_PREVIEW);
    if let Some(clipped) = nonempty_bounded_clip(&d, truncated) {
        return RawDiff::Git(clipped);
    }
    let (st, _) = git_stdout_bounded(dir, &["status", "--short", "--", file], MAX_PREVIEW);
    if st.starts_with("??") {
        return RawDiff::Untracked(untracked_diff_preview(dir, file));
    }
    RawDiff::None
}

#[cfg(test)]
pub fn git_diff_mode(dir: &Path, file: &str, staged: bool) -> String {
    match raw_git_diff_mode(dir, file, staged) {
        RawDiff::Git(s) | RawDiff::Untracked(s) => s,
        RawDiff::None => NO_DIFF.into(),
    }
}

pub fn git_diff_mode_parsed(dir: &Path, file: &str, staged: bool) -> Result<Diff, String> {
    match raw_git_diff_mode(dir, file, staged) {
        RawDiff::Git(text) => parse_diff(&text).ok_or(text),
        RawDiff::Untracked(text) => {
            let mut diff = parse_diff(&text).ok_or(text)?;
            diff.untracked = true;
            for line in &mut diff.lines {
                line.raw_hunk = None;
            }
            Ok(diff)
        }
        RawDiff::None => Err(NO_DIFF.into()),
    }
}

fn untracked_diff_preview(dir: &Path, file: &str) -> String {
    // Arquivo novo, ainda fora do git: mostra o conteúdo como adição, num trecho só.
    let p = dir.join(file);
    if p.is_file() {
        return match preview_file_raw(&p) {
            Ok((text, cut, omitted)) => {
                let lines: Vec<String> = text.lines().map(|l| format!("+{l}")).collect();
                let mut out = format!("@@ -0,0 +1,{} @@\n{}", lines.len(), lines.join("\n"));
                if cut {
                    if text.ends_with('\n') && !lines.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&format!("\n… ({omitted} caracteres omitidos)"));
                }
                out
            }
            Err(e) => e,
        };
    }
    NO_DIFF.into()
}

pub fn git_stage_file(dir: &Path, file: &str) -> Result<(), String> {
    run_git_stdout(dir, &["add", "--", file]).map(|_| ())
}

pub fn git_stage_files(dir: &Path, files: &[String]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let mut args = vec!["add", "--"];
    args.extend(files.iter().map(String::as_str));
    run_git_stdout(dir, &args).map(|_| ())
}

pub fn git_unstage_file(dir: &Path, file: &str) -> Result<(), String> {
    if run_git_stdout(dir, &["reset", "HEAD", "--", file]).is_ok() {
        return Ok(());
    }
    run_git_stdout(dir, &["rm", "--cached", "--", file]).map(|_| ())
}

pub fn git_unstage_files(dir: &Path, files: &[String]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let mut args = vec!["reset", "HEAD", "--"];
    args.extend(files.iter().map(String::as_str));
    if run_git_stdout(dir, &args).is_ok() {
        return Ok(());
    }
    let mut rm_args = vec!["rm", "--cached", "--"];
    rm_args.extend(files.iter().map(String::as_str));
    run_git_stdout(dir, &rm_args).map(|_| ())
}

pub fn git_discard_file(dir: &Path, file: &str, untracked: bool) -> Result<(), String> {
    if untracked {
        let root_canon = dir
            .canonicalize()
            .map_err(|e| format!("Caminho inválido: {e}"))?;
        let target = dir.join(file);
        let parent = target.parent().unwrap_or(dir);
        let parent_canon = parent
            .canonicalize()
            .map_err(|e| format!("Caminho inválido: {e}"))?;
        if !parent_canon.starts_with(&root_canon) {
            return Err("Caminho fora da pasta do projeto.".into());
        }
        return std::fs::remove_file(&target)
            .map_err(|e| format!("Não consegui remover {file}: {e}"));
    }
    run_git_stdout(dir, &["checkout", "--", file]).map(|_| ())
}

pub fn git_commit(dir: &Path, message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Escreva uma mensagem de commit primeiro.".into());
    }
    let out = run_git_stdout(dir, &["commit", "-m", trimmed])?;
    let summary = out
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Commit criado.")
        .trim()
        .to_string();
    Ok(summary)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub raw_hunk: Option<String>,
    /// Intervalos de bytes em `text` (sempre em fronteiras UTF-8 válidas) alterados dentro da linha.
    pub highlights: Vec<std::ops::Range<usize>>,
    /// Indica que a linha no diff original não termina com `\n` (`\ No newline at end of file`).
    pub no_newline: bool,
    /// Indica que a linha de conteúdo no diff original terminava com `\r` (arquivo CRLF).
    pub crlf: bool,
}

/// Diff já lido: as linhas e quantas foram adicionadas e removidas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
    pub truncated: bool,
    pub untracked: bool,
    pub header_lines: Vec<String>,
}

fn strip_omitted_footer(text: &str) -> (&str, bool) {
    let Some(rest) = text.strip_suffix(" caracteres omitidos)") else {
        return (text, false);
    };
    let Some((prefix, count)) = rest.rsplit_once("\n… (") else {
        return (text, false);
    };
    if !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()) {
        (prefix, true)
    } else {
        (text, false)
    }
}

/// Lê um diff unificado. O cabeçalho do git (diff, index, ---, +++) fica de fora. None quando não
/// há nenhum trecho (ex.: "Sem diferenças.", arquivo binário).
fn parse_diff(text: &str) -> Option<Diff> {
    let (prefix, truncated) = strip_omitted_footer(text);
    let body_text = if truncated {
        match prefix.rfind('\n') {
            Some(pos) => &prefix[..=pos],
            None => "",
        }
    } else {
        prefix
    };
    let mut d = Diff {
        truncated,
        ..Diff::default()
    };
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for raw_line in body_text.split_terminator('\n') {
        let (line, crlf) = raw_line
            .strip_suffix('\r')
            .map_or((raw_line, false), |s| (s, true));
        if let Some(rest) = line.strip_prefix("@@ ") {
            // "@@ -12,5 +12,7 @@ fn exemplo()"
            let (ranges, ctx) = rest.split_once(" @@").unwrap_or((rest, ""));
            let start = |sign: char| {
                ranges
                    .split_whitespace()
                    .find_map(|r| r.strip_prefix(sign))
                    .and_then(|r| r.split(',').next())
                    .and_then(|n| n.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            old = start('-').max(1);
            new = start('+').max(1);
            in_hunk = true;
            d.lines.push(DiffLine {
                kind: DiffKind::Hunk,
                old: None,
                new: None,
                text: ctx.trim().to_string(),
                raw_hunk: Some(line.to_string()),
                highlights: Vec::new(),
                no_newline: false,
                crlf: false,
            });
            continue;
        }
        if !in_hunk {
            if line.starts_with("diff --git ")
                || line.starts_with("new file mode ")
                || line.starts_with("deleted file mode ")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
            {
                d.header_lines.push(line.to_string());
            }
            continue;
        }
        if line.starts_with('\\') {
            if let Some(last) = d.lines.last_mut()
                && last.kind != DiffKind::Hunk
            {
                last.no_newline = true;
            }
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
        d.lines.push(DiffLine {
            kind,
            old: o,
            new: n,
            text: body.to_string(),
            raw_hunk: None,
            highlights: Vec::new(),
            no_newline: false,
            crlf,
        });
    }
    if !in_hunk {
        return None;
    }
    if truncated && let Some(last_hunk) = d.lines.iter_mut().rfind(|l| l.kind == DiffKind::Hunk) {
        last_hunk.raw_hunk = None;
    }
    apply_word_diffs(&mut d.lines);
    Some(d)
}

/// Calcula destaques por palavra entre pares adjacentes de linhas removidas e adicionadas.
pub fn apply_word_diffs(lines: &mut [DiffLine]) {
    std::thread_local! {
        static SCRATCH: std::cell::RefCell<WordDiffScratch> =
            std::cell::RefCell::new(WordDiffScratch::default());
    }
    SCRATCH.with(|cell| {
        let mut fallback;
        let mut guard = cell.try_borrow_mut();
        let scratch = match &mut guard {
            Ok(s) => &mut **s,
            Err(_) => {
                fallback = WordDiffScratch::default();
                &mut fallback
            }
        };
        let mut i = 0;
        while i < lines.len() {
            if lines[i].kind != DiffKind::Del {
                lines[i].highlights.clear();
                i += 1;
                continue;
            }
            let del_start = i;
            while i < lines.len() && lines[i].kind == DiffKind::Del {
                lines[i].highlights.clear();
                i += 1;
            }
            let del_end = i;
            let add_start = i;
            while i < lines.len() && lines[i].kind == DiffKind::Add {
                lines[i].highlights.clear();
                i += 1;
            }
            let pairs = (del_end - del_start).min(i - add_start);
            for k in 0..pairs {
                let (ha, hb) = word_diff_pair_with_scratch(
                    &lines[del_start + k].text,
                    &lines[add_start + k].text,
                    scratch,
                );
                lines[del_start + k].highlights = ha;
                lines[add_start + k].highlights = hb;
            }
        }
    });
}

const TOK_CLASS: [u8; 256] = {
    let mut t = [3u8; 256];
    let mut b = 0usize;
    while b < 128 {
        let c = b as u8;
        t[b] = if matches!(c, b' ' | b'\t'..=b'\r') {
            0
        } else if c.is_ascii_alphanumeric() || c == b'_' {
            1
        } else {
            2
        };
        b += 1;
    }
    t
};

#[inline]
fn non_ws_bytes(s: &str) -> usize {
    if s.is_ascii() {
        s.as_bytes()
            .iter()
            .filter(|&&b| !matches!(b, b' ' | b'\t'..=b'\r'))
            .count()
    } else {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .map(char::len_utf8)
            .sum()
    }
}

const FNV1_BYTE: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut b = 0usize;
    while b < 256 {
        t[b] = (0xcbf2_9ce4_8422_2325u64 ^ (b as u64)).wrapping_mul(0x0100_0000_01b3);
        b += 1;
    }
    t
};

#[derive(Clone, Copy, Default)]
struct Tok {
    start: u32,
    end: u32,
    hash: u64,
}

#[derive(Default)]
struct WordDiffScratch {
    ta: Vec<Tok>,
    tb: Vec<Tok>,
    ch_a: Vec<std::ops::Range<usize>>,
    ch_b: Vec<std::ops::Range<usize>>,
    ht: Vec<HtSlot>,
    slot_a: Vec<(u32, u32)>,
    tails: Vec<u32>,
    tail_anchor: Vec<usize>,
    prev: Vec<usize>,
    chosen_buf: Vec<(u32, u32)>,
    dirty_slots: Vec<u32>,
    merged: Vec<std::ops::Range<usize>>,
    dp: Vec<u32>,
}

#[derive(Clone, Copy, Default)]
struct HtSlot {
    hash: u64,
    pos_a: u32,
    pos_b: u32,
}

const HT_EMPTY: u32 = 0;
const HT_DUP: u32 = u32::MAX;

#[inline(always)]
fn fast_bytes_eq(a: &[u8], b: &[u8]) -> bool {
    let len = a.len();
    if len != b.len() {
        return false;
    }
    if len == 1 {
        return a[0] == b[0];
    }
    if len <= 8 {
        let mut k = 0usize;
        while k < len {
            if a[k] != b[k] {
                return false;
            }
            k += 1;
        }
        return true;
    }
    a == b
}

#[inline(always)]
fn tok_eq(ta: Tok, tb: Tok, ab: &[u8], bb: &[u8]) -> bool {
    ta.hash == tb.hash
        && fast_bytes_eq(
            &ab[ta.start as usize..ta.end as usize],
            &bb[tb.start as usize..tb.end as usize],
        )
}

#[inline(always)]
fn scan_ascii_tok<const CLS: u8>(bytes: &[u8], mut i: usize, mut h: u64) -> (usize, u64) {
    while i < bytes.len() {
        let b = bytes[i];
        if TOK_CLASS[b as usize] != CLS {
            break;
        }
        h = (h ^ (b as u64)).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    (i, h)
}

fn utf8_tok_class(ch: char) -> u8 {
    if ch.is_whitespace() {
        0
    } else if ch.is_alphanumeric() || ch == '_' {
        1
    } else {
        2
    }
}

fn tokenize_word_diff_into(s: &str, toks: &mut Vec<Tok>) -> usize {
    toks.clear();
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut ws_bytes = 0usize;
    if s.is_ascii() {
        while i < len {
            let start = i;
            let b0 = bytes[i];
            let cls = TOK_CLASS[b0 as usize];
            i += 1;
            let h = if cls == 2 {
                FNV1_BYTE[b0 as usize]
            } else if cls == 0 {
                if i < len && TOK_CLASS[bytes[i] as usize] != 0 {
                    ws_bytes += 1;
                    FNV1_BYTE[b0 as usize]
                } else {
                    let (ni, nh) = scan_ascii_tok::<0>(bytes, i, FNV1_BYTE[b0 as usize]);
                    i = ni;
                    ws_bytes += i - start;
                    nh
                }
            } else {
                let (ni, nh) = scan_ascii_tok::<1>(bytes, i, FNV1_BYTE[b0 as usize]);
                i = ni;
                nh
            };
            toks.push(Tok {
                start: start as u32,
                end: i as u32,
                hash: h,
            });
        }
        return len - ws_bytes;
    }
    while i < len {
        let start = i;
        let mut cls = TOK_CLASS[bytes[i] as usize];
        if cls < 3 {
            i += 1;
        } else {
            let ch = s[i..].chars().next().unwrap();
            i += ch.len_utf8();
            cls = utf8_tok_class(ch);
        }
        if cls < 2 {
            while i < len {
                let c = TOK_CLASS[bytes[i] as usize];
                if c == cls {
                    i += 1;
                } else if c < 3 {
                    break;
                } else {
                    let ch = s[i..].chars().next().unwrap();
                    if utf8_tok_class(ch) == cls {
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
            }
            if cls == 0 {
                ws_bytes += i - start;
            }
        }
        let mut h = crate::util::Fnv64::new();
        h.bytes(&bytes[start..i]);
        toks.push(Tok {
            start: start as u32,
            end: i as u32,
            hash: h.finish_u64(),
        });
    }
    len - ws_bytes
}

#[cfg(test)]
fn word_diff_pair(a: &str, b: &str) -> (Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>) {
    let mut scratch = WordDiffScratch::default();
    word_diff_pair_with_scratch(a, b, &mut scratch)
}

#[inline(always)]
fn push_toks(dst: &mut Vec<std::ops::Range<usize>>, toks: &[Tok]) {
    dst.extend(toks.iter().map(|t| t.start as usize..t.end as usize));
}

#[inline(always)]
fn push_or_solve_gap(
    ab: &[u8],
    bb: &[u8],
    mut cur_a: usize,
    end_a: usize,
    mut cur_b: usize,
    end_b: usize,
    scratch: &mut WordDiffScratch,
) {
    while cur_a < end_a && cur_b < end_b && tok_eq(scratch.ta[cur_a], scratch.tb[cur_b], ab, bb) {
        cur_a += 1;
        cur_b += 1;
    }
    if end_a - cur_a == 1 && end_b - cur_b == 1 {
        let ra = scratch.ta[cur_a];
        let rb = scratch.tb[cur_b];
        scratch.ch_a.push(ra.start as usize..ra.end as usize);
        scratch.ch_b.push(rb.start as usize..rb.end as usize);
    } else if cur_a < end_a || cur_b < end_b {
        solve_word_diff_span(ab, bb, cur_a, end_a, cur_b, end_b, scratch);
    }
}

fn word_diff_pair_with_scratch(
    a: &str,
    b: &str,
    scratch: &mut WordDiffScratch,
) -> (Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>) {
    let nws_a = tokenize_word_diff_into(a, &mut scratch.ta);
    let nws_b = tokenize_word_diff_into(b, &mut scratch.tb);
    let (na, nb) = (scratch.ta.len(), scratch.tb.len());
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut pre = 0usize;
    while pre < na && pre < nb && tok_eq(scratch.ta[pre], scratch.tb[pre], ab, bb) {
        pre += 1;
    }
    let mut suf = 0usize;
    while pre + suf < na
        && pre + suf < nb
        && tok_eq(scratch.ta[na - 1 - suf], scratch.tb[nb - 1 - suf], ab, bb)
    {
        suf += 1;
    }
    let (a0, a1) = (pre, na - suf);
    let (b0, b1) = (pre, nb - suf);
    let (n, m) = (a1 - a0, b1 - b0);
    if (n == 0 && m == 0) || n.saturating_mul(m) > 64_000 {
        return (Vec::new(), Vec::new());
    }
    scratch.ch_a.clear();
    scratch.ch_b.clear();
    if n == 0 {
        push_toks(&mut scratch.ch_b, &scratch.tb[b0..b1]);
    } else if m == 0 {
        push_toks(&mut scratch.ch_a, &scratch.ta[a0..a1]);
    } else {
        scratch.chosen_buf.clear();
        solve_word_diff_span(ab, bb, a0, a1, b0, b1, scratch);
    }
    let total = nws_a + nws_b;
    let changed = scratch
        .ch_a
        .iter()
        .map(|r| non_ws_bytes(&a[r.clone()]))
        .sum::<usize>()
        + scratch
            .ch_b
            .iter()
            .map(|r| non_ws_bytes(&b[r.clone()]))
            .sum::<usize>();
    if total == 0 || changed * 100 > total * 62 {
        return (Vec::new(), Vec::new());
    }
    let ha = normalize_highlights_with(a, &scratch.ch_a, &mut scratch.merged);
    let hb = normalize_highlights_with(b, &scratch.ch_b, &mut scratch.merged);
    (ha, hb)
}

fn solve_word_diff_span(
    ab: &[u8],
    bb: &[u8],
    mut l_a: usize,
    mut r_a: usize,
    mut l_b: usize,
    mut r_b: usize,
    scratch: &mut WordDiffScratch,
) {
    while l_a < r_a && l_b < r_b && tok_eq(scratch.ta[l_a], scratch.tb[l_b], ab, bb) {
        l_a += 1;
        l_b += 1;
    }
    while l_a < r_a && l_b < r_b && tok_eq(scratch.ta[r_a - 1], scratch.tb[r_b - 1], ab, bb) {
        r_a -= 1;
        r_b -= 1;
    }
    let n = r_a - l_a;
    let m = r_b - l_b;
    if n == 0 {
        push_toks(&mut scratch.ch_b, &scratch.tb[l_b..r_b]);
        return;
    }
    if m == 0 {
        push_toks(&mut scratch.ch_a, &scratch.ta[l_a..r_a]);
        return;
    }
    if n == 1 && m == 1 {
        let ra = scratch.ta[l_a];
        let rb = scratch.tb[l_b];
        scratch.ch_a.push(ra.start as usize..ra.end as usize);
        scratch.ch_b.push(rb.start as usize..rb.end as usize);
        return;
    }

    // Patience / unique-anchor O(N + K log K) LIS split com tabela hash aberta de 16 bytes.
    const SPACE_HASH: u64 = FNV1_BYTE[b' ' as usize];
    let skip_space = n > 16 && m > 16;
    let est_items = if skip_space {
        n.max(m) / 2 + 8
    } else {
        n.max(m)
    };
    let cap = (est_items * 2).next_power_of_two().max(16);
    if scratch.ht.len() < cap {
        scratch.ht.resize(cap, HtSlot::default());
    }
    let mask = cap - 1;

    scratch.slot_a.clear();
    scratch.dirty_slots.clear();
    for i in l_a..r_a {
        let t = scratch.ta[i];
        if skip_space && t.hash == SPACE_HASH && t.end - t.start == 1 {
            continue;
        }
        let h = t.hash;
        let mut slot = (h as usize) & mask;
        loop {
            let entry = &mut scratch.ht[slot];
            if entry.pos_a == HT_EMPTY {
                entry.hash = h;
                entry.pos_a = (i + 1) as u32;
                scratch.dirty_slots.push(slot as u32);
                break;
            }
            if entry.hash == h {
                entry.pos_a = HT_DUP;
                break;
            }
            slot = (slot + 1) & mask;
        }
        scratch.slot_a.push((i as u32, slot as u32));
    }

    for j in l_b..r_b {
        let t = scratch.tb[j];
        if skip_space && t.hash == SPACE_HASH && t.end - t.start == 1 {
            continue;
        }
        let h = t.hash;
        let mut slot = (h as usize) & mask;
        loop {
            let entry = &mut scratch.ht[slot];
            if entry.pos_a == HT_EMPTY {
                break;
            }
            if entry.hash == h {
                if entry.pos_a < HT_DUP {
                    entry.pos_b = if entry.pos_b == HT_EMPTY {
                        (j + 1) as u32
                    } else {
                        HT_DUP
                    };
                }
                break;
            }
            slot = (slot + 1) & mask;
        }
    }

    let chosen_base = scratch.chosen_buf.len();
    let mut strictly_inc = true;
    let mut prev_b = 0usize;
    for &(i_u, slot_u) in &scratch.slot_a {
        let i = i_u as usize;
        let entry = scratch.ht[slot_u as usize];
        if entry.pos_a == (i + 1) as u32 && entry.pos_b != HT_EMPTY && entry.pos_b < HT_DUP {
            let ib = (entry.pos_b - 1) as usize;
            let ta = scratch.ta[i];
            let tb = scratch.tb[ib];
            if fast_bytes_eq(
                &ab[ta.start as usize..ta.end as usize],
                &bb[tb.start as usize..tb.end as usize],
            ) {
                if scratch.chosen_buf.len() > chosen_base && ib <= prev_b {
                    strictly_inc = false;
                }
                prev_b = ib;
                scratch.chosen_buf.push((i as u32, ib as u32));
            }
        }
    }
    for s_idx in scratch.dirty_slots.drain(..) {
        scratch.ht[s_idx as usize] = HtSlot::default();
    }

    let k_len = scratch.chosen_buf.len() - chosen_base;
    if k_len > 0 {
        let chosen_len;
        if strictly_inc {
            chosen_len = k_len;
        } else {
            scratch.tails.clear();
            scratch.tail_anchor.clear();
            scratch.prev.clear();
            scratch.prev.resize(k_len, usize::MAX);
            for k in 0..k_len {
                let ib = scratch.chosen_buf[chosen_base + k].1;
                let pos = if scratch.tails.last().is_none_or(|&last| last < ib) {
                    scratch.tails.len()
                } else {
                    scratch.tails.partition_point(|&x| x < ib)
                };
                if pos > 0 {
                    scratch.prev[k] = scratch.tail_anchor[pos - 1];
                }
                if pos == scratch.tails.len() {
                    scratch.tails.push(ib);
                    scratch.tail_anchor.push(k);
                } else {
                    scratch.tails[pos] = ib;
                    scratch.tail_anchor[pos] = k;
                }
            }
            chosen_len = scratch.tail_anchor.len();
            let lis_start = scratch.chosen_buf.len();
            if let Some(&last) = scratch.tail_anchor.last() {
                let mut cur = last;
                while cur != usize::MAX {
                    let item = scratch.chosen_buf[chosen_base + cur];
                    scratch.chosen_buf.push(item);
                    cur = scratch.prev[cur];
                }
                scratch.chosen_buf[lis_start..].reverse();
                scratch.chosen_buf.copy_within(lis_start.., chosen_base);
                scratch.chosen_buf.truncate(chosen_base + chosen_len);
            }
        }
        let mut cur_a = l_a;
        let mut cur_b = l_b;
        for idx in chosen_base..chosen_base + chosen_len {
            let (ia_u, ib_u) = scratch.chosen_buf[idx];
            let (ia, ib) = (ia_u as usize, ib_u as usize);
            push_or_solve_gap(ab, bb, cur_a, ia, cur_b, ib, scratch);
            cur_a = ia + 1;
            cur_b = ib + 1;
        }
        scratch.chosen_buf.truncate(chosen_base);
        push_or_solve_gap(ab, bb, cur_a, r_a, cur_b, r_b, scratch);
        return;
    }

    if n.saturating_mul(m) > 64_000 {
        return;
    }

    // Fallback: 2D LCS DP com comparação rápida por hash u64 + verificação exata.
    let cols = m + 1;
    scratch.dp.clear();
    scratch.dp.resize((n + 1) * cols, 0);
    for i in (0..n).rev() {
        let ti = scratch.ta[l_a + i];
        for j in (0..m).rev() {
            scratch.dp[i * cols + j] = if tok_eq(ti, scratch.tb[l_b + j], ab, bb) {
                scratch.dp[(i + 1) * cols + j + 1] + 1
            } else {
                scratch.dp[(i + 1) * cols + j].max(scratch.dp[i * cols + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if tok_eq(scratch.ta[l_a + i], scratch.tb[l_b + j], ab, bb) {
            i += 1;
            j += 1;
        } else if scratch.dp[(i + 1) * cols + j] >= scratch.dp[i * cols + j + 1] {
            let ra = scratch.ta[l_a + i];
            scratch.ch_a.push(ra.start as usize..ra.end as usize);
            i += 1;
        } else {
            let rb = scratch.tb[l_b + j];
            scratch.ch_b.push(rb.start as usize..rb.end as usize);
            j += 1;
        }
    }
    push_toks(&mut scratch.ch_a, &scratch.ta[l_a + i..r_a]);
    push_toks(&mut scratch.ch_b, &scratch.tb[l_b + j..r_b]);
}

#[inline(always)]
fn trim_range(s: &str, r: &std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
    let slice = &s[r.clone()];
    let lead = slice.len() - slice.trim_start().len();
    let end = slice.trim_end().len();
    (lead < end).then_some((r.start + lead)..(r.start + end))
}

fn normalize_highlights_with(
    s: &str,
    ranges: &[std::ops::Range<usize>],
    merged: &mut Vec<std::ops::Range<usize>>,
) -> Vec<std::ops::Range<usize>> {
    if ranges.is_empty() {
        return Vec::new();
    }
    if ranges.len() == 1 {
        return trim_range(s, &ranges[0]).into_iter().collect();
    }
    merged.clear();
    for r in ranges {
        if let Some(prev) = merged.last_mut()
            && s[prev.end..r.start].chars().all(char::is_whitespace)
        {
            prev.end = r.end;
            continue;
        }
        merged.push(r.clone());
    }
    merged.drain(..).filter_map(|r| trim_range(s, &r)).collect()
}

#[cfg(test)]
pub fn build_hunk_patch(file: &str, lines: &[DiffLine], hunk_start_idx: usize) -> Option<String> {
    build_hunk_patch_with_header(file, &[], lines, hunk_start_idx)
}

pub fn build_hunk_patch_for_diff(file: &str, diff: &Diff, hunk_start_idx: usize) -> Option<String> {
    if diff.untracked {
        return None;
    }
    build_hunk_patch_with_header(file, &diff.header_lines, &diff.lines, hunk_start_idx)
}

fn build_hunk_patch_with_header(
    file: &str,
    header_lines: &[String],
    lines: &[DiffLine],
    hunk_start_idx: usize,
) -> Option<String> {
    let hdr = match lines.get(hunk_start_idx) {
        Some(DiffLine {
            kind: DiffKind::Hunk,
            raw_hunk: Some(h),
            ..
        }) => h,
        _ => return None,
    };
    let has_old_new = header_lines.iter().any(|l| l.starts_with("--- "))
        && header_lines.iter().any(|l| l.starts_with("+++ "));
    let mut patch = if has_old_new {
        let mut s = header_lines.join("\n");
        s.push('\n');
        s
    } else {
        format!("--- a/{file}\n+++ b/{file}\n")
    };
    patch.push_str(hdr);
    patch.push('\n');
    for l in lines.iter().skip(hunk_start_idx + 1) {
        let prefix = match l.kind {
            DiffKind::Hunk => break,
            DiffKind::Add => '+',
            DiffKind::Del => '-',
            DiffKind::Same => ' ',
        };
        patch.push(prefix);
        patch.push_str(&l.text);
        if l.crlf {
            patch.push('\r');
        }
        patch.push('\n');
        if l.no_newline {
            patch.push_str("\\ No newline at end of file\n");
        }
    }
    Some(patch)
}

pub fn git_apply_hunk(dir: &Path, patch: &str, cached: bool, reverse: bool) -> Result<(), String> {
    use std::io::Write;
    let mut args = vec!["apply", "--unidiff-zero"];
    if cached {
        args.push("--cached");
    }
    if reverse {
        args.push("--reverse");
    }
    args.push("-");
    let mut child = git_cmd(dir)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Falha ao executar git apply: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(patch.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Falha no git apply: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(git_output_err(&out, "git apply falhou."))
    }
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
            if target.is_absolute() {
                target.to_path_buf()
            } else {
                d.join(target)
            }
        } else {
            at = d.parent();
            continue;
        };
        return head_name(&std::fs::read_to_string(git_dir.join("HEAD")).ok()?);
    }
    None
}

/// O nome que o arquivo HEAD do git aponta ("ref: refs/heads/main" vira "main").
fn head_name(head: &str) -> Option<String> {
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
    use std::io::BufRead;
    if limit == 0 {
        return Vec::new();
    }
    if let Ok(mut child) = git_cmd(dir)
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        let mut files = Vec::new();
        let mut hit_limit = false;
        let mut read_ok = true;
        if let Some(stdout) = child.stdout.take() {
            let mut reader = std::io::BufReader::new(stdout);
            let mut rec = Vec::with_capacity(128);
            loop {
                rec.clear();
                match reader.read_until(0, &mut rec) {
                    Ok(0) => break,
                    Ok(_) => {
                        if rec.last() == Some(&0) {
                            rec.pop();
                        }
                        if rec.is_empty() {
                            continue;
                        }
                        files.push(String::from_utf8_lossy(&rec).into_owned());
                        if files.len() >= limit {
                            hit_limit = true;
                            break;
                        }
                    }
                    Err(_) => {
                        read_ok = false;
                        break;
                    }
                }
            }
        }
        if hit_limit || !read_ok {
            let _ = child.kill();
            let _ = child.wait();
            if hit_limit {
                return files;
            }
        } else if let Ok(status) = child.wait()
            && status.success()
        {
            return files;
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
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

const NON_ASCII_BIT: u64 = 1 << 63;

const ASCII_MASK_LUT: [u64; 128] = {
    let mut lut = [1u64 << 40; 128];
    let mut b = 0usize;
    while b < 128 {
        let c = b as u8;
        lut[b] = if c >= b'a' && c <= b'z' {
            1u64 << (c - b'a')
        } else if c >= b'A' && c <= b'Z' {
            1u64 << (c - b'A')
        } else if c >= b'0' && c <= b'9' {
            1u64 << (26 + (c - b'0'))
        } else if c == b'_' {
            1u64 << 36
        } else if c == b'-' {
            1u64 << 37
        } else if c == b'.' {
            1u64 << 38
        } else if c == b'/' {
            1u64 << 39
        } else {
            1u64 << 40
        };
        b += 1;
    }
    lut
};

const NON_ASCII_PREFIX: u32 = 0x8080_8080;

#[inline(always)]
fn lower_ascii_query<'a>(
    q: &str,
    stack_buf: &'a mut [u8; 128],
    owned_q: &'a mut String,
) -> Option<&'a [u8]> {
    if q.is_ascii() {
        if q.len() <= stack_buf.len() {
            for (dst, &b) in stack_buf[..q.len()].iter_mut().zip(q.as_bytes()) {
                *dst = b.to_ascii_lowercase();
            }
            Some(&stack_buf[..q.len()])
        } else {
            *owned_q = q.to_ascii_lowercase();
            Some(owned_q.as_bytes())
        }
    } else {
        *owned_q = q.to_lowercase();
        owned_q.is_ascii().then_some(owned_q.as_bytes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileEntry {
    idx: u32,
    len: u32,
    slash: u32,
    off: u32,
    mask: u64,
}

/// Índice pré-ordenado de caminhos do projeto para buscas rápidas de `@mention` e filtro de arquivos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileIndex {
    files: Vec<String>,
    entries: Vec<FileEntry>,
    masks: Vec<u64>,
    name_first4: Vec<u32>,
    arena: Vec<u8>,
}

impl FileIndex {
    pub fn new(files: Vec<String>) -> Self {
        let total_bytes: usize = files.iter().map(String::len).sum();
        let mut entries: Vec<FileEntry> = files
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let mut mask = 0u64;
                let mut slash = 0u32;
                for (pos, &b) in f.as_bytes().iter().enumerate() {
                    if b >= 0x80 {
                        mask = u64::MAX;
                    } else {
                        mask |= ASCII_MASK_LUT[b as usize];
                        if b == b'/' {
                            slash = (pos + 1) as u32;
                        }
                    }
                }
                FileEntry {
                    idx: idx as u32,
                    len: f.len() as u32,
                    slash,
                    off: 0,
                    mask,
                }
            })
            .collect();
        entries.sort_unstable_by(|a, b| {
            a.len
                .cmp(&b.len)
                .then_with(|| files[a.idx as usize].cmp(&files[b.idx as usize]))
        });
        let mut masks = Vec::with_capacity(entries.len());
        let mut name_first4 = Vec::with_capacity(entries.len());
        let mut arena = Vec::with_capacity(total_bytes);
        for e in &mut entries {
            masks.push(e.mask);
            if (e.mask & NON_ASCII_BIT) == 0 {
                let off = arena.len();
                e.off = off as u32;
                arena.extend(
                    files[e.idx as usize]
                        .as_bytes()
                        .iter()
                        .map(u8::to_ascii_lowercase),
                );
                let name = &arena[off + e.slash as usize..];
                let mut p4 = 0u32;
                for (k, &b) in name.iter().take(4).enumerate() {
                    p4 |= (b as u32) << (k * 8);
                }
                name_first4.push(p4);
            } else {
                name_first4.push(NON_ASCII_PREFIX);
            }
        }
        Self {
            files,
            entries,
            masks,
            name_first4,
            arena,
        }
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn match_files(&self, q: &str, n: usize) -> Vec<String> {
        if n == 0 || self.files.is_empty() {
            return Vec::new();
        }
        if q.is_empty() {
            return self
                .entries
                .iter()
                .take(n)
                .map(|e| self.files[e.idx as usize].clone())
                .collect();
        }

        let mut stack_buf = [0u8; 128];
        let mut owned_q = String::new();
        let q_ascii_lower = lower_ascii_query(q, &mut stack_buf, &mut owned_q);

        let mut heap: std::collections::BinaryHeap<(u8, u32, u32)> =
            std::collections::BinaryHeap::with_capacity(n);

        if let Some(q_bytes) = q_ascii_lower {
            let mut q_mask = 0u64;
            for &b in q_bytes {
                q_mask |= ASCII_MASK_LUT[b as usize];
            }
            let mut q_p4 = 0u32;
            let mut q_p4_mask = 0u32;
            for (k, &b) in q_bytes.iter().take(4).enumerate() {
                q_p4 |= (b as u32) << (k * 8);
                q_p4_mask |= 0xFFu32 << (k * 8);
            }
            let q_str = std::str::from_utf8(q_bytes).unwrap_or("");
            let q_len = q_bytes.len();
            let arena = self.arena.as_slice();
            let masks = self.masks.as_slice();
            let entries = self.entries.as_slice();
            let name_first4 = self.name_first4.as_slice();
            let mut pos = 0usize;
            let total = entries.len();
            let mut top_rank = u8::MAX;
            let mut top_len = 0u32;

            while pos < total {
                if top_rank <= 1 {
                    break;
                }
                if (masks[pos] & q_mask) != q_mask {
                    pos += 1;
                    continue;
                }
                let e = entries[pos];
                let max_rank = if heap.len() == n && top_len <= e.len {
                    top_rank - 1
                } else {
                    2
                };
                let rank = if (e.mask & NON_ASCII_BIT) == 0 {
                    let elen = e.len as usize;
                    if elen < q_len {
                        pos += 1;
                        continue;
                    }
                    let off = e.off as usize;
                    let bytes = &arena[off..off + elen];
                    let slash = e.slash as usize;
                    let name = &bytes[slash..];
                    if name.starts_with(q_bytes) {
                        0
                    } else if max_rank >= 1 && lower_contains(name, q_bytes) {
                        1
                    } else if max_rank >= 2
                        && slash > 0
                        && lower_contains(&bytes[..(slash + q_len - 1).min(elen)], q_bytes)
                    {
                        2
                    } else {
                        pos += 1;
                        continue;
                    }
                } else {
                    let f = &self.files[e.idx as usize];
                    let Some(r) = score_non_ascii_path(f, q_str) else {
                        pos += 1;
                        continue;
                    };
                    if r > max_rank {
                        pos += 1;
                        continue;
                    }
                    r
                };
                push_bounded(&mut heap, n, (rank, e.len, pos as u32));
                if heap.len() == n {
                    let &(tr, tl, _) = heap.peek().unwrap();
                    top_rank = tr;
                    top_len = tl;
                }
                pos += 1;
            }

            // Fase rápida quando o heap já está cheio com `top_rank == 1`:
            // só candidatos `rank == 0` (`name.starts_with(q)`) podem vencer se `top_len <= e.len`.
            while pos < total {
                if top_rank == 0 {
                    if top_len < entries[pos].len {
                        break;
                    }
                    if top_len == entries[pos].len {
                        pos += 1;
                        continue;
                    }
                }
                let p4 = name_first4[pos];
                if (p4 & q_p4_mask) != q_p4 && p4 != NON_ASCII_PREFIX {
                    pos += 1;
                    continue;
                }
                let e = entries[pos];
                if (e.mask & q_mask) != q_mask {
                    pos += 1;
                    continue;
                }
                let rank = if (e.mask & NON_ASCII_BIT) == 0 {
                    let elen = e.len as usize;
                    if elen < q_len {
                        pos += 1;
                        continue;
                    }
                    let off = e.off as usize;
                    let name = &arena[off + e.slash as usize..off + elen];
                    if name.starts_with(q_bytes) {
                        0
                    } else {
                        pos += 1;
                        continue;
                    }
                } else {
                    let f = &self.files[e.idx as usize];
                    let Some(r) = score_non_ascii_path(f, q_str) else {
                        pos += 1;
                        continue;
                    };
                    if r > 0 && top_len <= e.len {
                        pos += 1;
                        continue;
                    }
                    r
                };
                push_bounded(&mut heap, n, (rank, e.len, pos as u32));
                let &(tr, tl, _) = heap.peek().unwrap();
                top_rank = tr;
                top_len = tl;
                pos += 1;
            }
        } else {
            for (pos, e) in self.entries.iter().enumerate() {
                if heap.len() == n {
                    let &(top_rank, top_len, _) = heap.peek().unwrap();
                    if top_rank == 0 && top_len < e.len {
                        break;
                    }
                }
                if (e.mask & NON_ASCII_BIT) == 0 {
                    continue;
                }
                let f = &self.files[e.idx as usize];
                let Some(rank) = score_non_ascii_path(f, &owned_q) else {
                    continue;
                };
                push_bounded(&mut heap, n, (rank, e.len, pos as u32));
            }
        }

        heap.into_sorted_vec()
            .into_iter()
            .map(|(_, _, pos)| self.files[self.entries[pos as usize].idx as usize].clone())
            .collect()
    }
}

#[inline]
fn lower_contains(hay: &[u8], needle: &[u8]) -> bool {
    let m = needle.len();
    if m == 0 {
        return true;
    }
    if m > hay.len() {
        return false;
    }
    let first = needle[0];
    let rest = &needle[1..];
    let limit = hay.len() - m;
    let mut i = 0usize;
    while i <= limit {
        if hay[i] == first && &hay[i + 1..i + m] == rest {
            return true;
        }
        i += 1;
    }
    false
}

#[inline]
fn push_bounded<T: Ord>(heap: &mut std::collections::BinaryHeap<T>, limit: usize, item: T) {
    if heap.len() < limit {
        heap.push(item);
    } else if let Some(mut top) = heap.peek_mut()
        && item < *top
    {
        *top = item;
    }
}

fn score_non_ascii_path(f: &str, q_lower: &str) -> Option<u8> {
    let lower = f.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    if name.starts_with(q_lower) {
        Some(0)
    } else if name.contains(q_lower) {
        Some(1)
    } else if lower.contains(q_lower) {
        Some(2)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_parsing_handles_renames_and_untracked() {
        let c = parse_porcelain(" M src/a.rs\n?? novo.txt\nR  velho.rs -> novo.rs\n");
        assert_eq!(c.len(), 3);
        assert_eq!(
            c[0],
            Change {
                code: "M".into(),
                path: "src/a.rs".into(),
                lines: None,
                staged: false,
                unstaged: true,
                untracked: false
            }
        );
        assert_eq!(c[1].code, "??");
        assert!(c[1].untracked && c[1].unstaged && !c[1].staged);
        assert_eq!(c[2].path, "novo.rs");
        assert!(c[2].staged && !c[2].unstaged);
    }

    #[test]
    fn porcelain_distinguishes_staged_unstaged_and_untracked() {
        let c = parse_porcelain("M  a.rs\n M b.rs\nMM c.rs\n?? d.rs\n");
        assert_eq!(c.len(), 4);
        assert_eq!(
            (c[0].staged, c[0].unstaged, c[0].untracked),
            (true, false, false)
        );
        assert_eq!(
            (c[1].staged, c[1].unstaged, c[1].untracked),
            (false, true, false)
        );
        assert_eq!(
            (c[2].staged, c[2].unstaged, c[2].untracked),
            (true, true, false)
        );
        assert_eq!(
            (c[3].staged, c[3].unstaged, c[3].untracked),
            (false, true, true)
        );
    }

    #[test]
    fn numstat_counts_reach_only_the_files_git_counted() {
        let mut c = parse_porcelain(" M src/a.rs\n M img.png\n?? novo.txt\n");
        apply_numstat(&mut c, "12\t3\tsrc/a.rs\n-\t-\timg.png\nlinha quebrada\n");
        assert_eq!(c[0].lines, Some((12, 3)));
        assert_eq!(c[1].lines, None, "binário: o git não conta linhas");
        assert_eq!(
            c[2].lines, None,
            "arquivo fora do git não aparece no numstat"
        );
    }

    #[test]
    fn list_dir_counts_what_the_limit_left_out() {
        let d =
            std::env::temp_dir().join(format!("slim-desktop-ws-many-{}", crate::store::now_ms()));
        std::fs::create_dir_all(&d).unwrap();
        for k in 0..MAX_ENTRIES_PER_DIR + 3 {
            std::fs::write(d.join(format!("f{k:04}.txt")), "").unwrap();
        }
        let (shown, more) = list_dir_counted(&d).unwrap();
        assert_eq!((shown.len(), more), (MAX_ENTRIES_PER_DIR, 3));
        assert_eq!(
            shown[0].name, "f0000.txt",
            "ficam os primeiros pela ordem da lista"
        );
        std::fs::remove_file(d.join("f0000.txt")).unwrap();
        std::fs::remove_file(d.join("f0001.txt")).unwrap();
        std::fs::remove_file(d.join("f0002.txt")).unwrap();
        assert_eq!(
            list_dir_counted(&d).unwrap().1,
            0,
            "no limite exato, nada ficou de fora"
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn list_dir_sorts_dirs_first_and_skips_heavy_folders() {
        let d = std::env::temp_dir().join(format!("slim-desktop-ws-{}", crate::store::now_ms()));
        std::fs::create_dir_all(d.join("zpasta")).unwrap();
        std::fs::create_dir_all(d.join("node_modules")).unwrap();
        std::fs::write(d.join("a.txt"), "oi").unwrap();
        let v = list_dir(&d).unwrap();
        assert_eq!(
            v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["zpasta", "a.txt"]
        );
        assert_eq!(preview_file(&d.join("a.txt")), Ok("oi".to_string()));
        std::fs::write(d.join("b.bin"), [0u8, 1, 2]).unwrap();
        assert!(
            preview_file(&d.join("b.bin"))
                .unwrap_err()
                .contains("binário")
        );
        assert!(preview_file(&d.join("b.bin")).is_err() && preview_file(&d.join("nada")).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn diff_numbers_both_sides_and_skips_the_header() {
        let text = "diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -10,3 +10,4 @@ fn main()\n a\n-b\n+c\n+d\n e\n\\ No newline at end of file\n";
        let d = parse_diff(text).unwrap();
        assert_eq!((d.added, d.removed), (2, 1));
        assert_eq!(
            d.lines[0],
            DiffLine {
                kind: DiffKind::Hunk,
                old: None,
                new: None,
                text: "fn main()".into(),
                raw_hunk: Some("@@ -10,3 +10,4 @@ fn main()".into()),
                highlights: Vec::new(),
                no_newline: false,
                crlf: false,
            }
        );
        let nums: Vec<(Option<u32>, Option<u32>)> =
            d.lines[1..].iter().map(|l| (l.old, l.new)).collect();
        assert_eq!(
            nums,
            vec![
                (Some(10), Some(10)),
                (Some(11), None),
                (None, Some(11)),
                (None, Some(12)),
                (Some(12), Some(13))
            ]
        );
        assert_eq!(d.lines[2].text, "b");
        // Arquivo novo (fora do git): um trecho só, tudo adição a partir da linha 1.
        let d = parse_diff("@@ -0,0 +1,2 @@\n+um\n+dois").unwrap();
        assert_eq!(d.lines[2].new, Some(2));
        assert_eq!(parse_diff("Sem diferenças."), None);
        assert_eq!(parse_diff("Binary files a/x and b/x differ"), None);
    }

    #[test]
    fn build_hunk_patch_reconstructs_valid_unified_diff() {
        let text = "@@ -10,3 +10,4 @@ fn main()\n a\n-b\n+c\n+d\n e\n@@ -30,1 +31,1 @@ fn tail()\n-x\n+y\n";
        let d = parse_diff(text).unwrap();
        let patch0 = build_hunk_patch("src/x.rs", &d.lines, 0).unwrap();
        assert_eq!(
            patch0,
            "--- a/src/x.rs\n+++ b/src/x.rs\n@@ -10,3 +10,4 @@ fn main()\n a\n-b\n+c\n+d\n e\n"
        );
        let patch1 = build_hunk_patch("src/x.rs", &d.lines, 6).unwrap();
        assert_eq!(
            patch1,
            "--- a/src/x.rs\n+++ b/src/x.rs\n@@ -30,1 +31,1 @@ fn tail()\n-x\n+y\n"
        );
        assert_eq!(build_hunk_patch("src/x.rs", &d.lines, 1), None);
    }

    #[test]
    fn head_names_branches_and_detached_commits() {
        assert_eq!(head_name("ref: refs/heads/main\n"), Some("main".into()));
        assert_eq!(head_name("ref: refs/heads/feat/x"), Some("feat/x".into()));
        assert_eq!(
            head_name("ref: refs/remotes/o/y"),
            Some("refs/remotes/o/y".into())
        );
        assert_eq!(
            head_name("0123456789abcdef0123456789abcdef01234567\n"),
            Some("0123456".into())
        );
        assert_eq!(head_name("ref:"), None);
        assert_eq!(head_name("lixo"), None);
        assert_eq!(head_name(""), None);
    }

    #[test]
    fn git_branch_walks_up_and_follows_worktree_links() {
        let root = crate::util::TestDir::new("branch");
        let sub = root.join("repo/app/src");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        std::fs::write(root.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(
            git_branch(&sub),
            Some("main".into()),
            "a pasta do projeto pode ser uma subpasta"
        );
        // Worktree: `.git` é um arquivo que aponta para a pasta de verdade.
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::create_dir_all(root.join("repo/.git/worktrees/wt")).unwrap();
        std::fs::write(
            root.join("repo/.git/worktrees/wt/HEAD"),
            "ref: refs/heads/outro\n",
        )
        .unwrap();
        std::fs::write(root.join("wt/.git"), "gitdir: ../repo/.git/worktrees/wt\n").unwrap();
        assert_eq!(git_branch(&root.join("wt")), Some("outro".into()));
    }

    #[test]
    fn mention_matches_rank_names_before_paths() {
        let files: Vec<String> = [
            "src/app.rs",
            "src/app/providers.rs",
            "docs/mapa.md",
            "Cargo.toml",
            "tests/APP_test.rs",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let idx = FileIndex::new(files);
        assert_eq!(
            idx.match_files("app", 10),
            ["src/app.rs", "tests/APP_test.rs", "src/app/providers.rs"],
            "nome que começa, depois caminho; sem diferenciar maiúsculas"
        );
        assert_eq!(idx.match_files("ma", 10), ["docs/mapa.md"]);
        assert_eq!(
            idx.match_files("", 2),
            ["Cargo.toml", "src/app.rs"],
            "sem busca, os mais curtos (no empate, pelo caminho)"
        );
        assert!(idx.match_files("xyz", 10).is_empty());
        assert!(idx.match_files("a", 0).is_empty());
    }

    #[test]
    fn project_files_outside_git_skip_hidden_and_build_folders() {
        let root = crate::util::TestDir::new("arquivos");
        for d in ["src", "target/debug", ".hidden", "node_modules/x"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [
            "src/a.rs",
            "README.md",
            "target/debug/b",
            ".hidden/c",
            "node_modules/x/d.js",
            ".env",
        ] {
            std::fs::write(root.join(f), "").unwrap();
        }
        let mut got = project_files(&root, 100);
        got.sort();
        assert_eq!(got, ["README.md", "src/a.rs"]);
        assert_eq!(project_files(&root, 1).len(), 1, "o limite vale");
    }

    fn hl_slices(l: &DiffLine) -> Vec<&str> {
        l.highlights
            .iter()
            .map(|r| {
                assert!(l.text.is_char_boundary(r.start) && l.text.is_char_boundary(r.end));
                &l.text[r.clone()]
            })
            .collect()
    }

    #[test]
    fn word_diff_highlights_single_hunk_cases() {
        let cases: &[(&str, &[&str], &[&str])] = &[
            // Renomeação de palavra única
            (
                "@@ -1,1 +1,1 @@\n-let count = items.len();\n+let total = items.len();\n",
                &["count"],
                &["total"],
            ),
            // Múltiplos tokens alterados
            (
                "@@ -1,1 +1,1 @@\n-fn run(alpha: u32, beta: u32) -> bool {\n+fn run(gamma: u32, delta: i64) -> bool {\n",
                &["alpha", "beta", "u32"],
                &["gamma", "delta", "i64"],
            ),
            // Mesclagem de espaços entre tokens alterados
            (
                "@@ -1,1 +1,1 @@\n-const MSG: &str = \"hello old world today\";\n+const MSG: &str = \"hello brand new world today\";\n",
                &["old"],
                &["brand new"],
            ),
            // Reescrita completa acima do limite suprime highlights
            (
                "@@ -1,1 +1,1 @@\n-fn calcular_imposto(valor: f64) -> f64 { valor * 0.15 }\n+println!(\"arquivo salvo com sucesso\");\n",
                &[],
                &[],
            ),
            // Fronteiras UTF-8 em texto acentuado
            (
                "@@ -1,1 +1,1 @@\n-let título = \"ação inicial na revisão\";\n+let título = \"edição final na revisão\";\n",
                &["ação inicial"],
                &["edição final"],
            ),
        ];
        for (diff, want_del, want_add) in cases {
            let d = parse_diff(diff).unwrap();
            assert_eq!(hl_slices(&d.lines[1]), *want_del, "del: {diff}");
            assert_eq!(hl_slices(&d.lines[2]), *want_add, "add: {diff}");
        }
    }

    #[test]
    fn word_diff_handles_multi_hunk_and_unequal_del_add_runs() {
        let diff = "\
@@ -1,3 +1,4 @@ fn first()
 ctx
-let x = old_name(1);
-let y = keep_me(2);
+let x = new_name(1);
+let y = keep_me(3);
+let extra = added_line();
@@ -20,2 +21,2 @@ fn second()
-return Err(\"falhou\");
+return Ok(\"passou\");
";
        let d = parse_diff(diff).unwrap();
        // Hunk 1: 2 Del paired with first 2 Add; 3rd Add has no Del partner.
        assert_eq!(hl_slices(&d.lines[2]), vec!["old_name"]);
        assert_eq!(hl_slices(&d.lines[4]), vec!["new_name"]);
        assert_eq!(hl_slices(&d.lines[3]), vec!["2"]);
        assert_eq!(hl_slices(&d.lines[5]), vec!["3"]);
        assert!(d.lines[6].highlights.is_empty());
        // Hunk 2: Err/falhou -> Ok/passou.
        assert_eq!(hl_slices(&d.lines[8]), vec!["Err", "falhou"]);
        assert_eq!(hl_slices(&d.lines[9]), vec!["Ok", "passou"]);
    }

    #[test]
    fn parse_diff_and_hunk_patch_preserve_no_newline_marker() {
        let raw = "\
@@ -1,2 +1,2 @@
 linha1
-sem_quebra_antiga
\\ No newline at end of file
+sem_quebra_nova
\\ No newline at end of file
";
        let d = parse_diff(raw).unwrap();
        assert_eq!(d.lines.len(), 4);
        assert!(d.lines[2].no_newline);
        assert!(d.lines[3].no_newline);
        let patch = build_hunk_patch("arq.txt", &d.lines, 0).unwrap();
        assert!(
            patch.contains("-sem_quebra_antiga\n\\ No newline at end of file\n"),
            "patch perdeu marcador na linha removida:\n{patch}"
        );
        assert!(
            patch.contains("+sem_quebra_nova\n\\ No newline at end of file\n"),
            "patch perdeu marcador na linha adicionada:\n{patch}"
        );
    }

    #[test]
    fn parse_porcelain_handles_arrow_in_untracked_and_ignores_branch_header() {
        let raw = "\
## main...origin/main [ahead 1]
?? draft -> important.txt
R  old.rs -> new.rs
 M arrow -> modified.txt
";
        let changes = parse_porcelain(raw);
        assert_eq!(
            changes.len(),
            3,
            "cabeçalho ## deve ser ignorado: {changes:?}"
        );
        assert_eq!(changes[0].path, "draft -> important.txt");
        assert!(changes[0].untracked);
        assert_eq!(changes[1].path, "new.rs");
        assert!(changes[1].staged);
        assert_eq!(changes[2].path, "arrow -> modified.txt");
        assert!(changes[2].unstaged);
    }

    #[test]
    fn parse_diff_and_build_hunk_patch_preserve_crlf() {
        let raw = "@@ -1,3 +1,3 @@\n ctx\r\n-old\r\n+new\r\n ctx2\r\n";
        let d = parse_diff(raw).unwrap();
        assert!(!d.lines[0].crlf);
        for l in &d.lines[1..] {
            assert!(!l.text.contains('\r'), "texto de UI não deve conter \\r");
            assert!(l.crlf, "linha de conteúdo CRLF deve preservar crlf=true");
        }
        let patch = build_hunk_patch("f.txt", &d.lines, 0).unwrap();
        assert_eq!(
            patch,
            "--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,3 @@\n ctx\r\n-old\r\n+new\r\n ctx2\r\n"
        );
    }

    #[test]
    fn git_apply_hunk_round_trips_crlf_file() {
        let root = crate::util::TestDir::new("crlf-hunk");
        let git = |args: &[&str]| {
            let out = git_cmd(&root).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} falhou: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "commit.gpgsign", "false"]);

        let path = root.join("f.txt");
        let orig = b"one\r\ntwo\r\nthree\r\n";
        std::fs::write(&path, orig).unwrap();
        git(&["add", "f.txt"]);
        git(&["commit", "-q", "-m", "init"]);

        std::fs::write(&path, b"one\r\ntwo_mod\r\nthree\r\n").unwrap();
        let raw_unstaged = git_diff_mode(&root, "f.txt", false);
        let d_unstaged = parse_diff(&raw_unstaged).unwrap();
        let patch = build_hunk_patch("f.txt", &d_unstaged.lines, 0).unwrap();

        assert_eq!(git_apply_hunk(&root, &patch, true, false), Ok(()));
        let raw_staged = git_diff_mode(&root, "f.txt", true);
        let d_staged = parse_diff(&raw_staged).unwrap();
        let staged_patch = build_hunk_patch("f.txt", &d_staged.lines, 0).unwrap();
        assert_eq!(git_apply_hunk(&root, &staged_patch, true, true), Ok(()));

        assert_eq!(git_apply_hunk(&root, &patch, false, true), Ok(()));
        assert_eq!(std::fs::read(&path).unwrap(), orig);
    }

    #[test]
    fn parse_diff_strips_clip_omitted_footer_and_disables_last_hunk() {
        let mut raw = String::from(
            "@@ -1,2 +1,2 @@ fn first()\n-old1\n+new1\n@@ -100,4000 +100,4000 @@ fn huge()\n",
        );
        let filler = "+linha suficientemente longa para ultrapassar o limite MAX_PREVIEW no diff\n";
        while raw.len() <= MAX_PREVIEW + 1024 {
            raw.push_str(filler);
        }
        let clipped = nonempty_clip(&raw).unwrap();
        assert!(clipped.contains("caracteres omitidos"));

        let d = parse_diff(&clipped).unwrap();
        assert!(d.truncated);
        assert!(
            !d.lines
                .iter()
                .any(|l| l.text.contains("caracteres omitidos")),
            "aviso de truncamento não pode virar DiffLine"
        );
        assert!(d.lines[0].raw_hunk.is_some());
        assert!(build_hunk_patch("f.rs", &d.lines, 0).is_some());

        let last_hunk_idx = d
            .lines
            .iter()
            .rposition(|l| l.kind == DiffKind::Hunk)
            .unwrap();
        assert!(last_hunk_idx > 0);
        assert!(d.lines[last_hunk_idx].raw_hunk.is_none());
        assert_eq!(build_hunk_patch("f.rs", &d.lines, last_hunk_idx), None);
    }

    fn init_test_git_repo(name: &str) -> crate::util::TestDir {
        let root = crate::util::TestDir::new(name);
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "test@example.com"],
            &["config", "user.name", "Test"],
            &["config", "core.autocrlf", "false"],
            &["config", "commit.gpgsign", "false"],
        ] {
            let out = git_cmd(&root).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} falhou: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }
        root
    }

    #[test]
    fn untracked_diff_disables_hunk_actions_and_handles_large_file_truncation() {
        let root = init_test_git_repo("untracked-diff");
        std::fs::write(root.join("notes.txt"), "hello\nworld\n").unwrap();

        let d = git_diff_mode_parsed(&root, "notes.txt", false).unwrap();
        assert!(d.untracked);
        assert!(!d.truncated);
        assert!(d.lines.iter().all(|l| l.raw_hunk.is_none()));
        assert_eq!(build_hunk_patch_for_diff("notes.txt", &d, 0), None);
        assert_eq!(
            std::fs::read_to_string(root.join("notes.txt")).unwrap(),
            "hello\nworld\n"
        );

        let mut big = String::new();
        let line = "ação grande para ultrapassar o limite de pré-visualização\n";
        while big.len() <= MAX_PREVIEW + 1024 {
            big.push_str(line);
        }
        std::fs::write(root.join("big.txt"), &big).unwrap();

        assert!(
            preview_file(&root.join("big.txt"))
                .unwrap()
                .contains("arquivo cortado na pré-visualização")
        );

        let parsed_big = git_diff_mode_parsed(&root, "big.txt", false).unwrap();
        assert!(parsed_big.untracked);
        assert!(parsed_big.truncated);
        assert!(parsed_big.lines.iter().all(|l| l.raw_hunk.is_none()));
        assert!(
            !parsed_big
                .lines
                .iter()
                .any(|l| l.text.contains("arquivo cortado na pré-visualização")
                    || l.text.contains("caracteres omitidos"))
        );

        let raw_big = git_diff_mode(&root, "big.txt", false);
        let parsed_raw = parse_diff(&raw_big).unwrap();
        assert!(parsed_raw.truncated);
        assert!(parsed_raw.lines.iter().all(|l| l.raw_hunk.is_none()));
        assert!(
            !parsed_raw
                .lines
                .iter()
                .any(|l| l.text.contains("arquivo cortado na pré-visualização")
                    || l.text.contains("caracteres omitidos"))
        );
    }

    #[test]
    fn build_hunk_patch_for_diff_handles_staged_new_and_deleted_tracked_files() {
        let root = init_test_git_repo("new-del-hunk");
        let run_git = |args: &[&str]| {
            let out = git_cmd(&root).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} falhou: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        std::fs::write(root.join("old.rs"), "fn old() {}\n").unwrap();
        run_git(&["add", "old.rs"]);
        run_git(&["commit", "-q", "-m", "init"]);

        // 1) Arquivo novo preparado (A): Unstage deve remover do índice sem zerar nem perder conteúdo.
        std::fs::write(root.join("new.rs"), "fn added() {}\n").unwrap();
        run_git(&["add", "new.rs"]);
        let d_new = git_diff_mode_parsed(&root, "new.rs", true).unwrap();
        assert!(!d_new.untracked);
        let patch_new = build_hunk_patch_for_diff("new.rs", &d_new, 0).unwrap();
        assert_eq!(git_apply_hunk(&root, &patch_new, true, true), Ok(()));
        let st_new = git_status(&root).unwrap();
        let entry_new = st_new.iter().find(|c| c.path == "new.rs").unwrap();
        assert!(entry_new.untracked);
        assert!(!entry_new.staged);
        assert_eq!(
            std::fs::read_to_string(root.join("new.rs")).unwrap(),
            "fn added() {}\n"
        );

        // 2) Arquivo rastreado removido ( D): Revert restaura no disco; Stage marca D ; Unstage volta a  D.
        std::fs::remove_file(root.join("old.rs")).unwrap();
        let d_del = git_diff_mode_parsed(&root, "old.rs", false).unwrap();
        let patch_del = build_hunk_patch_for_diff("old.rs", &d_del, 0).unwrap();
        assert_eq!(git_apply_hunk(&root, &patch_del, false, true), Ok(()));
        assert_eq!(
            std::fs::read_to_string(root.join("old.rs")).unwrap(),
            "fn old() {}\n"
        );

        std::fs::remove_file(root.join("old.rs")).unwrap();
        assert_eq!(git_apply_hunk(&root, &patch_del, true, false), Ok(()));
        let st_staged_del = git_status_changes(&root).unwrap();
        let entry_del = st_staged_del.iter().find(|c| c.path == "old.rs").unwrap();
        assert_eq!(entry_del.code, "D");
        assert!(entry_del.staged);
        assert!(!entry_del.unstaged);

        let d_staged_del = git_diff_mode_parsed(&root, "old.rs", true).unwrap();
        let patch_staged_del = build_hunk_patch_for_diff("old.rs", &d_staged_del, 0).unwrap();
        assert_eq!(git_apply_hunk(&root, &patch_staged_del, true, true), Ok(()));
        let st_unstaged_del = git_status_changes(&root).unwrap();
        let entry_del_after = st_unstaged_del.iter().find(|c| c.path == "old.rs").unwrap();
        assert_eq!(entry_del_after.code, "D");
        assert!(!entry_del_after.staged);
        assert!(entry_del_after.unstaged);
    }

    fn prop_diff_line_text(r: &mut crate::prop_harness::PropRng, max_frags: usize) -> String {
        const FRAGS: &[&str] = &[
            "a", "Z", "0", "_", "-", " ", "\t", ".", ":", "/", "=", "(", ")", "{", "}", "á", "é",
            "ç", "ã", "ô", "İ", "ß", "🚀", "🔧", "中",
        ];
        let count = r.usize(max_frags.saturating_add(1));
        let mut out = String::new();
        for _ in 0..count {
            out.push_str(r.pick(FRAGS));
        }
        out
    }

    fn prop_run_git(dir: &Path, args: &[&str]) -> Result<String, String> {
        let out = git_cmd(dir)
            .args(args)
            .output()
            .map_err(|e| format!("git {args:?} spawn failed: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).to_string())
        } else {
            Err(format!(
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    #[derive(Clone, Debug)]
    struct PropHunkLine {
        kind: DiffKind,
        text: String,
        crlf: bool,
        no_newline: bool,
    }

    #[derive(Clone, Debug)]
    struct PropHunk {
        old_start: u32,
        new_start: u32,
        ctx: String,
        lines: Vec<PropHunkLine>,
    }

    fn render_prop_hunk(h: &PropHunk) -> String {
        let old_count = h
            .lines
            .iter()
            .filter(|l| matches!(l.kind, DiffKind::Del | DiffKind::Same))
            .count();
        let new_count = h
            .lines
            .iter()
            .filter(|l| matches!(l.kind, DiffKind::Add | DiffKind::Same))
            .count();
        let mut s = if h.ctx.is_empty() {
            format!(
                "@@ -{},{} +{},{} @@\n",
                h.old_start, old_count, h.new_start, new_count
            )
        } else {
            format!(
                "@@ -{},{} +{},{} @@ {}\n",
                h.old_start, old_count, h.new_start, new_count, h.ctx
            )
        };
        for l in &h.lines {
            let prefix = match l.kind {
                DiffKind::Add => '+',
                DiffKind::Del => '-',
                DiffKind::Same => ' ',
                DiffKind::Hunk => continue,
            };
            s.push(prefix);
            s.push_str(&l.text);
            if l.crlf {
                s.push('\r');
            }
            s.push('\n');
            if l.no_newline {
                s.push_str("\\ No newline at end of file\n");
            }
        }
        s
    }

    #[test]
    fn prop_r2_z3_1_parse_diff_and_hunk_patch_preserve_crlf() {
        use crate::prop_harness::{check, check_no_shrink, shrink_vec};

        // 1. Propriedade pura: parse_diff + build_hunk_patch_for_diff preservam CRLF/LF por linha
        // sem vazar '\r' para DiffLine.text, mantendo word-diff UTF-8 seguro e round-trip fiel.
        check(
            "prop_r2_z3_1_pure",
            128,
            |r| {
                let file = r.rel_path(3);
                let num_hunks = r.range(1, 3);
                let mut hunks = Vec::with_capacity(num_hunks);
                let mut old_cursor = 1u32;
                let mut new_cursor = 1u32;
                for _ in 0..num_hunks {
                    let n_lines = r.range(1, 8);
                    let default_crlf = r.bool();
                    let mixed_crlf = r.usize(4) == 0;
                    let mut lines = Vec::with_capacity(n_lines);
                    for idx in 0..n_lines {
                        let kind = match r.usize(3) {
                            0 => DiffKind::Same,
                            1 => DiffKind::Del,
                            _ => DiffKind::Add,
                        };
                        let crlf = if mixed_crlf { r.bool() } else { default_crlf };
                        let no_newline = !crlf && idx + 1 == n_lines && r.usize(5) == 0;
                        lines.push(PropHunkLine {
                            kind,
                            text: prop_diff_line_text(r, 10),
                            crlf,
                            no_newline,
                        });
                    }
                    let ctx = if r.bool() { r.ident(8) } else { String::new() };
                    hunks.push(PropHunk {
                        old_start: old_cursor,
                        new_start: new_cursor,
                        ctx,
                        lines,
                    });
                    old_cursor += 20;
                    new_cursor += 20;
                }
                (file, hunks)
            },
            |(file, hunks)| {
                shrink_vec(hunks)
                    .into_iter()
                    .filter(|nh| !nh.is_empty())
                    .map(|nh| (file.clone(), nh))
                    .collect()
            },
            |(file, hunks)| {
                let mut raw = format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n");
                for h in hunks {
                    raw.push_str(&render_prop_hunk(h));
                }
                let d = parse_diff(&raw).ok_or_else(|| format!("parse_diff failed on:\n{raw}"))?;
                if d.truncated {
                    return Err("non-clipped diff marked truncated".into());
                }
                let expected_len: usize = hunks.iter().map(|h| 1 + h.lines.len()).sum();
                if d.lines.len() != expected_len {
                    return Err(format!(
                        "line count mismatch: got {} vs expected {expected_len}",
                        d.lines.len()
                    ));
                }

                let mut cursor = 0usize;
                for (h_idx, h) in hunks.iter().enumerate() {
                    let hunk_line_idx = cursor;
                    let hdr = &d.lines[hunk_line_idx];
                    if hdr.kind != DiffKind::Hunk || hdr.crlf || hdr.raw_hunk.is_none() {
                        return Err(format!("invalid hunk header at {h_idx}: {hdr:?}"));
                    }
                    cursor += 1;

                    for expected in &h.lines {
                        let got = &d.lines[cursor];
                        cursor += 1;
                        if got.text.contains('\r') || got.text.contains('\n') {
                            return Err(format!("UI text leaked CR/LF: {:?}", got.text));
                        }
                        if got.kind != expected.kind
                            || got.text != expected.text
                            || got.crlf != expected.crlf
                            || got.no_newline != expected.no_newline
                        {
                            return Err(format!(
                                "parsed line mismatch: got={got:?}, expected={expected:?}"
                            ));
                        }
                        for hl in &got.highlights {
                            if hl.start > hl.end
                                || hl.end > got.text.len()
                                || !got.text.is_char_boundary(hl.start)
                                || !got.text.is_char_boundary(hl.end)
                            {
                                return Err(format!(
                                    "invalid UTF-8 highlight {hl:?} in {:?}",
                                    got.text
                                ));
                            }
                        }
                    }

                    let patch =
                        build_hunk_patch_for_diff(file, &d, hunk_line_idx).ok_or_else(|| {
                            format!("build_hunk_patch_for_diff None at {hunk_line_idx}")
                        })?;
                    let reparsed = parse_diff(&patch)
                        .ok_or_else(|| format!("re-parse failed for patch:\n{patch}"))?;
                    if reparsed.lines.len() != 1 + h.lines.len() {
                        return Err(format!(
                            "reparsed hunk len {} != {}",
                            reparsed.lines.len(),
                            1 + h.lines.len()
                        ));
                    }
                    for (got, expected) in reparsed.lines[1..].iter().zip(h.lines.iter()) {
                        if got.kind != expected.kind
                            || got.text != expected.text
                            || got.crlf != expected.crlf
                            || got.no_newline != expected.no_newline
                        {
                            return Err(format!(
                                "patch round-trip lost line properties: got={got:?}, expected={expected:?}"
                            ));
                        }
                    }
                }
                Ok(())
            },
        );

        // 2. Round-trip real com `git_apply_hunk` (stage -> unstage -> revert) em arquivos CRLF multi-hunk.
        let root = init_test_git_repo("prop-r2-z3-1-git");
        let seq = std::cell::Cell::new(0usize);
        check_no_shrink(
            "prop_r2_z3_1_git",
            4,
            |r| {
                let idx = seq.get();
                seq.set(idx + 1);
                let file = format!("crlf_{idx}.txt");
                let total_lines = r.range(12, 22);
                let orig_lines: Vec<String> = (0..total_lines)
                    .map(|i| format!("L{i}: {}", prop_diff_line_text(r, 8)))
                    .collect();
                let (two_hunks, pick_second) = match idx {
                    0 => (false, false),
                    1 => (true, false),
                    2 => (true, true),
                    _ => {
                        let two = r.bool();
                        (two, two && r.bool())
                    }
                };
                let mod_top = prop_diff_line_text(r, 8);
                let mod_bot = prop_diff_line_text(r, 8);
                (file, orig_lines, two_hunks, mod_top, mod_bot, pick_second)
            },
            |(file, orig_lines, two_hunks, mod_top, mod_bot, pick_second)| {
                let path = root.join(file);
                let mut orig_str = orig_lines.join("\r\n");
                orig_str.push_str("\r\n");
                std::fs::write(&path, orig_str.as_bytes()).map_err(|e| e.to_string())?;
                prop_run_git(&root, &["add", "--", file])?;
                prop_run_git(&root, &["commit", "-q", "-m", "seed"])?;

                let mut mod_lines = orig_lines.clone();
                mod_lines[1] = format!("MOD1: {mod_top}");
                if *two_hunks {
                    let bot = mod_lines.len() - 2;
                    mod_lines[bot] = format!("MOD2: {mod_bot}");
                }
                let mut mod_str = mod_lines.join("\r\n");
                mod_str.push_str("\r\n");
                std::fs::write(&path, mod_str.as_bytes()).map_err(|e| e.to_string())?;

                let d_unstaged = git_diff_mode_parsed(&root, file, false)?;
                for l in &d_unstaged.lines {
                    if l.text.contains('\r') {
                        return Err(format!("UI DiffLine.text contains CR: {:?}", l.text));
                    }
                    if l.kind != DiffKind::Hunk && !l.crlf {
                        return Err(format!("CRLF line lost crlf=true: {l:?}"));
                    }
                }
                let hunk_indices: Vec<usize> = d_unstaged
                    .lines
                    .iter()
                    .enumerate()
                    .filter_map(|(i, l)| (l.kind == DiffKind::Hunk).then_some(i))
                    .collect();
                let want_hunks = if *two_hunks { 2 } else { 1 };
                if hunk_indices.len() != want_hunks {
                    return Err(format!(
                        "expected {want_hunks} hunks, got {}",
                        hunk_indices.len()
                    ));
                }
                let chosen = hunk_indices[usize::from(*pick_second)];
                let patch = build_hunk_patch_for_diff(file, &d_unstaged, chosen)
                    .ok_or_else(|| "missing hunk patch".to_string())?;

                // Stage -> Unstage -> Revert (e reverte eventual 2º hunk para restaurar bytes originais).
                git_apply_hunk(&root, &patch, true, false)?;
                let d_staged = git_diff_mode_parsed(&root, file, true)?;
                let staged_patch = build_hunk_patch_for_diff(file, &d_staged, 0)
                    .ok_or_else(|| "missing staged hunk patch".to_string())?;
                git_apply_hunk(&root, &staged_patch, true, true)?;
                if git_diff_mode_parsed(&root, file, true) != Err(NO_DIFF.into()) {
                    return Err("staged diff remained non-empty after unstage".into());
                }
                git_apply_hunk(&root, &patch, false, true)?;

                if *two_hunks {
                    let d_rem = git_diff_mode_parsed(&root, file, false)?;
                    let rem_patch = build_hunk_patch_for_diff(file, &d_rem, 0)
                        .ok_or_else(|| "missing remaining hunk patch".to_string())?;
                    git_apply_hunk(&root, &rem_patch, false, true)?;
                }

                let final_bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                if final_bytes != orig_str.as_bytes() {
                    return Err("CRLF bytes diverged after hunk stage/unstage/revert".into());
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_r2_z3_2_clipped_diff_strips_omitted_footer_and_disables_last_hunk() {
        use crate::prop_harness::check;

        // 1. Diffs acima de MAX_PREVIEW cortados em fronteira aleatória (inclusive meio de linha/UTF-8).
        check(
            "prop_r2_z3_2_clipped",
            64,
            |r| {
                let early_hunks = r.range(0, 3);
                let crlf = r.bool();
                let extra_bytes = r.range(1, 2048);
                let line_variant = r.usize(5);
                let early_texts: Vec<String> = (0..early_hunks)
                    .map(|_| prop_diff_line_text(r, 6))
                    .collect();
                (early_texts, crlf, extra_bytes, line_variant)
            },
            |(early_texts, crlf, extra_bytes, line_variant)| {
                let mut out = Vec::new();
                if *extra_bytes > 64 {
                    out.push((early_texts.clone(), *crlf, 1usize, *line_variant));
                }
                if !early_texts.is_empty() {
                    out.push((Vec::new(), *crlf, *extra_bytes, *line_variant));
                }
                out
            },
            |(early_texts, crlf, extra_bytes, line_variant)| {
                let eol = if *crlf { "\r\n" } else { "\n" };
                let mut raw = String::from("diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n");
                for (i, t) in early_texts.iter().enumerate() {
                    let ln = (i + 1) * 10;
                    raw.push_str(&format!(
                        "@@ -{ln},2 +{ln},2 @@ fn h{i}(){eol} ctx_{t}{eol}-old_{t}{eol}+new_{t}{eol}"
                    ));
                }
                let last_ln = 500;
                raw.push_str(&format!(
                    "@@ -{last_ln},4000 +{last_ln},4000 @@ fn tail(){eol}"
                ));
                let fillers = [
                    "+ação grande com UTF-8 🚀 e texto suficientemente longo para cortar no meio",
                    "-linha removida com acentuação éçãô e código alpha_beta_gamma_1234567890",
                    " contexto estável 中文字体 com largura variável para testar fronteiras",
                    "+short_utf8_🚀_end",
                    "+x",
                ];
                let mut k = *line_variant;
                while raw.len() <= MAX_PREVIEW + *extra_bytes {
                    raw.push_str(fillers[k % fillers.len()]);
                    raw.push_str(eol);
                    k += 1;
                }

                let clipped =
                    nonempty_clip(&raw).ok_or_else(|| "nonempty_clip None".to_string())?;
                if !clipped.ends_with(" caracteres omitidos)") {
                    return Err("clipped diff missing omitted footer".into());
                }

                let cut_end = crate::text_util::floor_char_boundary(&raw, MAX_PREVIEW);
                let prefix_before_footer = &raw[..cut_end];
                let complete_prefix = prefix_before_footer
                    .rfind('\n')
                    .map_or("", |pos| &prefix_before_footer[..=pos]);
                let oracle = parse_diff(complete_prefix)
                    .ok_or_else(|| "oracle parse_diff failed".to_string())?;

                let d = parse_diff(&clipped)
                    .ok_or_else(|| "parse_diff(clipped) returned None".to_string())?;
                if !d.truncated {
                    return Err("d.truncated must be true".into());
                }
                if d.lines
                    .iter()
                    .any(|l| l.text.contains("caracteres omitidos") || l.text.contains("… ("))
                {
                    return Err("truncation notice leaked into DiffLine".into());
                }
                if (d.added, d.removed) != (oracle.added, oracle.removed)
                    || d.lines.len() != oracle.lines.len()
                {
                    return Err(format!(
                        "parsed lines diverged from complete-line oracle: got {} vs {}",
                        d.lines.len(),
                        oracle.lines.len()
                    ));
                }

                let hunk_positions: Vec<usize> = d
                    .lines
                    .iter()
                    .enumerate()
                    .filter_map(|(i, l)| (l.kind == DiffKind::Hunk).then_some(i))
                    .collect();
                let last_hunk_idx = *hunk_positions
                    .last()
                    .ok_or_else(|| "missing last hunk".to_string())?;
                for &idx in &hunk_positions {
                    if idx == last_hunk_idx {
                        if d.lines[idx].raw_hunk.is_some()
                            || build_hunk_patch_for_diff("f.rs", &d, idx).is_some()
                        {
                            return Err("truncated trailing hunk remained patchable".into());
                        }
                    } else if d.lines[idx].raw_hunk != oracle.lines[idx].raw_hunk
                        || build_hunk_patch_for_diff("f.rs", &d, idx).is_none()
                    {
                        return Err(format!("earlier complete hunk {idx} became unpatchable"));
                    }
                }
                for (i, (got, exp)) in d.lines.iter().zip(oracle.lines.iter()).enumerate() {
                    if i == last_hunk_idx {
                        continue;
                    }
                    if got != exp {
                        return Err(format!("line {i} diverged: got={got:?}, exp={exp:?}"));
                    }
                }
                Ok(())
            },
        );

        // 2. Sufixos parecidos com o aviso (sem dígitos ou sem prefixo "\n… (") não ativam truncamento falso.
        check(
            "prop_r2_z3_2_non_footer",
            64,
            |r| {
                let fake_suffix = *r.pick(&[
                    "… (abc caracteres omitidos)",
                    "… ( caracteres omitidos)",
                    "texto caracteres omitidos)",
                    "… (12 caracteres omitidos",
                ]);
                (r.rel_path(2), fake_suffix.to_string(), r.bool())
            },
            |_| Vec::new(),
            |(file, fake_suffix, crlf)| {
                let eol = if *crlf { "\r\n" } else { "\n" };
                let raw = format!(
                    "--- a/{file}\n+++ b/{file}\n@@ -1,1 +1,2 @@{eol} keep{eol}+{fake_suffix}{eol}"
                );
                let d = parse_diff(&raw).ok_or_else(|| "parse_diff failed".to_string())?;
                if d.truncated {
                    return Err(format!("false truncated=true on suffix {fake_suffix:?}"));
                }
                if d.lines[0].raw_hunk.is_none() || build_hunk_patch_for_diff(file, &d, 0).is_none()
                {
                    return Err("valid hunk disabled on non-truncated diff".into());
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_r3_z3_1_untracked_diff_disables_hunk_actions_and_truncates_cleanly() {
        use crate::prop_harness::check_no_shrink;

        let root = init_test_git_repo("prop-r3-z3-1");
        std::fs::write(root.join("tracked.txt"), "seed\n").unwrap();
        prop_run_git(&root, &["add", "tracked.txt"]).unwrap();
        prop_run_git(&root, &["commit", "-q", "-m", "init"]).unwrap();

        let seq = std::cell::Cell::new(0usize);
        check_no_shrink(
            "prop_r3_z3_1",
            8,
            |r| {
                let idx = seq.get();
                seq.set(idx + 1);
                let nested = r.bool();
                let rel = if nested {
                    format!("sub_{idx}/untracked_{idx}.txt")
                } else {
                    format!("untracked_{idx}.txt")
                };
                let mode = if idx < 4 { idx } else { r.usize(4) };
                let crlf = r.bool();
                let trailing_nl = r.bool();
                let extra = r.range(1, 1024);
                let small_lines: Vec<String> = (0..r.range(1, 16))
                    .map(|_| prop_diff_line_text(r, 8))
                    .collect();
                (rel, mode, crlf, trailing_nl, extra, small_lines)
            },
            |(rel, mode, crlf, trailing_nl, extra, small_lines)| {
                let eol = if *crlf { "\r\n" } else { "\n" };
                let content = match *mode {
                    0 => String::new(),
                    1 => {
                        let mut s = small_lines.join(eol);
                        if *trailing_nl && !s.is_empty() {
                            s.push_str(eol);
                        }
                        s
                    }
                    2 => {
                        // Ultrapassa MAX_PREVIEW com caracteres UTF-8 multibyte na fronteira.
                        let mut s = String::new();
                        let chunk = "ação-éçãô-🚀-中-linha-de-teste";
                        while s.len() <= MAX_PREVIEW + *extra {
                            s.push_str(chunk);
                            if s.len() + 32 >= MAX_PREVIEW && s.len() < MAX_PREVIEW {
                                // Empurra multibyte para cruzar exatamente MAX_PREVIEW.
                                s.push_str("é🚀");
                            }
                            s.push_str(eol);
                        }
                        if !*trailing_nl && s.ends_with(eol) {
                            s.truncate(s.len() - eol.len());
                        }
                        s
                    }
                    _ => {
                        // Única linha gigante (> MAX_PREVIEW) sem '\n' dentro dos primeiros MAX_PREVIEW bytes.
                        let mut s = String::new();
                        while s.len() <= MAX_PREVIEW + *extra {
                            s.push_str("abcé🚀");
                        }
                        s
                    }
                };

                let full = root.join(rel);
                if let Some(parent) = full.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&full, content.as_bytes()).map_err(|e| e.to_string())?;

                let res = (|| -> Result<(), String> {
                    let d = git_diff_mode_parsed(&root, rel, false)?;
                    if !d.untracked {
                        return Err("d.untracked must be true".into());
                    }
                    let want_trunc = content.len() > MAX_PREVIEW;
                    if d.truncated != want_trunc {
                        return Err(format!(
                            "d.truncated={} != want_trunc={want_trunc} (len={})",
                            d.truncated,
                            content.len()
                        ));
                    }
                    for (i, line) in d.lines.iter().enumerate() {
                        if line.raw_hunk.is_some() {
                            return Err(format!("untracked line {i} exposed raw_hunk"));
                        }
                        if build_hunk_patch_for_diff(rel, &d, i).is_some() {
                            return Err(format!(
                                "build_hunk_patch_for_diff returned Some at line {i}"
                            ));
                        }
                        if line.text.contains("caracteres omitidos")
                            || line.text.contains("arquivo cortado na pré-visualização")
                        {
                            return Err(format!(
                                "preview banner/omission notice leaked into DiffLine: {:?}",
                                line.text
                            ));
                        }
                        if line.text.contains('\u{FFFD}') {
                            return Err(format!(
                                "UTF-8 replacement char U+FFFD in DiffLine: {:?}",
                                line.text
                            ));
                        }
                    }
                    if git_diff_mode_parsed(&root, rel, true) != Err(NO_DIFF.into()) {
                        return Err("staged diff on untracked file must be Err(NO_DIFF)".into());
                    }
                    let on_disk = std::fs::read(&full).map_err(|e| e.to_string())?;
                    if on_disk != content.as_bytes() {
                        return Err("untracked file bytes on disk were altered/truncated".into());
                    }
                    Ok(())
                })();

                let _ = std::fs::remove_file(&full);
                if let Some(parent) = full.parent()
                    && parent != root.path()
                {
                    let _ = std::fs::remove_dir(parent);
                }
                res
            },
        );
    }

    #[test]
    fn prop_r3_z3_2_build_hunk_patch_for_diff_handles_new_and_deleted_files() {
        use crate::prop_harness::{check, check_no_shrink};

        #[derive(Clone, Copy, Debug)]
        enum HeaderKind {
            StagedNew,
            Deleted,
            Modified,
            Headerless,
        }

        // 1. Propriedade pura: parse_diff captura headers e build_hunk_patch_for_diff preserva /dev/null e modes.
        check(
            "prop_r3_z3_2_pure",
            128,
            |r| {
                let kind = *r.pick(&[
                    HeaderKind::StagedNew,
                    HeaderKind::Deleted,
                    HeaderKind::Modified,
                    HeaderKind::Headerless,
                ]);
                let file = r.rel_path(3);
                let mode = *r.pick(&["100644", "100755"]);
                let crlf = r.bool();
                let line_count = r.range(1, 6);
                let texts: Vec<String> =
                    (0..line_count).map(|_| prop_diff_line_text(r, 8)).collect();
                (kind, file, mode.to_string(), crlf, texts)
            },
            |_| Vec::new(),
            |(kind, file, mode, crlf, texts)| {
                let eol = if *crlf { "\r\n" } else { "\n" };
                let mut raw = String::new();
                let mut expected_headers = Vec::new();
                match kind {
                    HeaderKind::StagedNew => {
                        for h in [
                            format!("diff --git a/{file} b/{file}"),
                            format!("new file mode {mode}"),
                            "--- /dev/null".to_string(),
                            format!("+++ b/{file}"),
                        ] {
                            raw.push_str(&h);
                            raw.push_str(eol);
                            if !h.starts_with("index ") {
                                expected_headers.push(h);
                            }
                        }
                        raw.push_str(&format!("@@ -0,0 +1,{} @@{eol}", texts.len()));
                        for t in texts {
                            raw.push('+');
                            raw.push_str(t);
                            raw.push_str(eol);
                        }
                    }
                    HeaderKind::Deleted => {
                        for h in [
                            format!("diff --git a/{file} b/{file}"),
                            format!("deleted file mode {mode}"),
                            "index 1111111..0000000".to_string(),
                            format!("--- a/{file}"),
                            "+++ /dev/null".to_string(),
                        ] {
                            raw.push_str(&h);
                            raw.push_str(eol);
                            if !h.starts_with("index ") {
                                expected_headers.push(h);
                            }
                        }
                        raw.push_str(&format!("@@ -1,{} +0,0 @@{eol}", texts.len()));
                        for t in texts {
                            raw.push('-');
                            raw.push_str(t);
                            raw.push_str(eol);
                        }
                    }
                    HeaderKind::Modified => {
                        for h in [
                            format!("diff --git a/{file} b/{file}"),
                            format!("index 1111111..2222222 {mode}"),
                            format!("--- a/{file}"),
                            format!("+++ b/{file}"),
                        ] {
                            raw.push_str(&h);
                            raw.push_str(eol);
                            if !h.starts_with("index ") {
                                expected_headers.push(h);
                            }
                        }
                        raw.push_str(&format!("@@ -1,{} +1,{} @@{eol}", texts.len(), texts.len()));
                        for t in texts {
                            raw.push('-');
                            raw.push_str(t);
                            raw.push_str(eol);
                            raw.push('+');
                            raw.push_str(t);
                            raw.push_str("_new");
                            raw.push_str(eol);
                        }
                    }
                    HeaderKind::Headerless => {
                        raw.push_str(&format!("@@ -1,{} +1,{} @@{eol}", texts.len(), texts.len()));
                        for t in texts {
                            raw.push('-');
                            raw.push_str(t);
                            raw.push_str(eol);
                            raw.push('+');
                            raw.push_str(t);
                            raw.push_str("_new");
                            raw.push_str(eol);
                        }
                    }
                }

                let d = parse_diff(&raw).ok_or_else(|| "parse_diff failed".to_string())?;
                if d.header_lines != expected_headers {
                    return Err(format!(
                        "header_lines mismatch: got={:?}, expected={expected_headers:?}",
                        d.header_lines
                    ));
                }
                let patch = build_hunk_patch_for_diff(file, &d, 0)
                    .ok_or_else(|| "build_hunk_patch_for_diff returned None".to_string())?;
                match kind {
                    HeaderKind::StagedNew => {
                        if !patch.contains("--- /dev/null\n")
                            || !patch.contains(&format!("new file mode {mode}\n"))
                        {
                            return Err(format!(
                                "new file patch missing /dev/null or mode:\n{patch}"
                            ));
                        }
                    }
                    HeaderKind::Deleted => {
                        if !patch.contains("+++ /dev/null\n")
                            || !patch.contains(&format!("deleted file mode {mode}\n"))
                        {
                            return Err(format!(
                                "deleted file patch missing /dev/null or mode:\n{patch}"
                            ));
                        }
                    }
                    HeaderKind::Modified | HeaderKind::Headerless => {
                        if !patch.contains(&format!("--- a/{file}\n"))
                            || !patch.contains(&format!("+++ b/{file}\n"))
                        {
                            return Err(format!(
                                "modified/headerless patch missing a/b headers:\n{patch}"
                            ));
                        }
                    }
                }
                let reparsed = parse_diff(&patch).ok_or_else(|| "reparse failed".to_string())?;
                if reparsed.lines.len() != d.lines.len() {
                    return Err("reparsed hunk line count mismatch".into());
                }
                Ok(())
            },
        );

        // 2. Round-trip real com git: arquivo novo preparado (unstage) e arquivo rastreado removido (revert/stage/unstage).
        let root = init_test_git_repo("prop-r3-z3-2-git");
        std::fs::write(root.join("base.txt"), "base\n").unwrap();
        prop_run_git(&root, &["add", "base.txt"]).unwrap();
        prop_run_git(&root, &["commit", "-q", "-m", "init"]).unwrap();

        let seq = std::cell::Cell::new(0usize);
        check_no_shrink(
            "prop_r3_z3_2_git",
            4,
            |r| {
                let idx = seq.get();
                seq.set(idx + 1);
                let (nested, crlf) = if idx < 4 {
                    ((idx & 1) != 0, (idx & 2) != 0)
                } else {
                    (r.bool(), r.bool())
                };
                let prefix = if nested {
                    format!("pkg_{idx}/")
                } else {
                    String::new()
                };
                let new_file = format!("{prefix}new_{idx}.rs");
                let del_file = format!("{prefix}del_{idx}.rs");
                let new_lines: Vec<String> = (0..r.range(1, 6))
                    .map(|_| prop_diff_line_text(r, 8))
                    .collect();
                let del_lines: Vec<String> = (0..r.range(1, 6))
                    .map(|_| prop_diff_line_text(r, 8))
                    .collect();
                (new_file, del_file, crlf, new_lines, del_lines)
            },
            |(new_file, del_file, crlf, new_lines, del_lines)| {
                let eol = if *crlf { "\r\n" } else { "\n" };
                let make_body = |lines: &[String]| -> String {
                    let mut s = lines
                        .iter()
                        .enumerate()
                        .map(|(i, t)| format!("fn f_{i}() {{ /* {t} */ }}"))
                        .collect::<Vec<_>>()
                        .join(eol);
                    s.push_str(eol);
                    s
                };
                let new_body = make_body(new_lines);
                let del_body = make_body(del_lines);

                // (a) Arquivo novo preparado (A) -> Unstage de hunk remove do índice sem perder conteúdo.
                let new_path = root.join(new_file);
                if let Some(p) = new_path.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                std::fs::write(&new_path, new_body.as_bytes()).map_err(|e| e.to_string())?;
                prop_run_git(&root, &["add", "--", new_file])?;
                let d_new = git_diff_mode_parsed(&root, new_file, true)?;
                if d_new.untracked || !d_new.header_lines.iter().any(|l| l == "--- /dev/null") {
                    return Err(format!(
                        "staged new file missing /dev/null header: {d_new:?}"
                    ));
                }
                let patch_new = build_hunk_patch_for_diff(new_file, &d_new, 0)
                    .ok_or_else(|| "missing patch for staged new file".to_string())?;
                git_apply_hunk(&root, &patch_new, true, true)?;
                let st_new =
                    git_status_changes(&root).ok_or_else(|| "git_status None".to_string())?;
                let e_new = st_new
                    .iter()
                    .find(|c| c.path == *new_file)
                    .ok_or_else(|| format!("{new_file} missing from git_status after unstage"))?;
                if !e_new.untracked || e_new.staged {
                    return Err(format!("expected untracked after unstage, got {e_new:?}"));
                }
                if std::fs::read(&new_path).map_err(|e| e.to_string())? != new_body.as_bytes() {
                    return Err("staged new file content altered by unstage".into());
                }
                let _ = std::fs::remove_file(&new_path);

                // (b) Arquivo rastreado removido -> Revert restaura bytes; Stage marca D; Unstage volta a D unstaged.
                let del_path = root.join(del_file);
                if let Some(p) = del_path.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                std::fs::write(&del_path, del_body.as_bytes()).map_err(|e| e.to_string())?;
                prop_run_git(&root, &["add", "--", del_file])?;
                prop_run_git(&root, &["commit", "-q", "-m", "track file"])?;

                std::fs::remove_file(&del_path).map_err(|e| e.to_string())?;
                let d_del = git_diff_mode_parsed(&root, del_file, false)?;
                if !d_del.header_lines.iter().any(|l| l == "+++ /dev/null") {
                    return Err(format!("deleted file missing +++ /dev/null: {d_del:?}"));
                }
                let patch_del = build_hunk_patch_for_diff(del_file, &d_del, 0)
                    .ok_or_else(|| "missing patch for deleted file".to_string())?;
                git_apply_hunk(&root, &patch_del, false, true)?;
                if std::fs::read(&del_path).map_err(|e| e.to_string())? != del_body.as_bytes() {
                    return Err("reverted deleted file bytes diverged".into());
                }

                std::fs::remove_file(&del_path).map_err(|e| e.to_string())?;
                git_apply_hunk(&root, &patch_del, true, false)?;
                let st_staged =
                    git_status_changes(&root).ok_or_else(|| "git_status None".to_string())?;
                let e_staged = st_staged
                    .iter()
                    .find(|c| c.path == *del_file)
                    .ok_or_else(|| "deleted file missing after stage".to_string())?;
                if e_staged.code != "D" || !e_staged.staged || e_staged.unstaged {
                    return Err(format!("expected staged D, got {e_staged:?}"));
                }

                let d_staged_del = git_diff_mode_parsed(&root, del_file, true)?;
                let patch_staged_del = build_hunk_patch_for_diff(del_file, &d_staged_del, 0)
                    .ok_or_else(|| "missing staged deleted patch".to_string())?;
                git_apply_hunk(&root, &patch_staged_del, true, true)?;
                let st_unstaged =
                    git_status_changes(&root).ok_or_else(|| "git_status None".to_string())?;
                let e_unstaged = st_unstaged
                    .iter()
                    .find(|c| c.path == *del_file)
                    .ok_or_else(|| "deleted file missing after unstage".to_string())?;
                if e_unstaged.code != "D" || e_unstaged.staged || !e_unstaged.unstaged {
                    return Err(format!("expected unstaged D, got {e_unstaged:?}"));
                }

                // Restaura o arquivo para manter o repositório limpo entre iterações.
                prop_run_git(&root, &["checkout", "--", del_file])?;
                Ok(())
            },
        );
    }

    #[test]
    fn prop_file_index_matches_reference_across_utf8_and_mixed_case() {
        use crate::prop_harness::check;

        fn ref_match_files(files: &[String], q: &str, n: usize) -> Vec<String> {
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

        const FRAGS: &[&str] = &[
            "a", "A", "b", "Z", "0", "9", "_", "-", ".", "/", " ", "Widget", "APP", "parser", "á",
            "Á", "ç", "é", "İ", "i", "ß", "K", "k", "🚀", "中",
        ];

        check(
            "prop_file_index_equivalence",
            160,
            |r| {
                let count = r.range(0, 80);
                let mut files = Vec::with_capacity(count);
                for _ in 0..count {
                    let segs = r.range(1, 4);
                    let mut parts = Vec::with_capacity(segs);
                    for _ in 0..segs {
                        let pieces = r.range(1, 5);
                        let mut seg = String::new();
                        for _ in 0..pieces {
                            seg.push_str(r.pick(FRAGS));
                        }
                        parts.push(seg);
                    }
                    let path = parts.join("/");
                    files.push(path);
                }
                if !files.is_empty() && r.bool() {
                    let dup = files[r.usize(files.len())].clone();
                    files.push(dup);
                }
                let q_len = r.range(0, 4);
                let mut queries = Vec::with_capacity(6);
                queries.push(String::new());
                for _ in 0..5 {
                    let mut q = String::new();
                    for _ in 0..q_len {
                        q.push_str(r.pick(FRAGS));
                    }
                    queries.push(q);
                }
                queries.push("İ".to_string());
                queries.push("K".to_string());
                queries.push("app".to_string());
                let n = *r.pick(&[0usize, 1, 2, 5, 12, 50, 120]);
                (files, queries, n)
            },
            |_| Vec::new(),
            |(files, queries, n)| {
                let idx = FileIndex::new(files.clone());
                if idx.files() != files.as_slice() {
                    return Err("FileIndex::files() mismatch".into());
                }
                for q in queries {
                    let expected = ref_match_files(files, q, *n);
                    let got_idx = idx.match_files(q, *n);
                    if got_idx != expected {
                        return Err(format!(
                            "FileIndex::match_files diverged for q={q:?}, n={n}: got={got_idx:?}, expected={expected:?}"
                        ));
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_word_diff_pair_preserves_utf8_boundaries_and_matches_known_invariants() {
        use crate::prop_harness::check;

        const TOKS: &[&str] = &[
            "fn", "let", " ", "  ", "_", "alpha", "beta", "tok_01", "(", ")", ",", ";", "ação",
            "éçã", "🚀", "中", "x", "123",
        ];

        check(
            "prop_word_diff_utf8_and_patience",
            160,
            |r| {
                let na = r.range(0, 40);
                let nb = r.range(0, 40);
                let a: String = (0..na).map(|_| *r.pick(TOKS)).collect();
                let b: String = (0..nb).map(|_| *r.pick(TOKS)).collect();
                (a, b)
            },
            |_| Vec::new(),
            |(a, b)| {
                let (ha, hb) = word_diff_pair(a, b);
                for (s, h) in [(a.as_str(), &ha), (b.as_str(), &hb)] {
                    let mut prev_end = 0usize;
                    for r in h {
                        if r.start >= r.end
                            || r.start < prev_end
                            || r.end > s.len()
                            || !s.is_char_boundary(r.start)
                            || !s.is_char_boundary(r.end)
                        {
                            return Err(format!("invalid range {r:?} in {s:?}"));
                        }
                        if s[r.clone()].trim() != &s[r.clone()] {
                            return Err(format!(
                                "untrimmed whitespace in highlight {r:?} of {s:?}"
                            ));
                        }
                        prev_end = r.end;
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn tracked_large_diff_is_bounded_without_reading_full_output() {
        let root = init_test_git_repo("bounded-5mib-diff");
        let file = root.join("huge.txt");
        std::fs::write(&file, "linha-inicial\n").unwrap();
        let run_git = |args: &[&str]| {
            let out = git_cmd(&root).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?} falhou");
        };
        run_git(&["add", "huge.txt"]);
        run_git(&["commit", "-q", "-m", "init"]);

        // 5 MiB de alteração rastreada: deve truncar no limite MAX_PREVIEW.
        let line = format!("{}\n", "a".repeat(127));
        let payload = line.repeat((5 * 1024 * 1024) / line.len());
        assert!(payload.len() >= 5 * 1024 * 1024);
        std::fs::write(&file, &payload).unwrap();

        let raw = git_diff(&root, "huge.txt");
        assert!(raw.ends_with(" caracteres omitidos)"));
        assert!(raw.len() <= MAX_PREVIEW + 64);

        let parsed = git_diff_mode_parsed(&root, "huge.txt", false).unwrap();
        assert!(parsed.truncated);
        assert!(
            !parsed
                .lines
                .iter()
                .any(|l| l.text.contains("caracteres omitidos"))
        );
    }

    #[test]
    fn project_files_in_git_repo_streams_up_to_limit_and_reaps_child() {
        let root = init_test_git_repo("bounded-ls-files");
        for i in 0..40 {
            std::fs::write(root.join(format!("f{i:02}.txt")), "x").unwrap();
        }
        let add = git_cmd(&root).args(["add", "-A"]).output().unwrap();
        assert!(add.status.success());
        let commit = git_cmd(&root)
            .args(["commit", "-q", "-m", "seed"])
            .output()
            .unwrap();
        assert!(commit.status.success());

        assert!(project_files(&root, 0).is_empty());
        let limited = project_files(&root, 5);
        assert_eq!(limited.len(), 5);
        for p in &limited {
            assert!(root.join(p).is_file(), "caminho inválido: {p}");
        }
        assert_eq!(project_files(&root, 100).len(), 40);
    }
}
