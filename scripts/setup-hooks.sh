#!/usr/bin/env bash
#
# setup-hooks.sh — point git at the repository's own hooks directory (.githooks)
# and make the pre-commit hook executable. Idempotent: running it again does
# not change an already-configured repository.
#
# Usage:
#   scripts/setup-hooks.sh
#   scripts/setup-hooks.sh --help
#
set -euo pipefail

usage() {
  cat <<'EOF'
setup-hooks.sh — enable the repository's local pre-commit audit hook.

Configures `git config core.hooksPath .githooks` and ensures the
`.githooks/pre-commit` hook is executable. Run once after cloning.

Options:
  --help, -h  Show this help message.
EOF
}

main() {
  case "${1:-}" in
    --help|-h) usage; exit 0 ;;
  esac

  if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "setup-hooks.sh: not inside a git work tree." >&2
    exit 2
  fi

  local root
  root="$(git rev-parse --show-toplevel)"
  local hooks_dir="$root/.githooks"

  if [ ! -d "$hooks_dir" ]; then
    echo "setup-hooks.sh: hooks directory not found: $hooks_dir" >&2
    exit 2
  fi

  git config core.hooksPath .githooks

  local hook
  for hook in "$hooks_dir"/*; do
    [ -f "$hook" ] && chmod +x "$hook"
  done

  echo "[hooks] core.hooksPath = $(git config core.hooksPath)"
  echo "[hooks] pre-commit hook installed: .githooks/pre-commit"
  echo "[hooks] 本地提交前审计已启用（仓库审计门禁见 scripts/audit_repo.sh）。"
  echo "[hooks] To skip the hook in an emergency (not recommended): git commit --no-verify"
}

main "$@"
