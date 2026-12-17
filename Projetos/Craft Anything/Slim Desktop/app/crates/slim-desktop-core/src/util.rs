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
