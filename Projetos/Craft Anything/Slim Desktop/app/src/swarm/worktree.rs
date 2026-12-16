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
