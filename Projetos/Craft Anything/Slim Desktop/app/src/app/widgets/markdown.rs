use crate::app::*;
/// Alinhamento de coluna em tabela Markdown (`:---`, `:---:`, `---:`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum TableAlign {
    Left,
    Center,
    Right,
}

/// Tipo de destaque GFM em citação (`> [!NOTE]`, `> [!WARNING]`, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    const TABLE: [(&'static str, Self, &'static str, &'static str); 5] = [
        ("[!NOTE]", Self::Note, "i", "Nota"),
        ("[!TIP]", Self::Tip, "✦", "Dica"),
        ("[!IMPORTANT]", Self::Important, "!", "Importante"),
        ("[!WARNING]", Self::Warning, "⚠", "Atenção"),
        ("[!CAUTION]", Self::Caution, "✕", "Cuidado"),
    ];

    fn parse(line: &str) -> Option<(Self, &str)> {
        let t = line.trim();
        Self::TABLE.iter().find_map(|&(tag, kind, _, _)| {
            let rest = t.strip_prefix(tag)?;
            (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| (kind, rest.trim()))
        })
    }

    fn tag(self) -> &'static str {
        Self::TABLE.iter().find(|r| r.1 == self).map_or("", |r| r.0)
    }

    fn meta(self, p: &Palette) -> (&'static str, &'static str, Color32) {
        let (_, _, icon, label) = Self::TABLE.iter().find(|r| r.1 == self).copied().unwrap();
        let accent = match self {
            Self::Note => p.info,
            Self::Tip => p.success,
            Self::Important => p.accent,
            Self::Warning => p.warning,
            Self::Caution => p.danger,
        };
        (icon, label, accent)
    }
}

/// Bloco de Markdown que o app sabe mostrar.
#[derive(Debug, PartialEq, Hash)]
pub(in crate::app) enum MdBlock {
    Para(String),
    Heading {
        level: u8,
        text: String,
    },
    /// Item de lista: nível (recuo), marcador ("•" ou "3.") e texto, com as linhas de continuação.
    Item {
        level: usize,
        marker: String,
        text: String,
    },
    /// Caixa de tarefa (`- [ ]` ou `- [x]`).
    Check {
        level: usize,
        done: bool,
        text: String,
    },
    Quote {
        callout: Option<CalloutKind>,
        text: String,
    },
    Code {
        lang: String,
        text: String,
    },
    /// Linha divisória (`---`, `***`, `- - -`).
    Rule,
    /// Tabela em Markdown (`| a | b |`).
    Table {
        rows: Vec<Vec<String>>,
        header: bool,
        align: Vec<TableAlign>,
    },
}

pub(in crate::app) fn is_md_rule(t: &str) -> bool {
    let t = t.trim();
    let Some(first) = t.chars().next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 0usize;
    for ch in t.chars() {
        if ch == first {
            count += 1;
        } else if ch != ' ' && ch != '\t' {
            return false;
        }
    }
    count >= 3
}

fn strip_bullet(t: &str) -> Option<&str> {
    ["- ", "* ", "+ "].iter().find_map(|b| t.strip_prefix(b))
}

pub(in crate::app) fn check_marker(t: &str) -> Option<(bool, &str)> {
    let rest = strip_bullet(t)?;
    if let Some(body) = rest.strip_prefix("[ ] ") {
        Some((false, body))
    } else {
        ["[x] ", "[X] "]
            .iter()
            .find_map(|m| rest.strip_prefix(m))
            .map(|body| (true, body))
    }
}

#[inline]
fn count_run(bytes: &[u8], i: usize, ch: u8) -> usize {
    let mut n = 0usize;
    while i + n < bytes.len() && bytes[i + n] == ch {
        n += 1;
    }
    n
}

/// Divide uma linha de tabela respeitando `\|` escapado e `|` dentro de código inline (`` `a | b` ``).
fn split_table_cells(t: &str, require_outer_pipes: bool) -> Option<Vec<String>> {
    let t = t.trim();
    if require_outer_pipes && !(t.starts_with('|') && t.ends_with('|') && t.len() >= 3) {
        return None;
    }
    if !t.contains('|') {
        return None;
    }
    let inner = t
        .strip_prefix('|')
        .unwrap_or(t)
        .strip_suffix('|')
        .unwrap_or_else(|| t.strip_prefix('|').unwrap_or(t));
    // Se terminou com `\|` escapado, o `|` pertence à última célula (não era pipe externo).
    let inner = if t.ends_with("\\|") {
        t.strip_prefix('|').unwrap_or(t)
    } else {
        inner
    };
    let mut cells = Vec::new();
    let mut cur = String::new();
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
            cur.push('|');
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let n = count_run(bytes, i, b'`');
            if let Some(close) = find_backtick_close(&inner[i + n..], n) {
                cur.push_str(&inner[i..i + n + close + n]);
                i += n + close + n;
                continue;
            }
            cur.push_str(&inner[i..i + n]);
            i += n;
            continue;
        }
        if bytes[i] == b'|' {
            cells.push(cur.trim().to_string());
            cur.clear();
            i += 1;
            continue;
        }
        let ch = inner[i..].chars().next().unwrap_or(' ');
        cur.push(ch);
        i += ch.len_utf8();
    }
    cells.push(cur.trim().to_string());
    if cells.len() < 2 && !require_outer_pipes {
        return None;
    }
    Some(cells)
}

pub(in crate::app) fn parse_table_row(t: &str) -> Option<Vec<String>> {
    split_table_cells(t, true)
}

pub(in crate::app) fn parse_table_sep(cells: &[String]) -> Option<Vec<TableAlign>> {
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for c in cells {
        let s = c.trim();
        if s.is_empty() || !s.contains('-') || !s.chars().all(|ch| matches!(ch, '-' | ':')) {
            return None;
        }
        let left = s.starts_with(':');
        let right = s.ends_with(':');
        let align = match (left, right) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        };
        aligns.push(align);
    }
    Some(aligns)
}

pub(in crate::app) enum FenceEvent<'a> {
    Opened(&'a str),
    Closed,
    Inside,
    None,
}

pub(in crate::app) fn step_fence<'a>(
    open: &mut Option<(u8, usize)>,
    trimmed_line: &'a str,
) -> FenceEvent<'a> {
    let Some((fch, flen, finfo)) = parse_fence(trimmed_line) else {
        return if open.is_some() {
            FenceEvent::Inside
        } else {
            FenceEvent::None
        };
    };
    match *open {
        Some((och, olen)) => {
            if fch == och && flen >= olen && finfo.trim().is_empty() {
                *open = None;
                FenceEvent::Closed
            } else {
                FenceEvent::Inside
            }
        }
        None => {
            if fch != b'`' || !finfo.contains('`') {
                *open = Some((fch, flen));
                FenceEvent::Opened(finfo)
            } else {
                FenceEvent::None
            }
        }
    }
}

/// Detecta cerca de código (3+ crases ou 3+ tils). Retorna `(caractere, quantidade, info)`.
fn parse_fence(t: &str) -> Option<(u8, usize, &str)> {
    let b = t.as_bytes();
    let ch = *b.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let count = count_run(b, 0, ch);
    (count >= 3).then_some((ch, count, &t[count..]))
}

/// Calcula o nível de recuo de uma lista expandindo `\t` para 4 colunas.
fn indent_level(line: &str) -> usize {
    let mut cols = 0usize;
    for b in line.bytes() {
        match b {
            b' ' => cols += 1,
            b'\t' => cols += 4,
            _ => break,
        }
    }
    (cols / 2).min(3)
}

/// Detecta títulos `# ` até `###### ` (removendo `#` opcionais de fechamento no fim).
fn parse_heading(t: &str) -> Option<(u8, &str)> {
    let level = t.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = t[level..].strip_prefix(' ')?;
    let cleaned = rest.trim_end();
    let cleaned = cleaned
        .strip_suffix(|c: char| c == '#')
        .map(|s| s.trim_end_matches('#'))
        .filter(|s| s.ends_with(' ') || s.is_empty())
        .map_or(cleaned, str::trim_end);
    Some((level as u8, cleaned))
}

/// Marcador de lista no começo da linha (sem o recuo): "- ", "* ", "+ ", "1. " ou "1) ".
pub(in crate::app) fn list_marker(t: &str) -> Option<(String, &str)> {
    if let Some(rest) = strip_bullet(t) {
        return Some(("•".to_string(), rest));
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((format!("{}.", &t[..digits]), r));
        }
    }
    None
}

