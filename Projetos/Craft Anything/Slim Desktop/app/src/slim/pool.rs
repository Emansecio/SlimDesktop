use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct EngineKey {
    pub(super) model: String,
    pub(super) effort: String,
    pub(super) provider: String,
    pub(super) board: Option<(String, String, Vec<String>)>,
    pub(super) thinking: bool,
    pub(super) anthropic_fast: bool,
}

impl EngineKey {
    pub(super) fn of(req: &RunRequest) -> Self {
        EngineKey {
            model: req.model.trim().to_string(),
            effort: AgentKind::Slim.effort_for(&req.effort).to_string(),
            provider: req.provider.clone(),
            board: req
                .swarm
                .as_ref()
                .map(|sw| (sw.server.clone(), sw.command.clone(), sw.args.clone())),
            thinking: req.show_thinking,
            anthropic_fast: req.anthropic_fast,
        }
    }
}

/// Um motor do Slim. Os campos caem nesta ordem: primeiro as filas de eventos (o worker que
/// estiver mandando evento numa fila cheia não trava, porque a fila deixa de existir), depois o
/// runtime (pede o fim e espera a thread dele) e por último o arquivo do quadro.
pub(super) struct Engine {
    pub(super) channels: UiChannels,
    #[cfg(not(test))]
    pub(super) _runtime: slim_cli::TuiRuntimeHandle,
    #[cfg(test)]
    pub(super) _runtime: Option<slim_cli::TuiRuntimeHandle>,
}

/// O que se manda para o motor de uma conversa. `base`: o pedido com o modelo, o provedor e a
/// pasta da conversa, para abrir um motor quando ela não tem um.
pub(super) enum HostMsg {
    /// Mais uma mensagem da pessoa.
    Prompt {
        req: RunRequest,
        sub: Sub,
    },
    /// `/compact`.
    Compact {
        base: RunRequest,
        instructions: String,
        sub: Sub,
    },
    /// `!comando` da pessoa: roda no shell do projeto e a saída vai com a mensagem seguinte.
    Shell {
        base: RunRequest,
        command: String,
        sub: Sub,
    },
    /// Um comando que o Slim atende em qualquer fase (`/mcp`, `!&`, os jobs), sem execução. A
    /// resposta chega como `Notice`. `base`: para abrir um motor que retoma a sessão quando a
    /// conversa não tem um (sem ele, só o motor vivo atende). `mode`: o modo que o comando pede
    /// (o Slim só controla jobs e roda `!&` no automático); o motor parado troca antes.
    Command {
        base: Option<RunRequest>,
        command: UiCommand,
        mode: Option<OperatingMode>,
    },
    /// O modo da conversa mudou: o motor parado troca já (um job que acordar o agente roda nele).
    Mode(OperatingMode),
    /// Só aquece o motor retomando a sessão sem rodar nenhuma mensagem.
    Prewarm,
    /// Reaproveita um motor reserva (standby) já aquecido trocando modelo/opções ao vivo.
    PrewarmSwitch(Box<EngineKey>),
    Shutdown,
}

impl HostMsg {
    pub(super) fn base(&self) -> Option<&RunRequest> {
        match self {
            HostMsg::Prompt { req, .. } => Some(req),
            HostMsg::Compact { base, .. } | HostMsg::Shell { base, .. } => Some(base),
            HostMsg::Command { base, .. } => base.as_ref(),
            HostMsg::Mode(_) | HostMsg::Prewarm | HostMsg::PrewarmSwitch(_) | HostMsg::Shutdown => {
                None
            }
        }
    }

    pub(super) fn sub(&self) -> Option<&Sub> {
        match self {
            HostMsg::Prompt { sub, .. }
            | HostMsg::Compact { sub, .. }
            | HostMsg::Shell { sub, .. } => Some(sub),
            HostMsg::Command { .. }
            | HostMsg::Mode(_)
            | HostMsg::Prewarm
            | HostMsg::PrewarmSwitch(_)
            | HostMsg::Shutdown => None,
        }
    }

    /// Não deu para entregar: quem mandou recebe o motivo e o fim. Um comando sem execução recebe
    /// o motivo como aviso na conversa.
    pub(super) fn refuse(self, why: &str) {
        match self {
            HostMsg::Prompt { sub, .. }
            | HostMsg::Compact { sub, .. }
            | HostMsg::Shell { sub, .. } => {
                sub.say(AgentEvent::Error(why.into()));
                sub.finish(Some(0));
            }
            HostMsg::Command {
                base: Some(base), ..
            } => {
                if let Some(id) = base.resume {
                    push_notice(
                        base.cwd,
                        id,
                        Notice::Text {
                            text: why.into(),
                            is_error: true,
                        },
                    );
                    crate::agent::wake();
                }
            }
            HostMsg::Command { base: None, .. }
            | HostMsg::Mode(_)
            | HostMsg::Prewarm
            | HostMsg::PrewarmSwitch(_)
            | HostMsg::Shutdown => {}
        }
    }
}

/// Um motor vivo, como os outros o veem.
#[derive(Default)]
pub(super) struct HostEntry {
    /// `None`: o motor está fechando e não aceita mais nada.
    pub(super) tx: Option<Sender<HostMsg>>,
    /// Sinal do motor para acordar o host imediatamente ao enviar `HostMsg`.
    pub(super) wake: Option<WakeSignal>,
    /// Os comandos que o Slim atende em qualquer fase (jobs, MCP), direto para o motor.
    pub(super) commands: Option<Sender<UiCommand>>,
    pub(super) key: EngineKey,
    pub(super) cwd: PathBuf,
    /// `cwd` canonicalizado fora do lock do `POOL` para evitar `fs::canonicalize` sob lock.
    pub(super) canonical_cwd: PathBuf,
    /// Sessão do Slim, quando ele já disse qual é.
    pub(super) session: Option<String>,
    /// Chave provisória da conversa local antes de receber o primeiro `SessionId`.
    pub(super) pending_key: Option<String>,
    /// Motor reserva (sem sessão) já reivindicado por um primeiro `Prompt` enquanto aguarda `SessionId`.
    pub(super) standby_claimed: bool,
    /// Parado desde quando (`None`: trabalhando).
    pub(super) idle_since: Option<Instant>,
    /// Último contato com o provedor (fim de turno ou ping de keep-alive).
    pub(super) last_provider_activity: Option<Instant>,
    /// Último `UiCommand::CacheKeepAlive` enviado a este motor.
    pub(super) last_keep_alive: Option<Instant>,
    /// Espelho escalar do tamanho do prefixo em KV-cache para pontuar evicção no `POOL`
    /// sem travar `LIVE_CONTEXT` dentro de `POOL`.
    pub(super) cached_prefix_tokens: u64,
    /// Sessão promovida para proteção após `provider_eviction_or_ttl_expired`.
    pub(super) keep_alive_promoted: bool,
    /// Comandos em segundo plano rodando.
    pub(super) jobs: usize,
    /// Os mesmos, com o que cada um roda, e quando a lista chegou.
    pub(super) job_list: Vec<ShellJobInfo>,
    pub(super) job_seen: Option<Instant>,
    /// Os que já terminaram, do mais recente ao mais antigo (até `JOB_HISTORY`): a saída deles
    /// ainda pode ser vista enquanto o motor vive.
    pub(super) job_done: Vec<ShellJobInfo>,
    /// Quando um job terminou por último: o despertar do agente ainda pode vir (ver `WAKE_GRACE`).
    pub(super) job_ended: Option<Instant>,
    /// Subagentes na fila, rodando ou pausados: morrem com o motor.
    pub(super) subagents: usize,
    /// A saída de um `!comando` espera a próxima mensagem dentro do motor (some se ele fechar).
    pub(super) shell_notes: bool,
    /// O login mudou: fecha assim que ficar parado sem job.
    pub(super) stale: bool,
    /// O Slim abriu sem login para o provedor do motor: a próxima mensagem abre outro.
    pub(super) no_login: bool,
    /// O login do provedor do motor mudou enquanto ele trabalhava ou tinha job rodando.
    pub(super) relogin: bool,
    /// O relogin afetou um provedor com chave de API (inclusive para motores abertos sem provedor).
    pub(super) relogin_api_key: bool,
    /// A configuração quando o motor abriu, e a última que só recarregou o MCP (com job rodando).
    pub(super) config: ConfigStamp,
    pub(super) refreshed: Option<ConfigStamp>,
    pub(super) done: Arc<DoneSignal>,
}

impl HostEntry {
    pub(super) fn matches(&self, cwd: &Path, session_id: &str) -> bool {
        self.cwd == cwd && self.session.as_deref() == Some(session_id)
    }

    pub(super) fn is_live_for(&self, cwd: &Path, session_id: &str) -> bool {
        self.tx.is_some() && self.matches(cwd, session_id)
    }

    pub(super) fn notify(&self) {
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }

    pub(super) fn matches_canonical(&self, target: &Path) -> bool {
        if !self.canonical_cwd.as_os_str().is_empty() {
            self.canonical_cwd == target
        } else {
            canonical_path(&self.cwd) == target
        }
    }
}

