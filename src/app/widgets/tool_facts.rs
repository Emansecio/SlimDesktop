use crate::app::*;
/// Quantos passos guardar lidos antes de recomeçar a lista (cada um é pequeno).
pub(in crate::app) const TOOL_FACTS_MAX: usize = 50_000;

/// Metadados extraídos uma única vez do JSON de entrada de passos `subagent`/`subagent_control`.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct SubagentToolMeta {
    pub(in crate::app) id: Option<String>,
    pub(in crate::app) role: Option<String>,
    pub(in crate::app) action: Option<String>,
    pub(in crate::app) description: Option<String>,
    pub(in crate::app) prompt: Option<String>,
}

impl SubagentToolMeta {
    fn parse(input: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        let pick = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Some(Self {
            id: pick("id"),
            role: pick("role"),
            action: pick("action"),
            description: pick("description"),
            prompt: pick("prompt"),
        })
    }
}

/// O que a tela usa da entrada de um passo.
pub(in crate::app) struct ToolFacts {
    /// Tamanho do nome e da entrada: confere que o índice ainda é o mesmo passo.
    pub(in crate::app) key: (usize, usize),
    pub(in crate::app) summary: String,
    pub(in crate::app) files: Vec<String>,
    pub(in crate::app) stats: Option<(usize, usize)>,
    pub(in crate::app) todos: Option<Vec<(String, TodoState)>>,
    pub(in crate::app) subagent: Option<SubagentToolMeta>,
    /// O diff do passo de edição, montado na primeira vez que o passo é aberto.
    pub(in crate::app) diff: std::sync::OnceLock<Option<Vec<workspace::DiffLine>>>,
}

impl ToolFacts {
    pub(in crate::app) fn read(name: &str, input: &str) -> Self {
        let kind = ToolKind::from_name(name);
        let subagent = (kind == ToolKind::Subagent)
            .then(|| SubagentToolMeta::parse(input))
            .flatten();
        let res = match kind {
            ToolKind::Edit => scan_tool_input::<{ SCAN_SUMMARY | SCAN_FILES | SCAN_STATS }>(input),
            ToolKind::Todo => scan_tool_input::<{ SCAN_SUMMARY | SCAN_TODOS }>(input),
            _ => scan_tool_input::<SCAN_SUMMARY>(input),
        };
        if let Ok(scanned) = res {
            return ToolFacts {
                key: (name.len(), input.len()),
                summary: scanned.summary,
                files: scanned.files,
                stats: scanned.stats,
                todos: scanned.todos,
                subagent,
                diff: Default::default(),
            };
        }
        let mut slow = Self::read_slow(name, input);
        slow.subagent = subagent;
        slow
    }

    pub(in crate::app) fn read_slow(name: &str, input: &str) -> Self {
        ToolFacts {
            key: (name.len(), input.len()),
            summary: tool_summary_slow(input),
            files: edited_files_slow(name, input),
            stats: edit_stats_slow(name, input),
            todos: todo_items_slow(name, input),
            subagent: None,
            diff: Default::default(),
        }
    }
}

/// Linhas acrescentadas e tiradas por um passo de edição, quando a entrada diz: Edit (antes e
/// depois), MultiEdit, Write (o arquivo todo) e patches (linhas com + e −).
#[cfg(test)]
pub(in crate::app) fn edit_stats(name: &str, input: &str) -> Option<(usize, usize)> {
    if !is_edit_tool(name) {
        return None;
    }
    if let Ok(scanned) = scan_tool_input::<SCAN_STATS>(input) {
        return scanned.stats;
    }
    edit_stats_slow(name, input)
}

fn json_str<'a>(v: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str()))
}

fn line_count(s: &str) -> usize {
    if s.is_empty() { 0 } else { s.lines().count() }
}

fn patch_line_stats(t: &str) -> Option<(usize, usize)> {
    let (mut add, mut del) = (0usize, 0usize);
    for l in t.lines() {
        add += usize::from(l.starts_with('+') && !l.starts_with("+++"));
        del += usize::from(l.starts_with('-') && !l.starts_with("---"));
    }
    (add > 0 || del > 0).then_some((add, del))
}

