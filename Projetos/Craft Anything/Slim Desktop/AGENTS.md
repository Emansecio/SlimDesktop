# Slim Desktop

- Crate in `app/` (deps in `~/Slim`). Private build: never share or publish workspace files.
- Verify: run ONLY tests directly related to the change (`(cd app && ./scripts/check.sh <filter>)` or `cargo test <filter>`). NEVER run the full `./scripts/check.sh` suite or unrelated modules unless explicitly requested. Skip tests on doc-only edits. Add a regression test per bug fix.
- UI: check `--screenshot` (light/dark; `--help`) and `--self-test`. Cache `LayoutJob`, never `Arc<egui::Galley>` across frames (atlas resize corrupts UVs).
- Release: after verified code/UI edits, update without asking: stop app, run `(cd app && ./scripts/bundle-macos.sh --install)`, open `/Applications/Slim Desktop.app`, run `--verify`.
- Replies: pt-BR, ~80% ASD-STE100 (short active sentences <=20/25 words, 1 verb-led instruction/sentence; keep technical terms and explain when needed).