/// O motor pode fechar sem perder nada: nenhum job ou subagente vivo, nenhum job que acabou de
/// terminar (o despertar dele pode estar a caminho) e nenhuma saída de `!` esperando a próxima
/// mensagem.
pub(super) fn closable(e: &HostEntry) -> bool {
    e.jobs == 0
        && e.subagents == 0
        && !e.shell_notes
        && e.job_ended.is_none_or(|t| t.elapsed() > WAKE_GRACE)
}

/// O motor vivo da conversa atende a mensagem com `key` (modelo, esforço, provedor e quadro) e a
/// configuração `config`: mesma chave, ainda com login que vale (nem aberto sem login, nem com a
/// chave de API que trocaram; no terminal o /login troca a chave no motor vivo) e o `slim.toml`
/// igual ou jobs, subagentes e saída de `!` que são dele (fica por eles e só recarrega o MCP).
pub(super) fn serves_prompt(e: &HostEntry, key: &EngineKey, config: ConfigStamp) -> bool {
    e.key == *key
        && !e.no_login
        && !keeps_old_key(e)
        && ((e.config == config && !e.stale) || e.jobs > 0 || e.subagents > 0 || e.shell_notes)
}

/// O login do provedor do motor mudou e ele manda a chave de API que leu ao abrir (o login OAuth
/// ele relê do arquivo a cada mensagem): só um motor novo usa a chave nova.
pub(super) fn keeps_old_key(e: &HostEntry) -> bool {
    e.relogin
        && (e.relogin_api_key
            || crate::accounts::by_key(&e.key.provider).is_some_and(|p| {
                crate::accounts::meta(p).oauth.is_none() || p == slim_tui::api::LoginProvider::Xai
            }))
}

/// O motor parado desde `since` fecha agora: por ociosidade (contada também desde o fim do último
/// job) ou porque o login mudou.
fn entry_idle_life(e: &HostEntry) -> Duration {
    if e.cached_prefix_tokens >= 10_000 || e.keep_alive_promoted || e.key.board.is_some() {
        IDLE_LIFE
    } else {
        IDLE_LIFE_LIGHT
    }
}

pub(super) fn idle_expired(e: &HostEntry, since: Instant) -> bool {
    let from = e.job_ended.map_or(since, |t| t.max(since));
    e.tx.is_some() && closable(e) && (e.stale || from.elapsed() > entry_idle_life(e))
}

/// Quanto o motor parado desde `since` pode dormir sem perder a hora de `idle_expired`: até o
/// próximo prazo dele (o fim do `WAKE_GRACE` ou do `IDLE_LIFE`), nunca além de `IDLE_WAIT_MAX`.
pub(super) fn idle_wait(e: &HostEntry, since: Instant, now: Instant) -> Duration {
    // Os prazos comparam com `>`: acorda um pouco depois da hora, não em cima dela.
    const AFTER: Duration = Duration::from_millis(5);
    let grace = e.job_ended.map(|t| t + WAKE_GRACE);
    let life = e.job_ended.map_or(since, |t| t.max(since)) + entry_idle_life(e);
    // Sem o login mudado, o `IDLE_LIFE` conta do fim do último job: vence sempre depois do `WAKE_GRACE`.
    let next = match (e.stale, grace) {
        (true, Some(g)) => g,
        (true, None) => return IDLE_WAIT_MAX,
        (false, _) => life,
    };
    match next.saturating_duration_since(now) {
        // O prazo já passou e o motor fica por outro motivo (job rodando, saída de `!` esperando).
        d if d.is_zero() => IDLE_WAIT_MAX,
        d => (d + AFTER).min(IDLE_WAIT_MAX),
    }
}

/// A lista nova dos jobs do motor (a do Slim traz também os que terminaram, na ordem em que
/// começaram); quando um deixa de rodar, marca a hora (ver `WAKE_GRACE`).
pub(super) fn note_jobs(e: &mut HostEntry, jobs: &[ShellJobInfo]) {
    let (list, done): (Vec<ShellJobInfo>, Vec<ShellJobInfo>) =
        jobs.iter().cloned().partition(running_job);
    if list.len() < e.jobs {
        e.job_ended = Some(Instant::now());
    }
    e.jobs = list.len();
    e.job_list = list;
    e.job_done = done.into_iter().rev().take(JOB_HISTORY).collect();
    e.job_seen = Some(Instant::now());
}

/// Os motores abertos, pelo número de cada um.
pub(super) static POOL: Mutex<BTreeMap<u64, HostEntry>> = Mutex::new(BTreeMap::new());
/// Execuções que um motor começou sozinho, esperando o app: (pasta, sessão do Slim, execução).
/// Limite de segurança para `NOTICES` caso eventos cheguem sem UI drenando (evita crescimento sem teto).
pub(super) const MAX_QUEUED_NOTICES: usize = 256;

pub(super) fn push_notice(cwd: PathBuf, session: String, notice: Notice) {
    let mut q = lock(&NOTICES);
    if q.len() >= MAX_QUEUED_NOTICES {
        let drop_n = q.len() + 1 - MAX_QUEUED_NOTICES;
        q.drain(..drop_n);
    }
    q.push((cwd, session, notice));
}

pub(super) static ADOPTED: Mutex<Vec<(PathBuf, String, RunHandle)>> = Mutex::new(Vec::new());
/// O que os motores têm a dizer fora de uma resposta: (pasta, sessão do Slim, aviso).
pub(super) static NOTICES: Mutex<Vec<(PathBuf, String, Notice)>> = Mutex::new(Vec::new());

/// Aviso de um motor para a conversa dele, fora de uma resposta (ver `take_notices`).
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// Aviso do Slim (o MCP que não conectou, a resposta a um `/mcp`); `is_error`: algo que ele
    /// tentou sozinho falhou.
    Text { text: String, is_error: bool },
    /// A saída de um comando em segundo plano, pedida pela pessoa.
    JobOutput {
        id: String,
        command: String,
        text: String,
    },
    /// Entrar num servidor MCP pela página de login; `opened`: o Slim já abriu o navegador.
    McpLogin {
        name: String,
        url: String,
        opened: bool,
    },
}

/// Um comando em segundo plano rodando no motor de uma conversa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobView {
    pub id: String,
    pub command: String,
    pub state: String,
    pub elapsed_s: u64,
    /// Começado pela pessoa (`!&`), não pelo agente.
    pub user: bool,
    /// Como terminou ("concluído", "falhou · exit 2"); `None`: ainda roda.
    pub outcome: Option<String>,
}

pub(super) fn running_job(j: &ShellJobInfo) -> bool {
    matches!(j.state.as_str(), "running" | "interrupting" | "cancelling")
}

