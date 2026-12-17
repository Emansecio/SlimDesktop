//! Mechanical repository hygiene and executable contract checks.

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
    let prompts_dir = app_dir().join("crates/slim-desktop-core/src/swarm/prompts");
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

#[test]
fn production_code_avoids_panicking_mutex_locks() {
    let mut rs_files = Vec::new();
    collect_files(&app_dir().join("src"), Some("rs"), &mut rs_files);
    collect_files(
        &app_dir().join("crates/slim-desktop-core/src"),
        Some("rs"),
        &mut rs_files,
    );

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

#[test]
fn build_config_preserves_fast_compile_settings() {
    let manifest = fs::read_to_string(app_dir().join("Cargo.toml")).expect("read app/Cargo.toml");
    assert!(
        manifest.contains("lto = \"off\""),
        "release profile must keep `lto = \"off\"` (unlike `lto = false`, which runs ThinLocal LTO)"
    );
    assert!(
        manifest.contains("incremental = true"),
        "release profile must keep `incremental = true` for fast rebuilds"
    );
    assert!(
        manifest.contains("debug = 0"),
        "dev profile must keep `debug = 0` to avoid DWARF overhead"
    );
    let cargo_cfg = fs::read_to_string(app_dir().join(".cargo/config.toml"))
        .expect("read app/.cargo/config.toml");
    assert!(
        cargo_cfg.contains("MACOSX_DEPLOYMENT_TARGET"),
        ".cargo/config.toml must align MACOSX_DEPLOYMENT_TARGET with scripts/bundle-macos.sh"
    );
}
