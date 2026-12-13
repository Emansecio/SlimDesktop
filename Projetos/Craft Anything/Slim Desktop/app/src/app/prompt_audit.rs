//! Auditoria nativa de instruções do projeto (`/prompt-audit`) baseada nos
//! anti-padrões de harnesses de agentes (boosters, rituais de verificação,
//! scaffolds de raciocínio, regras rígidas, delegação forçada e memória redundante).

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Comando de barra para auditar instruções ativas do projeto no Slim Desktop.
pub(in crate::app) const PROMPT_AUDIT_COMMAND: &str = "/prompt-audit";

const MAX_DOC_READ_BYTES: usize = 64 * 1024;
const MAX_SKILL_READ_BYTES: usize = 32 * 1024;
const MAX_PROJECT_SKILLS: usize = 32;
const OVERSIZED_DOC_BYTES: usize = 8 * 1024;
const LONG_MEMORY_CHARS: usize = 220;

const PROJECT_INSTRUCTION_FILES: &[&str] = &[
    "AGENTS.md",
    "AGENTS.local.md",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "GEMINI.md",
    ".cursorrules",
    ".github/copilot-instructions.md",
    ".claude/CLAUDE.md",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum PromptAuditMode {
    /// Auditoria estática local instantânea (0 tokens, sem iniciar turno).
    Local,
    /// Revisão semântica pelo modelo da conversa usando o inventário local.
    Deep(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum AuditSeverity {
    High,
    Medium,
    Info,
}

impl AuditSeverity {
    fn label(self) -> &'static str {
        match self {
            Self::High => "Alto",
            Self::Medium => "Médio",
            Self::Info => "Info",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct SourceStat {
    pub label: String,
    pub bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct AuditFinding {
    pub severity: AuditSeverity,
    pub category: &'static str,
    pub source: String,
    pub detail: String,
    pub suggestion: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct PromptAuditReport {
    pub sources: Vec<SourceStat>,
    pub findings: Vec<AuditFinding>,
    pub total_bytes: usize,
}

/// Interpreta `/prompt-audit` (local) ou `/prompt-audit deep [foco]` (modelo).
pub(in crate::app) fn parse_prompt_audit(text: &str) -> Option<PromptAuditMode> {
    let rest = text.trim_start().strip_prefix(PROMPT_AUDIT_COMMAND)?;
    if rest.is_empty() {
        return Some(PromptAuditMode::Local);
    }
    let after_ws = rest.strip_prefix(char::is_whitespace)?;
    let arg = after_ws.trim();
    if arg.is_empty() {
        return Some(PromptAuditMode::Local);
    }
    if arg.eq_ignore_ascii_case("deep") {
        return Some(PromptAuditMode::Deep(String::new()));
    }
    if let Some((head, tail)) = arg.split_once(char::is_whitespace)
        && head.eq_ignore_ascii_case("deep")
    {
        return Some(PromptAuditMode::Deep(tail.trim().to_string()));
    }
    Some(PromptAuditMode::Deep(arg.to_string()))
}

fn read_bounded_regular_file(path: &Path, max_bytes: usize) -> Option<(String, usize)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let total_len = usize::try_from(meta.len()).unwrap_or(max_bytes);
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(total_len.min(max_bytes));
    file.take(max_bytes as u64).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some((text, total_len))
}

/// Executa auditoria determinística somente leitura sobre instruções, skills locais
/// e Memória do projeto em `cwd`.
pub(in crate::app) fn run_project_audit(cwd: &Path) -> PromptAuditReport {
    let mut report = PromptAuditReport::default();
    if !cwd.is_dir() {
        return report;
    }
    let mut doc_texts: Vec<(String, String, usize)> = Vec::new();
    let mut mentions_verification_policy = false;
    let mut has_concrete_check_cmd = false;

    for rel in PROJECT_INSTRUCTION_FILES {
        let path = cwd.join(rel);
        let Some((text, bytes)) = read_bounded_regular_file(&path, MAX_DOC_READ_BYTES) else {
            continue;
        };
        report.sources.push(SourceStat {
            label: (*rel).to_string(),
            bytes,
        });
        report.total_bytes = report.total_bytes.saturating_add(bytes);
        if text_mentions_verification(&text) {
            mentions_verification_policy = true;
        }
        if text_has_concrete_check_command(&text) {
            has_concrete_check_cmd = true;
        }
        audit_text_source(rel, &text, bytes, true, &mut report.findings);
        doc_texts.push(((*rel).to_string(), text, bytes));
    }

    // Skills locais do próprio projeto (sem varrer `$HOME` na thread de UI).
    let local_skill_roots: Vec<slim_core::skills::SkillRoot> = [
        (cwd.join(".slim").join("skills"), 0u8),
        (cwd.join(".claude").join("skills"), 1u8),
        (cwd.join(".agents").join("skills"), 2u8),
        (cwd.join(".codex").join("skills"), 3u8),
    ]
    .into_iter()
    .filter(|(dir, _)| dir.is_dir())
    .map(|(dir, priority)| slim_core::skills::SkillRoot::new(dir, priority))
    .collect();
    if !local_skill_roots.is_empty()
        && let Ok(found) = slim_core::skills::discover(&local_skill_roots)
    {
        for entry in found.active_entries().iter().take(MAX_PROJECT_SKILLS) {
            let skill_file = resolve_skill_markdown(&entry.path);
            let Some((text, bytes)) = read_bounded_regular_file(&skill_file, MAX_SKILL_READ_BYTES)
            else {
                continue;
            };
            let label = format!("skill:{}", entry.name);
            report.sources.push(SourceStat {
                label: label.clone(),
                bytes,
            });
            report.total_bytes = report.total_bytes.saturating_add(bytes);
            if text_has_concrete_check_command(&text) {
                has_concrete_check_cmd = true;
            }
            audit_text_source(&label, &text, bytes, false, &mut report.findings);
        }
    }

    // Memória do projeto persistida pelo Slim Desktop.
    let memory = slim_core::memory::load_project_memory(cwd);
    if !memory.entries.is_empty() {
        let mem_bytes: usize = memory.entries.iter().map(|e| e.text.len()).sum();
        report.sources.push(SourceStat {
            label: format!("Memória do projeto ({} entradas)", memory.entries.len()),
            bytes: mem_bytes,
        });
        report.total_bytes = report.total_bytes.saturating_add(mem_bytes);
        audit_project_memory(
            &memory.entries,
            &doc_texts,
            &mut has_concrete_check_cmd,
            &mut report.findings,
        );
    }

    if mentions_verification_policy && !has_concrete_check_cmd {
        report.findings.push(AuditFinding {
            severity: AuditSeverity::Info,
            category: "missing_check_cmd",
            source: "Projeto".into(),
            detail: "As instruções pedem verificação/testes, mas não nomeiam nenhum comando executável concreto.".into(),
            suggestion: "Informe o comando exato de validação (ex.: `cargo test`, `pnpm test`, `./scripts/check.sh`) para substituir pedidos genéricos.".into(),
        });
    }

    report.findings.sort_by_key(|f| f.severity);
    report
}

fn resolve_skill_markdown(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.join("SKILL.md")
    } else {
        path.to_path_buf()
    }
}

fn audit_text_source(
    source: &str,
    text: &str,
    bytes: usize,
    check_size: bool,
    findings: &mut Vec<AuditFinding>,
) {
    // Remove blocos de código cercados (``` ... ```) para evitar falsos positivos em exemplos.
    let prose = strip_fenced_code_blocks(text);
    let lower = prose.to_ascii_lowercase();

    // 1. Boosters não calibrados.
    let uppercase_boosters = count_uppercase_boosters(&prose);
    let phrase_booster = [
        "be extra careful",
        "tenha cuidado extra",
        "no matter what",
        "under all circumstances",
    ]
    .iter()
    .find(|p| lower.contains(*p));
    if uppercase_boosters >= 4 || phrase_booster.is_some() {
        let extra = phrase_booster
            .map(|p| format!(" e frase `{p}`"))
            .unwrap_or_default();
        findings.push(AuditFinding {
            severity: AuditSeverity::Medium,
            category: "boosters",
            source: source.to_string(),
            detail: format!("{uppercase_boosters} boosters em caixa alta (IMPORTANT/MUST/CRITICAL/NEVER/ALWAYS){extra}."),
            suggestion: "Remova ênfase genérica e explique quando/por que a regra se aplica; use o seletor de esforço (`effort`) para controlar profundidade.".into(),
        });
    }

    // 2. Rituais de verificação / revisão intermediária.
    const RITUAL_PATTERNS: &[&str] = &[
        "double-check your work",
        "double check your work",
        "verifique duas vezes",
        "review every tool call",
        "check every single step",
        "re-read every file before",
    ];
    let matched_rituals: Vec<&str> = RITUAL_PATTERNS
        .iter()
        .copied()
        .filter(|p| lower.contains(p))
        .collect();
    if !matched_rituals.is_empty() {
        findings.push(AuditFinding {
            severity: AuditSeverity::High,
            category: "verification_ritual",
            source: source.to_string(),
            detail: format!("Ritual genérico de verificação/revisão detectado: {}.", matched_rituals.join(", ")),
            suggestion: "Troque instruções genéricas de releitura/revisão contínua por um critério objetivo de conclusão executado no final.".into(),
        });
    }

    // 3. Scaffolds de raciocínio obsoletos.
    const SCAFFOLD_PATTERNS: &[&str] = &[
        "<brainstorm>",
        "<thinking>",
        "think out loud",
        "write out your reasoning",
        "use the think tool",
        "pense em voz alta",
    ];
    let matched_scaffolds: Vec<&str> = SCAFFOLD_PATTERNS
        .iter()
        .copied()
        .filter(|p| lower.contains(p))
        .collect();
    if !matched_scaffolds.is_empty() {
        findings.push(AuditFinding {
            severity: AuditSeverity::High,
            category: "reasoning_scaffold",
            source: source.to_string(),
            detail: format!("Scaffold de raciocínio explícito detectado: {}.", matched_scaffolds.join(", ")),
            suggestion: "Remova tags ou pedidos de raciocínio no texto; modelos atuais usam thinking nativo intercalado.".into(),
        });
    }

    // 4. Regras rígidas de processo ou delegação obrigatória.
    const RIGID_PATTERNS: &[&str] = &[
        "never write comments",
        "no comments by default",
        "always delegate",
        "mandatory delegation",
        "must use subagent",
        "always spawn a subagent",
        "sempre delegue",
    ];
    let matched_rigid: Vec<&str> = RIGID_PATTERNS
        .iter()
        .copied()
        .filter(|p| lower.contains(p))
        .collect();
    if !matched_rigid.is_empty() {
        findings.push(AuditFinding {
            severity: AuditSeverity::Medium,
            category: "rigid_process",
            source: source.to_string(),
            detail: format!("Regra fixa de processo ou delegação obrigatória: {}.", matched_rigid.join(", ")),
            suggestion: "Prefira critérios situacionais (ex.: combinar com o estilo do código ao redor; delegar apenas quando o isolamento de contexto compensa).".into(),
        });
    }

    // 5. Arquivo de instruções muito extenso (contexto fixo pago em todo turno).
    if check_size && bytes > OVERSIZED_DOC_BYTES {
        let est_tokens = bytes / 4;
        findings.push(AuditFinding {
            severity: AuditSeverity::Medium,
            category: "oversized_instructions",
            source: source.to_string(),
            detail: format!("Arquivo extenso ({bytes} bytes, ~{est_tokens} tokens carregados em todo turno)."),
            suggestion: "Pode regras antigas ou mova fluxos específicos para skills sob demanda para manter o contexto base leve.".into(),
        });
    }
}

fn audit_project_memory(
    entries: &[slim_core::memory::MemoryEntry],
    doc_texts: &[(String, String, usize)],
    has_concrete_check_cmd: &mut bool,
    findings: &mut Vec<AuditFinding>,
) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut duplicates = 0usize;
    let mut long_entries = 0usize;
    let mut overlapping_docs = 0usize;
    let mut rule_prose = String::new();

    let doc_norms: Vec<String> = doc_texts
        .iter()
        .map(|(_, text, _)| normalize_whitespace(text))
        .collect();

    for entry in entries {
        if text_has_concrete_check_command(&entry.text) {
            *has_concrete_check_cmd = true;
        }
        let norm = normalize_whitespace(&entry.text);
        if !seen.insert(norm.clone()) {
            duplicates += 1;
        }
        if entry.text.chars().count() > LONG_MEMORY_CHARS {
            long_entries += 1;
        }
        if norm.len() >= 24 && doc_norms.iter().any(|doc| doc.contains(&norm)) {
            overlapping_docs += 1;
        }
        if entry.kind != slim_core::memory::MemoryKind::Command {
            rule_prose.push_str(&entry.text);
            rule_prose.push('\n');
        }
    }
    if !rule_prose.is_empty() {
        audit_text_source(
            "Memória do projeto",
            &rule_prose,
            rule_prose.len(),
            false,
            findings,
        );
    }

    if duplicates > 0 {
        findings.push(AuditFinding {
            severity: AuditSeverity::Medium,
            category: "project_memory",
            source: "Memória do projeto".into(),
            detail: format!("{duplicates} entrada(s) duplicada(s) na Memória do projeto."),
            suggestion: "Remova duplicatas na aba Contexto do painel direito para evitar repetição no prefixo.".into(),
        });
    }
    if long_entries > 0 {
        findings.push(AuditFinding {
            severity: AuditSeverity::Medium,
            category: "project_memory",
            source: "Memória do projeto".into(),
            detail: format!("{long_entries} entrada(s) com mais de {LONG_MEMORY_CHARS} caracteres (comandos ad-hoc longos ou dumps)."),
            suggestion: "Mantenha na Memória apenas comandos canônicos curtos e convenções duráveis; remova comandos pontuais de depuração.".into(),
        });
    }
    if overlapping_docs > 0 {
        findings.push(AuditFinding {
            severity: AuditSeverity::Info,
            category: "project_memory",
            source: "Memória do projeto".into(),
            detail: format!(
                "{overlapping_docs} entrada(s) já aparecem nos arquivos de instrução do projeto."
            ),
            suggestion: "Evite duplicar na Memória regras que já vivem em AGENTS.md ou CLAUDE.md."
                .into(),
        });
    }
}

fn strip_fenced_code_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn count_uppercase_boosters(text: &str) -> usize {
    const TOKENS: &[&str] = &[
        "IMPORTANT",
        "CRITICAL",
        "MUST",
        "NEVER",
        "ALWAYS",
        "OBRIGATÓRIO",
        "OBRIGATORIO",
        "SEMPRE",
        "NUNCA",
    ];
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|tok| TOKENS.contains(tok))
        .count()
}

fn normalize_whitespace(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn text_mentions_verification(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["test", "verify", "verific", "lint", "check", "build"]
        .iter()
        .any(|kw| lower.contains(kw))
}

fn text_has_concrete_check_command(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "cargo test",
        "cargo check",
        "cargo clippy",
        "cargo build",
        "npm test",
        "npm run ",
        "pnpm test",
        "pnpm check",
        "pnpm build",
        "yarn test",
        "bun test",
        "pytest",
        "go test",
        "swift test",
        "make test",
        "make check",
        "just test",
        "just check",
        "./scripts/",
        "vitest",
        "jest",
        "ruff",
        "mypy",
        "eslint",
        "tsc",
    ]
    .iter()
    .any(|cmd| lower.contains(cmd))
}

/// Formata o relatório da auditoria local (0 tokens) para exibição na conversa.
pub(in crate::app) fn format_local_report(report: &PromptAuditReport) -> String {
    if report.sources.is_empty() {
        return "Auditoria de instruções do projeto: nenhum arquivo (AGENTS.md, CLAUDE.md, GEMINI.md, skills locais) ou entrada de Memória do projeto foi encontrado nesta pasta.".to_string();
    }

    let est_tokens = report.total_bytes / 4;
    let mut out = format!(
        "Auditoria de instruções do projeto ({} fonte(s), ~{} tokens · {} achado(s)):\n",
        report.sources.len(),
        est_tokens,
        report.findings.len()
    );
    let sources_list: Vec<String> = report
        .sources
        .iter()
        .map(|s| format!("{} ({} B)", s.label, s.bytes))
        .collect();
    out.push_str(&format!("Fontes: {}\n", sources_list.join(", ")));

    if report.findings.is_empty() {
        out.push_str("\nNenhum anti-padrão relevante detectado nas instruções locais.");
    } else {
        out.push('\n');
        for f in &report.findings {
            out.push_str(&format!(
                "- [{} · {}] {}: {}\n  Sugestão: {}\n",
                f.severity.label(),
                f.category,
                f.source,
                f.detail,
                f.suggestion
            ));
        }
    }
    out.push_str("\nDica: use `/prompt-audit deep` para revisão semântica detalhada com o modelo.");
    out
}

/// Constrói o prompt enxuto enviado ao modelo quando o usuário roda `/prompt-audit deep`.
pub(in crate::app) fn compose_deep_audit_prompt(report: &PromptAuditReport, focus: &str) -> String {
    let summary = format_local_report(report);
    let focus_line = if focus.trim().is_empty() {
        String::new()
    } else {
        format!("\nFoco pedido pelo usuário: {focus}\n")
    };
    format!(
        "[Diretiva /prompt-audit deep]\n\
        Faça uma revisão semântica das instruções ativas deste projeto (AGENTS.md, CLAUDE.md, GEMINI.md, skills locais e Memória do projeto) \
        buscando regras obsoletas, boosters não calibrados, rituais de verificação redundantes, scaffolds de raciocínio e instruções de processo rígidas.\n\
        Leia os arquivos listados abaixo, cruze com os achados estáticos e entregue uma lista objetiva do que pode ser podado, simplificado ou trocado por critérios verificáveis de conclusão. \
        Não edite os arquivos sem confirmação.{focus_line}\n\
        ---\n\
        {summary}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("slim-desktop-audit-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_prompt_audit_distinguishes_local_deep_and_non_commands() {
        assert_eq!(
            parse_prompt_audit("/prompt-audit"),
            Some(PromptAuditMode::Local)
        );
        assert_eq!(
            parse_prompt_audit("  /prompt-audit   "),
            Some(PromptAuditMode::Local)
        );
        assert_eq!(
            parse_prompt_audit("/prompt-audit deep"),
            Some(PromptAuditMode::Deep(String::new()))
        );
        assert_eq!(
            parse_prompt_audit("/prompt-audit deep foco em skills"),
            Some(PromptAuditMode::Deep("foco em skills".into()))
        );
        assert_eq!(
            parse_prompt_audit("/prompt-audit AGENTS.md"),
            Some(PromptAuditMode::Deep("AGENTS.md".into()))
        );
        assert_eq!(parse_prompt_audit("/prompt-auditx"), None);
        assert_eq!(parse_prompt_audit("oi /prompt-audit"), None);
    }

    #[test]
    fn audit_detects_boosters_rituals_scaffolds_rigid_rules_and_duplicate_memory() {
        let dir = temp_dir("detect");
        fs::write(
            dir.join("AGENTS.md"),
            "# Rules\n\
             IMPORTANT: ALWAYS follow this. CRITICAL: MUST NEVER skip.\n\
             Double-check your work and review every tool call.\n\
             Use <brainstorm> tags and think out loud.\n\
             Never write comments and always delegate to subagents.\n\
             Always run tests before finishing.\n",
        )
        .unwrap();

        let report = run_project_audit(&dir);
        let categories: HashSet<&str> = report.findings.iter().map(|f| f.category).collect();
        assert!(categories.contains("boosters"), "{categories:?}");
        assert!(categories.contains("verification_ritual"), "{categories:?}");
        assert!(categories.contains("reasoning_scaffold"), "{categories:?}");
        assert!(categories.contains("rigid_process"), "{categories:?}");
        assert!(categories.contains("missing_check_cmd"), "{categories:?}");

        // Também valida a detecção de duplicatas e entradas longas na Memória do projeto.
        let mut mem_findings = Vec::new();
        let mut has_cmd = false;
        let long_cmd = "x".repeat(LONG_MEMORY_CHARS + 20);
        let entries = vec![
            slim_core::memory::MemoryEntry {
                id: "1".into(),
                kind: slim_core::memory::MemoryKind::Command,
                text: "Use <brainstorm> tags and think out loud.".into(),
                source: slim_core::memory::MemorySource::User,
                updated_at_ms: 1,
                hits: 1,
            },
            slim_core::memory::MemoryEntry {
                id: "2".into(),
                kind: slim_core::memory::MemoryKind::Command,
                text: "Use <brainstorm> tags and think out loud.".into(),
                source: slim_core::memory::MemorySource::User,
                updated_at_ms: 2,
                hits: 1,
            },
            slim_core::memory::MemoryEntry {
                id: "3".into(),
                kind: slim_core::memory::MemoryKind::Command,
                text: long_cmd,
                source: slim_core::memory::MemorySource::Auto,
                updated_at_ms: 3,
                hits: 1,
            },
        ];
        let docs = vec![(
            "AGENTS.md".into(),
            fs::read_to_string(dir.join("AGENTS.md")).unwrap(),
            100,
        )];
        audit_project_memory(&entries, &docs, &mut has_cmd, &mut mem_findings);
        assert!(
            mem_findings.iter().any(|f| f.detail.contains("duplicada")),
            "{mem_findings:?}"
        );
        assert!(
            mem_findings.iter().any(|f| f.detail.contains("mais de")),
            "{mem_findings:?}"
        );
        assert!(
            mem_findings
                .iter()
                .any(|f| f.detail.contains("já aparecem nos arquivos")),
            "{mem_findings:?}"
        );

        let formatted = format_local_report(&report);
        assert!(formatted.contains("AGENTS.md"));
        assert!(formatted.contains("/prompt-audit deep"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn audit_handles_clean_and_empty_workspace_without_false_positives() {
        let empty = temp_dir("empty");
        let empty_report = run_project_audit(&empty);
        assert!(empty_report.sources.is_empty());
        assert!(empty_report.findings.is_empty());
        assert!(format_local_report(&empty_report).contains("nenhum arquivo"));

        let clean = temp_dir("clean");
        fs::write(
            clean.join("AGENTS.md"),
            "# Project\n\
             Run `cargo test` after changes and match surrounding code conventions.\n",
        )
        .unwrap();
        let clean_report = run_project_audit(&clean);
        assert_eq!(clean_report.sources.len(), 1);
        assert!(
            clean_report.findings.is_empty(),
            "clean AGENTS.md must produce zero findings: {:?}",
            clean_report.findings
        );
        assert!(format_local_report(&clean_report).contains("Nenhum anti-padrão"));

        let _ = fs::remove_dir_all(empty);
        let _ = fs::remove_dir_all(clean);
    }

    #[test]
    fn audit_ignores_fenced_code_blocks_detects_wrapped_memory_overlap_and_local_skills() {
        let dir = temp_dir("fences-and-skills");
        fs::write(
            dir.join("AGENTS.md"),
            "# Rules\n\
             Match surrounding code style and keep diffs surgical.\n\
             Always run the test suite after editing:\n\
             ```bash\n\
             cargo test\n\
             # IMPORTANT CRITICAL MUST NEVER ALWAYS <thinking> double-check your work\n\
             ```\n",
        )
        .unwrap();
        let skill_dir = dir.join(".claude").join("skills").join("review");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: review\ndescription: Local review skill\n---\n\
             Double-check your work and review every tool call.\n",
        )
        .unwrap();

        let report = run_project_audit(&dir);
        // AGENTS.md não deve ter falsos positivos vindos do bloco ```bash```, mas o `cargo test` lá dentro conta.
        assert!(
            !report.findings.iter().any(|f| f.source == "AGENTS.md"),
            "code fence in AGENTS.md must not produce false positives: {:?}",
            report.findings
        );
        assert!(
            !report
                .findings
                .iter()
                .any(|f| f.category == "missing_check_cmd"),
            "`cargo test` inside fenced block must satisfy concrete check command"
        );
        // Skill local `.claude/skills/review/SKILL.md` deve ser auditada sem varrer `$HOME`.
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.source == "skill:review" && f.category == "verification_ritual"),
            "local project skill must be audited: {:?}",
            report.findings
        );

        // Sobreposição com quebra de linha entre AGENTS.md e Memória do projeto + booster em Convenção.
        let mut mem_findings = Vec::new();
        let mut has_cmd = false;
        let docs = vec![(
            "AGENTS.md".into(),
            "Match surrounding code\nstyle and keep diffs surgical.\n".into(),
            60,
        )];
        let entries = vec![
            slim_core::memory::MemoryEntry {
                id: "1".into(),
                kind: slim_core::memory::MemoryKind::Convention,
                text: "Match surrounding code style and keep diffs surgical.".into(),
                source: slim_core::memory::MemorySource::User,
                updated_at_ms: 1,
                hits: 1,
            },
            slim_core::memory::MemoryEntry {
                id: "2".into(),
                kind: slim_core::memory::MemoryKind::Gotcha,
                text: "IMPORTANT: MUST NEVER ALWAYS skip; double-check your work.".into(),
                source: slim_core::memory::MemorySource::User,
                updated_at_ms: 2,
                hits: 1,
            },
        ];
        audit_project_memory(&entries, &docs, &mut has_cmd, &mut mem_findings);
        assert!(
            mem_findings
                .iter()
                .any(|f| f.detail.contains("já aparecem nos arquivos")),
            "wrapped overlap must be detected: {mem_findings:?}"
        );
        assert!(
            mem_findings
                .iter()
                .any(|f| f.category == "verification_ritual"),
            "ritual inside non-command memory entry must be detected: {mem_findings:?}"
        );

        let _ = fs::remove_dir_all(dir);
    }
}
