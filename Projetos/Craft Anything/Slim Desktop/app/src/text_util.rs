//! Helpers de corte, elisão e fronteira UTF-8 compartilhados entre UI, harness e swarm.

/// Recua `i` até uma fronteira UTF-8 válida (no máximo `s.len()`).
pub fn floor_char_boundary(s: &str, max: usize) -> usize {
    let mut i = max.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Avança `i` até uma fronteira UTF-8 válida (no máximo `s.len()`).
pub fn ceil_char_boundary(s: &str, min: usize) -> usize {
    let mut i = min.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Prefixo de `s` que cabe em `max_bytes`, respeitando fronteiras UTF-8.
pub fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    &s[..floor_char_boundary(s, max_bytes)]
}

/// Corta no máximo `max_bytes` bytes acrescentando `\n… (N caracteres omitidos)` quando passa.
pub fn clip_omitted(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let end = floor_char_boundary(s, max_bytes);
    format!("{}\n… ({} caracteres omitidos)", &s[..end], s.len() - end)
}

/// Corta para caber em `max_bytes` colocando `"…"` (no limite inclusive da reticência).
pub fn clip_ellipsis_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    const ELLIPSIS: &str = "…";
    if max_bytes < ELLIPSIS.len() {
        return truncate_utf8(s, max_bytes).to_string();
    }
    let end = floor_char_boundary(s, max_bytes - ELLIPSIS.len());
    format!("{}{ELLIPSIS}", &s[..end])
}

/// Mantém os últimos `max_bytes` bytes de `s` precedidos por `prefix` quando corta.
pub fn tail_bytes(s: &str, max_bytes: usize, prefix: &str) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let start = ceil_char_boundary(s, s.len().saturating_sub(max_bytes));
    format!("{prefix}{}", &s[start..])
}

/// Primeiros `max` caracteres seguidos de `"…"` quando passa.
pub fn elide_chars(s: &str, max: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(max).collect();
    if it.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Corta o meio do texto quando passa de `max` caracteres (guarda mais o fim, onde está o arquivo).
pub fn elide_middle(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    if max < 5 {
        return elide_chars(s, max);
    }
    let head = (max - 1) / 3;
    let tail = max - 1 - head;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}…{end}")
}

/// Uma linha só colapsando todos os espaços, com no máximo `max` caracteres antes de `"…"`.
pub fn one_line(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut chars = 0usize;
    for (i, word) in text.split_whitespace().enumerate() {
        let sep = usize::from(i > 0);
        let wlen = word.chars().count();
        if chars + sep + wlen > max {
            let take = max.saturating_sub(chars + sep);
            if sep > 0 && take > 0 {
                out.push(' ');
            }
            out.extend(word.chars().take(take));
            return format!("{}…", out.trim_end());
        }
        if sep > 0 {
            out.push(' ');
        }
        out.push_str(word);
        chars += sep + wlen;
    }
    out
}

/// Primeira linha não vazia do texto, com espaços colapsados e no máximo `max_chars` caracteres
/// **incluindo** `"…"`.
pub fn first_line_preview(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return String::new();
    };
    let mut out = String::with_capacity(line.len().min(max_chars * 4));
    let mut count = 0usize;
    let mut truncated = false;
    for (i, word) in line.split_whitespace().enumerate() {
        if i > 0 {
            if count + 1 >= max_chars {
                truncated = true;
                break;
            }
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count >= max_chars {
                truncated = true;
                break;
            }
            out.push(ch);
            count += 1;
        }
        if truncated {
            break;
        }
    }
    if truncated {
        while out.chars().count() >= max_chars && !out.is_empty() {
            out.pop();
        }
        while out.ends_with(' ') {
            out.pop();
        }
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_ellipsis_bytes_never_exceeds_max_bytes() {
        for max in 0..=12 {
            let ascii = clip_ellipsis_bytes("abcdefghijkl", max);
            assert!(
                ascii.len() <= max,
                "max={max}: {ascii:?} tem {} bytes",
                ascii.len()
            );
            let utf8 = clip_ellipsis_bytes("ação-ééé-🚀", max);
            assert!(
                utf8.len() <= max,
                "max={max}: {utf8:?} tem {} bytes",
                utf8.len()
            );
        }
        assert_eq!(clip_ellipsis_bytes("abcdef", 4), "a…");
        assert_eq!(clip_ellipsis_bytes("abcd", 4), "abcd");
    }
}
