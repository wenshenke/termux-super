#!/usr/bin/env bash
#
# emulator-smoke.sh — install the debug APK on a running emulator, launch the
# main activity and assert the app survives long enough to draw its first
# screen. All diagnostics land in <out_dir> for artifact upload.
#
# Usage:
#   scripts/emulator-smoke.sh <apk-path> <out-dir>
#
set -uo pipefail

APK="${1:-}"
OUT="${2:-}"
if [ -z "$APK" ] || [ -z "$OUT" ]; then
  echo "Usage: scripts/emulator-smoke.sh <apk-path> <out-dir>" >&2
  exit 2
fi
if [ ! -f "$APK" ]; then
  echo "APK not found: $APK" >&2
  exit 2
fi

PKG="com.termux"
ACTIVITY="com.termux/.app.TermuxActivity"
mkdir -p "$OUT"

echo "[smoke] waiting for device"
adb wait-for-device

echo "[smoke] waiting for boot_completed"
booted=""
for _ in $(seq 1 90); do
  booted="$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r' | tr -d '\n')"
  if [ "$booted" = "1" ]; then break; fi
  sleep 2
done
if [ "$booted" != "1" ]; then
  echo "[smoke] emulator did not finish booting (boot_completed=$booted)" >&2
fi

# Unlock the screen so the activity can be resumed on the foreground.
adb shell input keyevent 82 >/dev/null 2>&1 || true
adb shell wm dismiss-keyguard >/dev/null 2>&1 || true

echo "[smoke] installing $APK"
if ! adb install -r -t "$APK" > "$OUT/install.txt" 2>&1; then
  echo "[smoke] adb install failed:" >&2
  cat "$OUT/install.txt" >&2
  adb logcat -d > "$OUT/logcat-full.txt" 2>&1 || true
  exit 1
fi

adb logcat -c >/dev/null 2>&1 || true
adb shell am force-stop "$PKG" >/dev/null 2>&1 || true

echo "[smoke] launching $ACTIVITY"
adb shell am start -W -n "$ACTIVITY" > "$OUT/am-start.txt" 2>&1 || true
cat "$OUT/am-start.txt"

sleep 6
adb exec-out screencap -p > "$OUT/screenshot-early.png" 2>/dev/null || true
sleep 14
adb exec-out screencap -p > "$OUT/screenshot.png" 2>/dev/null || true

# --- collect diagnostics (always) -------------------------------------------
adb logcat -b crash -d > "$OUT/logcat-crash.txt" 2>&1 || true
adb logcat -d > "$OUT/logcat-full.txt" 2>&1 || true
adb shell dumpsys activity exit-info "$PKG" > "$OUT/exit-info.txt" 2>&1 || true
adb shell dumpsys activity activities > "$OUT/activities.txt" 2>&1 || true
adb shell dumpsys window windows > "$OUT/windows.txt" 2>&1 || true
adb shell pm path "$PKG" > "$OUT/pm-path.txt" 2>&1 || true

# --- assertions --------------------------------------------------------------
failed=0
fail() {
  echo "[smoke] FAIL: $1" >&2
  failed=1
}

PID="$(adb shell pidof "$PKG" 2>/dev/null | tr -d '\r' | tr -d '\n' | awk '{print $1}')"
echo "$PID" > "$OUT/pid.txt"
if [ -z "$PID" ]; then
  fail "process $PKG is not running after launch"
else
  echo "[smoke] $PKG alive with pid $PID"
fi

if ! grep -Eq "com\.termux/\.app\.TermuxActivity.*(Resumed|topResumed)|ResumedActivity.*com\.termux/\.app\.TermuxActivity|topResumedActivity.*com\.termux/\.app\.TermuxActivity" "$OUT/activities.txt"; then
  fail "TermuxActivity is not the resumed activity"
else
  echo "[smoke] TermuxActivity is resumed"
fi

if grep -Eq "FATAL EXCEPTION|UnsatisfiedLinkError|SIGSEGV|SIGABRT|>>> $PKG|ANR in $PKG|E AndroidRuntime" "$OUT/logcat-full.txt" "$OUT/logcat-crash.txt" 2>/dev/null; then
  echo "[smoke] crash/exception markers found in logcat:" >&2
  grep -nE "FATAL EXCEPTION|UnsatisfiedLinkError|SIGSEGV|SIGABRT|>>> $PKG|ANR in $PKG|E AndroidRuntime" \
    "$OUT/logcat-full.txt" "$OUT/logcat-crash.txt" 2>/dev/null | head -n 60 >&2
  failed=1
fi

if grep -Eq "FATAL EXCEPTION" "$OUT/exit-info.txt" 2>/dev/null; then
  echo "[smoke] crash recorded in exit-info:" >&2
  cat "$OUT/exit-info.txt" >&2
  failed=1
fi

if [ "$failed" -ne 0 ]; then
  echo "[smoke] ---- last 120 lines of logcat ----" >&2
  tail -n 120 "$OUT/logcat-full.txt" >&2 || true
  echo "[smoke] ---- crash buffer ----" >&2
  cat "$OUT/logcat-crash.txt" >&2 || true
  exit 1
fi

echo "[smoke] OK: app launched, stayed alive and TermuxActivity is in the foreground"
exit 0