/// Separa o texto em blocos: parágrafos, títulos (H1–H6), itens de lista, checkboxes, citações
/// (com callouts GFM), tabelas (com alinhamento), divisores e código (cercas N-árias e `~~~`).
pub(in crate::app) fn md_blocks(text: &str) -> Vec<MdBlock> {
    let mut out = Vec::new();
    let mut cur: Option<MdBlock> = None;
    let mut fence: Option<(u8, usize)> = None;
    let mut code: Option<(String, String)> = None;
    let lines: Vec<&str> = text.lines().collect();
    for (idx, &line) in lines.iter().enumerate() {
        let t = line.trim_start();
        match step_fence(&mut fence, t) {
            FenceEvent::Opened(finfo) => {
                out.extend(cur.take());
                code = Some((finfo.trim().chars().take(48).collect(), String::new()));
                continue;
            }
            FenceEvent::Closed => {
                let (lang, body) = code.take().unwrap();
                out.push(MdBlock::Code {
                    lang,
                    text: body.trim_end().to_string(),
                });
                continue;
            }
            FenceEvent::Inside => {
                if let Some((_, body)) = &mut code {
                    body.push_str(line);
                    body.push('\n');
                }
                continue;
            }
            FenceEvent::None => {}
        }
        if t.is_empty() {
            out.extend(cur.take());
            continue;
        }
        if is_md_rule(t) {
            out.extend(cur.take());
            out.push(MdBlock::Rule);
            continue;
        }
        let in_table = matches!(cur, Some(MdBlock::Table { .. }));
        let table_cells = parse_table_row(t).or_else(|| {
            if in_table {
                split_table_cells(t, false)
            } else {
                // Tabela sem pipes externos (`Col A | Col B` seguido por `--- | ---`).
                let next_t = lines.get(idx + 1).map(|l| l.trim_start())?;
                let next_cells = split_table_cells(next_t, false)?;
                parse_table_sep(&next_cells)?;
                split_table_cells(t, false)
            }
        });
        if let Some(cells) = table_cells {
            match &mut cur {
                Some(MdBlock::Table {
                    rows,
                    header,
                    align,
                }) => {
                    if rows.len() == 1 && !*header {
                        if let Some(al) = parse_table_sep(&cells) {
                            *header = true;
                            *align = al;
                        } else {
                            rows.push(cells);
                        }
                    } else {
                        rows.push(cells);
                    }
                }
                _ => {
                    out.extend(cur.take());
                    cur = Some(MdBlock::Table {
                        rows: vec![cells],
                        header: false,
                        align: Vec::new(),
                    });
                }
            }
            continue;
        }
        if let Some((level, h)) = parse_heading(t) {
            out.extend(cur.take());
            out.push(MdBlock::Heading {
                level,
                text: h.to_string(),
            });
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            let q = q.strip_prefix(' ').unwrap_or(q);
            match &mut cur {
                Some(MdBlock::Quote { text: acc, .. }) => {
                    if !acc.is_empty() {
                        acc.push('\n');
                    }
                    acc.push_str(q);
                }
                _ => {
                    out.extend(cur.take());
                    let (callout, body) = match CalloutKind::parse(q) {
                        Some((kind, rest)) => (Some(kind), rest),
                        None => (None, q),
                    };
                    cur = Some(MdBlock::Quote {
                        callout,
                        text: body.to_string(),
                    });
                }
            }
            continue;
        }
        if let Some((done, rest)) = check_marker(t) {
            out.extend(cur.take());
            cur = Some(MdBlock::Check {
                level: indent_level(line),
                done,
                text: rest.to_string(),
            });
            continue;
        }
        if let Some((marker, rest)) = list_marker(t) {
            out.extend(cur.take());
            cur = Some(MdBlock::Item {
                level: indent_level(line),
                marker,
                text: rest.to_string(),
            });
            continue;
        }
        // Linha comum: continua o bloco aberto (no item e na citação, como continuação do texto).
        match &mut cur {
            Some(MdBlock::Item { text, .. } | MdBlock::Check { text, .. }) => {
                text.push(' ');
                text.push_str(t);
            }
            Some(MdBlock::Quote { text: acc, .. }) => {
                if !acc.is_empty() {
                    acc.push(' ');
                }
                acc.push_str(t);
            }
            Some(MdBlock::Para(acc)) => {
                acc.push('\n');
                acc.push_str(line);
            }
            _ => {
                out.extend(cur.take());
                cur = Some(MdBlock::Para(line.to_string()));
            }
        }
    }
    // Bloco aberto e ainda sem fecho (a resposta está chegando): já é código, mesmo vazio, para
    // não aparecer como texto e pular para bloco quando o fecho chegar.
    if let Some((lang, body)) = code {
        out.push(MdBlock::Code {
            lang,
            text: body.trim_end().to_string(),
        });
    }
    out.extend(cur);
    out
}

pub(in crate::app) const MD_CACHE_MAX: usize = 512;

type BlockSigsCache = HashMap<usize, (std::sync::Weak<[MdBlock]>, std::sync::Arc<[u64]>)>;
std::thread_local! {
    static BLOCK_SIGS: std::cell::RefCell<BlockSigsCache> =
        std::cell::RefCell::new(HashMap::new());
}

fn record_block_sigs(blocks: &std::sync::Arc<[MdBlock]>) {
    if blocks.is_empty() {
        return;
    }
    let ptr = blocks.as_ptr() as usize;
    let weak = std::sync::Arc::downgrade(blocks);
    let sigs: std::sync::Arc<[u64]> = blocks.iter().map(block_sig).collect::<Vec<_>>().into();
    BLOCK_SIGS.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= MD_CACHE_MAX {
            map.retain(|_, (w, _)| w.strong_count() > 0);
            if map.len() >= MD_CACHE_MAX {
                map.clear();
            }
        }
        map.insert(ptr, (weak, sigs));
    });
}

pub(in crate::app) fn cached_block_sigs(blocks: &[MdBlock]) -> Option<std::sync::Arc<[u64]>> {
    if blocks.is_empty() {
        return None;
    }
    let ptr = blocks.as_ptr() as usize;
    BLOCK_SIGS.with(|c| {
        let mut map = c.borrow_mut();
        let hit = map.get(&ptr).and_then(|(w, sigs)| {
            w.upgrade()
                .filter(|arc| arc.len() >= blocks.len())
                .map(|_| std::sync::Arc::clone(sigs))
        });
        if hit.is_none() {
            map.remove(&ptr);
        }
        hit
    })
}

pub(in crate::app) fn md_blocks_cached(
    cache: &mut HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
    text: &str,
) -> std::sync::Arc<[MdBlock]> {
    let key = text_sig(text);
    if let Some((cached_text, blocks)) = cache.get(&key)
        && cached_text == text
    {
        if cached_block_sigs(blocks).is_none() {
            record_block_sigs(blocks);
        }
        return std::sync::Arc::clone(blocks);
    }
    if cache.len() >= MD_CACHE_MAX {
        cache.clear();
    }
    let blocks: std::sync::Arc<[MdBlock]> = md_blocks(text).into();
    record_block_sigs(&blocks);
    cache.insert(key, (text.to_string(), std::sync::Arc::clone(&blocks)));
    blocks
}

/// Encontra o maior prefixo de `body` encerrado em linha em branco fora de cerca de código,
/// seguro para parse incremental durante o streaming sem alterar os blocos seguintes.
pub(in crate::app) fn find_stable_md_split(body: &str) -> usize {
    let mut open_fence: Option<(u8, usize)> = None;
    let mut pos = 0usize;
    let mut last_split = 0usize;
    for chunk in body.split_inclusive('\n') {
        pos += chunk.len();
        let t = chunk.trim_end_matches(['\r', '\n']).trim_start();
        if matches!(step_fence(&mut open_fence, t), FenceEvent::None)
            && t.is_empty()
            && chunk.ends_with('\n')
        {
            last_split = pos;
        }
    }
    last_split
}

/// Igual a `find_stable_md_split(body)`, mas só relê a partir de `stable`, um corte já devolvido
/// para um prefixo idêntico de `body`: ele fica no começo de linha e fora de cerca de código,
/// então a varredura do resto começa com `open_fence = None`. O custo por frame passa a ser O(Δ).
#[cfg(test)]
pub(in crate::app) fn find_stable_md_split_from(body: &str, stable: usize) -> usize {
    stable + find_stable_md_split(&body[stable..])
}

pub(in crate::app) fn block_sig(b: &MdBlock) -> u64 {
    crate::util::hash_of(b)
}

/// Texto do agente com Markdown: títulos (H1–H6), listas alinhadas, checkboxes, citações e
/// callouts GFM, tabelas com Markdown inline, divisores, blocos de código, `código`, **negrito**,
/// *itálico*, ~~tachado~~ e links.
pub(in crate::app) fn markdown_lite_cached_styled(
    ui: &mut Ui,
    text: &str,
    p: &Palette,
    cache: &mut HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
    style: MdStyle,
) {
    let blocks = md_blocks_cached(cache, text);
    markdown_lite_blocks_styled(ui, &blocks, p, 0, None, style);
}

