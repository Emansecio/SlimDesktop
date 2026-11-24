//! Extras da aba Terminal: detecção de scripts do projeto (`package.json`, `Cargo.toml`,
//! `Makefile`/`GNUmakefile`, `pyproject.toml`) com cache barato por assinatura de arquivos.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const MANIFEST_FILES: [&str; 5] = [
    "package.json",
    "Cargo.toml",
    "Makefile",
    "GNUmakefile",
    "pyproject.toml",
];

const SCRIPTS_CACHE_TTL: Duration = Duration::from_secs(2);

/// Script executável detectado nos manifestos do projeto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectScript {
    pub name: String,
    pub run: String,
    pub source: &'static str,
}

type ManifestSig = ([Option<(SystemTime, u64)>; 5], u8, u8);

/// Cache por diretório + assinatura `(mtime, tamanho)` dos manifestos e lockfiles para evitar
/// reler disco em todo quadro da aba Terminal.
#[derive(Default)]
pub struct ScriptsCache {
    dir: Option<PathBuf>,
    sig: Option<ManifestSig>,
    checked_at: Option<Instant>,
    scripts: Vec<ProjectScript>,
}

impl ScriptsCache {
    pub fn scripts_for(&mut self, dir: &Path) -> &[ProjectScript] {
        let sig = dir_signature(dir);
        if self.dir.as_deref() != Some(dir) || self.sig != Some(sig) {
            self.scripts = detect_scripts(dir);
            self.dir = Some(dir.to_path_buf());
            self.sig = Some(sig);
        }
        self.checked_at = Some(Instant::now());
        &self.scripts
    }

    /// Reaproveita a leitura anterior por até `SCRIPTS_CACHE_TTL` na mesma pasta para não fazer
    /// dezenas de `stat` a cada quadro enquanto o Terminal está aberto.
    pub fn scripts_for_throttled(&mut self, dir: &Path) -> &[ProjectScript] {
        if self.dir.as_deref() == Some(dir)
            && self
                .checked_at
                .is_some_and(|at| at.elapsed() < SCRIPTS_CACHE_TTL)
        {
            return &self.scripts;
        }
        self.scripts_for(dir)
    }
}

fn dir_signature(dir: &Path) -> ManifestSig {
    let mut stamps = [None; 5];
    for (slot, file) in stamps.iter_mut().zip(MANIFEST_FILES) {
        if let Ok(meta) = fs::metadata(dir.join(file)) {
            *slot = Some((
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len(),
            ));
        }
    }
    let js_pm = if stamps[0].is_some() {
        detect_js_pm(dir) as u8
    } else {
        0
    };
    let py_pm = if stamps[4].is_some() {
        match detect_py_lockfile(dir) {
            None => 0,
            Some("uv run") => 1,
            Some("poetry run") => 2,
            Some(_) => 3,
        }
    } else {
        0
    };
    (stamps, js_pm, py_pm)
}

