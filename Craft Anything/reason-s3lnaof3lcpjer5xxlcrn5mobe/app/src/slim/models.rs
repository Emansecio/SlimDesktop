use super::*;

pub(super) fn prewarm_endpoint_for(provider: &str) -> Option<&'static str> {
    use slim_core::provider::*;
    match provider {
        "anthropic" => Some("https://api.anthropic.com"),
        "openai" | "openai-compatible" => Some("https://api.openai.com"),
        "openai-codex" => Some(CODEX_BACKEND_ENDPOINT),
        "opencode-go" => Some(OPENCODE_GO_BASE_URL),
        "opencode-zen" => Some(OPENCODE_ZEN_BASE_URL),
        "clinepass" => Some(CLINEPASS_BASE_URL),
        "command-code" => Some(COMMANDCODE_BASE_URL),
        "xai" => Some(XAI_BASE_URL),
        "open-design" => Some(OPEN_DESIGN_BASE_URL),
        "devin" => Some(DEVIN_DEFAULT_BASE_URL),
        _ => None,
    }
}

pub(super) struct PrewarmGuard(PathBuf, String);
impl Drop for PrewarmGuard {
    fn drop(&mut self) {
        lock(&PREWARMING).remove(&(self.0.clone(), self.1.clone()));
    }
}

/// Pré-aquece conexão HTTP, auth JWT (Devin) ou subprocesso ACP (Antigravity) e,
/// quando a conversa já tem sessão do Slim, retoma o motor em segundo plano para
/// eliminar latência fria ao enviar a próxima mensagem.
pub fn prewarm(req: RunRequest) {
    if req.kind != AgentKind::Slim {
        return;
    }
    let provider = req.provider.trim().to_owned();
    let endpoint = prewarm_endpoint_for(&provider);
    let cwd_for_warm = req.cwd.clone();
    let session_for_warm = req.resume.clone();
    let model_for_warm = (!req.model.trim().is_empty()).then(|| req.model.clone());
    let effort_for_warm = (!req.effort.trim().is_empty()).then(|| req.effort.clone());
    let trigger_provider_prewarm = move || {
        slim_cli::prewarm_provider(
            &provider,
            endpoint,
            Some(&cwd_for_warm),
            session_for_warm.as_deref(),
            model_for_warm.as_deref(),
            effort_for_warm.as_deref(),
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
            route(trigger_provider_prewarm);
            return;
        }
        let inserted = lock(&PREWARMING).insert((cwd.clone(), id.clone()));
        if !inserted {
            return;
        }
        route(move || {
            let _guard = PrewarmGuard(cwd, id);
            trigger_provider_prewarm();
            open(req, HostMsg::Prewarm);
        });
    } else {
        route(trigger_provider_prewarm);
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
        _ => None,
    };
    let model = match model.trim() {
        "" => resolved_default?,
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

pub(super) fn can_live_switch_model_with_cmd(
    e: &HostEntry,
    key: &EngineKey,
    config: ConfigStamp,
    has_live_model_cmd: bool,
) -> bool {
    let target_changed =
        e.key.provider != key.provider || e.key.model != key.model || e.key.effort != key.effort;
    let thinking_changed = e.key.thinking != key.thinking;
    let fast_changed = e.key.anthropic_fast != key.anthropic_fast;
    e.key.board == key.board
        && (target_changed || thinking_changed || fast_changed)
        && !e.no_login
        && !keeps_old_key(e)
        && ((e.config == config && !e.stale) || e.jobs > 0 || e.subagents > 0 || e.shell_notes)
        && (!target_changed || has_live_model_cmd)
}

#[cfg(test)]
pub(super) fn can_live_switch_model(e: &HostEntry, key: &EngineKey, config: ConfigStamp) -> bool {
    let has_live_model_cmd = live_model_command(&key.provider, &key.model, &key.effort).is_some();
    can_live_switch_model_with_cmd(e, key, config, has_live_model_cmd)
}