#[cfg(test)]
pub(in crate::app) fn markdown_lite_blocks(ui: &mut Ui, blocks: &[MdBlock], p: &Palette) {
    markdown_lite_blocks_styled(
        ui,
        blocks,
        p,
        0,
        None,
        MdStyle::of(
            &theme::CHAT_COMFY,
            theme::FS_READ,
            theme::CHAT_COMFY.line_height,
        ),
    );
}

/// Corpo, entrelinha e ritmo vertical de um texto em Markdown.
#[derive(Clone, Copy)]
pub(in crate::app) struct MdStyle {
    pub(in crate::app) size: f32,
    pub(in crate::app) line_h: f32,
    pub(in crate::app) block_gap: f32,
    pub(in crate::app) intro_list_gap: f32,
    pub(in crate::app) list_gap: f32,
    pub(in crate::app) heading_before: f32,
    pub(in crate::app) streaming: bool,
    pub(in crate::app) partial: bool,
    pub(in crate::app) rich_bg: bool,
}

impl MdStyle {
    pub(in crate::app) fn of(den: &theme::ChatDensity, size: f32, line_h: f32) -> Self {
        MdStyle {
            size,
            line_h,
            block_gap: den.md_block_gap,
            intro_list_gap: den.md_intro_list_gap,
            list_gap: den.md_list_gap,
            heading_before: den.md_heading_before,
            streaming: false,
            partial: false,
            rich_bg: false,
        }
    }

    pub(in crate::app) fn with_rich_bg(mut self, rich_bg: bool) -> Self {
        self.rich_bg = rich_bg;
        self
    }
}

