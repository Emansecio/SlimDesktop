//! Erro de cota: o agente pausa em vez de tentar de novo (gastaria cota à toa). Ele volta quando
//! é chamado pelo nome, quando o modelo dele é trocado ou quando você manda mensagem (ver
//! `roster::Control::Pause`).

/// Frases que só aparecem em erro de cota ou de limite de uso.
const PHRASES: [&str; 14] = [
    "resource_exhausted",
    "resource exhausted",
    "quota exceeded",
    "quota_exceeded",
    "exceeded your current quota",
    "insufficient_quota",
    "rate limit",
    "rate_limit",
    "ratelimit",
    "rate-limit",
    "too many requests",
    "usage limit",
    "usage_limit",
    "overloaded_error",
];

/// O texto de erro do agente é de falta de cota ou de limite de uso.
pub fn is_quota_error(text: &str) -> bool {
    // "Disk quota exceeded" é o disco cheio, não a API.
    let t = text.to_ascii_lowercase().replace("disk quota", "");
    PHRASES.iter().any(|p| t.contains(p)) || has_quota_exhaustion(&t) || has_status_429(&t)
}

/// "quota" acompanhado de sinal de esgotamento/limite/cobrança (evita falso positivo em
/// mensagens como "failed to parse quota.rs" ou "missing field quota").
fn has_quota_exhaustion(t: &str) -> bool {
    has_word(t, "quota")
        && [
            "429", "exceed", "exhaust", "limit", "reach", "deplet", "insuff", "out of", "hit",
            "over", "billing", "credit", "cota", "esgot", "ating", "exced",
        ]
        .iter()
        .any(|k| t.contains(k))
}

/// A palavra solta ("quota", não "quotation").
fn has_word(t: &str, w: &str) -> bool {
    let b = t.as_bytes();
    t.match_indices(w).any(|(i, _)| {
        let before = i.checked_sub(1).map(|j| b[j]);
        let after = b.get(i + w.len()).copied();
        !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

/// "429" como código HTTP: número solto e logo depois de "http", "status", "code" ou "error"
/// ("API Error: 429", "HTTP 429"), não uma linha de código ("main.rs:429:5").
fn has_status_429(t: &str) -> bool {
    let b = t.as_bytes();
    t.match_indices("429").any(|(i, _)| {
        let before = i.checked_sub(1).map(|j| b[j]);
        let after = b.get(i + 3).copied();
        if before.is_some_and(|c| c.is_ascii_digit())
            || after.is_some_and(|c| c.is_ascii_digit() || c == b':')
        {
            return false;
        }
        let ctx = &t[t[..i].char_indices().rev().nth(15).map_or(0, |(j, _)| j)..i];
        ["http", "status", "code", "error", "erro"]
            .iter()
            .any(|k| ctx.contains(k))
    })
}
