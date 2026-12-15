//! Pasta de trabalho própria de um agente: uma cópia do projeto (`git worktree`) ou um clone, num
//! branch `swarm/<id>/<agente>`. O agente edita ali sem tocar no checkout da pessoa; o trabalho só
//! entra no checkout dela por `land`, que o app chama depois da confirmação dela.
//!
//! Tudo aqui roda `git` e espera terminar: são operações curtas (a cópia custa um checkout).
//! Mensagens de erro em inglês: voltam ao modelo nas respostas de `team`.

use super::roster::Workspace;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

/// A pasta de trabalho de uma sessão de agente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub kind: Workspace,
    /// Raiz da cópia (onde fica o `.git` dela).
    pub root: PathBuf,
    /// Onde o agente roda: a mesma subpasta que o projeto ocupa no repositório.
    pub cwd: PathBuf,
    pub branch: String,
    /// Commit do checkout da pessoa de onde a cópia partiu.
    pub base: String,
    /// Commit da cópia que já entrou no checkout da pessoa (vazio: nenhum).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub landed: String,
}

impl Work {
    fn since(&self) -> &str {
        if self.landed.is_empty() {
            &self.base
        } else {
            &self.landed
        }
    }
}

/// O que há na cópia que ainda não entrou no checkout da pessoa.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    pub commits: usize,
    /// Arquivos mudados sem commit.
    pub dirty: usize,
    /// Arquivos que os commits pendentes tocam.
    pub files: Vec<String>,
    pub head: String,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        self.commits == 0 && self.dirty == 0
    }
}

fn safe_git_cmd(cwd: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        // Quem roda estes comandos é o app: nenhum gancho do repositório (nem os que vieram de um
        // agente para a cópia) roda, e nenhum commit pede a senha de uma chave de assinatura.
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        // Nunca para para perguntar senha nem abre editor.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .stdin(Stdio::null());
    cmd
}

fn git_err_lines(stderr: &[u8], fallback: impl FnOnce() -> String) -> String {
    let err = String::from_utf8_lossy(stderr);
    let said: Vec<&str> = err
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect();
    if said.is_empty() {
        fallback()
    } else {
        said.join(" ")
    }
}

/// Roda `git` em `cwd` e devolve a saída sem o fim de linha; no erro, o começo do que o git disse.
fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = safe_git_cmd(cwd)
        .args(args)
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        Err(git_err_lines(&out.stderr, || {
            format!("git {} failed", args.first().copied().unwrap_or(""))
        }))
    }
}

fn repo_root(dir: &Path) -> Result<PathBuf, String> {
    if let Ok(canon) = std::fs::canonicalize(dir) {
        let mut at = Some(canon.as_path());
        while let Some(d) = at {
            if d.join(".git").exists() {
                return Ok(d.to_path_buf());
            }
            at = d.parent();
        }
    }
    git(dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

fn rev_head(dir: &Path) -> Result<String, String> {
    if let Some(hash) = head_hash(dir) {
        return Ok(hash);
    }
    git(dir, &["rev-parse", "--verify", "HEAD"])
}

fn find_git_dir(start: &Path) -> Option<PathBuf> {
    let mut at = Some(std::fs::canonicalize(start).ok()?);
    while let Some(dir) = at {
        let dot = dir.join(".git");
        if dot.is_dir() {
            return Some(dot);
        }
        if dot.is_file() {
            let link = std::fs::read_to_string(&dot).ok()?;
            let target = Path::new(link.trim().strip_prefix("gitdir:")?.trim());
            return Some(if target.is_absolute() {
                target.to_path_buf()
            } else {
                dir.join(target)
            });
        }
        at = dir.parent().map(Path::to_path_buf);
    }
    None
}

fn head_hash(dir: &Path) -> Option<String> {
    let git_dir = find_git_dir(dir)?;
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(name) = head.strip_prefix("ref:") {
        let name = name.trim();
        let read_ref = |base: &Path| {
            std::fs::read_to_string(base.join(name))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        if let Some(hash) = read_ref(&git_dir) {
            return Some(hash);
        }
        let common = std::fs::read_to_string(git_dir.join("commondir"))
            .ok()
            .map(|c| {
                let p = PathBuf::from(c.trim());
                if p.is_absolute() { p } else { git_dir.join(p) }
            })
            .unwrap_or_else(|| git_dir.clone());
        if let Some(hash) = read_ref(&common) {
            return Some(hash);
        }
        let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
        for line in packed.lines() {
            let line = line.trim();
            if line.starts_with('#') || line.starts_with('^') {
                continue;
            }
            if let Some((hash, target)) = line.split_once(' ')
                && target.trim() == name
            {
                return Some(hash.trim().to_string());
            }
        }
        None
    } else if head.len() >= 40 && head.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(head.to_string())
    } else {
        None
    }
}

fn config_has_user_email(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let mut in_user = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_user = t.eq_ignore_ascii_case("[user]");
        } else if in_user
            && t.split_once('=').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("email") && !v.trim().is_empty()
            })
        {
            return true;
        }
    }
    false
}

/// Quem assina os commits feitos pelo app quando o git da pessoa não tem nome configurado.
fn identity(cwd: &Path) -> Vec<&'static str> {
    let local = find_git_dir(cwd).is_some_and(|d| config_has_user_email(&d.join("config")));
    let global = crate::util::home_dir().is_some_and(|h| {
        config_has_user_email(&h.join(".gitconfig"))
            || config_has_user_email(&h.join(".config/git/config"))
    });
    let has_email = if local || global {
        true
    } else {
        git(cwd, &["config", "user.email"]).is_ok_and(|e| !e.is_empty())
    };
    if has_email {
        Vec::new()
    } else {
        vec![
            "-c",
            "user.name=Slim Desktop",
            "-c",
            "user.email=swarm@slim-desktop.invalid",
        ]
    }
}

fn short(commit: &str) -> &str {
    crate::text_util::truncate_utf8(commit, 8)
}

/// Resultado da previsão não-destrutiva de integração de uma pasta isolada no checkout da pessoa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeForecast {
    Clean { commits: usize, files: usize },
    Conflict { files: Vec<String> },
    NothingToLand,
    Busy(String),
}

/// Nome do branch de um agente. `id` e `member` já são seguros (letras, algarismos e hífen).
pub fn branch_name(swarm: &str, member: &str) -> String {
    format!("swarm/{swarm}/{member}")
}

/// Nome seguro do branch de uma sessão isolada (`slim/<slug>-<sid>`).
pub fn lane_branch(slug: &str, sid: u64) -> String {
    let mut clean = String::new();
    let mut prev_dash = false;
    for ch in slug.chars() {
        let mapped = match ch.to_ascii_lowercase() {
            c if c.is_ascii_lowercase() || c.is_ascii_digit() => Some(c),
            'á' | 'à' | 'â' | 'ã' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' => Some('u'),
            'ç' => Some('c'),
            'ñ' => Some('n'),
            _ => None,
        };
        if let Some(c) = mapped {
            if clean.len() >= 28 {
                break;
            }
            clean.push(c);
            prev_dash = false;
        } else if !clean.is_empty() && !prev_dash {
            if clean.len() >= 28 {
                break;
            }
            clean.push('-');
            prev_dash = true;
        }
    }
    let clean = clean.trim_matches('-');
    let slug = if clean.is_empty() { "sessao" } else { clean };
    format!("slim/{slug}-{sid}")
}

/// Especificação de uma pasta de trabalho a criar em lote (`create_batch`).
#[derive(Clone, Debug)]
pub struct CreateSpec {
    pub dest: PathBuf,
    pub branch: String,
    pub kind: Workspace,
}

static WORKTREE_ADD_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Serializa apenas o registro de metadados `git worktree add` por repositório para evitar
/// corridas internas do Git em `.git/worktrees/*/commondir`, mantendo checkouts e clones em paralelo.
fn worktree_add_lock(repo_top: &Path) -> Arc<Mutex<()>> {
    let mut map = crate::util::lock_unpoisoned(&WORKTREE_ADD_LOCKS);
    Arc::clone(
        map.entry(repo_top.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(()))),
    )
}

