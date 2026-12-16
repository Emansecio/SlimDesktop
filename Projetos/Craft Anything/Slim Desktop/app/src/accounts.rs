//! Contas do Slim dentro do Slim Desktop: quem está conectado, qual provedor está em uso, o login
//! (navegador ou chave de API) e o catálogo de modelos. O login é o do próprio Slim — o mesmo
//! motor e o mesmo arquivo (`~/.slim/auth.json`) do Slim no terminal; aqui só há a tela.

use slim_cli::TuiRuntimeHandle;
use slim_cli::oauth::{OAuthProvider, OAuthService};
use slim_core::provider::ProviderKind;
use slim_tui::api::{LoginProvider, OpenCodeModelView, UiChannels, UiCommand, UiEvent};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Quanto se espera pelo catálogo ao vivo antes de desistir.
const CATALOG_TIMEOUT: Duration = Duration::from_secs(20);
/// Lista de modelos da conta Anthropic (o Slim não tem catálogo dela; o app consulta direto).
const ANTHROPIC_MODELS_URL: &str = "https://api.anthropic.com/v1/models?limit=1000";
/// Maior resposta aceita da lista da Anthropic.
const MAX_ANTHROPIC_CATALOG: u64 = 1024 * 1024;
/// TTL de frescor do cache em disco do catálogo Anthropic (6 horas).
const ANTHROPIC_CACHE_TTL: Duration = Duration::from_secs(6 * 3600);
/// Modelos da Anthropic mostrados antes (ou no lugar) da consulta ao vivo: (id, nome).
const ANTHROPIC_BUNDLED: [(&str, &str); 5] = [
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
    ("claude-fable-5-2", "Claude Fable 5.2"),
    ("claude-sonnet-4-6", "Claude Sonnet 4.6"),
];
/// Por quanto tempo a linha recém-conectada fica destacada.
pub const PULSE: Duration = Duration::from_millis(1600);

/// Identificadores típicos de modelos rápidos/leves para tarefas auxiliares (título, commit, swarm).
pub fn is_fast_model_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    [
        "haiku", "luna", "mini", "flash", "nano", "lite", "small", "fast",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Entra pelo navegador (assinatura ou conta).
    Browser,
    /// Cola uma chave de API.
    ApiKey,
}

pub struct Meta {
    pub login: LoginProvider,
    pub kind: ProviderKind,
    pub name: &'static str,
    /// O que a conta dá acesso, em poucas palavras.
    pub plan: &'static str,
    pub method: Method,
    /// Login OAuth guardado pelo Slim (os demais guardam chave).
    pub oauth: Option<OAuthProvider>,
    /// Nome do provedor no arquivo de login do Slim.
    pub store_key: &'static str,
    /// Arquivo do logo em assets/logos; sem logo, a interface usa a marca padrão.
    pub logo: Option<&'static str>,
    /// Tem lista de modelos que dá para recarregar.
    pub catalog: bool,
}

/// Na mesma ordem do `/login` do Slim.
pub const PROVIDERS: [Meta; 11] = [
    Meta {
        login: LoginProvider::Anthropic,
        kind: ProviderKind::Anthropic,
        name: "Anthropic",
        plan: "Claude Pro ou Max",
        method: Method::Browser,
        oauth: Some(OAuthProvider::Anthropic),
        store_key: "anthropic",
        logo: Some("anthropic"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::OpenAiCodex,
        kind: ProviderKind::OpenAiCodex,
        name: "OpenAI Codex",
        plan: "ChatGPT Plus ou Pro",
        method: Method::Browser,
        oauth: Some(OAuthProvider::OpenAiCodex),
        store_key: "openai-codex",
        logo: Some("openai"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::OpenCodeGo,
        kind: ProviderKind::OpenCodeGo,
        name: "OpenCode Go",
        plan: "Chave de API",
        method: Method::ApiKey,
        oauth: None,
        store_key: "opencode-go",
        logo: Some("opencode"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::OpenCodeZen,
        kind: ProviderKind::OpenCodeZen,
        name: "OpenCode Zen",
        plan: "Chave de API (há modelos gratuitos)",
        method: Method::ApiKey,
        oauth: None,
        store_key: "opencode-zen",
        logo: Some("opencode"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::ClinePass,
        kind: ProviderKind::ClinePass,
        name: "ClinePass",
        plan: "Chave de API",
        method: Method::ApiKey,
        oauth: None,
        store_key: "clinepass",
        logo: Some("cline"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::CommandCode,
        kind: ProviderKind::CommandCode,
        name: "Command Code",
        plan: "Chave de API",
        method: Method::ApiKey,
        oauth: None,
        store_key: "command-code",
        logo: Some("commandcode"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::Xai,
        kind: ProviderKind::Xai,
        name: "xAI",
        plan: "Assinatura Grok ou X",
        method: Method::Browser,
        oauth: Some(OAuthProvider::Xai),
        store_key: "xai",
        logo: Some("xai"),
        catalog: false,
    },
    Meta {
        login: LoginProvider::OpenDesign,
        kind: ProviderKind::OpenDesign,
        name: "Open Design",
        plan: "Chave de API",
        method: Method::ApiKey,
        oauth: None,
        store_key: "open-design",
        logo: None,
        catalog: true,
    },
    Meta {
        login: LoginProvider::Devin,
        kind: ProviderKind::Devin,
        name: "Devin",
        plan: "Conta da Cognition",
        method: Method::Browser,
        oauth: None,
        store_key: "devin",
        logo: Some("devin"),
        catalog: true,
    },
    Meta {
        login: LoginProvider::AntigravityCli,
        kind: ProviderKind::AntigravityCli,
        name: "Antigravity CLI",
        plan: "Conta Google (agy acp)",
        method: Method::Browser,
        oauth: Some(OAuthProvider::AntigravityCli),
        store_key: "antigravity-cli",
        logo: None,
        catalog: true,
    },
    Meta {
        login: LoginProvider::QoderCli,
        kind: ProviderKind::QoderCli,
        name: "Qoder CLI",
        plan: "Conta Qoder (qodercli ACP)",
        method: Method::Browser,
        oauth: None,
        store_key: "qoder-cli",
        logo: None,
        catalog: true,
    },
];

pub fn index(p: LoginProvider) -> usize {
    PROVIDERS
        .iter()
        .position(|m| m.login == p)
        .expect("todo provedor do Slim está na tabela")
}

pub fn meta(p: LoginProvider) -> &'static Meta {
    &PROVIDERS[index(p)]
}

/// Provedor pelo nome guardado no projeto (o mesmo do arquivo de login do Slim).
pub fn by_key(key: &str) -> Option<LoginProvider> {
    PROVIDERS
        .iter()
        .find(|m| m.store_key == key)
        .map(|m| m.login)
}

fn acp_model_from_parts(id: String, name: String, context_tokens: u64, levels: &[String]) -> Model {
    Model {
        id,
        name,
        context_tokens,
        efforts: levels.iter().filter_map(|l| static_effort(l)).collect(),
    }
}

fn source_from_catalog(source: slim_cli::command_code_catalog::CatalogSource) -> Source {
    match source {
        slim_cli::command_code_catalog::CatalogSource::Live => Source::Live,
        slim_cli::command_code_catalog::CatalogSource::Cache => Source::Cache,
        slim_cli::command_code_catalog::CatalogSource::Fallback => Source::Bundled,
    }
}

fn antigravity_models_from_snap(
    snap: slim_cli::antigravity_catalog::AntigravityCatalogSnapshot,
) -> (Vec<Model>, Source) {
    let models = snap
        .models
        .into_iter()
        .map(|m| acp_model_from_parts(m.id, m.display_name, m.context_window, &m.reasoning_levels))
        .collect();
    (models, source_from_catalog(snap.source))
}

fn qoder_models_from_snap(
    snap: slim_cli::qoder_catalog::QoderCatalogSnapshot,
) -> (Vec<Model>, Source) {
    let models = snap
        .models
        .into_iter()
        .map(|m| acp_model_from_parts(m.id, m.display_name, m.context_window, &m.reasoning_levels))
        .collect();
    (models, source_from_catalog(snap.source))
}

/// Modelos compostos do modo Fusion no Devin (`fusion-*`): removidos do catálogo e migrados.
pub fn is_fusion_model_id(id: &str) -> bool {
    id.trim()
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"fusion-"))
}

pub fn is_fusion_model(id: &str, name: &str) -> bool {
    if is_fusion_model_id(id) {
        return true;
    }
    let trimmed = name.trim();
    trimmed
        .as_bytes()
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"fusion"))
        && trimmed
            .as_bytes()
            .get(6)
            .is_none_or(|b| !b.is_ascii_alphanumeric())
}

fn devin_models_from_snap(
    snap: slim_cli::devin_catalog::DevinCatalogSnapshot,
) -> (Vec<Model>, Source) {
    let source = match snap.source {
        slim_cli::devin_catalog::CatalogSource::Live => Source::Live,
        slim_cli::devin_catalog::CatalogSource::Cache => Source::Cache,
        slim_cli::devin_catalog::CatalogSource::Fallback => Source::Bundled,
    };
    let models = snap
        .models
        .into_iter()
        .filter(|m| !is_fusion_model(&m.id, &m.name))
        .map(|m| Model {
            id: m.id,
            name: m.name,
            context_tokens: m.context_window,
            efforts: m
                .effort_routes
                .iter()
                .filter_map(|(route, _)| {
                    slim_tui::api::ReasoningEffort::parse(route).map(|e| e.id())
                })
                .collect(),
        })
        .collect();
    (models, source)
}

/// Lista que vem com o app, para o provedor ter modelos à mostra mesmo sem consulta ao vivo:
/// a da Anthropic (o Slim não tem catálogo dela) e as embutidas no Slim para Codex e xAI.
fn bundled(p: LoginProvider) -> Option<Catalog> {
    bundled_with_cache(p, true)
}

fn bundled_with_cache(p: LoginProvider, allow_disk_cache: bool) -> Option<Catalog> {
    use slim_core::provider as sp;
    macro_rules! map_builtin {
        ($list:expr) => {
            $list
                .iter()
                .map(|m| Model {
                    id: m.id.into(),
                    name: m.name.into(),
                    context_tokens: m.context_window,
                    efforts: m.reasoning_levels.to_vec(),
                })
                .collect()
        };
    }
    let models: Vec<Model> = match p {
        LoginProvider::Anthropic => ANTHROPIC_BUNDLED
            .iter()
            .map(|(id, name)| Model {
                id: (*id).into(),
                name: (*name).into(),
                context_tokens: sp::claude_context_window(id).unwrap_or(0),
                efforts: sp::claude_reasoning_levels(id).to_vec(),
            })
            .collect(),
        LoginProvider::OpenAiCodex => map_builtin!(sp::codex_models()),
        LoginProvider::Xai => map_builtin!(sp::xai_models()),
        LoginProvider::AntigravityCli => {
            if allow_disk_cache
                && let Ok(cat) = slim_cli::antigravity_catalog::AntigravityCatalog::production()
            {
                let (models, source) = antigravity_models_from_snap(cat.load_or_fallback());
                return Some(Catalog { models, source });
            }
            sp::antigravity_models()
                .iter()
                .map(|m| Model {
                    id: m.id.into(),
                    name: m.display_name.into(),
                    context_tokens: m.context_window,
                    efforts: m.reasoning_levels.to_vec(),
                })
                .collect()
        }
        LoginProvider::QoderCli => {
            if allow_disk_cache && let Ok(cat) = slim_cli::qoder_catalog::QoderCatalog::production()
            {
                let (models, source) = qoder_models_from_snap(cat.load_or_fallback());
                return Some(Catalog { models, source });
            }
            sp::qoder_models()
                .iter()
                .map(|m| Model {
                    id: m.id.into(),
                    name: m.display_name.into(),
                    context_tokens: m.context_window,
                    efforts: m.reasoning_levels.to_vec(),
                })
                .collect()
        }
        _ => return None,
    };
    Some(Catalog {
        models,
        source: Source::Bundled,
    })
}

/// Lê a resposta de `GET /v1/models` da Anthropic: `data[]` com `id` e `display_name`.
fn parse_anthropic_models(bytes: &[u8]) -> Result<Vec<Model>, String> {
    let v: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "a resposta da Anthropic não é JSON".to_string())?;
    let data = v
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| "a resposta da Anthropic não tem a lista de modelos".to_string())?;
    let models: Vec<Model> = data
        .iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let name = m
                .get("display_name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .trim();
            Some(Model {
                id: id.into(),
                name: name.into(),
                context_tokens: slim_core::provider::claude_context_window(id).unwrap_or(0),
                efforts: slim_core::provider::claude_reasoning_levels(id).to_vec(),
            })
        })
        .collect();
    if models.is_empty() {
        Err("a Anthropic devolveu a lista vazia".into())
    } else {
        Ok(models)
    }
}

const ANTHROPIC_CATALOG_SCOPE: &str = "anthropic-default";

fn anthropic_http_client() -> Result<reqwest::Client, String> {
    slim_core::provider::shared_http_client(slim_core::provider::PRODUCTION_CONNECT_TIMEOUT)
        .map_err(|e| format!("{e:?}"))
}

fn response_etag(res: &reqwest::Response) -> Option<String> {
    res.headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

fn anthropic_cache_path() -> Option<PathBuf> {
    Some(
        crate::util::home_dir()?
            .join(".slim")
            .join("cache")
            .join("anthropic-models.json"),
    )
}

/// Lê o catálogo em disco (preferindo a tabela `http_catalogs` do SQLite WAL L4,
/// com fallback para o JSON legado); retorna `(modelos, fresco)`.
fn load_anthropic_disk_cache() -> Option<(Vec<Model>, bool)> {
    if let Some(db) = slim_core::cache_db::CacheDb::default_shared()
        && let Some(stored) = db.get_catalog(ANTHROPIC_MODELS_URL, ANTHROPIC_CATALOG_SCOPE)
        && stored.body.len() as u64 <= MAX_ANTHROPIC_CATALOG
        && let Ok(models) = parse_anthropic_models(&stored.body)
    {
        let fresh = (crate::store::now_ms() / 1000).saturating_sub(stored.fetched_at)
            < ANTHROPIC_CACHE_TTL.as_secs();
        return Some((models, fresh));
    }
    let path = anthropic_cache_path()?;
    let meta = std::fs::metadata(&path).ok()?;
    if meta.len() > MAX_ANTHROPIC_CATALOG {
        return None;
    }
    let fresh = meta
        .modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < ANTHROPIC_CACHE_TTL);
    let bytes = std::fs::read(&path).ok()?;
    let models = parse_anthropic_models(&bytes).ok()?;
    Some((models, fresh))
}

fn save_anthropic_disk_cache(bytes: &[u8], etag: Option<&str>) {
    if let Some(db) = slim_core::cache_db::CacheDb::default_shared() {
        db.put_catalog(ANTHROPIC_MODELS_URL, ANTHROPIC_CATALOG_SCOPE, etag, bytes);
    }
    let Some(path) = anthropic_cache_path() else {
        return;
    };
    let _ = crate::store::write_atomic(&path, bytes);
}

fn clear_anthropic_disk_cache() {
    if let Some(db) = slim_core::cache_db::CacheDb::default_shared() {
        db.delete_catalog(ANTHROPIC_MODELS_URL, None);
    }
    if let Some(path) = anthropic_cache_path() {
        let _ = std::fs::remove_file(path);
    }
}

async fn fresh_oauth_credential(
    provider: OAuthProvider,
    missing: &str,
    renew_prefix: &str,
) -> Result<(String, String, u64, Option<String>), String> {
    let service = OAuthService::production().map_err(|e| e.to_string())?;
    let stored = service
        .credential(provider)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| missing.to_string())?;
    let fresh = service
        .fresh_credential(provider, stored)
        .await
        .map_err(|e| {
            if renew_prefix.is_empty() {
                e.to_string()
            } else {
                format!("{renew_prefix}: {e}")
            }
        });
    service.shutdown().await;
    let c = fresh?.credential;
    Ok((c.access, c.refresh, c.expires, c.account_id))
}

