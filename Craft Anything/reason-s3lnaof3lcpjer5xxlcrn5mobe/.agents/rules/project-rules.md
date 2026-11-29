---
trigger: always_on
description: "Core project rules for visual quality, writing style, safety confirmations, targeted testing, regression tests, release verification, and concise summaries."
---

# Project Rules

- Visual quality matters as much as function.
- Never use em dashes or "it's not X, it's Y" in any text you write for me.
- Ask before deleting files, installing software, spending money or publishing anything.
- Always add regression tests after fixing any bug so the same issue cannot return.
- Whenever you change code, run only the targeted tests relevant to the affected modules (and `cargo clippy --all-targets -- -D warnings`) instead of running the full suite on every small edit.
- After changes that affect the desktop app, close any old running instance, build and install the Release bundle (`app/scripts/bundle-macos.sh --install`), open the app via the Dock (or LaunchServices if not pinned), and verify that the running process matches the newly generated `CFBundleShortVersionString`, `CFBundleVersion`, and binary modification timestamp.
- When you finish, explain what you did in 3 short lines.