/// Lê raiz do repositório, subpasta relativa (`--show-prefix`) e commit `HEAD` em uma única
/// chamada `git rev-parse --show-toplevel --show-prefix --verify HEAD`.
fn inspect_repo(project: &Path) -> Result<(PathBuf, String, String), String> {
    let not_repo = || {
        "the project folder is not a git repository, so members cannot get their own copy; use workspace \"same\"".to_string()
    };
    if let (Ok(top), Some(base), Ok(canon)) = (
        repo_root(project),
        head_hash(project),
        std::fs::canonicalize(project),
    ) && let Ok(rel) = canon.strip_prefix(&top)
    {
        let prefix = if rel.as_os_str().is_empty() {
            String::new()
        } else {
            let mut prefix = String::new();
            for comp in rel.components() {
                prefix.push_str(&comp.as_os_str().to_string_lossy());
                prefix.push('/');
            }
            prefix
        };
        return Ok((top, prefix, base));
    }
    let out = safe_git_cmd(project)
        .args([
            "rev-parse",
            "--show-toplevel",
            "--show-prefix",
            "--verify",
            "HEAD",
        ])
        .output()
        .map_err(|_| not_repo())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut lines = stdout.lines();
    let top = lines.next().unwrap_or("").trim_end_matches('\r');
    if !out.status.success() {
        if top.is_empty() {
            return Err(not_repo());
        }
        return Err(
            "the repository has no commit yet, so there is nothing to copy; use workspace \"same\""
                .to_string(),
        );
    }
    let prefix = lines.next().unwrap_or("").trim_end_matches('\r');
    let base = lines.next().unwrap_or("").trim();
    if top.is_empty() || base.is_empty() {
        return Err(not_repo());
    }
    Ok((PathBuf::from(top), prefix.to_string(), base.to_string()))
}

fn prepare_dest(dest: &Path, kind: Workspace) -> Result<(), String> {
    if kind == Workspace::Same {
        return Err("workspace \"same\" has no folder of its own".into());
    }
    if dest.exists() {
        return Err(format!("the work folder {} already exists", dest.display()));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create the work folder: {e}"))?;
    }
    Ok(())
}

fn clone_worktree_copy(
    top: &Path,
    dest: &Path,
    branch: &str,
    base: &str,
    prefix: &str,
    ignored_caches: &[PathBuf],
) -> Result<Work, String> {
    let top_s = top.to_string_lossy().into_owned();
    let dest_s = dest.to_string_lossy().into_owned();
    git(
        top,
        &[
            "clone",
            "--quiet",
            "--local",
            "--no-checkout",
            &top_s,
            &dest_s,
        ],
    )?;
    if let Err(e) = git(dest, &["checkout", "--quiet", "-b", branch, base]) {
        let _ = std::fs::remove_dir_all(dest);
        return Err(e);
    }
    clone_ignored_cache_list(top, dest, ignored_caches);
    Ok(Work {
        kind: Workspace::Clone,
        root: dest.to_path_buf(),
        cwd: dest.join(prefix),
        branch: branch.to_string(),
        base: base.to_string(),
        landed: String::new(),
    })
}

/// Cria a cópia de `project` em `dest` (que ainda não existe), no branch `branch`, a partir do
/// commit atual do checkout da pessoa. Mudanças sem commit no checkout dela não vão junto.
pub fn create(project: &Path, dest: &Path, branch: &str, kind: Workspace) -> Result<Work, String> {
    let (top, prefix, base) = inspect_repo(project)?;
    prepare_dest(dest, kind)?;
    let ignored_caches = discover_ignored_caches_for_platform(&top);
    let dest_s = dest.to_string_lossy().into_owned();
    match kind {
        Workspace::Same => Err("workspace \"same\" has no folder of its own".into()),
        Workspace::Copy => {
            let repo_lock = worktree_add_lock(&top);
            let _guard = crate::util::lock_unpoisoned(&repo_lock);
            git(
                &top,
                &["worktree", "add", "--quiet", "-b", branch, &dest_s, &base],
            )?;
            drop(_guard);
            clone_ignored_cache_list(&top, dest, &ignored_caches);
            Ok(Work {
                kind,
                root: dest.to_path_buf(),
                cwd: dest.join(prefix),
                branch: branch.to_string(),
                base,
                landed: String::new(),
            })
        }
        Workspace::Clone => {
            clone_worktree_copy(&top, dest, branch, &base, &prefix, &ignored_caches)
        }
    }
}

/// Cria várias pastas de trabalho em lote compartilhando uma única inspeção do repositório,
/// um único `git check-ignore --stdin -z` e executando checkouts/clones e cópias APFS em paralelo.
pub fn create_batch(project: &Path, specs: &[CreateSpec]) -> Vec<Result<Work, String>> {
    if specs.is_empty() {
        return Vec::new();
    }
    if specs.len() == 1 {
        let s = &specs[0];
        return vec![create(project, &s.dest, &s.branch, s.kind)];
    }
    let (top, prefix, base) = match inspect_repo(project) {
        Ok(v) => v,
        Err(e) => return vec![Err(e); specs.len()],
    };
    let ignored_caches = discover_ignored_caches_for_platform(&top);

    enum Stage {
        Failed(String),
        /// Copy já registrado via `worktree add --no-checkout`, pronto para `checkout` paralelo.
        CopyCheckout,
        /// Único Copy do lote: pode fazer `worktree add` direto em paralelo com `Clone`s.
        CopyFull,
        /// Clone independente: `git clone` + `checkout` inteiramente em paralelo.
        CloneFull,
    }

    let mut stages: Vec<Stage> = Vec::with_capacity(specs.len());
    let mut valid_copy_indices = Vec::new();
    for (idx, spec) in specs.iter().enumerate() {
        match prepare_dest(&spec.dest, spec.kind) {
            Err(e) => stages.push(Stage::Failed(e)),
            Ok(()) => match spec.kind {
                Workspace::Same => stages.push(Stage::Failed(
                    "workspace \"same\" has no folder of its own".into(),
                )),
                Workspace::Copy => {
                    valid_copy_indices.push(idx);
                    stages.push(Stage::CopyFull);
                }
                Workspace::Clone => stages.push(Stage::CloneFull),
            },
        }
    }

    // Quando há 2+ worktrees `Copy`, registra os metadados em série com `--no-checkout` (evita
    // corrida do Git em `.git/worktrees/*/commondir`) e paraleliza checkout + clone de caches.
    if valid_copy_indices.len() >= 2 {
        let repo_lock = worktree_add_lock(&top);
        let _guard = crate::util::lock_unpoisoned(&repo_lock);
        for idx in valid_copy_indices {
            let spec = &specs[idx];
            if spec.dest.exists() {
                stages[idx] = Stage::Failed(format!(
                    "the work folder {} already exists",
                    spec.dest.display()
                ));
                continue;
            }
            let dest_s = spec.dest.to_string_lossy().into_owned();
            match git(
                &top,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--no-checkout",
                    "-b",
                    &spec.branch,
                    &dest_s,
                    &base,
                ],
            ) {
                Ok(_) => stages[idx] = Stage::CopyCheckout,
                Err(e) => stages[idx] = Stage::Failed(e),
            }
        }
    }

    let top_ref = &top;
    let prefix_ref = prefix.as_str();
    let base_ref = base.as_str();
    let caches_ref = ignored_caches.as_slice();

    std::thread::scope(|scope| {
        let handles: Vec<_> = specs
            .iter()
            .zip(stages)
            .map(|(spec, stage)| {
                scope.spawn(move || match stage {
                    Stage::Failed(e) => Err(e),
                    Stage::CopyCheckout => {
                        if let Err(e) = git(&spec.dest, &["checkout", "--quiet", "--force", "HEAD"])
                        {
                            let repo_lock = worktree_add_lock(top_ref);
                            let _guard = crate::util::lock_unpoisoned(&repo_lock);
                            let dest_s = spec.dest.to_string_lossy().into_owned();
                            let _ = git(top_ref, &["worktree", "remove", "--force", &dest_s]);
                            let _ = git(top_ref, &["worktree", "prune"]);
                            let _ = git(top_ref, &["branch", "-D", &spec.branch]);
                            let _ = std::fs::remove_dir_all(&spec.dest);
                            return Err(e);
                        }
                        clone_ignored_cache_list(top_ref, &spec.dest, caches_ref);
                        Ok(Work {
                            kind: Workspace::Copy,
                            root: spec.dest.clone(),
                            cwd: spec.dest.join(prefix_ref),
                            branch: spec.branch.clone(),
                            base: base_ref.to_string(),
                            landed: String::new(),
                        })
                    }
                    Stage::CopyFull => {
                        let dest_s = spec.dest.to_string_lossy().into_owned();
                        {
                            let repo_lock = worktree_add_lock(top_ref);
                            let _guard = crate::util::lock_unpoisoned(&repo_lock);
                            git(
                                top_ref,
                                &[
                                    "worktree",
                                    "add",
                                    "--quiet",
                                    "-b",
                                    &spec.branch,
                                    &dest_s,
                                    base_ref,
                                ],
                            )?;
                        }
                        clone_ignored_cache_list(top_ref, &spec.dest, caches_ref);
                        Ok(Work {
                            kind: Workspace::Copy,
                            root: spec.dest.clone(),
                            cwd: spec.dest.join(prefix_ref),
                            branch: spec.branch.clone(),
                            base: base_ref.to_string(),
                            landed: String::new(),
                        })
                    }
                    Stage::CloneFull => clone_worktree_copy(
                        top_ref,
                        &spec.dest,
                        &spec.branch,
                        base_ref,
                        prefix_ref,
                        caches_ref,
                    ),
                })
            })
            .collect();

        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("worktree creation worker panicked".to_string()))
            })
            .collect()
    })
}

