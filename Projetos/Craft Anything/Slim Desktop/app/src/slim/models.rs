use super::*;

pub(super) fn prewarm_endpoint_for(provider: &str) -> Option<String> {
    use slim_core::provider::*;
    let env_url = |var: &str| {
        std::env::var(var)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| v.starts_with("https://"))
    };
    match provider {
        "anthropic" => Some(
            env_url("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into()),
        ),
        "openai" | "openai-compatible" => {
            Some(env_url("OPENAI_BASE_URL").unwrap_or_else(|| "https://api.openai.com".into()))
        }
        "openai-codex" => Some(CODEX_BACKEND_ENDPOINT.into()),
        "opencode-go" => Some(OPENCODE_GO_BASE_URL.into()),
        "opencode-zen" => Some(OPENCODE_ZEN_BASE_URL.into()),
        "clinepass" | "cline-pass" => Some(CLINEPASS_BASE_URL.into()),
        "command-code" => Some(COMMANDCODE_BASE_URL.into()),
        "xai" => Some(env_url("XAI_BASE_URL").unwrap_or_else(|| XAI_BASE_URL.into())),
        "open-design" => Some(OPEN_DESIGN_BASE_URL.into()),
        "devin" => Some(DEVIN_DEFAULT_BASE_URL.into()),
        _ => None,
    }
}

pub(super) struct PrewarmGuard(PathBuf, String);
impl Drop for PrewarmGuard {
    fn drop(&mut self) {
        lock(&PREWARMING).remove(&(self.0.clone(), self.1.clone()));
    }
}

static PROJECT_PREWARM_MARK: LazyLock<Mutex<HashMap<PathBuf, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const PROJECT_PREWARM_COOLDOWN: Duration = Duration::from_secs(60);

fn prewarm_project_services(cwd: &Path) -> (bool, bool) {
    if !cwd.is_dir() {
        return (true, false);
    }
    let stamp = hub_config_stamp_u64(config_stamp(cwd));
    let trust_epoch = HUB_TRUST_EPOCH.load(Ordering::Acquire);
    let key = canonical_path(cwd);
    let now = Instant::now();
    let should_warm = {
        let mut marks = lock(&PROJECT_PREWARM_MARK);
        if marks
            .get(&key)
            .is_some_and(|last| now.saturating_duration_since(*last) < PROJECT_PREWARM_COOLDOWN)
        {
            false
        } else {
            if marks.len() >= 32 {
                marks.retain(|_, last| {
                    now.saturating_duration_since(*last) < PROJECT_PREWARM_COOLDOWN
                });
            }
            marks.insert(key, now);
            true
        }
    };
    let mcp = crate::project_hub::shared_mcp(cwd, stamp, trust_epoch);
    let code_intel = crate::project_hub::shared_code_intelligence(cwd, stamp, trust_epoch);
    if should_warm {
        let _ = slim_core::project_index::for_workspace(cwd);
        slim_core::runtime::prewarm_workspace_context(cwd);
    }
    (code_intel.is_some(), mcp.is_some())
}

/// Pré-aquece conexões TCP/TLS (e JWT do Devin) para os provedores HTTP conectados já na
/// abertura do app, reduzindo latência fria ao trocar de provedor entre projetos.
pub fn prewarm_connected_http_providers(providers: &[&str]) {
    let items: Vec<(String, String)> = providers
        .iter()
        .filter_map(|&p| {
            let trimmed = p.trim();
            if matches!(trimmed, "antigravity-cli" | "qoder-cli") {
                return None;
            }
            prewarm_endpoint_for(trimmed).map(|ep| (trimmed.to_owned(), ep))
        })
        .collect();
    if items.is_empty() {
        return;
    }
    route(move || {
        for (provider, endpoint) in items {
            slim_cli::prewarm_provider(&provider, Some(&endpoint), None, None, None, None);
        }
    });
}