/// Consulta ao vivo os modelos da conta Anthropic com o login guardado pelo Slim. Roda fora
/// da tela no runtime Tokio compartilhado, reutiliza o pool HTTP/2 global e revalida via
/// `If-None-Match` (`304 Not Modified`) quando há `ETag` no SQLite WAL.
fn fetch_anthropic_models() -> Result<Vec<Model>, String> {
    let credential = slim_cli::resolve_provider_credential(ProviderKind::Anthropic)
        .map_err(|e| format!("não consegui ler o login: {e}"))?
        .ok_or_else(|| "não há login da Anthropic guardado".to_string())?;
    let client = anthropic_http_client()?;
    let runtime = slim_cli::shared_runtime()?;
    let cached = slim_core::cache_db::CacheDb::default_shared()
        .and_then(|db| db.get_catalog(ANTHROPIC_MODELS_URL, ANTHROPIC_CATALOG_SCOPE));
    enum FetchOutcome {
        NotModified(Vec<Model>, Option<String>),
        Fresh(Vec<Model>, Vec<u8>, Option<String>),
    }
    let outcome = runtime.block_on(async move {
        tokio::time::timeout(Duration::from_secs(25), async move {
            // O token da assinatura vence em horas: renova como o Slim faz antes de cada uso (e
            // guarda o novo no mesmo arquivo de login).
            let access = if credential.oauth {
                fresh_oauth_credential(
                    OAuthProvider::Anthropic,
                    "não há login da Anthropic guardado",
                    "não consegui renovar o login",
                )
                .await?
                .0
            } else {
                credential.access
            };
            let mut request = client
                .get(ANTHROPIC_MODELS_URL)
                .header("anthropic-version", "2023-06-01")
                .timeout(Duration::from_secs(20));
            if let Some(etag) = cached.as_ref().and_then(|c| c.etag.as_deref()) {
                request = request.header("if-none-match", etag);
            }
            // Login da assinatura (OAuth) vai como Bearer com o beta do OAuth; chave de API, no cabeçalho dela.
            let request = if credential.oauth {
                request
                    .bearer_auth(&access)
                    .header("anthropic-beta", "oauth-2025-04-20")
            } else {
                request.header("x-api-key", &access)
            };
            let mut response = request
                .send()
                .await
                .map_err(|e| format!("sem resposta da Anthropic: {}", e.without_url()))?;
            if response.status() == reqwest::StatusCode::NOT_MODIFIED
                && let Some(prev) = cached
                && let Ok(models) = parse_anthropic_models(&prev.body)
            {
                let new_etag = response_etag(&response).or(prev.etag);
                return Ok(FetchOutcome::NotModified(models, new_etag));
            }
            if !response.status().is_success() {
                return Err(format!(
                    "a Anthropic recusou a consulta ({})",
                    response.status().as_u16()
                ));
            }
            let etag = response_etag(&response);
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| {
                format!("a resposta da Anthropic parou no meio: {}", e.without_url())
            })? {
                if (bytes.len() + chunk.len()) as u64 > MAX_ANTHROPIC_CATALOG {
                    return Err("a lista da Anthropic passou do tamanho aceito".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            let models = parse_anthropic_models(&bytes)?;
            Ok(FetchOutcome::Fresh(models, bytes, etag))
        })
        .await
        .map_err(|_| "tempo esgotado ao consultar os modelos da Anthropic".to_string())?
    })?;
    // Persist SQLite & atomic disk writes outside `runtime.block_on` (`CP-B1`).
    match outcome {
        FetchOutcome::NotModified(models, etag) => {
            if let Some(db) = slim_core::cache_db::CacheDb::default_shared() {
                db.touch_catalog(
                    ANTHROPIC_MODELS_URL,
                    ANTHROPIC_CATALOG_SCOPE,
                    etag.as_deref(),
                );
            }
            slim_core::cache_db::record_catalog_304_hit();
            Ok(models)
        }
        FetchOutcome::Fresh(models, bytes, etag) => {
            save_anthropic_disk_cache(&bytes, etag.as_deref());
            Ok(models)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Pedido enviado ao Slim; ainda sem endereço de login.
    Starting,
    /// O navegador foi aberto neste endereço; `code` é o código a digitar, quando há.
    Browser { url: String, code: Option<String> },
    /// Guardando a chave de API.
    Saving,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    pub provider: LoginProvider,
    pub stage: Stage,
    /// Última mensagem de andamento do Slim.
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Live,
    Cache,
    Bundled,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Live => "atualizado agora",
            Source::Cache => "da última consulta",
            Source::Bundled => "lista embutida",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub context_tokens: u64,
    /// Níveis de esforço que o modelo aceita (ids do Slim); vazio = o modelo não tem esse ajuste
    /// (como no Slim: sem nível confirmado, nada é enviado).
    pub efforts: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub source: Source,
}

type CatalogFetchMsg = (LoginProvider, u64, Result<Vec<Model>, String>);
type FetchedPair = (Sender<CatalogFetchMsg>, Receiver<CatalogFetchMsg>);

enum AgyLoginEvent {
    Progress(String),
    AuthUrl(String),
    Done(Result<(), String>),
}

struct AgyLoginTask {
    cancel_tx: tokio::sync::watch::Sender<bool>,
    code_tx: Option<tokio::sync::oneshot::Sender<String>>,
    events_rx: Receiver<AgyLoginEvent>,
}

enum QoderLoginEvent {
    Progress(String),
    Done(Result<(), String>),
}

struct QoderLoginTask {
    cancel_tx: tokio::sync::watch::Sender<bool>,
    events_rx: Receiver<QoderLoginEvent>,
}

fn static_effort(s: &str) -> Option<&'static str> {
    match s {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "xhigh" => Some("xhigh"),
        "max" => Some("max"),
        _ => None,
    }
}

fn fetch_antigravity_models() -> Result<Vec<Model>, String> {
    let rt = slim_cli::shared_runtime().map_err(|e| format!("{e:?}"))?;
    let snap = rt.block_on(async move {
        let (access, refresh, expires_ms, account_id) = fresh_oauth_credential(
            OAuthProvider::AntigravityCli,
            "login do Antigravity CLI não encontrado",
            "",
        )
        .await?;
        let cred = slim_core::provider::AgyCredential {
            access,
            refresh,
            expires_ms,
            email: account_id.clone(),
            account_id,
        };
        let cat = slim_cli::antigravity_catalog::AntigravityCatalog::production()
            .map_err(|e| format!("{e:?}"))?;
        cat.refresh(&cred).await.map_err(|e| format!("{e:?}"))
    })?;
    Ok(antigravity_models_from_snap(snap).0)
}

fn fetch_qoder_models() -> Result<Vec<Model>, String> {
    let pat = slim_cli::resolve_provider_credential(ProviderKind::QoderCli)
        .ok()
        .flatten()
        .map(|c| c.access)
        .filter(|t| !t.trim().is_empty() && t != slim_core::provider::QODER_LOCAL_CLI_SENTINEL);
    let rt = slim_cli::shared_runtime().map_err(|e| format!("{e:?}"))?;
    let snap = rt.block_on(async move {
        let cat =
            slim_cli::qoder_catalog::QoderCatalog::production().map_err(|e| format!("{e:?}"))?;
        cat.refresh(pat.as_deref())
            .await
            .map_err(|e| format!("{e:?}"))
    })?;
    Ok(qoder_models_from_snap(snap).0)
}

struct RuntimeSlot {
    // Field order matters: drop `channels` (closing `UiCommand` sender) BEFORE joining `_handle`.
    channels: UiChannels,
    _handle: Option<TuiRuntimeHandle>,
}

const PROVIDER_COUNT: usize = PROVIDERS.len();

pub struct Accounts {
    pub connected: [bool; PROVIDER_COUNT],
    /// Provedor que o Slim usa nas conversas.
    pub active: Option<LoginProvider>,
    pub flow: Option<Flow>,
    /// Formulário de chave aberto: provedor e o que foi digitado.
    pub key_form: Option<(LoginProvider, String)>,
    /// Último erro, mostrado na linha do provedor.
    pub error: Option<(LoginProvider, String)>,
    pub catalogs: [Option<Catalog>; PROVIDER_COUNT],
    /// Catálogo sendo consultado ao vivo, e desde quando.
    pub loading: Option<(LoginProvider, Instant)>,
    /// Modelo que o Slim usa quando o projeto não escolhe um.
    pub default_model: Option<String>,
    /// Linha recém-conectada (destaque passageiro).
    pub pulse: Option<(LoginProvider, Instant)>,
    /// Avisos para a tela: (deu certo, texto).
    pub notices: Vec<(bool, String)>,
    /// Falha geral (motor ou arquivo de login), mostrada no topo da tela.
    pub trouble: Option<String>,
    /// O login pelo navegador terminou: a janela do Slim Desktop deve voltar para a frente.
    pub call_back: bool,
    status_loaded: bool,
    /// Catálogos já pedidos nesta abertura (para não repetir o pedido a cada quadro).
    catalog_tried: [bool; PROVIDER_COUNT],
    /// Provedor em uso autenticado só por variável de ambiente (sem entrada ativa em `auth.json`).
    env_active: Option<LoginProvider>,
    /// Provedor selecionado em memória via `use_provider_for_run` (`PL-3`).
    run_override: Option<LoginProvider>,
    /// Geração por provedor para descartar respostas obsoletas de consultas ao vivo (`PL-6`).
    fetch_gen: [u64; PROVIDER_COUNT],
    /// Sem tocar no login de verdade nem iniciar o motor (testes e fotos de conferência).
    pub offline: bool,
    #[cfg(test)]
    skip_runtime_for_test: bool,
    runtime: Option<RuntimeSlot>,
    runtime_spawning: Option<Receiver<Result<RuntimeSlot, String>>>,
    pending_commands: Vec<UiCommand>,
    service: Option<OAuthService>,
    /// Respostas das consultas feitas pelo próprio app (Anthropic e Antigravity CLI).
    fetched: FetchedPair,
    agy_login: Option<AgyLoginTask>,
    qoder_login: Option<QoderLoginTask>,
    qoder_probe_rx: Option<Receiver<bool>>,
    qoder_cli_logged_in: bool,
    qoder_disconnected_locally: bool,
}

fn accounts_workspace_path() -> PathBuf {
    crate::store::data_dir().join("accounts-workspace")
}

fn prepare_accounts_workspace(workspace: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(workspace) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("Pasta de trabalho de contas não pode ser link simbólico.".into());
            }
            if !meta.is_dir() {
                return Err("Pasta de trabalho de contas não é um diretório.".into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = workspace.parent() {
                std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                if let Err(err) = std::fs::DirBuilder::new().mode(0o700).create(workspace)
                    && err.kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(err.to_string());
                }
            }
            #[cfg(not(unix))]
            {
                if let Err(err) = std::fs::create_dir(workspace)
                    && err.kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(err.to_string());
                }
            }
        }
        Err(e) => return Err(e.to_string()),
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = std::fs::symlink_metadata(workspace).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            return Err("Pasta de trabalho de contas não pode ser link simbólico.".into());
        }
        if !meta.is_dir() {
            return Err("Pasta de trabalho de contas não é um diretório.".into());
        }
        // SAFETY: `geteuid()` é sempre segura de chamar no Unix.
        let uid = unsafe { libc::geteuid() };
        if meta.uid() != uid {
            return Err(format!(
                "Pasta de trabalho de contas pertence a outro usuário (uid {}).",
                meta.uid()
            ));
        }
        if (meta.mode() & 0o777) != 0o700 {
            std::fs::set_permissions(workspace, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

impl Accounts {
    pub fn new(offline: bool) -> Self {
        let mut catalogs =
            std::array::from_fn(|i| bundled_with_cache(PROVIDERS[i].login, !offline));
        let mut catalog_tried = [false; PROVIDER_COUNT];
        if !offline && let Some((models, fresh)) = load_anthropic_disk_cache() {
            let i = index(LoginProvider::Anthropic);
            catalogs[i] = Some(Catalog {
                models,
                source: Source::Cache,
            });
            catalog_tried[i] = fresh;
        }
        if !offline && let Ok(cat) = slim_cli::devin_catalog::DevinCatalog::production() {
            let snap = cat.load_or_fallback();
            if snap.source != slim_cli::devin_catalog::CatalogSource::Fallback {
                let fresh = cat.cache_is_fresh(Duration::from_secs(6 * 60 * 60));
                let (models, source) = devin_models_from_snap(snap);
                if !models.is_empty() {
                    let i = index(LoginProvider::Devin);
                    catalogs[i] = Some(Catalog { models, source });
                    catalog_tried[i] = fresh;
                }
            }
        }
        Accounts {
            connected: [false; PROVIDER_COUNT],
            active: None,
            flow: None,
            key_form: None,
            error: None,
            catalogs,
            loading: None,
            default_model: None,
            pulse: None,
            notices: Vec::new(),
            trouble: None,
            call_back: false,
            status_loaded: false,
            catalog_tried,
            env_active: None,
            run_override: None,
            fetch_gen: [0; PROVIDER_COUNT],
            offline,
            #[cfg(test)]
            skip_runtime_for_test: false,
            runtime: None,
            runtime_spawning: None,
            pending_commands: Vec::new(),
            service: None,
            fetched: channel(),
            agy_login: None,
            qoder_login: None,
            qoder_probe_rx: None,
            qoder_cli_logged_in: false,
            qoder_disconnected_locally: false,
        }
    }

    /// Estado de exemplo para as fotos de conferência: nada vem do login de verdade.
    pub fn demo(view: &str) -> Self {
        let mut a = Accounts::new(true);
        a.status_loaded = true;
        for p in [
            LoginProvider::Anthropic,
            LoginProvider::OpenAiCodex,
            LoginProvider::OpenCodeGo,
        ] {
            a.connected[index(p)] = true;
        }
        a.active = Some(LoginProvider::OpenAiCodex);
        a.default_model = Some("gpt-5.6-sol".into());
        let model = |id: &str, name: &str, ctx| Model {
            id: id.into(),
            name: name.into(),
            context_tokens: ctx,
            efforts: vec!["low", "medium", "high", "xhigh", "max"],
        };
        a.catalogs[index(LoginProvider::OpenAiCodex)] = Some(Catalog {
            models: vec![
                model("gpt-5.6-sol", "GPT-5.6 Sol", 400_000),
                model("gpt-5.6-terra", "GPT-5.6 Terra", 400_000),
                model("gpt-5.6-luna", "GPT-5.6 Luna", 272_000),
            ],
            source: Source::Live,
        });
        match view {
            "providers-login" => {
                a.flow = Some(Flow {
                    provider: LoginProvider::Xai,
                    stage: Stage::Browser {
                        url: "https://accounts.x.ai/oauth2/auth?client_id=…".into(),
                        code: Some("WXYZ-1234".into()),
                    },
                    note: "Aguardando a confirmação no navegador".into(),
                });
            }
            "providers-key" => {
                a.key_form = Some((LoginProvider::ClinePass, String::new()));
                a.error = Some((
                    LoginProvider::ClinePass,
                    "A chave não foi aceita pelo provedor.".into(),
                ));
            }
            "providers-loading" => a.loading = Some((LoginProvider::OpenAiCodex, Instant::now())),
            _ => {}
        }
        a
    }

    pub fn is_connected(&self, p: LoginProvider) -> bool {
        self.connected[index(p)]
    }

    pub fn catalog(&self, p: LoginProvider) -> Option<&Catalog> {
        self.catalogs[index(p)].as_ref()
    }

    /// Há algo em andamento que muda sozinho (login, catálogo, destaque): a tela precisa redesenhar.
    pub fn busy(&self) -> bool {
        self.flow.is_some()
            || self.loading.is_some()
            || self.runtime_spawning.is_some()
            || self.pulse.is_some_and(|(_, t)| t.elapsed() < PULSE)
    }

    fn service(&mut self) -> Result<&OAuthService, String> {
        if self.service.is_none() {
            self.service = Some(OAuthService::production().map_err(|e| e.to_string())?);
        }
        Ok(self.service.as_ref().expect("criado acima"))
    }

    /// Lê do arquivo de login do Slim quem está conectado e qual provedor está em uso em uma única leitura (`PL-B4`).
    pub fn refresh_status(&mut self) {
        self.status_loaded = true;
        if self.offline {
            return;
        }
        self.trouble = None;
        match slim_cli::load_auth_snapshot() {
            Ok(snapshot) => {
                for (i, m) in PROVIDERS.iter().enumerate() {
                    match snapshot.resolve_provider_credential(m.kind) {
                        Ok(found) => self.connected[i] = found.is_some(),
                        Err(e) => {
                            self.connected[i] = false;
                            self.trouble = Some(format!("Não consegui ler o login do Slim: {e}"));
                        }
                    }
                }
                if let Some(p) = self.env_active
                    && !self.connected[index(p)]
                {
                    self.env_active = None;
                }
                if let Some(p) = self.run_override
                    && !self.connected[index(p)]
                {
                    self.run_override = None;
                }
                self.active = self.env_active.or(self.run_override).or_else(|| {
                    snapshot
                        .active_provider_key()
                        .and_then(|k| PROVIDERS.iter().find(|m| m.store_key == k))
                        .map(|m| m.login)
                        .filter(|p| self.connected[index(*p)])
                });
                let qoder_idx = index(LoginProvider::QoderCli);
                if self.connected[qoder_idx] {
                    self.qoder_disconnected_locally = false;
                } else if self.qoder_cli_logged_in && !self.qoder_disconnected_locally {
                    self.connected[qoder_idx] = true;
                } else if !self.qoder_disconnected_locally && self.qoder_probe_rx.is_none() {
                    let isolated_auth_test = {
                        #[cfg(test)]
                        {
                            self.skip_runtime_for_test
                                || (std::env::var_os("SLIM_AUTH_FILE").is_some()
                                    && std::env::var_os("SLIM_QODER_CLI_PATH").is_none())
                        }
                        #[cfg(not(test))]
                        {
                            std::env::var_os("SLIM_AUTH_FILE").is_some()
                                && std::env::var_os("SLIM_QODER_CLI_PATH").is_none()
                        }
                    };
                    if !isolated_auth_test {
                        let (tx, rx) = channel();
                        self.qoder_probe_rx = Some(rx);
                        if std::thread::Builder::new()
                            .name("probe-qoder-cli".into())
                            .spawn(move || {
                                let logged_in =
                                    slim_core::provider::probe_qoder_cli_status_cached()
                                        .is_ok_and(|s| s.logged_in);
                                let _ = tx.send(logged_in);
                                crate::agent::wake();
                            })
                            .is_err()
                        {
                            self.qoder_probe_rx = None;
                        }
                    }
                }
            }
            Err(e) => {
                self.connected = [false; PROVIDER_COUNT];
                self.env_active = None;
                self.run_override = None;
                self.active = None;
                self.trouble = Some(format!("Não consegui ler o login do Slim: {e}"));
            }
        }
    }

    /// Primeira leitura do estado, na primeira vez em que alguma tela precisa dele.
    pub fn ensure_status(&mut self) {
        if !self.status_loaded {
            self.refresh_status();
        }
    }

    #[cfg(test)]
    pub fn is_status_loaded(&self) -> bool {
        self.status_loaded
    }

    #[cfg(test)]
    pub fn reset_status_loaded_for_test(&mut self) {
        self.status_loaded = false;
    }

    #[cfg(test)]
    fn install_mock_runtime_for_test(&mut self) -> (Sender<UiEvent>, Receiver<UiCommand>) {
        let (commands, cmds_rx) = channel();
        let (ctrl_tx, events) = channel();
        let (_data_tx, events_data) = channel();
        let wake = slim_tui::api::WakeSignal::new().unwrap();
        let lane_space = slim_tui::api::WakeSignal::new().unwrap();
        self.runtime = Some(RuntimeSlot {
            _handle: None,
            channels: UiChannels {
                commands,
                wake,
                lane_space,
                events,
                events_data,
            },
        });
        (ctrl_tx, cmds_rx)
    }

    fn runtime_args(&self) -> Vec<String> {
        match self.env_active {
            Some(p) => vec!["--provider".into(), meta(p).store_key.into()],
            None => Vec::new(),
        }
    }

    fn ensure_runtime(&mut self) -> bool {
        if self.offline {
            return false;
        }
        #[cfg(test)]
        if self.skip_runtime_for_test {
            return false;
        }
        if self.runtime.is_some() || self.runtime_spawning.is_some() {
            return true;
        }
        // O motor precisa de uma pasta de trabalho; roda em background sem MCP ou LSP (`PL-B1`).
        let workspace = accounts_workspace_path();
        let args = self.runtime_args();
        let (tx, rx) = channel();
        let started = std::thread::Builder::new()
            .name("slim-accounts-runtime".into())
            .spawn(move || {
                let res = prepare_accounts_workspace(&workspace)
                    .and_then(|()| {
                        let extras = slim_cli::EmbeddedRuntimeExtras {
                            external_code_intelligence_managed: true,
                            shared_code_intelligence: None,
                            disable_subagents: true,
                            disable_mcp: true,
                            ..Default::default()
                        };
                        slim_cli::spawn_embedded_runtime_deferred_with_extras(
                            args, workspace, extras,
                        )
                        .map_err(|e| e.to_string())
                    })
                    .map(|rt| RuntimeSlot {
                        channels: rt.1,
                        _handle: Some(rt.0),
                    });
                let _ = tx.send(res);
                crate::agent::wake();
            });
        match started {
            Ok(_) => {
                self.runtime_spawning = Some(rx);
                true
            }
            Err(e) => {
                self.trouble = Some(format!("O motor do Slim não iniciou: {e}"));
                false
            }
        }
    }

    fn send(&mut self, command: UiCommand) -> bool {
        if let Some(rt) = &self.runtime {
            return rt.channels.commands.send(command).is_ok();
        }
        if self.ensure_runtime() {
            self.pending_commands.push(command);
            return true;
        }
        false
    }

    /// Depois de mexer no arquivo de login por fora do motor: ele relê tudo ao reabrir.
    fn restart_runtime(&mut self) {
        self.pending_commands.clear();
        let old = self.runtime.take();
        let had_runtime = self.runtime_spawning.take().is_some() | old.is_some();
        if had_runtime {
            if self.flow.as_ref().is_some_and(|f| {
                !matches!(
                    f.provider,
                    LoginProvider::AntigravityCli | LoginProvider::QoderCli
                )
            }) {
                if let Some(flow) = self.flow.take()
                    && matches!(flow.stage, Stage::Starting | Stage::Browser { .. })
                    && let Some(old_rt) = old.as_ref()
                {
                    let _ = old_rt.channels.commands.send(UiCommand::CancelLogin);
                }
                self.key_form = None;
            }
            if let Some((p, _)) = self.loading
                && !matches!(
                    p,
                    LoginProvider::Anthropic
                        | LoginProvider::AntigravityCli
                        | LoginProvider::QoderCli
                )
            {
                self.loading = None;
                if self.lacks_account_list(p) {
                    self.catalog_tried[index(p)] = false;
                }
            }
            if let Some(old) = old {
                let _ = std::thread::Builder::new()
                    .name("slim-accounts-drop".into())
                    .spawn(move || drop(old));
            }
        }
        self.refresh_status();
    }

    fn send_or_fail(&mut self, p: LoginProvider, command: UiCommand) {
        if !self.offline && !self.send(command) {
            self.fail(p, "O motor do Slim não está disponível.".into());
        }
    }

    /// Botão "Conectar": abre o navegador ou o campo da chave, conforme o provedor.
    pub fn connect(&mut self, p: LoginProvider) {
        self.cancel();
        self.error = None;
        match meta(p).method {
            Method::ApiKey => self.key_form = Some((p, String::new())),
            Method::Browser if p == LoginProvider::AntigravityCli => {
                self.flow = Some(Flow {
                    provider: p,
                    stage: Stage::Starting,
                    note: "Preparando o Antigravity CLI (agy)…".into(),
                });
                if !self.offline {
                    self.start_antigravity_login();
                }
            }
            Method::Browser if p == LoginProvider::QoderCli => {
                self.qoder_disconnected_locally = false;
                self.flow = Some(Flow {
                    provider: p,
                    stage: Stage::Starting,
                    note: "Verificando ou abrindo login do Qoder CLI (qodercli)…".into(),
                });
                if !self.offline {
                    self.start_qoder_login();
                }
            }
            Method::Browser => {
                self.flow = Some(Flow {
                    provider: p,
                    stage: Stage::Starting,
                    note: String::new(),
                });
                self.send_or_fail(p, UiCommand::StartLogin(p));
            }
        }
    }

    /// Guarda a chave digitada no formulário aberto.
    pub fn save_key(&mut self) {
        let Some((p, key)) = self.key_form.clone() else {
            return;
        };
        let key = key.trim().to_string();
        if key.is_empty() {
            return;
        }
        self.error = None;
        self.flow = Some(Flow {
            provider: p,
            stage: Stage::Saving,
            note: String::new(),
        });
        self.send_or_fail(
            p,
            UiCommand::SaveApiKey {
                provider: p,
                api_key: key.into(),
            },
        );
    }

    /// Envia o código de autorização (ou URL de callback) colado para o `agy acp --login`.
    pub fn submit_manual_code(&mut self, code: String) {
        let trimmed = code.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if let Some(task) = self.agy_login.as_mut()
            && let Some(tx) = task.code_tx.take()
        {
            let _ = tx.send(trimmed);
            if let Some(flow) = &mut self.flow {
                flow.note = "Concluindo login no Antigravity CLI…".into();
            }
        }
    }

    fn start_antigravity_login(&mut self) {
        let Ok(service) = OAuthService::production() else {
            self.fail(
                LoginProvider::AntigravityCli,
                "Não consegui abrir o cofre de login do Slim.".into(),
            );
            return;
        };
        let (ev_tx, ev_rx) = channel::<AgyLoginEvent>();
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let (code_tx, code_rx) = tokio::sync::oneshot::channel::<String>();
        self.agy_login = Some(AgyLoginTask {
            cancel_tx,
            code_tx: Some(code_tx),
            events_rx: ev_rx,
        });
        let started = std::thread::Builder::new()
            .name("login-antigravity-cli".into())
            .spawn(move || {
                let Ok(rt) = slim_cli::shared_runtime() else {
                    let _ = ev_tx.send(AgyLoginEvent::Done(Err(
                        "Runtime assíncrono indisponível.".into(),
                    )));
                    crate::agent::wake();
                    return;
                };
                let (prog_tx, mut prog_rx) =
                    tokio::sync::mpsc::unbounded_channel::<slim_cli::oauth::OAuthProgress>();
                let ev_tx_prog = ev_tx.clone();
                let res = rt.block_on(async move {
                    let forward = tokio::spawn(async move {
                        while let Some(p) = prog_rx.recv().await {
                            match p {
                                slim_cli::oauth::OAuthProgress::Message(m) => {
                                    let _ = ev_tx_prog.send(AgyLoginEvent::Progress(m));
                                }
                                slim_cli::oauth::OAuthProgress::AuthUrl { url, .. } => {
                                    let _ = ev_tx_prog.send(AgyLoginEvent::AuthUrl(url));
                                }
                            }
                            crate::agent::wake();
                        }
                    });
                    let out = service
                        .login_antigravity_cli(prog_tx, cancel_rx, code_rx)
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                    let _ = forward.await;
                    service.shutdown().await;
                    out
                });
                let _ = ev_tx.send(AgyLoginEvent::Done(res));
                crate::agent::wake();
            });
        if started.is_err() {
            self.agy_login = None;
            self.fail(
                LoginProvider::AntigravityCli,
                "Não consegui iniciar o login do Antigravity CLI.".into(),
            );
        }
    }

    fn start_qoder_login(&mut self) {
        let (ev_tx, ev_rx) = channel::<QoderLoginEvent>();
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        self.qoder_login = Some(QoderLoginTask {
            cancel_tx,
            events_rx: ev_rx,
        });
        let started = std::thread::Builder::new()
            .name("login-qoder-cli".into())
            .spawn(move || {
                let res = match slim_core::provider::probe_qoder_cli_status_sync() {
                    Ok(status) if status.logged_in => slim_cli::save_api_key(
                        ProviderKind::QoderCli,
                        slim_core::provider::QODER_LOCAL_CLI_SENTINEL,
                    )
                    .map_err(|e| e.to_string()),
                    _ => {
                        let _ = ev_tx.send(QoderLoginEvent::Progress(
                            "Abrindo navegador para login do Qoder CLI…".into(),
                        ));
                        crate::agent::wake();
                        match slim_cli::shared_runtime() {
                            Ok(rt) => rt.block_on(async move {
                                slim_core::provider::run_qoder_cli_login(cancel_rx).await?;
                                slim_cli::save_api_key(
                                    ProviderKind::QoderCli,
                                    slim_core::provider::QODER_LOCAL_CLI_SENTINEL,
                                )
                                .map_err(|e| e.to_string())
                            }),
                            Err(e) => Err(format!("Runtime assíncrono indisponível: {e}")),
                        }
                    }
                };
                let _ = ev_tx.send(QoderLoginEvent::Done(res));
                crate::agent::wake();
            });
        if started.is_err() {
            self.qoder_login = None;
            self.fail(
                LoginProvider::QoderCli,
                "Não consegui iniciar o login do Qoder CLI.".into(),
            );
        }
    }

    /// Fecha o login ou o formulário em andamento.
    pub fn cancel(&mut self) {
        if let Some(task) = self.agy_login.take() {
            let _ = task.cancel_tx.send(true);
        }
        if let Some(task) = self.qoder_login.take() {
            let _ = task.cancel_tx.send(true);
        }
        if let Some(flow) = self.flow.take()
            && matches!(flow.stage, Stage::Starting | Stage::Browser { .. })
        {
            if let Some(rt) = &self.runtime {
                let _ = rt.channels.commands.send(UiCommand::CancelLogin);
            } else {
                self.pending_commands.retain(|c| {
                    !matches!(c, UiCommand::StartLogin(_) | UiCommand::SaveApiKey { .. })
                });
            }
        }
        self.key_form = None;
    }

    fn fail(&mut self, p: LoginProvider, message: String) {
        self.flow = None;
        self.error = Some((p, message));
    }

    /// Apaga o login guardado do provedor.
    pub fn disconnect(&mut self, p: LoginProvider) {
        let m = meta(p);
        self.error = None;
        self.fetch_gen[index(p)] = self.fetch_gen[index(p)].wrapping_add(1);
        if self.flow.as_ref().is_some_and(|f| f.provider == p)
            || self.key_form.as_ref().is_some_and(|(k, _)| *k == p)
        {
            self.cancel();
        }
        if self.offline {
            self.connected[index(p)] = false;
            if p == LoginProvider::QoderCli {
                self.qoder_cli_logged_in = false;
                self.qoder_disconnected_locally = true;
            }
            if self.run_override == Some(p) {
                self.run_override = None;
            }
            if self.active == Some(p) {
                self.active = None;
            }
        } else {
            if p == LoginProvider::QoderCli {
                slim_core::provider::shutdown_qoder_cli_pool();
                slim_core::provider::invalidate_qoder_cli_status_cache();
                self.qoder_cli_logged_in = false;
                self.qoder_disconnected_locally = true;
            }
            let removed = self.service().and_then(|s| {
                if let Some(o) = m.oauth {
                    s.logout(o).map_err(|e| e.to_string())?;
                }
                // xAI pode ter os dois; os demais com OAuth não guardam chave.
                if m.oauth.is_none() || m.oauth == Some(OAuthProvider::Xai) {
                    s.remove_api_key(m.store_key).map_err(|e| e.to_string())?;
                }
                Ok(())
            });
            if let Err(e) = removed {
                self.error = Some((p, format!("Não consegui desconectar: {e}")));
                return;
            }
            if self.env_active == Some(p) {
                self.env_active = None;
            }
            if self.run_override == Some(p) {
                self.run_override = None;
            }
            self.restart_runtime();
            // Os motores parados das conversas deste provedor leram o login antigo: fecham e
            // reabrem com o novo.
            crate::slim::retire_idle_engines(m.store_key);
            if p == LoginProvider::Anthropic {
                clear_anthropic_disk_cache();
            }
        }
        self.catalogs[index(p)] = bundled(p);
        if self.loading.is_some_and(|(l, _)| l == p) {
            self.loading = None;
        }
        self.notices.push((
            false,
            if self.is_connected(p) {
                format!(
                    "{}: o login guardado foi apagado, mas há uma chave numa variável de ambiente.",
                    m.name
                )
            } else if p == LoginProvider::QoderCli {
                "Desconectado: Qoder CLI. Se ainda estiver autenticado no qodercli local, execute /logout no qodercli.".into()
            } else {
                format!("Desconectado: {}", m.name)
            },
        ));
    }

    /// Passa a usar um provedor já conectado nas conversas do Slim.
    pub fn use_provider(&mut self, p: LoginProvider) {
        let m = meta(p);
        self.error = None;
        if !self.offline {
            enum Activated {
                Store,
                Env,
            }
            let qoder_logged_in = self.qoder_cli_logged_in;
            let activated = self.service().and_then(|s| {
                if let Some(o) = m.oauth
                    && let Some(credential) = s.credential(o).map_err(|e| e.to_string())?
                {
                    return s
                        .activate(o, &credential)
                        .map(|()| Activated::Store)
                        .map_err(|e| e.to_string());
                }
                if (m.oauth.is_none() || m.oauth == Some(OAuthProvider::Xai))
                    && s.activate_api_key(m.store_key)
                        .map_err(|e| e.to_string())?
                        .is_some()
                {
                    return Ok(Activated::Store);
                }
                if p == LoginProvider::QoderCli && qoder_logged_in {
                    slim_cli::save_api_key(
                        ProviderKind::QoderCli,
                        slim_core::provider::QODER_LOCAL_CLI_SENTINEL,
                    )
                    .map_err(|e| e.to_string())?;
                    if s.activate_api_key(m.store_key)
                        .map_err(|e| e.to_string())?
                        .is_some()
                    {
                        return Ok(Activated::Store);
                    }
                }
                if slim_cli::resolve_provider_credential(m.kind)
                    .map_err(|e| e.to_string())?
                    .is_some()
                {
                    return Ok(Activated::Env);
                }
                Err("não há login guardado; conecte de novo".to_string())
            });
            match activated {
                Ok(Activated::Store) => {
                    self.cancel();
                    self.env_active = None;
                    self.restart_runtime();
                }
                Ok(Activated::Env) => {
                    self.cancel();
                    self.env_active = Some(p);
                    self.restart_runtime();
                }
                Err(e) => {
                    self.error = Some((p, format!("Não consegui trocar de provedor: {e}")));
                    return;
                }
            }
        } else {
            self.cancel();
            self.env_active = None;
        }
        self.run_override = None;
        self.active = Some(p);
        self.catalog_tried[index(p)] = false;
        self.default_model = None;
        self.notices.push((true, format!("Em uso: {}", m.name)));
        self.refresh_models(p);
    }

    /// Passa a usar um provedor já conectado para o próximo turno sem bloquear a thread de UI
    /// com escrita em `auth.json`, `restart_runtime()` ou `refresh_status()` (o motor nativo
    /// recebe `--provider` diretamente em `build_args` e `live_model_command`).
    pub fn use_provider_for_run(&mut self, p: LoginProvider) {
        self.error = None;
        if !self.is_connected(p) {
            self.error = Some((
                p,
                "Não consegui trocar de provedor: não há login guardado; conecte de novo".into(),
            ));
            return;
        }
        self.run_override = Some(p);
        self.active = Some(p);
        self.default_model = None;
    }

    fn live_io_enabled(&self) -> bool {
        #[cfg(test)]
        if self.skip_runtime_for_test {
            return false;
        }
        !self.offline
    }

    fn spawn_catalog_fetch(
        &mut self,
        p: LoginProvider,
        thread_name: &str,
        fetch: fn() -> Result<Vec<Model>, String>,
    ) {
        let idx = index(p);
        self.fetch_gen[idx] = self.fetch_gen[idx].wrapping_add(1);
        let generation = self.fetch_gen[idx];
        self.loading = Some((p, Instant::now()));
        if self.live_io_enabled() {
            let tx = self.fetched.0.clone();
            let started = std::thread::Builder::new()
                .name(thread_name.into())
                .spawn(move || {
                    let _ = tx.send((p, generation, fetch()));
                    crate::agent::wake();
                });
            if started.is_err() {
                self.loading = None;
            }
        }
    }

    /// Recarrega a lista de modelos do provedor em uso.
    pub fn refresh_models(&mut self, p: LoginProvider) {
        if !meta(p).catalog {
            return;
        }
        if self.error.as_ref().is_some_and(|(e, _)| *e == p) {
            self.error = None;
        }
        let command = match p {
            // O Slim não tem catálogo da Anthropic nem do Antigravity: o app consulta direto, numa thread.
            LoginProvider::Anthropic => {
                self.spawn_catalog_fetch(p, "modelos-anthropic", fetch_anthropic_models);
                return;
            }
            LoginProvider::AntigravityCli => {
                self.spawn_catalog_fetch(p, "modelos-antigravity", fetch_antigravity_models);
                return;
            }
            LoginProvider::QoderCli => {
                self.spawn_catalog_fetch(p, "modelos-qoder", fetch_qoder_models);
                return;
            }
            LoginProvider::OpenAiCodex => UiCommand::RefreshCodexModels,
            LoginProvider::OpenCodeGo => UiCommand::RefreshOpenCodeModels,
            LoginProvider::OpenCodeZen => UiCommand::RefreshZenModels,
            LoginProvider::ClinePass => UiCommand::RefreshClinePassModels,
            LoginProvider::CommandCode => UiCommand::RefreshCommandCodeModels,
            LoginProvider::OpenDesign => UiCommand::RefreshOpenDesignModels,
            LoginProvider::Devin => UiCommand::RefreshDevinModels,
            LoginProvider::Xai => return,
        };
        self.loading = Some((p, Instant::now()));
        if !self.offline && !self.send(command) {
            self.loading = None;
        }
    }

    /// Ainda sem a lista da conta (nenhuma, só a embutida no app, ou cache em disco expirado).
    fn lacks_account_list(&self, p: LoginProvider) -> bool {
        self.catalogs[index(p)].as_ref().is_none_or(|c| {
            c.source == Source::Bundled
                || (c.source == Source::Cache && !self.catalog_tried[index(p)])
        })
    }

    /// Próximo provedor conectado sem a lista da conta, marcando-o como já pedido. O Codex só
    /// responde quando está em uso; fora disso fica pendente até virar o provedor ativo.
    fn next_missing_catalog(&mut self) -> Option<LoginProvider> {
        for (i, m) in PROVIDERS.iter().enumerate() {
            if !m.catalog
                || !self.connected[i]
                || !self.lacks_account_list(m.login)
                || self.catalog_tried[i]
            {
                continue;
            }
            if m.login == LoginProvider::OpenAiCodex && self.active != Some(m.login) {
                continue;
            }
            self.catalog_tried[i] = true;
            return Some(m.login);
        }
        None
    }

    /// Pede, um por vez, a lista de modelos dos provedores conectados que ainda não têm uma
    /// (para a busca do seletor achar modelos de todos).
    pub fn load_missing_catalogs(&mut self) {
        if self.offline || self.loading.is_some() {
            return;
        }
        if let Some(p) = self.next_missing_catalog() {
            self.refresh_models(p);
        }
    }

    /// Modelos para o seletor do projeto: os do provedor em uso, pedindo a lista na primeira vez.
    pub fn models_for_picker(&mut self) -> Option<LoginProvider> {
        self.ensure_status();
        let p = self.active?;
        if meta(p).catalog
            && !self.catalog_tried[index(p)]
            && self.lacks_account_list(p)
            && self.loading.is_none()
            && !self.error.as_ref().is_some_and(|(e, _)| *e == p)
        {
            self.catalog_tried[index(p)] = true;
            self.refresh_models(p);
        }
        Some(p)
    }

    fn clear_runtime_backed_startup_state(&mut self) {
        if self.flow.as_ref().is_some_and(|f| {
            !matches!(
                f.provider,
                LoginProvider::AntigravityCli | LoginProvider::QoderCli
            )
        }) {
            self.flow = None;
        }
        if self.loading.is_some_and(|(p, _)| {
            !matches!(
                p,
                LoginProvider::Anthropic | LoginProvider::AntigravityCli | LoginProvider::QoderCli
            )
        }) {
            self.loading = None;
        }
    }

    /// Recebe o que o motor do Slim produziu desde o último quadro.
    pub fn pump(&mut self) {
        if let Some(rx) = self.runtime_spawning.take() {
            match rx.try_recv() {
                Ok(Ok(slot)) => {
                    for cmd in self.pending_commands.drain(..) {
                        let _ = slot.channels.commands.send(cmd);
                    }
                    self.runtime = Some(slot);
                }
                Ok(Err(e)) => {
                    self.pending_commands.clear();
                    self.trouble = Some(format!("O motor do Slim não iniciou: {e}"));
                    self.clear_runtime_backed_startup_state();
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending_commands.clear();
                    self.trouble = Some("O motor do Slim não iniciou.".into());
                    self.clear_runtime_backed_startup_state();
                }
                Err(TryRecvError::Empty) => {
                    self.runtime_spawning = Some(rx);
                }
            }
        }
        let mut events = Vec::new();
        let mut gone = false;
        if let Some(rt) = &self.runtime {
            let ch = &rt.channels;
            loop {
                match ch.events.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        gone = true;
                        break;
                    }
                }
            }
            while let Ok(ev) = ch.events_data.try_recv() {
                events.push(ev);
            }
            if !events.is_empty() {
                ch.lane_space.notify_waiter();
            }
        }
        for ev in events {
            self.apply(ev);
        }
        let mut agy_done: Option<Result<(), String>> = None;
        if let Some(task) = self.agy_login.as_ref() {
            while let Ok(ev) = task.events_rx.try_recv() {
                match ev {
                    AgyLoginEvent::Progress(msg) => {
                        if let Some(flow) = &mut self.flow {
                            flow.note = msg;
                        }
                    }
                    AgyLoginEvent::AuthUrl(url) => {
                        if let Some(flow) = &mut self.flow {
                            flow.stage = Stage::Browser {
                                url,
                                code: Some("__MANUAL_CODE__".into()),
                            };
                        }
                    }
                    AgyLoginEvent::Done(res) => agy_done = Some(res),
                }
            }
        }
        if let Some(res) = agy_done {
            self.agy_login = None;
            let p = LoginProvider::AntigravityCli;
            match res {
                Ok(()) => self.complete_login(p, true, true),
                Err(msg) => {
                    if self.flow.as_ref().is_some_and(|f| f.provider == p) {
                        self.fail(p, msg);
                    }
                }
            }
        }
        let qoder_probe = self
            .qoder_probe_rx
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(val) => Some(Some(val)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some(logged_in_opt) = qoder_probe {
            self.qoder_probe_rx = None;
            if let Some(logged_in) = logged_in_opt {
                self.qoder_cli_logged_in = logged_in;
                if logged_in && !self.qoder_disconnected_locally {
                    self.connected[index(LoginProvider::QoderCli)] = true;
                }
            }
        }
        let mut qoder_done: Option<Result<(), String>> = None;
        if let Some(task) = self.qoder_login.as_ref() {
            while let Ok(ev) = task.events_rx.try_recv() {
                match ev {
                    QoderLoginEvent::Progress(msg) => {
                        if let Some(flow) = &mut self.flow {
                            flow.note = msg;
                        }
                    }
                    QoderLoginEvent::Done(res) => qoder_done = Some(res),
                }
            }
        }
        if let Some(res) = qoder_done {
            self.qoder_login = None;
            let p = LoginProvider::QoderCli;
            match res {
                Ok(()) => {
                    self.qoder_disconnected_locally = false;
                    self.qoder_cli_logged_in = true;
                    self.complete_login(p, true, true);
                }
                Err(msg) => {
                    if self.flow.as_ref().is_some_and(|f| f.provider == p) {
                        self.fail(p, msg);
                    }
                }
            }
        }
        while let Ok((p, generation, result)) = self.fetched.1.try_recv() {
            if generation != self.fetch_gen[index(p)] {
                continue;
            }
            if self.loading.is_some_and(|(l, _)| l == p) {
                self.loading = None;
            }
            match result {
                Ok(models) => {
                    self.catalogs[index(p)] = Some(Catalog {
                        models,
                        source: Source::Live,
                    })
                }
                Err(e) => {
                    self.error = Some((
                        p,
                        format!(
                            "Não consegui atualizar a lista agora; mostrando a anterior ({e})."
                        ),
                    ))
                }
            }
        }
        if gone {
            self.runtime = None;
            if self.flow.as_ref().is_some_and(|f| {
                !matches!(
                    f.provider,
                    LoginProvider::AntigravityCli | LoginProvider::QoderCli
                )
            }) && let Some(flow) = self.flow.take()
            {
                self.error = Some((
                    flow.provider,
                    "O motor do Slim encerrou no meio do login.".into(),
                ));
            }
            if self.loading.is_some_and(|(p, _)| {
                !matches!(
                    p,
                    LoginProvider::Anthropic
                        | LoginProvider::AntigravityCli
                        | LoginProvider::QoderCli
                )
            }) {
                self.loading = None;
            }
        }
        if let Some((p, since)) = self.loading
            && since.elapsed() > CATALOG_TIMEOUT
        {
            self.loading = None;
            self.error = Some((
                p,
                "O provedor não respondeu ao pedido da lista de modelos.".into(),
            ));
        }
        if self.pulse.is_some_and(|(_, t)| t.elapsed() >= PULSE) {
            self.pulse = None;
        }
    }

    fn complete_login(&mut self, p: LoginProvider, call_back: bool, restart_runtime: bool) {
        self.connected[index(p)] = true;
        self.env_active = None;
        self.run_override = None;
        self.active = Some(p);
        self.call_back = call_back;
        self.flow = None;
        self.key_form = None;
        self.error = None;
        self.pulse = Some((p, Instant::now()));
        self.notices
            .push((true, format!("Conectado: {}", meta(p).name)));
        if !self.offline {
            if restart_runtime {
                self.restart_runtime();
            }
            crate::slim::retire_idle_engines(meta(p).store_key);
        }
        self.refresh_models(p);
    }

    fn set_catalog(&mut self, p: LoginProvider, models: Vec<OpenCodeModelView>, source: Source) {
        let models = models
            .into_iter()
            .filter(|m| !is_fusion_model(&m.id, &m.name))
            .map(|m| Model {
                id: m.id,
                name: m.name,
                context_tokens: m.context_window_tokens,
                efforts: m.reasoning_levels.iter().map(|l| l.id()).collect(),
            })
            .collect();
        self.catalogs[index(p)] = Some(Catalog { models, source });
        // A consulta ao vivo fecha o carregamento; cache e lista embutida chegam antes dela.
        // Exceção: `ClinePass` só emite um evento ao concluir (`Live` ou `Cache`).
        if (source == Source::Live || p == LoginProvider::ClinePass)
            && self.loading.is_some_and(|(l, _)| l == p)
        {
            self.loading = None;
        }
    }

    /// Aplica um evento do motor do Slim ao estado da tela.
    pub fn apply(&mut self, ev: UiEvent) {
        use slim_tui::api as t;
        macro_rules! set_catalog {
            ($p:expr, $models:expr, $src:expr, $ty:ident) => {
                self.set_catalog(
                    $p,
                    $models,
                    match $src {
                        t::$ty::Live => Source::Live,
                        t::$ty::Cache => Source::Cache,
                        t::$ty::Fallback => Source::Bundled,
                    },
                )
            };
            ($p:expr, $models:expr, $src:expr, $ty:ident, no_fallback) => {
                self.set_catalog(
                    $p,
                    $models,
                    match $src {
                        t::$ty::Live => Source::Live,
                        t::$ty::Cache => Source::Cache,
                    },
                )
            };
        }
        match ev {
            UiEvent::LoginProgress { message } => {
                if let Some(flow) = &mut self.flow {
                    flow.note = message;
                }
            }
            UiEvent::LoginUrl { url, user_code } => {
                if let Some(flow) = &mut self.flow {
                    flow.stage = Stage::Browser {
                        url: url.expose().to_string(),
                        code: user_code.map(|c| c.expose().to_string()),
                    };
                }
            }
            UiEvent::LoginFailed { message }
            | UiEvent::RunFailed {
                run_id: None,
                message,
            } => {
                if let Some(flow) = self.flow.take() {
                    self.error = Some((flow.provider, message));
                }
            }
            UiEvent::AuthStateChanged {
                provider: Some(p),
                authenticated: true,
            } => {
                let from_flow = self.flow.as_ref().is_some_and(|f| f.provider == p);
                if from_flow {
                    self.complete_login(p, meta(p).method == Method::Browser, false);
                } else {
                    if self.env_active.is_none() && self.run_override.is_none() {
                        self.active = Some(p);
                    }
                    self.connected[index(p)] = true;
                }
            }
            UiEvent::AuthStateChanged { .. } => {
                if self.flow.is_none() && self.env_active.is_none() && self.run_override.is_none() {
                    self.active = None;
                }
            }
            UiEvent::ModelChanged { model } => {
                if !is_fusion_model_id(&model) {
                    self.default_model = Some(model);
                }
            }
            UiEvent::Notification { message } => {
                // O Slim avisa assim quando a consulta ao vivo falha; atribui apenas ao provedor afetado (`PL-6`).
                if message.contains("live catalog unavailable") {
                    if let Some(p) = PROVIDERS
                        .iter()
                        .find(|m| {
                            message.starts_with(&format!("{} live catalog unavailable", m.name))
                        })
                        .map(|m| m.login)
                    {
                        if self.loading.is_some_and(|(l, _)| l == p) {
                            self.loading = None;
                        }
                        self.error = Some((
                            p,
                            "Não consegui atualizar a lista agora; mostrando a anterior.".into(),
                        ));
                    }
                } else if let Some(flow) = &mut self.flow {
                    flow.note = message;
                }
            }
            UiEvent::CodexCatalogLoaded { models, source } => set_catalog!(
                LoginProvider::OpenAiCodex,
                models,
                source,
                CodexCatalogSource
            ),
            UiEvent::OpenCodeCatalogLoaded { models, source } => set_catalog!(
                LoginProvider::OpenCodeGo,
                models,
                source,
                OpenCodeCatalogSource
            ),
            UiEvent::ZenCatalogLoaded { models, source } => {
                set_catalog!(LoginProvider::OpenCodeZen, models, source, ZenCatalogSource)
            }
            UiEvent::ClinePassCatalogLoaded { models, source } => set_catalog!(
                LoginProvider::ClinePass,
                models,
                source,
                ClinePassCatalogSource,
                no_fallback
            ),
            UiEvent::CommandCodeCatalogLoaded { models, source } => set_catalog!(
                LoginProvider::CommandCode,
                models,
                source,
                CommandCodeCatalogSource
            ),
            UiEvent::OpenDesignCatalogLoaded { models, source } => set_catalog!(
                LoginProvider::OpenDesign,
                models,
                source,
                OpenDesignCatalogSource
            ),
            UiEvent::DevinCatalogLoaded { models, source } => {
                set_catalog!(LoginProvider::Devin, models, source, DevinCatalogSource)
            }
            _ => {}
        }
    }
}

/// "400 k", "1 M": tamanho da janela de contexto em poucas letras.
pub fn context_label(tokens: u64) -> String {
    match tokens {
        0 => String::new(),
        t if t >= 1_000_000 => {
            let m = t as f64 / 1_000_000.0;
            if (m - m.round()).abs() < 0.05 {
                format!("{} M", m.round() as u64)
            } else {
                format!("{m:.1} M").replace('.', ",")
            }
        }
        t if t >= 1_000 => format!("{} k", t / 1_000),
        t => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(id: &str, ctx: u64) -> OpenCodeModelView {
        OpenCodeModelView {
            id: id.into(),
            name: id.to_uppercase(),
            context_window_tokens: ctx,
            max_output_tokens: 0,
            reasoning_levels: vec![],
            accepts_images: false,
        }
    }

    #[test]
    fn table_covers_every_slim_provider_once() {
        for (i, m) in PROVIDERS.iter().enumerate() {
            assert_eq!(index(m.login), i);
            assert_eq!(
                PROVIDERS
                    .iter()
                    .filter(|o| o.store_key == m.store_key)
                    .count(),
                1,
                "{}",
                m.name
            );
            if let Some(o) = m.oauth {
                assert_eq!(o.key(), m.store_key);
                assert_eq!(m.method, Method::Browser);
            }
        }
    }

    #[test]
    fn browser_login_goes_from_start_to_connected() {
        let mut a = Accounts::new(true);
        a.connect(LoginProvider::Anthropic);
        assert_eq!(a.flow.as_ref().map(|f| &f.stage), Some(&Stage::Starting));
        a.apply(UiEvent::LoginProgress {
            message: "Opening browser".into(),
        });
        a.apply(UiEvent::LoginUrl {
            url: "https://x/y".to_string().into(),
            user_code: Some("AB-12".to_string().into()),
        });
        let flow = a.flow.clone().unwrap();
        assert_eq!(flow.note, "Opening browser");
        assert_eq!(
            flow.stage,
            Stage::Browser {
                url: "https://x/y".into(),
                code: Some("AB-12".into())
            }
        );
        assert!(a.busy() && !a.is_connected(LoginProvider::Anthropic));
        a.apply(UiEvent::AuthStateChanged {
            provider: Some(LoginProvider::Anthropic),
            authenticated: true,
        });
        assert!(a.flow.is_none() && a.is_connected(LoginProvider::Anthropic));
        assert_eq!(a.active, Some(LoginProvider::Anthropic));
        assert_eq!(a.notices, [(true, "Conectado: Anthropic".to_string())]);
        assert!(
            a.pulse.is_some()
                && a.loading
                    .is_some_and(|(p, _)| p == LoginProvider::Anthropic),
            "pede a lista de modelos da Anthropic ao conectar"
        );
        assert!(a.call_back, "quem estava no navegador é trazido de volta");
    }

    #[test]
    fn failed_login_keeps_the_reason_on_the_provider() {
        let mut a = Accounts::new(true);
        a.connect(LoginProvider::Xai);
        a.apply(UiEvent::LoginFailed {
            message: "denied".into(),
        });
        assert!(a.flow.is_none());
        assert_eq!(a.error, Some((LoginProvider::Xai, "denied".into())));
        // Sem login em andamento, uma falha de outra coisa não vira erro de provedor.
        a.error = None;
        a.apply(UiEvent::RunFailed {
            run_id: None,
            message: "x".into(),
        });
        assert!(a.error.is_none());
    }

    #[test]
    fn key_form_saves_trimmed_and_ignores_empty() {
        let mut a = Accounts::new(true);
        a.connect(LoginProvider::ClinePass);
        assert_eq!(a.key_form, Some((LoginProvider::ClinePass, String::new())));
        a.save_key();
        assert!(a.flow.is_none(), "chave vazia não é enviada");
        a.key_form = Some((LoginProvider::ClinePass, "  sk-1  ".into()));
        a.save_key();
        assert_eq!(a.flow.as_ref().map(|f| &f.stage), Some(&Stage::Saving));
        a.apply(UiEvent::LoginFailed {
            message: "bad key".into(),
        });
        assert!(
            a.key_form.is_some(),
            "o formulário continua aberto para corrigir"
        );
        a.save_key();
        a.apply(UiEvent::AuthStateChanged {
            provider: Some(LoginProvider::ClinePass),
            authenticated: true,
        });
        assert!(
            a.key_form.is_none() && a.error.is_none() && a.is_connected(LoginProvider::ClinePass)
        );
        assert!(
            !a.call_back,
            "com chave a pessoa nunca saiu do Slim Desktop"
        );
        assert!(
            a.loading
                .is_some_and(|(p, _)| p == LoginProvider::ClinePass),
            "pede a lista de modelos ao conectar"
        );
    }

    #[test]
    fn startup_announcement_sets_the_active_provider_without_fanfare() {
        let mut a = Accounts::new(true);
        a.apply(UiEvent::AuthStateChanged {
            provider: Some(LoginProvider::OpenAiCodex),
            authenticated: true,
        });
        assert_eq!(a.active, Some(LoginProvider::OpenAiCodex));
        assert!(a.notices.is_empty() && a.pulse.is_none());
        a.apply(UiEvent::AuthStateChanged {
            provider: None,
            authenticated: false,
        });
        assert_eq!(a.active, None);
    }

    #[test]
    fn catalog_stays_loading_until_the_live_answer_or_its_failure() {
        let mut a = Accounts::new(true);
        let p = LoginProvider::OpenAiCodex;
        a.refresh_models(p);
        a.apply(UiEvent::CodexCatalogLoaded {
            models: vec![view("a", 400_000)],
            source: slim_tui::api::CodexCatalogSource::Cache,
        });
        assert!(a.loading.is_some());
        assert_eq!(a.catalog(p).unwrap().source, Source::Cache);
        a.apply(UiEvent::CodexCatalogLoaded {
            models: vec![view("a", 400_000), view("b", 0)],
            source: slim_tui::api::CodexCatalogSource::Live,
        });
        assert!(a.loading.is_none());
        assert_eq!(a.catalog(p).unwrap().models.len(), 2);
        a.refresh_models(p);
        a.apply(UiEvent::Notification {
            message: "OpenAI Codex live catalog unavailable; using cache/fallback: 503".into(),
        });
        assert!(a.loading.is_none() && a.catalog(p).is_some());
        assert!(matches!(&a.error, Some((e, _)) if *e == p));
        // Provedor sem catálogo para recarregar (xAI: só a lista embutida) não entra em carregamento.
        a.refresh_models(LoginProvider::Xai);
        assert!(a.loading.is_none());
    }

    #[test]
    fn disconnect_and_use_update_the_rows() {
        let mut a = Accounts::demo("");
        a.use_provider(LoginProvider::OpenCodeGo);
        assert_eq!(a.active, Some(LoginProvider::OpenCodeGo));
        a.disconnect(LoginProvider::OpenCodeGo);
        assert!(
            !a.is_connected(LoginProvider::OpenCodeGo) && a.active.is_none() && a.loading.is_none()
        );
        assert_eq!(
            a.notices,
            [
                (true, "Em uso: OpenCode Go".to_string()),
                (false, "Desconectado: OpenCode Go".to_string())
            ]
        );
        a.connect(LoginProvider::Xai);
        a.cancel();
        assert!(a.flow.is_none() && a.key_form.is_none());
    }

    #[test]
    fn missing_catalogs_are_asked_once_and_codex_only_when_in_use() {
        let mut a = Accounts::demo("");
        // Demo: Anthropic (só a lista embutida), Codex (já carregado) e OpenCode Go (faltando).
        assert_eq!(
            a.next_missing_catalog(),
            Some(LoginProvider::Anthropic),
            "a embutida não basta: pede a da conta"
        );
        assert_eq!(a.next_missing_catalog(), Some(LoginProvider::OpenCodeGo));
        assert_eq!(a.next_missing_catalog(), None, "não repete o pedido");
        let mut b = Accounts::demo("");
        b.catalogs[index(LoginProvider::OpenAiCodex)] = bundled(LoginProvider::OpenAiCodex);
        b.active = Some(LoginProvider::OpenCodeGo);
        b.catalogs[index(LoginProvider::Anthropic)] = Some(Catalog {
            models: Vec::new(),
            source: Source::Live,
        });
        b.catalogs[index(LoginProvider::OpenCodeGo)] = Some(Catalog {
            models: Vec::new(),
            source: Source::Live,
        });
        assert_eq!(
            b.next_missing_catalog(),
            None,
            "Codex fora de uso não responde: fica com a embutida"
        );
        assert!(
            !b.catalog(LoginProvider::OpenAiCodex)
                .unwrap()
                .models
                .is_empty(),
            "mesmo assim há modelos do Codex à mostra"
        );
    }

    #[test]
    fn providers_without_a_slim_catalog_still_list_models() {
        let a = Accounts::new(true);
        for p in [
            LoginProvider::Anthropic,
            LoginProvider::OpenAiCodex,
            LoginProvider::Xai,
        ] {
            let c = a
                .catalog(p)
                .unwrap_or_else(|| panic!("{} sem lista", meta(p).name));
            assert_eq!(c.source, Source::Bundled);
            assert!(
                !c.models.is_empty()
                    && c.models
                        .iter()
                        .all(|m| !m.id.is_empty() && !m.name.is_empty()),
                "{}",
                meta(p).name
            );
        }
        // Os outros vêm do Slim (cache ou embutida dele) quando a lista é pedida.
        assert!(
            a.catalog(LoginProvider::Devin).is_none()
                && a.catalog(LoginProvider::OpenDesign).is_none()
        );
        let anthropic = &a.catalog(LoginProvider::Anthropic).unwrap().models;
        assert!(
            anthropic
                .iter()
                .all(|m| m.id.starts_with("claude-") && m.context_tokens > 0)
        );
        assert_eq!(by_key("anthropic"), Some(LoginProvider::Anthropic));
        assert_eq!(by_key("openai-codex"), Some(LoginProvider::OpenAiCodex));
        assert_eq!(by_key(""), None);
        assert_eq!(by_key("claude"), None, "só o nome guardado, não apelidos");
    }

    #[test]
    fn anthropic_model_list_is_read_from_the_api_answer() {
        let body = br#"{"data":[{"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5"},{"id":"claude-x-9"},{"id":"  "},{"display_name":"sem id"}],"has_more":false}"#;
        let models = parse_anthropic_models(body).unwrap();
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["claude-opus-5-5", "claude-x-9"]
        );
        assert_eq!(models[0].name, "Claude Opus 5.5");
        assert_eq!(models[0].context_tokens, 1_000_000);
        assert_eq!(models[1].name, "", "sem nome: o seletor mostra o id");
        assert!(parse_anthropic_models(br#"{"data":[]}"#).is_err());
        assert!(parse_anthropic_models(br#"{"error":{"type":"authentication_error"}}"#).is_err());
        assert!(parse_anthropic_models(b"<html>").is_err());
    }

    #[test]
    fn anthropic_answer_replaces_the_bundled_list_or_keeps_it_on_failure() {
        let p = LoginProvider::Anthropic;
        let mut a = Accounts::new(true);
        a.refresh_models(p);
        assert!(a.loading.is_some_and(|(l, _)| l == p));
        let live = vec![Model {
            id: "claude-z".into(),
            name: "Z".into(),
            context_tokens: 0,
            efforts: Vec::new(),
        }];
        a.fetched
            .0
            .send((p, a.fetch_gen[index(p)], Ok(live.clone())))
            .unwrap();
        a.pump();
        assert!(a.loading.is_none() && a.error.is_none());
        assert_eq!(
            a.catalog(p),
            Some(&Catalog {
                models: live.clone(),
                source: Source::Live
            })
        );
        a.refresh_models(p);
        a.fetched
            .0
            .send((
                p,
                a.fetch_gen[index(p)],
                Err("a Anthropic recusou a consulta (401)".into()),
            ))
            .unwrap();
        a.pump();
        assert!(a.loading.is_none());
        assert_eq!(
            a.catalog(p).unwrap().models,
            live,
            "a lista anterior continua"
        );
        assert!(matches!(&a.error, Some((e, m)) if *e == p && m.contains("401")));
        // Desconectar volta para a lista embutida, não para nada.
        a.connected[index(p)] = true;
        a.disconnect(p);
        assert_eq!(a.catalog(p), bundled(p).as_ref());
    }

    #[test]
    fn context_sizes_read_short() {
        assert_eq!(context_label(0), "");
        assert_eq!(context_label(900), "900");
        assert_eq!(context_label(272_000), "272 k");
        assert_eq!(context_label(1_000_000), "1 M");
        assert_eq!(context_label(1_500_000), "1,5 M");
    }

    #[test]
    fn bundled_claude_models_carry_their_effort_levels() {
        let cat = bundled(LoginProvider::Anthropic).unwrap();
        let efforts = |id: &str| {
            cat.models
                .iter()
                .find(|m| m.id == id)
                .map(|m| m.efforts.clone())
                .unwrap()
        };
        assert_eq!(
            efforts("claude-opus-5-5"),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            efforts("claude-sonnet-4-6"),
            ["low", "medium", "high", "max"]
        );
        assert!(efforts("claude-haiku-5-5").is_empty());
        let live = parse_anthropic_models(
            br#"{"data":[{"id":"claude-fable-5-2","display_name":"Claude Fable 5.2"}]}"#,
        )
        .unwrap();
        assert_eq!(live[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
    }

    #[test]
    fn use_provider_accepts_env_var_authenticated_providers() {
        let dir = crate::util::TestDir::new("accounts-env-auth");
        let auth_file = dir.path().join("auth.json");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "accounts::tests::env_provider_child",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env("HOME", dir.path())
            .env("SLIM_AUTH_FILE", &auth_file)
            .env("ANTHROPIC_API_KEY", "sk-ant-env-test")
            .env("OPENCODE_API_KEY", "sk-opencode-env-test")
            .env_remove("SLIM_API_KEY")
            .env_remove("CODEX_ACCESS_TOKEN")
            .env_remove("XAI_API_KEY")
            .env_remove("ANTIGRAVITY_CLI_TOKEN")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    #[ignore]
    fn env_provider_child() {
        let mut a = Accounts::new(false);
        a.skip_runtime_for_test = true;
        a.refresh_status();
        assert!(a.trouble.is_none(), "trouble: {:?}", a.trouble);
        assert!(a.is_connected(LoginProvider::Anthropic));
        assert!(a.is_connected(LoginProvider::OpenCodeGo));
        assert_eq!(a.active, None);

        // Anthropic (provedor OAuth-only no auth.json) autenticado via ANTHROPIC_API_KEY.
        a.use_provider(LoginProvider::Anthropic);
        assert_eq!(a.error, None);
        assert_eq!(a.active, Some(LoginProvider::Anthropic));
        assert_eq!(a.runtime_args(), ["--provider", "anthropic"]);
        a.refresh_status();
        assert_eq!(a.active, Some(LoginProvider::Anthropic));
        // O motor auxiliar de contas inicia sem `oauth_session` para Anthropic com chave de env.
        a.apply(UiEvent::AuthStateChanged {
            provider: None,
            authenticated: true,
        });
        assert_eq!(a.active, Some(LoginProvider::Anthropic));

        // OpenCode Go (provedor API-key sem entrada no auth.json) autenticado via OPENCODE_API_KEY.
        a.use_provider(LoginProvider::OpenCodeGo);
        assert_eq!(a.error, None);
        assert_eq!(a.active, Some(LoginProvider::OpenCodeGo));
        assert_eq!(a.runtime_args(), ["--provider", "opencode-go"]);
        a.refresh_status();
        assert_eq!(a.active, Some(LoginProvider::OpenCodeGo));

        // Desconectar provedor não conectado nem por arquivo nem por env segue falhando.
        a.use_provider(LoginProvider::Xai);
        assert!(matches!(
            &a.error,
            Some((LoginProvider::Xai, msg)) if msg.contains("não há login guardado")
        ));
        assert_eq!(a.active, Some(LoginProvider::OpenCodeGo));

        // Desconectar o provedor ativo por env limpa o override, mantendo `is_connected` via env.
        a.disconnect(LoginProvider::OpenCodeGo);
        assert_eq!(a.active, None);
        assert!(a.is_connected(LoginProvider::OpenCodeGo));
    }

    #[test]
    fn use_provider_cancels_in_flight_login_flow_and_key_form() {
        let mut a = Accounts::demo("");
        a.connect(LoginProvider::ClinePass);
        assert!(a.key_form.is_some());
        a.use_provider(LoginProvider::Xai);
        assert!(a.flow.is_none());
        assert!(a.key_form.is_none());
        assert!(!a.busy());
        assert_eq!(a.active, Some(LoginProvider::Xai));

        a.connect(LoginProvider::OpenAiCodex);
        a.flow = Some(Flow {
            provider: LoginProvider::OpenAiCodex,
            stage: Stage::Browser {
                url: "https://example.test/auth".into(),
                code: Some("ABCD".into()),
            },
            note: String::new(),
        });
        assert!(a.busy());
        a.use_provider(LoginProvider::Xai);
        assert!(a.flow.is_none());
        assert!(a.key_form.is_none());
        assert!(!a.busy());
        assert_eq!(a.active, Some(LoginProvider::Xai));

        a.connect(LoginProvider::ClinePass);
        if let Some((_, key)) = &mut a.key_form {
            *key = "clinepass-test-key".into();
        }
        a.save_key();
        assert!(matches!(
            a.flow,
            Some(Flow {
                provider: LoginProvider::ClinePass,
                stage: Stage::Saving,
                ..
            })
        ));
        a.use_provider(LoginProvider::Xai);
        assert!(a.flow.is_none());
        assert!(a.key_form.is_none());
        assert!(!a.busy());
        assert_eq!(a.active, Some(LoginProvider::Xai));
    }

    #[test]
    fn use_provider_cancels_active_agy_login_and_ignores_late_done() {
        let mut a = Accounts::demo("");
        let (ev_tx, ev_rx) = channel::<AgyLoginEvent>();
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        a.agy_login = Some(AgyLoginTask {
            cancel_tx,
            code_tx: None,
            events_rx: ev_rx,
        });
        a.flow = Some(Flow {
            provider: LoginProvider::AntigravityCli,
            stage: Stage::Browser {
                url: "https://example.test/agy".into(),
                code: Some("__MANUAL_CODE__".into()),
            },
            note: String::new(),
        });

        a.use_provider(LoginProvider::Xai);
        assert!(*cancel_rx.borrow());
        assert!(a.agy_login.is_none());
        assert!(a.flow.is_none());
        assert!(!a.busy());
        assert_eq!(a.active, Some(LoginProvider::Xai));

        assert!(ev_tx.send(AgyLoginEvent::Done(Ok(()))).is_err());
        a.pump();
        assert_eq!(a.active, Some(LoginProvider::Xai));
    }

    #[test]
    fn restart_runtime_clears_runtime_backed_catalog_loading_and_preserves_thread_backed() {
        let mut a = Accounts::new(true);
        let (_ctrl_tx, _cmds_rx) = a.install_mock_runtime_for_test();
        a.loading = Some((
            LoginProvider::OpenCodeGo,
            Instant::now() - Duration::from_secs(21),
        ));
        a.catalog_tried[index(LoginProvider::OpenCodeGo)] = true;

        a.restart_runtime();

        assert!(a.loading.is_none());
        assert!(!a.busy());
        assert!(!a.catalog_tried[index(LoginProvider::OpenCodeGo)]);
        a.pump();
        assert!(a.error.is_none());

        // Buscas em threads próprias (Anthropic / Antigravity CLI) não dependem de `self.runtime`.
        let (_ctrl_tx2, _cmds_rx2) = a.install_mock_runtime_for_test();
        a.loading = Some((LoginProvider::Anthropic, Instant::now()));
        a.restart_runtime();
        assert!(matches!(a.loading, Some((LoginProvider::Anthropic, _))));
    }

    #[test]
    fn use_provider_xai_and_disconnect_other_clear_unrelated_runtime_loading() {
        let dir = crate::util::TestDir::new("accounts-restart-loading");
        let auth_file = dir.path().join("auth.json");
        slim_cli::save_api_key_file(&auth_file, ProviderKind::Xai, "sk-xai-test").unwrap();
        slim_cli::save_api_key_file(&auth_file, ProviderKind::OpenCodeZen, "sk-zen-test").unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "accounts::tests::restart_loading_child",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env("HOME", dir.path())
            .env("SLIM_AUTH_FILE", &auth_file)
            .env_remove("SLIM_API_KEY")
            .env_remove("XAI_API_KEY")
            .env_remove("OPENCODE_API_KEY")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    #[ignore]
    fn restart_loading_child() {
        let mut a = Accounts::new(false);
        a.skip_runtime_for_test = true;
        a.refresh_status();

        // 1) `use_provider(Xai)` (catalog == false) reinicia o runtime enquanto OpenCodeGo carregava.
        let (_ctrl_tx1, _cmds_rx1) = a.install_mock_runtime_for_test();
        a.loading = Some((
            LoginProvider::OpenCodeGo,
            Instant::now() - Duration::from_secs(21),
        ));
        a.catalog_tried[index(LoginProvider::OpenCodeGo)] = true;
        a.use_provider(LoginProvider::Xai);
        assert_eq!(a.active, Some(LoginProvider::Xai));
        assert!(a.loading.is_none());
        assert!(!a.busy());
        assert!(!a.catalog_tried[index(LoginProvider::OpenCodeGo)]);
        a.pump();
        assert!(a.error.is_none());

        // 2) `disconnect(OpenCodeZen)` reinicia o runtime enquanto OpenCodeGo carregava.
        let (_ctrl_tx2, _cmds_rx2) = a.install_mock_runtime_for_test();
        a.loading = Some((
            LoginProvider::OpenCodeGo,
            Instant::now() - Duration::from_secs(21),
        ));
        a.catalog_tried[index(LoginProvider::OpenCodeGo)] = true;
        a.disconnect(LoginProvider::OpenCodeZen);
        assert!(a.loading.is_none());
        assert!(!a.busy());
        assert!(!a.catalog_tried[index(LoginProvider::OpenCodeGo)]);
        a.pump();
        assert!(a.error.is_none());
    }

    #[test]
    fn clinepass_cache_catalog_clears_loading_when_inactive_and_advances_missing_catalogs() {
        let mut a = Accounts::new(false);
        let (ctrl_tx, cmds_rx) = a.install_mock_runtime_for_test();
        a.active = Some(LoginProvider::Anthropic);
        a.connected[index(LoginProvider::ClinePass)] = true;
        a.connected[index(LoginProvider::CommandCode)] = true;

        a.load_missing_catalogs();
        assert!(matches!(
            cmds_rx.try_recv(),
            Ok(UiCommand::RefreshClinePassModels)
        ));
        assert!(
            a.loading
                .is_some_and(|(p, _)| p == LoginProvider::ClinePass),
            "ClinePass deve entrar em carregamento ao pedir catálogo faltante"
        );

        ctrl_tx
            .send(UiEvent::ClinePassCatalogLoaded {
                models: vec![view("cline-pass/a", 200_000)],
                source: slim_tui::api::ClinePassCatalogSource::Cache,
            })
            .unwrap();
        a.pump();

        assert!(a.loading.is_none(), "ClinePass Cache deve fechar loading");
        assert!(
            a.error.is_none(),
            "não deve gerar erro falso: {:?}",
            a.error
        );
        assert_eq!(
            a.catalog(LoginProvider::ClinePass).map(|c| c.source),
            Some(Source::Cache)
        );

        a.load_missing_catalogs();
        assert!(matches!(
            cmds_rx.try_recv(),
            Ok(UiCommand::RefreshCommandCodeModels)
        ));
        assert!(
            a.loading
                .is_some_and(|(p, _)| p == LoginProvider::CommandCode),
            "próximo provedor conectado deve carregar sem esperar CATALOG_TIMEOUT"
        );
    }

    // =========================================================================
    // Property-Based Tests — Batch Z2 (Accounts)
    // =========================================================================

    #[test]
    fn prop_r5_z2_2_use_provider_accepts_env_var_providers_and_preserves_state() {
        let dir = crate::util::TestDir::new("prop-r5-z2-2");
        let auth_file = dir.path().join("auth.json");
        std::fs::write(&auth_file, r#"{"version":1,"providers":{}}"#).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&auth_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let run_profile = |profile: &str, extra_env: &[(&str, &str)]| {
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "accounts::tests::prop_r5_z2_2_child",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env("HOME", dir.path())
            .env("SLIM_AUTH_FILE", &auth_file)
            .env("SLIM_PROP_PROFILE", profile);
            if let Ok(seed) = std::env::var("SLIM_PROP_SEED") {
                cmd.env("SLIM_PROP_SEED", seed);
            }
            for key in [
                "SLIM_API_KEY",
                "CODEX_ACCESS_TOKEN",
                "ANTHROPIC_API_KEY",
                "OPENCODE_API_KEY",
                "CLINEPASS_API_KEY",
                "COMMANDCODE_API_KEY",
                "CMD_API_KEY",
                "XAI_API_KEY",
                "OPEN_DESIGN_API_KEY",
                "DEVIN_API_KEY",
                "ANTIGRAVITY_CLI_TOKEN",
                "QODER_PERSONAL_ACCESS_TOKEN",
            ] {
                cmd.env_remove(key);
            }
            for (k, v) in extra_env {
                cmd.env(k, v);
            }
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "profile {profile} failed:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };

        run_profile(
            "subset_env",
            &[
                ("ANTHROPIC_API_KEY", "sk-ant-env"),
                ("OPENCODE_API_KEY", "sk-opencode-env"),
                ("CLINEPASS_API_KEY", "sk-cline-env"),
                ("ANTIGRAVITY_CLI_TOKEN", "tok-agy-env"),
                ("QODER_PERSONAL_ACCESS_TOKEN", "pat-qoder-env"),
            ],
        );
        run_profile("global_env", &[("SLIM_API_KEY", "sk-global-env")]);
    }

    #[test]
    #[ignore]
    fn prop_r5_z2_2_child() {
        #[derive(Clone, Debug)]
        enum Op {
            Use(usize),
            Refresh,
            AuthEvent(Option<usize>, bool),
            Disconnect(usize),
        }

        #[derive(Clone, Debug)]
        struct Case {
            file_xai_key: bool,
            file_devin_key: bool,
            ops: Vec<Op>,
        }

        let profile = std::env::var("SLIM_PROP_PROFILE").unwrap_or_default();
        let auth_path = std::env::var_os("SLIM_AUTH_FILE")
            .map(PathBuf::from)
            .expect("SLIM_AUTH_FILE");

        let env_connected = |p: LoginProvider| -> bool {
            if profile == "global_env" {
                return true;
            }
            matches!(
                p,
                LoginProvider::Anthropic
                    | LoginProvider::OpenCodeGo
                    | LoginProvider::OpenCodeZen
                    | LoginProvider::ClinePass
                    | LoginProvider::AntigravityCli
                    | LoginProvider::QoderCli
            )
        };

        crate::prop_harness::check_no_shrink(
            "prop_r5_z2_2_child",
            32,
            |r| Case {
                file_xai_key: r.bool(),
                file_devin_key: r.bool(),
                ops: r.vec_of(3, 8, |rng| match rng.usize(4) {
                    0 => Op::Use(rng.usize(PROVIDERS.len())),
                    1 => Op::Refresh,
                    2 => Op::AuthEvent(rng.bool().then(|| rng.usize(PROVIDERS.len())), rng.bool()),
                    _ => Op::Disconnect(rng.usize(PROVIDERS.len())),
                }),
            },
            |c| {
                let mut entries = Vec::new();
                if c.file_xai_key {
                    entries.push(r#""xai":{"api_key":"sk-xai-file"}"#);
                }
                if c.file_devin_key {
                    entries.push(r#""devin":{"api_key":"sk-devin-file"}"#);
                }
                let json = format!(r#"{{"version":1,"providers":{{{}}}}}"#, entries.join(","));
                std::fs::write(&auth_path, json).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&auth_path, std::fs::Permissions::from_mode(0o600))
                        .unwrap();
                }

                let mut a = Accounts::new(false);
                a.skip_runtime_for_test = true;
                a.refresh_status();
                if a.trouble.is_some() {
                    return Err(format!("unexpected trouble: {:?}", a.trouble));
                }

                let mut file_xai = c.file_xai_key;
                let mut file_devin = c.file_devin_key;
                let expected_conn = |p: LoginProvider, fx: bool, fd: bool| -> bool {
                    env_connected(p)
                        || (p == LoginProvider::Xai && fx)
                        || (p == LoginProvider::Devin && fd)
                };

                for op in &c.ops {
                    match op {
                        Op::Use(idx) => {
                            let p = PROVIDERS[*idx].login;
                            let prev_active = a.active;
                            let prev_env_active = a.env_active;
                            let should_ok = expected_conn(p, file_xai, file_devin);
                            a.use_provider(p);
                            if should_ok {
                                if a.error.is_some() {
                                    return Err(format!(
                                        "use_provider({p:?}) failed: {:?}",
                                        a.error
                                    ));
                                }
                                if a.active != Some(p) {
                                    return Err(format!(
                                        "use_provider({p:?}) did not set active: {:?}",
                                        a.active
                                    ));
                                }
                                let is_file_backed = (p == LoginProvider::Xai && file_xai)
                                    || (p == LoginProvider::Devin && file_devin);
                                let want_args: Vec<String> = if !is_file_backed && env_connected(p)
                                {
                                    vec!["--provider".into(), meta(p).store_key.into()]
                                } else {
                                    Vec::new()
                                };
                                if a.runtime_args() != want_args {
                                    return Err(format!(
                                        "runtime_args mismatch for {p:?}: got {:?}, want {want_args:?}",
                                        a.runtime_args()
                                    ));
                                }
                            } else {
                                if !matches!(&a.error, Some((ep, _)) if *ep == p) {
                                    return Err(format!(
                                        "expected error for unconnected {p:?}, got {:?}",
                                        a.error
                                    ));
                                }
                                if a.active != prev_active || a.env_active != prev_env_active {
                                    return Err(
                                        "failed use_provider clobbered active/env_active".into()
                                    );
                                }
                            }
                        }
                        Op::Refresh => {
                            let prev_env = a.env_active;
                            a.refresh_status();
                            if let Some(p) = prev_env
                                && a.active != Some(p)
                            {
                                return Err(format!(
                                    "refresh_status dropped env_active {p:?}: {:?}",
                                    a.active
                                ));
                            }
                        }
                        Op::AuthEvent(opt_idx, auth) => {
                            let prev_env = a.env_active;
                            let prov = opt_idx.map(|i| PROVIDERS[i].login);
                            a.apply(UiEvent::AuthStateChanged {
                                provider: prov,
                                authenticated: *auth,
                            });
                            if prov.is_none()
                                && let Some(p) = prev_env
                                && a.active != Some(p)
                            {
                                return Err(format!(
                                    "AuthStateChanged(None) clobbered env_active {p:?}: {:?}",
                                    a.active
                                ));
                            }
                        }
                        Op::Disconnect(idx) => {
                            let p = PROVIDERS[*idx].login;
                            if p == LoginProvider::Xai {
                                file_xai = false;
                            }
                            if p == LoginProvider::Devin {
                                file_devin = false;
                            }
                            let was_env_active = a.env_active == Some(p);
                            a.disconnect(p);
                            if was_env_active && (a.active.is_some() || a.env_active.is_some()) {
                                return Err("disconnect did not clear env_active".into());
                            }
                            if a.is_connected(p) != expected_conn(p, file_xai, file_devin) {
                                return Err(format!(
                                    "is_connected({p:?}) mismatch after disconnect"
                                ));
                            }
                        }
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_r8_z2_2_use_provider_and_restart_runtime_cancel_in_flight_logins() {
        #[derive(Clone, Debug)]
        enum FlowSetup {
            KeyForm(usize, String),
            Browser(usize, String, Option<String>),
            Saving(usize, String),
            AgyLogin(String),
        }

        #[derive(Clone, Debug)]
        struct Case {
            setup: FlowSetup,
            target_idx: usize,
        }

        crate::prop_harness::check_no_shrink(
            "prop_r8_z2_2_offline",
            48,
            |r| {
                let p_idx = r.usize(PROVIDERS.len());
                let setup = match r.usize(4) {
                    0 => FlowSetup::KeyForm(p_idx, r.ascii_str(12)),
                    1 => FlowSetup::Browser(
                        p_idx,
                        format!("https://auth.example/{}", r.ident(6)),
                        r.bool().then(|| r.ident(6)),
                    ),
                    2 => FlowSetup::Saving(p_idx, r.ident(10)),
                    _ => FlowSetup::AgyLogin(format!("https://agy.example/{}", r.ident(6))),
                };
                Case {
                    setup,
                    target_idx: r.usize(PROVIDERS.len()),
                }
            },
            |c| {
                let mut a = Accounts::demo("");
                let target = PROVIDERS[c.target_idx].login;
                let mut agy_handles = None;

                match &c.setup {
                    FlowSetup::KeyForm(idx, key) => {
                        let p = PROVIDERS[*idx].login;
                        a.key_form = Some((p, key.clone()));
                    }
                    FlowSetup::Browser(idx, url, code) => {
                        let p = PROVIDERS[*idx].login;
                        a.flow = Some(Flow {
                            provider: p,
                            stage: Stage::Browser {
                                url: url.clone(),
                                code: code.clone(),
                            },
                            note: String::new(),
                        });
                    }
                    FlowSetup::Saving(idx, key) => {
                        let p = PROVIDERS[*idx].login;
                        a.flow = Some(Flow {
                            provider: p,
                            stage: Stage::Saving,
                            note: String::new(),
                        });
                        a.key_form = Some((p, key.clone()));
                    }
                    FlowSetup::AgyLogin(url) => {
                        let (ev_tx, ev_rx) = channel::<AgyLoginEvent>();
                        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
                        a.agy_login = Some(AgyLoginTask {
                            cancel_tx,
                            code_tx: None,
                            events_rx: ev_rx,
                        });
                        a.flow = Some(Flow {
                            provider: LoginProvider::AntigravityCli,
                            stage: Stage::Browser {
                                url: url.clone(),
                                code: Some("__MANUAL_CODE__".into()),
                            },
                            note: String::new(),
                        });
                        agy_handles = Some((ev_tx, cancel_rx));
                    }
                }

                a.use_provider(target);
                if a.flow.is_some() || a.key_form.is_some() || a.agy_login.is_some() {
                    return Err("use_provider left login flow/key_form/agy_login active".into());
                }
                if a.active != Some(target) {
                    return Err(format!("expected active={target:?}, got {:?}", a.active));
                }
                if let Some((ev_tx, cancel_rx)) = agy_handles {
                    if !*cancel_rx.borrow() {
                        return Err("agy_login cancel_tx was not signalled".into());
                    }
                    if ev_tx.send(AgyLoginEvent::Done(Ok(()))).is_ok() {
                        return Err("agy_login events_rx remained open".into());
                    }
                    a.pump();
                    if a.active != Some(target) {
                        return Err("late agy pump mutated active".into());
                    }
                }
                Ok(())
            },
        );

        // Testa também restart_runtime direto e erro de use_provider sem cancelar fluxo alheio.
        let dir = crate::util::TestDir::new("prop-r8-z2-2");
        let auth_file = dir.path().join("auth.json");
        slim_cli::save_api_key_file(&auth_file, ProviderKind::Xai, "sk-xai-prop").unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "accounts::tests::prop_r8_z2_2_online_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("HOME", dir.path())
        .env("SLIM_AUTH_FILE", &auth_file);
        if let Ok(seed) = std::env::var("SLIM_PROP_SEED") {
            cmd.env("SLIM_PROP_SEED", seed);
        }
        for key in [
            "SLIM_API_KEY",
            "CODEX_ACCESS_TOKEN",
            "ANTHROPIC_API_KEY",
            "OPENCODE_API_KEY",
            "CLINEPASS_API_KEY",
            "COMMANDCODE_API_KEY",
            "CMD_API_KEY",
            "XAI_API_KEY",
            "OPEN_DESIGN_API_KEY",
            "DEVIN_API_KEY",
            "ANTIGRAVITY_CLI_TOKEN",
        ] {
            cmd.env_remove(key);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "online child failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    #[ignore]
    fn prop_r8_z2_2_online_child() {
        crate::prop_harness::check_no_shrink(
            "prop_r8_z2_2_online",
            32,
            |r| (r.usize(PROVIDERS.len()), r.bool(), r.bool()),
            |(idx, browser_stage, agy_flow)| {
                let p = PROVIDERS[*idx].login;
                let mut a = Accounts::new(false);
                a.skip_runtime_for_test = true;
                let (_ctrl_tx, cmds_rx) = a.install_mock_runtime_for_test();
                a.refresh_status();

                if *agy_flow {
                    let (_ev_tx, ev_rx) = channel::<AgyLoginEvent>();
                    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
                    a.agy_login = Some(AgyLoginTask {
                        cancel_tx,
                        code_tx: None,
                        events_rx: ev_rx,
                    });
                    a.flow = Some(Flow {
                        provider: LoginProvider::AntigravityCli,
                        stage: Stage::Starting,
                        note: String::new(),
                    });
                    // restart_runtime preserva fluxo do AntigravityCli (independente do runtime).
                    a.restart_runtime();
                    if a.flow.is_none() || *cancel_rx.borrow() {
                        return Err("restart_runtime unexpectedly cancelled Agy flow".into());
                    }
                    // use_provider para provedor sem login (não Xai) deve falhar sem cancelar fluxo.
                    if p != LoginProvider::Xai {
                        a.use_provider(p);
                        if a.flow.is_none() || a.error.is_none() || *cancel_rx.borrow() {
                            return Err("failed use_provider cancelled unrelated Agy flow".into());
                        }
                    }
                    // use_provider(Xai) tem sucesso e cancela o fluxo Agy.
                    a.use_provider(LoginProvider::Xai);
                    if a.flow.is_some() || a.agy_login.is_some() || !*cancel_rx.borrow() {
                        return Err("successful use_provider(Xai) did not cancel Agy flow".into());
                    }
                } else {
                    let flow_prov =
                        if matches!(p, LoginProvider::AntigravityCli | LoginProvider::QoderCli) {
                            LoginProvider::OpenAiCodex
                        } else {
                            p
                        };
                    a.flow = Some(Flow {
                        provider: flow_prov,
                        stage: if *browser_stage {
                            Stage::Browser {
                                url: "https://example.test/auth".into(),
                                code: Some("1234".into()),
                            }
                        } else {
                            Stage::Starting
                        },
                        note: String::new(),
                    });
                    a.key_form = Some((flow_prov, "sk-pending".into()));
                    a.restart_runtime();
                    if !matches!(cmds_rx.try_recv(), Ok(UiCommand::CancelLogin)) {
                        return Err("restart_runtime did not send CancelLogin before drop".into());
                    }
                    if a.flow.is_some() || a.key_form.is_some() {
                        return Err(
                            "restart_runtime did not clear runtime-backed flow/key_form".into()
                        );
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_r9_z2_2_restart_runtime_clears_runtime_backed_loading_and_preserves_thread_backed() {
        #[derive(Clone, Debug)]
        struct Case {
            provider_idx: usize,
            elapsed_secs: u64,
            initial_tried: bool,
            cat_kind: u8,
        }

        let catalog_providers: Vec<usize> = PROVIDERS
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.catalog.then_some(i))
            .collect();

        crate::prop_harness::check_no_shrink(
            "prop_r9_z2_2_direct",
            48,
            |r| Case {
                provider_idx: *r.pick(&catalog_providers),
                elapsed_secs: r.range(0, 30) as u64,
                initial_tried: r.bool(),
                cat_kind: r.usize(4) as u8,
            },
            |c| {
                let p = PROVIDERS[c.provider_idx].login;
                let mut a = Accounts::new(true);
                let (_ctrl_tx, _cmds_rx) = a.install_mock_runtime_for_test();
                a.catalogs[index(p)] = match c.cat_kind {
                    0 => None,
                    1 => Some(Catalog {
                        models: vec![],
                        source: Source::Bundled,
                    }),
                    2 => Some(Catalog {
                        models: vec![],
                        source: Source::Cache,
                    }),
                    _ => Some(Catalog {
                        models: vec![],
                        source: Source::Live,
                    }),
                };
                a.catalog_tried[index(p)] = c.initial_tried;
                let expected_lacks = a.lacks_account_list(p);
                a.loading = Some((p, Instant::now() - Duration::from_secs(c.elapsed_secs)));

                a.restart_runtime();

                let is_thread_backed = matches!(
                    p,
                    LoginProvider::Anthropic
                        | LoginProvider::AntigravityCli
                        | LoginProvider::QoderCli
                );
                if is_thread_backed {
                    if !matches!(a.loading, Some((lp, _)) if lp == p) {
                        return Err(format!(
                            "thread-backed loading for {p:?} was wrongly cleared: {:?}",
                            a.loading
                        ));
                    }
                } else {
                    if a.loading.is_some() {
                        return Err(format!("runtime-backed loading for {p:?} was not cleared"));
                    }
                    let want_tried = if expected_lacks {
                        false
                    } else {
                        c.initial_tried
                    };
                    if a.catalog_tried[index(p)] != want_tried {
                        return Err(format!(
                            "catalog_tried mismatch for {p:?}: got {}, want {want_tried}",
                            a.catalog_tried[index(p)]
                        ));
                    }
                    a.pump();
                    if a.error.is_some() {
                        return Err(format!(
                            "false timeout error after restart_runtime for {p:?}: {:?}",
                            a.error
                        ));
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_r10_z2_1_clinepass_cache_and_catalog_loading_do_not_hang_or_block_queue() {
        #[derive(Clone, Debug)]
        struct Case {
            active_idx: Option<usize>,
            use_live: bool,
            model_names: Vec<String>,
            connect_command_code: bool,
            connect_opencode_go: bool,
        }

        crate::prop_harness::check(
            "prop_r10_z2_1",
            48,
            |r| {
                let active_idx = if r.bool() {
                    Some(r.usize(PROVIDERS.len()))
                } else {
                    None
                };
                let model_names = r.vec_of(0, 4, |rng| {
                    format!(
                        "cline-pass/{}-{}",
                        rng.ident(5),
                        rng.utf8_str(2).replace('\0', "")
                    )
                });
                Case {
                    active_idx,
                    use_live: r.bool(),
                    model_names,
                    connect_command_code: r.bool(),
                    connect_opencode_go: r.bool(),
                }
            },
            |c| {
                if !c.model_names.is_empty() {
                    let mut smaller = c.model_names.clone();
                    smaller.pop();
                    vec![Case {
                        model_names: smaller,
                        ..c.clone()
                    }]
                } else {
                    Vec::new()
                }
            },
            |c| {
                let mut a = Accounts::new(false);
                let (ctrl_tx, cmds_rx) = a.install_mock_runtime_for_test();
                a.active = c.active_idx.map(|i| PROVIDERS[i].login);
                a.connected[index(LoginProvider::ClinePass)] = true;
                a.connected[index(LoginProvider::CommandCode)] = c.connect_command_code;
                a.connected[index(LoginProvider::OpenCodeGo)] = c.connect_opencode_go;
                if c.active_idx
                    .is_some_and(|i| PROVIDERS[i].login == LoginProvider::Anthropic)
                {
                    // Marca Anthropic conectado apenas se ativo? Não é necessário; só ClinePass/Go/CommandCode estão conectados.
                }

                a.load_missing_catalogs();
                let mut first_cmd = cmds_rx.try_recv().ok();
                if matches!(first_cmd, Some(UiCommand::RefreshOpenCodeModels)) {
                    // OpenCodeGo vem antes de ClinePass em PROVIDERS: fecha OpenCodeGo com Live primeiro.
                    if !matches!(a.loading, Some((LoginProvider::OpenCodeGo, _))) {
                        return Err("expected OpenCodeGo loading".into());
                    }
                    ctrl_tx
                        .send(UiEvent::OpenCodeCatalogLoaded {
                            models: vec![view("go/m1", 128_000)],
                            source: slim_tui::api::OpenCodeCatalogSource::Cache,
                        })
                        .unwrap();
                    a.pump();
                    if a.loading.is_none() {
                        return Err("OpenCodeGo Cache must keep loading until Live".into());
                    }
                    ctrl_tx
                        .send(UiEvent::OpenCodeCatalogLoaded {
                            models: vec![view("go/m1", 128_000)],
                            source: slim_tui::api::OpenCodeCatalogSource::Live,
                        })
                        .unwrap();
                    a.pump();
                    if a.loading.is_some() {
                        return Err("OpenCodeGo Live must clear loading".into());
                    }
                    a.load_missing_catalogs();
                    first_cmd = cmds_rx.try_recv().ok();
                }

                if !matches!(first_cmd, Some(UiCommand::RefreshClinePassModels)) {
                    return Err(format!(
                        "expected RefreshClinePassModels, got {first_cmd:?}"
                    ));
                }
                if !matches!(a.loading, Some((LoginProvider::ClinePass, _))) {
                    return Err("ClinePass did not enter loading".into());
                }

                let views: Vec<OpenCodeModelView> = c
                    .model_names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| view(n, 100_000 + (i as u64) * 1000))
                    .collect();
                let src = if c.use_live {
                    slim_tui::api::ClinePassCatalogSource::Live
                } else {
                    slim_tui::api::ClinePassCatalogSource::Cache
                };
                ctrl_tx
                    .send(UiEvent::ClinePassCatalogLoaded {
                        models: views,
                        source: src,
                    })
                    .unwrap();
                a.pump();

                if a.loading.is_some() {
                    return Err(format!(
                        "ClinePass {src:?} left loading stuck: {:?}",
                        a.loading
                    ));
                }
                if a.error.is_some() {
                    return Err(format!("unexpected error on ClinePass: {:?}", a.error));
                }
                let want_src = if c.use_live {
                    Source::Live
                } else {
                    Source::Cache
                };
                let got_cat = a.catalog(LoginProvider::ClinePass);
                if got_cat.map(|cat| (cat.source, cat.models.len()))
                    != Some((want_src, c.model_names.len()))
                {
                    return Err(format!("ClinePass catalog mismatch: {got_cat:?}"));
                }

                a.load_missing_catalogs();
                let next_cmd = cmds_rx.try_recv().ok();
                if c.connect_command_code {
                    if !matches!(next_cmd, Some(UiCommand::RefreshCommandCodeModels)) {
                        return Err(format!(
                            "queue blocked after ClinePass; expected RefreshCommandCodeModels, got {next_cmd:?}"
                        ));
                    }
                } else if next_cmd.is_some() {
                    return Err(format!("unexpected next command: {next_cmd:?}"));
                }
                Ok(())
            },
        );
    }

    #[test]
    fn codex_not_poisoned_by_next_missing_catalog_when_inactive() {
        let mut a = Accounts::new(true);
        a.connected[index(LoginProvider::OpenAiCodex)] = true;
        a.connected[index(LoginProvider::Anthropic)] = true;
        a.active = Some(LoginProvider::Anthropic);
        a.catalog_tried[index(LoginProvider::Anthropic)] = true;

        // While Anthropic is active, Codex must be skipped without marking catalog_tried.
        assert_eq!(a.next_missing_catalog(), None);
        assert!(!a.catalog_tried[index(LoginProvider::OpenAiCodex)]);

        // Once Codex becomes active, it is immediately eligible for live catalog refresh.
        a.active = Some(LoginProvider::OpenAiCodex);
        assert_eq!(a.next_missing_catalog(), Some(LoginProvider::OpenAiCodex));
        assert!(a.catalog_tried[index(LoginProvider::OpenAiCodex)]);
    }

    #[test]
    fn use_provider_for_run_switches_active_without_restarting_runtime_or_cancelling_flow() {
        let mut a = Accounts::new(false);
        a.skip_runtime_for_test = true;
        let (_ctrl_tx, cmds_rx) = a.install_mock_runtime_for_test();
        a.connected[index(LoginProvider::Anthropic)] = true;
        a.connected[index(LoginProvider::OpenAiCodex)] = true;
        a.active = Some(LoginProvider::Anthropic);
        a.default_model = Some("claude-sonnet-4-6".into());
        a.flow = Some(Flow {
            provider: LoginProvider::Xai,
            stage: Stage::Starting,
            note: String::new(),
        });

        a.use_provider_for_run(LoginProvider::OpenAiCodex);

        assert_eq!(a.active, Some(LoginProvider::OpenAiCodex));
        assert_eq!(a.default_model, None);
        assert!(
            a.runtime.is_some(),
            "use_provider_for_run must not tear down or restart accounts runtime on UI thread"
        );
        assert!(
            a.flow.is_some(),
            "use_provider_for_run must not cancel an unrelated active login flow"
        );
        assert!(cmds_rx.try_recv().is_err());
        assert!(a.notices.is_empty());

        // PL-3: AuthStateChanged must not clobber run_override set by use_provider_for_run.
        a.apply(UiEvent::AuthStateChanged {
            provider: Some(LoginProvider::Anthropic),
            authenticated: true,
        });
        assert_eq!(a.active, Some(LoginProvider::OpenAiCodex));

        // PL-6: scoped live catalog unavailable, stale fetch_gen ignored after disconnect,
        // and runtime gone preserves standalone AntigravityCli flow + Anthropic fetch.
        a.refresh_models(LoginProvider::Anthropic);
        let stale_gen = a.fetch_gen[index(LoginProvider::Anthropic)];
        a.apply(UiEvent::Notification {
            message: "OpenCode Go live catalog unavailable; using cache/fallback: 503".into(),
        });
        assert!(
            a.loading
                .is_some_and(|(l, _)| l == LoginProvider::Anthropic),
            "unrelated provider failure must not clear Anthropic loading"
        );
        assert!(matches!(&a.error, Some((LoginProvider::OpenCodeGo, _))));

        // Runtime disconnect leaves standalone Anthropic loading and Xai/Agy scoping intact.
        let (ctrl_tx, _cmds2) = a.install_mock_runtime_for_test();
        drop(ctrl_tx);
        a.flow = Some(Flow {
            provider: LoginProvider::AntigravityCli,
            stage: Stage::Starting,
            note: String::new(),
        });
        a.pump();
        assert!(
            a.flow.is_some()
                && a.loading
                    .is_some_and(|(l, _)| l == LoginProvider::Anthropic),
            "runtime disconnect must not wipe standalone Antigravity flow or Anthropic loading"
        );

        // Stale Anthropic generation (or post-disconnect fetch) is discarded.
        a.offline = true;
        a.disconnect(LoginProvider::Anthropic);
        a.fetched
            .0
            .send((
                LoginProvider::Anthropic,
                stale_gen,
                Ok(vec![Model {
                    id: "stale".into(),
                    name: "Stale".into(),
                    context_tokens: 0,
                    efforts: Vec::new(),
                }]),
            ))
            .unwrap();
        a.pump();
        assert!(
            !a.catalog(LoginProvider::Anthropic)
                .is_some_and(|c| c.models.iter().any(|m| m.id == "stale"))
        );
    }

    #[test]
    fn restart_runtime_clears_inflight_flow_and_loading_while_runtime_spawning() {
        let mut a = Accounts::new(true);
        let (_tx, rx) = channel();
        a.runtime_spawning = Some(rx);
        a.pending_commands.push(UiCommand::CancelLogin);
        a.flow = Some(Flow {
            provider: LoginProvider::OpenAiCodex,
            stage: Stage::Starting,
            note: String::new(),
        });
        a.key_form = Some((LoginProvider::OpenAiCodex, "sk-pending".into()));
        a.loading = Some((LoginProvider::OpenCodeGo, Instant::now()));
        a.catalog_tried[index(LoginProvider::OpenCodeGo)] = true;

        a.restart_runtime();

        assert!(a.runtime_spawning.is_none());
        assert!(a.pending_commands.is_empty());
        assert!(a.flow.is_none());
        assert!(a.key_form.is_none());
        assert!(a.loading.is_none());
        assert!(!a.catalog_tried[index(LoginProvider::OpenCodeGo)]);

        // Standalone AntigravityCli flow and Anthropic loading remain intact when spawning restarts.
        let (_tx2, rx2) = channel();
        a.runtime_spawning = Some(rx2);
        a.flow = Some(Flow {
            provider: LoginProvider::AntigravityCli,
            stage: Stage::Starting,
            note: String::new(),
        });
        a.loading = Some((LoginProvider::Anthropic, Instant::now()));
        a.restart_runtime();
        assert!(
            a.flow
                .as_ref()
                .is_some_and(|f| f.provider == LoginProvider::AntigravityCli)
        );
        assert!(
            a.loading
                .is_some_and(|(p, _)| p == LoginProvider::Anthropic)
        );
    }

    #[test]
    fn pump_clears_runtime_backed_flow_and_loading_when_spawn_channel_disconnects() {
        let mut a = Accounts::new(true);
        let (tx, rx) = channel::<Result<RuntimeSlot, String>>();
        drop(tx);
        a.runtime_spawning = Some(rx);
        a.pending_commands.push(UiCommand::CancelLogin);
        a.flow = Some(Flow {
            provider: LoginProvider::OpenAiCodex,
            stage: Stage::Starting,
            note: String::new(),
        });
        a.loading = Some((LoginProvider::OpenCodeGo, Instant::now()));

        a.pump();

        assert!(a.runtime_spawning.is_none());
        assert!(a.pending_commands.is_empty());
        assert!(a.trouble.is_some());
        assert!(a.flow.is_none());
        assert!(a.loading.is_none());

        // Standalone AntigravityCli flow and Anthropic loading remain intact on spawn disconnect.
        let (tx2, rx2) = channel::<Result<RuntimeSlot, String>>();
        drop(tx2);
        a.runtime_spawning = Some(rx2);
        a.flow = Some(Flow {
            provider: LoginProvider::AntigravityCli,
            stage: Stage::Starting,
            note: String::new(),
        });
        a.loading = Some((LoginProvider::Anthropic, Instant::now()));

        a.pump();

        assert!(
            a.flow
                .as_ref()
                .is_some_and(|f| f.provider == LoginProvider::AntigravityCli)
        );
        assert!(
            a.loading
                .is_some_and(|(p, _)| p == LoginProvider::Anthropic)
        );
    }

    #[test]
    fn runtime_slot_drop_order_terminates_without_deadlock_when_lanes_saturated() {
        let dir = crate::util::TestDir::new("runtime-slot-drop");
        let auth_file = dir.path().join("auth.json");
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "accounts::tests::runtime_slot_drop_order_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("HOME", dir.path())
        .env("SLIM_AUTH_FILE", &auth_file);
        for key in [
            "SLIM_API_KEY",
            "CODEX_ACCESS_TOKEN",
            "ANTHROPIC_API_KEY",
            "OPENCODE_API_KEY",
            "CLINEPASS_API_KEY",
            "COMMANDCODE_API_KEY",
            "CMD_API_KEY",
            "XAI_API_KEY",
            "OPEN_DESIGN_API_KEY",
            "DEVIN_API_KEY",
            "ANTIGRAVITY_CLI_TOKEN",
        ] {
            cmd.env_remove(key);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "child failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    #[ignore]
    fn runtime_slot_drop_order_child() {
        let dir = crate::util::TestDir::new("runtime-slot-drop-child");
        let extras = || slim_cli::EmbeddedRuntimeExtras {
            external_code_intelligence_managed: true,
            disable_subagents: true,
            disable_mcp: true,
            ..Default::default()
        };
        let drop_promptly = |slot: RuntimeSlot, label: &str| {
            let (done_tx, done_rx) = channel();
            let jh = std::thread::spawn(move || {
                drop(slot);
                let _ = done_tx.send(());
            });
            assert!(
                done_rx.recv_timeout(Duration::from_secs(3)).is_ok(),
                "RuntimeSlot drop deadlocked with saturated {label} lane"
            );
            jh.join().unwrap();
        };

        // 1. Saturate bounded `events` control lane (256 capacity).
        let (handle, channels, _) =
            slim_cli::spawn_embedded_runtime_deferred_with_extras(Vec::new(), dir.path(), extras())
                .unwrap();
        channels
            .commands
            .send(UiCommand::SetMode(slim_core::OperatingMode::Auto))
            .unwrap();
        let _ = channels
            .events
            .recv_timeout(Duration::from_secs(2))
            .expect("worker processed initial SetMode");
        while channels.events.try_recv().is_ok() {}
        while channels.events_data.try_recv().is_ok() {}
        for _ in 0..300 {
            channels
                .commands
                .send(UiCommand::SetMode(slim_core::OperatingMode::Auto))
                .unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
        drop_promptly(
            RuntimeSlot {
                channels,
                _handle: Some(handle),
            },
            "events",
        );

        // 2. Saturate bounded `events_data` stream lane (1024 capacity).
        let (handle, channels, _) =
            slim_cli::spawn_embedded_runtime_deferred_with_extras(Vec::new(), dir.path(), extras())
                .unwrap();
        channels.commands.send(UiCommand::NewSession).unwrap();
        let _ = channels
            .events_data
            .recv_timeout(Duration::from_secs(2))
            .expect("worker processed initial NewSession");
        while channels.events.try_recv().is_ok() {}
        while channels.events_data.try_recv().is_ok() {}
        for _ in 0..500 {
            channels.commands.send(UiCommand::NewSession).unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
        drop_promptly(
            RuntimeSlot {
                channels,
                _handle: Some(handle),
            },
            "events_data",
        );
    }

    #[test]
    fn accounts_workspace_uses_private_data_dir_and_rejects_symlinks() {
        let expected = crate::store::data_dir().join("accounts-workspace");
        assert_eq!(accounts_workspace_path(), expected);

        let dir = crate::util::TestDir::new("accounts-ws");
        let ws = dir.path().join("accounts-workspace");
        prepare_accounts_workspace(&ws).unwrap();
        assert!(ws.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::symlink_metadata(&ws).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);

            std::fs::set_permissions(&ws, std::fs::Permissions::from_mode(0o755)).unwrap();
            prepare_accounts_workspace(&ws).unwrap();
            let tightened = std::fs::symlink_metadata(&ws).unwrap().permissions().mode() & 0o777;
            assert_eq!(tightened, 0o700);

            let target = dir.path().join("real");
            std::fs::create_dir_all(&target).unwrap();
            let link = dir.path().join("sym-ws");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(
                prepare_accounts_workspace(&link).is_err(),
                "link simbólico pré-existente deve ser recusado"
            );
        }

        let file_ws = dir.path().join("file-ws");
        std::fs::write(&file_ws, b"x").unwrap();
        assert!(prepare_accounts_workspace(&file_ws).is_err());
    }

    #[test]
    fn qoder_cli_bundled_catalog_flow_and_offline_disconnect_behave_cleanly() {
        let mut a = Accounts::new(true);
        let q_idx = index(LoginProvider::QoderCli);
        let catalog = a.catalogs[q_idx]
            .as_ref()
            .expect("Qoder CLI bundled catalog");
        assert!(!catalog.models.is_empty());
        assert!(catalog.models.iter().any(|m| m.id == "auto"));

        a.connect(LoginProvider::QoderCli);
        assert_eq!(
            a.flow.as_ref().map(|f| f.provider),
            Some(LoginProvider::QoderCli)
        );
        assert_eq!(a.flow.as_ref().map(|f| &f.stage), Some(&Stage::Starting));
        a.restart_runtime();
        assert!(
            a.flow
                .as_ref()
                .is_some_and(|f| f.provider == LoginProvider::QoderCli),
            "standalone QoderCli flow must survive runtime restart"
        );
        a.cancel();
        assert!(a.flow.is_none());

        a.connected[q_idx] = true;
        a.active = Some(LoginProvider::QoderCli);
        a.disconnect(LoginProvider::QoderCli);
        assert!(!a.connected[q_idx]);
        assert!(a.qoder_disconnected_locally);
        assert!(
            a.notices
                .last()
                .is_some_and(|(ok, msg)| !*ok && msg.contains("/logout no qodercli"))
        );
    }

    #[test]
    fn qoder_login_completion_triggers_single_catalog_refresh() {
        let mut a = Accounts::new(true);
        let q_idx = index(LoginProvider::QoderCli);
        let gen_before = a.fetch_gen[q_idx];

        let (ev_tx, ev_rx) = channel::<QoderLoginEvent>();
        let (cancel_tx, _cancel_rx) = tokio::sync::watch::channel(false);
        a.qoder_login = Some(QoderLoginTask {
            cancel_tx,
            events_rx: ev_rx,
        });
        a.flow = Some(Flow {
            provider: LoginProvider::QoderCli,
            stage: Stage::Starting,
            note: String::new(),
        });
        ev_tx.send(QoderLoginEvent::Done(Ok(()))).unwrap();

        a.pump();

        assert!(a.qoder_login.is_none());
        assert!(a.flow.is_none());
        assert!(a.connected[q_idx]);
        assert!(a.qoder_cli_logged_in);
        assert_eq!(a.active, Some(LoginProvider::QoderCli));
        assert_eq!(
            a.fetch_gen[q_idx],
            gen_before + 1,
            "completing Qoder login must trigger exactly one catalog refresh"
        );
    }
}
