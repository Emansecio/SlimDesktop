#!/bin/bash
# Canonical local verification entrypoint: rustfmt + clippy + contract/unit tests.
# Usage:
#   ./scripts/check.sh           # full check (fmt + clippy + all tests)
#   ./scripts/check.sh --fast    # fast check (~3-5s: fmt + clippy + repo_hygiene + swarm_mcp)
#   ./scripts/check.sh <filter>  # targeted check (fmt + clippy + repo_hygiene + matching tests)
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

if ! cargo fmt -- --check; then
  echo "Formatting check failed. Run: (cd app && cargo fmt)" >&2
  exit 1
fi

cargo clippy --all-targets -- -D warnings

if [ "${1:-}" = "--fast" ]; then
  shift
  cargo test -p slim-desktop --test repo_hygiene --test swarm_mcp "$@"
elif [ "$#" -gt 0 ]; then
  cargo test -p slim-desktop --test repo_hygiene
  cargo test "$@"
else
  cargo test
fi
