//! O quadro: um arquivo JSONL em que só se acrescenta, uma linha por evento. Vários processos
//! escrevem nele (o app e um servidor MCP por agente); cada escrita trava o arquivo, lê o último
//! número e acrescenta a linha seguinte, então os números nunca repetem nem pulam.

use super::mentions::Mention;
use super::roster::Control;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Tamanho máximo do texto de um post (bytes).
pub const POST_MAX: usize = 4096;
/// Tamanho máximo de uma linha já serializada (texto, menções e dados de um pedido).
pub const LINE_MAX: usize = 32 * 1024;
/// Janela inicial no fim do arquivo para achar o último número (dobra até achar).
const TAIL: u64 = 8 * 1024;
/// Quanto uma leitura traz no máximo; o resto vem na próxima.
const READ_MAX: u64 = 4 * 1024 * 1024;
/// Espera máxima pela trava do arquivo antes de desistir da escrita.
const LOCK_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Mensagem de um agente.
    Post,
    /// Mudança no registro (ver `Control`).
    Control,
    /// Pedido de um servidor MCP ao app (criar agente, trocar modelo…), respondido por `request_id`.
    Request,
    Response,
    /// Aviso do próprio app ("@backend parece travado"), assinado por `app`.
    Note,
    /// Tipo de uma versão mais nova do app: lido e ignorado, sem perder a numeração.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Número da linha: 1, 2, 3… Dado pelo quadro na escrita.
    #[serde(default)]
    pub n: u64,
    pub from: String,
    #[serde(default)]
    pub at_ms: u64,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Já resolvidas na hora do post: um destinatário por agente.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Mention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<Control>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Post com a atribuição deste agente (o brief).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_for: Option<String>,
    /// Argumentos de um pedido ou o resultado de uma resposta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl Entry {
    pub fn post(from: &str, text: &str, mentions: Vec<Mention>) -> Entry {
        Entry {
            n: 0,
            from: from.to_string(),
            at_ms: 0,
            kind: Kind::Post,
            text: text.to_string(),
            mentions,
            channel: None,
            control: None,
            request_id: None,
            brief_for: None,
            data: None,
        }
    }

    pub fn control(from: &str, c: Control) -> Entry {
        Entry {
            kind: Kind::Control,
            control: Some(c),
            ..Entry::post(from, "", Vec::new())
        }
    }

    pub fn note(text: &str, mentions: Vec<Mention>) -> Entry {
        Entry {
            kind: Kind::Note,
            ..Entry::post(super::roster::APP, text, mentions)
        }
    }

    /// Chama este agente (menção direta, de grupo, de canal ou `@all`).
    pub fn mentions_member(&self, name: &str) -> bool {
        self.mentions.iter().any(|m| m.to == name)
    }
}

#[derive(Debug)]
pub enum BoardError {
    Io(io::Error),
    Empty,
    TooLarge(usize),
    LineTooLarge(usize),
    MissingControl,
    Busy,
    Exhausted,
}

impl From<io::Error> for BoardError {
    fn from(e: io::Error) -> Self {
        BoardError::Io(e)
    }
}

// Mensagens em inglês: são lidas pelo modelo nas respostas das ferramentas.
impl fmt::Display for BoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BoardError::Io(e) => write!(f, "could not write to the board: {e}"),
            BoardError::Empty => write!(f, "the message is empty"),
            BoardError::TooLarge(n) => write!(
                f,
                "message too large ({n} bytes, limit {POST_MAX}); post a summary and write the details to a file"
            ),
            BoardError::LineTooLarge(n) => {
                write!(f, "entry too large ({n} bytes, limit {LINE_MAX})")
            }
            BoardError::MissingControl => write!(f, "control entry without a change"),
            BoardError::Busy => write!(f, "the board is busy; retry in a moment"),
            BoardError::Exhausted => {
                write!(f, "the board has no line numbers left; start a new swarm")
            }
        }
    }
}

fn empty_batch(offset: u64, restarted: bool) -> Batch {
    Batch {
        offset,
        restarted,
        ..Batch::default()
    }
}
#[derive(Debug, Default)]
pub struct Batch {
    pub entries: Vec<Entry>,
    /// Posição para a próxima leitura (logo depois da última linha completa).
    pub offset: u64,
    /// Linhas que não eram JSON válido (uma escrita cortada no meio, por exemplo).
    #[cfg(test)]
    pub skipped: usize,
    /// O arquivo encolheu (foi trocado): a leitura recomeçou do início.
    pub restarted: bool,
}