/// Reconstrói em Markdown uma seção começando no título `start` até o próximo título de nível
/// igual ou mais alto, para o botão rápido de copiar seção.
fn section_markdown(blocks: &[MdBlock], start: usize) -> String {
    let Some(MdBlock::Heading { level, .. }) = blocks.get(start) else {
        return String::new();
    };
    let mut out = String::new();
    for (idx, b) in blocks.iter().enumerate().skip(start) {
        if idx > start
            && let MdBlock::Heading { level: next_lv, .. } = b
            && next_lv <= level
        {
            break;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        match b {
            MdBlock::Para(t) => out.push_str(t),
            MdBlock::Heading { level: lv, text } => {
                out.push_str(&"#".repeat(*lv as usize));
                out.push(' ');
                out.push_str(text);
            }
            MdBlock::Item {
                level: lv,
                marker,
                text,
            } => {
                out.push_str(&"  ".repeat(*lv));
                if marker == "•" {
                    out.push_str("- ");
                } else {
                    out.push_str(marker);
                    out.push(' ');
                }
                out.push_str(text);
            }
            MdBlock::Check {
                level: lv,
                done,
                text,
            } => {
                out.push_str(&"  ".repeat(*lv));
                out.push_str(if *done { "- [x] " } else { "- [ ] " });
                out.push_str(text);
            }
            MdBlock::Quote { callout, text } => {
                if let Some(c) = callout {
                    out.push_str("> ");
                    out.push_str(c.tag());
                    if !text.is_empty() {
                        out.push('\n');
                    }
                }
                for (li, l) in text.lines().enumerate() {
                    if li > 0 {
                        out.push('\n');
                    }
                    out.push_str("> ");
                    out.push_str(l);
                }
            }
            MdBlock::Code { lang, text } => {
                out.push_str("```");
                out.push_str(lang);
                out.push('\n');
                out.push_str(text);
                out.push_str("\n```");
            }
            MdBlock::Rule => out.push_str("---"),
            MdBlock::Table {
                rows,
                header,
                align,
            } => {
                for (ri, row) in rows.iter().enumerate() {
                    if ri > 0 {
                        out.push('\n');
                    }
                    out.push_str("| ");
                    out.push_str(&row.join(" | "));
                    out.push_str(" |");
                    if *header && ri == 0 {
                        out.push_str("\n|");
                        for ci in 0..row.len() {
                            let sep = match align.get(ci).copied().unwrap_or(TableAlign::Left) {
                                TableAlign::Left => " --- |",
                                TableAlign::Center => " :---: |",
                                TableAlign::Right => " ---: |",
                            };
                            out.push_str(sep);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Calcula uma largura uniforme para a coluna do marcador numa sequência contígua de itens
/// numerados no mesmo nível (evita que o texto pule para a direita ao passar de `9.` para `10.`).
fn ordered_marker_width(blocks: &[MdBlock], k: usize, level: usize, ui: &Ui, font: &FontId) -> f32 {
    let mut max_digits = 0usize;
    // Olha para trás e para frente na sequência contígua de itens.
    let mut lo = k;
    while lo > 0 && matches!(blocks[lo - 1], MdBlock::Item { .. } | MdBlock::Check { .. }) {
        lo -= 1;
    }
    let mut hi = k + 1;
    while hi < blocks.len() && matches!(blocks[hi], MdBlock::Item { .. } | MdBlock::Check { .. }) {
        hi += 1;
    }
    for b in &blocks[lo..hi] {
        if let MdBlock::Item {
            level: lv, marker, ..
        } = b
            && *lv == level
            && marker != "•"
        {
            max_digits = max_digits.max(marker.len());
        }
    }
    let sample = match max_digits {
        0..=2 => "8.",
        3 => "88.",
        _ => "888.",
    };
    ui.painter()
        .layout_no_wrap(sample.to_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x
        .max(14.0)
        + 8.0
}

#[derive(Clone, Copy)]
struct MdCtx<'a> {
    p: &'a Palette,
    style: MdStyle,
    prose_w: f32,
}

fn md_heading(
    ui: &mut Ui,
    mc: MdCtx<'_>,
    blocks: &[MdBlock],
    (k, k_global): (usize, usize),
    level: u8,
    text: &str,
) {
    let MdCtx { p, style, prose_w } = mc;
    if k_global > 0 {
        let mult = match level {
            1 => 1.6,
            2 => 1.2,
            3 => 0.85,
            _ => 0.65,
        };
        ui.add_space(style.heading_before * mult);
    }
    let h_size = if style.size >= theme::FS_READ {
        match level {
            1 => theme::FS_PAGE,
            2 => theme::FS_H2,
            3 => theme::FS_TITLE,
            _ => theme::FS_READ,
        }
    } else {
        match level {
            1 => style.size + 2.5,
            2 => style.size + 1.5,
            _ => style.size + 0.5,
        }
    };
    let h_color = if level >= 4 {
        p.ink
    } else {
        theme::strong_ink(p)
    };
    let can_copy_sec = !style.streaming && !style.partial && level <= 2 && blocks.len() > 1;
    let text_w = if can_copy_sec {
        (prose_w - 28.0).max(80.0)
    } else {
        prose_w
    };
    let r = top_down(ui, text_w, |ui| {
        md_text_styled_rich(ui, text, p, h_color, h_size, 1.3, true, style.rich_bg)
    });
    if can_copy_sec {
        let band = egui::Rect::from_min_max(r.min, egui::pos2(r.left() + prose_w, r.bottom()));
        if ui.rect_contains_pointer(band.expand(4.0)) {
            let btn_r = egui::Rect::from_min_size(
                egui::pos2(r.left() + prose_w - 22.0, r.center().y - 11.0),
                Vec2::splat(22.0),
            );
            child_in(
                ui,
                btn_r,
                Layout::centered_and_justified(egui::Direction::LeftToRight),
                |slot| {
                    if bar_icon(slot, "⧉", "Copiar esta seção", p).clicked() {
                        slot.ctx().copy_text(section_markdown(blocks, k));
                    }
                },
            );
        }
    }
    if level == 1 && style.size >= theme::FS_READ {
        ui.add_space(3.0);
        let (hr, _) = ui.allocate_exact_size(Vec2::new(prose_w, 1.0), Sense::hover());
        ui.painter().hline(
            hr.x_range(),
            hr.center().y,
            Stroke::new(1.0, p.border.gamma_multiply(0.85)),
        );
    }
    // Quem desenha uma resposta longa recolhe onde fica cada título (o índice no alto).
    ui.data_mut(|d| {
        if let Some(mut tops) = d.get_temp::<Vec<f32>>(heading_sink_id()) {
            tops.push(r.top());
            d.insert_temp(heading_sink_id(), tops);
        }
    });
}

fn md_list_row(
    ui: &mut Ui,
    mc: MdCtx<'_>,
    level: usize,
    mark_w: f32,
    text: &str,
    body_color: Color32,
    paint_mark: impl FnOnce(&mut Ui, egui::Rect),
) {
    let MdCtx { p, style, prose_w } = mc;
    top_down(ui, prose_w, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(level as f32 * 20.0 + 4.0);
            let (r, _) = ui
                .allocate_exact_size(Vec2::new(mark_w, style.size * style.line_h), Sense::hover());
            paint_mark(ui, r);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                md_text_styled_rich(
                    ui,
                    text,
                    p,
                    body_color,
                    style.size,
                    style.line_h,
                    false,
                    style.rich_bg,
                );
            });
        });
    });
}

fn md_quote(ui: &mut Ui, mc: MdCtx<'_>, callout: Option<CalloutKind>, text: &str) {
    let MdCtx { p, style, prose_w } = mc;
    let (bar_c, header, tint) = match callout {
        Some(kind) => {
            let (icon, label, accent) = kind.meta(p);
            (accent, Some((icon, label, accent)), Some(accent))
        }
        None => (p.border_strong, None, None),
    };
    let surface = theme::adaptive_surface(p, theme::SurfaceRole::Quote, style.rich_bg, tint);
    let r = top_down(ui, prose_w, |ui| {
        egui::Frame::new()
            .fill(surface.fill)
            .stroke(Stroke::new(1.0, surface.stroke))
            .corner_radius(CornerRadius::same(theme::RADIUS_S))
            .inner_margin(Margin {
                left: 15,
                right: 12,
                top: 8,
                bottom: 8,
            })
            .show(ui, |ui| {
                ui.set_width((prose_w - 27.0).max(80.0));
                if let Some((icon, label, accent)) = header {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for s in [icon, label] {
                            ui.label(
                                RichText::new(s)
                                    .font(theme::semibold(theme::FS_SMALL))
                                    .color(accent),
                            );
                        }
                    });
                    if !text.is_empty() {
                        ui.add_space(3.0);
                    }
                }
                if !text.is_empty() {
                    md_text_styled_rich(
                        ui,
                        text,
                        p,
                        if callout.is_some() { p.ink } else { p.text2 },
                        style.size,
                        style.line_h,
                        false,
                        style.rich_bg,
                    );
                }
            })
            .response
            .rect
    });
    let bar_r = egui::Rect::from_min_max(
        egui::pos2(r.left() + 1.0, r.top() + 3.0),
        egui::pos2(r.left() + 4.0, r.bottom() - 3.0),
    );
    rect_fill(ui.painter(), bar_r, theme::RADIUS_XXS, bar_c);
}

fn table_markdown(rows: &[Vec<String>], header: bool) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (ri, row) in rows.iter().enumerate() {
        out.push('|');
        for ci in 0..cols {
            out.push(' ');
            let cell = row.get(ci).map(String::as_str).unwrap_or("");
            out.push_str(&cell.replace('|', "\\|").replace('\n', " "));
            out.push_str(" |");
        }
        out.push('\n');
        if header && ri == 0 {
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out
}

fn md_table(
    ui: &mut Ui,
    mc: MdCtx<'_>,
    k_global: usize,
    avail_w: f32,
    rows: &[Vec<String>],
    header: bool,
    align: &[TableAlign],
) {
    let MdCtx { p, style, .. } = mc;
    let rich_bg = style.rich_bg;
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return;
    }
    let col_max_w = if cols == 2 {
        ((avail_w - 28.0) * 0.68).max(140.0)
    } else {
        ((avail_w - 24.0) / cols.min(4) as f32).clamp(110.0, 320.0)
    };
    let surface = theme::adaptive_surface(p, theme::SurfaceRole::CodeBlock, rich_bg, None);
    let head_bg = p.surface.lerp_to_gamma(p.raised, 0.45);
    let stripe_bg = surface.fill.lerp_to_gamma(p.surface, 0.55);
    let top_r = theme::BLOCK_RADIUS.saturating_sub(1);
    let table_id = ui.scope_id().with(("md-table", k_global));
    let grid_id = ui.scope_id().with(("md-grid", k_global));
    let table_r = egui::Frame::new()
        .fill(surface.fill)
        .stroke(Stroke::new(1.0, surface.stroke))
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .show(ui, |ui| {
            let scroll_out = egui::ScrollArea::horizontal()
                .id_salt(table_id)
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    let mut row_bottoms: Vec<(f32, bool)> = Vec::with_capacity(rows.len());
                    let mut row_bands: Vec<(f32, f32)> = Vec::with_capacity(rows.len());
                    let hover_slot = ui.painter().add(egui::Shape::Noop);
                    let grid_r = egui::Grid::new(grid_id)
                        .num_columns(cols)
                        .spacing(Vec2::ZERO)
                        .show(ui, |ui| {
                            for (ri, row) in rows.iter().enumerate() {
                                let is_head = header && ri == 0;
                                let row_fill = if is_head {
                                    head_bg
                                } else if ri % 2 == 0 {
                                    stripe_bg
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let row_top = ui.cursor().top();
                                let mut max_bottom = row_top;
                                for ci in 0..cols {
                                    let cell = row.get(ci).map(String::as_str).unwrap_or("");
                                    let cell_layout =
                                        match align.get(ci).copied().unwrap_or(TableAlign::Left) {
                                            TableAlign::Left => Layout::top_down(Align::LEFT),
                                            TableAlign::Center => Layout::top_down(Align::Center),
                                            TableAlign::Right => Layout::top_down(Align::RIGHT),
                                        };
                                    let cell_radius = if is_head {
                                        CornerRadius {
                                            nw: if ci == 0 { top_r } else { 0 },
                                            ne: if ci + 1 == cols { top_r } else { 0 },
                                            sw: 0,
                                            se: 0,
                                        }
                                    } else {
                                        CornerRadius::ZERO
                                    };
                                    let cell_r = egui::Frame::new()
                                        .fill(row_fill)
                                        .corner_radius(cell_radius)
                                        .inner_margin(Margin::symmetric(
                                            12,
                                            if is_head { 7 } else { 6 },
                                        ))
                                        .show(ui, |ui| {
                                            ui.set_max_width(col_max_w);
                                            ui.with_layout(cell_layout, |ui| {
                                                let (ink, lh, bold) = if is_head {
                                                    (theme::strong_ink(p), 1.35, true)
                                                } else {
                                                    (p.ink, 1.4, false)
                                                };
                                                md_text_styled_rich(
                                                    ui,
                                                    cell,
                                                    p,
                                                    ink,
                                                    theme::FS_SMALL,
                                                    lh,
                                                    bold,
                                                    rich_bg,
                                                );
                                            });
                                        })
                                        .response
                                        .rect;
                                    max_bottom = max_bottom.max(cell_r.bottom());
                                }
                                if !is_head {
                                    row_bands.push((row_top, max_bottom));
                                }
                                if ri + 1 < rows.len() {
                                    row_bottoms.push((max_bottom, is_head));
                                }
                                ui.end_row();
                            }
                        })
                        .response
                        .rect;
                    if let Some((top, bottom)) = row_bands.into_iter().find(|&(t, b)| {
                        let band = egui::Rect::from_min_max(
                            egui::pos2(grid_r.left(), t),
                            egui::pos2(grid_r.right(), b),
                        );
                        ui.rect_contains_pointer(band)
                    }) {
                        let band = egui::Rect::from_min_max(
                            egui::pos2(grid_r.left(), top),
                            egui::pos2(grid_r.right(), bottom),
                        );
                        ui.painter().set(
                            hover_slot,
                            egui::Shape::rect_filled(
                                band,
                                CornerRadius::ZERO,
                                p.hover.gamma_multiply(0.32),
                            ),
                        );
                    }
                    for (y, is_head) in row_bottoms {
                        let c = if is_head {
                            p.border_strong.gamma_multiply(0.65)
                        } else {
                            p.border.gamma_multiply(0.55)
                        };
                        ui.painter().hline(grid_r.x_range(), y, Stroke::new(1.0, c));
                    }
                });
            scroll_fades_x(ui, &scroll_out, surface.fill);
        })
        .response
        .rect;
    floating_actions(ui, table_r, table_id.with("copy"), surface.fill, |slot| {
        if bar_icon(slot, "⧉", "Copiar tabela em Markdown", p).clicked() {
            slot.ctx().copy_text(table_markdown(rows, header));
        }
    });
}

