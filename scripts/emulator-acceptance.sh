#!/usr/bin/env bash
#
# emulator-acceptance.sh — M0 functional acceptance on a running emulator.
#
# Installs the debug APK, launches the main activity and asserts concrete
# functional facts (not merely "process alive"):
#
#   1. Install succeeds; main activity starts; process is alive.
#   2. Cold start lands on the first screen (agent): logcat and the UI
#      hierarchy both report screen=agent.
#   3. Bootstrap really completed: $PREFIX/bin/bash exists; no bootstrap
#      error marker in logcat.
#   4. Agent kernel assembled: logcat reports nativeStart=true.
#   5. Four screens are reachable by horizontal swipe: logcat reports
#      screen=termux → screen=files → screen=browser; the UI hierarchy
#      reports screen=files and screen=browser; four screenshots saved.
#   6. The original terminal on screen 2 runs a shell command: a touch
#      marker file appears under $HOME.
#   7. The :browser process has not been started.
#   8. No FATAL exception / ANR / native crash marker in logcat.
#   9. All four screenshots are present.
#
# Usage:
#   scripts/emulator-acceptance.sh <apk-path> <out-dir>
#
# Diagnostics (logcat, UI dumps, screenshots) are collected into <out-dir>
# on every run, including failures. Exit code 0 = PASS, non-zero = FAIL.
# The script does not depend on jq.

set -uo pipefail

APK="${1:-}"
OUT="${2:-}"
if [ -z "$APK" ] || [ -z "$OUT" ]; then
  echo "Usage: scripts/emulator-acceptance.sh <apk-path> <out-dir>" >&2
  exit 2
fi
if [ ! -f "$APK" ]; then
  echo "[acceptance] APK not found: $APK" >&2
  exit 2
fi

PKG="com.termux"
ACTIVITY="com.termux/.app.TermuxActivity"
BROWSER_PROCESS="com.termux:browser"

mkdir -p "$OUT"

FAILED=0
FAIL_REASONS=()

timestamp() { date '+%Y-%m-%d %H:%M:%S'; }
log()  { echo "[acceptance] $(timestamp) $*"; }
fail() {
  FAILED=1
  FAIL_REASONS+=("$*")
  echo "[acceptance] FAIL: $*" >&2
}

# ---------------------------------------------------------------------------
# Device helpers
# ---------------------------------------------------------------------------

wm_size() {
  adb shell wm size 2>/dev/null | sed -n 's/.* \([0-9]*\)x\([0-9]*\).*/\1 \2/p' | head -n 1
}

logcat_has() {
  local needle="$1"
  adb logcat -d 2>/dev/null | grep -qF -- "$needle"
}

# Device-clock timestamp used as a lower bound for logcat -T so a marker
# emitted before an action cannot stale-pass the check afterwards. Line-count
# snapshots are unreliable because logcat -d interleaves multiple buffers.
logcat_mark() {
  adb shell date '+%m-%d %H:%M:%S.000' 2>/dev/null | tr -d '\r\n'
}

logcat_since_has() {
  local mark="$1" needle="$2"
  [ -n "$mark" ] || return 1
  adb logcat -d -T "$mark" 2>/dev/null | grep -qF -- "$needle"
}

dump_ui() {
  # $1 = destination xml path on host
  local dst="$1"
  rm -f "$dst"
  adb shell rm -f /sdcard/acceptance-ui.xml >/dev/null 2>&1 || true
  adb shell uiautomator dump /sdcard/acceptance-ui.xml >/dev/null 2>&1 || true
  adb pull /sdcard/acceptance-ui.xml "$dst" >/dev/null 2>&1 || true
}

ui_contains() {
  local xml="$1" marker="$2"
  [ -f "$xml" ] && grep -qF -- "$marker" "$xml"
}

wait_for() {
  # $1 description, $2 timeout seconds, $3 interval seconds, then check command
  local description="$1" timeout="$2" interval="$3"
  shift 3
  local deadline
  deadline=$(( $(date +%s) + timeout ))
  log "waiting up to ${timeout}s: $description"
  while true; do
    if "$@"; then
      log "ok: $description"
      return 0
    fi
    if [ "$(date +%s)" -ge "$deadline" ]; then
      log "timeout: $description"
      return 1
    fi
    sleep "$interval"
  done
}