#[cfg(unix)]
type IdleKey = (u64, u64, u64, i64, i64);

pub struct Board {
    path: PathBuf,
    #[cfg(unix)]
    cached_idle: std::sync::Mutex<Option<IdleKey>>,
}

impl Board {
    pub fn at(dir: &Path) -> Board {
        Board {
            path: dir.join("board.jsonl"),
            #[cfg(unix)]
            cached_idle: std::sync::Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(unix)]
    fn set_idle_cache(&self, key: Option<IdleKey>) {
        *crate::util::lock_unpoisoned(&self.cached_idle) = key;
    }

    /// Acrescenta a linha e devolve-a com o número e a hora dados pelo quadro.
    pub fn append(&self, mut e: Entry) -> Result<Entry, BoardError> {
        match e.kind {
            Kind::Post | Kind::Note if e.text.trim().is_empty() => return Err(BoardError::Empty),
            Kind::Post | Kind::Note if e.text.len() > POST_MAX => {
                return Err(BoardError::TooLarge(e.text.len()));
            }
            Kind::Control if e.control.is_none() => return Err(BoardError::MissingControl),
            _ => {}
        }
        let mut opts = OpenOptions::new();
        opts.read(true).append(true).create(true);
        // Os posts podem ter trechos de código e caminhos: só o dono lê.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&self.path)?;
        // Serializa escritas dentro do mesmo processo por Mutex (sem spin/sleep em `flock`).
        let _proc_lock = inprocess_append_lock(&self.path);
        let _proc_guard = crate::util::lock_unpoisoned(&_proc_lock);
        lock(&f)?;
        let len = f.metadata()?.len();
        let (last, ends_in_newline) = last_number(&mut f, len)?;
        e.n = last.checked_add(1).ok_or(BoardError::Exhausted)?;
        if e.at_ms == 0 {
            e.at_ms = crate::store::now_ms();
        }
        let mut line = Vec::with_capacity(256 + e.text.len());
        // Sobra de uma escrita cortada sem quebra de linha: fecha-a para não colar nesta.
        if !ends_in_newline {
            line.push(b'\n');
        }
        serde_json::to_writer(&mut line, &e).map_err(io::Error::from)?;
        if line.len() > LINE_MAX {
            return Err(BoardError::LineTooLarge(line.len()));
        }
        line.push(b'\n');
        f.write_all(&line)?;
        #[cfg(unix)]
        self.set_idle_cache(None);
        Ok(e)
    }

    /// Linhas completas a partir de `offset` (0 = do começo). Sem nada novo, não lê o arquivo.
    pub fn read_from(&self, offset: u64) -> io::Result<Batch> {
        #[cfg(unix)]
        if offset > 0 {
            use std::os::unix::fs::MetadataExt;
            match std::fs::metadata(&self.path) {
                Ok(meta) => {
                    let key = (
                        offset,
                        meta.len(),
                        meta.ino(),
                        meta.mtime(),
                        meta.mtime_nsec(),
                    );
                    if *crate::util::lock_unpoisoned(&self.cached_idle) == Some(key) {
                        return Ok(empty_batch(offset, false));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    self.set_idle_cache(None);
                    return Ok(empty_batch(offset, false));
                }
                Err(e) => return Err(e),
            }
        }
        let mut f = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                #[cfg(unix)]
                self.set_idle_cache(None);
                return Ok(empty_batch(offset, false));
            }
            Err(e) => return Err(e),
        };
        let meta = f.metadata()?;
        let len = meta.len();
        // Encolheu, ou foi trocado por outro maior (a posição não cai logo depois de uma quebra
        // de linha): recomeça do início.
        let restarted = offset > len || (offset > 0 && !newline_before(&mut f, offset)?);
        let offset = if restarted { 0 } else { offset };
        if offset == len {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                self.set_idle_cache(
                    (offset > 0 && !restarted)
                        .then(|| (offset, len, meta.ino(), meta.mtime(), meta.mtime_nsec())),
                );
            }
            return Ok(empty_batch(offset, restarted));
        }
        #[cfg(unix)]
        self.set_idle_cache(None);
        f.seek(SeekFrom::Start(offset))?;
        let want = (len - offset).min(READ_MAX);
        let mut buf = Vec::with_capacity(want as usize);
        (&mut f).take(want).read_to_end(&mut buf)?;
        // Só até a última quebra de linha: uma escrita ainda em andamento fica para depois.
        let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
            // Uma "linha" maior que a leitura inteira é lixo: avança até a próxima quebra de linha
            // para que o próximo `read_from` encontre `\n` antes de `offset` e não reinicie em loop.
            if want == READ_MAX {
                let mut pos = offset + want;
                let mut probe = vec![0u8; 64 * 1024];
                while pos < len {
                    let n = f.read(&mut probe)?;
                    if n == 0 {
                        break;
                    }
                    if let Some(nl) = probe[..n].iter().position(|b| *b == b'\n') {
                        return Ok(Batch {
                            offset: pos + nl as u64 + 1,
                            #[cfg(test)]
                            skipped: 1,
                            restarted,
                            ..Batch::default()
                        });
                    }
                    pos += n as u64;
                }
            }
            return Ok(empty_batch(offset, restarted));
        };
        let mut out = Batch {
            offset: offset + end as u64 + 1,
            restarted,
            ..Batch::default()
        };
        for line in buf[..end]
            .split(|b| *b == b'\n')
            .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        {
            match serde_json::from_slice::<Entry>(line) {
                // O quadro nunca escreve linha maior que `LINE_MAX`: uma maior veio por fora.
                Ok(e) if line.len() <= LINE_MAX + 1 => out.entries.push(e),
                _ => {
                    #[cfg(test)]
                    {
                        out.skipped += 1;
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Trava por arquivo dentro do processo para evitar spin/sleep de `flock` entre threads locais.
fn inprocess_append_lock(path: &Path) -> std::sync::Arc<std::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let mut map = crate::util::lock_unpoisoned(&LOCKS);
    if map.len() > 64 {
        map.retain(|_, v| Arc::strong_count(v) > 1);
    }
    Arc::clone(
        map.entry(path.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(()))),
    )
}

/// Trava exclusiva entre processos e entre aberturas no mesmo processo (solta ao fechar), com
/// espera limitada: um processo travado não prende os outros para sempre.
fn lock(f: &File) -> Result<(), BoardError> {
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(BoardError::Busy),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

/// O byte antes de `offset` é uma quebra de linha (a posição salva ainda vale neste arquivo).
fn newline_before(f: &mut File, offset: u64) -> io::Result<bool> {
    f.seek(SeekFrom::Start(offset - 1))?;
    let mut b = [0u8; 1];
    f.read_exact(&mut b)?;
    Ok(b[0] == b'\n')
}

/// Último número gravado e se o arquivo termina em quebra de linha. Lê uma janela no fim do
/// arquivo e dobra-a até achar uma linha válida (ou chegar ao começo).
fn last_number(f: &mut File, len: u64) -> io::Result<(u64, bool)> {
    if len == 0 {
        return Ok((0, true));
    }
    let mut window = TAIL;
    let mut start = len.saturating_sub(window);
    loop {
        f.seek(SeekFrom::Start(start))?;
        let mut buf = Vec::with_capacity((len - start) as usize);
        f.read_to_end(&mut buf)?;
        let ends = buf.last() == Some(&b'\n');
        let mut lines: Vec<&[u8]> = buf.split(|b| *b == b'\n').collect();
        // Começando no meio do arquivo, o primeiro pedaço é o fim de uma linha cortada.
        if start > 0 {
            lines.remove(0);
        }
        // A linha inteira tem de ser válida, como na leitura: um pedaço que só tenha `"n"` não conta.
        if let Some(e) = lines
            .iter()
            .rev()
            .find_map(|l| serde_json::from_slice::<Entry>(l).ok())
        {
            return Ok((e.n, ends));
        }
        if start == 0 {
            return Ok((0, ends));
        }
        window = window.saturating_mul(2);
        start = len.saturating_sub(window);
    }
}

/// Limite de frequência de posts de um agente: rajada de `BURST`, depois um a cada `1/PER_S` s.
#[derive(Debug, Default)]
pub struct RateLimit {
    tokens: f64,
    last: Option<Instant>,
}

impl RateLimit {
    const BURST: f64 = 5.0;
    const PER_S: f64 = 0.5;

    /// Gasta uma vez; `false` quando é cedo demais ("posting too fast; slow down and retry").
    pub fn allow(&mut self, now: Instant) -> bool {
        self.tokens = match self.last {
            // Começa com a rajada inteira.
            None => Self::BURST,
            Some(last) => (self.tokens
                + now.saturating_duration_since(last).as_secs_f64() * Self::PER_S)
                .min(Self::BURST),
        };
        self.last = Some(now);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}
