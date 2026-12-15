//! Utilitários centrais compartilhados: FNV-1a rápido, mutex tolerante a poison, `block_on`,
//! ambiente (`home_dir`, `user_shell`), abertura de links/arquivos no SO e `TestDir` para testes.

use std::future::Future;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x100000001b3;

/// Construtor enxuto de hash FNV-1a de 64 bits (implementa `Hasher` para qualquer tipo `#[derive(Hash)]`).
#[derive(Clone, Copy)]
pub struct Fnv64(u64);

impl Default for Fnv64 {
    fn default() -> Self {
        Self::new()
    }
}

impl Fnv64 {
    pub fn new() -> Self {
        Self(FNV_OFFSET)
    }

    pub fn seeded(seed: u64) -> Self {
        Self(FNV_OFFSET ^ seed)
    }

    pub fn u64(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(FNV_PRIME);
    }

    pub fn byte(&mut self, b: u8) {
        self.0 = (self.0 ^ u64::from(b)).wrapping_mul(FNV_PRIME);
    }

    pub fn bytes(&mut self, bs: &[u8]) {
        for &b in bs {
            self.byte(b);
        }
    }

    pub fn str_fast(&mut self, s: &str) {
        self.u64(text_sig(s));
    }

    pub fn finish_u64(self) -> u64 {
        self.0
    }
}

impl Hasher for Fnv64 {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.bytes(bytes);
    }
}

pub fn hash_of<T: Hash + ?Sized>(val: &T) -> u64 {
    let mut h = Fnv64::new();
    val.hash(&mut h);
    h.finish()
}

fn bytes_sig(b: &[u8]) -> u64 {
    // Oito bytes por vez (multiplica e dobra): os caches chamam isto a cada quadro para
    // strings/caminhos sem custo byte a byte.
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut h = (b.len() as u64).wrapping_mul(K) ^ FNV_OFFSET;
    let (words, rem) = b.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes(*w)).wrapping_mul(K);
        h ^= h >> 32;
    }
    let tail = rem
        .iter()
        .enumerate()
        .fold(0u64, |t, (i, &x)| t | u64::from(x) << (8 * i));
    h = (h ^ tail).wrapping_mul(K);
    h ^ (h >> 29)
}

pub fn text_sig(s: &str) -> u64 {
    bytes_sig(s.as_bytes())
}

/// Bloqueia mutex ignorando poison (útil para estados em memória que não dependem de invariantes quebradas).
pub fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Executa um `Future` curto (`rfd::AsyncFileDialog`) numa thread própria sem criar runtime Tokio.
pub fn block_on<F: Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// Pasta pessoal da pessoa usuária (`USERPROFILE` primeiro no Windows para casar com o núcleo).
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Shell padrão do sistema: no Unix exige caminho absoluto existente em `$SHELL`, senão `/bin/zsh` ou `/bin/sh`.
pub fn user_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into())
    }
    #[cfg(not(windows))]
    {
        if let Ok(s) = std::env::var("SHELL")
            && !s.trim().is_empty()
        {
            let p = Path::new(&s);
            if p.is_absolute() && p.exists() {
                return s;
            }
        }
        if Path::new("/bin/zsh").exists() {
            "/bin/zsh".into()
        } else {
            "/bin/sh".into()
        }
    }
}

/// Só endereços http(s) válidos com host e sem espaços ou caracteres de controle saem para o navegador.
pub fn is_web_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    if rest.is_empty() || rest.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((host, after_close)) = after_open.split_once(']') else {
            return false;
        };
        if host.is_empty() {
            return false;
        }
        if !after_close.is_empty() {
            let Some(port) = after_close.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
        }
        return true;
    }
    let (host, port) = match host_port.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (host_port, None),
    };
    if host.is_empty() || matches!(host, "." | "..") || host.contains(['[', ']']) {
        return false;
    }
    if let Some(p) = port
        && (p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    true
}

const OPENER: &str = if cfg!(target_os = "macos") {
    "/usr/bin/open"
} else if cfg!(target_os = "windows") {
    "explorer"
} else {
    "xdg-open"
};

#[cfg(any(target_os = "macos", test))]
fn macos_open_args(path: &Path) -> [&std::ffi::OsStr; 2] {
    ["--".as_ref(), path.as_os_str()]
}

#[cfg(any(target_os = "macos", test))]
fn macos_reveal_args(path: &Path) -> [&std::ffi::OsStr; 3] {
    ["-R".as_ref(), "--".as_ref(), path.as_os_str()]
}

fn spawn_detached(mut cmd: std::process::Command) -> bool {
    match cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            let _ = std::thread::Builder::new()
                .name("slim-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            true
        }
        Err(_) => false,
    }
}

