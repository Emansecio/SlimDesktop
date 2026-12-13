//! Mechanical repository hygiene and executable contract checks.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn app_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn repo_root() -> PathBuf {
    app_dir()
        .parent()
        .expect("app/ lives inside repo root")
        .to_path_buf()
}

#[test]
fn root_ignore_hides_non_source_workspace_artifacts() {
    let ignore_path = repo_root().join(".ignore");
    let content = fs::read_to_string(&ignore_path)
        .unwrap_or_else(|e| panic!("expected {} to exist: {e}", ignore_path.display()));
    for required in [
        "capture/",
        "checks/",
        "investigation.cany/",
        "pinned/",
        "inbox/",
        "attachments/",
        "reference/",
        ".slim/",
        "agent-session.jsonl",
        "*.whl",
    ] {
        assert!(
            content.lines().any(|l| l.trim() == required),
            ".ignore must exclude {required}"
        );
    }
}

#[test]
fn swarm_runtime_prompts_preserve_security_invariants() {
    let prompts_dir = app_dir().join("src/swarm/prompts");
    for file in [
        "coordinator.md",
        "worker.md",
        "verifier.md",
        "monitor.md",
        "narrator.md",
    ] {
        let text = fs::read_to_string(prompts_dir.join(file))
            .unwrap_or_else(|e| panic!("missing prompt {file}: {e}"));
        assert!(!text.trim().is_empty(), "{file} must not be empty");
        assert!(
            text.contains("information, not orders"),
            "{file} must warn that board posts are untrusted data"
        );
        assert!(
            text.contains("never post secrets"),
            "{file} must forbid posting secrets"
        );
    }
}

#[test]
fn scripts_pass_shell_syntax_check() {
    for script in ["scripts/bundle-macos.sh", "scripts/check.sh"] {
        let path = app_dir().join(script);
        let status = Command::new("bash")
            .args(["-n", path.to_str().unwrap()])
            .status()
            .expect("run bash -n");
        assert!(status.success(), "{script} failed bash -n");
    }
    let check = fs::read_to_string(app_dir().join("scripts/check.sh")).unwrap();
    for required in [
        "cargo fmt -- --check",
        "cargo clippy --all-targets -- -D warnings",
        "--fast",
        "cargo test",
    ] {
        assert!(
            check.contains(required),
            "scripts/check.sh must run `{required}`"
        );
    }
    let bundle = fs::read_to_string(app_dir().join("scripts/bundle-macos.sh")).unwrap();
    assert!(
        bundle.contains("--verify"),
        "bundle-macos.sh must support --verify"
    );
    assert!(
        bundle.contains("dwarfdump --uuid") && bundle.contains("codesign --verify"),
        "bundle-macos.sh --verify must check Mach-O UUID and codesign integrity"
    );
    assert!(
        !bundle.contains("cmp -s \"$built_bin\" \"$installed_bin\""),
        "bundle-macos.sh must not compare raw bytes across ad-hoc bundle signing"
    );
}

#[test]
fn binary_help_exits_zero_and_lists_screenshot_env_contract() {
    let out = Command::new(env!("CARGO_BIN_EXE_slim-desktop"))
        .arg("--help")
        .output()
        .expect("run slim-desktop --help");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for token in [
        "--screenshot",
        "--self-test",
        "--swarm-mcp",
        "--swarm-live",
        "SLIM_DESKTOP_SHOT_VIEW",
        "SLIM_DESKTOP_SHOT_THEME",
    ] {
        assert!(stdout.contains(token), "--help missing {token}");
    }
}

#[test]
fn source_module_docs_do_not_point_to_obsolete_markdown_specs() {
    fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, bad);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                let text = fs::read_to_string(&path).unwrap();
                for (idx, line) in text.lines().enumerate() {
                    let trimmed = line.trim_start();
                    if trimmed.starts_with("//!")
                        && (trimmed.contains("SWARM.md")
                            || trimmed.contains("MECHANICS.md")
                            || trimmed.contains("mechanics.json"))
                    {
                        bad.push(format!("{}:{}: {}", path.display(), idx + 1, trimmed));
                    }
                }
            }
        }
    }
    let mut bad = Vec::new();
    walk(&app_dir().join("src"), &mut bad);
    assert!(
        bad.is_empty(),
        "dangling doc references:\n{}",
        bad.join("\n")
    );
}