screenshot() {
  # $1 = output file name under OUT
  local name="$1"
  adb exec-out screencap -p > "$OUT/$name" 2>/dev/null || true
  if [ ! -s "$OUT/$name" ]; then
    log "screenshot missing or empty: $name"
  fi
}

# ---------------------------------------------------------------------------
# Diagnostics collection (always runs, including on failure)
# ---------------------------------------------------------------------------

collect_diagnostics() {
  log "collecting diagnostics into $OUT"
  adb logcat -d > "$OUT/logcat-full.txt" 2>&1 || true
  adb logcat -b crash -d > "$OUT/logcat-crash.txt" 2>&1 || true
  adb shell dumpsys activity activities > "$OUT/activities.txt" 2>&1 || true
  adb shell dumpsys window windows > "$OUT/windows.txt" 2>&1 || true
  adb shell pidof "$PKG" > "$OUT/pid-main.txt" 2>&1 || true
  adb shell pidof "$BROWSER_PROCESS" > "$OUT/pid-browser.txt" 2>&1 || true
  dump_ui "$OUT/ui-final.xml"
}
trap collect_diagnostics EXIT

# ---------------------------------------------------------------------------
# 1. Device, install, launch
# ---------------------------------------------------------------------------

log "waiting for device"
adb wait-for-device

booted=""
for _ in $(seq 1 90); do
  booted="$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r' | tr -d '\n')"
  [ "$booted" = "1" ] && break
  sleep 2
done
if [ "$booted" != "1" ]; then
  fail "emulator did not finish booting (boot_completed=$booted)"
  exit 1
fi

adb shell input keyevent 82 >/dev/null 2>&1 || true
adb shell wm dismiss-keyguard >/dev/null 2>&1 || true

log "installing $APK"
if ! adb install -r -t "$APK" > "$OUT/install.txt" 2>&1; then
  fail "adb install failed (see install.txt)"
  cat "$OUT/install.txt" >&2 || true
  exit 1
fi

adb logcat -c >/dev/null 2>&1 || true
adb shell am force-stop "$PKG" >/dev/null 2>&1 || true

log "launching $ACTIVITY"
adb shell am start -W -n "$ACTIVITY" > "$OUT/am-start.txt" 2>&1 || true
cat "$OUT/am-start.txt" || true

main_process_alive() {
  adb shell pidof "$PKG" 2>/dev/null | tr -d '\r\n' | grep -q .
}
if ! wait_for "main process $PKG alive" 30 2 main_process_alive; then
  fail "process $PKG is not running after launch"
  exit 1
fi

# ---------------------------------------------------------------------------
# 2. Cold start lands on screen 1 (agent)
# ---------------------------------------------------------------------------

if ! wait_for "logcat reports screen=agent" 180 3 logcat_has "ShellHost: screen=agent"; then
  fail "logcat did not report ShellHost: screen=agent"
fi

check_ui() {
  dump_ui "$1"
  ui_contains "$1" "$2"
}
if ! wait_for "UI hierarchy reports screen=agent" 180 3 check_ui "$OUT/ui-screen-agent.xml" "screen=agent"; then
  fail "UI hierarchy did not report screen=agent"
fi

screenshot screen-1.png

# ---------------------------------------------------------------------------
# 3. Bootstrap really completed
# ---------------------------------------------------------------------------

bootstrap_ready() {
  adb shell run-as "$PKG" ls files/usr/bin/bash >/dev/null 2>&1
}
if ! wait_for "bootstrap bash at files/usr/bin/bash" 180 3 bootstrap_ready; then
  fail "bootstrap did not complete: files/usr/bin/bash missing"
fi

for err in "Termux Bootstrap Error" "Bootstrap Error" "Moving termux prefix staging to prefix directory failed"; do
  if logcat_has "$err"; then
    fail "bootstrap error marker in logcat: $err"
  fi
done

# ---------------------------------------------------------------------------
# 4. Agent kernel assembled
# ---------------------------------------------------------------------------

native_start_logged() { logcat_has "AgentHostService: nativeStart=true"; }
if ! wait_for "logcat reports nativeStart=true" 120 3 native_start_logged; then
  fail "AgentHostService: nativeStart=true not observed (kernel assembly failed)"
fi

