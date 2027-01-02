#!/usr/bin/env bash
#
# audit_repo.sh — repository hygiene and credential audit gate.
#
# Runs two families of checks over the repository:
#   * blacklisted file names / locations (internal drafts, secrets/keystores,
#     build artifacts, temporary files, large binaries);
#   * text content fingerprints: credential tokens, private keys, local
#     machine absolute paths, hard-coded passwords.
#
# Enumeration:
#   * full mode (default): every tracked file (`git ls-files`). Untracked
#     working-tree files are not inspected, so concurrent in-flight work
#     does not interfere with the gate.
#   * staged mode (--staged): files staged in the index and the added lines
#     of the staged diff. Used by the local pre-commit hook.
#
# Exit codes:
#   0  Audit passed.
#   1  One or more violations found.
#   2  Usage or environment error (not a repository violation).
#
# Usage:
#   scripts/audit_repo.sh            # audit all tracked files
#   scripts/audit_repo.sh --staged   # audit staged files and staged diff
#   scripts/audit_repo.sh --help

set -euo pipefail
IFS=$'\n\t'

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------

# Any tracked file larger than this many bytes fails the audit.
MAX_SIZE_BYTES=$((5 * 1024 * 1024))

# Exact repo-relative paths allowed despite otherwise-matching name rules.
NAME_WHITELIST=(
  # Upstream public debug test signing key (untrusted, test only).
  "app/testkey_untrusted.jks"
)

# Size-based whitelist: paths exempt from the size threshold.
SIZE_WHITELIST=(
  "gradle/wrapper/gradle-wrapper.jar"
)

# Line-level substring whitelist: known-safe upstream references that would
# otherwise match a local-path rule. Register each entry with a reason.
CONTENT_WHITELIST=(
  # Upstream ProGuard reference comment naming the original author's SDK path.
  "/Users/fornwall/"
)

# File extensions treated as binary by the content scan (no secret regex).
BINARY_EXT_REGEX='\.(jks|keystore|jar|apk|aab|so|aar|dex|bin|png|jpe?g|gif|webp|webm|ico|woff2?|ttf|otf|zip|gz|7z|xz|mp3|mp4|pdf|db|sqlite3?|cache|jpg|jpeg)$'

# ---------------------------------------------------------------------------
# State
# ---------------------------------------------------------------------------

FAILURES=()
STAGED_MODE=0

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

usage() {
  cat <<'EOF'
audit_repo.sh — repository hygiene and credential audit gate.

Options:
  --staged   Scan only staged files and the staged diff (pre-commit mode).
  --help, -h  Show this help message.

Exit codes:
  0  Audit passed.
  1  One or more violations found.
  2  Usage / environment error.
EOF
}

log_info() { printf '[audit] %s\n' "$*" >&2; }

add_failure() {
  local reason="$1"; shift
  FAILURES+=("${reason} :: $*")
}

in_name_whitelist() {
  local path="$1" w
  for w in "${NAME_WHITELIST[@]}"; do
    [ "$path" = "$w" ] && return 0
  done
  return 1
}

in_size_whitelist() {
  local path="$1" w
  for w in "${SIZE_WHITELIST[@]}"; do
    [ "$path" = "$w" ] && return 0
  done
  return 1
}

base_of() { printf '%s' "${1##*/}"; }

is_binary_path() {
  local path="$1"
  [[ $path =~ $BINARY_EXT_REGEX ]]
}

# ---------------------------------------------------------------------------
# Blacklist: tracked / staged file names
# ---------------------------------------------------------------------------

