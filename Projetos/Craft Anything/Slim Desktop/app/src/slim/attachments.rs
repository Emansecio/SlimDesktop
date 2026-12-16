use super::*;

pub fn session_path(cwd: &Path, id: &str) -> Option<PathBuf> {
    let ok = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| {
        cwd.join(".slim")
            .join("sessions")
            .join(format!("{id}.jsonl"))
    })
}

/// Regra de um agente de swarm só leitura para CLIs legados (o motor nativo Slim usa os modos
/// reais do runtime com `slim_swarm` na allowlist; ver `mode_of`).
pub(super) const SWARM_READ_ONLY: &str = "You are a read-only member of this swarm: do not create, edit, move or delete files, and do not run commands that change the project or anything outside it. Read, run checks and report on the board.";
/// Mesma regra no modo Planejar para CLIs legados.
pub(super) const SWARM_PLAN: &str = "You are a planning-only member of this swarm: investigate, but do not create, edit, move or delete files, and do not run commands that change the project or anything outside it. Publish the plan on the board.";

/// O texto que o agente recebe. As instruções do papel de um agente de swarm abrem a primeira
/// mensagem da conversa (nas seguintes a conversa retomada já as tem).
pub fn prompt_text(req: &RunRequest) -> String {
    let Some(sw) = &req.swarm else {
        return req.prompt.clone();
    };
    let mut out = String::new();
    if (req.resume.is_none() || sw.include_system_prompt) && !sw.system_prompt.is_empty() {
        out.push_str(&sw.system_prompt);
        out.push_str("\n\n---\n\n");
    }
    // No motor nativo Slim, `ReadOnly`/`Plan` usam os modos reais do runtime com `slim_swarm`
    // na allowlist (`mcp_readonly_allowlist`); os CLIs legados continuam recebendo a regra no texto.
    let rule = if req.kind == AgentKind::Slim {
        None
    } else {
        match req.autonomy {
            Autonomy::ReadOnly => Some(SWARM_READ_ONLY),
            Autonomy::Plan => Some(SWARM_PLAN),
            Autonomy::Edit | Autonomy::Full | Autonomy::Code => None,
        }
    };
    if let Some(rule) = rule {
        out.push_str(rule);
        out.push_str("\n\n");
    }
    out.push_str(&req.prompt);
    out
}

/// O modo do Slim para a mensagem: só leitura, plano, código (acesso total por programas) ou
/// automático (edita e roda comandos). No swarm, `ReadOnly`, `Plan` e `Code` rodam nativamente
/// com `slim_swarm` liberado na allowlist.
pub(super) fn mode_of(req: &RunRequest) -> OperatingMode {
    engine_mode(req.autonomy, req.swarm.is_some())
}

/// O modo do Slim para uma conversa com esta autonomia (`swarm`: é agente de um swarm).
pub fn engine_mode(autonomy: Autonomy, _swarm: bool) -> OperatingMode {
    match autonomy {
        Autonomy::ReadOnly => OperatingMode::ReadOnly,
        Autonomy::Plan => OperatingMode::Plan,
        Autonomy::Code => OperatingMode::Code,
        Autonomy::Edit | Autonomy::Full => OperatingMode::Auto,
    }
}

pub(super) fn swarm_dir_member(sw: &SwarmRun) -> Option<(PathBuf, &str)> {
    if let Some(pos) = sw.args.iter().position(|a| a == "--swarm-mcp")
        && let (Some(dir), Some(member)) = (sw.args.get(pos + 1), sw.args.get(pos + 2))
    {
        return Some((PathBuf::from(dir), member.as_str()));
    }
    if sw.args.len() >= 2 {
        let dir = &sw.args[sw.args.len() - 2];
        let member = &sw.args[sw.args.len() - 1];
        if !dir.starts_with('-') && !member.is_empty() && !member.starts_with('-') {
            return Some((PathBuf::from(dir), member.as_str()));
        }
    }
    None
}

