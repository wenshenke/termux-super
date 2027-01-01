#!/usr/bin/env bash
#
# audit_repo.sh — Repository hygiene & secret audit hard gate.
#
# Implements the repository blacklist (internal discussion documents, local
# secrets/keystores, temporary/build artifacts, large binaries) and scans
# tracked text files for credential fingerprints and local machine paths.
#
# Exit code 0 = audit passed; non-zero = at least one violation (details
# printed to stderr).
#
# Usage:
#   scripts/audit_repo.sh            # audit all tracked files (CI full mode)
#   scripts/audit_repo.sh --staged  # audit only staged changes (pre-commit)
#   scripts/audit_repo.sh --help
#
# Whitelist mechanism:
#   * NAME_WHITELIST        — exact repo-relative paths exempt from a name rule.
#   * TOKEN_NAME_WHITELIST  — basename globs exempt from the *token* rule.
#   * SECRET_NAME_WHITELIST — basename globs exempt from the *secret* rule.
#   Add a legitimate source file here only when its name genuinely trips a
#   broad rule; document the reason in a comment next to the entry.
#
set -euo pipefail
IFS=$'\n\t'

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------

# Any tracked file larger than this many bytes fails the audit.
MAX_SIZE_BYTES=$((5 * 1024 * 1024))

# Exact repo-relative paths allowed despite otherwise-matching name rules.
NAME_WHITELIST=(
  # Upstream public debug test signing key (Termux upstream, untrusted/test only).
  "app/testkey_untrusted.jks"
)

# Basename globs allowed despite matching *token* (case-insensitive).
TOKEN_NAME_WHITELIST=(
  # Legitimate source: shell/command tokenizer classes.
  "*Tokenizer*"
  "*tokenizer*"
)

# Basename globs allowed despite matching *secret* (case-insensitive).
SECRET_NAME_WHITELIST=()

# Line-level regex whitelist: matched substrings that are known safe test /
# example fixtures (not real local machine paths or credentials). Register
# each entry here with a comment explaining the reason.
CONTENT_WHITELIST=(
  # (intentionally empty: do not add machine-specific paths here)
)

# File extensions treated as binary by the content scan (no secret regex).
BINARY_EXT_REGEX='\.(jks|keystore|jar|apk|aab|so|aar|dex|bin|png|jpe?g|gif|webp|webm|ico|woff2?|ttf|otf|zip|gz|7z|xz|mp3|mp4|pdf|db|sqlite3?|cache)$'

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
audit_repo.sh — repository hygiene & secret audit gate.

Options:
  --staged   Scan only files currently staged (git index) and the staged diff.
  --help, -h Show this help message.

Exit codes:
  0  Audit passed.
  1  One or more violations found.
  2  Usage / environment error (not a repository violation).
EOF
}

log_info() { printf '[audit] %s\n' "$*" >&2; }
log_warn() { printf '[audit] WARN: %s\n' "$*" >&2; }

add_failure() {
  local reason="$1"; shift
  FAILURES+=("${reason} :: $*")
}

matches_glob() {
  # $1 = haystack, $2 = glob (case-insensitive match)
  local haystack="$1" glob="$2"
  case "${haystack,,}" in
    $glob) return 0 ;;
    *) return 1 ;;
  esac
}

in_whitelist() {
  local path="$1"
  for w in "${NAME_WHITELIST[@]}"; do
    [ "$path" = "$w" ] && return 0
  done
  return 1
}

basename() { printf '%s' "${1##*/}"; }

is_binary_path() {
  local path="$1"
  [[ $path =~ $BINARY_EXT_REGEX ]]
}

# ---------------------------------------------------------------------------
# Blacklist: tracked / staged file names
# ---------------------------------------------------------------------------

check_name_blacklist() {
  local path="$1"
  local base
  base="$(basename "$path")"

  if in_whitelist "$path"; then
    return 0
  fi

  # --- Explicit exact names ---
  case "$path" in
    "local.properties")
      add_failure "禁止本地 SDK 配置文件被跟踪 / local.properties must not be committed" "$path"; return 0 ;;
    "keystore.properties")
      add_failure "禁止签名配置文件被跟踪 / keystore.properties must not be committed" "$path"; return 0 ;;
  esac

  # --- Glob blacklist (lowercased comparison) ---
  local lp="${path,,}"

  case "$lp" in
    *design*)
      add_failure "内部设计/商讨文档禁止入库 / internal design document must not be committed" "$path"; return 0 ;;
    *草稿*|*商讨*)
      add_failure "过程草稿/讨论记录禁止入库 / draft or discussion note must not be committed" "$path"; return 0 ;;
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
      add_failure "AAB 产物禁止入库 / AAB artifact must not be committed" "$path"; return 0 ;;
    agent-rs/target/*)
      add_failure "Rust 构建产物目录禁止入库 / agent-rs/target/ build artifact must not be committed" "$path"; return 0 ;;
  esac

  # Prebuilt native agent libraries committed by hand are blocked; they are
  # produced by CI and placed under app/src/main/jniLibs/.
  case "$lp" in
    app/src/main/jnilibs/*.so|app/src/main/jnilibs/*/*.so)
      add_failure "预编译 .so 禁止入库（由 CI 生成）/ prebuilt .so must not be committed" "$path"; return 0 ;;
  esac

  # --- *token* name rule (with whitelist) ---
  if [[ "$lp" == *token* ]]; then
    local w
    local allowed=0
    for w in "${TOKEN_NAME_WHITELIST[@]}"; do
      if matches_glob "$base" "$w"; then allowed=1; break; fi
    done
    if [ "$allowed" -eq 0 ]; then
      add_failure "文件名包含 'token'，疑似凭证文件；如属合法源码请加入 TOKEN_NAME_WHITELIST" "$path"
      return 0
    fi
  fi

  # --- *secret* name rule (with whitelist) ---
  if [[ "$lp" == *secret* ]]; then
    local w
    local allowed=0
    for w in "${SECRET_NAME_WHITELIST[@]}"; do
      if matches_glob "$base" "$w"; then allowed=1; break; fi
    done
    if [ "$allowed" -eq 0 ]; then
      add_failure "文件名包含 'secret'，疑似密钥文件；如属合法源码请加入 SECRET_NAME_WHITELIST" "$path"
      return 0
    fi
  fi
}