/// Pré-aquece conexão HTTP, auth JWT (Devin) ou subprocesso ACP (Antigravity) e,
/// quando a conversa já tem sessão do Slim, retoma o motor em segundo plano para
/// eliminar latência fria ao enviar a próxima mensagem.
pub fn prewarm(req: RunRequest) {
    if cfg!(test) || req.kind != AgentKind::Slim {
        return;
    }
    let provider = req.provider.trim().to_owned();
    let endpoint = prewarm_endpoint_for(&provider);
    let cwd_for_warm = req.cwd.clone();
    let cwd_for_project = req.cwd.clone();
    let session_for_warm = req.resume.clone();
    let model_for_warm = (!req.model.trim().is_empty()).then(|| req.model.clone());
    let effort_for_warm = (!req.effort.trim().is_empty())
        .then(|| req.effort.clone())
        .or_else(|| {
            matches!(provider.as_str(), "antigravity-cli" | "qoder-cli").then(|| "high".to_owned())
        });
    let mode_for_warm = engine_mode(req.autonomy, req.swarm.is_some());
    let trigger_provider_prewarm = move |code_intel_enabled: bool, mcp_enabled: bool| {
        slim_cli::prewarm_provider_with_flags(
            &provider,
            endpoint.as_deref(),
            Some(&cwd_for_warm),
            session_for_warm.as_deref(),
            model_for_warm.as_deref(),
            effort_for_warm.as_deref(),
            mode_for_warm,
            code_intel_enabled,
            mcp_enabled,
        );
    };
    let resume_key = req.resume.as_ref().and_then(|id| {
        session_path(&req.cwd, id)
            .is_some_and(|p| p.is_file())
            .then(|| (req.cwd.clone(), id.clone()))
    });
    if let Some((cwd, id)) = resume_key {
        let already_warm = find_live_entry(&lock(&POOL), &cwd, &id).is_some();
        if already_warm {
            route(move || {
                let (code_intel, mcp) = prewarm_project_services(&cwd_for_project);
                trigger_provider_prewarm(code_intel, mcp);
            });
            return;
        }
        let inserted = lock(&PREWARMING).insert((cwd.clone(), id.clone()));
        if !inserted {
            return;
        }
        let guard = PrewarmGuard(cwd, id);
        route(move || {
            let _guard = guard;
            let (code_intel, mcp) = prewarm_project_services(&cwd_for_project);
            trigger_provider_prewarm(code_intel, mcp);
            open(req, HostMsg::Prewarm);
        });
    } else {
        route(move || {
            let (code_intel, mcp) = prewarm_project_services(&cwd_for_project);
            trigger_provider_prewarm(code_intel, mcp);
            open(req, HostMsg::Prewarm);
        });
    }
}

pub(super) fn gateway_kind(provider: &str) -> Option<slim_core::provider::ProviderKind> {
    use slim_core::provider::ProviderKind as P;
    Some(match provider {
        "clinepass" => P::ClinePass,
        "command-code" => P::CommandCode,
        "xai" => P::Xai,
        "open-design" => P::OpenDesign,
        "devin" => P::Devin,
        _ => return None,
    })
}

pub(super) fn devin_effort_supported(
    entry: Option<&slim_core::provider::DevinCatalogEntry>,
    effort: ReasoningEffort,
) -> bool {
    entry.is_none_or(|entry| {
        entry.effort_routes.is_empty()
            || entry
                .effort_routes
                .iter()
                .any(|(route, _)| route == effort.id())
    })
}