fn edit_stats_slow(name: &str, input: &str) -> Option<(usize, usize)> {
    if !is_edit_tool(name) {
        return None;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(input) else {
        return patch_line_stats(input);
    };
    // O Slim informa as contas da edição (mesmo quando o diff mostrado foi cortado).
    let count = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_u64())
            .and_then(|n| usize::try_from(n).ok())
    };
    if let (Some(added), Some(removed)) = (count("added"), count("removed")) {
        return Some((added, removed));
    }
    if let (Some(old), Some(new)) = (json_str(&v, &["old_string"]), json_str(&v, &["new_string"])) {
        return Some((line_count(new), line_count(old)));
    }
    if let Some(edits) = v.get("edits").and_then(|e| e.as_array()) {
        return Some(edits.iter().fold((0, 0), |(a, d), e| {
            (
                a + line_count(json_str(e, &["new_string"]).unwrap_or("")),
                d + line_count(json_str(e, &["old_string"]).unwrap_or("")),
            )
        }));
    }
    if let Some(content) = json_str(&v, &["content"]) {
        return Some((line_count(content), 0));
    }
    json_str(&v, &["patch", "input"]).and_then(patch_line_stats)
}

/// Arquivos mexidos por um passo de edição (o caminho como o agente escreveu).
#[cfg(test)]
pub(in crate::app) fn edited_files(name: &str, input: &str) -> Vec<String> {
    if !is_edit_tool(name) {
        return Vec::new();
    }
    if let Ok(scanned) = scan_tool_input::<SCAN_FILES>(input) {
        return scanned.files;
    }
    edited_files_slow(name, input)
}

fn edited_files_slow(name: &str, input: &str) -> Vec<String> {
    if !is_edit_tool(name) {
        return Vec::new();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
        if let Some(p) = json_str(&v, &["file_path", "path", "notebook_path"]) {
            return vec![p.to_string()];
        }
        return patch_files(json_str(&v, &["patch", "input"]).unwrap_or(""));
    }
    // Codex manda "update caminho" por linha; patches crus, "*** Update File: caminho".
    let files = patch_files(input);
    if !files.is_empty() {
        return files;
    }
    input
        .lines()
        .filter_map(|l| l.split_once(' ').map(|(_, path)| path.trim().to_string()))
        .filter(|p| !p.is_empty())
        .collect()
}

pub(in crate::app) fn patch_files(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| {
            ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|k| l.strip_prefix(k))
        })
        .map(|p| p.trim().to_string())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum TodoState {
    Done,
    Doing,
    Todo,
}

fn parse_todo_state(status: &str) -> Option<TodoState> {
    match status {
        "cancelled" | "canceled" => None,
        "completed" | "done" => Some(TodoState::Done),
        "in_progress" | "active" => Some(TodoState::Doing),
        _ => Some(TodoState::Todo),
    }
}

/// Itens de uma lista de tarefas do agente (TodoWrite do Claude Code e do OpenCode, update_plan
/// do Codex, write_todos do Gemini). Os cancelados saem: não são mais parte do plano.
pub(in crate::app) fn todo_items(name: &str, input: &str) -> Option<Vec<(String, TodoState)>> {
    if ToolKind::from_name(name) != ToolKind::Todo {
        return None;
    }
    if let Ok(scanned) = scan_tool_input::<SCAN_TODOS>(input) {
        return scanned.todos;
    }
    todo_items_slow(name, input)
}

fn todo_items_slow(name: &str, input: &str) -> Option<Vec<(String, TodoState)>> {
    if ToolKind::from_name(name) != ToolKind::Todo {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let list = v.get("todos").or_else(|| v.get("plan"))?.as_array()?;
    let items: Vec<(String, TodoState)> = list
        .iter()
        .filter_map(|t| {
            let text = json_str(t, &["content", "step", "text", "description"])?;
            let state = parse_todo_state(json_str(t, &["status"]).unwrap_or(""))?;
            Some((text.to_string(), state))
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

const SCAN_SUMMARY: u8 = 1 << 0;
const SCAN_FILES: u8 = 1 << 1;
const SCAN_STATS: u8 = 1 << 2;
const SCAN_TODOS: u8 = 1 << 3;

struct ScannedTool {
    summary: String,
    files: Vec<String>,
    stats: Option<(usize, usize)>,
    todos: Option<Vec<(String, TodoState)>>,
}

struct Fallback;

#[derive(Clone, Copy)]
struct RawStr<'a> {
    raw: &'a str,
    has_escape: bool,
}

impl<'a> RawStr<'a> {
    #[inline]
    fn as_cow(self) -> std::borrow::Cow<'a, str> {
        if !self.has_escape {
            std::borrow::Cow::Borrowed(self.raw)
        } else {
            std::borrow::Cow::Owned(unescape_json_impl(self.raw, false))
        }
    }

    #[inline]
    fn into_string(self) -> String {
        if !self.has_escape {
            self.raw.to_owned()
        } else {
            unescape_json_impl(self.raw, false)
        }
    }

    #[inline]
    fn into_first_line(self) -> String {
        if !self.has_escape {
            // Sem escapes não existe `\n` nem `\r` na string JSON validada.
            return self.raw.to_owned();
        }
        unescape_json_impl(self.raw, true)
    }
}

fn unescape_json_impl(raw: &str, first_line_only: bool) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(if first_line_only { 0 } else { raw.len() });
    let mut i = 0usize;
    let mut chunk_start = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if chunk_start < i {
                out.push_str(&raw[chunk_start..i]);
            }
            let ch = match bytes[i + 1] {
                b'n' if first_line_only => {
                    out.push('\n');
                    return out.lines().next().unwrap_or("").to_string();
                }
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\x08',
                b'f' => '\x0c',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                _ => unreachable!("validado no scanner"),
            };
            out.push(ch);
            i += 2;
            chunk_start = i;
        } else {
            i += 1;
        }
    }
    if chunk_start < bytes.len() {
        out.push_str(&raw[chunk_start..]);
    }
    if first_line_only {
        out.lines().next().unwrap_or("").to_string()
    } else {
        out
    }
}