check_name_blacklist() {
  local path="$1"
  local base lp

  [ -n "$path" ] || return 0
  in_name_whitelist "$path" && return 0

  base="$(base_of "$path")"
  lp="$(printf '%s' "$path" | tr '[:upper:]' '[:lower:]')"

  # --- Explicit exact names ---
  case "$path" in
    "local.properties")
      add_failure "本地 SDK 配置文件禁止入库 / local.properties must not be committed" "$path"; return 0 ;;
    "keystore.properties")
      add_failure "签名配置文件禁止入库 / keystore.properties must not be committed" "$path"; return 0 ;;
  esac

  # --- Extension / directory globs ---
  case "$lp" in
    *.env*|*.env)
      add_failure "环境变量文件禁止入库 / .env file must not be committed" "$path"; return 0 ;;
    *.keystore)
      add_failure "签名密钥库禁止入库 / .keystore file must not be committed" "$path"; return 0 ;;
    *.jks)
      add_failure "签名密钥库禁止入库（仅允许 app/testkey_untrusted.jks）/ .jks only allowed for the bundled public test key" "$path"; return 0 ;;
    *.log)
      add_failure "日志文件禁止入库 / log file must not be committed" "$path"; return 0 ;;
    *.tmp)
      add_failure "临时文件禁止入库 / temporary file must not be committed" "$path"; return 0 ;;
    *.apk)
      add_failure "APK 产物禁止入库 / APK artifact must not be committed" "$path"; return 0 ;;
    *.aab)
      add_failure "App Bundle 产物禁止入库 / AAB artifact must not be committed" "$path"; return 0 ;;
    *.patch|*.diff)
      add_failure "补丁/差异文件禁止入库 / patch or diff file must not be committed" "$path"; return 0 ;;
    agent-rs/target/*)
      add_failure "Rust 构建产物目录禁止入库 / agent-rs/target/ build artifact must not be committed" "$path"; return 0 ;;
    agent-rs/jnilibs/*)
      add_failure "Rust 原生产物目录禁止入库 / agent-rs/jniLibs/ build artifact must not be committed" "$path"; return 0 ;;
    app/src/main/jnilibs/*)
      if [[ $base == *.so ]]; then
        add_failure "预编译 .so 禁止入库（由 CI 生成）/ prebuilt .so must not be committed" "$path"; return 0
      fi ;;
    .team/*)
      add_failure "内部协作目录禁止入库 / .team/ internal directory must not be committed" "$path"; return 0 ;;
    .claude/*)
      add_failure "本地工具配置目录禁止入库 / .claude/ directory must not be committed" "$path"; return 0 ;;
  esac

  # --- Draft / internal document keywords in the file name ---
  case "$lp" in
    *design*|*草稿*|*商讨*|*内部*|*会议*|*纪要*|*.gh_pat*)
      add_failure "内部设计/草稿/商讨记录或凭证文件名禁止入库 / internal draft, discussion note or credential file must not be committed" "$path"; return 0 ;;
  esac

  # --- Root-level Markdown files (only README.md / LICENSE.md allowed) ---
  if [[ "$base" == *.md && "$path" != */* ]]; then
    case "$base" in
      README.md|LICENSE.md) ;;
      *)
        add_failure "根目录 Markdown 文件仅允许 README.md / LICENSE.md / root-level *.md restricted to README.md and LICENSE.md" "$path"; return 0 ;;
    esac
  fi
}

# ---------------------------------------------------------------------------
# Blacklist: file size
# ---------------------------------------------------------------------------

check_size() {
  local path="$1" size="$2"
  in_size_whitelist "$path" && return 0
  if [ "$size" -gt "$MAX_SIZE_BYTES" ]; then
    add_failure "文件超过 $((MAX_SIZE_BYTES / 1024 / 1024)) MB 阈值 / file exceeds size threshold (${size} bytes)" "$path"
  fi
}

# ---------------------------------------------------------------------------
# Content scan: secret fingerprints
# ---------------------------------------------------------------------------

# Regex rules: label | bash ERE pattern.
# The home-user path fragment is concatenated at runtime so this script's
# own source does not carry the literal local-path string the rule scans for.
HOME_USER_PATH='/home/''user/'

# Regex rules: label | bash ERE pattern
SECRET_RULES=(
  "GitHub personal access token (github_pat_)" 'github_pat_[A-Za-z0-9_]{20,}'
  "GitHub personal access token (ghp_)"         'ghp_[A-Za-z0-9]{30,}'
  "LLM API key (sk-)"                          'sk-[A-Za-z0-9]{20,}'
  "AWS access key ID (AKIA)"                   'AKIA[0-9A-Z]{16}'
  "Google API key (AIza)"                      'AIza[0-9A-Za-z_-]{30,}'
  "PEM private key block"                      '-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----'
  "本机绝对路径 (home user 目录)"              "$HOME_USER_PATH"
  "本机绝对路径 (/Users/<name>/)"              '/Users/[A-Za-z0-9_-]+/'
  "本机绝对路径 (C:\\Users\\)"                 'C:\\Users\\'
)

# Password assignment regex: password=/passwd= followed by a quoted value.
PASSWORD_REGEX="(password|passwd)[[:space:]]*[:=][[:space:]]*[\"'][^\"']{4,}[\"']"

# Lines matching this (case-insensitive) are excluded from the password scan:
# signing config keys, bundled test credentials, comments and placeholders.
PASSWORD_EXCLUDE_REGEX='storepassword|keypassword|testkey|untrusted|^\s*#|^\s*//|^\s*\*|example|placeholder|dummy|changeme|your[_-]?<|sample'