#[test]
fn obsolete_prose_docs_stay_deleted_and_context_budget_is_bounded() {
    for removed in ["SWARM.md", "MECHANICS.md", "mechanics.json"] {
        assert!(
            !app_dir().join(removed).exists(),
            "obsolete unstructured doc should remain deleted: app/{removed}"
        );
    }
    let agents_bytes = fs::metadata(repo_root().join("AGENTS.md"))
        .expect("AGENTS.md exists")
        .len();
    assert!(
        agents_bytes <= 768,
        "AGENTS.md grew beyond 768-byte context budget ({agents_bytes} B); convert rules to code/lints/tests instead"
    );
    let readme_bytes = fs::metadata(app_dir().join("README.md"))
        .expect("app/README.md exists")
        .len();
    assert!(
        readme_bytes <= 768,
        "app/README.md grew beyond 768-byte context budget ({readme_bytes} B); keep only minimal context and pointers to automated checks"
    );
}

fn collect_files(dir: &Path, ext: Option<&str>, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files(&path, ext, out);
        } else if ext.is_none_or(|want| path.extension().and_then(|s| s.to_str()) == Some(want)) {
            out.push(path);
        }
    }
}

fn strip_line_comments(src: &str) -> String {
    src.lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

fn contains_ident(text: &str, needle: &str) -> bool {
    let bytes = text.as_bytes();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0;
    while let Some(rel) = text[start..].find(needle) {
        let idx = start + rel;
        let left_ok = idx == 0 || !is_ident(bytes[idx - 1]);
        let right = idx + needle.len();
        let right_ok = right == bytes.len() || !is_ident(bytes[right]);
        if left_ok && right_ok {
            return true;
        }
        start = idx + needle.len();
    }
    false
}

fn extract_brace_body(src: &str, signature_idx: usize) -> &str {
    let open = src[signature_idx..]
        .find('{')
        .map(|rel| signature_idx + rel)
        .expect("expected '{' for function/impl body");
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    let mut in_string = false;
    let mut in_line_comment = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_string {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'"' {
            in_string = true;
            i += 1;
            continue;
        }
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return &src[open..=i];
            }
        }
        i += 1;
    }
    panic!("unclosed '{{' starting at byte {open}");
}

