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