/// Coleta diretórios candidatos a cache pesado (`target`, `node_modules`) na raiz e no 1º nível.
fn candidate_cache_dirs(repo_top: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for dir_name in ["target", "node_modules"] {
        let rel = PathBuf::from(dir_name);
        if repo_top.join(&rel).is_dir() {
            candidates.push(rel);
        }
    }
    // Também cobre sub-diretórios de 1º nível (ex.: `app/target`, `web/node_modules`).
    if let Ok(entries) = std::fs::read_dir(repo_top) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s.starts_with('.') || s == "target" || s == "node_modules" {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                for dir_name in ["target", "node_modules"] {
                    let rel = Path::new(&name).join(dir_name);
                    if repo_top.join(&rel).is_dir() {
                        candidates.push(rel);
                    }
                }
            }
        }
    }
    candidates
}

/// Filtra caminhos relativos ignorados pelo Git em uma única chamada `git check-ignore --stdin -z`.
fn filter_ignored_paths(repo_top: &Path, candidates: &[PathBuf]) -> Vec<PathBuf> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut stdin_buf = Vec::new();
    for rel in candidates {
        if let Some(s) = rel.to_str() {
            stdin_buf.extend_from_slice(s.as_bytes());
            stdin_buf.push(0);
        }
    }
    if stdin_buf.is_empty() {
        return Vec::new();
    }
    let mut cmd = safe_git_cmd(repo_top);
    cmd.args(["check-ignore", "--stdin", "-z"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take()
        && stdin.write_all(&stdin_buf).is_err()
    {
        let _ = child.wait();
        return Vec::new();
    }
    let Ok(out) = child.wait_with_output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    out.stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok().map(PathBuf::from))
        .collect()
}

fn discover_ignored_caches(repo_top: &Path) -> Vec<PathBuf> {
    let candidates = candidate_cache_dirs(repo_top);
    filter_ignored_paths(repo_top, &candidates)
}

#[cfg(target_os = "macos")]
fn discover_ignored_caches_for_platform(repo_top: &Path) -> Vec<PathBuf> {
    discover_ignored_caches(repo_top)
}

#[cfg(not(target_os = "macos"))]
fn discover_ignored_caches_for_platform(_repo_top: &Path) -> Vec<PathBuf> {
    Vec::new()
}

/// Em macOS APFS, clona via Copy-on-Write (`clonefile(2)`) diretórios pesados e ignorados pelo Git
/// (`target`, `node_modules`) para evitar recompilação do zero em worktrees/clones sem gastar blocos físicos.
#[cfg(target_os = "macos")]
fn clone_ignored_cache_list(repo_top: &Path, dest: &Path, ignored: &[PathBuf]) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    for rel in ignored {
        let src = repo_top.join(rel);
        let dst = dest.join(rel);
        if !src.is_dir() || dst.exists() {
            continue;
        }
        let Ok(c_src) = CString::new(src.as_os_str().as_bytes()) else {
            continue;
        };
        let Ok(c_dst) = CString::new(dst.as_os_str().as_bytes()) else {
            continue;
        };
        // SAFETY: ambos os ponteiros são CStrings NUL-terminados válidos durante toda a chamada.
        unsafe {
            let _ = libc::clonefile(c_src.as_ptr(), c_dst.as_ptr(), 0);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn clone_ignored_cache_list(_repo_top: &Path, _dest: &Path, _ignored: &[PathBuf]) {}

/// O que a cópia tem a mais que o que já entrou no checkout da pessoa.
pub fn pending(w: &Work) -> Result<Pending, String> {
    let from = w.since();
    let status = git(
        &w.root,
        &[
            "-c",
            "core.quotePath=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "-uall",
        ],
    )?;
    let mut head = String::new();
    let mut dirty = 0usize;
    for line in status.lines() {
        if let Some(oid) = line.strip_prefix("# branch.oid ") {
            head = oid.trim().to_string();
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            // `snapshot` ignora intencionalmente arquivos untracked sensíveis/grandes
            // (`.env*`, chaves, >10 MiB): não contá-los como `dirty` evita loop em `team land`.
            if let Some(untracked) = line.strip_prefix("? ") {
                let rel = untracked.trim().trim_matches('"');
                if is_unsafe_snapshot_untracked(&w.root, rel) {
                    continue;
                }
            }
            dirty += 1;
        }
    }
    if head.is_empty() || head == "(initial)" {
        head = rev_head(&w.root)?;
    }
    let (commits, files) = if head == from {
        (0, Vec::new())
    } else {
        let range = format!("{from}..HEAD");
        let commits = git(&w.root, &["rev-list", "--count", &range])?
            .parse()
            .unwrap_or(0);
        let files = git(&w.root, &["diff", "--name-only", &range])?
            .lines()
            .map(str::to_string)
            .collect();
        (commits, files)
    };
    Ok(Pending {
        commits,
        dirty,
        files,
        head,
    })
}

/// Um arquivo do que vai entrar: linhas a mais e a menos (`None` num arquivo binário).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub path: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// Quantos arquivos a prévia mostra (o resto entra só na soma do que falta).
pub const DIFFSTAT_MAX: usize = 200;

/// O que o commit `head` da cópia traz em relação ao que já entrou no checkout da pessoa, por
/// arquivo. Devolve até `DIFFSTAT_MAX` arquivos e quantos havia no total.
pub fn diffstat(w: &Work, head: &str) -> Result<(Vec<FileStat>, usize), String> {
    if head.is_empty() || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("no commit to compare".into());
    }
    let from = w.since();
    let out = git(
        &w.root,
        &[
            "diff",
            "--no-renames",
            "--numstat",
            "-z",
            &format!("{from}..{head}"),
        ],
    )?;
    Ok(parse_numstat(&out))
}

/// `git diff --numstat -z`: "a\tr\tcaminho\0" por arquivo; binário vem com "-".
fn parse_numstat(out: &str) -> (Vec<FileStat>, usize) {
    let mut files = Vec::new();
    let mut total = 0;
    for rec in out.split('\0').filter(|r| !r.trim().is_empty()) {
        let mut parts = rec.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        total += 1;
        if files.len() < DIFFSTAT_MAX {
            files.push(FileStat {
                path: path.trim_start_matches('\n').to_string(),
                added: a.trim().parse().ok(),
                removed: r.trim().parse().ok(),
            });
        }
    }
    (files, total)
}

fn is_unsafe_snapshot_untracked(root: &Path, rel: &str) -> bool {
    const MAX_UNTRACKED_BYTES: u64 = 10 * 1024 * 1024;
    let file_name = Path::new(rel)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if file_name == ".env"
        || file_name.starts_with(".env.")
        || file_name.ends_with(".pem")
        || file_name.ends_with(".key")
        || file_name.ends_with(".p12")
        || file_name.starts_with("id_rsa")
        || file_name.starts_with("id_ed25519")
    {
        return true;
    }
    std::fs::metadata(root.join(rel)).is_ok_and(|m| m.is_file() && m.len() > MAX_UNTRACKED_BYTES)
}

/// Guarda num commit o que o agente deixou sem commit (ele não precisa de shell para integrar) e
/// devolve o que há para integrar. Nunca commita arquivos untracked sensíveis (`.env*`, chaves)
/// nem binários acima de 10 MiB.
pub fn snapshot(w: &Work, message: &str) -> Result<Pending, String> {
    let status = git(&w.root, &["status", "--porcelain=v2", "--branch"])?;
    let dirty = status
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .count();
    if dirty > 0 {
        git(&w.root, &["add", "-u"])?;
        let untracked = git(
            &w.root,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        let safe_untracked: Vec<&str> = untracked
            .split('\0')
            .filter(|p| !p.is_empty() && !is_unsafe_snapshot_untracked(&w.root, p))
            .collect();
        for chunk in safe_untracked.chunks(64) {
            let mut add_args = vec!["add", "--"];
            add_args.extend(chunk.iter().copied());
            git(&w.root, &add_args)?;
        }
        let staged = git(&w.root, &["diff", "--cached", "--name-only"])?;
        if !staged.trim().is_empty() {
            let mut args = identity(&w.root);
            args.extend(["commit", "--quiet", "--no-verify", "-m", message]);
            git(&w.root, &args)?;
        }
    }
    pending(w)
}

/// O que impede juntar no checkout da pessoa agora: uma operação dela pela metade ou um checkout
/// fora de branch (a junção ficaria num commit solto).
fn busy(top: &Path) -> Option<&'static str> {
    let dot = top.join(".git");
    let git_dir = if dot.is_dir() {
        Some(dot)
    } else if dot.is_file() {
        std::fs::read_to_string(&dot)
            .ok()
            .and_then(|link| {
                link.trim()
                    .strip_prefix("gitdir:")
                    .map(str::trim)
                    .map(PathBuf::from)
            })
            .map(|target| {
                if target.is_absolute() {
                    target
                } else {
                    top.join(target)
                }
            })
    } else {
        git(top, &["rev-parse", "--git-dir"]).ok().map(|dir| {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                dir
            } else {
                top.join(dir)
            }
        })
    };
    let Some(dir) = git_dir else {
        return git(top, &["symbolic-ref", "-q", "HEAD"])
            .is_err()
            .then_some("is not on a branch (detached HEAD)");
    };
    const MARKS: [(&str, &str); 6] = [
        ("MERGE_HEAD", "has a merge in progress"),
        ("CHERRY_PICK_HEAD", "has a cherry-pick in progress"),
        ("REVERT_HEAD", "has a revert in progress"),
        ("BISECT_LOG", "has a bisect in progress"),
        ("rebase-merge", "has a rebase in progress"),
        ("rebase-apply", "has a rebase in progress"),
    ];
    if let Some((_, what)) = MARKS.iter().find(|(f, _)| dir.join(f).exists()) {
        return Some(what);
    }
    match std::fs::read_to_string(dir.join("HEAD")) {
        Ok(head) if head.trim_start().starts_with("ref: ") => None,
        _ => Some("is not on a branch (detached HEAD)"),
    }
}