pub(super) fn live_effort_for(
    provider: &str,
    model: &str,
    effort: &str,
) -> Option<ReasoningEffort> {
    use slim_core::provider as sp;
    let trimmed = effort.trim();
    if !trimmed.is_empty() {
        let eff = ReasoningEffort::parse(trimmed)?;
        if eff == ReasoningEffort::Off && provider != "devin" {
            return None;
        }
        let supported = if provider == "devin" {
            slim_cli::devin_catalog::DevinCatalog::production()
                .ok()
                .map(|catalog| catalog.load_or_fallback())
                .is_none_or(|snapshot| devin_effort_supported(snapshot.find(model), eff))
        } else if let Some(kind) = gateway_kind(provider) {
            let levels = sp::gateway_reasoning_levels(kind, model);
            levels.is_empty() || levels.contains(&eff.id())
        } else {
            match provider {
                "anthropic" => {
                    let levels = sp::claude_reasoning_levels(model);
                    if levels.is_empty() {
                        matches!(
                            eff,
                            ReasoningEffort::Low
                                | ReasoningEffort::Medium
                                | ReasoningEffort::High
                                | ReasoningEffort::XHigh
                                | ReasoningEffort::Max
                        )
                    } else {
                        levels.contains(&eff.id())
                    }
                }
                "openai-codex" => {
                    sp::codex_model(model).is_none_or(|m| m.reasoning_levels.contains(&eff.id()))
                }
                "opencode-go" => sp::resolve_open_code_model(model).is_some_and(|m| {
                    m.reasoning_levels.is_empty()
                        || m.reasoning_levels.iter().any(|l| l == eff.id())
                }),
                "opencode-zen" => sp::zen_model(model).is_some_and(|m| {
                    m.reasoning_levels.is_empty() || m.reasoning_levels.contains(&eff.id())
                }),
                "antigravity-cli" => matches!(
                    eff,
                    ReasoningEffort::Low
                        | ReasoningEffort::Medium
                        | ReasoningEffort::High
                        | ReasoningEffort::XHigh
                ),
                "qoder-cli" => matches!(
                    eff,
                    ReasoningEffort::Low
                        | ReasoningEffort::Medium
                        | ReasoningEffort::High
                        | ReasoningEffort::XHigh
                        | ReasoningEffort::Max
                ),
                _ => false,
            }
        };
        return supported.then_some(eff);
    }
    let pick = |levels: &[&str]| -> Option<ReasoningEffort> {
        if levels.is_empty() || levels.contains(&"high") {
            Some(ReasoningEffort::High)
        } else {
            levels.iter().find_map(|l| ReasoningEffort::parse(l))
        }
    };
    if let Some(kind) = gateway_kind(provider) {
        return pick(sp::gateway_reasoning_levels(kind, model));
    }
    match provider {
        "anthropic" => Some(ReasoningEffort::High),
        "openai-codex" => {
            sp::codex_model(model).map_or(Some(ReasoningEffort::High), |m| pick(m.reasoning_levels))
        }
        "opencode-go" => sp::resolve_open_code_model(model).and_then(|m| {
            let levels: Vec<&str> = m.reasoning_levels.iter().map(String::as_str).collect();
            pick(&levels)
        }),
        "opencode-zen" => sp::zen_model(model).and_then(|m| pick(m.reasoning_levels)),
        "antigravity-cli" => Some(ReasoningEffort::High),
        "qoder-cli" => Some(ReasoningEffort::High),
        _ => None,
    }
}

