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

/// Executa um pedido único sem sessão persistida, usando a credencial do provedor escolhido sem
/// tocar no provedor ativo global.
pub fn run_oneshot(
    req: OneshotRequest,
    cancel: slim_core::runtime::CancellationToken,
) -> Result<String, String> {
    let auth = slim_cli::resolve_fast_provider_auth(req.provider)?;
    let endpoint = default_provider_endpoint(req.provider).into();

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

    let mut options = slim_cli::ProviderRunOptions::default()
        .with_workspace_root(req.cwd)
        .with_artifact_root(std::env::temp_dir().join("slim-desktop-oneshot-artifacts"))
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