/// Localiza o próximo byte especial em string JSON (`"`, `\` ou `< 0x20`) com SWAR de 8 bytes.
#[inline]
fn find_string_special(bytes: &[u8], mut i: usize) -> usize {
    const LO_01: u64 = 0x0101_0101_0101_0101;
    const LO_20: u64 = 0x2020_2020_2020_2020;
    const HI_80: u64 = 0x8080_8080_8080_8080;
    const QUOTE: u64 = 0x2222_2222_2222_2222;
    const BSLASH: u64 = 0x5C5C_5C5C_5C5C_5C5C;

    while i + 8 <= bytes.len() {
        let w = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
        let lt20 = w.wrapping_sub(LO_20) & !w;
        let q = w ^ QUOTE;
        let has_q = q.wrapping_sub(LO_01) & !q;
        let bs = w ^ BSLASH;
        let has_bs = bs.wrapping_sub(LO_01) & !bs;
        let mask = (lt20 | has_q | has_bs) & HI_80;
        if mask != 0 {
            return i + (mask.trailing_zeros() as usize >> 3);
        }
        i += 8;
    }
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\\' || b < 0x20 {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

#[inline(always)]
fn skip_ws(bytes: &[u8], pos: &mut usize, canonical_compact: &mut bool) {
    let start = *pos;
    if start < bytes.len() && bytes[start] <= b' ' {
        let mut i = start;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if i != start {
            *canonical_compact = false;
            *pos = i;
        }
    }
}

#[inline(always)]
fn skip_ws_only(bytes: &[u8], pos: &mut usize) {
    let mut i = *pos;
    if i < bytes.len() && bytes[i] <= b' ' {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        *pos = i;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
unsafe fn neon_check4(
    p: *const u8,
    dn_tail: std::arch::aarch64::uint8x16_t,
    v_quote: std::arch::aarch64::uint8x16_t,
    v_ctrl: std::arch::aarch64::uint8x16_t,
    v_bs: std::arch::aarch64::uint8x16_t,
    v_n: std::arch::aarch64::uint8x16_t,
) -> (
    std::arch::aarch64::uint8x16_t,
    [std::arch::aarch64::uint8x16_t; 4],
) {
    use std::arch::aarch64::*;
    unsafe {
        let d0 = vld1q_u8(p);
        let d1 = vld1q_u8(p.add(16));
        let d2 = vld1q_u8(p.add(32));
        let d3 = vld1q_u8(p.add(48));
        let lane = |d, dn| {
            let bs = vceqq_u8(d, v_bs);
            let bad = vorrq_u8(
                vorrq_u8(vceqq_u8(d, v_quote), vcltq_u8(d, v_ctrl)),
                vbicq_u8(bs, vceqq_u8(dn, v_n)),
            );
            (bad, bs)
        };
        let (bad0, bs0) = lane(d0, vextq_u8::<1>(d0, d1));
        let (bad1, bs1) = lane(d1, vextq_u8::<1>(d1, d2));
        let (bad2, bs2) = lane(d2, vextq_u8::<1>(d2, d3));
        let (bad3, bs3) = lane(d3, dn_tail);
        (
            vorrq_u8(vorrq_u8(bad0, bad1), vorrq_u8(bad2, bad3)),
            [bs0, bs1, bs2, bs3],
        )
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
fn scan_string_count_lines_fast(
    bytes: &[u8],
    i: &mut usize,
    newlines: &mut usize,
    ended_with_nl: &mut bool,
) {
    use std::arch::aarch64::*;
    unsafe {
        let v_quote = vdupq_n_u8(b'"');
        let v_ctrl = vdupq_n_u8(0x20);
        let v_bs = vdupq_n_u8(b'\\');
        let v_n = vdupq_n_u8(b'n');
        let v_zero = vdupq_n_u8(0);
        let mut pos = *i;
        let mut ran = false;

        // Loop principal de 128 bytes (reduz checagens de redução/branch pela metade).
        while pos + 129 <= bytes.len() {
            let mut acc = [v_zero; 4];
            let mut rounds = 0usize;

            while pos + 129 <= bytes.len() && rounds < 100 {
                let p = bytes.as_ptr().add(pos);
                let d4 = vld1q_u8(p.add(64));
                let (any_a, bs_a) = neon_check4(
                    p,
                    vextq_u8::<1>(vld1q_u8(p.add(48)), d4),
                    v_quote,
                    v_ctrl,
                    v_bs,
                    v_n,
                );
                let (any_b, bs_b) =
                    neon_check4(p.add(64), vld1q_u8(p.add(113)), v_quote, v_ctrl, v_bs, v_n);
                let any64 = vreinterpretq_u64_u8(vorrq_u8(any_a, any_b));
                if (vgetq_lane_u64(any64, 0) | vgetq_lane_u64(any64, 1)) != 0 {
                    break;
                }
                for k in 0..4 {
                    acc[k] = vsubq_u8(vsubq_u8(acc[k], bs_a[k]), bs_b[k]);
                }
                pos += 128;
                rounds += 1;
                ran = true;
            }

            let sum0 = vpaddlq_u8(acc[0]);
            let sum1 = vpadalq_u8(sum0, acc[1]);
            let sum2 = vpadalq_u8(sum1, acc[2]);
            let sum3 = vpadalq_u8(sum2, acc[3]);
            *newlines += vaddvq_u16(sum3) as usize;

            if rounds < 100 {
                break;
            }
        }

        if pos + 65 <= bytes.len() {
            let p = bytes.as_ptr().add(pos);
            let (any, bs) = neon_check4(p, vld1q_u8(p.add(49)), v_quote, v_ctrl, v_bs, v_n);
            let any64 = vreinterpretq_u64_u8(any);
            if (vgetq_lane_u64(any64, 0) | vgetq_lane_u64(any64, 1)) == 0 {
                let sum = vaddvq_u8(vsubq_u8(
                    v_zero,
                    vaddq_u8(vaddq_u8(bs[0], bs[1]), vaddq_u8(bs[2], bs[3])),
                ));
                *newlines += sum as usize;
                pos += 64;
                ran = true;
            }
        }

        if ran {
            if bytes[pos - 1] == b'\\' {
                pos += 1;
                *ended_with_nl = true;
            } else {
                *ended_with_nl = bytes[pos - 1] == b'n' && bytes[pos - 2] == b'\\';
            }
        }
        *i = pos;
    }
}

#[inline(always)]
fn step_json_escape(
    bytes: &[u8],
    j: usize,
    newlines: &mut usize,
    ended_with_nl: &mut bool,
) -> Result<usize, Fallback> {
    let Some(&esc) = bytes.get(j + 1) else {
        return Err(Fallback);
    };
    match esc {
        b'n' => {
            *newlines += 1;
            *ended_with_nl = true;
        }
        b'"' | b'\\' | b'/' | b'b' | b'f' | b'r' | b't' => *ended_with_nl = false,
        _ => return Err(Fallback),
    }
    Ok(j + 2)
}

/// Conta linhas no literal JSON sem alocar nem copiar a string.
#[inline]
fn scan_string_count_lines(bytes: &[u8], pos: &mut usize) -> Result<usize, Fallback> {
    let mut i = *pos + 1;
    if i >= bytes.len() {
        return Err(Fallback);
    }
    if bytes[i] == b'"' {
        *pos = i + 1;
        return Ok(0);
    }
    let mut newlines = 0usize;
    let mut ended_with_nl = false;
    // Verifica o primeiro trecho via SWAR: evita setup NEON em strings curtas e aproveita o salto.
    let quick = find_string_special(bytes, i);
    if quick >= bytes.len() {
        return Err(Fallback);
    }
    match bytes[quick] {
        b'"' => {
            *pos = quick + 1;
            return Ok(1);
        }
        b'\\' => i = step_json_escape(bytes, quick, &mut newlines, &mut ended_with_nl)?,
        _ => return Err(Fallback),
    }
    #[cfg(target_arch = "aarch64")]
    if bytes.len() - i >= 65 && quick - (*pos + 1) >= 16 {
        scan_string_count_lines_fast(bytes, &mut i, &mut newlines, &mut ended_with_nl);
    }
    loop {
        let j = find_string_special(bytes, i);
        if j >= bytes.len() {
            return Err(Fallback);
        }
        if j > i {
            ended_with_nl = false;
        }
        match bytes[j] {
            b'"' => {
                *pos = j + 1;
                return Ok(newlines + usize::from(!ended_with_nl));
            }
            b'\\' => {
                i = step_json_escape(bytes, j, &mut newlines, &mut ended_with_nl)?;
                #[cfg(target_arch = "aarch64")]
                if bytes.len() - i >= 65 {
                    scan_string_count_lines_fast(bytes, &mut i, &mut newlines, &mut ended_with_nl);
                }
            }
            _ => return Err(Fallback),
        }
    }
}

#[inline]
fn scan_string_span<'a>(
    input: &'a str,
    pos: &mut usize,
    canonical_compact: &mut bool,
) -> Result<RawStr<'a>, Fallback> {
    let bytes = input.as_bytes();
    let start = *pos + 1;
    let mut i = start;
    let mut has_escape = false;
    loop {
        let j = find_string_special(bytes, i);
        if j >= bytes.len() {
            return Err(Fallback);
        }
        let b = bytes[j];
        if b == b'"' {
            *pos = j + 1;
            return Ok(RawStr {
                raw: &input[start..j],
                has_escape,
            });
        }
        if b == b'\\' {
            let Some(&esc) = bytes.get(j + 1) else {
                return Err(Fallback);
            };
            match esc {
                b'"' | b'\\' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                b'/' => *canonical_compact = false,
                _ => return Err(Fallback),
            }
            has_escape = true;
            i = j + 2;
        } else {
            return Err(Fallback);
        }
    }
}

#[inline(always)]
fn skip_digits(bytes: &[u8], i: &mut usize) {
    while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
        *i += 1;
    }
}

fn skip_json_number(
    bytes: &[u8],
    pos: &mut usize,
    canonical_compact: &mut bool,
) -> Result<Option<usize>, Fallback> {
    let start = *pos;
    let mut i = start;
    let is_neg = bytes.get(i) == Some(&b'-');
    if is_neg {
        *canonical_compact = false;
        i += 1;
    }
    let Some(&first) = bytes.get(i) else {
        return Err(Fallback);
    };
    if first == b'0' {
        i += 1;
        if bytes.get(i).is_some_and(u8::is_ascii_digit) {
            return Err(Fallback);
        }
    } else if first.is_ascii_digit() {
        i += 1;
        skip_digits(bytes, &mut i);
    } else {
        return Err(Fallback);
    }
    let int_end = i;
    let mut simple_int = !is_neg;
    for is_exp in [false, true] {
        let hit = if is_exp {
            matches!(bytes.get(i), Some(b'e' | b'E'))
        } else {
            bytes.get(i) == Some(&b'.')
        };
        if !hit {
            continue;
        }
        *canonical_compact = false;
        simple_int = false;
        i += 1;
        if is_exp && matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
            return Err(Fallback);
        }
        skip_digits(bytes, &mut i);
    }
    let len = i - start;
    if len > 18 {
        *canonical_compact = false;
    }
    if len > 100 {
        return Err(Fallback);
    }
    *pos = i;
    if simple_int && int_end - start <= 20 {
        let parsed = std::str::from_utf8(&bytes[start..int_end])
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|n| usize::try_from(n).ok());
        Ok(parsed)
    } else {
        Ok(None)
    }
}