pub(in crate::app) fn markdown_lite_blocks_styled(
    ui: &mut Ui,
    blocks: &[MdBlock],
    p: &Palette,
    k_offset: usize,
    next_block: Option<&MdBlock>,
    style: MdStyle,
) {
    // Depois do último bloco, nada: quem desenha a mensagem decide o que vem embaixo.
    let MdStyle { size, line_h, .. } = style;
    type BlockHeightsKey = (u64, u32, u32, u32, u32, u32, u32, u8);
    std::thread_local! {
        static BLOCK_HEIGHTS: std::cell::RefCell<HashMap<BlockHeightsKey, f32>> = std::cell::RefCell::new(HashMap::new());
    }
    let large = blocks.len() > 24 && !style.streaming;
    let cached_sigs = large.then(|| cached_block_sigs(blocks)).flatten();
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let zoom_bits = ui.ctx().zoom_factor().to_bits();
    let spacing_y = ui.spacing().item_spacing.y;
    let spacing_bits = spacing_y.to_bits();
    let size_bits = size.to_bits();
    let lh_bits = line_h.to_bits();
    let clip = ui.clip_rect().expand(240.0);
    for (k, b) in blocks.iter().enumerate() {
        let k_global = k_offset + k;
        let next = blocks
            .get(k + 1)
            .or((k + 1 == blocks.len()).then_some(next_block).flatten());
        let next_is_item = matches!(next, Some(MdBlock::Item { .. } | MdBlock::Check { .. }));
        let is_last = k + 1 == blocks.len() && next_block.is_none();
        let gap = if is_last { 0.0 } else { style.block_gap };
        let trailing_space = match b {
            MdBlock::Heading { .. } => 0.0,
            MdBlock::Check { .. } | MdBlock::Item { .. } => {
                if next_is_item {
                    style.list_gap - spacing_y
                } else {
                    gap
                }
            }
            // Parágrafo logo antes de lista: aproxima a lista que ele introduz (evita vão invertido).
            MdBlock::Para(_) if next_is_item => style.intro_list_gap,
            _ => gap,
        };
        let avail_w = ui.available_width();
        let prose_w = if size >= theme::FS_READ {
            avail_w.min(theme::PROSE_MAX)
        } else {
            avail_w
        };
        let code_id = ui.scope_id().with(("md-code", k_global));
        let code_flags = if matches!(b, MdBlock::Code { .. }) {
            u8::from(temp_flag(ui, code_id.with("quebra-linhas")))
                | (u8::from(temp_flag(ui, code_id.with("expandido"))) << 1)
        } else {
            0
        };
        let block_key = (large && !matches!(b, MdBlock::Heading { .. })).then(|| {
            let sig = cached_sigs
                .as_deref()
                .and_then(|s| s.get(k).copied())
                .unwrap_or_else(|| block_sig(b));
            (
                sig,
                avail_w.to_bits(),
                ppp_bits,
                zoom_bits,
                spacing_bits,
                size_bits,
                lh_bits,
                code_flags,
            )
        });
        if let Some(key) = block_key
            && let Some(ch) = BLOCK_HEIGHTS.with(|c| c.borrow().get(&key).copied())
        {
            let top = ui.cursor().top();
            if top > clip.bottom() || top + ch < clip.top() {
                if ch > 0.0 {
                    ui.allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover());
                }
                if trailing_space != 0.0 {
                    ui.add_space(trailing_space);
                }
                continue;
            }
        }
        let mc = MdCtx { p, style, prose_w };
        let y0 = ui.cursor().top();
        match b {
            MdBlock::Para(t) => top_down(ui, prose_w, |ui| {
                md_text_styled_rich(
                    ui,
                    t.trim_end(),
                    p,
                    p.ink,
                    size,
                    line_h,
                    false,
                    style.rich_bg,
                );
            }),
            MdBlock::Heading { level, text } => {
                md_heading(ui, mc, blocks, (k, k_global), *level, text);
            }
            MdBlock::Code { lang, text } => {
                code_block_styled(
                    ui,
                    text,
                    Some(lang),
                    p,
                    code_id,
                    style.streaming && is_last,
                    style.rich_bg,
                );
            }
            MdBlock::Rule => {
                ui.add_space(theme::SPACE_S);
                let (r, _) = ui.allocate_exact_size(Vec2::new(prose_w, 1.0), Sense::hover());
                ui.painter().hline(
                    r.x_range(),
                    r.center().y,
                    Stroke::new(1.0, p.border_strong.gamma_multiply(0.55)),
                );
                ui.add_space(theme::SPACE_XS);
            }
            MdBlock::Check { level, done, text } => {
                let body_c = if *done { p.text2 } else { p.ink };
                md_list_row(ui, mc, *level, 22.0, text, body_c, |ui, r| {
                    let box_r = egui::Rect::from_center_size(
                        r.left_center() + Vec2::new(7.0, 0.0),
                        Vec2::splat(13.0),
                    );
                    if *done {
                        rect_fill(ui.painter(), box_r, theme::RADIUS_XS, p.success);
                        paint_icon(
                            ui.painter(),
                            box_r.center(),
                            "✓",
                            10.0,
                            if p.dark { p.page } else { Color32::WHITE },
                        );
                    } else {
                        ui.painter().rect_stroke(
                            box_r,
                            CornerRadius::same(theme::RADIUS_XS),
                            Stroke::new(1.2, p.border_strong),
                            egui::StrokeKind::Inside,
                        );
                    }
                });
            }
            MdBlock::Item {
                level,
                marker,
                text,
            } => {
                let is_bullet = marker == "•";
                let font = FontId::proportional(size);
                let mark_w = if is_bullet {
                    16.0
                } else {
                    ordered_marker_width(blocks, k, *level, ui, &font)
                };
                let shown = if is_bullet {
                    match level {
                        0 => "•",
                        1 => "◦",
                        _ => "▪",
                    }
                } else {
                    marker.as_str()
                };
                md_list_row(ui, mc, *level, mark_w, text, p.ink, |ui, r| {
                    let (pos, align, col) = if is_bullet {
                        (r.left_center(), egui::Align2::LEFT_CENTER, p.text3)
                    } else {
                        (
                            egui::pos2(r.right() - 8.0, r.center().y),
                            egui::Align2::RIGHT_CENTER,
                            p.text2,
                        )
                    };
                    ui.painter().text(pos, align, shown, font, col);
                });
            }
            MdBlock::Quote { callout, text } => md_quote(ui, mc, *callout, text),
            MdBlock::Table {
                rows,
                header,
                align,
            } => md_table(ui, mc, k_global, avail_w, rows, *header, align),
        }
        if let Some(key) = block_key {
            let advanced = ui.cursor().top() - y0;
            let bh = if advanced > 0.0 {
                (advanced - spacing_y).max(0.0)
            } else {
                0.0
            };
            BLOCK_HEIGHTS.with(|c| {
                let mut map = c.borrow_mut();
                if map.len() >= 1024 {
                    let mut keep = true;
                    map.retain(|_, _| {
                        keep = !keep;
                        keep
                    });
                }
                map.insert(key, bh);
            });
        }
        if trailing_space != 0.0 {
            ui.add_space(trailing_space);
        }
    }
}

pub(in crate::app) fn find_highlight_id() -> Id {
    ids::find_highlight()
}

/// Posição do último glifo desenhado por `md_text_sized` durante o streaming, para pintar o cursor
/// via `Painter` sem concatenar caracteres no Markdown (evita invalidar o cache de layout).
pub(in crate::app) fn caret_sink_id() -> Id {
    ids::caret_sink()
}

