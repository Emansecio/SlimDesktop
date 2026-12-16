# Slim Desktop

Local macOS Rust desktop app for running embedded Slim coding agents (`slim-cli`/`slim-core`/`slim-tui`) across project folders. No VMs, no cloud backend, no feature locks.

- **Verification & contracts**: Run ONLY targeted tests for the changed code (`./scripts/check.sh <filter>` or `cargo test <filter>`). Reserve the full `./scripts/check.sh` suite (formatting, Clippy, `tests/repo_hygiene.rs`, and all unit/integration tests) for explicit user request.
- **Original assets only**: Never copy files, prompts, or artwork from external products (see `CREDITS.md`).