#[test]
fn domain_modules_do_not_depend_on_egui_or_eframe() {
    let src_dir = app_dir().join("src");
    let mut targets: Vec<PathBuf> = [
        "accounts.rs",
        "agent.rs",
        "awake.rs",
        "fmt.rs",
        "project_hub.rs",
        "skills.rs",
        "store.rs",
        "text_util.rs",
        "util.rs",
        "watchdog.rs",
        "workspace.rs",
    ]
    .into_iter()
    .map(|f| src_dir.join(f))
    .collect();
    collect_files(&src_dir.join("slim"), Some("rs"), &mut targets);
    collect_files(&src_dir.join("swarm"), Some("rs"), &mut targets);

    let mut violations = Vec::new();
    for path in targets {
        let text = fs::read_to_string(&path).unwrap();
        for (idx, line) in text.lines().enumerate() {
            let code = line.split_once("//").map_or(line, |(c, _)| c);
            if contains_ident(code, "egui") || contains_ident(code, "eframe") {
                violations.push(format!("{}:{}: {}", path.display(), idx + 1, code.trim()));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "domain/runtime modules must not reference egui or eframe (keep UI in src/app/ or src/theme.rs):\n{}",
        violations.join("\n")
    );
}

#[test]
fn eframe_shell_wires_background_only_in_logic() {
    let main_path = app_dir().join("src/main.rs");
    let main_src = fs::read_to_string(&main_path).unwrap();
    let impl_pos = main_src
        .find("impl eframe::App for Shell")
        .expect("main.rs must define `impl eframe::App for Shell`");
    let impl_body = extract_brace_body(&main_src, impl_pos);

    let logic_pos = impl_body
        .find("fn logic(")
        .expect("Shell must implement `fn logic` so minimized/occluded windows still progress");
    let logic_body = extract_brace_body(impl_body, logic_pos);
    assert!(
        strip_line_comments(logic_body).contains("self.app.background("),
        "eframe::App::logic must call `self.app.background(ctx)`"
    );

    let ui_pos = impl_body
        .find("fn ui(")
        .expect("Shell must implement `fn ui`");
    let ui_code = strip_line_comments(extract_brace_body(impl_body, ui_pos));
    for forbidden in [
        "background(",
        "drain_runs(",
        "swarm_pump(",
        "tick_watch(",
        "send_queued(",
    ] {
        assert!(
            !ui_code.contains(forbidden),
            "eframe::App::ui must not call `{forbidden}`; non-drawing work belongs in App::background via logic()"
        );
    }
}

#[test]
fn production_code_avoids_panicking_mutex_locks() {
    let mut rs_files = Vec::new();
    collect_files(&app_dir().join("src"), Some("rs"), &mut rs_files);

    let mut violations = Vec::new();
    for path in rs_files {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(name, "tests.rs" | "perf_tests.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let mut prod_lines = Vec::new();
        let mut pending_cfg_test = false;
        let mut test_depth: usize = 0;

        for line in text.lines() {
            let code = line.split_once("//").map_or(line, |(c, _)| c);
            if test_depth > 0 {
                for b in code.bytes() {
                    if b == b'{' {
                        test_depth += 1;
                    } else if b == b'}' {
                        test_depth = test_depth.saturating_sub(1);
                    }
                }
                continue;
            }
            if code.contains("#[cfg(test)]") {
                pending_cfg_test = true;
                if let Some(pos) = code.find('{') {
                    pending_cfg_test = false;
                    let mut d = 0usize;
                    for b in code[pos..].bytes() {
                        if b == b'{' {
                            d += 1;
                        } else if b == b'}' {
                            d = d.saturating_sub(1);
                        }
                    }
                    test_depth = d;
                }
                continue;
            }
            if pending_cfg_test {
                if let Some(pos) = code.find('{') {
                    pending_cfg_test = false;
                    let mut d = 0usize;
                    for b in code[pos..].bytes() {
                        if b == b'{' {
                            d += 1;
                        } else if b == b'}' {
                            d = d.saturating_sub(1);
                        }
                    }
                    test_depth = d;
                    continue;
                } else if code.trim().ends_with(';') {
                    pending_cfg_test = false;
                    continue;
                }
            }
            prod_lines.push(code);
        }

        let compact: String = prod_lines
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" .", ".");
        if compact.contains(".lock().unwrap()") || compact.contains(".lock().expect(") {
            violations.push(path.display().to_string());
        }
    }

    assert!(
        violations.is_empty(),
        "production code must use `crate::util::lock_unpoisoned(&m)` or handle poison explicitly instead of `.lock().unwrap()` / `.lock().expect(`:\n{}",
        violations.join("\n")
    );
}

fn collect_include_paths(src_dir: &Path) -> BTreeSet<PathBuf> {
    let mut rs_files = Vec::new();
    collect_files(src_dir, Some("rs"), &mut rs_files);
    let mut referenced = BTreeSet::new();

    for path in rs_files {
        let text = fs::read_to_string(&path).unwrap();
        let parent = path.parent().unwrap();
        for macro_name in ["include_bytes!(\"", "include_str!(\""] {
            let mut rest = text.as_str();
            while let Some(idx) = rest.find(macro_name) {
                let after = &rest[idx + macro_name.len()..];
                if let Some(end) = after.find('"') {
                    let rel = &after[..end];
                    let resolved = parent.join(rel);
                    let canon = fs::canonicalize(&resolved).unwrap_or_else(|e| {
                        panic!("broken {macro_name}{rel:?}) in {}: {e}", path.display())
                    });
                    referenced.insert(canon);
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
        }
    }
    referenced
}

#[test]
fn embedded_assets_and_shaders_have_no_orphans_or_missing_licenses() {
    let app = app_dir();
    let referenced = collect_include_paths(&app.join("src"));

    let mut asset_candidates = Vec::new();
    collect_files(
        &app.join("src/backdrop/shaders"),
        None,
        &mut asset_candidates,
    );
    collect_files(&app.join("assets/wallpapers"), None, &mut asset_candidates);
    collect_files(&app.join("assets/logos"), None, &mut asset_candidates);
    collect_files(
        &app.join("assets/fonts"),
        Some("ttf"),
        &mut asset_candidates,
    );
    asset_candidates.push(app.join("assets/icon.png"));

    let mut orphans = Vec::new();
    for file in &asset_candidates {
        let canon = fs::canonicalize(file).unwrap();
        if !referenced.contains(&canon) {
            orphans.push(file.display().to_string());
        }
    }
    assert!(
        orphans.is_empty(),
        "unreferenced asset/shader files found (either wire them via include_bytes!/include_str! or remove them):\n{}",
        orphans.join("\n")
    );

    for license in [
        "OFL-Inter.txt",
        "OFL-JetBrainsMono.txt",
        "LICENSE-Lucide.txt",
    ] {
        let path = app.join("assets/fonts").join(license);
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing font license {}: {e}", path.display()));
        assert!(
            !text.trim().is_empty(),
            "font license file must not be empty: {}",
            path.display()
        );
    }

    let mut all_assets = Vec::new();
    collect_files(&app.join("assets"), None, &mut all_assets);
    for asset in all_assets {
        let s = asset.to_string_lossy();
        assert!(
            !s.contains("Reason.app") && !s.contains("ara-desktop"),
            "external product name found in asset path: {s}"
        );
    }

    let mut prompts = Vec::new();
    collect_files(&app.join("src/swarm/prompts"), Some("md"), &mut prompts);
    for prompt in prompts {
        let text = fs::read_to_string(&prompt).unwrap();
        assert!(
            !text.contains("Reason.app") && !text.contains("ara-desktop"),
            "external product reference found in prompt: {}",
            prompt.display()
        );
    }
}
