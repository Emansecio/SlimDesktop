//! Harness nativo: o Slim roda dentro do processo do Slim Desktop, sem CLI nem processo filho.
//! Usa a mesma inicialização do Slim no terminal (config, login guardado com renovação de
//! OAuth, sessões duráveis em `.slim/sessions`) e traduz os eventos dele para a conversa.
//!
//! Cada conversa tem um motor vivo (o mesmo `run_worker` do terminal), dono de uma thread que
//! o guarda enquanto ele vive: as mensagens seguintes vão para ele. Assim os jobs em segundo
//! plano, o MCP, o LSP e o raciocínio do provedor seguem de uma mensagem para a outra, e um job
//! que termina com a conversa parada acorda o agente como no terminal.

use crate::agent::{
    AgentEvent, AgentKind, AskKind, Autonomy, MAX_TOOL_OUTPUT, Reply, RunHandle, RunRequest,
    STOP_GRACE, SwarmRun, int_br,
};
use crate::util::lock_unpoisoned as lock;
use slim_core::OperatingMode;
use slim_core::runtime::ShellJobInfo;
pub use slim_core::runtime::{SubagentInfo, SubagentStatus, SubagentStep};
use slim_tui::api::{
    ContentHandle, ContentRequestId, InteractionRequestId, McpServerView, McpStatusView,
    PageCursor, PromptAdmission, PromptGeneration, PromptId, PromptOrigin, ReasoningEffort,
    UiChannels, UiCommand, UiEvent, WakeSignal,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Depois de recusar a mensagem, o Slim explica o motivo logo em seguida; espera-se isto por ele.
const REFUSAL_WAIT: Duration = Duration::from_millis(500);
/// Teto da espera de um motor parado (acorda já pelo `WakeSignal`, e na hora certa dos prazos de
/// ociosidade: ver `idle_wait`). Só uma rede de segurança: um motor parado não precisa acordar
/// dez vezes por segundo para conferir prazos de segundos e de minutos.
const IDLE_WAIT_MAX: Duration = Duration::from_secs(60);
/// Motor parado e sem job rodando fecha depois disto (a próxima mensagem retoma a sessão).
const IDLE_LIFE: Duration = Duration::from_secs(15 * 60);
/// Vida reduzida para motores ociosos leves (standby ou prefixo pequeno < 10k tokens).
const IDLE_LIFE_LIGHT: Duration = Duration::from_secs(5 * 60);
/// Depois que um job termina, o motor parado espera isto antes de poder fechar: o Slim avisa os
/// jobs a cada 1 s e acorda o agente a cada 0,5 s, e o fim do job só chega ao modelo por esse
/// despertar (fechar antes perde o resultado).
const WAKE_GRACE: Duration = Duration::from_secs(3);
/// Motores parados ao mesmo tempo, no máximo: passou disto, fecha o mais antigo sem job.
const MAX_IDLE: usize = 5;
/// Quanto se espera o motor antigo de uma conversa fechar antes de abrir outro no mesmo arquivo.
const HANDOFF_WAIT: Duration = Duration::from_secs(10);
/// Quanto o fim da resposta espera a saída completa das ferramentas chegar.
const PAGE_WAIT: Duration = Duration::from_secs(2);
/// Teto do que se lê da saída completa de uma ferramenta: o mesmo que o Slim guarda dela (2 MiB,
/// em páginas de 16 KiB). Lê-se até o fim de verdade porque a exibição guarda o começo e o fim
/// (`Page`): parando antes, o "fim" mostrado era o meio da saída, e o erro costuma estar no fim.
/// A memória não cresce com isso: de cada página só ficam as pontas.
const PAGE_CAP: usize = 2 * 1024 * 1024;
/// Teto da espera normal por evento no loop event-driven do host (acorda já pelo `WakeSignal`).
const DRIVE_WAIT_MAX: Duration = Duration::from_millis(250);
const DRIVE_DEADLINE_CAP: Duration = Duration::from_millis(50);
/// Aviso do Slim quando a caixa de mensagens em trânsito está cheia.
const STEER_LIMIT: &str = "Limite de mensagens em trânsito atingido";
/// Resposta de uma pergunta que a pessoa não respondeu (o Slim não aceita pergunta recusada).
const DECLINED: &str = "The user chose not to answer this question.";
/// Quanto se espera o Slim confirmar o modo e as imagens antes de mandar a mensagem.
const GATE_WAIT: Duration = Duration::from_secs(5);
/// Imagens por mensagem, no máximo (o limite do Slim).
const MAX_IMAGES: usize = 8;
/// Recusas do Slim quando ele já trabalha numa execução que começou sozinho (um job acordou o
/// agente no mesmo instante em que a mensagem chegou): a mensagem vai quando essa acabar.
const BUSY_PROMPT: &str = "Aguarde ou cancele a execução antes de enviar um prompt";
const BUSY_MODE: &str = "Aguarde ou cancele a execução antes de trocar o modo";
const BUSY: &str = "Já há uma execução ativa";
/// Aviso do Slim quando um job que terminou acorda o agente.
const JOB_WAKE: &str = "Job em segundo plano concluído";
/// Avisos do Slim depois de `/mcp trust` e `/mcp untrust`: o LSP só relê a confiança ao abrir.
const TRUST_CHANGED: [&str; 2] = [
    "mcp: projeto confiável",
    "mcp: projeto marcado como nunca confiar",
];
/// Extensões que o Slim manda ao modelo como imagem (as mesmas do `--image` e do `/image`).
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// Quanto o motor aberto sem mensagem espera o Slim retomar a sessão (ele lê e confere o arquivo
/// inteiro; numa conversa longa leva alguns segundos).
const RESUME_WAIT: Duration = Duration::from_secs(20);
/// Retomada confirmada: quanto ainda se espera o aviso que fecha a retomada (os avisos dela vêm
/// antes dele, e nenhum deve cair no que vem depois).
const RESUMED_WAIT: Duration = Duration::from_secs(1);
/// O aviso do Slim que fecha a retomada pelo `ResumeSession`.
const RESUMED: &str = "Sessão retomada. Envie um prompt para continuar.";
/// Recusas do Slim ao `ResumeSession` (o motor segue sem a sessão, e a próxima mensagem abriria
/// outra): o começo de cada aviso.
const RESUME_REFUSALS: [&str; 5] = [
    "Identificador de sessão inválido",
    "Sessão não encontrada neste diretório",
    "A sessão está em uso por outro processo",
    "Sessão não pode ser retomada",
    "A sessão não tem conversa concluída para retomar",
];
/// O Slim abriu uma sessão nova no motor de uma conversa que já tinha a dela.
const SESSION_FORKED: &str = "O Slim abriu uma sessão nova no lugar da desta conversa (a retomada não valeu). O Slim desta conversa fechou para não seguir sem o histórico; mande de novo para ele reabrir a sessão dela.";
/// O Slim abriu sem login para o provedor do motor.
const NO_PROVIDER: &str = "No provider connected. Use /login.";
/// O mesmo para a pessoa (o app confere de novo os logins quando ele aparece).
pub const NO_PROVIDER_PT: &str = "O Slim desta conversa abriu sem o login do provedor dela. Confira o provedor em Configurações → Provedores e mande de novo: a próxima mensagem abre o Slim com o login guardado.";
/// Jobs que terminaram guardados por motor, os mais recentes (o `/jobs` do terminal mostra todos
/// os da sessão enquanto ela vive).
const JOB_HISTORY: usize = 20;

/// Confirmação de troca de modelo emitida pelo CLI no terminal (suprimida na conversa gráfica).
const MODEL_APPLIED_PREFIX: &str = "Modelo aplicado nesta sessão";

mod attachments;
mod commands;
mod control;
mod host;
mod models;
mod oneshot;
mod pool;
mod project;

#[cfg(test)]
mod tests;

pub use attachments::{
    SessionHandoffSummary, build_args, carries_attachments, engine_mode, prompt_text,
    session_handoff_summary, session_path, workspace_skills,
};
pub use commands::{compact, mcp, mcp_command, user_shell};
pub use control::Control;
#[cfg(test)]
pub(crate) use control::{FakeJobs, scripted_run, scripted_run_with_steers};
pub use host::{
    Recovery, has_undo_rewind, preview_turn_restore, recover_session, rewind_turn, session_turns,
    spawn, spawn_silent, undo_last_rewind,
};
pub use models::{prewarm, prewarm_connected_http_providers};
pub use oneshot::{OneshotRequest, run_oneshot};
pub use pool::{
    ContextTelemetry, JobView, Notice, SubagentPulse, apply_subagent_default, background_shell,
    close_engine, compact_live, compaction_policy_for, context_telemetry_snapshot, demo_jobs,
    demo_live_subagents, finished_jobs, has_live_engine, init_subagent_default, job_control,
    job_output, jobs, jobs_snapshot, live_elapsed_ms, live_mcp_action, live_mcp_revision,
    live_mcp_servers, maybe_keep_alive, notify_project_trust_changed_async, reload_live_mcp_async,
    retire_idle_engines, running_jobs, running_subagents, set_mode, shutdown_engines,
    subagent_cancel, subagent_message, subagent_pause, subagent_resume, subagent_usage_revision,
    subagents_arc, subagents_pulse, subagents_snapshot, take_adopted, take_notices,
    update_live_context_window, with_live_subagents,
};
#[cfg(test)]
pub(crate) use pool::{clear_test_live_context, demo_jobs_with_ids, record_test_weighted_usage};
pub(crate) use project::clip_ends;
pub(crate) use project::is_routine_context_prune_notice;
#[cfg(test)]
pub(crate) use project::tool_input as test_tool_input;

use attachments::*;
use control::*;
use host::*;
use models::*;
use pool::*;
use project::*;