#[inline(always)]
fn scan_json_object(
    input: &str,
    pos: &mut usize,
    canonical_compact: &mut bool,
    mut on_field: impl FnMut(&[u8], &mut usize, &mut bool) -> Result<(), Fallback>,
) -> Result<(), Fallback> {
    let bytes = input.as_bytes();
    *pos += 1; // '{'
    skip_ws(bytes, pos, canonical_compact);
    if bytes.get(*pos) == Some(&b'}') {
        *pos += 1;
        return Ok(());
    }
    let mut prev_key: Option<&str> = None;
    loop {
        skip_ws(bytes, pos, canonical_compact);
        if bytes.get(*pos) != Some(&b'"') {
            return Err(Fallback);
        }
        let key = scan_string_span(input, pos, canonical_compact)?;
        if *canonical_compact && (key.has_escape || prev_key.is_some_and(|p| p >= key.raw)) {
            *canonical_compact = false;
        }
        prev_key = Some(key.raw);
        skip_ws(bytes, pos, canonical_compact);
        if bytes.get(*pos) != Some(&b':') {
            return Err(Fallback);
        }
        *pos += 1;
        skip_ws(bytes, pos, canonical_compact);
        let kbytes = if key.has_escape {
            &b""[..]
        } else {
            key.raw.as_bytes()
        };
        on_field(kbytes, pos, canonical_compact)?;
        skip_ws(bytes, pos, canonical_compact);
        match bytes.get(*pos) {
            Some(b',') => *pos += 1,
            Some(b'}') => {
                *pos += 1;
                return Ok(());
            }
            _ => return Err(Fallback),
        }
    }
}