# ---------------------------------------------------------------------------
# Blacklist: file size
# ---------------------------------------------------------------------------

check_size() {
  local path="$1" size="$2"
  if [ "$size" -gt "$MAX_SIZE_BYTES" ]; then
    # gradle-wrapper.jar is the only known legitimate in-repo large binary.
    if [ "$path" = "gradle/wrapper/gradle-wrapper.jar" ]; then
      return 0
    fi
    add_failure "文件超过 $((MAX_SIZE_BYTES / 1024 / 1024)) MB 阈值 / file exceeds size threshold (${size} bytes)" "$path"
  fi
}

# ---------------------------------------------------------------------------
# Content scan: secret fingerprints
# ---------------------------------------------------------------------------

# Regex rules: label | bash ERE pattern
SECRET_RULES=(
  "GitHub personal access token (github_pat_)" 'github_pat_[A-Za-z0-9_]{20,}'
  "GitHub personal access token (ghp_)"         'ghp_[A-Za-z0-9]{30,}'
  "GitHub OAuth token (gho_)"                  'gho_[A-Za-z0-9]{30,}'
  "LLM API key (sk-)"                          'sk-[A-Za-z0-9]{20,}'
  "AWS access key ID (AKIA)"                   'AKIA[0-9A-Z]{16}'
  "PEM private key block"                      '-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----'
)

# Password assignment regex: password=/passwd= followed by a quoted value.
PASSWORD_REGEX="(password|passwd)[[:space:]]*[:=][[:space:]]*['\"][^'\"]{4,}['\"]"

# Local machine absolute path regex.
LOCAL_PATH_REGEX='/home/[A-Za-z0-9_-]+/'

# Lines matching this (case-insensitive) are excluded from password scans:
# bundled debug test credentials, comments, examples and placeholders.
PASSWORD_EXCLUDE_REGEX='storepassword|keypassword|testkey|untrusted|^\s*//|^\s*#|example|dummy|placeholder|your[_ -]|<password>|sample|test[_ -]|changeme'

# One combined regex for the single fast grep pass per file.
build_combined_pattern() {
  local parts=() i
  for ((i = 1; i < ${#SECRET_RULES[@]}; i += 2)); do
    parts+=("${SECRET_RULES[$i]}")
  done
  parts+=("$PASSWORD_REGEX" "$LOCAL_PATH_REGEX")
  local IFS='|'
  printf '%s' "${parts[*]}"
}
COMBINED_PATTERN="$(build_combined_pattern)"

password_line_is_safe() {
  local line="$1"
  [[ ${line,,} =~ $PASSWORD_EXCLUDE_REGEX ]]
}

is_content_whitelisted() {
  local line="$1" w
  for w in "${CONTENT_WHITELIST[@]}"; do
    [[ $line =~ $w ]] && return 0
  done
  return 1
}

classify_line() {
  # $1 = file, $2 = line number, $3 = line text
  local path="$1" lineno="$2" line="$3"
  local i label pattern

  for ((i = 0; i < ${#SECRET_RULES[@]}; i += 2)); do
    label="${SECRET_RULES[$i]}"
    pattern="${SECRET_RULES[$((i + 1))]}"
    if [[ $line =~ $pattern ]]; then
      add_failure "疑似 ${label} / possible credential" "${path}:${lineno}"
      return
    fi
  done

  if [[ $line =~ $PASSWORD_REGEX ]]; then
    if ! password_line_is_safe "$line"; then
      add_failure "疑似硬编码口令 / possible hard-coded password" "${path}:${lineno}"
      return
    fi
  fi

  if [[ $line =~ $LOCAL_PATH_REGEX ]]; then
    if ! is_content_whitelisted "$line"; then
      add_failure "本机绝对路径 / local machine absolute path" "${path}:${lineno}"
      return
    fi
  fi
}

scan_text_full() {
  local path="$1"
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
  # Only lines added by the staged diff; line number refers to the new file.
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
    # Skip directories that somehow appear in the index.
    [ -n "$path" ] || continue
    check_name_blacklist "$path"

    if [ "$STAGED_MODE" -eq 1 ]; then
      size="$(git cat-file -s ":$path" 2>/dev/null || echo 0)"
    else
      if [ -f "$path" ]; then
        size="$(stat -c %s "$path")"
      else
        size=0
      fi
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
