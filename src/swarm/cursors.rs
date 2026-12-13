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
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("nome de agente inválido: {member:?}"),
        ));
    }
    Ok(dir.join("cursors").join(member))
}

/// Grava de forma atômica (arquivo temporário e troca de nome).
pub fn save(dir: &Path, member: &str, n: u64) -> io::Result<()> {
    let path = file(dir, member)?;
    crate::store::write_atomic(&path, n.to_string().as_bytes())
}

/// 0 quando o agente ainda não leu nada (ou o arquivo sumiu ou não é número).
pub fn load(dir: &Path, member: &str) -> u64 {
    file(dir, member)
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// Todos os cursores (ignora temporários e nomes inválidos).
pub fn load_all(dir: &Path) -> HashMap<String, u64> {
    let Ok(rd) = fs::read_dir(dir.join("cursors")) else {
        return HashMap::new();
    };
    rd.filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name == COORDINATOR || mentions::check_name(name).is_ok())
        .map(|name| {
            let n = load(dir, &name);
            (name, n)
        })
        .collect()
}

pub(super) fn effective(dir: &Path, member: &str) -> u64 {
    load(dir, member).max(super::inprocess::synced_member_cursor(dir, member).unwrap_or(0))
}

pub(super) fn mark_read(dir: &Path, member: &str, n: u64) {
    super::inprocess::sync_member_cursor(dir, member, n);
    let _ = save(dir, member, n);
}

/// Remove todos os cursores gravados em disco (usado quando o quadro recomeça do zero).
pub(super) fn clear_all(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir.join("cursors")) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name == COORDINATOR || mentions::check_name(&name).is_ok() {
            let _ = fs::remove_file(entry.path());
        }
    }
}