/// O que a mensagem leva além do texto: as imagens (`@caminho` de png, jpg, jpeg, gif ou webp
/// que existe, absoluto ou relativo à pasta) saem do texto, que fica com "[imagem: nome]" no
/// lugar, e vão como imagem; os outros `@` ficam (o Slim anexa o conteúdo dos arquivos do
/// projeto). `notes`: anexos que o Slim não vai anexar, para a pessoa saber.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Attachments {
    pub(super) images: Vec<PathBuf>,
    pub(super) text: String,
    pub(super) notes: Vec<String>,
}

pub(super) fn is_image_path(p: &str) -> bool {
    Path::new(p)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub(super) fn resolve_in(cwd: &Path, p: &str) -> PathBuf {
    let p = Path::new(p);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

/// Espaços depois de um `@` em que ainda se procura o fim de um caminho (nomes com espaço).
pub(super) const MAX_PATH_SPACES: usize = 8;

/// Pontuação que fica fora do caminho no fim de um `@` (a mesma regra do Slim: "@a.png," é "a.png").
pub(super) fn trailing_punctuation(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\''
    )
}

pub(super) fn split_attachments(cwd: &Path, prompt: &str) -> Attachments {
    if !prompt.contains('@') {
        return Attachments {
            text: prompt.to_owned(),
            ..Attachments::default()
        };
    }
    let mut out = Attachments::default();
    let root = cwd.canonicalize().ok();
    let mut kept = 0;
    let mut text = String::with_capacity(prompt.len());
    let mut prev: Option<char> = None;
    for (i, c) in prompt.char_indices() {
        // Onde o Slim reconhece um `@`: no começo, depois de espaço ou de um sinal que abre.
        let starts = c == '@'
            && prev.is_none_or(|b| {
                b.is_whitespace() || matches!(b, '(' | '[' | '{' | '<' | '"' | '\'' | '`')
            })
            && i >= kept;
        prev = Some(c);
        if !starts {
            continue;
        }
        let rest = &prompt[i + 1..];
        // Fins possíveis do caminho: cada espaço (o nome pode ter espaços) e o fim do texto,
        // cada um também sem a pontuação final.
        let ends: Vec<usize> = rest
            .char_indices()
            .filter(|(_, c)| c.is_whitespace())
            .map(|(j, _)| j)
            .take(MAX_PATH_SPACES)
            .chain(std::iter::once(rest.len()))
            .collect();
        let found = ends.iter().filter(|&&e| e > 0).find_map(|&e| {
            let mut cand = &rest[..e];
            loop {
                if resolve_in(cwd, cand).is_file() {
                    return Some(cand.len());
                }
                match cand.strip_suffix(trailing_punctuation) {
                    Some(shorter) if !shorter.is_empty() => cand = shorter,
                    _ => return None,
                }
            }
        });
        let Some(end) = found else { continue };
        let token = &rest[..end];
        let path = resolve_in(cwd, token);
        if is_image_path(token) {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| token.to_string());
            text.push_str(&prompt[kept..i]);
            text.push_str(&format!("[imagem: {name}]"));
            kept = i + 1 + end;
            out.images.push(path);
            continue;
        }
        // O Slim só anexa o conteúdo de um arquivo do projeto, pelo caminho relativo e sem espaço.
        let inside = !Path::new(token).is_absolute()
            && root
                .as_ref()
                .zip(path.canonicalize().ok())
                .is_some_and(|(r, p)| p.starts_with(r));
        if !inside {
            out.notes.push(format!("{token} está fora da pasta do projeto (ou é um caminho absoluto): o Slim só anexa arquivos do projeto, então o modelo recebe só o caminho."));
        } else if token.contains(char::is_whitespace) {
            out.notes.push(format!("{token} tem espaço no nome: o Slim não anexa esse arquivo, então o modelo recebe só o caminho."));
        }
    }
    text.push_str(&prompt[kept..]);
    out.text = text.trim().to_string();
    out
}