/// Detecta scripts executáveis em `package.json`, `Cargo.toml`, `Makefile`/`GNUmakefile` e
/// `pyproject.toml` presentes em `dir`.
pub fn detect_scripts(dir: &Path) -> Vec<ProjectScript> {
    let mut out = Vec::new();
    detect_package_json(dir, &mut out);
    detect_cargo_toml(dir, &mut out);
    detect_makefile(dir, &mut out);
    detect_pyproject_toml(dir, &mut out);
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum JsPm {
    Npm = 0,
    Pnpm = 1,
    Yarn = 2,
    Bun = 3,
}

fn detect_js_pm(dir: &Path) -> JsPm {
    for anc in dir.ancestors().take(5) {
        if anc.join("pnpm-lock.yaml").is_file() {
            return JsPm::Pnpm;
        }
        if anc.join("bun.lock").is_file() || anc.join("bun.lockb").is_file() {
            return JsPm::Bun;
        }
        if anc.join("yarn.lock").is_file() {
            return JsPm::Yarn;
        }
        if anc.join("package-lock.json").is_file() {
            return JsPm::Npm;
        }
    }
    JsPm::Npm
}

fn is_lifecycle_script(name: &str) -> bool {
    name == "prepare"
        || name == "install"
        || (name.starts_with("pre") && name != "preview")
        || name.starts_with("post")
}

fn script_priority(name: &str) -> u8 {
    match name {
        "dev" => 0,
        "start" => 1,
        "build" => 2,
        "test" => 3,
        "lint" => 4,
        "typecheck" | "check" => 5,
        _ => 10,
    }
}

fn detect_package_json(dir: &Path, out: &mut Vec<ProjectScript>) {
    let Ok(raw) = fs::read_to_string(dir.join("package.json")) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let Some(scripts) = val.get("scripts").and_then(|s| s.as_object()) else {
        return;
    };
    let pm = detect_js_pm(dir);
    let mut names: Vec<&str> = scripts
        .keys()
        .map(String::as_str)
        .filter(|n| !n.is_empty() && !is_lifecycle_script(n))
        .collect();
    names.sort_by(|a, b| {
        script_priority(a)
            .cmp(&script_priority(b))
            .then_with(|| a.cmp(b))
    });
    for name in names {
        let run = match pm {
            JsPm::Pnpm => format!("pnpm run {name}"),
            JsPm::Yarn => format!("yarn {name}"),
            JsPm::Bun => format!("bun run {name}"),
            JsPm::Npm => format!("npm run {name}"),
        };
        out.push(ProjectScript {
            name: name.to_string(),
            run,
            source: "package.json",
        });
    }
}

fn detect_cargo_toml(dir: &Path, out: &mut Vec<ProjectScript>) {
    let Ok(raw) = fs::read_to_string(dir.join("Cargo.toml")) else {
        return;
    };
    out.push(ProjectScript {
        name: "check".into(),
        run: "cargo check".into(),
        source: "Cargo.toml",
    });
    out.push(ProjectScript {
        name: "test".into(),
        run: "cargo test".into(),
        source: "Cargo.toml",
    });
    out.push(ProjectScript {
        name: "run".into(),
        run: "cargo run".into(),
        source: "Cargo.toml",
    });

    let mut in_bin = false;
    let mut seen_bins = HashSet::new();
    for line in raw.lines() {
        let clean = strip_toml_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean.starts_with('[') {
            in_bin = clean == "[[bin]]";
            continue;
        }
        if in_bin
            && let Some((k, v)) = clean.split_once('=')
            && k.trim() == "name"
            && let Some(bin_name) = parse_toml_string(v.trim())
            && !bin_name.is_empty()
            && seen_bins.insert(bin_name.clone())
        {
            out.push(ProjectScript {
                run: format!("cargo run --bin {bin_name}"),
                name: bin_name,
                source: "Cargo.toml",
            });
        }
    }
}

fn detect_makefile(dir: &Path, out: &mut Vec<ProjectScript>) {
    let (source, path) = if dir.join("GNUmakefile").is_file() {
        ("GNUmakefile", dir.join("GNUmakefile"))
    } else if dir.join("Makefile").is_file() {
        ("Makefile", dir.join("Makefile"))
    } else {
        return;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let mut seen = HashSet::new();
    for line in raw.lines() {
        if line.is_empty() || line.starts_with([' ', '\t', '#', '.']) {
            continue;
        }
        let Some(colon) = line.find(':') else {
            continue;
        };
        // Ignora atribuições `:=` e `::=`.
        if line[colon + 1..].starts_with('=') || line[colon + 1..].starts_with(":=") {
            continue;
        }
        let target = &line[..colon];
        if target.is_empty()
            || !target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            continue;
        }
        if seen.insert(target.to_string()) {
            out.push(ProjectScript {
                name: target.to_string(),
                run: format!("make {target}"),
                source,
            });
        }
    }
}

fn detect_py_lockfile(dir: &Path) -> Option<&'static str> {
    for anc in dir.ancestors().take(5) {
        if anc.join("uv.lock").is_file() {
            return Some("uv run");
        }
        if anc.join("poetry.lock").is_file() {
            return Some("poetry run");
        }
        if anc.join("pdm.lock").is_file() {
            return Some("pdm run");
        }
    }
    None
}