/// Um parágrafo com marcação no meio do texto. Os links abrem no navegador (só http, https e mailto).
pub(in crate::app) fn md_text(ui: &mut Ui, text: &str, p: &Palette, color: Color32) {
    md_text_styled_rich(
        ui,
        text,
        p,
        color,
        theme::FS_READ,
        theme::CHAT_COMFY.line_height,
        false,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn md_text_styled_rich(
    ui: &mut Ui,
    text: &str,
    p: &Palette,
    color: Color32,
    size: f32,
    line_h: f32,
    semibold_base: bool,
    rich_bg: bool,
) -> egui::Rect {
    use std::rc::Rc;
    // Nunca cachear Arc<Galley> entre quadros: o atlas de fontes pode realocar texturas e invalidar UVs.
    // Cacheamos o LayoutJob em Rc (sem clonar links/strings por quadro) e revalidamos code_rects via Weak<Galley>.
    struct Entry {
        text: String,
        job: egui::text::LayoutJob,
        links: Vec<(std::ops::Range<usize>, String)>,
        weak: std::sync::Weak<egui::Galley>,
        rects: Vec<egui::Rect>,
    }
    type Cache = HashMap<(u64, usize, u32, [u8; 4], u64, u32, u32, u32, u32, bool), Rc<Entry>>;
    std::thread_local! {
        static CACHE: std::cell::RefCell<Cache> = std::cell::RefCell::new(HashMap::new());
    }
    let avail_w = ui.available_width();
    let key = (
        text_sig(text),
        text.len(),
        avail_w.to_bits(),
        color.to_array(),
        palette_key(p),
        ui.ctx().pixels_per_point().to_bits(),
        ui.ctx().zoom_factor().to_bits(),
        size.to_bits(),
        line_h.to_bits(),
        semibold_base,
    );
    let cached = CACHE.with(|c| c.borrow().get(&key).filter(|e| e.text == text).cloned());
    let (galley, entry_rc) = match cached {
        Some(entry) => {
            let galley = ui.painter().layout_job(entry.job.clone());
            if entry
                .weak
                .upgrade()
                .is_some_and(|prev| std::sync::Arc::ptr_eq(&prev, &galley))
            {
                (galley, entry)
            } else {
                let fresh = inline_code_rects(&galley);
                let updated = Rc::new(Entry {
                    text: entry.text.clone(),
                    job: entry.job.clone(),
                    links: entry.links.clone(),
                    weak: std::sync::Arc::downgrade(&galley),
                    rects: fresh,
                });
                CACHE.with(|c| {
                    c.borrow_mut().insert(key, updated.clone());
                });
                (galley, updated)
            }
        }
        None => {
            let (mut job, links) =
                inline_job_styled_ext(text, p, size, line_h, color, semibold_base);
            job.wrap.max_width = avail_w;
            let galley = ui.painter().layout_job(job.clone());
            let code_rects = inline_code_rects(&galley);
            let entry = Rc::new(Entry {
                text: text.to_string(),
                job,
                links,
                weak: std::sync::Arc::downgrade(&galley),
                rects: code_rects,
            });
            CACHE.with(|c| {
                let mut map = c.borrow_mut();
                if map.len() >= 256 {
                    // Fica o que ainda tem galley viva (desenhado há pouco); saem as versões
                    // antigas do texto em streaming.
                    map.retain(|_, e| e.weak.strong_count() > 0);
                    if map.len() >= 256 {
                        map.clear();
                    }
                }
                map.insert(key, entry.clone());
            });
            (galley, entry)
        }
    };
    let links = &entry_rc.links;
    // O fundo do `código` e dos trechos buscados vão por baixo do texto, com cantos arredondados.
    let slot = ui.painter().add(egui::Shape::Noop);
    let resp = ui.add(egui::Label::new(galley.clone()).selectable(true));
    let rect = resp.rect;
    let at = rect.min.to_vec2();
    // Se o streaming pediu a posição do cursor, anota a extremidade do último glifo desta galley.
    record_caret_sink(ui, &galley, at);
    let inline_style = theme::adaptive_surface(p, theme::SurfaceRole::InlineCode, rich_bg, None);
    let pill_stroke = Stroke::new(1.0, inline_style.stroke);
    let mut shapes: Vec<egui::Shape> = entry_rc
        .rects
        .iter()
        .map(|r| {
            egui::Shape::Rect(egui::epaint::RectShape::new(
                r.translate(at),
                CornerRadius::same(theme::RADIUS_XS),
                inline_style.fill,
                pill_stroke,
                egui::StrokeKind::Inside,
            ))
        })
        .collect();
    push_find_rects(ui, &galley, at, p, &mut shapes);
    ui.painter().set(slot, egui::Shape::Vec(shapes));
    if links.is_empty() {
        return rect;
    }
    let Some(pos) = resp.hover_pos() else {
        return rect;
    };
    let local = pos - at;
    if !galley.rect.expand(4.0).contains(local) {
        return rect;
    }
    let ci = galley.cursor_from_pos(local.to_vec2()).index.0;
    if let Some((range, url)) = links
        .iter()
        .find(|(r, _)| r.contains(&ci) || (ci == r.end && ci > r.start))
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let clicked = resp.clicked();
        let (file_opt, tip, stroke_w) = if let Some(file) = url.strip_prefix(FILE_LINK) {
            (Some(file), format!("Abrir {file} no painel"), 1.0)
        } else {
            (None, url.clone(), 1.2)
        };
        for span_r in galley_span_rects(&galley, std::slice::from_ref(range), Vec2::ZERO) {
            let y = at.y + span_r.bottom() - 1.5;
            ui.painter().hline(
                at.x + span_r.left()..=at.x + span_r.right(),
                y,
                Stroke::new(stroke_w, p.info),
            );
        }
        resp.on_hover_text(tip);
        if clicked {
            if let Some(file) = file_opt {
                set_temp(ui.ctx(), file_request_id(), file.to_string());
            } else {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
    }
    rect
}

/// Estilo de um trecho do texto: negrito, itálico, tachado, código inline e, nos links, o endereço.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Span {
    pub(in crate::app) text: String,
    pub(in crate::app) bold: bool,
    pub(in crate::app) italic: bool,
    pub(in crate::app) strike: bool,
    pub(in crate::app) code: bool,
    pub(in crate::app) link: Option<String>,
}

/// Endereço que pode virar link: só http, https e mailto, sem espaços.
pub(in crate::app) fn safe_url(u: &str) -> Option<String> {
    let ok = ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| u.starts_with(s))
        && !u.contains(char::is_whitespace);
    ok.then(|| u.to_string())
}

#[derive(Clone)]
struct InlineState {
    bold: bool,
    italic: bool,
    strike: bool,
    link: Option<String>,
}

/// Avança sobre um escape `\x` ou trecho entre crases no Markdown; `None` se `bytes[i]` não for nenhum dos dois.
fn skip_md_escape_or_code(s: &str, i: usize, skip_code: bool) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes[i] == b'\\' && i + 1 < bytes.len() {
        return Some(i + 1 + s[i + 1..].chars().next().map_or(0, char::len_utf8));
    }
    if skip_code && bytes[i] == b'`' {
        let n = count_run(bytes, i, b'`');
        let mut next = i + n;
        if let Some(close) = find_backtick_close(&s[next..], n) {
            next += close + n;
        }
        return Some(next);
    }
    None
}