/// A mensagem leva algo que o Slim só anexa no começo de uma resposta: uma imagem (`@` de imagem
/// que existe) ou um `@arquivo` do projeto. Mandada no meio de uma execução, o modelo receberia
/// só o caminho. Lê o disco.
pub fn carries_attachments(cwd: &Path, text: &str) -> bool {
    const CACHE_TTL: Duration = Duration::from_secs(2);
    const MAX_TEXT_BYTES: usize = 16 * 1024;
    if !text.contains('@') {
        return false;
    }
    if text.len() <= MAX_TEXT_BYTES {
        type AttachmentMemo = HashMap<(PathBuf, String), (Instant, bool)>;
        static CACHE: LazyLock<Mutex<AttachmentMemo>> =
            LazyLock::new(|| Mutex::new(HashMap::new()));
        let key = (cwd.to_path_buf(), text.to_owned());
        let now = Instant::now();
        if let Some(&(checked_at, value)) = lock(&CACHE).get(&key)
            && now.saturating_duration_since(checked_at) < CACHE_TTL
        {
            return value;
        }
        let value = !split_attachments(cwd, text).images.is_empty()
            || !slim_core::mention_specs_in_prompt(cwd, text).is_empty();
        let mut cache = lock(&CACHE);
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(key, (Instant::now(), value));
        return value;
    }
    !split_attachments(cwd, text).images.is_empty()
        || !slim_core::mention_specs_in_prompt(cwd, text).is_empty()
}

/// Resumo estruturado recuperado de um checkpoint `SpeculativeCompaction` ou
/// `DurableRecord::Compaction` persistido no JSONL da sessão Slim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHandoffSummary {
    pub summary: String,
    pub read_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub is_speculative: bool,
    pub entries_after: usize,
}

/// Lê o JSONL da sessão Slim e retorna o checkpoint de compactação mais recente
/// (preferindo o `SpeculativeCompaction` em `compaction.speculative.v1/latest`
/// quando mais novo que qualquer compactação aplicada).
pub fn session_handoff_summary(cwd: &Path, session_id: &str) -> Option<SessionHandoffSummary> {
    if session_id.trim().is_empty() {
        return None;
    }
    let path = session_path(cwd, session_id)?;
    let preflight = slim_core::session::preflight_session(&path).ok()?;
    let mut entries_after = 0usize;
    for record in preflight.records.iter().rev() {
        match record {
            slim_core::session::DurableRecord::Entry { .. } => {
                entries_after += 1;
            }
            slim_core::session::DurableRecord::Fact { fact, .. }
                if fact.namespace == "compaction.speculative.v1" && fact.key == "latest" =>
            {
                if let Ok(spec) = serde_json::from_value::<slim_core::context::SpeculativeCompaction>(
                    fact.value.clone(),
                ) && !spec.summary.trim().is_empty()
                {
                    return Some(SessionHandoffSummary {
                        summary: spec.summary,
                        read_files: spec.read_files,
                        modified_files: spec.modified_files,
                        is_speculative: true,
                        entries_after,
                    });
                }
            }
            slim_core::session::DurableRecord::Compaction { checkpoint, .. }
                if !checkpoint.summary.trim().is_empty() =>
            {
                return Some(SessionHandoffSummary {
                    summary: checkpoint.summary.clone(),
                    read_files: checkpoint.read_files.clone(),
                    modified_files: checkpoint.modified_files.clone(),
                    is_speculative: false,
                    entries_after,
                });
            }
            _ => {}
        }
    }
    None
}