fn detect_pyproject_toml(dir: &Path, out: &mut Vec<ProjectScript>) {
    let Ok(raw) = fs::read_to_string(dir.join("pyproject.toml")) else {
        return;
    };
    let mut section = String::new();
    let mut has_poetry = false;
    let mut has_pdm = false;
    let mut entries: Vec<(String, bool)> = Vec::new();
    let mut seen = HashSet::new();

    for line in raw.lines() {
        let clean = strip_toml_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean.starts_with('[') && clean.ends_with(']') {
            section = clean.trim_matches(['[', ']']).trim().to_string();
            if section == "tool.poetry" || section.starts_with("tool.poetry.") {
                has_poetry = true;
            } else if section == "tool.pdm" || section.starts_with("tool.pdm.") {
                has_pdm = true;
            }
            continue;
        }
        let is_project_scripts = section == "project.scripts";
        let is_poetry_scripts = section == "tool.poetry.scripts";
        if !is_project_scripts && !is_poetry_scripts {
            continue;
        }
        if let Some((k, _)) = clean.split_once('=') {
            let key = k.trim();
            let name = parse_toml_string(key).unwrap_or_else(|| key.to_string());
            if !name.is_empty()
                && !name.chars().any(char::is_whitespace)
                && seen.insert(name.clone())
            {
                entries.push((name, is_poetry_scripts));
            }
        }
    }

    let lock_runner = detect_py_lockfile(dir);
    for (name, from_poetry) in entries {
        let runner = lock_runner.unwrap_or(if from_poetry || has_poetry {
            "poetry run"
        } else if has_pdm {
            "pdm run"
        } else {
            "uv run"
        });
        out.push(ProjectScript {
            run: format!("{runner} {name}"),
            name,
            source: "pyproject.toml",
        });
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &line[..idx],
                _ => {}
            }
        }
    }
    line
}

