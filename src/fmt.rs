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
        format!("{:.1}M tok", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k tok", n as f64 / 1_000.0)
    } else {
        format!("{n} tok")
    }
}
