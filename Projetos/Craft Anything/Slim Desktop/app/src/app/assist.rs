//! Assistências pontuais via chamadas efêmeras (`slim::run_oneshot`):
//! títulos automáticos, rascunho de mensagem de commit e revisão cruzada em modo somente leitura.

use super::*;
use crate::accounts::{self, Accounts, Catalog};
use crate::slim::{OneshotRequest, run_oneshot};
use slim_core::OperatingMode;
use slim_core::runtime::CancellationToken;
use slim_tui::api::LoginProvider;
use std::path::{Path, PathBuf};

pub(super) const MAX_REVIEW_BRIEF_BYTES: usize = 16 * 1024;
pub(super) const MAX_COMMIT_DIFF_BYTES: usize = 12 * 1024;
const MAX_TITLE_CHARS: usize = 60;

use crate::text_util::truncate_utf8;

fn default_review_model(provider: LoginProvider, catalog: Option<&Catalog>) -> String {
    if let Some(cat) = catalog
        && let Some(first) = cat.models.first()
    {
        return first.id.clone();
    }
    match provider {
        LoginProvider::Anthropic => "claude-sonnet-5-5".into(),
        LoginProvider::OpenAiCodex => "gpt-5.6-sol".into(),
        LoginProvider::OpenCodeGo => slim_core::provider::OPENCODE_GO_DEFAULT_MODEL.into(),
        LoginProvider::OpenCodeZen => slim_core::provider::OPENCODE_ZEN_DEFAULT_MODEL.into(),
        LoginProvider::ClinePass => slim_core::provider::CLINEPASS_DEFAULT_MODEL.into(),
        LoginProvider::CommandCode => slim_core::provider::COMMANDCODE_DEFAULT_MODEL.into(),
        LoginProvider::Xai => slim_core::provider::XAI_DEFAULT_MODEL.into(),
        LoginProvider::OpenDesign => slim_core::provider::OPEN_DESIGN_DEFAULT_MODEL.into(),
        LoginProvider::Devin => slim_core::provider::DEVIN_DEFAULT_MODEL.into(),
        LoginProvider::AntigravityCli => slim_core::provider::ANTIGRAVITY_DEFAULT_MODEL.into(),
        LoginProvider::QoderCli => slim_core::provider::QODER_DEFAULT_MODEL.into(),
    }
}

fn pick_fast_catalog_model(catalog: &Catalog) -> Option<String> {
    catalog
        .models
        .iter()
        .find(|m| accounts::is_fast_model_id(&m.id))
        .map(|m| m.id.clone())
}

/// Escolhe o modelo rápido ideal para tarefas curtas (título e sugestão de commit).
pub(super) fn fast_model_for(
    provider: LoginProvider,
    catalog: Option<&Catalog>,
    fallback: &str,
) -> String {
    // Quando há catálogo real/em cache, prioriza modelos rápidos realmente disponíveis na conta.
    if let Some(cat) = catalog
        && cat.source != accounts::Source::Bundled
        && let Some(hit) = pick_fast_catalog_model(cat)
    {
        return hit;
    }
    match provider {
        LoginProvider::Anthropic => "claude-haiku-5-5".into(),
        LoginProvider::OpenAiCodex => "gpt-5.6-luna".into(),
        _ => {
            if let Some(cat) = catalog
                && !cat.models.is_empty()
            {
                if let Some(hit) = pick_fast_catalog_model(cat) {
                    return hit;
                }
                if let Some(m) = cat
                    .models
                    .iter()
                    .filter(|m| m.context_tokens > 0)
                    .min_by_key(|m| m.context_tokens)
                {
                    return m.id.clone();
                }
                return cat.models[0].id.clone();
            }
            let fb = fallback.trim();
            if !fb.is_empty() {
                fb.to_string()
            } else {
                default_review_model(provider, None)
            }
        }
    }
}

/// Escolhe um revisor para o turno: prefere outro provedor conectado; com apenas um provedor,
/// escolhe outro modelo do catálogo dele ou cai para o modelo atual em modo somente leitura limpo.
pub(super) fn pick_reviewer(
    accounts: &Accounts,
    cur_provider: Option<LoginProvider>,
    cur_model: &str,
) -> Option<(LoginProvider, String)> {
    if let Some(other) = accounts::PROVIDERS
        .iter()
        .find(|m| accounts.is_connected(m.login) && Some(m.login) != cur_provider)
    {
        let model = default_review_model(other.login, accounts.catalog(other.login));
        return Some((other.login, model));
    }
    let prov = cur_provider
        .filter(|p| accounts.is_connected(*p))
        .or_else(|| accounts.active.filter(|p| accounts.is_connected(*p)))
        .or_else(|| {
            accounts::PROVIDERS
                .iter()
                .find(|m| accounts.is_connected(m.login))
                .map(|m| m.login)
        })?;
    let cur = cur_model.trim();
    if let Some(cat) = accounts.catalog(prov)
        && let Some(alt) = cat.models.iter().find(|m| !m.id.eq_ignore_ascii_case(cur))
    {
        return Some((prov, alt.id.clone()));
    }
    let model = if !cur.is_empty() {
        cur.to_string()
    } else if let Some(def) = accounts
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        def.to_string()
    } else {
        default_review_model(prov, accounts.catalog(prov))
    };
    Some((prov, model))
}