/// Comando para trocar provedor/modelo/esforço no motor vivo sem reiniciar MCP, LSP, jobs nem
/// perder o prefixo em cache (`messages[0]`, `channel_anchors` e histórico vivo).
pub(super) fn live_model_command(provider: &str, model: &str, effort: &str) -> Option<UiCommand> {
    use slim_core::provider as sp;
    let provider = provider.trim();
    if provider.is_empty() {
        return None;
    }
    let resolved_default = match provider {
        "anthropic" | "openai-codex" => Some(""),
        "opencode-go" => Some(sp::OPENCODE_GO_DEFAULT_MODEL),
        "opencode-zen" => Some(sp::OPENCODE_ZEN_DEFAULT_MODEL),
        "clinepass" => Some(sp::CLINEPASS_DEFAULT_MODEL),
        "command-code" => Some(sp::COMMANDCODE_DEFAULT_MODEL),
        "xai" => Some(sp::XAI_DEFAULT_MODEL),
        "open-design" => Some(sp::OPEN_DESIGN_DEFAULT_MODEL),
        "devin" => Some(sp::DEVIN_DEFAULT_MODEL),
        "antigravity-cli" => Some(sp::ANTIGRAVITY_DEFAULT_MODEL),
        "qoder-cli" => Some(sp::QODER_DEFAULT_MODEL),
        _ => None,
    };
    let model = match model.trim() {
        "" => resolved_default?,
        explicit if provider == "devin" && crate::accounts::is_fusion_model_id(explicit) => {
            sp::DEVIN_DEFAULT_MODEL
        }
        explicit => explicit,
    };
    let valid_model = match provider {
        "anthropic" => true,
        "openai-codex" => true,
        "opencode-go" => sp::resolve_open_code_model(model).is_some(),
        "opencode-zen" => sp::zen_model(model).is_some(),
        "clinepass" => sp::is_clinepass_model_id(model),
        "command-code" => sp::is_command_code_model_id(model),
        "xai" => sp::is_xai_model_id(model),
        "open-design" => sp::is_open_design_model_id(model),
        "devin" => sp::is_devin_model_id(model),
        "antigravity-cli" => sp::is_antigravity_model_id(model),
        "qoder-cli" => sp::is_qoder_model_id(model),
        _ => return None,
    };
    if !valid_model {
        return None;
    }
    if provider == "antigravity-cli" {
        let effort = if effort.trim().is_empty() {
            None
        } else {
            Some(live_effort_for(provider, model, effort)?)
        };
        return Some(UiCommand::SetAntigravityModel {
            model: model.to_string(),
            effort,
        });
    }
    if provider == "qoder-cli" {
        let effort = if effort.trim().is_empty() {
            None
        } else {
            Some(live_effort_for(provider, model, effort)?)
        };
        return Some(UiCommand::SetQoderModel {
            model: model.to_string(),
            effort,
        });
    }
    if provider == "devin" {
        let effort = if effort.trim().is_empty() {
            None
        } else {
            Some(live_effort_for(provider, model, effort)?)
        };
        return Some(UiCommand::SetDevinModel {
            model: model.to_string(),
            effort,
        });
    }
    let eff = live_effort_for(provider, model, effort)?;
    let model = model.to_string();
    Some(match provider {
        "anthropic" => UiCommand::SetAnthropicModel { model, effort: eff },
        "openai-codex" => UiCommand::SetModel {
            model,
            effort: eff,
            fast: false,
        },
        "opencode-go" => UiCommand::SetOpenCodeModel { model, effort: eff },
        "opencode-zen" => UiCommand::SetZenModel { model, effort: eff },
        "clinepass" => UiCommand::SetClinePassModel { model, effort: eff },
        "command-code" => UiCommand::SetCommandCodeModel { model, effort: eff },
        "xai" => UiCommand::SetXaiModel { model, effort: eff },
        "open-design" => UiCommand::SetOpenDesignModel { model, effort: eff },
        _ => return None,
    })
}