/// Verifica se existe delimitador duplo (`**`, `__`, `~~`) ou simples (`*`, `_`) de fechamento à frente fora de crases.
fn has_closer(after: &str, ch: u8, double: bool, word_bound: bool) -> bool {
    let bytes = after.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = skip_md_escape_or_code(after, i, true) {
            i = next;
            continue;
        }
        if bytes[i] == ch {
            let run = count_run(bytes, i, ch);
            // Duplo casa 2+; simples só fecha em `run == 1` ou `***` (`run == 3`).
            let step = if double {
                if bytes.get(i + 1) == Some(&ch) { 2 } else { 1 }
            } else {
                run
            };
            let hits = if double {
                step == 2
            } else {
                run == 1 || run == 3
            };
            if hits {
                let prev_ws = after[..i]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace);
                let next_alnum = after[i + step..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
                if !prev_ws && (!word_bound || !next_alnum) {
                    return true;
                }
            }
            i += step;
            continue;
        }
        i += after[i..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Localiza a próxima sequência exata de `n` crases em `s` (não precedida nem seguida de crase).
fn find_backtick_close(s: &str, n: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = count_run(bytes, i, b'`');
            if run == n {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// Faz o parse de `[rótulo](url)` (ou `![alt](url)`) aceitando crases no rótulo e parênteses balanceados na URL.
/// Retorna `(rótulo, url, bytes_consumidos)`.
fn parse_md_link(rest: &str) -> Option<(&str, &str, usize)> {
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    // Encontra o `]` correspondente respeitando escapes, crases e colchetes aninhados.
    let mut i = 1usize;
    let mut bracket_depth = 0usize;
    let mut close_bracket = None;
    while i < bytes.len() {
        if let Some(next) = skip_md_escape_or_code(rest, i, true) {
            i = next;
            continue;
        }
        if bytes[i] == b'[' {
            bracket_depth += 1;
        } else if bytes[i] == b']' {
            if bracket_depth == 0 {
                close_bracket = Some(i);
                break;
            }
            bracket_depth -= 1;
        }
        i += 1;
    }
    let mid = close_bracket?;
    if rest.get(mid..mid + 2) != Some("](") {
        return None;
    }
    // Encontra o `)` de fecho da URL balanceando parênteses internos (ex.: Wikipedia).
    let url_start = mid + 2;
    let mut j = url_start;
    let mut paren_depth = 0usize;
    let mut close_paren = None;
    while j < bytes.len() {
        if let Some(next) = skip_md_escape_or_code(rest, j, false) {
            j = next;
            continue;
        }
        match bytes[j] {
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    close_paren = Some(j);
                    break;
                }
                paren_depth -= 1;
            }
            b if b.is_ascii_whitespace() => break,
            _ => {}
        }
        j += 1;
    }
    let end = close_paren?;
    let (label, url) = (&rest[1..mid], &rest[url_start..end]);
    (!url.is_empty()).then_some((label, url, end + 1))
}

fn decode_html_inline(rest: &str) -> Option<(&'static str, usize)> {
    if let Some(len) = [4usize, 5, 6].into_iter().find(|&l| {
        rest.get(..l).is_some_and(|s| {
            s.eq_ignore_ascii_case("<br>")
                || s.eq_ignore_ascii_case("<br/>")
                || s.eq_ignore_ascii_case("<br />")
        })
    }) {
        return Some(("\n", len));
    }
    for (ent, rep) in [
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&nbsp;", " "),
    ] {
        if rest.starts_with(ent) {
            return Some((rep, ent.len()));
        }
    }
    None
}

fn parse_autolink(rest: &str) -> Option<(&str, String)> {
    let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let mut url = rest[..len].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    while url.ends_with(')') {
        let opens = url.bytes().filter(|&b| b == b'(').count();
        let closes = url.bytes().filter(|&b| b == b')').count();
        if closes > opens {
            url = url[..url.len() - 1].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        } else {
            break;
        }
    }
    safe_url(url).map(|u| (url, u))
}

fn parse_inline_into(seg: &str, mut state: InlineState, depth: u8, out: &mut Vec<Span>) {
    let mut buf = String::new();
    let flush = |out: &mut Vec<Span>, buf: &mut String, st: &InlineState| {
        if !buf.is_empty() {
            out.push(Span {
                text: std::mem::take(buf),
                bold: st.bold,
                italic: st.italic,
                strike: st.strike,
                code: false,
                link: st.link.clone(),
            });
        }
    };
    // Máscaras de lookahead negativo: quando um delimitador varre até o fim de `seg` sem encontrar
    // fechamento, nenhuma ocorrência posterior na mesma string encontrará fechamento (evita O(N²)).
    const NO_DBL_STAR: u8 = 1 << 0;
    const NO_DBL_UNDER: u8 = 1 << 1;
    const NO_DBL_TILDE: u8 = 1 << 2;
    const NO_SGL_STAR: u8 = 1 << 3;
    const NO_SGL_UNDER: u8 = 1 << 4;
    let mut no_closer: u8 = 0;
    let mut no_backtick_mask: u32 = 0;
    let bytes = seg.as_bytes();
    let mut i = 0usize;
    while i < seg.len() {
        let rest = &seg[i..];
        let b0 = bytes[i];
        // Escape com barra invertida antes de pontuação ASCII de Markdown.
        if b0 == b'\\'
            && let Some(&next_b) = bytes.get(i + 1)
            && matches!(
                next_b,
                b'*' | b'_'
                    | b'`'
                    | b'~'
                    | b'['
                    | b']'
                    | b'('
                    | b')'
                    | b'\\'
                    | b'|'
                    | b'!'
                    | b'<'
                    | b'>'
            )
        {
            buf.push(next_b as char);
            i += 2;
            continue;
        }
        // Código inline com 1 ou mais crases (`foo`, ``a ` b``).
        if b0 == b'`' {
            let n = count_run(bytes, i, b'`');
            let after = &seg[i + n..];
            let bt_bit = (n > 0 && n <= 32).then(|| 1u32 << (n - 1));
            let known_missing = bt_bit.is_some_and(|bit| (no_backtick_mask & bit) != 0);
            if !known_missing && let Some(close) = find_backtick_close(after, n) {
                flush(out, &mut buf, &state);
                let mut raw = &after[..close];
                if raw.len() >= 2
                    && raw.starts_with(' ')
                    && raw.ends_with(' ')
                    && raw.bytes().any(|b| b != b' ')
                {
                    raw = &raw[1..raw.len() - 1];
                }
                if !raw.is_empty() {
                    out.push(Span {
                        text: raw.to_string(),
                        bold: state.bold,
                        italic: state.italic,
                        strike: state.strike,
                        code: true,
                        link: state.link.clone(),
                    });
                }
                i += n + close + n;
                continue;
            }
            if let Some(bit) = bt_bit {
                no_backtick_mask |= bit;
            }
            for _ in 0..n {
                buf.push('`');
            }
            i += n;
            continue;
        }
        // HTML leve: `<br>`, `&amp;`, `&lt;`, `&gt;`, `&quot;`.
        if (b0 == b'<' || b0 == b'&')
            && let Some((rep, len)) = decode_html_inline(rest)
        {
            buf.push_str(rep);
            i += len;
            continue;
        }
        // Negrito (`**`, `__`), tachado (`~~`) e itálico (`*`, `_`).
        if let Some((delim, double, word_bound, reject_same, bit, slot)) = match b0 {
            b'*' if rest.starts_with("**") => Some(("**", true, false, false, NO_DBL_STAR, 0u8)),
            b'_' if rest.starts_with("__") => Some(("__", true, true, true, NO_DBL_UNDER, 0)),
            b'~' if rest.starts_with("~~") => Some(("~~", true, false, true, NO_DBL_TILDE, 1)),
            b'*' => Some(("*", false, false, true, NO_SGL_STAR, 2)),
            b'_' => Some(("_", false, true, true, NO_SGL_UNDER, 2)),
            _ => None,
        } {
            let after = &rest[delim.len()..];
            let prev_ch = seg[..i].chars().next_back();
            let next_ch = after.chars().next();
            let active = match slot {
                0 => state.bold,
                1 => state.strike,
                _ => state.italic,
            };
            let opens = !active
                && (no_closer & bit) == 0
                && (!word_bound || !prev_ch.is_some_and(char::is_alphanumeric))
                && next_ch.is_some_and(|c| !c.is_whitespace() && (!reject_same || c != b0 as char))
                && (has_closer(after, b0, double, word_bound) || {
                    no_closer |= bit;
                    false
                });
            let closes = active
                && !prev_ch.is_none_or(char::is_whitespace)
                && (!word_bound || !next_ch.is_some_and(char::is_alphanumeric));
            if closes || opens {
                flush(out, &mut buf, &state);
                match slot {
                    0 => state.bold = !state.bold,
                    1 => state.strike = !state.strike,
                    _ => state.italic = !state.italic,
                }
                i += delim.len();
                continue;
            }
            if double {
                buf.push_str(delim);
                i += delim.len();
                continue;
            }
        }
        // Imagem `![alt](url)` ou Link `[rótulo](url)` com sub-parse do rótulo.
        if depth == 0 && state.link.is_none() && (b0 == b'[' || rest.starts_with("![")) {
            let is_img = b0 == b'!';
            let link_slice = if is_img { &rest[1..] } else { rest };
            if let Some((label, raw_url, consumed)) = parse_md_link(link_slice)
                && let Some(url) = safe_url(raw_url).or_else(|| file_link_url(raw_url))
                && (!label.is_empty() || is_img)
            {
                flush(out, &mut buf, &state);
                let inner_label = if label.is_empty() { "imagem" } else { label };
                let child = InlineState {
                    link: Some(url),
                    ..state.clone()
                };
                parse_inline_into(inner_label, child, depth + 1, out);
                i += consumed + usize::from(is_img);
                continue;
            }
        }
        // Autolink `https://...` / `http://...` com preservação de parênteses balanceados.
        if state.link.is_none()
            && (rest.starts_with("https://") || rest.starts_with("http://"))
            && (i == 0 || seg[..i].ends_with(|c: char| c.is_whitespace() || c == '('))
            && let Some((url, u)) = parse_autolink(rest)
        {
            flush(out, &mut buf, &state);
            out.push(Span {
                text: url.to_string(),
                bold: state.bold,
                italic: state.italic,
                strike: state.strike,
                code: false,
                link: Some(u),
            });
            i += url.len();
            continue;
        }
        let ch = rest.chars().next().unwrap_or(' ');
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(out, &mut buf, &state);
}

/// Lê `código`, **negrito**, __negrito__, *itálico*, _itálico_, ~~tachado~~, [texto](url),
/// escapes e endereços soltos (https://…) numa única passagem.
pub(in crate::app) fn inline_spans(seg: &str) -> Vec<Span> {
    let mut out = Vec::new();
    parse_inline_into(
        seg,
        InlineState {
            bold: false,
            italic: false,
            strike: false,
            link: None,
        },
        0,
        &mut out,
    );
    out
}

/// Monta o texto com `código` em fonte fixa (o fundo vem de `inline_code_rects`), **negrito**,
/// *itálico*, ~~tachado~~ e links. Devolve também onde está cada link, em índices de letra.
#[cfg(test)]
pub(in crate::app) fn inline_job(
    text: &str,
    p: &Palette,
    size: f32,
    color: Color32,
) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, String)>) {
    inline_job_styled_ext(text, p, size, theme::CHAT_COMFY.line_height, color, false)
}

pub(in crate::app) fn inline_job_styled_ext(
    text: &str,
    p: &Palette,
    size: f32,
    line_h: f32,
    color: Color32,
    semibold_base: bool,
) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, String)>) {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    let mut chars = 0usize;
    let base_font = if semibold_base {
        theme::semibold(size)
    } else {
        FontId::proportional(size)
    };
    let normal = TextFormat {
        font_id: base_font,
        color,
        line_height: Some(size * line_h),
        ..Default::default()
    };
    let strong = if color == p.ink {
        theme::strong_ink(p)
    } else {
        color
    };
    let bold_font = if size <= theme::FS_SMALL {
        theme::medium(size)
    } else {
        theme::semibold(size)
    };
    let mono_sz = if size < theme::FS_READ {
        theme::MONO_SMALL
    } else {
        theme::MONO
    };
    let code_base = TextFormat {
        font_id: FontId::monospace(mono_sz),
        color: theme::strong_ink(p),
        line_height: Some(size * line_h),
        valign: Align::Center,
        ..Default::default()
    };
    let spans = inline_spans(text);
    let mut prev_code = false;
    let mut prev_last_char: Option<char> = None;
    for sp in spans {
        let first_char = sp.text.chars().next();
        let pad = if sp.code {
            match prev_last_char {
                None => CODE_PAD_X,
                Some(c) if c.is_whitespace() => CODE_PAD_X * 0.5,
                Some('(' | '[' | '{' | '"' | '\'') => CODE_PAD_X + 0.5,
                Some(_) => CODE_PAD_X + 1.0,
            }
        } else if prev_code {
            match first_char {
                None => 0.0,
                Some(c) if c.is_whitespace() => CODE_PAD_X * 0.5,
                Some(')' | ']' | '}' | ',' | '.' | ':' | ';' | '!' | '?') => CODE_PAD_X + 0.5,
                Some(_) => CODE_PAD_X + 1.0,
            }
        } else {
            0.0
        };
        let n = sp.text.chars().count();
        let mut f = if sp.code {
            code_base.clone()
        } else {
            let mut f = normal.clone();
            if sp.bold {
                f.font_id = bold_font.clone();
                f.color = strong;
            }
            f.italics = sp.italic;
            f
        };
        if sp.strike {
            f.strikethrough = Stroke::new(1.0, f.color.gamma_multiply(0.75));
        }
        if let Some(url) = sp.link {
            f.color = p.info;
            f.underline = Stroke::new(1.0, p.info.gamma_multiply(0.45));
            links.push((chars..chars + n, url));
        } else if sp.code
            && let Some(path) = file_ref(&sp.text)
        {
            f.underline = Stroke::new(1.0, p.info.gamma_multiply(0.35));
            links.push((chars..chars + n, format!("{FILE_LINK}{path}")));
        }
        job.append(&sp.text, pad, f);
        prev_code = sp.code;
        prev_last_char = sp.text.chars().next_back();
        chars += n;
    }
    (job, links)
}

