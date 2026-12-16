use super::*;

pub struct OneshotRequest {
    pub provider: slim_core::provider::ProviderKind,
    pub model: String,
    pub cwd: PathBuf,
    pub mode: OperatingMode,
    pub prompt: String,
    pub max_output_tokens: Option<u32>,
    pub max_turns: Option<usize>,
    pub max_tool_calls: Option<usize>,
    pub timeout: Duration,
}

pub(super) fn default_provider_endpoint(kind: slim_core::provider::ProviderKind) -> &'static str {
    use slim_core::provider::ProviderKind;
    match kind {
        ProviderKind::OpenAiCompatible => "https://api.openai.com/v1/chat/completions",
        ProviderKind::OpenAiCodex => slim_core::provider::CODEX_BACKEND_ENDPOINT,
        ProviderKind::Anthropic => "https://api.anthropic.com/v1/messages",
        ProviderKind::OpenCodeGo => slim_core::provider::OPENCODE_GO_BASE_URL,
        ProviderKind::OpenCodeZen => slim_core::provider::OPENCODE_ZEN_BASE_URL,
        ProviderKind::ClinePass => slim_core::provider::CLINEPASS_BASE_URL,
        ProviderKind::CommandCode => slim_core::provider::COMMANDCODE_BASE_URL,
        ProviderKind::Xai => slim_core::provider::XAI_BASE_URL,
        ProviderKind::OpenDesign => slim_core::provider::OPEN_DESIGN_BASE_URL,
        ProviderKind::Devin => slim_core::provider::DEVIN_DEFAULT_BASE_URL,
        ProviderKind::AntigravityCli => slim_core::provider::ANTIGRAVITY_DEFAULT_BASE_URL,
        ProviderKind::QoderCli => slim_core::provider::QODER_DEFAULT_BASE_URL,
    }
}

pub(super) fn format_provider_error(e: slim_core::ProviderError) -> String {
    use slim_core::ProviderError;
    match e {
        ProviderError::Cancelled => "Cancelado.".into(),
        ProviderError::Transport { message, .. } => format!("Falha de conexão: {message}"),
        ProviderError::MalformedToolCall => "Resposta inválida de ferramenta do provedor.".into(),
        ProviderError::Remote { message }
        | ProviderError::TransientRemote { message }
        | ProviderError::Api { message, .. }
        | ProviderError::InvalidResponse { message } => message,
        ProviderError::Http {
            status, message, ..
        } => format!("Erro HTTP {status}: {message}"),
    }
}

pub(super) fn resolve_oneshot_endpoint(
    kind: slim_core::provider::ProviderKind,
    cwd: &Path,
) -> String {
    let env = std::env::var("SLIM_ENDPOINT").ok();
    resolve_oneshot_endpoint_with_env(kind, cwd, env.as_deref())
}

pub(super) fn resolve_oneshot_endpoint_with_env(
    kind: slim_core::provider::ProviderKind,
    cwd: &Path,
    env_endpoint: Option<&str>,
) -> String {
    let trusted = slim_cli::is_workspace_trusted(cwd);
    resolve_oneshot_endpoint_inner(kind, cwd, env_endpoint, trusted)
}

pub(super) fn resolve_oneshot_endpoint_inner(
    kind: slim_core::provider::ProviderKind,
    cwd: &Path,
    env_endpoint: Option<&str>,
    trusted: bool,
) -> String {
    if let Some(endpoint) = env_endpoint.map(str::trim).filter(|s| !s.is_empty()) {
        return endpoint.to_owned();
    }
    if let Some(endpoint) = slim_cli::load_layered_for(cwd)
        .ok()
        .and_then(|cfg| cfg.effective_endpoint(trusted).map(str::to_owned))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        return endpoint;
    }
    default_provider_endpoint(kind).into()
}

/// Executa um pedido único sem sessão persistida, usando a credencial do provedor escolhido sem
/// tocar no provedor ativo global.
pub fn run_oneshot(
    req: OneshotRequest,
    cancel: slim_core::runtime::CancellationToken,
) -> Result<String, String> {
    let auth = slim_cli::resolve_fast_provider_auth(req.provider)?;
    let endpoint = resolve_oneshot_endpoint(req.provider, &req.cwd);

    if req.max_turns == Some(1) && req.max_tool_calls == Some(0) {
        return slim_cli::run_fast_micro_completion(
            slim_cli::FastMicroRequest {
                provider: req.provider,
                endpoint,
                model: req.model,
                api_key: auth.api_key,
                account_id: auth.account_id,
                oauth: auth.oauth,
                system_prompt: None,
                prompt: req.prompt,
                max_output_tokens: req.max_output_tokens.unwrap_or(256),
                timeout: req.timeout,
            },
            cancel,
        )
        .map_err(format_provider_error);
    }

    let account_id = auth.account_id.or_else(|| {
        (req.provider == slim_core::provider::ProviderKind::Anthropic && auth.oauth)
            .then(String::new)
    });
    let provider_req = slim_cli::ProviderRequest {
        prompt: req.prompt,
        mode: req.mode,
        kind: req.provider,
        endpoint,
        model: req.model,
        api_key: auth.api_key,
        account_id,
        timeout: req.timeout,
    };

    static ONESHOT_RUN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = ONESHOT_RUN_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let artifact_dir = std::env::temp_dir()
        .join("slim-desktop-oneshot-artifacts")
        .join(format!("run-{}-{seq}", std::process::id()));
    struct CleanupDir(PathBuf);
    impl Drop for CleanupDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = CleanupDir(artifact_dir.clone());

    let mut options = slim_cli::ProviderRunOptions::default()
        .with_workspace_root(req.cwd)
        .with_artifact_root(artifact_dir)
        .with_thinking_display(slim_core::provider::ThinkingDisplay::Omitted)
        .with_adaptive_reasoning(true);
    options.cancellation = Some(cancel);
    if req.timeout.as_secs() > 0 {
        options = options.with_time_budget_secs(req.timeout.as_secs());
    }
    if let Some(tokens) = req.max_output_tokens {
        options = options.with_max_output_tokens(tokens);
    }
    if let Some(turns) = req.max_turns {
        options = options.with_max_turns(turns);
    }
    if let Some(calls) = req.max_tool_calls {
        options = options
            .with_max_tool_calls(calls)
            .with_max_read_tool_calls(calls)
            .with_max_total_tool_calls(calls);
    }

    let result = slim_cli::run_provider_headless_with_options(provider_req, options)
        .map_err(format_provider_error)?;
    if result.stop == "cancelled" {
        return Err("Cancelado.".into());
    }
    if result.stop == "provider_error" {
        let msg = result
            .stop_message
            .filter(|m| !m.trim().is_empty())
            .unwrap_or(result.text);
        return Err(if msg.trim().is_empty() {
            "Falha ao consultar o provedor.".into()
        } else {
            msg
        });
    }
    Ok(result.text)
}