/// Como um job terminou, nas palavras do `/jobs` do terminal.
pub(super) fn job_outcome(j: &ShellJobInfo) -> String {
    let state = match j.state.as_str() {
        "completed" => "concluído",
        "failed" => "falhou",
        "cancelled" => "cancelado",
        "interrupted" => "interrompido",
        "lost" => "perdido",
        other => other,
    };
    match j.exit_code {
        Some(code) if code != 0 => format!("{state} · exit {code}"),
        _ => state.to_string(),
    }
}
pub(super) static NEXT_HOST: AtomicU64 = AtomicU64::new(1);
/// Motores criados desde que o app abriu (os testes conferem o reaproveitamento por ele).
#[cfg(test)]
pub(super) static ENGINES_STARTED: AtomicU64 = AtomicU64::new(0);
/// Contagem total de jobs ativos/recentes no pool: permite zero-lock no fast path de cada quadro.
pub(super) static JOBS_PRESENT: AtomicUsize = AtomicUsize::new(0);
/// Evita abrir múltiplos prewarms concorrentes para a mesma `(pasta, sessão)`.
pub(super) static PREWARMING: LazyLock<Mutex<HashSet<(PathBuf, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
/// Último estado ao vivo dos servidores MCP por pasta de projeto (atualizado em tempo real pelos motores).
pub(super) static LIVE_MCP: LazyLock<Mutex<HashMap<PathBuf, Vec<McpServerView>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Revisão monotônica das atualizações ao vivo de MCP (para a aba Configurações → MCP notar na hora).
pub(super) static LIVE_MCP_REV: AtomicU64 = AtomicU64::new(0);
pub(super) type LiveSubagentsMap = HashMap<(PathBuf, String), (Instant, Arc<[SubagentInfo]>)>;
/// Estado em tempo real dos subagentes avulsos por `(pasta, id_da_sessao)`.
pub(super) static LIVE_SUBAGENTS: LazyLock<Mutex<LiveSubagentsMap>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Contagem total de subagentes presentes (fast path zero-lock quando nenhum subagente existe).
pub(super) static SUBAGENTS_PRESENT: AtomicUsize = AtomicUsize::new(0);
/// Padrão de provedor/modelo para subagentes nativos com geração monotônica (evita corrida no boot).
pub(super) static SUBAGENT_DEFAULT: LazyLock<Mutex<(u64, slim_cli::SubagentDefaultConfig)>> =
    LazyLock::new(|| Mutex::new((0, slim_cli::SubagentDefaultConfig::default())));

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheDriftInfo {
    pub hit_ratio_pct: u8,
    pub cause: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextTelemetry {
    pub provider: String,
    pub model: String,
    pub system_bytes: u64,
    pub tool_schema_bytes: u64,
    pub history_bytes: u64,
    pub tool_result_bytes: u64,
    pub estimated_tokens: u64,
    pub context_window_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub last_uncached_input_tokens: u64,
    pub last_cache_read_tokens: u64,
    pub last_cache_write_tokens: u64,
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    /// Tokens acumulados em subagentes nativos desta sessão (mantidos separados de `prefix_tokens()`
    /// e `last_*` para nunca corromper a janela de contexto, keep-alive ou evicção do pai).
    pub subagent_uncached_input_tokens: u64,
    pub subagent_cache_read_tokens: u64,
    pub subagent_cache_write_tokens: u64,
    pub subagent_output_tokens: u64,
    pub last_compaction: Option<(u64, u64, u64)>,
    pub speculative_ready: bool,
    pub drift: Option<CacheDriftInfo>,
    pub drift_count: u64,
}

impl ContextTelemetry {
    /// Tamanho estimado do prefixo atual em cache (da última requisição, não o acumulado da sessão).
    pub fn prefix_tokens(&self) -> u64 {
        self.last_cache_read_tokens
            .max(self.last_cache_write_tokens)
            .max(self.estimated_tokens)
    }

    /// Tokens efetivos ponderados por economia de KV-cache: `cache_read` pesa 0,1×,
    /// `cache_write` 1,25×, `uncached` 1× e `output` 4× (inclui subagentes nativos).
    pub fn weighted_tokens(&self) -> u64 {
        let parent = self
            .uncached_input_tokens
            .saturating_add(self.cache_write_tokens.saturating_mul(5) / 4)
            .saturating_add(self.cache_read_tokens / 10)
            .saturating_add(self.output_tokens.saturating_mul(4));
        let subs = self
            .subagent_uncached_input_tokens
            .saturating_add(self.subagent_cache_write_tokens.saturating_mul(5) / 4)
            .saturating_add(self.subagent_cache_read_tokens / 10)
            .saturating_add(self.subagent_output_tokens.saturating_mul(4));
        parent.saturating_add(subs)
    }

    pub fn total_subagent_tokens(&self) -> u64 {
        self.subagent_uncached_input_tokens
            .saturating_add(self.subagent_cache_read_tokens)
            .saturating_add(self.subagent_cache_write_tokens)
            .saturating_add(self.subagent_output_tokens)
    }

    pub fn cache_hit_pct(&self) -> Option<u8> {
        let denom = self
            .uncached_input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.cache_read_tokens);
        (denom > 0).then(|| {
            ((u128::from(self.cache_read_tokens) * 100) / u128::from(denom)).min(100) as u8
        })
    }

    pub fn last_cache_hit_pct(&self) -> Option<u8> {
        let denom = self
            .last_uncached_input_tokens
            .saturating_add(self.last_cache_write_tokens)
            .saturating_add(self.last_cache_read_tokens);
        (denom > 0).then(|| {
            ((u128::from(self.last_cache_read_tokens) * 100) / u128::from(denom)).min(100) as u8
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ContextSizes {
    pub(super) system_bytes: u64,
    pub(super) tool_schema_bytes: u64,
    pub(super) history_bytes: u64,
    pub(super) tool_result_bytes: u64,
    pub(super) estimated_tokens: u64,
    pub(super) context_window_tokens: u64,
}

pub(super) enum ContextUpdate {
    Snapshot {
        provider: String,
        model: String,
        sizes: ContextSizes,
    },
    Usage {
        uncached_input_tokens: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
        output_tokens: u64,
    },
    /// Consumo cumulativo somado de múltiplas chamadas internas em um único prompt ACP.
    /// Alimenta totais de faturamento e Prompt cache, sem sobrescrever a ocupação da janela.
    CumulativeUsage {
        uncached_input_tokens: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
        output_tokens: u64,
    },
    SubagentUsage {
        uncached_input_tokens: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
        output_tokens: u64,
    },
    Drift(CacheDriftInfo),
    Compacted(u64, u64, u64),
    SpeculativeReady(bool),
    /// Contexto real reportado pelo provedor (input + output). Atualiza o medidor sem mexer
    /// nos totais usados pelo keep-alive de cache.
    ContextTokens(u64),
    /// Estimativa de contexto (`UsageEstimate` / `UsageEstimateForRun`), mantendo `LIVE_CONTEXT`
    /// sincronizado com `s.context`.
    Estimate {
        used: u64,
        window: u64,
    },
}

pub(super) static LIVE_CONTEXT: LazyLock<Mutex<HashMap<(PathBuf, String), ContextTelemetry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Sessões onde `CacheDriftDetected` (`provider_eviction_or_ttl_expired`) disparou auto-proteção de TTL.
pub(super) static KEEP_ALIVE_PROMOTED: LazyLock<Mutex<HashSet<(PathBuf, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

pub(super) fn apply_context_update(t: &mut ContextTelemetry, upd: ContextUpdate) {
    match upd {
        ContextUpdate::Snapshot {
            provider,
            model,
            sizes,
        } => {
            if !provider.is_empty() {
                t.provider = provider;
            }
            if !model.is_empty() {
                t.model = model;
            }
            t.system_bytes = sizes.system_bytes;
            t.tool_schema_bytes = sizes.tool_schema_bytes;
            t.history_bytes = sizes.history_bytes;
            t.tool_result_bytes = sizes.tool_result_bytes;
            t.estimated_tokens = sizes.estimated_tokens;
            t.context_window_tokens = sizes.context_window_tokens;
        }
        ContextUpdate::Usage {
            uncached_input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            output_tokens,
        } => {
            t.uncached_input_tokens = t
                .uncached_input_tokens
                .saturating_add(uncached_input_tokens);
            t.cache_read_tokens = t.cache_read_tokens.saturating_add(cache_read_tokens);
            t.cache_write_tokens = t.cache_write_tokens.saturating_add(cache_write_tokens);
            t.last_uncached_input_tokens = uncached_input_tokens;
            t.last_cache_read_tokens = cache_read_tokens;
            t.last_cache_write_tokens = cache_write_tokens;
            t.output_tokens = t.output_tokens.saturating_add(output_tokens);
        }
        ContextUpdate::CumulativeUsage {
            uncached_input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            output_tokens,
        } => {
            t.uncached_input_tokens = t
                .uncached_input_tokens
                .saturating_add(uncached_input_tokens);
            t.cache_read_tokens = t.cache_read_tokens.saturating_add(cache_read_tokens);
            t.cache_write_tokens = t.cache_write_tokens.saturating_add(cache_write_tokens);
            t.output_tokens = t.output_tokens.saturating_add(output_tokens);
        }
        ContextUpdate::SubagentUsage {
            uncached_input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            output_tokens,
        } => {
            t.subagent_uncached_input_tokens = t
                .subagent_uncached_input_tokens
                .saturating_add(uncached_input_tokens);
            t.subagent_cache_read_tokens = t
                .subagent_cache_read_tokens
                .saturating_add(cache_read_tokens);
            t.subagent_cache_write_tokens = t
                .subagent_cache_write_tokens
                .saturating_add(cache_write_tokens);
            t.subagent_output_tokens = t.subagent_output_tokens.saturating_add(output_tokens);
        }
        ContextUpdate::Drift(info) => {
            t.drift_count = t.drift_count.saturating_add(1);
            t.drift = Some(info);
        }
        ContextUpdate::Compacted(before, after, duration_ms) => {
            t.last_compaction = Some((before, after, duration_ms));
            t.system_bytes = 0;
            t.tool_schema_bytes = 0;
            t.history_bytes = 0;
            t.tool_result_bytes = 0;
            t.last_uncached_input_tokens = 0;
            t.last_cache_read_tokens = 0;
            t.last_cache_write_tokens = 0;
            t.estimated_tokens = after;
            t.speculative_ready = false;
            t.drift = None;
        }
        ContextUpdate::SpeculativeReady(ready) => {
            t.speculative_ready = ready;
        }
        ContextUpdate::ContextTokens(tokens) => {
            if tokens > 0 {
                t.estimated_tokens = tokens;
            }
        }
        ContextUpdate::Estimate { used, window } => {
            t.estimated_tokens = used;
            if window > 0 {
                t.context_window_tokens = window;
            }
        }
    }
}

pub(super) fn session_key(cwd: &Path, session: &str) -> (PathBuf, String) {
    (canonical_path(cwd), session.to_string())
}

impl ContextUpdate {
    pub(super) fn from_ui_event(ev: &UiEvent) -> Option<Self> {
        match ev {
            UiEvent::ContextTelemetry {
                provider,
                model,
                system_bytes,
                tool_schema_bytes,
                history_bytes,
                tool_result_bytes,
                estimated_tokens,
                context_window_tokens,
            } => Some(Self::Snapshot {
                provider: provider.clone(),
                model: model.clone(),
                sizes: ContextSizes {
                    system_bytes: *system_bytes,
                    tool_schema_bytes: *tool_schema_bytes,
                    history_bytes: *history_bytes,
                    tool_result_bytes: *tool_result_bytes,
                    estimated_tokens: *estimated_tokens,
                    context_window_tokens: *context_window_tokens,
                },
            }),
            UiEvent::UsageBreakdown {
                uncached_input_tokens,
                cache_read_tokens,
                cache_write_tokens,
                output_tokens,
                ..
            } => Some(Self::Usage {
                uncached_input_tokens: *uncached_input_tokens,
                cache_read_tokens: *cache_read_tokens,
                cache_write_tokens: *cache_write_tokens,
                output_tokens: *output_tokens,
            }),
            UiEvent::ContextUsage { used_tokens, .. } if *used_tokens > 0 => {
                Some(Self::ContextTokens(*used_tokens))
            }
            UiEvent::CumulativeUsage {
                uncached_input_tokens,
                cache_read_tokens,
                cache_write_tokens,
                output_tokens,
                ..
            } => Some(Self::CumulativeUsage {
                uncached_input_tokens: *uncached_input_tokens,
                cache_read_tokens: *cache_read_tokens,
                cache_write_tokens: *cache_write_tokens,
                output_tokens: *output_tokens,
            }),
            UiEvent::SubagentUsageDelta {
                uncached_input_tokens,
                cache_read_tokens,
                cache_write_tokens,
                output_tokens,
                ..
            } => Some(Self::SubagentUsage {
                uncached_input_tokens: *uncached_input_tokens,
                cache_read_tokens: *cache_read_tokens,
                cache_write_tokens: *cache_write_tokens,
                output_tokens: *output_tokens,
            }),
            UiEvent::CacheDriftDetected {
                hit_ratio_pct,
                cause,
                ..
            } => Some(Self::Drift(CacheDriftInfo {
                hit_ratio_pct: *hit_ratio_pct,
                cause: cause.clone(),
            })),
            UiEvent::SpeculativeCompactionReady { ready } => Some(Self::SpeculativeReady(*ready)),
            _ => None,
        }
    }
}

pub(super) fn session_lookup<'a, V>(
    map: &'a HashMap<(PathBuf, String), V>,
    cwd: &Path,
    session_id: &str,
) -> Option<&'a V> {
    if map.len() <= 32
        && let Some((_, v)) = map.iter().find(|((p, s), _)| s == session_id && p == cwd)
    {
        return Some(v);
    }
    map.get(&session_key(cwd, session_id))
}

pub(super) fn promote_session_entry_from<V>(
    map: &mut HashMap<(PathBuf, String), V>,
    cwd: &Path,
    old_key: &str,
    session: &str,
) -> bool {
    if session.is_empty() || old_key == session {
        return false;
    }
    if let Some(prev) = map.remove(&session_key(cwd, old_key)) {
        map.entry(session_key(cwd, session)).or_insert(prev);
        return true;
    }
    false
}

static SUBAGENT_USAGE_REV: AtomicU64 = AtomicU64::new(0);

pub fn subagent_usage_revision() -> u64 {
    SUBAGENT_USAGE_REV.load(Ordering::Relaxed)
}

pub(super) fn update_live_context(cwd: &Path, session: Option<&str>, updates: Vec<ContextUpdate>) {
    if updates.is_empty() {
        return;
    }
    let Some(session_str) = session.filter(|s| !s.is_empty()) else {
        return;
    };
    let key = session_key(cwd, session_str);
    let evicted = updates.iter().any(|u| {
        matches!(u, ContextUpdate::Drift(info) if info.cause == "provider_eviction_or_ttl_expired")
    });
    let has_subagent_usage = updates
        .iter()
        .any(|u| matches!(u, ContextUpdate::SubagentUsage { .. }));
    if evicted {
        lock(&KEEP_ALIVE_PROMOTED).insert(key.clone());
    }
    let mut map = lock(&LIVE_CONTEXT);
    let entry = map.entry(key).or_default();
    for upd in updates {
        apply_context_update(entry, upd);
    }
    let prefix_tokens = entry.prefix_tokens();
    drop(map);
    if has_subagent_usage {
        SUBAGENT_USAGE_REV.fetch_add(1, Ordering::Relaxed);
    }
    {
        let mut pool = lock(&POOL);
        for host in pool.values_mut() {
            if host.matches(cwd, session_str) {
                host.cached_prefix_tokens = prefix_tokens;
                if evicted {
                    host.keep_alive_promoted = true;
                }
            }
        }
    }
    crate::agent::wake();
}

pub(super) fn clear_live_context(cwd: &Path, session: Option<&str>) {
    let key = session_key(cwd, session.unwrap_or(""));
    lock(&LIVE_CONTEXT).remove(&key);
    lock(&KEEP_ALIVE_PROMOTED).remove(&key);
}

pub fn context_telemetry_snapshot(cwd: &Path, session_id: &str) -> Option<ContextTelemetry> {
    session_lookup(&lock(&LIVE_CONTEXT), cwd, session_id).cloned()
}

pub fn update_live_context_window(
    cwd: &Path,
    session_id: &str,
    provider: &str,
    model: &str,
    window: u64,
) {
    if session_id.is_empty() || window == 0 {
        return;
    }
    let updated = {
        let mut map = lock(&LIVE_CONTEXT);
        if let Some(entry) = map.get_mut(&session_key(cwd, session_id)) {
            entry.context_window_tokens = window;
            if !provider.is_empty() {
                entry.provider = provider.to_string();
            }
            if !model.is_empty() {
                entry.model = model.to_string();
            }
            entry.speculative_ready = false;
            true
        } else {
            false
        }
    };
    if updated {
        crate::agent::wake();
    }
}

fn sync_subagents_count(map: &LiveSubagentsMap) {
    let total: usize = map.values().map(|(_, list)| list.len()).sum();
    SUBAGENTS_PRESENT.store(total, Ordering::Relaxed);
}

pub(super) fn record_live_subagents(
    cwd: &Path,
    session: Option<&str>,
    pending_key: Option<&str>,
    list: Vec<SubagentInfo>,
) {
    let effective = session.or(pending_key).unwrap_or("");
    let key = session_key(cwd, effective);
    let mut map = lock(&LIVE_SUBAGENTS);
    if let (Some(sess), Some(pend)) = (session.filter(|s| !s.is_empty()), pending_key)
        && sess != pend
    {
        map.remove(&session_key(cwd, pend));
    }
    if list.is_empty() {
        map.remove(&key);
    } else {
        map.insert(key, (Instant::now(), Arc::from(list)));
    }
    sync_subagents_count(&map);
    drop(map);
    crate::agent::wake();
}

pub(super) fn clear_live_subagents(cwd: &Path, session: Option<&str>, pending_key: Option<&str>) {
    if SUBAGENTS_PRESENT.load(Ordering::Relaxed) == 0 {
        return;
    }
    let mut map = lock(&LIVE_SUBAGENTS);
    let mut removed = false;
    if let Some(id) = session.filter(|s| !s.is_empty()) {
        removed |= map.remove(&session_key(cwd, id)).is_some();
    }
    if let Some(pend) = pending_key.filter(|s| !s.is_empty()) {
        removed |= map.remove(&session_key(cwd, pend)).is_some();
    } else if session.is_none() {
        removed |= map.remove(&session_key(cwd, "")).is_some();
    }
    if removed {
        sync_subagents_count(&map);
        drop(map);
        crate::agent::wake();
    }
}

/// Só para a foto de conferência: põe subagentes de exemplo na conversa `session` da pasta `cwd`.
pub fn demo_live_subagents(cwd: &Path, session: &str, list: Vec<SubagentInfo>) {
    record_live_subagents(cwd, Some(session), None, list);
}

/// Para as fotos de demonstração: um motor parado com estes comandos em segundo plano
/// (`(comando, estado, ms, código)`; "running" ainda roda).
pub fn demo_jobs(cwd: &Path, session: &str, list: &[(&str, &str, u64, Option<i32>)]) {
    let owned: Vec<(String, &str, &str, u64, Option<i32>)> = list
        .iter()
        .enumerate()
        .map(|(k, (cmd, state, ms, code))| (format!("demo-{k}"), *cmd, *state, *ms, *code))
        .collect();
    insert_demo_jobs(cwd, session, &owned);
}

fn insert_demo_jobs(cwd: &Path, session: &str, list: &[(String, &str, &str, u64, Option<i32>)]) {
    let info = |(id, cmd, state, ms, code): &(String, &str, &str, u64, Option<i32>)| ShellJobInfo {
        id: id.clone(),
        command: (*cmd).to_string(),
        origin: "agent".into(),
        state: (*state).to_string(),
        elapsed_ms: *ms,
        exit_code: *code,
        output_bytes: 0,
    };
    let (running, done): (Vec<_>, Vec<_>) = list.iter().map(info).partition(running_job);
    let canonical_cwd = canonical_path(cwd);
    let mut pool = lock(&POOL);
    let id = u64::MAX - 4000 - NEXT_HOST.fetch_add(1, Ordering::Relaxed);
    pool.insert(
        id,
        HostEntry {
            tx: Some(channel().0),
            cwd: cwd.to_path_buf(),
            canonical_cwd,
            session: Some(session.to_string()),
            jobs: running.len(),
            job_list: running,
            job_done: done,
            ..HostEntry::default()
        },
    );
    recount_jobs(&pool);
}

/// Tempo decorrido ao vivo de um subagente sem clonar a lista inteira.
pub fn live_elapsed_ms(sub: &SubagentInfo, captured_at: Instant) -> u64 {
    if sub.status == SubagentStatus::Running {
        sub.elapsed_ms
            .saturating_add(captured_at.elapsed().as_millis() as u64)
    } else {
        sub.elapsed_ms
    }
}

fn advance_live_elapsed(sub: &mut SubagentInfo, captured_at: Instant) {
    sub.elapsed_ms = live_elapsed_ms(sub, captured_at);
}

/// Lê os subagentes avulsos da conversa sem copiar a lista (zero-lock quando não há nenhum).
pub fn with_live_subagents<R>(
    cwd: &Path,
    session_id: &str,
    read: impl FnOnce(&[SubagentInfo]) -> R,
) -> Option<R> {
    if SUBAGENTS_PRESENT.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let map = lock(&LIVE_SUBAGENTS);
    let (_, list) = session_lookup(&map, cwd, session_id)?;
    Some(read(list))
}

/// Referência compartilhada (`O(1)`, sem clonar `SubagentInfo`) + instante da captura para
/// calcular `live_elapsed_ms` no quadro sem cópias profundas.
pub fn subagents_arc(cwd: &Path, session_id: &str) -> Option<(Instant, Arc<[SubagentInfo]>)> {
    if SUBAGENTS_PRESENT.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let map = lock(&LIVE_SUBAGENTS);
    let (captured_at, list) = session_lookup(&map, cwd, session_id)?;
    Some((*captured_at, Arc::clone(list)))
}

/// Fotografia em tempo real dos subagentes avulsos da conversa, com `elapsed_ms` correndo
/// ao vivo enquanto o subagente está `Running` (mesmo sem eventos intermediários).
pub fn subagents_snapshot(cwd: &Path, session_id: &str) -> Vec<SubagentInfo> {
    let Some((captured_at, list)) = subagents_arc(cwd, session_id) else {
        return Vec::new();
    };
    let mut out = list.to_vec();
    for sub in &mut out {
        advance_live_elapsed(sub, captured_at);
    }
    out
}

/// Pulso dos subagentes de uma conversa: quantos trabalham, quantos esperam a pessoa e uma marca
/// que muda sempre que algum deles avança.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubagentPulse {
    /// Na fila ou rodando.
    pub live: usize,
    pub paused: usize,
    pub mark: u64,
}

impl SubagentPulse {
    /// Entra na marca tudo o que só muda quando o subagente produz algo: estado, passos, saída,
    /// texto e tokens. `elapsed_ms` fica de fora (anda sozinho, mesmo com o subagente travado).
    pub fn of(list: &[SubagentInfo]) -> Self {
        use std::hash::Hash;
        let mut h = crate::util::Fnv64::new();
        let mut pulse = Self::default();
        for s in list {
            match s.status {
                SubagentStatus::Paused => pulse.paused += 1,
                _ if s.status.is_active() => pulse.live += 1,
                _ => {}
            }
            s.id.hash(&mut h);
            std::mem::discriminant(&s.status).hash(&mut h);
            s.activity.hash(&mut h);
            s.steps.len().hash(&mut h);
            if let Some(last) = s.steps.last() {
                (
                    last.id.as_str(),
                    last.running,
                    last.preview.len(),
                    last.duration_ms,
                )
                    .hash(&mut h);
            }
            (
                s.update_seq,
                s.thinking,
                s.live_thinking.len(),
                s.live_text.len(),
                s.input_tokens,
                s.output_tokens,
                s.pending_steers,
                s.queued_messages,
            )
                .hash(&mut h);
        }
        pulse.mark = h.finish_u64();
        pulse
    }
}

/// Pulso dos subagentes avulsos da conversa (zerado quando não há nenhum).
pub fn subagents_pulse(cwd: &Path, session_id: &str) -> SubagentPulse {
    with_live_subagents(cwd, session_id, SubagentPulse::of).unwrap_or_default()
}

pub(super) fn send_cmd(
    pick: impl FnOnce(&BTreeMap<u64, HostEntry>) -> Option<&HostEntry>,
    command: UiCommand,
) -> bool {
    let target = {
        let pool = lock(&POOL);
        pick(&pool).and_then(|e| Some((e.commands.clone()?, e.wake.clone())))
    };
    let Some((cmd, wake)) = target else {
        return false;
    };
    if cmd.send(command).is_ok() {
        if let Some(w) = wake {
            w.notify();
        }
        true
    } else {
        false
    }
}

pub(super) fn send_subagent_cmd(cwd: &Path, session_id: &str, command: UiCommand) -> bool {
    let canon = canonical_path(cwd);
    send_cmd(
        |pool| {
            pool.values().find(|e| {
                e.tx.is_some()
                    && e.matches_canonical(&canon)
                    && if session_id.is_empty() {
                        e.session.is_none() && (e.standby_claimed || e.subagents > 0)
                    } else {
                        e.session.as_deref() == Some(session_id)
                            || (e.session.is_none() && e.pending_key.as_deref() == Some(session_id))
                    }
            })
        },
        command,
    )
}

pub fn subagent_pause(cwd: &Path, session_id: &str, id: &str) -> bool {
    send_subagent_cmd(
        cwd,
        session_id,
        UiCommand::SubagentPause { id: id.to_string() },
    )
}

pub fn subagent_resume(cwd: &Path, session_id: &str, id: &str) -> bool {
    send_subagent_cmd(
        cwd,
        session_id,
        UiCommand::SubagentResume { id: id.to_string() },
    )
}

pub fn subagent_message(
    cwd: &Path,
    session_id: &str,
    id: &str,
    message: String,
    steer: bool,
) -> bool {
    send_subagent_cmd(
        cwd,
        session_id,
        UiCommand::SubagentMessage {
            id: id.to_string(),
            message,
            steer,
        },
    )
}

pub fn subagent_cancel(cwd: &Path, session_id: &str, id: &str) -> bool {
    send_subagent_cmd(
        cwd,
        session_id,
        UiCommand::SubagentCancel { id: id.to_string() },
    )
}

pub(super) fn record_live_mcp(cwd: &Path, servers: &[McpServerView]) {
    let filtered: Vec<McpServerView> = servers
        .iter()
        .filter(|s| s.name != "slim_swarm")
        .cloned()
        .collect();
    lock(&LIVE_MCP).insert(cwd.to_path_buf(), filtered);
    LIVE_MCP_REV.fetch_add(1, Ordering::Relaxed);
    // Acorda a tela já sem a trava: o `request_repaint` pega a do egui.
    crate::agent::wake();
}

/// Revisão atual dos estados de MCP vindos de motores ao vivo.
pub fn live_mcp_revision() -> u64 {
    LIVE_MCP_REV.load(Ordering::Relaxed)
}

/// Servidores MCP em execução (status e contagem de ferramentas) reportados pelo motor vivo da pasta.
pub fn live_mcp_servers(cwd: &Path) -> Vec<McpServerView> {
    lock(&LIVE_MCP).get(cwd).cloned().unwrap_or_default()
}

/// Se há ao menos um motor vivo aberto para a pasta `cwd`.
pub fn has_live_engine(cwd: &Path) -> bool {
    let pool = lock(&POOL);
    pool.values().any(|e| e.tx.is_some() && e.cwd == cwd)
}

pub(super) static HUB_TRUST_EPOCH: AtomicU64 = AtomicU64::new(1);

pub(super) use crate::util::canonical_path_or_self as canonical_path;

/// Marca todos os motores vivos da pasta `cwd` (ou de todas as pastas, quando
/// `None`) como obsoletos (`stale = true`) e acorda as threads ociosas para
/// que reabram com a nova decisão de confiança / configuração `[lsp]`.
pub(super) fn mark_workspace_engines_stale(cwd: Option<&Path>) {
    let target = cwd.map(canonical_path);
    let wakes: Vec<WakeSignal> = {
        let mut pool = lock(&POOL);
        let mut out = Vec::new();
        for e in pool.values_mut() {
            if e.tx.is_some() && target.as_ref().is_none_or(|t| e.matches_canonical(t)) {
                e.stale = true;
                if let Some(wake) = e.wake.clone() {
                    out.push(wake);
                }
            }
        }
        out
    };
    for wake in wakes {
        wake.notify();
    }
}

/// Chamado quando a confiança de um projeto muda pela UI: sobe a epoch de
/// confiança, reconcilia o MCP e marca todos os motores vivos do projeto como
/// obsoletos para que reabram com o novo `CodeIntelligenceHandle`.
pub fn notify_project_trust_changed(cwd: &Path) -> usize {
    let count = reload_live_mcp(Some(cwd));
    mark_workspace_engines_stale(Some(cwd));
    count
}

/// Executa `notify_project_trust_changed` em background para não bloquear a thread da UI (`PL-B2`).
pub fn notify_project_trust_changed_async(cwd: PathBuf) {
    route(move || {
        let _ = notify_project_trust_changed(&cwd);
        crate::agent::wake();
    });
}

/// Dispara `reload_live_mcp` em background para não bloquear a thread da UI com
/// reconciliação de servidores MCP e `stat` de disco.
pub fn reload_live_mcp_async(cwd: Option<PathBuf>) {
    route(move || {
        let _ = reload_live_mcp(cwd.as_deref());
        crate::agent::wake();
    });
}

/// Pede recarga imediata do MCP em todos os motores vivos da pasta `cwd` (ou de todas as pastas,
/// se `cwd` for `None`, como em mudanças globais). Motores que não estavam rodando jobs recebem
/// o `McpRefresh` na hora para que os agentes passem a enxergar a alteração em tempo real.
pub fn reload_live_mcp(cwd: Option<&Path>) -> usize {
    let trust_epoch = HUB_TRUST_EPOCH
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let hub_reconciled = crate::project_hub::reconcile_mcp(
        cwd,
        |dir| hub_config_stamp_u64(config_stamp(dir)),
        trust_epoch,
    );
    let filter = cwd.map(canonical_path);
    struct MatchedEngine {
        id: u64,
        cwd: PathBuf,
        canonical_cwd: PathBuf,
        commands: Option<Sender<UiCommand>>,
        wake: Option<WakeSignal>,
    }
    let matched: Vec<MatchedEngine> = {
        let pool = lock(&POOL);
        let mut out = Vec::new();
        for (&id, e) in pool.iter() {
            if e.tx.is_some() && filter.as_ref().is_none_or(|f| e.matches_canonical(f)) {
                out.push(MatchedEngine {
                    id,
                    cwd: e.cwd.clone(),
                    canonical_cwd: e.canonical_cwd.clone(),
                    commands: e.commands.clone(),
                    wake: e.wake.clone(),
                });
            }
        }
        out
    };
    // Calcula `config_stamp` fora do lock do `POOL` (evita `fs::metadata` sob lock).
    let mut stamps: HashMap<PathBuf, ConfigStamp> = HashMap::new();
    for entry in &matched {
        stamps
            .entry(entry.cwd.clone())
            .or_insert_with(|| config_stamp(&entry.cwd));
    }
    let mut sent = hub_reconciled.len();
    if !matched.is_empty() {
        let mut pool = lock(&POOL);
        for entry in &matched {
            let covered_by_hub = hub_reconciled.contains(&entry.canonical_cwd);
            if let Some(e) = pool.get_mut(&entry.id)
                && (covered_by_hub || entry.commands.is_some())
                && let Some(&stamp) = stamps.get(&entry.cwd)
            {
                // Marca apenas `refreshed` (sem sobrescrever `e.config`): assim o
                // MCP não dispara um segundo `McpRefresh` redundante, mas edits
                // em `[lsp]` ou outras seções de `slim.toml` continuam reabrindo
                // o motor quando ele ficar ocioso ou receber o próximo prompt.
                e.refreshed = Some(stamp);
            }
        }
    }
    // Para diretórios já reconciliados no hub, envia `McpRefresh` a no máximo 1 motor vivo por
    // `canonical_cwd` (evita N reconciliações paralelas mas garante que `LIVE_MCP` receba o
    // `McpServersChanged` atualizado). Para diretórios fora do hub, envia a todos os motores vivos.
    let mut refreshed_hub_dirs: HashSet<PathBuf> = HashSet::new();
    for entry in matched {
        let covered_by_hub = hub_reconciled.contains(&entry.canonical_cwd);
        let should_send_refresh = if covered_by_hub {
            entry.commands.is_some() && !refreshed_hub_dirs.contains(&entry.canonical_cwd)
        } else {
            true
        };
        if should_send_refresh
            && let Some(cmd) = entry.commands
            && cmd.send(UiCommand::McpRefresh).is_ok()
        {
            if covered_by_hub {
                refreshed_hub_dirs.insert(entry.canonical_cwd);
            } else {
                sent += 1;
            }
            if let Some(w) = entry.wake {
                w.notify();
            }
        } else if let Some(w) = entry.wake {
            w.notify();
        }
    }
    sent
}

/// Envia uma ação direta de MCP (`McpReconnect`, `McpTest`, `McpLogin`, `McpLogout`…) ao motor vivo
/// da pasta `cwd`, se houver algum aberto.
pub fn live_mcp_action(cwd: &Path, command: UiCommand) -> bool {
    send_cmd(
        |pool| pool.values().find(|e| e.tx.is_some() && e.cwd == cwd),
        command,
    )
}

// lock moved to slim.rs

pub(super) fn find_live_entry<'a>(
    pool: &'a BTreeMap<u64, HostEntry>,
    cwd: &Path,
    session_id: &str,
) -> Option<&'a HostEntry> {
    pool.values().find(|e| e.is_live_for(cwd, session_id))
}

pub(super) fn recount_jobs(pool: &BTreeMap<u64, HostEntry>) {
    let total: usize = pool
        .values()
        .filter(|e| e.tx.is_some())
        .map(|e| e.jobs.saturating_add(e.job_done.len()))
        .sum();
    JOBS_PRESENT.store(total, Ordering::Relaxed);
}

pub(super) fn send_host(e: &HostEntry, msg: HostMsg) -> Result<(), Box<HostMsg>> {
    let Some(tx) = e.tx.as_ref() else {
        return Err(Box::new(msg));
    };
    tx.send(msg).map_err(|err| Box::new(err.0))?;
    e.notify();
    Ok(())
}

/// Pede o fim de um motor (sem esperar). Quem manda depois não acha mais o motor.
pub(super) fn close_entry(e: &mut HostEntry) {
    if let Some(tx) = e.tx.take() {
        let _ = tx.send(HostMsg::Shutdown);
        e.notify();
    }
}

/// Matches `slim-core` (`compact.rs`): Anthropic only promotes to 1h TTL at >= 50k tokens.
const ANTHROPIC_ONE_HOUR_TTL_MIN_TOKENS: u64 = 50_000;
const OPENAI_24H_TTL_MIN_TOKENS: u64 = 8_000;

fn effective_kv_ttl(provider: &str, prefix_tokens: u64) -> Duration {
    match provider {
        "anthropic" if prefix_tokens >= ANTHROPIC_ONE_HOUR_TTL_MIN_TOKENS => {
            Duration::from_secs(3_590)
        }
        "openai" | "openai-compatible" if prefix_tokens >= OPENAI_24H_TTL_MIN_TOKENS => {
            Duration::from_secs(86_390)
        }
        _ => Duration::from_secs(295),
    }
}

/// Pontuação de valor para evicção do `POOL`: o menor valor é fechado primeiro.
/// Preserva motores saudáveis, sessões reais acima de reservas sem sessão,
/// membros de Swarm ativos e sessões com KV-cache quente (dentro do TTL efetivo
/// do provedor e >= 10k tokens ou promovidas), desempatando por `idle_since`.
pub(super) fn eviction_rank(e: &HostEntry, now: Instant) -> (u8, u8, u8, u8, u64, Option<Instant>) {
    let healthy = u8::from(!e.stale && !e.no_login && !e.relogin);
    let has_session = u8::from(e.session.is_some());
    let is_swarm = u8::from(e.key.board.is_some());
    let ttl = effective_kv_ttl(&e.key.provider, e.cached_prefix_tokens);
    let kv_warm = u8::from(
        e.last_provider_activity
            .is_some_and(|t| now.saturating_duration_since(t) < ttl)
            && (e.cached_prefix_tokens >= 10_000 || e.keep_alive_promoted),
    );
    let prefix_bucket = e.cached_prefix_tokens / 10_000;
    (
        healthy,
        has_session,
        is_swarm,
        kv_warm,
        prefix_bucket,
        e.idle_since,
    )
}

/// O motor `id` ficou parado: entra na conta dos ociosos e, passado o limite dinâmico
/// (`MAX_IDLE + swarm_idle`, teto 20), fecha o motor ocioso de menor valor de cache.
/// Devolve `false` se `has_msg()` indicar que já há mensagem na fila (evita marcar ocioso ou
/// auto-evictar um motor que acabou de receber trabalho).
pub(super) fn try_mark_idle_with_activity(
    id: u64,
    since: Instant,
    update_provider_activity: bool,
    has_msg: impl FnOnce() -> bool,
) -> bool {
    const MAX_DYNAMIC_IDLE: usize = 20;
    let now = Instant::now();
    let mut pool = lock(&POOL);
    if has_msg() {
        return false;
    }
    if let Some(e) = pool.get_mut(&id) {
        if e.tx.is_none() {
            return false;
        }
        e.idle_since = Some(since);
        if update_provider_activity {
            e.last_provider_activity = Some(since);
        }
    }
    loop {
        let idle_total = pool
            .values()
            .filter(|e| e.tx.is_some() && e.idle_since.is_some())
            .count();
        let swarm_idle = pool
            .values()
            .filter(|e| e.tx.is_some() && e.idle_since.is_some() && e.key.board.is_some())
            .count();
        let cap = (MAX_IDLE + swarm_idle).min(MAX_DYNAMIC_IDLE);
        if idle_total <= cap {
            break;
        }
        let victim = pool
            .values_mut()
            .filter(|e| e.tx.is_some() && closable(e) && e.idle_since.is_some())
            .min_by_key(|e| eviction_rank(e, now));
        match victim {
            Some(e) => close_entry(e),
            None => break,
        }
    }
    recount_jobs(&pool);
    true
}

/// Guardião preditivo de TTL de KV-cache: quando a pessoa está ativa (ou com rascunho digitado),
/// o motor tem prefixo grande (>= 25k tokens) e está prestes a expirar (janela 4m..4m58s),
/// dispara `UiCommand::CacheKeepAlive` mantendo o teto de 15 minutos de ociosidade. Devolve em
/// quanto tempo vale conferir de novo: o app parado não desenha quadro nenhum, e sem esse prazo
/// a janela de renovação passava em branco.
pub fn maybe_keep_alive(
    cwd: &Path,
    session_id: &str,
    user_active: bool,
    has_draft: bool,
) -> Option<Duration> {
    const MIN_CACHED_PREFIX_TOKENS: u64 = 25_000;
    // Renew at 210s (3m30s) with 90s safety margin before 300s 5m TTL expiry.
    const RENEW_FROM: Duration = Duration::from_secs(210);
    const RENEW_BEFORE: Duration = Duration::from_secs(298);
    const MAX_IDLE_KEEP_ALIVE: Duration = Duration::from_secs(900);
    const MIN_PING_GAP: Duration = Duration::from_secs(200);

    if session_id.is_empty() || (!user_active && !has_draft) {
        return None;
    }
    let promoted = lock(&KEEP_ALIVE_PROMOTED).contains(&session_key(cwd, session_id));
    let tel = context_telemetry_snapshot(cwd, session_id)?;
    let prefix_tokens = tel.prefix_tokens();
    let min_tokens = if promoted {
        12_000
    } else {
        MIN_CACHED_PREFIX_TOKENS
    };
    if prefix_tokens < min_tokens {
        return None;
    }
    let now = Instant::now();
    let canon = canonical_path(cwd);
    let mut pool = lock(&POOL);
    for e in pool.values_mut() {
        if e.tx.is_none()
            || e.jobs > 0
            || e.subagents > 0
            || !e.matches_canonical(&canon)
            || e.session.as_deref() != Some(session_id)
        {
            continue;
        }
        // Provedores com sessão stateful (ACP/Connect) não suportam ping "."
        // sem corromper o histórico da sessão ativa; Anthropic >= 50k tokens
        // usa TTL de 1h e OpenAI oficial >= 8k tokens usa retenção de 24h.
        if matches!(
            e.key.provider.as_str(),
            "devin" | "antigravity-cli" | "antigravity" | "qoder-cli"
        ) {
            continue;
        }
        let has_long_ttl = match e.key.provider.as_str() {
            "anthropic" => prefix_tokens >= ANTHROPIC_ONE_HOUR_TTL_MIN_TOKENS,
            "openai" | "openai-compatible" => prefix_tokens >= OPENAI_24H_TTL_MIN_TOKENS,
            _ => false,
        };
        if has_long_ttl {
            continue;
        }
        let Some(idle_since) = e.idle_since else {
            continue;
        };
        let Some(last_prov) = e.last_provider_activity else {
            continue;
        };
        if now.saturating_duration_since(idle_since) > MAX_IDLE_KEEP_ALIVE {
            continue;
        }
        let since_prov = now.saturating_duration_since(last_prov);
        if since_prov < RENEW_FROM {
            return Some(RENEW_FROM - since_prov);
        }
        if since_prov > RENEW_BEFORE {
            continue;
        }
        if e.last_keep_alive
            .is_some_and(|k| now.saturating_duration_since(k) < MIN_PING_GAP)
        {
            continue;
        }
        if let Some(cmds) = &e.commands
            && cmds.send(UiCommand::CacheKeepAlive).is_ok()
        {
            e.last_keep_alive = Some(now);
            e.last_provider_activity = Some(now);
            return Some(RENEW_FROM);
        }
    }
    None
}

/// Ao fechar o app, depois de parar as execuções: fecha todos os motores e espera por eles até
/// `deadline` (os jobs em segundo plano e os servidores MCP fecham junto). `false`: algum motor
/// não fechou a tempo.
pub fn shutdown_engines(deadline: Instant) -> bool {
    let waits: Vec<Arc<DoneSignal>> = {
        let mut pool = lock(&POOL);
        let waits = pool
            .values_mut()
            .map(|e| {
                close_entry(e);
                e.done.clone()
            })
            .collect();
        recount_jobs(&pool);
        waits
    };
    for done in &waits {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !done.wait_timeout(left) {
            crate::project_hub::shutdown_all(deadline);
            return false;
        }
    }
    crate::project_hub::shutdown_all(deadline);
    waits.iter().all(|d| d.is_done())
}

/// Comandos em segundo plano rodando em todos os motores abertos (fechar o app encerra todos).
pub fn running_jobs() -> usize {
    if JOBS_PRESENT.load(Ordering::Relaxed) == 0 {
        return 0;
    }
    lock(&POOL)
        .values()
        .filter(|e| e.tx.is_some())
        .map(|e| e.jobs)
        .sum()
}

/// Subagentes ativos (na fila, rodando ou pausados) em todos os motores abertos.
pub fn running_subagents() -> usize {
    if SUBAGENTS_PRESENT.load(Ordering::Relaxed) == 0 {
        return 0;
    }
    let pool_count: usize = lock(&POOL)
        .values()
        .filter(|e| e.tx.is_some())
        .map(|e| e.subagents)
        .sum();
    let live_count: usize = lock(&LIVE_SUBAGENTS)
        .values()
        .map(|(_, list)| list.iter().filter(|s| s.status.is_active()).count())
        .sum();
    pool_count.max(live_count)
}

/// Conversa apagada: fecha o motor dela, se houver (sem esperar), e limpa telemetria em memória.
pub fn close_engine(cwd: &Path, session_id: &str) {
    let canon = canonical_path(cwd);
    {
        let mut pool = lock(&POOL);
        for e in pool.values_mut().filter(|e| {
            e.matches_canonical(&canon)
                && (e.session.as_deref() == Some(session_id)
                    || (e.session.is_none() && e.pending_key.as_deref() == Some(session_id)))
        }) {
            close_entry(e);
        }
        recount_jobs(&pool);
    }
    if !session_id.is_empty() {
        clear_live_context(cwd, Some(session_id));
        clear_live_subagents(cwd, Some(session_id), Some(session_id));
    }
}

/// A pessoa conectou ou desconectou o provedor `store_key`: os motores parados dele (e os que
/// abriram sem provedor) fecham, e a próxima mensagem abre um com o login novo; os que trabalham
/// ou têm job rodando fecham quando ficarem parados. Os de outros provedores seguem como estão.
pub fn retire_idle_engines(store_key: &str) {
    let api_key_relogin = crate::accounts::by_key(store_key).is_none_or(|p| {
        crate::accounts::meta(p).oauth.is_none() || p == slim_tui::api::LoginProvider::Xai
    });
    retire_idle_where_kind(
        |_, e| e.key.provider == store_key || e.key.provider.is_empty(),
        api_key_relogin,
    );
}

fn retire_idle_where_kind(pick: impl Fn(u64, &HostEntry) -> bool, api_key_relogin: bool) {
    let mut pool = lock(&POOL);
    for (_, e) in pool.iter_mut().filter(|(k, e)| pick(**k, e)) {
        if e.idle_since.is_some() && closable(e) {
            close_entry(e);
        } else {
            e.stale = true;
            e.relogin = true;
            if api_key_relogin {
                e.relogin_api_key = true;
            }
            // O motor parado confere de novo já (ele dorme até o próximo prazo que conhecia).
            e.notify();
        }
    }
    recount_jobs(&pool);
}

/// Execuções que um motor começou sozinho (um job terminou com a conversa parada), para o app
/// mostrar na conversa certa. Quem ninguém pegar só deixa de ser mostrada.
pub fn take_adopted() -> Vec<(PathBuf, String, RunHandle)> {
    std::mem::take(&mut *lock(&ADOPTED))
}

/// Avisos dos motores fora de uma resposta, para o app pôr na conversa de cada um. Quem ninguém
/// pegar só deixa de ser mostrado.
pub fn take_notices() -> Vec<(PathBuf, String, Notice)> {
    std::mem::take(&mut *lock(&NOTICES))
}

fn job_view(j: &ShellJobInfo, elapsed_ms: u64, outcome: Option<String>) -> JobView {
    JobView {
        id: j.id.clone(),
        command: j.command.clone(),
        state: j.state.clone(),
        elapsed_s: elapsed_ms / 1000,
        user: j.origin == "user",
        outcome,
    }
}

pub(super) fn entry_running_jobs(e: &HostEntry) -> Vec<JobView> {
    let since = e.job_seen.map_or(0, |t| t.elapsed().as_millis() as u64);
    e.job_list
        .iter()
        .filter(|j| running_job(j))
        .map(|j| job_view(j, j.elapsed_ms.saturating_add(since), None))
        .collect()
}

pub(super) fn entry_finished_jobs(e: &HostEntry) -> Vec<JobView> {
    e.job_done
        .iter()
        .map(|j| job_view(j, j.elapsed_ms, Some(job_outcome(j))))
        .collect()
}

/// Fotografia única de jobs em andamento e recém-terminados (zero-lock quando nenhum motor tem job).
pub fn jobs_snapshot(cwd: &Path, session_id: &str) -> (Vec<JobView>, Vec<JobView>) {
    if JOBS_PRESENT.load(Ordering::Relaxed) == 0 {
        return (Vec::new(), Vec::new());
    }
    let pool = lock(&POOL);
    let Some(e) = find_live_entry(&pool, cwd, session_id) else {
        return (Vec::new(), Vec::new());
    };
    (entry_running_jobs(e), entry_finished_jobs(e))
}

/// Os comandos em segundo plano rodando no motor desta conversa (o tempo conta até agora).
pub fn jobs(cwd: &Path, session_id: &str) -> Vec<JobView> {
    jobs_snapshot(cwd, session_id).0
}

/// Os comandos em segundo plano desta conversa que já terminaram, do mais recente ao mais antigo,
/// enquanto o motor dela vive (a saída deles ainda pode ser pedida, como no `/jobs` do terminal).
pub fn finished_jobs(cwd: &Path, session_id: &str) -> Vec<JobView> {
    jobs_snapshot(cwd, session_id).1
}

/// Manda ao motor vivo da conversa algo que não é uma mensagem (um comando, o modo). `false`:
/// sem motor aberto.
pub(super) fn to_live_engine(cwd: &Path, session_id: &str, msg: HostMsg) -> bool {
    let pool = lock(&POOL);
    let Some(e) = find_live_entry(&pool, cwd, session_id) else {
        return false;
    };
    send_host(e, msg).is_ok()
}

fn live_command(
    cwd: &Path,
    session_id: &str,
    command: UiCommand,
    mode: Option<OperatingMode>,
) -> bool {
    to_live_engine(
        cwd,
        session_id,
        HostMsg::Command {
            base: None,
            command,
            mode,
        },
    )
}

/// "Ver saída" de um comando em segundo plano (o fim dele, como o `/jobs` do terminal).
pub fn job_output(cwd: &Path, session_id: &str, job: &str) -> bool {
    live_command(
        cwd,
        session_id,
        UiCommand::JobOutput {
            id: job.into(),
            offset: None,
            before: None,
        },
        None,
    )
}

/// "Interromper" (Ctrl-C, `interrupt`) ou "Parar" um comando em segundo plano. `mode`: o da
/// conversa; o motor parado passa para ele antes (o Slim só aceita no automático e avisa se recusar).
pub fn job_control(
    cwd: &Path,
    session_id: &str,
    job: &str,
    interrupt: bool,
    mode: OperatingMode,
) -> bool {
    live_command(
        cwd,
        session_id,
        UiCommand::JobControl {
            id: job.into(),
            interrupt,
        },
        Some(mode),
    )
}

/// `/compact` com a execução em curso: o motor vivo resume na próxima pausa segura dela (como o
/// terminal); a resposta do Slim chega na execução. `false`: sem motor aberto.
pub fn compact_live(cwd: &Path, session_id: &str, instructions: String) -> bool {
    live_command(cwd, session_id, UiCommand::Compact { instructions }, None)
}

/// A conversa trocou de modo: o motor parado dela troca já (o despertar de um job roda nele).
/// `false`: sem motor aberto (a próxima mensagem abre um no modo dela).
pub fn set_mode(cwd: &Path, session_id: &str, mode: OperatingMode) -> bool {
    to_live_engine(cwd, session_id, HostMsg::Mode(mode))
}

fn normalized_subagent_default(
    enabled: bool,
    provider: &str,
    model: &str,
) -> slim_cli::SubagentDefaultConfig {
    let norm = |raw: &str| {
        let t = raw.trim();
        (!t.is_empty()).then(|| t.to_owned())
    };
    slim_cli::SubagentDefaultConfig {
        enabled,
        provider: norm(provider),
        model: norm(model),
    }
}

pub(super) fn snapshot_subagent_default() -> (u64, slim_cli::SubagentDefaultConfig) {
    let guard = lock(&SUBAGENT_DEFAULT);
    (guard.0, guard.1.clone())
}

pub(super) fn latest_subagent_default_since(
    since_gen: u64,
) -> Option<slim_cli::SubagentDefaultConfig> {
    let guard = lock(&SUBAGENT_DEFAULT);
    (guard.0 != since_gen).then(|| guard.1.clone())
}

fn enqueue_subagent_toml_mirror(cfg: slim_cli::SubagentDefaultConfig) {
    if cfg!(test) && std::env::var_os("SLIM_CONFIG_FILE").is_none() {
        return;
    }
    let Some(target_path) = slim_cli::global_config_path() else {
        return;
    };
    static WRITER: LazyLock<Sender<(PathBuf, slim_cli::SubagentDefaultConfig)>> =
        LazyLock::new(|| {
            let (tx, rx) = channel::<(PathBuf, slim_cli::SubagentDefaultConfig)>();
            let _ = std::thread::Builder::new()
                .name("slim-subagents-toml".into())
                .spawn(move || {
                    while let Ok(first) = rx.recv() {
                        let (path, latest) = rx.try_iter().last().unwrap_or(first);
                        let _ = slim_cli::save_global_subagent_config_to(&path, &latest);
                    }
                });
            tx
        });
    let _ = WRITER.send((target_path, cfg));
}

/// Inicializa o padrão de subagentes a partir de `state.json` ao abrir o app (sem gravar em disco).
pub fn init_subagent_default(enabled: bool, provider: &str, model: &str) {
    let cfg = normalized_subagent_default(enabled, provider, model);
    let mut guard = lock(&SUBAGENT_DEFAULT);
    guard.0 = guard.0.saturating_add(1);
    guard.1 = cfg;
}

/// Atualiza o padrão de subagentes para todos os motores vivos não-Swarm e espelha no `slim.toml`
/// global em background sem reiniciar runtimes aquecidos.
pub fn apply_subagent_default(enabled: bool, provider: &str, model: &str) {
    let cfg = normalized_subagent_default(enabled, provider, model);
    {
        let mut guard = lock(&SUBAGENT_DEFAULT);
        guard.0 = guard.0.saturating_add(1);
        guard.1 = cfg.clone();
    }
    {
        let pool = lock(&POOL);
        for e in pool.values() {
            if e.tx.is_some()
                && e.key.board.is_none()
                && let Some(cmds) = &e.commands
            {
                let _ = cmds.send(UiCommand::SetSubagentDefault {
                    enabled: cfg.enabled,
                    provider: cfg.provider.clone(),
                    model: cfg.model.clone(),
                });
                e.notify();
            }
        }
    }
    enqueue_subagent_toml_mirror(cfg);
}

/// Política de compactação efetiva (`global + projeto slim.toml`) em cache por `(cwd, ConfigStamp)`.
pub fn compaction_policy_for(cwd: &Path) -> slim_core::context::CompactionPolicy {
    struct CachedPolicy {
        checked_at: Instant,
        key: PathBuf,
        stamp: ConfigStamp,
        policy: slim_core::context::CompactionPolicy,
    }
    const POLICY_TTL: Duration = Duration::from_secs(2);
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedPolicy>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    {
        let cache = lock(&CACHE);
        if let Some(cached) = cache.get(cwd)
            && now.saturating_duration_since(cached.checked_at) < POLICY_TTL
        {
            return cached.policy.clone();
        }
    }
    let key = canonical_path(cwd);
    let stamp = config_stamp(&key);
    {
        let mut cache = lock(&CACHE);
        if let Some(cached) = cache.get_mut(cwd)
            && cached.key == key
            && cached.stamp == stamp
        {
            cached.checked_at = Instant::now();
            return cached.policy.clone();
        }
    }
    let policy = slim_cli::load_layered_for(&key)
        .and_then(|layered| layered.compaction_policy())
        .unwrap_or_default();
    let mut cache = lock(&CACHE);
    if cache.len() > 64 {
        cache.clear();
    }
    cache.insert(
        cwd.to_path_buf(),
        CachedPolicy {
            checked_at: Instant::now(),
            key,
            stamp,
            policy: policy.clone(),
        },
    );
    policy
}

/// `!& comando`: um comando da pessoa em segundo plano no motor da conversa, no modo dela; sem
/// motor aberto, abre um que retoma a sessão. A resposta do Slim chega como aviso.
pub fn background_shell(base: RunRequest, command: String) {
    let mode = Some(mode_of(&base));
    route(move || {
        open(
            base.clone(),
            HostMsg::Command {
                base: Some(base),
                command: UiCommand::RunBackgroundShell { command },
                mode,
            },
        )
    });
}
