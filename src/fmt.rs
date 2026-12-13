//! Formatadores compartilhados (números PT-BR, durações, tokens, tempos relativos e plural).

/// Número com vírgula decimal, como se escreve em português ("48,2").
pub fn decimal_br(x: f64, places: usize) -> String {
    format!("{x:.places$}").replacen('.', ",", 1)
}

/// Inteiro com ponto nos milhares ("19.052").
pub fn int_br(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Plural regular em português ("1 passo", "4 passos").
pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Tempo em segundos inteiros: "42 s", "2 min 5 s", "1 h 3 min".
pub fn fmt_secs(s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s.is_multiple_of(60) => format!("{} min", s / 60),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ if s % 3600 / 60 == 0 => format!("{} h", s / 3600),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// Tempo em milissegundos: com uma casa abaixo de 10 s ("4,2 s"), depois como `fmt_secs`.
pub fn fmt_ms(ms: u64) -> String {
    if ms < 9_950 {
        format!("{} s", decimal_br(ms as f64 / 1000.0, 1))
    } else {
        fmt_secs((ms + 500) / 1000)
    }
}

/// Converte token de duração ("776ms", "38s", "2m", "1m 12s", "1,2 s") para o formato PT-BR
/// padronizado com espaço ("776 ms", "38 s", "2 min", "1 min 12 s", "1,2 s"), devolvendo os
/// segundos inteiros quando aplicável.
pub fn parse_duration_token(tok: &str) -> Option<(Option<u64>, String)> {
    let t = tok.trim();
    if let Some(ms) = t.strip_suffix("ms") {
        let num = ms.trim();
        if let Ok(n) = num.parse::<u64>() {
            return Some((None, format!("{n} ms")));
        }
        return None;
    }
    if t.contains('m') || t.contains('h') {
        let mut secs_total: Option<u64> = Some(0);
        let mut matched_any = false;
        let mut rest = t;
        while !rest.is_empty() {
            rest = rest.trim_start();
            let digits_end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            if digits_end == 0 {
                secs_total = None;
                break;
            }
            let val: u64 = match rest[..digits_end].parse() {
                Ok(v) => v,
                Err(_) => {
                    secs_total = None;
                    break;
                }
            };
            let after_num = rest[digits_end..].trim_start();
            let (mult, consumed) = if let Some(tail) = after_num.strip_prefix("min") {
                (60u64, tail)
            } else if let Some(tail) = after_num.strip_prefix('h') {
                (3600u64, tail)
            } else if let Some(tail) = after_num.strip_prefix('m') {
                (60u64, tail)
            } else if let Some(tail) = after_num.strip_prefix('s') {
                (1u64, tail)
            } else {
                secs_total = None;
                break;
            };
            if let Some(acc) = secs_total.as_mut() {
                *acc = acc.saturating_add(val.saturating_mul(mult));
            }
            matched_any = true;
            rest = consumed;
        }
        if matched_any && let Some(s) = secs_total {
            return Some((Some(s), fmt_secs(s)));
        }
    }
    if let Some(s) = t.strip_suffix('s') {
        let num = s.trim();
        if let Ok(n) = num.parse::<u64>() {
            return Some((Some(n), fmt_secs(n)));
        }
        let norm = num.replace(',', ".");
        if let Ok(f) = norm.parse::<f64>()
            && f.is_finite()
            && f >= 0.0
        {
            return Some((None, fmt_ms((f * 1000.0).round() as u64)));
        }
    }
    None
}

/// Extrai o número de um código de saída no formato `"exit N"` ou `"código N"`.
pub fn parse_exit_code(raw: &str) -> Option<&str> {
    let t = raw.trim();
    t.strip_prefix("exit ")
        .or_else(|| t.strip_prefix("código "))
        .map(str::trim)
        .filter(|n| !n.is_empty())
}

/// Formata código de saída para exibição em português ("exit 2" -> "código 2").
pub fn format_exit_code(raw: &str) -> String {
    match parse_exit_code(raw) {
        Some(n) => format!("código {n}"),
        None => raw.trim().to_string(),
    }
}

/// Quanto tempo levou um passo (`started_ms..end_ms`); vazio quando < 1 s ou sem medida.
pub fn step_took(started_ms: u64, end_ms: u64) -> String {
    let d = if started_ms > 0 && end_ms >= started_ms {
        end_ms - started_ms
    } else {
        0
    };
    if d >= 1000 { fmt_ms(d) } else { String::new() }
}

/// Duração curta em uma unidade só ("12 s", "3 min", "2 h").
pub fn compact_secs(s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h", s / 3600),
    }
}

/// Cronômetro ao vivo ("42 s", "2 min 05 s").
pub fn fmt_elapsed(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s < 60 {
        format!("{s} s")
    } else {
        format!("{} min {:02} s", s / 60, s % 60)
    }
}

/// Duração em janela ampla para swarm ("42 s", "3 min", "1 h 05 min").
pub fn span_text(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {:02} min", s / 3600, (s % 3600) / 60),
    }
}

fn relative_time_fmt(ms: u64, now: u64, compact: bool) -> String {
    let d = now.saturating_sub(ms) / 1000;
    let (m, h, day, w) = if compact {
        ("m", "h", "d", "sem")
    } else {
        (" min", " h", " d", " sem")
    };
    match d {
        0..=59 => "agora".into(),
        60..=3599 => format!("{}{m}", d / 60),
        3600..=86_399 => format!("{}{h}", d / 3600),
        86_400..=604_799 => format!("{}{day}", d / 86_400),
        _ => format!("{}{w}", d / 604_800),
    }
}

pub fn relative_time(ms: u64, now: u64) -> String {
    relative_time_fmt(ms, now, false)
}

/// Tempo relativo compacto para a coluna direita das linhas de 1 linha na sidebar (`2m`, `4h`, `1d`,
/// `3sem`). A semana leva "sem": só "s" leria como segundos.
pub fn compact_relative_time(ms: u64, now: u64) -> String {
    relative_time_fmt(ms, now, true)
}

/// Quantidade de tokens legível: "920 tokens", "18 mil tokens", "1,4 mi tokens".
pub fn fmt_tokens(n: u64) -> String {
    let scaled = |div: f64, unit: &str| {
        let mut s = decimal_br(n as f64 / div, 1);
        if let Some(whole) = s.strip_suffix(",0") {
            s = whole.to_string();
        }
        format!("{s} {unit} tokens")
    };
    if n >= 999_950 {
        scaled(1_000_000.0, "mi")
    } else if n >= 1_000 {
        scaled(1_000.0, "mil")
    } else {
        format!("{n} tokens")
    }
}

/// Contagem compacta de tokens para badges de subagente (`450 tok`, `1,2k tok`, `2,5M tok`).
pub fn compact_tokens_short(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{}M tok", decimal_br(n as f64 / 1_000_000.0, 1))
    } else if n >= 1_000 {
        format!("{}k tok", decimal_br(n as f64 / 1_000.0, 1))
    } else {
        format!("{n} tok")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_tokens_short_uses_brazilian_decimal() {
        assert_eq!(compact_tokens_short(450), "450 tok");
        assert_eq!(compact_tokens_short(1_200), "1,2k tok");
        assert_eq!(compact_tokens_short(15_400), "15,4k tok");
        assert_eq!(compact_tokens_short(2_500_000), "2,5M tok");
    }
}