/// Folga horizontal do fundo do código no meio do texto.
pub(in crate::app) const CODE_PAD_X: f32 = 3.0;

/// Retângulos (relativos à galley) do fundo de cada trecho de código, linha a linha.
pub(in crate::app) fn inline_code_rects(galley: &egui::Galley) -> Vec<egui::Rect> {
    // Trechos mono do texto, em índices de letra (a galley numera as letras, não os bytes).
    let sections = &galley.job.sections;
    let is_mono =
        |s: &egui::text::LayoutSection| s.format.font_id.family == egui::FontFamily::Monospace;
    if !sections.iter().any(is_mono) {
        return Vec::new();
    }
    // Uma passada só: os trechos vêm em ordem, então a contagem de letras anda junto com eles.
    let text = &galley.job.text;
    let mut mono: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut byte, mut chars) = (0, 0);
    for s in sections.iter() {
        let (a, b) = (s.byte_range.start.0, s.byte_range.end.0);
        chars += text[byte..a].chars().count();
        let len = text[a..b].chars().count();
        if is_mono(s) {
            mono.push(chars..chars + len);
        }
        chars += len;
        byte = b;
    }
    galley_span_rects(galley, &mono, Vec2::new(CODE_PAD_X, 1.5))
}

pub(in crate::app) fn find_match_rects(galley: &egui::Galley, q: &str) -> Vec<egui::Rect> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let text = &galley.job.text;
    let lower = text.to_lowercase();
    let mut spans = Vec::new();
    if lower.len() == text.len() {
        let (mut from, mut chars, mut last_b) = (0, 0, 0);
        while let Some(rel) = lower[from..].find(&q) {
            let start_b = from + rel;
            let end_b = start_b + q.len();
            if text.is_char_boundary(start_b) && text.is_char_boundary(end_b) {
                chars += text[last_b..start_b].chars().count();
                let len = text[start_b..end_b].chars().count();
                spans.push(chars..chars + len);
                chars += len;
                last_b = end_b;
            }
            from = end_b;
        }
    } else {
        // Fallback seguro para Unicode onde `.to_lowercase()` altera o tamanho em bytes (ex.: `İ`, `ẞ`).
        let mut lower_buf = String::with_capacity(lower.len());
        let mut byte_to_char: Vec<(usize, usize)> = Vec::new();
        for (ci, ch) in text.chars().enumerate() {
            byte_to_char.push((lower_buf.len(), ci));
            for lc in ch.to_lowercase() {
                lower_buf.push(lc);
            }
        }
        let total_chars = byte_to_char.len();
        byte_to_char.push((lower_buf.len(), total_chars));
        let mut from = 0usize;
        while let Some(rel) = lower_buf[from..].find(&q) {
            let start_b = from + rel;
            let end_b = start_b + q.len();
            let s_idx = byte_to_char.partition_point(|&(b, _)| b < start_b);
            let e_idx = byte_to_char.partition_point(|&(b, _)| b < end_b);
            if let (Some(&(_, sc)), Some(&(_, ec))) =
                (byte_to_char.get(s_idx), byte_to_char.get(e_idx))
                && ec > sc
            {
                spans.push(sc..ec);
            }
            from = end_b;
        }
    }
    if spans.is_empty() {
        return Vec::new();
    }
    galley_span_rects(galley, &spans, Vec2::new(1.5, 1.0))
}

pub(in crate::app) fn galley_span_rects(
    galley: &egui::Galley,
    spans: &[std::ops::Range<usize>],
    pad: Vec2,
) -> Vec<egui::Rect> {
    let mut out = Vec::new();
    let mut ci = 0;
    let mut at = 0;
    for placed in &galley.rows {
        let mut run: Option<egui::Rect> = None;
        for g in &placed.row.glyphs {
            while at < spans.len() && spans[at].end <= ci {
                at += 1;
            }
            let hit = spans.get(at).is_some_and(|r| r.contains(&ci));
            ci += 1;
            if hit {
                let top = g.pos.y - g.font_ascent;
                let r = egui::Rect::from_min_max(
                    egui::pos2(g.pos.x, top),
                    egui::pos2(g.pos.x + g.advance_width, top + g.font_height),
                )
                .translate(placed.pos.to_vec2());
                run = Some(run.map_or(r, |a| a.union(r)));
            } else if let Some(r) = run.take() {
                out.push(r.expand2(pad));
            }
        }
        if let Some(r) = run {
            out.push(r.expand2(pad));
        }
        ci += usize::from(placed.ends_with_newline);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_block_sigs_matches_block_sig_for_all_variants() {
        let md = "\
# Heading

Paragraph with **bold** and `code`.

- list item
- [x] checked task

> plain quote

> [!NOTE] callout quote

---

```rust
let x = 1;
```

| Col A | Col B |
| :--- | ---: |
| 1 | 2 |
";
        let mut cache = HashMap::new();
        let blocks = md_blocks_cached(&mut cache, md);
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Heading { .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Para(_))));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Item { .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Check { .. })));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, MdBlock::Quote { callout: None, .. }))
        );
        assert!(blocks.iter().any(|b| matches!(
            b,
            MdBlock::Quote {
                callout: Some(_),
                ..
            }
        )));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Rule)));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Code { .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Table { .. })));

        let sigs = cached_block_sigs(&blocks).expect("cached signatures must exist");
        assert_eq!(sigs.len(), blocks.len());
        for (sig, block) in sigs.iter().zip(blocks.iter()) {
            assert_eq!(*sig, block_sig(block));
        }

        // Prefix slice (used when a long reply is folded) also hits the precomputed sigs.
        let prefix_sigs = cached_block_sigs(&blocks[..3]).expect("prefix slice must hit cache");
        assert_eq!(&prefix_sigs[..3], &sigs[..3]);
    }
}