build_combined_pattern() {
  local parts=() i
  for ((i = 1; i < ${#SECRET_RULES[@]}; i += 2)); do
    parts+=("${SECRET_RULES[$i]}")
  done
  parts+=("$PASSWORD_REGEX")
  local IFS='|'
  printf '%s' "${parts[*]}"
}
COMBINED_PATTERN="$(build_combined_pattern)"

password_line_is_safe() {
  local line="$1"
  [[ ${line,,} =~ $PASSWORD_EXCLUDE_REGEX ]]
}

content_line_is_whitelisted() {
  local line="$1" w
  for w in "${CONTENT_WHITELIST[@]}"; do
    [[ $line == *"$w"* ]] && return 0
  done
  return 1
}

classify_line() {
  local path="$1" lineno="$2" line="$3"
  local i label pattern

  for ((i = 0; i < ${#SECRET_RULES[@]}; i += 2)); do
    label="${SECRET_RULES[$i]}"
    pattern="${SECRET_RULES[$((i + 1))]}"
    if [[ $line =~ $pattern ]]; then
      if ! content_line_is_whitelisted "$line"; then
        add_failure "疑似 ${label} / possible credential" "${path}:${lineno}"
        return
      fi
    fi
  done

  if [[ $line =~ $PASSWORD_REGEX ]]; then
    if ! password_line_is_safe "$line"; then
      add_failure "疑似硬编码口令 / possible hard-coded password" "${path}:${lineno}"
      return
    fi
  fi
}

scan_text_full() {
  local path="$1"
  # A tracked file that no longer exists on disk (removed but not yet staged
  # in a shared working tree) is skipped for content scanning; the name and
  # size checks still ran above.
  [ -f "$path" ] || return 0
  local match lineno line
  while IFS= read -r match || [ -n "$match" ]; do
    if [[ $match =~ ^([0-9]+):(.*)$ ]]; then
      classify_line "$path" "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
    fi
  done < <(grep -En -e "$COMBINED_PATTERN" "$path" 2>/dev/null || true)
}

scan_text_staged_diff() {
  local path="$1"
  local lineno=0 line stripped
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      +++) continue ;;
      +*) stripped="${line:1}" ;;
      *) continue ;;
    esac
    lineno=$((lineno + 1))
    classify_line "$path" "$lineno" "$stripped"
  done < <(git diff --cached -- "$path")
}

# ---------------------------------------------------------------------------
# File enumeration
# ---------------------------------------------------------------------------

tracked_files() {
  git ls-files
}

staged_files() {
  git diff --cached --name-only --diff-filter=ACMR --
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

main() {
  local arg
  for arg in "$@"; do
    case "$arg" in
      --staged) STAGED_MODE=1 ;;
      --help|-h) usage; exit 0 ;;
      *) echo "Unknown argument: $arg" >&2; usage; exit 2 ;;
    esac
  done

  if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "audit_repo.sh: not inside a git work tree." >&2
    exit 2
  fi

  local files=()
  if [ "$STAGED_MODE" -eq 1 ]; then
    log_info "staged mode: auditing staged files and staged diff"
    mapfile -t files < <(staged_files)
  else
    log_info "full mode: auditing all tracked files"
    mapfile -t files < <(tracked_files)
  fi

  local path size
  for path in "${files[@]}"; do
    [ -n "$path" ] || continue
    check_name_blacklist "$path"

    if [ "$STAGED_MODE" -eq 1 ]; then
      size="$(git cat-file -s ":$path" 2>/dev/null || echo 0)"
    elif [ -f "$path" ]; then
      size="$(stat -c %s "$path")"
    else
      size=0
    fi
    check_size "$path" "$size"

    if is_binary_path "$path"; then
      continue
    fi

    if [ "$STAGED_MODE" -eq 1 ]; then
      scan_text_staged_diff "$path"
    else
      scan_text_full "$path"
    fi
  done

  if [ "${#FAILURES[@]}" -gt 0 ]; then
    printf '\n[audit] 审计失败 / Audit FAILED — %d violation(s):\n' "${#FAILURES[@]}" >&2
    local f
    for f in "${FAILURES[@]}"; do
      printf '  - %s\n' "$f" >&2
    done
    cat >&2 <<'EOF'

请先移除上述违规文件/内容后再提交。如某条规则误拦了合法源码，请在
scripts/audit_repo.sh 的白名单机制中登记并说明理由。
Remove the offending files/content before committing. If a rule is a false
positive on legitimate source, register it in the audit script whitelist.
EOF
    exit 1
  fi

  log_info "audit passed: ${#files[@]} file(s) clean."
}

main "$@"