#[inline(always)]
fn scan_json_array(
    bytes: &[u8],
    pos: &mut usize,
    canonical_compact: &mut bool,
    mut on_elem: impl FnMut(&mut usize, &mut bool) -> Result<(), Fallback>,
) -> Result<(), Fallback> {
    *pos += 1; // '['
    skip_ws(bytes, pos, canonical_compact);
    if bytes.get(*pos) == Some(&b']') {
        *pos += 1;
        return Ok(());
    }
    loop {
        skip_ws(bytes, pos, canonical_compact);
        on_elem(pos, canonical_compact)?;
        skip_ws(bytes, pos, canonical_compact);
        match bytes.get(*pos) {
            Some(b',') => *pos += 1,
            Some(b']') => {
                *pos += 1;
                return Ok(());
            }
            _ => return Err(Fallback),
        }
    }
}

#[inline(always)]
fn scan_opt_str<'a>(
    input: &'a str,
    pos: &mut usize,
    canonical_compact: &mut bool,
    depth: usize,
) -> Result<Option<RawStr<'a>>, Fallback> {
    if input.as_bytes().get(*pos) == Some(&b'"') {
        Ok(Some(scan_string_span(input, pos, canonical_compact)?))
    } else {
        skip_json_value(input, pos, canonical_compact, depth)?;
        Ok(None)
    }
}