fn parse_toml_string(s: &str) -> Option<String> {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        Some(s[1..s.len() - 1].to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "slim-term-extras-{label}-{}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("criar pasta temporária");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn detects_package_json_and_walks_parents_for_lockfile() {
        let root = TempDir::new("pkg");
        let sub = root.0.join("apps/web");
        fs::create_dir_all(&sub).unwrap();
        fs::write(root.0.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
        fs::write(
            sub.join("package.json"),
            r#"{
                "scripts": {
                    "prebuild": "echo pre",
                    "build": "vite build",
                    "postbuild": "echo post",
                    "prepare": "husky",
                    "install": "node-gyp rebuild",
                    "dev": "vite",
                    "preview": "vite preview"
                }
            }"#,
        )
        .unwrap();

        let scripts = detect_scripts(&sub);
        let pairs: Vec<(&str, &str, &str)> = scripts
            .iter()
            .map(|s| (s.name.as_str(), s.run.as_str(), s.source))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("dev", "pnpm run dev", "package.json"),
                ("build", "pnpm run build", "package.json"),
                ("preview", "pnpm run preview", "package.json"),
            ]
        );
    }

    #[test]
    fn detects_cargo_toml_defaults_and_bin_targets() {
        let dir = TempDir::new("cargo");
        fs::write(
            dir.0.join("Cargo.toml"),
            r#"
[package]
name = "demo"
version = "0.1.0"

[[bin]]
name = "worker" # comentário inline
path = "src/bin/worker.rs"

[[bin]]
name = 'migrator'
"#,
        )
        .unwrap();

        let scripts = detect_scripts(&dir.0);
        assert_eq!(
            scripts,
            vec![
                ProjectScript {
                    name: "check".into(),
                    run: "cargo check".into(),
                    source: "Cargo.toml"
                },
                ProjectScript {
                    name: "test".into(),
                    run: "cargo test".into(),
                    source: "Cargo.toml"
                },
                ProjectScript {
                    name: "run".into(),
                    run: "cargo run".into(),
                    source: "Cargo.toml"
                },
                ProjectScript {
                    name: "worker".into(),
                    run: "cargo run --bin worker".into(),
                    source: "Cargo.toml"
                },
                ProjectScript {
                    name: "migrator".into(),
                    run: "cargo run --bin migrator".into(),
                    source: "Cargo.toml"
                },
            ]
        );
    }

    #[test]
    fn detects_makefile_plain_targets_and_skips_special_or_vars() {
        let dir = TempDir::new("make");
        fs::write(
            dir.0.join("Makefile"),
            "\
.PHONY: build test
CC := clang
FLAGS = -O2

build:
\tcargo build

test-unit: build
\tcargo test

%.o: %.c
\t$(CC) -c $<
",
        )
        .unwrap();

        let scripts = detect_scripts(&dir.0);
        assert_eq!(
            scripts,
            vec![
                ProjectScript {
                    name: "build".into(),
                    run: "make build".into(),
                    source: "Makefile"
                },
                ProjectScript {
                    name: "test-unit".into(),
                    run: "make test-unit".into(),
                    source: "Makefile"
                },
            ]
        );
    }

    #[test]
    fn detects_pyproject_scripts_with_uv_poetry_and_pdm() {
        let dir_uv = TempDir::new("py-uv");
        fs::write(dir_uv.0.join("uv.lock"), "").unwrap();
        fs::write(
            dir_uv.0.join("pyproject.toml"),
            "[project.scripts]\nserve = \"app:main\"\n\"lint-fix\" = \"app:lint\"\n",
        )
        .unwrap();
        assert_eq!(
            detect_scripts(&dir_uv.0),
            vec![
                ProjectScript {
                    name: "serve".into(),
                    run: "uv run serve".into(),
                    source: "pyproject.toml"
                },
                ProjectScript {
                    name: "lint-fix".into(),
                    run: "uv run lint-fix".into(),
                    source: "pyproject.toml"
                },
            ]
        );

        let dir_poetry = TempDir::new("py-poetry");
        fs::write(
            dir_poetry.0.join("pyproject.toml"),
            "[tool.poetry.scripts]\napi = \"pkg.cli:run\"\n",
        )
        .unwrap();
        assert_eq!(
            detect_scripts(&dir_poetry.0),
            vec![ProjectScript {
                name: "api".into(),
                run: "poetry run api".into(),
                source: "pyproject.toml"
            }]
        );

        let dir_pdm = TempDir::new("py-pdm");
        fs::write(dir_pdm.0.join("pdm.lock"), "").unwrap();
        fs::write(
            dir_pdm.0.join("pyproject.toml"),
            "[project.scripts]\nworker = \"pkg:work\"\n",
        )
        .unwrap();
        assert_eq!(
            detect_scripts(&dir_pdm.0),
            vec![ProjectScript {
                name: "worker".into(),
                run: "pdm run worker".into(),
                source: "pyproject.toml"
            }]
        );
    }

    #[test]
    fn scripts_cache_reuses_and_invalidates_on_change() {
        let dir = TempDir::new("cache");
        let pkg = dir.0.join("package.json");
        fs::write(&pkg, r#"{"scripts":{"dev":"vite"}}"#).unwrap();

        let mut cache = ScriptsCache::default();
        assert_eq!(cache.scripts_for(&dir.0).len(), 1);
        assert_eq!(cache.scripts_for(&dir.0)[0].name, "dev");

        // Altera tamanho do manifesto para invalidar imediatamente a assinatura.
        fs::write(&pkg, r#"{"scripts":{"dev":"vite","build":"vite build"}}"#).unwrap();
        let updated = cache.scripts_for(&dir.0);
        assert_eq!(updated.len(), 2);
        assert_eq!(updated[1].name, "build");
    }

    #[test]
    fn scripts_cache_throttles_immediate_repoll_but_switches_dirs() {
        let d1 = TempDir::new("throttle-a");
        let d2 = TempDir::new("throttle-b");
        fs::write(d1.0.join("package.json"), r#"{"scripts":{"dev":"vite"}}"#).unwrap();
        fs::write(
            d2.0.join("package.json"),
            r#"{"scripts":{"test":"vitest"}}"#,
        )
        .unwrap();
        let mut cache = ScriptsCache::default();
        assert_eq!(cache.scripts_for_throttled(&d1.0)[0].name, "dev");
        fs::write(
            d1.0.join("package.json"),
            r#"{"scripts":{"build":"vite build"}}"#,
        )
        .unwrap();
        // Dentro da janela de TTL mantém o cache sem reler o disco a cada quadro.
        assert_eq!(cache.scripts_for_throttled(&d1.0)[0].name, "dev");
        // Trocar de pasta invalida na hora.
        assert_eq!(cache.scripts_for_throttled(&d2.0)[0].name, "test");
    }
}