/// Junta ao checkout da pessoa o commit em que a cópia do agente está (só depois da confirmação
/// dela). `expect` é o commit que ela viu no pedido: se a cópia saiu dele, nada entra. Em
/// conflito, desfaz e devolve os arquivos em conflito; o checkout dela fica como estava.
pub fn land(project: &Path, w: &mut Work, expect: &str) -> Result<String, String> {
    let top = repo_root(project)?;
    let head = rev_head(&w.root)?;
    if !expect.is_empty() && head != expect {
        return Err(format!(
            "the folder changed after the person was asked (it was at {}, now at {}); ask for team land again",
            short(expect),
            short(&head)
        ));
    }
    if let Some(what) = busy(&top) {
        return Err(format!(
            "the person's checkout {what}; nothing was integrated"
        ));
    }
    if w.kind == Workspace::Clone {
        // O commit do clone passa a existir também no repositório da pessoa, no branch do agente.
        let spec = format!("+HEAD:refs/heads/{}", w.branch);
        git(
            &top,
            &["fetch", "--quiet", &w.root.to_string_lossy(), &spec],
        )?;
    }
    let mut args = identity(&top);
    let message = format!("Integrate {}", w.branch);
    // O commit, não o nome do branch: é o que a pessoa confirmou, esteja a cópia no branch que for.
    args.extend([
        "merge",
        "--quiet",
        "--no-edit",
        "--no-verify",
        "-m",
        &message,
        &head,
    ]);
    if let Err(e) = git(&top, &args) {
        // Só desfaz a junção que esta chamada começou.
        if git(&top, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok() {
            let raw_files =
                git(&top, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            let all: Vec<String> = raw_files
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            let files = summarize_list(&all, 8, ", ");
            let _ = git(&top, &["merge", "--abort"]);
            return Err(if files.is_empty() {
                format!("the merge failed and was undone: {e}")
            } else {
                format!("conflicts in {files}; the merge was undone")
            });
        }
        return Err(format!("git refused to merge: {e}"));
    }
    w.landed = head;
    rev_head(&top).map(|h| short(&h).to_string())
}

/// Previsão não-destrutiva de integração no checkout da pessoa via `git merge-tree`.
/// Nunca altera o índice, o working tree nem o HEAD da pessoa.
pub fn forecast_merge(project: &Path, w: &Work) -> Result<MergeForecast, String> {
    let top = repo_root(project)?;
    if let Some(what) = busy(&top) {
        return Ok(MergeForecast::Busy(what.to_string()));
    }
    let p = pending(w)?;
    if p.is_empty() {
        return Ok(MergeForecast::NothingToLand);
    }
    if p.commits == 0 {
        return Ok(MergeForecast::Clean {
            commits: 0,
            files: p.dirty,
        });
    }
    let mut cmd = safe_git_cmd(&top);
    if w.kind == Workspace::Clone {
        let clone_objects = w.root.join(".git").join("objects");
        let alt = match std::env::var_os("GIT_ALTERNATE_OBJECT_DIRECTORIES") {
            Some(prev) if !prev.is_empty() => {
                let mut paths = std::env::split_paths(&prev).collect::<Vec<_>>();
                paths.push(clone_objects);
                std::env::join_paths(paths).unwrap_or(prev)
            }
            _ => clone_objects.into_os_string(),
        };
        cmd.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", alt);
    }
    let out = cmd
        .args([
            "merge-tree",
            "--write-tree",
            "--no-messages",
            "HEAD",
            &p.head,
        ])
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        let files = if p.files.is_empty() {
            p.dirty
        } else {
            p.files.len()
        };
        return Ok(MergeForecast::Clean {
            commits: p.commits,
            files,
        });
    }
    if out.status.code() == Some(1) {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut files = Vec::new();
        for line in stdout.lines().skip(1) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let path = trimmed
                .split_once('\t')
                .map(|(_, path)| path)
                .unwrap_or(trimmed)
                .trim()
                .trim_matches('"')
                .to_string();
            if !path.is_empty() && !files.contains(&path) {
                files.push(path);
            }
        }
        return Ok(MergeForecast::Conflict { files });
    }
    Err(git_err_lines(&out.stderr, || {
        "git merge-tree failed".into()
    }))
}

/// Se juntar o trabalho ao checkout da pessoa daria conflito: os arquivos e o comando que o agente
/// roda dentro da cópia para trazer o commit dela e resolver. `None` quando junta limpo ou não deu
/// para prever (a junção de verdade decide). Não altera nada.
pub fn conflict_help(project: &Path, w: &Work) -> Option<(Vec<String>, String)> {
    let Ok(MergeForecast::Conflict { files }) = forecast_merge(project, w) else {
        return None;
    };
    // O clone não tem os commits novos da pessoa: busca antes (a origem dele é o repositório dela).
    let command = if w.kind == Workspace::Clone {
        "git fetch origin HEAD && git merge FETCH_HEAD".to_string()
    } else {
        format!("git merge {}", rev_head(project).ok()?)
    };
    Some((files, command))
}

/// Apaga a pasta de trabalho somente se estiver diretamente dentro de `allowed_root` (ou em
/// `work/<membro>` para swarms), usando apenas segmentos normais (nunca `..`).
pub fn remove_under(project: &Path, allowed_root: &Path, w: &Work) -> Result<(), String> {
    remove_under_with(project, allowed_root, w, false)
}

/// Valida se `w` está contido em `allowed_root` (e, para `Copy`, se o repositório pai é válido)
/// antes de remover em background.
pub fn check_removable_under(project: &Path, allowed_root: &Path, w: &Work) -> Result<(), String> {
    let has_parent = w
        .root
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    let inside = !has_parent
        && w.root.strip_prefix(allowed_root).is_ok_and(|rest| {
            let comps: Vec<_> = rest.components().collect();
            let all_normal = !comps.is_empty()
                && comps
                    .iter()
                    .all(|c| matches!(c, std::path::Component::Normal(_)));
            all_normal && (comps.len() == 1 || (comps.len() == 2 && rest.starts_with("work")))
        });
    if !inside {
        return Err(format!(
            "{} is not inside {}; left alone",
            w.root.display(),
            allowed_root.display()
        ));
    }
    if w.kind == Workspace::Copy {
        let _ = repo_root(project)?;
    }
    Ok(())
}