/// Confere as imagens da mensagem antes de mandar (o Slim só avisaria e mandaria sem elas).
pub(super) fn check_images(cwd: &Path, prompt: &str) -> Result<(), String> {
    let images = split_attachments(cwd, prompt).images;
    if images.len() > MAX_IMAGES {
        return Err(format!(
            "Cada mensagem leva no máximo {MAX_IMAGES} imagens (esta tem {})",
            images.len()
        ));
    }
    let mib = slim_cli::MAX_IMAGE_BYTES / (1024 * 1024);
    for p in &images {
        let shown = p.display();
        let meta = std::fs::symlink_metadata(p)
            .map_err(|e| format!("Não consegui ler a imagem {shown}: {e}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!(
                "A imagem {shown} precisa ser um arquivo comum (não um atalho)"
            ));
        }
        if meta.len() == 0 {
            return Err(format!("A imagem {shown} está vazia"));
        }
        if meta.len() > slim_cli::MAX_IMAGE_BYTES {
            return Err(format!(
                "A imagem {shown} passa de {mib} MiB, o limite do Slim"
            ));
        }
    }
    Ok(())
}

/// Impressão dos `slim.toml` (o pessoal e o do projeto) quando o motor abriu: o Slim lê a
/// configuração, o MCP e o LSP uma vez, ao abrir (como o terminal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ConfigStamp(pub(super) [Option<(SystemTime, u64)>; 2]);

pub(super) fn config_stamp(cwd: &Path) -> ConfigStamp {
    config_stamp_for(slim_cli::global_config_path(), cwd)
}

pub(super) fn config_stamp_for(global_path: Option<PathBuf>, cwd: &Path) -> ConfigStamp {
    type GlobalStampCacheEntry = (PathBuf, SystemTime, u64, Option<u64>);
    static GLOBAL_STAMP_CACHE: std::sync::LazyLock<Mutex<Option<GlobalStampCacheEntry>>> =
        std::sync::LazyLock::new(|| Mutex::new(None));

    let global = global_path.and_then(|path| {
        let meta = std::fs::metadata(&path).ok()?;
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let len = meta.len();
        {
            let cache = GLOBAL_STAMP_CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_path, cached_mtime, cached_len, cached_hash)) = cache.as_ref()
                && *cached_path == path
                && *cached_mtime == mtime
                && *cached_len == len
            {
                return cached_hash.map(|h| (SystemTime::UNIX_EPOCH, h));
            }
        }
        if let Some(maybe_hash) = slim_cli::global_config_fingerprint_without_subagents(&path) {
            let mut cache = GLOBAL_STAMP_CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *cache = Some((path, mtime, len, maybe_hash));
            return maybe_hash.map(|h| (SystemTime::UNIX_EPOCH, h));
        }
        Some((mtime, len))
    });
    let project = std::fs::metadata(slim_cli::project_config_path(cwd))
        .ok()
        .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
    ConfigStamp([global, project])
}

pub(super) fn mcp_trust_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SLIM_MCP_TRUST_FILE").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join(format!("slim-test-mcp-trust-{}.json", std::process::id())))
    }
    #[cfg(not(test))]
    {
        slim_cli::global_config_path()
            .and_then(|config| config.parent().map(|dir| dir.join("mcp-trust.json")))
    }
}

pub(super) fn hub_config_stamp_u64(config: ConfigStamp) -> u64 {
    let trust_meta = mcp_trust_path()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
    crate::util::hash_of(&(config.0, trust_meta))
}

/// O servidor do quadro no formato do `--mcp-config` do Slim. Os valores são TOML: uma string
/// JSON é uma string TOML válida (aspas, barras e controles escapados do mesmo jeito).
#[cfg(test)]
pub(super) fn mcp_toml(sw: &SwarmRun) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let args = sw.args.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ");
    // `direct`: as ferramentas aparecem com nome próprio (`mcp__<servidor>__board_post`), sem
    // passar pela ferramenta genérica `mcp`.
    format!(
        "[mcp.servers.{}]\ncommand = {}\nargs = [{args}]\nexposure = \"direct\"\ndescription = \"The shared board of this Slim Desktop swarm\"\n",
        q(&sw.server),
        q(&sw.command)
    )
}

/// Arquivo do `--mcp-config` usado apenas em testes legados; motores ao vivo rodam MCP in-process.
#[cfg(test)]
pub(super) struct McpFile(pub(super) PathBuf);