fn strip_ci_prefix(s: &str, prefixes: &[&str]) -> Option<String> {
    let low = s.to_lowercase();
    for prefix in prefixes {
        if low.starts_with(prefix) {
            let n = prefix.chars().count();
            return Some(s.chars().skip(n).collect::<String>());
        }
    }
    None
}

fn strip_wrappers(mut s: String, pairs: &[(&str, &str)]) -> String {
    for &(l, r) in pairs {
        if s.starts_with(l) && s.ends_with(r) && s.len() > l.len() + r.len() {
            s = s[l.len()..s.len() - r.len()].trim().to_string();
        }
    }
    s
}

/// Limpa a saída do modelo para título de sessão: linha única, sem aspas, sem markdown,
/// sem ponto final e com no máximo 60 caracteres.
pub(super) fn clean_title(raw: &str) -> Option<String> {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|t| !t.is_empty() && !t.starts_with("```"))?;
    let mut s = line.to_string();
    loop {
        let before = s.clone();
        s = s
            .trim()
            .trim_start_matches(['#', '*', '-', '•', '>', '_'])
            .trim()
            .to_string();
        if let Some(rest) = strip_ci_prefix(&s, &["título:", "titulo:", "title:"]) {
            s = rest.trim_start_matches(['*', '_', ' ']).trim().to_string();
        }
        s = strip_wrappers(
            s,
            &[
                ("**", "**"),
                ("__", "__"),
                ("`", "`"),
                ("\"", "\""),
                ("'", "'"),
                ("“", "”"),
                ("‘", "’"),
                ("«", "»"),
                ("*", "*"),
                ("_", "_"),
            ],
        );
        s = s
            .trim_matches(['"', '\'', '`', '“', '”', '‘', '’'])
            .trim()
            .trim_end_matches(['.', ':', ';'])
            .trim()
            .to_string();
        if s == before {
            break;
        }
    }
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(MAX_TITLE_CHARS).collect();
    let cut = cut
        .trim()
        .trim_end_matches(['.', ':', ';'])
        .trim()
        .to_string();
    (!cut.is_empty()).then_some(cut)
}

/// Limpa a saída do modelo para mensagem de commit: remove cercas de código, prefixo
/// "Commit message:", aspas e ponto final no assunto, mantendo o corpo opcional.
pub(super) fn clean_commit(raw: &str) -> Option<String> {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return None;
    }
    if text.starts_with("```") {
        let lines: Vec<&str> = text.lines().collect();
        let mut slice = lines.as_slice();
        if slice
            .first()
            .is_some_and(|l| l.trim_start().starts_with("```"))
        {
            slice = &slice[1..];
        }
        if slice.last().is_some_and(|l| l.trim().starts_with("```")) {
            slice = &slice[..slice.len() - 1];
        }
        text = slice.join("\n").trim().to_string();
    }
    text = strip_wrappers(text, &[("\"", "\""), ("'", "'"), ("`", "`")]);
    let mut lines: std::collections::VecDeque<String> =
        text.lines().map(|l| l.trim_end().to_string()).collect();
    while lines.front().is_some_and(|l| l.trim().is_empty()) {
        lines.pop_front();
    }
    if let Some(first) = lines.front_mut()
        && let Some(rest) = strip_ci_prefix(
            first.trim(),
            &[
                "commit message:",
                "mensagem de commit:",
                "mensagem do commit:",
                "commit:",
            ],
        )
    {
        *first = rest.trim().to_string();
    }
    while lines.front().is_some_and(|l| l.trim().is_empty()) {
        lines.pop_front();
    }
    let mut subject = lines.pop_front()?.trim().to_string();
    loop {
        let before = subject.clone();
        subject = subject
            .trim_matches(['"', '\'', '`', '*'])
            .trim()
            .trim_end_matches('.')
            .trim()
            .to_string();
        if subject == before {
            break;
        }
    }
    if subject.is_empty() {
        return None;
    }
    while lines.front().is_some_and(|l| l.trim().is_empty()) {
        lines.pop_front();
    }
    while lines.back().is_some_and(|l| l.trim().is_empty()) {
        lines.pop_back();
    }
    if lines.is_empty() {
        Some(subject)
    } else {
        Some(format!(
            "{subject}\n\n{}",
            lines.make_contiguous().join("\n")
        ))
    }
}

/// Monta o pedido de revisão em modo somente leitura, limitado com segurança a <= 16 KB.
pub(super) fn build_review_brief(prompt: &str, files: &[String], diffs: &str) -> String {
    const HEADER: &str = "Revise as alterações deste turno em modo somente leitura. \
Aponte bugs, regressões, casos extremos, problemas de segurança ou requisitos esquecidos. \
Responda em português, de forma concisa em tópicos Markdown citando arquivo e linha quando útil. \
Se estiver tudo sólido, confirme brevemente.\n\n";
    let mut out = String::with_capacity(
        MAX_REVIEW_BRIEF_BYTES.min(HEADER.len() + prompt.len() + diffs.len() + 256),
    );
    out.push_str(HEADER);

    let prompt_cut = truncate_utf8(prompt.trim(), 2048);
    if !prompt_cut.is_empty() {
        out.push_str("## Pedido da pessoa\n");
        out.push_str(prompt_cut);
        if prompt_cut.len() < prompt.trim().len() {
            out.push('…');
        }
        out.push_str("\n\n");
    }

    if !files.is_empty() {
        out.push_str("## Arquivos alterados\n");
        let files_budget = 2048usize;
        let start = out.len();
        for f in files {
            let line = format!("- {f}\n");
            if out.len() - start + line.len() > files_budget {
                out.push_str("- …\n");
                break;
            }
            out.push_str(&line);
        }
        out.push('\n');
    }

    let diff_header = "## Diff\n```diff\n";
    let diff_tail = "\n```\n";
    let trunc_note = "\n… (diff truncado)";
    if !diffs.trim().is_empty()
        && out.len() + diff_header.len() + diff_tail.len() + 32 < MAX_REVIEW_BRIEF_BYTES
    {
        out.push_str(diff_header);
        let avail = MAX_REVIEW_BRIEF_BYTES.saturating_sub(out.len() + diff_tail.len());
        if diffs.len() <= avail {
            out.push_str(diffs);
        } else {
            let body_max = avail.saturating_sub(trunc_note.len());
            out.push_str(truncate_utf8(diffs, body_max));
            out.push_str(trunc_note);
        }
        out.push_str(diff_tail);
    }
    if out.len() > MAX_REVIEW_BRIEF_BYTES {
        out.truncate(truncate_utf8(&out, MAX_REVIEW_BRIEF_BYTES).len());
    }
    out
}

