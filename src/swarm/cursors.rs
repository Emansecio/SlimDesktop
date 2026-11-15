//! Até onde cada agente leu o quadro. Um arquivo por agente (`cursors/<nome>`): cada servidor MCP
//! só grava o do seu agente, então não há escrita concorrente no mesmo arquivo. Gravado à parte do
//! quadro: se falhar, o post já está salvo e só a posição de leitura se perde.

use super::mentions::{self, COORDINATOR};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn file(dir: &Path, member: &str) -> io::Result<PathBuf> {
    // O nome vira nome de arquivo: só os formatos válidos de agente, nada de `..` ou `/`.
    if member != COORDINATOR && mentions::check_name(member).is_err() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("nome de agente inválido: {member:?}")));
    }
    Ok(dir.join("cursors").join(member))
}

/// Grava de forma atômica (arquivo temporário e troca de nome).
pub fn save(dir: &Path, member: &str, n: u64) -> io::Result<()> {
    let path = file(dir, member)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Único por processo e por gravação (duas threads do mesmo processo não colidem).
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{seq}", std::process::id()));
    fs::write(&tmp, n.to_string())?;
    fs::rename(&tmp, &path)
}

/// 0 quando o agente ainda não leu nada (ou o arquivo sumiu ou não é número).
pub fn load(dir: &Path, member: &str) -> u64 {
    file(dir, member).ok().and_then(|p| fs::read_to_string(p).ok()).and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// Todos os cursores (ignora temporários e nomes inválidos).
pub fn load_all(dir: &Path) -> HashMap<String, u64> {
    let Ok(rd) = fs::read_dir(dir.join("cursors")) else { return HashMap::new() };
    rd.filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name == COORDINATOR || mentions::check_name(name).is_ok())
        .map(|name| {
            let n = load(dir, &name);
            (name, n)
        })
        .collect()
}