#[cfg(test)]
impl McpFile {
    pub(super) fn write(sw: &SwarmRun) -> std::io::Result<McpFile> {
        use std::io::Write;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut tries = 0;
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "slim-desktop-swarm-{}-{n}.toml",
                std::process::id()
            ));
            // `create_new`: nunca escreve por cima de um arquivo (ou link) que já estava lá.
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut f) => {
                    let file = McpFile(path);
                    f.write_all(mcp_toml(sw).as_bytes())?;
                    return Ok(file);
                }
                // Sobra de outro processo com o mesmo número: tenta o próximo nome.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 64 => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
impl Drop for McpFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Opções do Slim para abrir um motor. O valor de `--prompt` nunca é lido como opção; ele só
/// existe porque o Slim exige um ao retomar: a mensagem em si vai pelo `PreparePrompt` (ver
/// `Host::send_prompt`). `mcp_config`: o arquivo com o servidor do quadro (agentes de swarm).
pub fn build_args(req: &RunRequest, mcp_config: Option<&Path>) -> Result<Vec<String>, String> {
    let mut a = Vec::new();
    let text = prompt_text(req);
    if req.resume.is_some() || !text.is_empty() {
        a.push("--prompt".to_string());
        a.push(text);
    }
    match mode_of(req) {
        OperatingMode::ReadOnly => a.push("--read-only".into()),
        OperatingMode::Plan => a.push("--plan".into()),
        OperatingMode::Code => a.push("--code".into()),
        OperatingMode::Auto => {}
    }
    let model = req.model.trim();
    if !model.is_empty() {
        a.push("--model".into());
        a.push(model.into());
    }
    let effort = AgentKind::Slim.effort_for(&req.effort);
    if !effort.is_empty() {
        a.push("--effort".into());
        a.push(effort.into());
    }
    // O resumo do raciocínio é uma preferência à parte do esforço: desligado, o modelo pensa
    // igual, mas o texto não volta e a resposta começa mais cedo.
    a.push("--thinking-display".into());
    a.push(
        if req.show_thinking {
            "summarized"
        } else {
            "omitted"
        }
        .into(),
    );
    if req.anthropic_fast && req.provider.trim() == "anthropic" {
        a.push("--anthropic-fast".into());
    }
    // O provedor da conversa, e não o que estiver ativo no Slim quando o motor abrir (outra
    // conversa pode ter trocado nesse meio-tempo).
    let provider = req.provider.trim();
    if !provider.is_empty() {
        a.push("--provider".into());
        a.push(provider.into());
    }
    if let Some(id) = &req.resume {
        let path = session_path(&req.cwd, id)
            .ok_or_else(|| format!("id de sessão do Slim inválido: {id}"))?;
        a.push("--resume".into());
        a.push(path.to_string_lossy().into_owned());
    }
    // Somado aos servidores que a pessoa já tem, só neste motor.
    if let Some(path) = mcp_config {
        a.push("--mcp-config".into());
        a.push(path.to_string_lossy().into_owned());
    }
    Ok(a)
}

pub(super) fn slash_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !slim_tui::reducer::is_native_slash_command(name)
}

/// Skills que o Slim acha para o projeto (as dele, as do `.claude`, `.agents`, `.codex` e as da
/// pasta pessoal) e roda com "/nome tarefa": (nome, primeira linha da descrição). Lê o disco.
pub fn workspace_skills(root: &Path) -> Vec<(String, String)> {
    if !root.is_dir() {
        return Vec::new();
    }
    let Ok(found) = slim_core::skills::discover_workspace(root) else {
        return Vec::new();
    };
    found
        .active_entries()
        .iter()
        .filter(|e| slash_skill_name(&e.name))
        .map(|e| {
            let about = e.metadata.description.lines().next().unwrap_or("").trim();
            (e.name.clone(), about.chars().take(160).collect())
        })
        .collect()
}