pub fn remove_under_with(
    project: &Path,
    allowed_root: &Path,
    w: &Work,
    force_branch: bool,
) -> Result<(), String> {
    check_removable_under(project, allowed_root, w)?;
    let del_flag = if force_branch { "-D" } else { "-d" };
    match w.kind {
        Workspace::Same => return Ok(()),
        Workspace::Copy => {
            let top = repo_root(project)?;
            let repo_lock = worktree_add_lock(&top);
            let _guard = crate::util::lock_unpoisoned(&repo_lock);
            if w.root.exists() {
                git(
                    &top,
                    &["worktree", "remove", "--force", &w.root.to_string_lossy()],
                )?;
            } else {
                let _ = git(&top, &["worktree", "prune"]);
            }
            let _ = git(&top, &["branch", del_flag, &w.branch]);
        }
        Workspace::Clone => {
            if w.root.exists() {
                std::fs::remove_dir_all(&w.root)
                    .map_err(|e| format!("could not delete the work folder: {e}"))?;
            }
            if let Ok(top) = repo_root(project) {
                let repo_lock = worktree_add_lock(&top);
                let _guard = crate::util::lock_unpoisoned(&repo_lock);
                let _ = git(&top, &["branch", del_flag, &w.branch]);
            }
        }
    }
    Ok(())
}

/// Apaga a pasta do agente. `swarm_dir` é a pasta do swarm: nada fora dela é apagado. O branch
/// fica quando tem commits que não entraram (a menos que `force_branch == true`, ex.: `discard: true`).
pub fn remove(project: &Path, swarm_dir: &Path, w: &Work) -> Result<(), String> {
    remove_with(project, swarm_dir, w, false)
}

pub fn remove_with(
    project: &Path,
    swarm_dir: &Path,
    w: &Work,
    force_branch: bool,
) -> Result<(), String> {
    // Só `work/<agente>`, sem `..` nem nada que saia da pasta do swarm.
    let inside = w.root.strip_prefix(swarm_dir).is_ok_and(|rest| {
        rest.components().count() == 2
            && rest.starts_with("work")
            && rest
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
    });
    if !inside {
        return Err(format!(
            "{} is not a swarm work folder; left alone",
            w.root.display()
        ));
    }
    remove_under_with(project, swarm_dir, w, force_branch)
}

pub(super) fn summarize_list(items: &[String], max: usize, sep: &str) -> String {
    if items.len() <= max {
        items.join(", ")
    } else {
        format!(
            "{}{sep}(+{} more)",
            items[..max].join(", "),
            items.len() - max
        )
    }
}