fn has_non_empty_env(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

fn provider_uses_env_credential(kind: slim_core::provider::ProviderKind) -> bool {
    use slim_core::provider::ProviderKind as P;
    if has_non_empty_env("SLIM_API_KEY") {
        return true;
    }
    match kind {
        P::OpenAiCompatible => has_non_empty_env("OPENAI_API_KEY"),
        P::OpenAiCodex => has_non_empty_env("CODEX_ACCESS_TOKEN"),
        P::Anthropic => has_non_empty_env("ANTHROPIC_API_KEY"),
        P::OpenCodeGo | P::OpenCodeZen => has_non_empty_env("OPENCODE_API_KEY"),
        P::ClinePass => has_non_empty_env("CLINEPASS_API_KEY"),
        P::CommandCode => {
            has_non_empty_env("COMMANDCODE_API_KEY") || has_non_empty_env("CMD_API_KEY")
        }
        P::Xai => has_non_empty_env("XAI_API_KEY"),
        P::OpenDesign => has_non_empty_env("OPEN_DESIGN_API_KEY"),
        P::Devin => has_non_empty_env("DEVIN_API_KEY"),
        P::AntigravityCli => has_non_empty_env("ANTIGRAVITY_CLI_TOKEN"),
        P::QoderCli => has_non_empty_env("QODER_PERSONAL_ACCESS_TOKEN"),
    }
}

fn slim_auth_file_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SLIM_AUTH_FILE") {
        return (!path.is_empty()).then(|| PathBuf::from(path));
    }
    crate::util::home_dir()
        .filter(|home| !home.as_os_str().is_empty())
        .map(|home| home.join(".slim").join("auth.json"))
}

/// Troca de provedor ao vivo (`UiCommand::Set*Model`) só é válida quando o `tui.rs` resolve a
/// mesma credencial de uma abertura fria (`--provider`). Provedores autenticados por variável de
/// ambiente ou sem credencial compatível em `auth.json` precisam reabrir o motor.
pub(super) fn cross_provider_live_switch_supported(provider: &str) -> bool {
    use slim_core::provider::ProviderKind as P;
    let Some(login) = crate::accounts::by_key(provider) else {
        return false;
    };
    let kind = crate::accounts::meta(login).kind;
    if provider_uses_env_credential(kind) {
        return false;
    }
    match kind {
        P::Anthropic | P::AntigravityCli | P::OpenCodeZen | P::QoderCli => true,
        P::OpenAiCodex => slim_auth_file_path()
            .and_then(|p| slim_cli::load_auth_credential(&p, kind).ok().flatten())
            .is_some_and(|c| c.oauth),
        P::Xai => slim_auth_file_path()
            .and_then(|p| slim_cli::load_auth_credential(&p, kind).ok().flatten())
            .is_some(),
        P::OpenCodeGo | P::ClinePass | P::CommandCode | P::OpenDesign | P::Devin => {
            slim_auth_file_path()
                .and_then(|p| slim_cli::load_auth_credential(&p, kind).ok().flatten())
                .is_some_and(|c| !c.oauth)
        }
        P::OpenAiCompatible => false,
    }
}

pub(super) fn can_live_switch_model_with_cmd(
    e: &HostEntry,
    key: &EngineKey,
    config: ConfigStamp,
    has_live_model_cmd: bool,
    allow_cross_provider_live_switch: bool,
) -> bool {
    let target_changed =
        e.key.provider != key.provider || e.key.model != key.model || e.key.effort != key.effort;
    let thinking_changed = e.key.thinking != key.thinking;
    let fast_changed = e.key.anthropic_fast != key.anthropic_fast;
    let live_target_ok = !target_changed
        || (has_live_model_cmd
            && (e.key.provider == key.provider || allow_cross_provider_live_switch));
    e.key.board == key.board
        && (target_changed || thinking_changed || fast_changed)
        && !e.no_login
        && !keeps_old_key(e)
        && ((e.config == config && !e.stale) || e.jobs > 0 || e.subagents > 0 || e.shell_notes)
        && live_target_ok
}

#[cfg(test)]
pub(super) fn can_live_switch_model(e: &HostEntry, key: &EngineKey, config: ConfigStamp) -> bool {
    let has_live_model_cmd = live_model_command(&key.provider, &key.model, &key.effort).is_some();
    let allow_cross_provider_live_switch = e.key.provider == key.provider
        || (has_live_model_cmd && cross_provider_live_switch_supported(&key.provider));
    can_live_switch_model_with_cmd(
        e,
        key,
        config,
        has_live_model_cmd,
        allow_cross_provider_live_switch,
    )
}