#[inline(always)]
fn scan_opt_lines(
    input: &str,
    pos: &mut usize,
    canonical_compact: &mut bool,
    depth: usize,
) -> Result<Option<usize>, Fallback> {
    let bytes = input.as_bytes();
    if bytes.get(*pos) == Some(&b'"') {
        Ok(Some(scan_string_count_lines(bytes, pos)?))
    } else {
        skip_json_value(input, pos, canonical_compact, depth)?;
        Ok(None)
    }
}

fn skip_json_value(
    input: &str,
    pos: &mut usize,
    canonical_compact: &mut bool,
    depth: usize,
) -> Result<(), Fallback> {
    if depth > 32 {
        return Err(Fallback);
    }
    let bytes = input.as_bytes();
    let Some(&b) = bytes.get(*pos) else {
        return Err(Fallback);
    };
    match b {
        b'"' => {
            scan_string_span(input, pos, canonical_compact)?;
            Ok(())
        }
        b'{' => scan_json_object(input, pos, canonical_compact, |_, p, cc| {
            skip_json_value(input, p, cc, depth + 1)
        }),
        b'[' => scan_json_array(bytes, pos, canonical_compact, |p, cc| {
            skip_json_value(input, p, cc, depth + 1)
        }),
        b't' | b'f' | b'n' => {
            let lit: &[u8] = match b {
                b't' => b"true",
                b'f' => b"false",
                _ => b"null",
            };
            if bytes.get(*pos..*pos + lit.len()) == Some(lit) {
                *pos += lit.len();
                Ok(())
            } else {
                Err(Fallback)
            }
        }
        b'-' | b'0'..=b'9' => {
            skip_json_number(bytes, pos, canonical_compact)?;
            Ok(())
        }
        _ => Err(Fallback),
    }
}

