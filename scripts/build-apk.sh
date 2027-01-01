#!/usr/bin/env bash
#
# build-apk.sh — thin CI convenience wrapper around the Gradle assemble task.
#
# Usage:
#   scripts/build-apk.sh <debug|release> [abi]
#
# This script only wraps the Gradle invocation. The heavy environment
# (JDK, Android SDK/NDK, Rust target) is provisioned by the Android build
# workflow; running it on a machine without that setup is not supported.
#
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BUILD_TYPE="${1:-debug}"
ABI="${2:-}"

case "$BUILD_TYPE" in
  debug)   TASK="assembleDebug" ;;
  release) TASK="assembleRelease" ;;
  *) echo "Usage: scripts/build-apk.sh <debug|release> [abi]" >&2; exit 2 ;;
esac

echo "[apk] build_type=$BUILD_TYPE abi=${ABI:-n/a} task=$TASK"

./gradlew "$TASK" --no-daemon -I scripts/release-signing.gradle