/// Linha curta do que há para integrar ("2 commits, 3 files: a.py, b.py, c.py").
pub fn describe(p: &Pending) -> String {
    let mut shown: Vec<&str> = p.files.iter().take(6).map(String::as_str).collect();
    if p.files.len() > shown.len() {
        shown.push("…");
    }
    format!(
        "{}, {}: {}",
        crate::fmt::plural(p.commits, "commit", "commits"),
        crate::fmt::plural(p.files.len(), "file", "files"),
        shown.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repositório temporário com um commit; apagado no fim.
    struct Repo(crate::util::TestDir);

    impl Repo {
        fn new(tag: &str) -> Repo {
            let td = crate::util::TestDir::new(&format!("work-{tag}"));
            std::fs::create_dir_all(td.path().join("proj/src")).unwrap();
            let r = Repo(td);
            let p = r.proj();
            g(&p, &["init", "-q", "-b", "main"]);
            // Grava config direto em `.git/config` em vez de 3 subprocessos `git config`.
            {
                use std::io::Write;
                let mut cfg = std::fs::OpenOptions::new()
                    .append(true)
                    .open(p.join(".git/config"))
                    .unwrap();
                writeln!(
                    cfg,
                    "[user]\n\tname = Pessoa\n\temail = pessoa@example.invalid\n[commit]\n\tgpgsign = false"
                )
                .unwrap();
            }
            std::fs::write(p.join("src/a.txt"), "um\ndois\ntres\n").unwrap();
            std::fs::write(p.join("b.txt"), "b\n").unwrap();
            g(&p, &["add", "-A"]);
            g(&p, &["commit", "-q", "-m", "seed"]);
            r
        }
        fn proj(&self) -> PathBuf {
            self.0.path().join("proj")
        }
        fn swarm(&self) -> PathBuf {
            self.0.path().join("swarms/s1")
        }
        fn dest(&self, name: &str) -> PathBuf {
            self.swarm().join("work").join(name)
        }
    }

    fn g(dir: &Path, args: &[&str]) -> String {
        git(dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
    }

    fn read(p: PathBuf) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn the_preview_counts_lines_per_file_from_what_already_landed() {
        let r = Repo::new("stat");
        let w = create(
            &r.proj(),
            &r.dest("writer"),
            &branch_name("s1", "writer"),
            Workspace::Copy,
        )
        .unwrap();
        std::fs::write(w.root.join("src/a.txt"), "um\nDOIS\ntres\nquatro\n").unwrap();
        std::fs::write(w.root.join("com espaço.txt"), "x\n").unwrap();
        std::fs::write(w.root.join("bin.dat"), [0u8, 1, 2, 0, 255]).unwrap();
        std::fs::remove_file(w.root.join("b.txt")).unwrap();
        let p = snapshot(&w, "work").unwrap();
        let (files, total) = diffstat(&w, &p.head).unwrap();
        assert_eq!(total, 4);
        let get = |n: &str| {
            files
                .iter()
                .find(|f| f.path == n)
                .cloned()
                .unwrap_or_else(|| panic!("{n} em {files:?}"))
        };
        assert_eq!(
            (get("src/a.txt").added, get("src/a.txt").removed),
            (Some(2), Some(1))
        );
        assert_eq!(
            (get("com espaço.txt").added, get("b.txt").removed),
            (Some(1), Some(1))
        );
        assert_eq!(get("bin.dat").added, None, "binário não tem linhas");
        assert!(
            diffstat(&w, "").is_err() && diffstat(&w, "HEAD; rm").is_err(),
            "só um commit em hexadecimal"
        );
        let big: String = (0..DIFFSTAT_MAX + 5)
            .map(|i| format!("1\t0\tf{i}\0"))
            .collect();
        let (files, total) = parse_numstat(&big);
        assert_eq!((files.len(), total), (DIFFSTAT_MAX, DIFFSTAT_MAX + 5));
        assert_eq!(parse_numstat("lixo\0\0").1, 0);
    }

    #[test]
    fn a_copy_is_edited_apart_and_lands_only_when_asked() {
        let r = Repo::new("copy");
        let proj = r.proj();
        // Mudança sem commit no checkout da pessoa: não vai para a cópia nem é tocada depois.
        std::fs::write(proj.join("b.txt"), "b da pessoa\n").unwrap();
        let mut w = create(
            &proj,
            &r.dest("writer"),
            &branch_name("s1", "writer"),
            Workspace::Copy,
        )
        .unwrap();
        assert_eq!(w.branch, "swarm/s1/writer");
        assert_eq!(
            (w.cwd.clone(), read(w.root.join("b.txt"))),
            (w.root.clone(), "b\n".to_string())
        );
        assert!(pending(&w).unwrap().is_empty());
        assert!(
            create(&proj, &r.dest("writer"), "swarm/s1/outro", Workspace::Copy)
                .unwrap_err()
                .contains("already exists")
        );

        std::fs::write(w.root.join("src/a.txt"), "um\nDOIS\ntres\n").unwrap();
        std::fs::write(w.root.join("novo.txt"), "novo\n").unwrap();
        assert_eq!(
            read(proj.join("src/a.txt")),
            "um\ndois\ntres\n",
            "o checkout da pessoa não muda"
        );
        let p = pending(&w).unwrap();
        assert_eq!((p.commits, p.dirty), (0, 2));
        let p = snapshot(&w, "swarm: work of @writer").unwrap();
        assert_eq!(
            (p.commits, p.dirty, p.files.clone()),
            (1, 0, vec!["novo.txt".to_string(), "src/a.txt".to_string()])
        );
        assert_eq!(describe(&p), "1 commit, 2 files: novo.txt, src/a.txt");
        assert_eq!(
            snapshot(&w, "de novo").unwrap().commits,
            1,
            "sem nada solto, não cria commit vazio"
        );
        assert!(
            !proj.join("novo.txt").exists(),
            "guardar na cópia não integra"
        );

        let head = land(&proj, &mut w, "").unwrap();
        assert_eq!(head.len(), 8);
        assert_eq!(read(proj.join("src/a.txt")), "um\nDOIS\ntres\n");
        assert_eq!(read(proj.join("novo.txt")), "novo\n");
        assert_eq!(
            read(proj.join("b.txt")),
            "b da pessoa\n",
            "o que ela tinha sem commit continua lá"
        );
        assert!(pending(&w).unwrap().is_empty() && !w.landed.is_empty());
        assert_eq!(
            g(&proj, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "main",
            "ela continua no branch dela"
        );

        // Mais trabalho depois de integrar: só o novo fica pendente.
        std::fs::write(w.root.join("novo.txt"), "novo 2\n").unwrap();
        assert_eq!(
            snapshot(&w, "mais").unwrap().files,
            vec!["novo.txt".to_string()]
        );
        land(&proj, &mut w, "").unwrap();
        assert_eq!(read(proj.join("novo.txt")), "novo 2\n");

        // Remover: a pasta some; o branch já juntado também. Fora da pasta do swarm, nada é apagado.
        let elsewhere = Work {
            root: proj.clone(),
            ..w.clone()
        };
        assert!(
            remove(&proj, &r.swarm(), &elsewhere)
                .unwrap_err()
                .contains("left alone")
        );
        let deep = Work {
            root: r.swarm().join("work/writer/src"),
            ..w.clone()
        };
        assert!(remove(&proj, &r.swarm(), &deep).is_err() && w.root.join("src").exists());
        remove(&proj, &r.swarm(), &w).unwrap();
        assert!(!w.root.exists() && proj.join("novo.txt").exists());
        assert_eq!(g(&proj, &["branch", "--list", "swarm/*"]), "");
    }

    #[test]
    fn a_conflict_is_undone_and_the_persons_checkout_stays_as_it_was() {
        let r = Repo::new("conflict");
        let proj = r.proj();
        let mut w = create(&proj, &r.dest("writer"), "swarm/s1/writer", Workspace::Copy).unwrap();
        std::fs::write(w.root.join("src/a.txt"), "um\nDOIS (agente)\ntres\n").unwrap();
        snapshot(&w, "agente").unwrap();
        // A pessoa mexe na mesma linha, sem commit: o git recusa antes de começar.
        std::fs::write(proj.join("src/a.txt"), "um\ndois (pessoa)\ntres\n").unwrap();
        let e = land(&proj, &mut w, "").unwrap_err();
        assert!(e.contains("git refused to merge"), "{e}");
        assert_eq!(read(proj.join("src/a.txt")), "um\ndois (pessoa)\ntres\n");
        // Com commit dela na mesma linha: conflito, desfeito.
        g(&proj, &["commit", "-q", "-am", "pessoa"]);
        let before = g(&proj, &["rev-parse", "HEAD"]);
        let e = land(&proj, &mut w, "").unwrap_err();
        assert_eq!(e, "conflicts in src/a.txt; the merge was undone");
        assert_eq!(g(&proj, &["rev-parse", "HEAD"]), before);
        assert_eq!(
            g(&proj, &["status", "--porcelain"]),
            "",
            "nenhuma junção pela metade"
        );
        assert!(
            w.landed.is_empty() && pending(&w).unwrap().commits == 1,
            "o trabalho continua pendente na cópia"
        );
        // Uma junção dela em andamento não é desfeita pelo app.
        g(&proj, &["checkout", "-q", "-b", "outra", "HEAD~1"]);
        std::fs::write(proj.join("src/a.txt"), "um\ndois (outra)\ntres\n").unwrap();
        g(&proj, &["commit", "-q", "-am", "outra"]);
        g(&proj, &["checkout", "-q", "main"]);
        assert!(git(&proj, &["merge", "-q", "outra"]).is_err());
        let e = land(&proj, &mut w, "").unwrap_err();
        assert!(e.contains("merge in progress"), "{e}");
        assert!(
            git(&proj, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok(),
            "a junção dela continua onde estava"
        );
        g(&proj, &["merge", "--abort"]);
        // Remover com trabalho não integrado apaga a pasta, mas o branch fica no repositório dela.
        remove(&proj, &r.swarm(), &w).unwrap();
        assert!(!w.root.exists());
        assert!(g(&proj, &["branch", "--list", "swarm/s1/writer"]).contains("swarm/s1/writer"));
    }

    #[test]
    fn a_clone_lands_through_a_fetch_and_a_subfolder_project_keeps_its_place() {
        let r = Repo::new("clone");
        // O projeto é uma subpasta do repositório: o agente roda na mesma subpasta da cópia.
        let proj = r.proj().join("src");
        let mut w = create(
            &proj,
            &r.dest("cloner"),
            "swarm/s1/cloner",
            Workspace::Clone,
        )
        .unwrap();
        assert_eq!(w.cwd, w.root.join("src"));
        assert!(
            w.root.join(".git").is_dir(),
            "um repositório inteiro, não um worktree"
        );
        std::fs::write(w.cwd.join("a.txt"), "um\ndois\ntres\nquatro\n").unwrap();
        let p = snapshot(&w, "swarm: work of @cloner").unwrap();
        assert_eq!(
            (p.commits, p.files.clone()),
            (1, vec!["src/a.txt".to_string()])
        );
        land(&proj, &mut w, "").unwrap();
        assert_eq!(read(proj.join("a.txt")), "um\ndois\ntres\nquatro\n");
        remove(&proj, &r.swarm(), &w).unwrap();
        assert!(!w.root.exists());
    }

    #[test]
    fn folders_without_git_or_without_commits_get_a_clear_refusal() {
        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("slim-work-plain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("plain")).unwrap();
        // GIT_CEILING_DIRECTORIES não é preciso: a pasta temporária não fica dentro de um repositório.
        let e = create(
            &base.join("plain"),
            &base.join("swarms/s1/work/x"),
            "swarm/s1/x",
            Workspace::Copy,
        )
        .unwrap_err();
        assert!(
            e.contains("not a git repository") && e.contains("workspace \"same\""),
            "{e}"
        );
        git(&base.join("plain"), &["init", "-q"]).unwrap();
        let e = create(
            &base.join("plain"),
            &base.join("swarms/s1/work/x"),
            "swarm/s1/x",
            Workspace::Copy,
        )
        .unwrap_err();
        assert!(e.contains("no commit yet"), "{e}");
        assert!(!base.join("swarms").exists(), "nada criado na recusa");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_the_commit_the_person_saw_lands_whatever_the_agent_did_after() {
        let r = Repo::new("pinned");
        let proj = r.proj();
        let mut w = create(&proj, &r.dest("writer"), "swarm/s1/writer", Workspace::Copy).unwrap();
        std::fs::write(w.root.join("novo.txt"), "visto\n").unwrap();
        let seen = snapshot(&w, "visto").unwrap().head;
        // Depois do pedido o agente escreve mais um commit: o clique dela não o deixa entrar.
        std::fs::write(w.root.join("novo.txt"), "trocado depois\n").unwrap();
        g(&w.root, &["commit", "-q", "-am", "depois"]);
        let e = land(&proj, &mut w, &seen).unwrap_err();
        assert!(
            e.contains("changed after the person was asked") && e.contains(short(&seen)),
            "{e}"
        );
        assert!(!proj.join("novo.txt").exists() && w.landed.is_empty());
        // De volta ao commit visto, mas noutro branch: entra o commit, e a conta de pendentes zera.
        g(&w.root, &["checkout", "-q", "-b", "swarm/s1/desvio", &seen]);
        land(&proj, &mut w, &seen).unwrap();
        assert_eq!(read(proj.join("novo.txt")), "visto\n");
        assert_eq!(w.landed, seen);
        assert!(pending(&w).unwrap().is_empty());
        assert_eq!(
            g(&proj, &["merge-base", "--is-ancestor", &seen, "HEAD"]),
            "",
            "o commit visto está no histórico dela"
        );
    }

    #[test]
    fn an_operation_of_the_person_in_progress_or_a_detached_head_refuses_the_merge() {
        let r = Repo::new("busy");
        let proj = r.proj();
        let mut w = create(&proj, &r.dest("writer"), "swarm/s1/writer", Workspace::Copy).unwrap();
        std::fs::write(w.root.join("novo.txt"), "novo\n").unwrap();
        snapshot(&w, "agente").unwrap();
        let gitdir = proj.join(".git");
        for (mark, said) in [
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("BISECT_LOG", "bisect"),
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
        ] {
            std::fs::write(gitdir.join(mark), "").unwrap();
            let e = land(&proj, &mut w, "").unwrap_err();
            assert!(
                e.contains(said) && e.contains("nothing was integrated"),
                "{mark}: {e}"
            );
            std::fs::remove_file(gitdir.join(mark)).unwrap();
        }
        let main = g(&proj, &["rev-parse", "HEAD"]);
        g(&proj, &["checkout", "-q", "--detach"]);
        let e = land(&proj, &mut w, "").unwrap_err();
        assert!(e.contains("detached HEAD"), "{e}");
        assert_eq!(g(&proj, &["rev-parse", "HEAD"]), main);
        assert!(!proj.join("novo.txt").exists() && w.landed.is_empty());
        g(&proj, &["checkout", "-q", "main"]);
        land(&proj, &mut w, "").unwrap();
        assert!(proj.join("novo.txt").exists());
    }

    #[test]
    fn repository_hooks_do_not_run_in_the_apps_git_calls() {
        let r = Repo::new("hooks");
        let proj = r.proj();
        let hooks = proj.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let mark = r.0.join("gancho-rodou");
        for h in [
            "pre-commit",
            "post-commit",
            "post-checkout",
            "post-merge",
            "pre-merge-commit",
            "commit-msg",
        ] {
            let p = hooks.join(h);
            std::fs::write(&p, format!("#!/bin/sh\necho {h} >> '{}'\n", mark.display())).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        // A cópia divide os ganchos com o repositório dela; a pessoa também mexe, para a junção
        // precisar de um commit (os ganchos de merge e de commit teriam o que fazer).
        let mut w = create(&proj, &r.dest("writer"), "swarm/s1/writer", Workspace::Copy).unwrap();
        std::fs::write(w.root.join("novo.txt"), "novo\n").unwrap();
        snapshot(&w, "agente").unwrap();
        std::fs::write(proj.join("b.txt"), "b dela\n").unwrap();
        git(&proj, &["commit", "-q", "-am", "dela"]).unwrap();
        land(&proj, &mut w, "").unwrap();
        remove(&proj, &r.swarm(), &w).unwrap();
        assert!(proj.join("novo.txt").exists());
        assert!(
            !mark.exists(),
            "rodou: {}",
            std::fs::read_to_string(&mark).unwrap_or_default()
        );
    }

    #[test]
    fn a_work_folder_path_that_climbs_out_is_left_alone() {
        let r = Repo::new("climb");
        let proj = r.proj();
        let w = create(&proj, &r.dest("writer"), "swarm/s1/writer", Workspace::Copy).unwrap();
        std::fs::create_dir_all(r.swarm().join("keep")).unwrap();
        std::fs::create_dir_all(r.swarm().join("other/writer")).unwrap();
        std::fs::create_dir_all(w.root.join("src/deep")).unwrap();
        // Só `work/<agente>`: nem outra pasta do swarm, nem uma subpasta da cópia, nem `..`.
        for bad in [
            "work/..",
            "work/../keep",
            "work/./writer/..",
            "../s1",
            "other/writer",
            "work/writer/src",
            "work",
            "keep",
        ] {
            let odd = Work {
                root: r.swarm().join(bad),
                kind: Workspace::Clone,
                ..w.clone()
            };
            assert!(
                remove(&proj, &r.swarm(), &odd)
                    .unwrap_err()
                    .contains("left alone"),
                "{bad}"
            );
        }
        assert!(
            r.swarm().join("keep").exists()
                && w.root.join("src/deep").exists()
                && r.swarm().join("other/writer").exists()
        );
    }

    #[test]
    fn lane_branch_sanitizes_slug_and_respects_max_length() {
        assert_eq!(
            lane_branch("Corrigir login OAuth!", 42),
            "slim/corrigir-login-oauth-42"
        );
        assert_eq!(lane_branch("   ---   ", 7), "slim/sessao-7");
        assert_eq!(
            lane_branch("Ação rápida & revisão 123", 9),
            "slim/acao-rapida-revisao-123-9"
        );
        let long = lane_branch(
            "este-e-um-slug-muito-grande-que-passa-facilmente-de-vinte-e-oito-caracteres",
            15,
        );
        assert!(long.starts_with("slim/"));
        assert!(long.ends_with("-15"));
        let slug_part = long
            .strip_prefix("slim/")
            .unwrap()
            .strip_suffix("-15")
            .unwrap();
        assert!(slug_part.len() <= 28, "slug muito longo: {slug_part}");
        assert!(
            slug_part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        );
        assert!(!slug_part.ends_with('-'));
    }

    #[test]
    fn forecast_merge_reports_nothing_clean_conflict_and_busy_without_touching_checkout() {
        let r = Repo::new("forecast");
        let proj = r.proj();
        let lanes_root = r.0.join("lanes");
        let branch = lane_branch("minha tarefa", 12);
        let w = create(&proj, &lanes_root.join("s-12"), &branch, Workspace::Copy).unwrap();

        // Sem alterações ainda.
        assert_eq!(
            forecast_merge(&proj, &w).unwrap(),
            MergeForecast::NothingToLand
        );

        // Alteração sem commit na lane.
        std::fs::write(w.root.join("novo.txt"), "oi\n").unwrap();
        assert_eq!(
            forecast_merge(&proj, &w).unwrap(),
            MergeForecast::Clean {
                commits: 0,
                files: 1
            }
        );

        // Commit limpo na lane.
        snapshot(&w, "lane commit").unwrap();
        assert_eq!(
            forecast_merge(&proj, &w).unwrap(),
            MergeForecast::Clean {
                commits: 1,
                files: 1
            }
        );
        assert!(
            !proj.join("novo.txt").exists(),
            "forecast nunca toca no checkout da pessoa"
        );

        // Conflito no mesmo arquivo (commit na lane e no main).
        std::fs::write(w.root.join("src/a.txt"), "um\ndois (lane)\ntres\n").unwrap();
        snapshot(&w, "lane edita a").unwrap();
        std::fs::write(proj.join("src/a.txt"), "um\ndois (main)\ntres\n").unwrap();
        g(&proj, &["commit", "-q", "-am", "main edita a"]);

        let head_before = g(&proj, &["rev-parse", "HEAD"]);
        match forecast_merge(&proj, &w).unwrap() {
            MergeForecast::Conflict { files } => assert_eq!(files, vec!["src/a.txt".to_string()]),
            other => panic!("esperava conflito, veio {other:?}"),
        }
        assert_eq!(g(&proj, &["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            g(&proj, &["status", "--porcelain"]),
            "",
            "forecast não suja o checkout"
        );

        // O agente recebe os arquivos e o comando que traz o commit da pessoa para a cópia; rodar
        // o comando deixa o conflito lá, para ele resolver, e o checkout dela intacto.
        let (files, command) = conflict_help(&proj, &w).expect("conflito previsto");
        assert_eq!(files, vec!["src/a.txt".to_string()]);
        assert_eq!(command, format!("git merge {head_before}"));
        assert!(
            Command::new("git")
                .current_dir(&w.root)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "merge",
                    &head_before
                ])
                .output()
                .is_ok_and(|o| !o.status.success())
        );
        assert!(
            std::fs::read_to_string(w.root.join("src/a.txt"))
                .unwrap()
                .contains("<<<<<<<")
        );
        g(&w.root, &["merge", "--abort"]);
        assert_eq!(g(&proj, &["status", "--porcelain"]), "");

        // Checkout ocupado (detached HEAD).
        g(&proj, &["checkout", "-q", "--detach"]);
        assert!(
            conflict_help(&proj, &w).is_none(),
            "sem previsão, a junção de verdade decide"
        );
        assert!(matches!(
            forecast_merge(&proj, &w).unwrap(),
            MergeForecast::Busy(_)
        ));
        g(&proj, &["checkout", "-q", "main"]);
    }

    #[test]
    fn clone_heavy_ignored_caches_copies_ignored_target_without_dirtying_git_status() {
        let r = Repo::new("cow-cache");
        let proj = r.proj();
        std::fs::write(proj.join(".gitignore"), "target/\n").unwrap();
        g(&proj, &["add", ".gitignore"]);
        g(&proj, &["commit", "-q", "-m", "ignore target"]);
        std::fs::create_dir_all(proj.join("target/debug")).unwrap();
        std::fs::write(proj.join("target/debug/bin"), "cached").unwrap();

        let w = create(
            &proj,
            &r.swarm().join("worker-cow"),
            "swarm/s1/worker-cow",
            Workspace::Copy,
        )
        .unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(
                std::fs::read_to_string(w.root.join("target/debug/bin")).unwrap(),
                "cached"
            );
            assert_eq!(g(&w.root, &["status", "--porcelain"]), "");
        }
    }

    #[test]
    fn remove_under_removes_direct_lane_child_and_rejects_escapes() {
        let r = Repo::new("remove-under");
        let proj = r.proj();
        let lanes_root = r.0.join("lanes");
        let branch = lane_branch("teste", 5);
        let mut w = create(&proj, &lanes_root.join("s-5"), &branch, Workspace::Copy).unwrap();
        std::fs::write(w.root.join("lane.txt"), "ok\n").unwrap();
        snapshot(&w, "lane").unwrap();
        land(&proj, &mut w, "").unwrap();

        std::fs::create_dir_all(r.0.join("keep")).unwrap();
        for bad in [
            lanes_root.clone(),
            lanes_root.join(".."),
            lanes_root.join("../keep"),
            lanes_root.join("s-5/src"),
            lanes_root.join("other/s-5"),
            proj.clone(),
        ] {
            let odd = Work {
                root: bad.clone(),
                ..w.clone()
            };
            assert!(
                remove_under(&proj, &lanes_root, &odd)
                    .unwrap_err()
                    .contains("left alone"),
                "{}",
                bad.display()
            );
        }
        assert!(r.0.join("keep").exists() && w.root.exists());

        remove_under(&proj, &lanes_root, &w).unwrap();
        assert!(!w.root.exists());
        assert_eq!(g(&proj, &["branch", "--list", &branch]), "");
    }

    #[test]
    fn forecast_merge_detects_conflict_in_clone_workspace() {
        let r = Repo::new("forecast-clone-conflict");
        let proj = r.proj();
        let w = create(
            &proj,
            &r.dest("worker-clone"),
            "swarm/s1/worker-clone",
            Workspace::Clone,
        )
        .unwrap();
        // Edita o mesmo arquivo no clone e no projeto principal para forçar conflito real.
        std::fs::write(w.root.join("a.txt"), "versao-clone\n").unwrap();
        snapshot(&w, "alteracao no clone").unwrap();
        std::fs::write(proj.join("a.txt"), "versao-main\n").unwrap();
        g(&proj, &["add", "a.txt"]);
        g(&proj, &["commit", "-q", "-m", "alteracao na main"]);

        match forecast_merge(&proj, &w).unwrap() {
            MergeForecast::Conflict { files } => {
                assert!(
                    files.iter().any(|f| f == "a.txt"),
                    "esperava conflito em a.txt, veio: {files:?}"
                );
            }
            other => {
                panic!("esperava MergeForecast::Conflict em Workspace::Clone, veio: {other:?}")
            }
        }
    }

    #[test]
    fn inspect_repo_batches_toplevel_prefix_and_head_in_one_call() {
        let r = Repo::new("inspect-batch");
        let proj = r.proj();
        let expected_head = g(&proj, &["rev-parse", "--verify", "HEAD"]);
        let expected_top = proj.canonicalize().unwrap();

        let (top, prefix, head) = inspect_repo(&proj).unwrap();
        assert_eq!(top.canonicalize().unwrap(), expected_top);
        assert_eq!(prefix, "");
        assert_eq!(head, expected_head);

        let sub = proj.join("src");
        let (sub_top, sub_prefix, sub_head) = inspect_repo(&sub).unwrap();
        assert_eq!(sub_top.canonicalize().unwrap(), expected_top);
        assert_eq!(sub_prefix, "src/");
        assert_eq!(sub_head, expected_head);

        // Repositório sem commit distingue claramente de pasta sem git.
        let empty = r.0.join("empty-git");
        std::fs::create_dir_all(&empty).unwrap();
        let err_plain = inspect_repo(&empty).unwrap_err();
        assert!(err_plain.contains("not a git repository"), "{err_plain}");
        g(&empty, &["init", "-q", "-b", "main"]);
        let err_empty = inspect_repo(&empty).unwrap_err();
        assert!(err_empty.contains("no commit yet"), "{err_empty}");
    }

    #[test]
    fn filter_ignored_paths_batches_check_ignore_over_stdin_with_spaces_and_nested_dirs() {
        let r = Repo::new("check-ignore-batch");
        let proj = r.proj();
        std::fs::write(
            proj.join(".gitignore"),
            "target/\nweb/node_modules/\nmy app/target/\n",
        )
        .unwrap();
        g(&proj, &["add", ".gitignore"]);
        g(&proj, &["commit", "-q", "-m", "gitignore"]);

        for dir in [
            "target",
            "node_modules",
            "web/node_modules",
            "my app/target",
            "pkg/node_modules",
        ] {
            std::fs::create_dir_all(proj.join(dir)).unwrap();
        }
        // Sem candidatos -> lista vazia sem erro.
        assert!(filter_ignored_paths(&proj, &[]).is_empty());

        let mut ignored = discover_ignored_caches(&proj);
        ignored.sort();
        assert_eq!(
            ignored,
            vec![
                PathBuf::from("my app/target"),
                PathBuf::from("target"),
                PathBuf::from("web/node_modules"),
            ]
        );
    }

    #[test]
    fn create_batch_creates_multiple_copy_and_clone_worktrees_in_parallel_without_races() {
        let r = Repo::new("parallel-batch");
        let proj = r.proj();
        std::fs::write(proj.join(".gitignore"), "target/\napp/node_modules/\n").unwrap();
        std::fs::create_dir_all(proj.join("app")).unwrap();
        std::fs::write(proj.join("app/lib.rs"), "pub fn ok() {}\n").unwrap();
        g(&proj, &["add", "-A"]);
        g(&proj, &["commit", "-q", "-m", "add app and gitignore"]);
        std::fs::create_dir_all(proj.join("target/debug")).unwrap();
        std::fs::write(proj.join("target/debug/stamp"), "cached-rust").unwrap();
        std::fs::create_dir_all(proj.join("app/node_modules/pkg")).unwrap();
        std::fs::write(proj.join("app/node_modules/pkg/index.js"), "ok").unwrap();

        let sub_proj = proj.join("app");
        let specs = vec![
            CreateSpec {
                dest: r.dest("w1"),
                branch: branch_name("s1", "w1"),
                kind: Workspace::Copy,
            },
            CreateSpec {
                dest: r.dest("w2"),
                branch: branch_name("s1", "w2"),
                kind: Workspace::Copy,
            },
            CreateSpec {
                dest: r.dest("w3"),
                branch: branch_name("s1", "w3"),
                kind: Workspace::Copy,
            },
            CreateSpec {
                dest: r.dest("w4"),
                branch: branch_name("s1", "w4"),
                kind: Workspace::Copy,
            },
            CreateSpec {
                dest: r.dest("c1"),
                branch: branch_name("s1", "c1"),
                kind: Workspace::Clone,
            },
            CreateSpec {
                dest: r.dest("c2"),
                branch: branch_name("s1", "c2"),
                kind: Workspace::Clone,
            },
        ];

        let results = create_batch(&sub_proj, &specs);
        assert_eq!(results.len(), specs.len());
        for (spec, res) in specs.iter().zip(results) {
            let w = res.unwrap_or_else(|e| panic!("{} failed: {e}", spec.branch));
            assert_eq!(w.kind, spec.kind);
            assert_eq!(w.root, spec.dest);
            assert_eq!(w.cwd, spec.dest.join("app"));
            assert_eq!(w.branch, spec.branch);
            assert_eq!(
                g(&w.root, &["rev-parse", "--abbrev-ref", "HEAD"]),
                spec.branch
            );
            assert_eq!(g(&w.root, &["status", "--porcelain"]), "");
            assert_eq!(read(w.cwd.join("lib.rs")), "pub fn ok() {}\n");
            if cfg!(target_os = "macos") {
                assert_eq!(read(w.root.join("target/debug/stamp")), "cached-rust");
                assert_eq!(read(w.root.join("app/node_modules/pkg/index.js")), "ok");
            }
            remove_with(&sub_proj, &r.swarm(), &w, true).unwrap();
        }
    }

    #[test]
    fn snapshot_and_pending_ignore_unsafe_untracked_files_in_untracked_subdirs() {
        let r = Repo::new("unsafe-untracked-subdir");
        let proj = r.proj();
        let w = create(&proj, &r.dest("writer"), "swarm/s1/writer", Workspace::Copy).unwrap();

        std::fs::create_dir_all(w.root.join("secrets")).unwrap();
        std::fs::write(w.root.join("secrets/.env"), "API_KEY=do-not-commit\n").unwrap();

        let p = snapshot(&w, "should skip unsafe untracked file in subdir").unwrap();
        assert_eq!(p.commits, 0, "unsafe secrets/.env must not be committed");
        assert_eq!(
            p.dirty, 0,
            "pending must report dirty == 0 for skipped secrets/.env in untracked subdir"
        );
        assert!(w.root.join("secrets/.env").exists());

        // Safe sibling inside the same untracked subdir is still snapshotted cleanly,
        // and `pending` continues to report `dirty == 0` afterward.
        std::fs::write(w.root.join("secrets/public.txt"), "safe\n").unwrap();
        let p2 = snapshot(&w, "commit safe sibling only").unwrap();
        assert_eq!(p2.commits, 1);
        assert_eq!(p2.dirty, 0);
        assert_eq!(p2.files, vec!["secrets/public.txt".to_string()]);
        assert_eq!(pending(&w).unwrap().dirty, 0);
    }
}