fn scan_edits_array(
    input: &str,
    pos: &mut usize,
    canonical_compact: &mut bool,
) -> Result<(usize, usize), Fallback> {
    let bytes = input.as_bytes();
    let (mut add, mut del) = (0usize, 0usize);
    scan_json_array(bytes, pos, canonical_compact, |p, cc| {
        if bytes.get(*p) != Some(&b'{') {
            return skip_json_value(input, p, cc, 1);
        }
        let (mut elem_old, mut elem_new) = (0usize, 0usize);
        scan_json_object(input, p, cc, |kbytes, p, cc| {
            match kbytes {
                b"new_string" => elem_new = scan_opt_lines(input, p, cc, 2)?.unwrap_or(0),
                b"old_string" => elem_old = scan_opt_lines(input, p, cc, 2)?.unwrap_or(0),
                _ => skip_json_value(input, p, cc, 2)?,
            }
            Ok(())
        })?;
        add += elem_new;
        del += elem_old;
        Ok(())
    })?;
    Ok((add, del))
}

fn scan_todos_array(
    input: &str,
    pos: &mut usize,
    canonical_compact: &mut bool,
) -> Result<Vec<(String, TodoState)>, Fallback> {
    let bytes = input.as_bytes();
    let mut items = Vec::with_capacity(4);
    scan_json_array(bytes, pos, canonical_compact, |p, cc| {
        if bytes.get(*p) != Some(&b'{') {
            return skip_json_value(input, p, cc, 1);
        }
        let mut text_slots: [Option<RawStr<'_>>; 4] = [None; 4];
        let mut status: Option<RawStr<'_>> = None;
        scan_json_object(input, p, cc, |kbytes, p, cc| {
            let slot = match kbytes {
                b"content" => Some(0),
                b"step" => Some(1),
                b"text" => Some(2),
                b"description" => Some(3),
                _ => None,
            };
            if let Some(idx) = slot {
                text_slots[idx] = scan_opt_str(input, p, cc, 2)?;
            } else if kbytes == b"status" {
                status = scan_opt_str(input, p, cc, 2)?;
            } else {
                skip_json_value(input, p, cc, 2)?;
            }
            Ok(())
        })?;
        if let Some(text_raw) = text_slots.into_iter().flatten().next() {
            let st_cow = status.map(RawStr::as_cow);
            if let Some(state) = parse_todo_state(st_cow.as_deref().unwrap_or("")) {
                items.push((text_raw.into_string(), state));
            }
        }
        Ok(())
    })?;
    Ok(items)
}

fn scan_tool_input<const MASK: u8>(input: &str) -> Result<ScannedTool, Fallback> {
    let want_summary = (MASK & SCAN_SUMMARY) != 0;
    let want_files = (MASK & SCAN_FILES) != 0;
    let want_stats = (MASK & SCAN_STATS) != 0;
    let want_todos = (MASK & SCAN_TODOS) != 0;

    let bytes = input.as_bytes();
    let mut pos = 0usize;
    skip_ws_only(bytes, &mut pos);
    if bytes.get(pos) != Some(&b'{') {
        return Err(Fallback);
    }
    let obj_start = pos;
    let mut canonical_compact = want_summary;

    let mut summary_slots: [Option<RawStr<'_>>; 9] = [None; 9];
    let mut file_slots: [Option<RawStr<'_>>; 3] = [None; 3];
    let mut patch_str: Option<RawStr<'_>> = None;
    let mut input_str: Option<RawStr<'_>> = None;

    let mut added: Option<usize> = None;
    let mut removed: Option<usize> = None;
    let mut old_string_lines: Option<usize> = None;
    let mut new_string_lines: Option<usize> = None;
    let mut edits_stats: Option<(usize, usize)> = None;
    let mut content_lines: Option<usize> = None;

    let mut todos_seen = false;
    let mut todos_list: Option<Vec<(String, TodoState)>> = None;
    let mut plan_seen = false;
    let mut plan_list: Option<Vec<(String, TodoState)>> = None;

    scan_json_object(
        input,
        &mut pos,
        &mut canonical_compact,
        |kbytes, pos, cc| {
            // Despacho único por chave top-level.
            match kbytes {
                b"role" | b"command" | b"pattern" | b"url" | b"query" | b"description"
                | b"prompt"
                    if want_summary =>
                {
                    let idx = match kbytes {
                        b"role" => 0,
                        b"command" => 1,
                        b"pattern" => 4,
                        b"url" => 5,
                        b"query" => 6,
                        b"description" => 7,
                        _ => 8,
                    };
                    summary_slots[idx] = scan_opt_str(input, pos, cc, 1)?;
                    if summary_slots[idx].is_some() {
                        *cc = false;
                    }
                }
                b"file_path" | b"path" if want_summary || want_files => {
                    let (s_idx, f_idx) = if kbytes == b"file_path" {
                        (2, 0)
                    } else {
                        (3, 1)
                    };
                    let val = scan_opt_str(input, pos, cc, 1)?;
                    if want_summary {
                        summary_slots[s_idx] = val;
                        if val.is_some() {
                            *cc = false;
                        }
                    }
                    if want_files {
                        file_slots[f_idx] = val;
                    }
                }
                b"notebook_path" if want_files => {
                    file_slots[2] = scan_opt_str(input, pos, cc, 1)?;
                }
                b"added" | b"removed" if want_stats => {
                    let dst = if kbytes == b"added" {
                        &mut added
                    } else {
                        &mut removed
                    };
                    *dst = if bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
                        skip_json_number(bytes, pos, cc)?
                    } else {
                        skip_json_value(input, pos, cc, 1)?;
                        None
                    };
                }
                b"old_string" if want_stats => {
                    old_string_lines = scan_opt_lines(input, pos, cc, 1)?
                }
                b"new_string" if want_stats => {
                    new_string_lines = scan_opt_lines(input, pos, cc, 1)?
                }
                b"content" if want_stats => content_lines = scan_opt_lines(input, pos, cc, 1)?,
                b"edits" if want_stats => {
                    edits_stats = if bytes.get(*pos) == Some(&b'[') {
                        Some(scan_edits_array(input, pos, cc)?)
                    } else {
                        skip_json_value(input, pos, cc, 1)?;
                        None
                    };
                }
                b"patch" if want_files || want_stats => {
                    patch_str = scan_opt_str(input, pos, cc, 1)?
                }
                b"input" if want_files || want_stats => {
                    input_str = scan_opt_str(input, pos, cc, 1)?
                }
                b"todos" | b"plan" if want_todos => {
                    let (seen, list) = if kbytes == b"todos" {
                        (&mut todos_seen, &mut todos_list)
                    } else {
                        (&mut plan_seen, &mut plan_list)
                    };
                    *seen = true;
                    *list = if bytes.get(*pos) == Some(&b'[') {
                        Some(scan_todos_array(input, pos, cc)?)
                    } else {
                        skip_json_value(input, pos, cc, 1)?;
                        None
                    };
                }
                _ => skip_json_value(input, pos, cc, 1)?,
            }
            Ok(())
        },
    )?;
    let obj_end = pos;
    skip_ws_only(bytes, &mut pos);
    if pos != bytes.len() {
        return Err(Fallback);
    }

    let summary = if want_summary {
        if let Some(s) = summary_slots.into_iter().flatten().next() {
            s.into_first_line()
        } else if canonical_compact {
            agent::clip(&input[obj_start..obj_end], 160)
        } else {
            tool_summary_slow(input)
        }
    } else {
        String::new()
    };

    let need_patch_for_files = want_files && file_slots.iter().all(Option::is_none);
    let need_patch_for_stats = want_stats
        && !(added.is_some() && removed.is_some())
        && !(old_string_lines.is_some() && new_string_lines.is_some())
        && edits_stats.is_none()
        && content_lines.is_none();
    let patch_cow = (need_patch_for_files || need_patch_for_stats)
        .then(|| patch_str.or(input_str).map(RawStr::as_cow))
        .flatten();

    let files = if want_files {
        if let Some(p) = file_slots.into_iter().flatten().next() {
            vec![p.into_string()]
        } else if let Some(ref p) = patch_cow {
            patch_files(p)
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let stats = want_stats
        .then(|| {
            added
                .zip(removed)
                .or_else(|| new_string_lines.zip(old_string_lines))
                .or(edits_stats)
                .or_else(|| content_lines.map(|c| (c, 0)))
                .or_else(|| patch_cow.as_deref().and_then(patch_line_stats))
        })
        .flatten();

    let todos = want_todos
        .then(|| {
            if todos_seen {
                todos_list
            } else if plan_seen {
                plan_list
            } else {
                None
            }
            .filter(|v| !v.is_empty())
        })
        .flatten();

    Ok(ScannedTool {
        summary,
        files,
        stats,
        todos,
    })
}

pub(in crate::app) fn tool_summary(input: &str) -> String {
    if let Ok(scanned) = scan_tool_input::<SCAN_SUMMARY>(input) {
        return scanned.summary;
    }
    tool_summary_slow(input)
}

fn tool_summary_slow(input: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(v) => agent::tool_input_summary(&v),
        Err(_) => input.lines().next().unwrap_or("").to_string(),
    }
}