/// Coleta contexto do stage (`git diff --cached` <= 12 KB, lista de arquivos preparados e últimos 8 commits).
pub(super) fn collect_commit_context(dir: &Path) -> Result<String, String> {
    let staged_files =
        crate::workspace::run_git_stdout(dir, &["diff", "--cached", "--name-status"])?;
    if staged_files.trim().is_empty() {
        return Err("Nenhum arquivo preparado (staged) para gerar a mensagem.".into());
    }
    let diff_raw = crate::workspace::run_git_stdout(dir, &["diff", "--cached"])?;
    let recent = crate::workspace::run_git_stdout(dir, &["log", "-n", "8", "--pretty=%s"])
        .unwrap_or_default();

    let mut out = String::new();
    if !recent.trim().is_empty() {
        out.push_str("Commits recentes do repositório (siga o estilo):\n");
        out.push_str(recent.trim());
        out.push_str("\n\n");
    }
    out.push_str("Arquivos preparados:\n");
    out.push_str(staged_files.trim());
    out.push_str("\n\nDiff preparado:\n");
    if diff_raw.len() <= MAX_COMMIT_DIFF_BYTES {
        out.push_str(&diff_raw);
    } else {
        let note = "\n… (diff truncado)";
        let body_max = MAX_COMMIT_DIFF_BYTES.saturating_sub(note.len());
        out.push_str(truncate_utf8(&diff_raw, body_max));
        out.push_str(note);
    }
    Ok(out)
}

enum AssistDone {
    Title {
        sid: u64,
        res: Result<String, String>,
    },
    CommitDraft {
        dir: PathBuf,
        res: Result<String, String>,
    },
    Review {
        sid: u64,
        msg_idx: usize,
        req_id: u64,
        res: Result<String, String>,
    },
}

enum ReviewStatus {
    Running(CancellationToken),
    Done(String),
    Error(String),
}

struct TurnReview {
    req_id: u64,
    provider_name: String,
    model: String,
    open: bool,
    status: ReviewStatus,
}

#[derive(Default)]
pub(super) struct AssistState {
    ch: bg::BgQueue<AssistDone>,
    title_in_flight: HashMap<u64, CancellationToken>,
    commit_draft: Option<(PathBuf, CancellationToken)>,
    reviews: HashMap<(u64, usize), TurnReview>,
    next_review_id: u64,
}