# ---------------------------------------------------------------------------
# 5. Four screens reachable by swipe
# ---------------------------------------------------------------------------

read -r width height < <(wm_size) || true
width="${width:-1080}"
height="${height:-1920}"
center_y=$(( height / 2 ))
left_x=$(( width / 10 ))
right_x=$(( width * 9 / 10 ))

swipe_next() { adb shell input swipe "$right_x" "$center_y" "$left_x" "$center_y" 300; }
swipe_prev() { adb shell input swipe "$left_x" "$center_y" "$right_x" "$center_y" 300; }

go_screen() {
  local expected="$1" dump="$2"
  local mark
  mark="$(logcat_mark)"
  swipe_next
  if ! wait_for "logcat reports screen=$expected" 30 2 logcat_since_has "$mark" "ShellHost: screen=$expected"; then
    fail "logcat did not report ShellHost: screen=$expected"
  fi
  if ! wait_for "UI hierarchy reports screen=$expected" 30 2 check_ui "$dump" "screen=$expected"; then
    fail "UI hierarchy did not report screen=$expected"
  fi
}

go_screen termux "$OUT/ui-screen-termux.xml"
screenshot screen-2.png

go_screen files "$OUT/ui-screen-files.xml"
screenshot screen-3.png

go_screen browser "$OUT/ui-screen-browser.xml"
screenshot screen-4.png

# ---------------------------------------------------------------------------
# 6. Original terminal on screen 2 runs a command
# ---------------------------------------------------------------------------

# Navigate back: browser → files → termux.
mark_back="$(logcat_mark)"
swipe_prev
wait_for "back to files screen" 20 2 logcat_since_has "$mark_back" "ShellHost: screen=files" || true
swipe_prev
if ! wait_for "back to termux screen" 20 2 logcat_since_has "$mark_back" "ShellHost: screen=termux"; then
  fail "could not navigate back to screen=termux for terminal check"
fi

log "focusing terminal area and typing marker command"
adb shell input tap $(( width / 2 )) "$center_y"
sleep 1
adb shell input text 'touch%stermux-ok-marker'
adb shell input keyevent 66

marker_ok() {
  adb shell run-as "$PKG" ls files/home/termux-ok-marker >/dev/null 2>&1
}
if ! wait_for "terminal marker file files/home/termux-ok-marker" 30 2 marker_ok; then
  fail "terminal on screen 2 did not execute the touch command (marker file missing)"
  adb logcat -d | tail -n 80 >&2 || true
fi

# ---------------------------------------------------------------------------
# 7. :browser process must not have been started
# ---------------------------------------------------------------------------

browser_pid() {
  adb shell pidof "$BROWSER_PROCESS" 2>/dev/null | tr -d '\r\n'
}
browser_empty=1
for _ in $(seq 1 5); do
  pid="$(browser_pid)"
  if [ -n "$pid" ]; then
    browser_empty=0
    break
  fi
  sleep 2
done
if [ "$browser_empty" -eq 0 ]; then
  fail ":browser process was started before it was requested (pid=$(browser_pid))"
fi

# ---------------------------------------------------------------------------
# 8. Crash / ANR markers
# ---------------------------------------------------------------------------

for err in "FATAL EXCEPTION" "ANR in" "SIGSEGV" "AndroidRuntime: FATAL"; do
  if logcat_has "$err"; then
    fail "crash marker in logcat: $err"
  fi
done

# ---------------------------------------------------------------------------
# 9. Screenshots complete
# ---------------------------------------------------------------------------

for shot in screen-1.png screen-2.png screen-3.png screen-4.png; do
  if [ ! -s "$OUT/$shot" ]; then
    fail "screenshot missing or empty: $shot"
  fi
done

# ---------------------------------------------------------------------------
# Result
# ---------------------------------------------------------------------------

if [ "$FAILED" -ne 0 ]; then
  echo "[acceptance] FAIL — ${#FAIL_REASONS[@]} assertion(s) failed:" >&2
  printf '  - %s\n' "${FAIL_REASONS[@]}" >&2
  echo "[acceptance] diagnostics under $OUT" >&2
  exit 1
fi

echo "[acceptance] PASS: M0 acceptance checks passed (bootstrap, four screens, terminal marker, browser idle, no crash markers, 4 screenshots)."
exit 0