fn spawn_opener(args: &[&std::ffi::OsStr]) -> bool {
    let mut cmd = std::process::Command::new(OPENER);
    cmd.args(args);
    spawn_detached(cmd)
}

pub fn open_url(url: &str) -> bool {
    is_web_url(url) && spawn_opener(&[url.as_ref()])
}

pub fn open_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = spawn_opener(&macos_open_args(path));
    #[cfg(not(target_os = "macos"))]
    let _ = spawn_opener(&[path.as_os_str()]);
}

pub fn reveal_in_finder(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = spawn_opener(&macos_reveal_args(path));
    #[cfg(not(target_os = "macos"))]
    open_in_file_manager(path.parent().unwrap_or(path));
}

pub fn canonical_path_or_self(path: &Path) -> PathBuf {
    use std::collections::HashMap;
    use std::sync::{LazyLock, RwLock};
    const MAX_ENTRIES: usize = 128;
    static CACHE: LazyLock<RwLock<HashMap<PathBuf, PathBuf>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = CACHE.read()
        && let Some(hit) = guard.get(path)
    {
        return hit.clone();
    }
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if resolved.exists()
        && let Ok(mut guard) = CACHE.write()
    {
        if guard.len() >= MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), resolved.clone());
    }
    resolved
}

/// Diretório temporário único e limpo ao sair de escopo (canonizado para compatibilidade macOS `/private/var`).
#[cfg(test)]
pub struct TestDir(pub PathBuf);

#[cfg(test)]
impl TestDir {
    pub fn new(tag: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap_or_else(|_| std::env::temp_dir());
        let p = base.join(format!("slim-desktop-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else if ty.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, &to)?;
            #[cfg(not(unix))]
            std::fs::copy(entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// Repositório git pré-inicializado em disco para ser clonado via cópia em testes de propriedade.
#[cfg(test)]
pub struct SeedGitRepo {
    dir: TestDir,
}

#[cfg(test)]
impl SeedGitRepo {
    pub fn new(tag: &str, seed_files: &[(&str, &str)]) -> Self {
        let dir = TestDir::new(tag);
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {:?}", out);
        };
        run_git(&["init", "-q", "-b", "main"]);
        let cfg_path = dir.path().join(".git/config");
        let mut cfg = std::fs::read_to_string(&cfg_path).unwrap();
        cfg.push_str(
            "\n[user]\n\tname = Pessoa\n\temail = pessoa@example.invalid\n[commit]\n\tgpgsign = false\n",
        );
        std::fs::write(&cfg_path, cfg).unwrap();
        if !seed_files.is_empty() {
            for &(rel, content) in seed_files {
                let p = dir.path().join(rel);
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                std::fs::write(p, content).unwrap();
            }
            run_git(&["add", "-A"]);
            run_git(&["commit", "-q", "-m", "seed"]);
        }
        Self { dir }
    }

    pub fn clone_to(&self, dst: &Path) {
        copy_dir_all(self.dir.path(), dst).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_web_url_rejects_control_chars_and_hostless_urls() {
        for good in [
            "https://auth.openai.com/oauth/authorize?x=1",
            "http://localhost:1455/callback",
            "https://example.com",
            "https://[::1]:8443/path",
            "http://127.0.0.1:8080/a?b=1#c",
        ] {
            assert!(is_web_url(good), "deveria aceitar {good:?}");
        }
        for bad in [
            "",
            "https://",
            "http://",
            "https:///",
            "https://?x",
            "https://#x",
            "http://:80",
            "http://example.com:",
            "http://example.com:abc",
            "https://.",
            "https://..",
            "https://[]",
            "https://[::1",
            "https://a\nb",
            "https://a\tb",
            "https://a\x00b",
            "https://a\x7fb",
            "https://a b",
            " https://a",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "-a Calculator",
        ] {
            assert!(!is_web_url(bad), "deveria rejeitar {bad:?}");
        }
    }

    #[test]
    fn macos_opener_uses_system_open_and_double_dash_before_dash_paths() {
        #[cfg(target_os = "macos")]
        assert_eq!(OPENER, "/usr/bin/open");

        let weird = Path::new("-weird");
        assert_eq!(
            macos_open_args(weird),
            [std::ffi::OsStr::new("--"), std::ffi::OsStr::new("-weird")]
        );
        assert_eq!(
            macos_reveal_args(weird),
            [
                std::ffi::OsStr::new("-R"),
                std::ffi::OsStr::new("--"),
                std::ffi::OsStr::new("-weird"),
            ]
        );
    }
}