fn collect_turn_diffs(dir: &Path, files: &[String]) -> String {
    if files.is_empty() {
        return crate::workspace::run_git_stdout(dir, &["diff", "HEAD"]).unwrap_or_default();
    }
    let mut out = String::new();
    for f in files {
        let diff = workspace::git_diff(dir, f);
        if !diff.trim().is_empty() {
            out.push_str(&diff);
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
        if out.len() >= MAX_REVIEW_BRIEF_BYTES {
            break;
        }
    }
    out
}

impl App {
    /// Há alguma assistência ativa em segundo plano (alimenta o `AwakeGuard` e o polling).
    pub(super) fn assist_busy(&self) -> bool {
        !self.assist.title_in_flight.is_empty()
            || self.assist.commit_draft.is_some()
            || self
                .assist
                .reviews
                .values()
                .any(|r| matches!(r.status, ReviewStatus::Running(_)))
    }

    /// Indica se há geração de rascunho de commit em andamento.
    pub(super) fn commit_draft_busy(&self) -> bool {
        self.assist.commit_draft.is_some()
    }

    pub(in crate::app) fn resolve_assist_provider(
        &mut self,
        pid: Option<u64>,
    ) -> Option<LoginProvider> {
        self.accounts.ensure_status();
        let from_proj = pid
            .and_then(|id| self.store.project(id))
            .filter(|p| !p.provider.is_empty())
            .and_then(|p| accounts::by_key(&p.provider))
            .filter(|p| self.accounts.is_connected(*p));
        from_proj
            .or_else(|| {
                self.accounts
                    .active
                    .filter(|p| self.accounts.is_connected(*p))
            })
            .or_else(|| {
                accounts::PROVIDERS
                    .iter()
                    .find(|m| self.accounts.is_connected(m.login))
                    .map(|m| m.login)
            })
    }

    fn apply_title_result(&mut self, sid: u64, res: Result<String, String>) {
        self.assist.title_in_flight.remove(&sid);
        if let Ok(raw) = res
            && let Some(title) = clean_title(&raw)
            && let Some(s) = self.store.session_mut(sid)
            && !s.title_custom
        {
            s.title = title;
            self.mark_dirty();
        }
    }

    /// Drena resultados prontos das assistências em segundo plano (chamado em `App::background`).
    pub(super) fn poll_assist(&mut self) {
        for msg in self.assist.ch.drain() {
            match msg {
                AssistDone::Title { sid, res } => self.apply_title_result(sid, res),
                AssistDone::CommitDraft { dir, res } => {
                    if self
                        .assist
                        .commit_draft
                        .as_ref()
                        .is_some_and(|(d, _)| d == &dir)
                    {
                        self.assist.commit_draft = None;
                        if self.ws.dir.as_ref() != Some(&dir) {
                            continue;
                        }
                        match res {
                            Ok(raw) => match clean_commit(&raw) {
                                Some(msg) => self.ws.changes.commit_msg = msg,
                                None => self
                                    .toast_error("Não foi possível sugerir a mensagem de commit."),
                            },
                            Err(e) => self.toast_error(format!("Erro ao sugerir commit: {e}")),
                        }
                    }
                }
                AssistDone::Review {
                    sid,
                    msg_idx,
                    req_id,
                    res,
                } => {
                    if let Some(rev) = self.assist.reviews.get_mut(&(sid, msg_idx))
                        && rev.req_id == req_id
                        && matches!(rev.status, ReviewStatus::Running(_))
                    {
                        rev.status = match res {
                            Ok(body) => {
                                let t = body.trim().to_string();
                                if t.is_empty() {
                                    ReviewStatus::Done("Nenhum problema encontrado.".into())
                                } else {
                                    ReviewStatus::Done(t)
                                }
                            }
                            Err(e) => ReviewStatus::Error(e),
                        };
                    }
                }
            }
        }
    }

    fn fast_model_for_project(&self, pid: Option<u64>, prov: LoginProvider) -> String {
        let fallback = pid
            .and_then(|id| self.store.project(id))
            .map_or("", |p| p.model.as_str());
        fast_model_for(prov, self.accounts.catalog(prov), fallback)
    }

    /// Dispara uma única geração de título curto após o primeiro turno bem-sucedido.
    pub(super) fn maybe_request_title(&mut self, sid: u64) {
        if !self.store.settings.auto_titles
            || self.accounts.offline
            || self.assist.title_in_flight.contains_key(&sid)
        {
            return;
        }
        let Some((pid, cwd, user_text, assistant_text)) = self.store.session(sid).and_then(|s| {
            if s.title_custom || s.title_asked || s.swarm.is_some() {
                return None;
            }
            let u = s.messages.iter().find_map(|m| match m {
                Msg::User { text, .. } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })?;
            let a = s.messages.iter().find_map(|m| match m {
                Msg::Assistant { text } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })?;
            Some((s.project_id, self.run_cwd(s)?, u, a))
        }) else {
            return;
        };
        // Zero-token local titling when the user's opening prompt is already
        // a clean, single-line short phrase (<= 55 chars, no code fences/URLs).
        if let Some(local_title) = Self::local_short_title(&user_text) {
            if let Some(s) = self.store.session_mut(sid) {
                s.title_asked = true;
                if !s.title_custom {
                    s.title = local_title;
                }
            }
            self.mark_dirty();
            return;
        }
        let Some(prov) = self.resolve_assist_provider(Some(pid)) else {
            return;
        };
        let model = self.fast_model_for_project(Some(pid), prov);
        if let Some(s) = self.store.session_mut(sid) {
            s.title_asked = true;
        }
        self.mark_dirty();
        let cancel = CancellationToken::new();
        self.assist.title_in_flight.insert(sid, cancel.clone());

        let u_snip = truncate_utf8(user_text.trim(), 600);
        let a_snip = truncate_utf8(assistant_text.trim(), 600);
        let prompt = format!(
            "Crie um título curto e descritivo em português (máximo 55 caracteres, uma única linha, \
sem aspas, sem ponto final, sem markdown, apenas primeira letra maiúscula) para esta conversa:\n\n\
Pedido: {u_snip}\n\nResposta: {a_snip}"
        );
        let kind = accounts::meta(prov).kind;
        if self
            .assist
            .ch
            .spawn_wake("assist-title", move || {
                let res = run_oneshot(
                    OneshotRequest {
                        provider: kind,
                        model,
                        cwd,
                        mode: OperatingMode::ReadOnly,
                        prompt,
                        max_output_tokens: Some(48),
                        max_turns: Some(1),
                        max_tool_calls: Some(0),
                        timeout: Duration::from_secs(20),
                    },
                    cancel,
                );
                AssistDone::Title { sid, res }
            })
            .is_err()
        {
            self.assist.title_in_flight.remove(&sid);
        }
    }

    /// Generates a clean local session title at zero LLM token cost when the
    /// user's opening prompt is already a short single-line request (<= 55 chars).
    fn local_short_title(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.contains('\n')
            || trimmed.contains("```")
            || trimmed.contains("http://")
            || trimmed.contains("https://")
            || trimmed.starts_with('/')
        {
            return None;
        }
        let clean = trimmed
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '`'))
            .trim_end_matches(['.', '!', '?', ':', ';'])
            .trim();
        let count = clean.chars().count();
        if !(4..=55).contains(&count) {
            return None;
        }
        let mut chars = clean.chars();
        let first = chars.next()?;
        let mut out = String::with_capacity(clean.len() + 4);
        for ch in first.to_uppercase() {
            out.push(ch);
        }
        out.push_str(chars.as_str());
        Some(out)
    }

    /// Gera sugestão de mensagem de commit a partir do stage atual e preenche `self.ws.changes.commit_msg`
    /// (nunca faz commit automaticamente).
    pub(super) fn request_commit_draft(&mut self, dir: PathBuf) {
        if self.accounts.offline {
            self.toast("Sugestão de commit indisponível no modo offline.");
            return;
        }
        if self.assist.commit_draft.is_some() {
            return;
        }
        let pid = self.selected_project_id();
        let Some(prov) = self.resolve_assist_provider(pid) else {
            self.toast("Conecte um provedor em Configurações → Provedores.");
            return;
        };
        let model = self.fast_model_for_project(pid, prov);
        let cancel = CancellationToken::new();
        self.assist.commit_draft = Some((dir.clone(), cancel.clone()));
        let kind = accounts::meta(prov).kind;
        if let Err(err) = self.assist.ch.spawn_wake("assist-commit", move || {
            let res = collect_commit_context(&dir).and_then(|ctx| {
                let prompt = format!(
                    "Escreva uma mensagem de commit concisa para o diff preparado abaixo. \
Assunto no imperativo (até 60 caracteres, sem ponto final), corpo opcional só se ajudar. \
Responda apenas com a mensagem de commit, sem cercas de código nem explicações.\n\n{ctx}"
                );
                run_oneshot(
                    OneshotRequest {
                        provider: kind,
                        model,
                        cwd: dir.clone(),
                        mode: OperatingMode::ReadOnly,
                        prompt,
                        max_output_tokens: Some(256),
                        max_turns: Some(1),
                        max_tool_calls: Some(0),
                        timeout: Duration::from_secs(25),
                    },
                    cancel,
                )
            });
            AssistDone::CommitDraft { dir, res }
        }) {
            self.assist.commit_draft = None;
            self.toast_error(format!("Não consegui iniciar sugestão de commit: {err}"));
        }
    }

    pub(in crate::app) fn resolve_turn_review_target(
        &mut self,
        proj: &Project,
        cur_model: &str,
    ) -> Option<(LoginProvider, String)> {
        self.accounts.ensure_status();
        let cur_provider = (!proj.provider.is_empty())
            .then(|| accounts::by_key(&proj.provider))
            .flatten()
            .or(self.accounts.active);
        pick_reviewer(&self.accounts, cur_provider, cur_model)
    }

    /// Solicita revisão em modo somente leitura para o turno encerrado em `msg_idx`.
    pub(super) fn request_turn_review(&mut self, sid: u64, msg_idx: usize) {
        if self.accounts.offline {
            self.toast("Revisão indisponível no modo offline.");
            return;
        }
        if let Some(prev) = self.assist.reviews.remove(&(sid, msg_idx))
            && let ReviewStatus::Running(cancel) = prev.status
        {
            cancel.cancel();
        }
        let Some(s_arc) = self.store.session_arc(sid) else {
            return;
        };
        let Some(proj) = self.store.project(s_arc.project_id).cloned() else {
            return;
        };
        let cwd = self.run_cwd(&s_arc).unwrap_or_else(|| proj.path.clone());
        let cur_model = s_arc
            .model_override
            .as_deref()
            .filter(|m| !m.is_empty())
            .unwrap_or(&proj.model)
            .to_string();
        let Some((rev_prov, rev_model)) = self.resolve_turn_review_target(&proj, &cur_model) else {
            self.toast("Conecte um provedor para revisar este turno.");
            return;
        };

        let end = msg_idx.min(s_arc.messages.len());
        let turn_user = (0..end)
            .rev()
            .find(|&k| matches!(s_arc.messages[k], Msg::User { .. }));
        let user_prompt = turn_user
            .and_then(|u| match &s_arc.messages[u] {
                Msg::User { text, .. } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let mut files = Vec::new();
        if let Some(u) = turn_user {
            for k in (u + 1)..end {
                if let Msg::Tool {
                    name,
                    input,
                    is_error: false,
                    ..
                } = &s_arc.messages[k]
                {
                    let f = self.facts(sid, k, name, input);
                    for path in &f.files {
                        if !files.contains(path) {
                            files.push(path.clone());
                        }
                    }
                }
            }
        }
        drop(s_arc);

        let cancel = CancellationToken::new();
        let provider_name = accounts::meta(rev_prov).name.to_string();
        self.assist.next_review_id = self.assist.next_review_id.wrapping_add(1);
        let req_id = self.assist.next_review_id;
        self.assist.reviews.insert(
            (sid, msg_idx),
            TurnReview {
                req_id,
                provider_name,
                model: rev_model.clone(),
                open: true,
                status: ReviewStatus::Running(cancel.clone()),
            },
        );

        let kind = accounts::meta(rev_prov).kind;
        if let Err(err) = self.assist.ch.spawn_wake("assist-review", move || {
            let diffs = collect_turn_diffs(&cwd, &files);
            let brief = build_review_brief(&user_prompt, &files, &diffs);
            // When the collected diff is complete and compact (<= 6 KiB, <= 5 files),
            // run single-shot micro-completion (0 tools, no workspace snapshot)
            // instead of launching a multi-turn flagship agent loop.
            let single_shot = !diffs.is_empty()
                && diffs.len() <= 6 * 1024
                && files.len() <= 5
                && !diffs.contains("diff truncado")
                && !diffs.contains("truncated");
            let res = run_oneshot(
                OneshotRequest {
                    provider: kind,
                    model: rev_model,
                    cwd,
                    mode: OperatingMode::ReadOnly,
                    prompt: brief,
                    max_output_tokens: Some(1500),
                    max_turns: Some(if single_shot { 1 } else { 4 }),
                    max_tool_calls: Some(if single_shot { 0 } else { 8 }),
                    timeout: Duration::from_secs(90),
                },
                cancel,
            );
            AssistDone::Review {
                sid,
                msg_idx,
                req_id,
                res,
            }
        }) && let Some(rev) = self.assist.reviews.get_mut(&(sid, msg_idx))
            && rev.req_id == req_id
        {
            rev.status = ReviewStatus::Error(format!("Não consegui iniciar a revisão: {err}"));
        }
    }

    /// Pé recolhível do cartão de mudanças do turno, com o andamento ou os achados da revisão: um
    /// fio o separa dos arquivos, e a moldura é a do cartão. Sem revisão pedida, não desenha nada.
    pub(super) fn turn_review_foot(&mut self, ui: &mut Ui, sid: u64, msg_idx: usize) {
        let Some((provider_name, model, open, is_running, done_text, err_text)) =
            self.assist.reviews.get(&(sid, msg_idx)).map(|r| {
                let (running, done, err) = match &r.status {
                    ReviewStatus::Running(_) => (true, None, None),
                    ReviewStatus::Done(t) => (false, Some(t.clone()), None),
                    ReviewStatus::Error(e) => (false, None, Some(e.clone())),
                };
                (
                    r.provider_name.clone(),
                    r.model.clone(),
                    r.open,
                    running,
                    done,
                    err,
                )
            })
        else {
            return;
        };

        let p = self.theme.palette;
        let mut toggle = false;
        let mut do_stop = false;
        let mut do_close = false;
        let mut send_to_composer: Option<String> = None;

        super::providers::hairline(ui, &p);
        egui::Frame::new()
            .inner_margin(Margin::symmetric(theme::SPACE_XS as i8, 0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = theme::SPACE_S;
                    ui.horizontal(|ui| {
                        let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                        paint_chevron(
                            ui.painter(),
                            cr.center(),
                            if open { 1.0 } else { 0.0 },
                            p.text3,
                        );
                        if cresp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            toggle = true;
                        }
                        if is_running {
                            spinner_inline(ui, &p);
                            ui.label(
                                RichText::new(format!(
                                    "Revisando com {provider_name} ({})…",
                                    elide_chars(&model, 24)
                                ))
                                .size(theme::FS_SMALL)
                                .color(p.text2),
                            );
                        } else if err_text.is_some() {
                            ui.label(
                                RichText::new(format!("Falha na revisão · {provider_name}"))
                                    .size(theme::FS_SMALL)
                                    .color(p.danger),
                            );
                        } else {
                            let title = ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "Revisão · {provider_name} ({})",
                                        elide_chars(&model, 24)
                                    ))
                                    .font(theme::medium(theme::FS_SMALL))
                                    .color(p.text2),
                                )
                                .sense(Sense::click()),
                            );
                            toggle |= hand(title).clicked();
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if is_running {
                                do_stop = btn_sm(ui, "Parar", Kind::Secondary, &p).clicked();
                            } else {
                                do_close = btn_sm(ui, "Fechar", Kind::Quiet, &p).clicked();
                                if let Some(body) = &done_text
                                    && btn_sm(ui, "Enviar achados p/ campo", Kind::Secondary, &p)
                                        .clicked()
                                {
                                    send_to_composer = Some(body.clone());
                                }
                            }
                        });
                    });

                    if open {
                        if let Some(body) = &done_text {
                            let den = theme::chat_density(self.store.settings.compact_chat);
                            markdown_lite_cached_styled(
                                ui,
                                body,
                                &p,
                                &mut self.tcache.md,
                                MdStyle::of(&den, theme::FS_SMALL, den.line_height),
                            );
                        } else if let Some(err) = &err_text {
                            ui.label(RichText::new(err).size(theme::FS_SMALL).color(p.text2));
                        }
                    }
                });
            });

        if toggle && let Some(r) = self.assist.reviews.get_mut(&(sid, msg_idx)) {
            r.open = !r.open;
        }
        if do_stop {
            if let Some(prev) = self.assist.reviews.remove(&(sid, msg_idx))
                && let ReviewStatus::Running(cancel) = prev.status
            {
                cancel.cancel();
            }
        } else if do_close {
            self.assist.reviews.remove(&(sid, msg_idx));
        } else if let Some(body) = send_to_composer {
            let prompt = format!("Corrija os pontos encontrados na revisão:\n\n{body}");
            if self.composer.trim().is_empty() {
                self.composer = prompt;
            } else {
                self.composer = format!("{}\n\n{prompt}", self.composer.trim_end());
                self.toast_with(
                    "Achados adicionados ao rascunho atual.",
                    ToastIcon::Info,
                    None,
                );
            }
            focus_composer_at_end(ui.ctx(), &self.composer);
        }
    }

    pub(super) fn clear_session_assist(&mut self, sid: u64) {
        if let Some(cancel) = self.assist.title_in_flight.remove(&sid) {
            cancel.cancel();
        }
        self.clear_session_reviews_from(sid, 0);
    }

    pub(crate) fn cancel_all_assist(&mut self) {
        for (_, cancel) in self.assist.title_in_flight.drain() {
            cancel.cancel();
        }
        if let Some((_, cancel)) = self.assist.commit_draft.take() {
            cancel.cancel();
        }
        for rev in self.assist.reviews.values() {
            if let ReviewStatus::Running(cancel) = &rev.status {
                cancel.cancel();
            }
        }
    }

    pub(super) fn clear_session_reviews_from(&mut self, sid: u64, cut: usize) {
        let keys: Vec<(u64, usize)> = self
            .assist
            .reviews
            .keys()
            .copied()
            .filter(|&(s, idx)| s == sid && idx >= cut)
            .collect();
        for k in keys {
            if let Some(rev) = self.assist.reviews.remove(&k)
                && let ReviewStatus::Running(cancel) = rev.status
            {
                cancel.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{Model, Source};

    #[test]
    fn clean_title_strips_quotes_markdown_and_caps_length() {
        assert_eq!(
            clean_title("  \"Corrigir login OAuth.\"  ").as_deref(),
            Some("Corrigir login OAuth")
        );
        assert_eq!(
            clean_title("**Título:** `# Refatorar parser de diff.`").as_deref(),
            Some("Refatorar parser de diff")
        );
        assert_eq!(
            clean_title("```\nAdicionar filtro na aba mudanças\n```\nSegunda linha").as_deref(),
            Some("Adicionar filtro na aba mudanças")
        );
        assert_eq!(clean_title("   \n\"\"\n   "), None);
        let long = "a".repeat(90);
        let cleaned = clean_title(&long).unwrap();
        assert_eq!(cleaned.chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn clean_commit_strips_fences_prefix_and_keeps_body() {
        assert_eq!(
            clean_commit("```\nCommit message: Corrigir leitura de worktree.\n\nEvita tocar no checkout principal durante o forecast.\n```").as_deref(),
            Some("Corrigir leitura de worktree\n\nEvita tocar no checkout principal durante o forecast.")
        );
        assert_eq!(
            clean_commit("\"Adicionar revisão por turno.\"").as_deref(),
            Some("Adicionar revisão por turno")
        );
        assert_eq!(clean_commit("   \n``` \n```").as_deref(), None);
    }

    #[test]
    fn fast_model_for_picks_fast_defaults_and_catalog_fallback() {
        assert_eq!(
            fast_model_for(LoginProvider::Anthropic, None, "claude-opus-5-5"),
            "claude-haiku-5-5"
        );
        assert_eq!(
            fast_model_for(LoginProvider::OpenAiCodex, None, "gpt-5.6-sol"),
            "gpt-5.6-luna"
        );
        let cat = Catalog {
            models: vec![
                Model {
                    id: "big-pro".into(),
                    name: "Big Pro".into(),
                    context_tokens: 200_000,
                    efforts: vec![],
                },
                Model {
                    id: "fast-mini".into(),
                    name: "Fast Mini".into(),
                    context_tokens: 128_000,
                    efforts: vec![],
                },
            ],
            source: Source::Live,
        };
        assert_eq!(
            fast_model_for(LoginProvider::OpenCodeGo, Some(&cat), "fallback"),
            "fast-mini"
        );
        assert_eq!(
            fast_model_for(LoginProvider::OpenCodeGo, None, "meu-modelo"),
            "meu-modelo"
        );
    }

    #[test]
    fn pick_reviewer_prefers_other_provider_then_other_model_then_current() {
        let mut a = Accounts::new(true);
        assert_eq!(pick_reviewer(&a, None, ""), None);

        // Dois provedores conectados: escolhe o outro provedor.
        a.connected[accounts::index(LoginProvider::Anthropic)] = true;
        a.connected[accounts::index(LoginProvider::OpenAiCodex)] = true;
        a.active = Some(LoginProvider::OpenAiCodex);
        let (prov, _) = pick_reviewer(&a, Some(LoginProvider::OpenAiCodex), "gpt-5.6-sol").unwrap();
        assert_eq!(prov, LoginProvider::Anthropic);

        // Apenas 1 provedor conectado: escolhe outro modelo do catálogo dele.
        a.connected[accounts::index(LoginProvider::Anthropic)] = false;
        let (prov, model) =
            pick_reviewer(&a, Some(LoginProvider::OpenAiCodex), "gpt-5.6-sol").unwrap();
        assert_eq!(prov, LoginProvider::OpenAiCodex);
        assert_ne!(model, "gpt-5.6-sol");

        // Apenas 1 modelo no catálogo (igual ao atual): cai para o modelo atual em ReadOnly limpo.
        a.catalogs[accounts::index(LoginProvider::OpenAiCodex)] = Some(Catalog {
            models: vec![Model {
                id: "gpt-5.6-sol".into(),
                name: "Sol".into(),
                context_tokens: 400_000,
                efforts: vec![],
            }],
            source: Source::Live,
        });
        let (prov, model) =
            pick_reviewer(&a, Some(LoginProvider::OpenAiCodex), "gpt-5.6-sol").unwrap();
        assert_eq!(
            (prov, model.as_str()),
            (LoginProvider::OpenAiCodex, "gpt-5.6-sol")
        );
    }

    #[test]
    fn build_review_brief_caps_payload_at_16kb_on_utf8_boundary() {
        let huge_prompt = "ação ".repeat(2000);
        let files: Vec<String> = (0..300).map(|i| format!("src/modulo_{i}.rs")).collect();
        let huge_diff = "+linha com acentuação çãõé\n".repeat(2000);
        let brief = build_review_brief(&huge_prompt, &files, &huge_diff);
        assert!(
            brief.len() <= MAX_REVIEW_BRIEF_BYTES,
            "payload passou do limite: {}",
            brief.len()
        );
        assert!(brief.contains("diff truncado"));
    }

    #[test]
    fn collect_commit_context_reads_staged_diff_and_recent_log_with_cap() {
        let dir = std::env::temp_dir().join(format!("slim-assist-commit-{}", store::now_ms()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| crate::workspace::run_git_stdout(&dir, args).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "Teste"]);
        g(&["config", "user.email", "t@example.invalid"]);
        g(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a.txt"), "base\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-q", "-m", "chore: seed repo"]);

        // Sem stage -> erro claro.
        assert!(collect_commit_context(&dir).is_err());

        // Com stage gigante -> trunca diff em <= 12 KB e inclui log recente.
        std::fs::write(dir.join("a.txt"), "linha-nova-0123456789\n".repeat(1200)).unwrap();
        g(&["add", "a.txt"]);
        let ctx = collect_commit_context(&dir).unwrap();
        assert!(ctx.contains("chore: seed repo"));
        assert!(ctx.contains("a.txt"));
        assert!(ctx.contains("diff truncado"));
        let diff_part = ctx.split("Diff preparado:\n").nth(1).unwrap();
        assert!(diff_part.len() <= MAX_COMMIT_DIFF_BYTES);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manually_renamed_session_title_is_never_overwritten_by_auto_title() {
        let mut st = Store::default();
        let pid = st.add_project(
            "Demo",
            PathBuf::from("/tmp/demo"),
            AgentKind::Slim,
            Autonomy::Edit,
        );
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.accounts.offline = true;

        // Título padrão é atualizado normalmente quando chega resultado automático.
        app.assist
            .title_in_flight
            .insert(sid, CancellationToken::new());
        app.apply_title_result(sid, Ok("\"Refatorar cache do git.\"".into()));
        assert_eq!(
            app.store.session(sid).unwrap().title,
            "Refatorar cache do git"
        );
        assert!(!app.assist.title_in_flight.contains_key(&sid));

        // Após renomeação manual (`title_custom = true`), nunca sobrescreve.
        {
            let s = app.store.session_mut(sid).unwrap();
            s.title = "Meu título fixo".into();
            s.title_custom = true;
        }
        app.assist
            .title_in_flight
            .insert(sid, CancellationToken::new());
        app.apply_title_result(sid, Ok("Outro título automático".into()));
        assert_eq!(app.store.session(sid).unwrap().title, "Meu título fixo");
        assert!(!app.assist.title_in_flight.contains_key(&sid));

        // Em modo offline, `maybe_request_title` nunca dispara nem marca `title_asked`.
        let sid2 = app.store.add_session(pid);
        {
            let s = app.store.session_mut(sid2).unwrap();
            s.messages.push(Msg::User {
                text: "oi".into(),
                at_ms: 1,
                model: String::new(),
            });
            s.messages.push(Msg::Assistant {
                text: "olá".into()
            });
        }
        app.maybe_request_title(sid2);
        assert!(!app.store.session(sid2).unwrap().title_asked);
        assert!(app.assist.title_in_flight.is_empty());
    }

    #[test]
    fn local_short_title_handles_clean_short_prompts_at_zero_token_cost() {
        assert_eq!(
            App::local_short_title("corrigir bug no parser de json.").as_deref(),
            Some("Corrigir bug no parser de json")
        );
        assert_eq!(App::local_short_title("/review"), None);
        assert_eq!(App::local_short_title("oi"), None);
        assert_eq!(App::local_short_title("linha 1\nlinha 2"), None);
        assert_eq!(App::local_short_title("veja https://example.com"), None);
        assert_eq!(App::local_short_title(&"a".repeat(60)), None);
    }

    #[test]
    fn clear_session_assist_and_cancel_all_assist_cancel_all_tokens() {
        let mut st = Store::default();
        let pid = st.add_project(
            "Demo",
            PathBuf::from("/tmp/demo"),
            AgentKind::Slim,
            Autonomy::Edit,
        );
        let s1 = st.add_session(pid);
        let s2 = st.add_session(pid);
        let mut app = App::new(st, None, None);

        let t1 = CancellationToken::new();
        let t2 = CancellationToken::new();
        let commit_tok = CancellationToken::new();
        let rev_tok = CancellationToken::new();
        app.assist.title_in_flight.insert(s1, t1.clone());
        app.assist.title_in_flight.insert(s2, t2.clone());
        app.assist.commit_draft = Some((PathBuf::from("/tmp/demo"), commit_tok.clone()));
        app.assist.reviews.insert(
            (s2, 0),
            TurnReview {
                req_id: 1,
                provider_name: "Test".into(),
                model: "test-model".into(),
                status: ReviewStatus::Running(rev_tok.clone()),
                open: false,
            },
        );

        app.clear_session_assist(s1);
        assert!(t1.is_cancelled());
        assert!(!t2.is_cancelled());

        app.cancel_all_assist();
        assert!(t2.is_cancelled());
        assert!(commit_tok.is_cancelled());
        assert!(rev_tok.is_cancelled());
    }
}
