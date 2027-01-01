#!/usr/bin/env bash
#
# build-agent-so.sh — cross-compile the android-shell cdylib
# (libtermux_agent.so) for one Android ABI with the NDK toolchain.
#
# Usage:
#   scripts/build-agent-so.sh <abi>
#
#   abi: arm64-v8a | armeabi-v7a | x86_64
#
# Environment:
#   ANDROID_NDK_HOME  NDK root (preferred).
#   ANDROID_HOME      Fallback: <ANDROID_HOME>/ndk/<NDK_VERSION>.
#   NDK_VERSION       Pinned NDK revision (default 22.1.7171670).
#
# If the android-shell crate still has no implementation (missing crate or a
# lib.rs containing only doc comments / stubs), the script exits 0 with a
# SKIP message: the baseline APK builds without the agent library. Once real
# code exists, a compile failure fails this script (no continue-on-error).
#
set -euo pipefail

NDK_VERSION="${NDK_VERSION:-22.1.7171670}"
ANDROID_API=24

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
AGENT_RS_DIR="$REPO_ROOT/agent-rs"

ABI="${1:-}"
if [ -z "$ABI" ] || [ "${2:-}" != "" ]; then
  echo "Usage: scripts/build-agent-so.sh <arm64-v8a|armeabi-v7a|x86_64>" >&2
  exit 2
fi

case "$ABI" in
  arm64-v8a)
    TRIPLE="aarch64-linux-android"
    LINKER_NAME="aarch64-linux-android${ANDROID_API}-clang"
    ;;
  armeabi-v7a)
    TRIPLE="armv7-linux-androideabi"
    LINKER_NAME="armv7a-linux-androideabi${ANDROID_API}-clang"
    ;;
  x86_64)
    TRIPLE="x86_64-linux-android"
    LINKER_NAME="x86_64-linux-android${ANDROID_API}-clang"
    ;;
  *)
    echo "Unknown ABI: '$ABI' (expected arm64-v8a | armeabi-v7a | x86_64)" >&2
    exit 2
    ;;
esac

# Locate the android-shell crate. Supports the current layout
# (agent-rs/android-shell) and a future crates/ layout (agent-rs/crates/android-shell).
SHELL_DIR=""
for candidate in "$AGENT_RS_DIR/android-shell" "$AGENT_RS_DIR/crates/android-shell"; do
  if [ -f "$candidate/Cargo.toml" ]; then
    SHELL_DIR="$candidate"
    break
  fi
done

is_stub() {
  local lib="$1"
  [ -f "$lib" ] || return 0
  # A real implementation has at least one line that is not a doc/line
  # comment, shebang, or blank line.
  # Avoid `grep ... | grep -q` under `set -o pipefail`: an early SIGPIPE on the
  # upstream grep would flip the pipeline status and misclassify a real
  # implementation as a stub.
  if grep -vE '^\s*(//|//!|///|#!|\s*$)' "$lib" >/dev/null 2>&1; then
    return 1
  fi
  return 0
}

if [ -z "$SHELL_DIR" ]; then
  echo "[agent-so] android-shell crate not found — skipping .so build."
  exit 0
fi

if is_stub "$SHELL_DIR/src/lib.rs"; then
  echo "[agent-so] android-shell is still a stub (no implementation yet) — skipping .so build."
  exit 0
fi

# Resolve NDK root.
NDK_ROOT="${ANDROID_NDK_HOME:-}"
if [ -z "$NDK_ROOT" ] && [ "${ANDROID_HOME:-}" != "" ]; then
  NDK_ROOT="$ANDROID_HOME/ndk/$NDK_VERSION"
fi
if [ -z "$NDK_ROOT" ] || [ ! -d "$NDK_ROOT" ]; then
  echo "[agent-so] Android NDK not found. Set ANDROID_NDK_HOME (or ANDROID_HOME with ndk/$NDK_VERSION installed)." >&2
  exit 1
fi

TOOLCHAIN_DIR="$NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64"
if [ ! -d "$TOOLCHAIN_DIR" ]; then
  echo "[agent-so] NDK toolchain directory not found: $TOOLCHAIN_DIR" >&2
  exit 1
fi

LINKER="$TOOLCHAIN_DIR/bin/$LINKER_NAME"
AR_TOOL="$TOOLCHAIN_DIR/bin/llvm-ar"
if [ ! -x "$LINKER" ]; then
  echo "[agent-so] NDK linker not found: $LINKER" >&2
  exit 1
fi
if [ ! -x "$AR_TOOL" ]; then
  echo "[agent-so] NDK llvm-ar not found: $AR_TOOL" >&2
  exit 1
fi

# Translate the triple to the CARGO_TARGET_<NAME>_LINKER variable suffix.
TARGET_UPPER="$(printf '%s' "$TRIPLE" | tr '[:lower:]-' '[:upper:]_')"
LINKER_VAR="CARGO_TARGET_${TARGET_UPPER}_LINKER"
TARGET_US="$(printf '%s' "$TRIPLE" | tr '-' '_')"

# The NDK clang wrapper doubles as the C/C++ compiler for build scripts
# (ring, libsqlite3-sys, etc.). The NDK ships an API-leveled clang for each
# target; fall back to the generic clang when that wrapper is missing.
CLANG_WRAPPER="$TOOLCHAIN_DIR/bin/${LINKER_NAME}"
if [ ! -x "$CLANG_WRAPPER" ]; then
  CLANG_WRAPPER="$TOOLCHAIN_DIR/bin/clang"
fi
if [ ! -x "$CLANG_WRAPPER" ]; then
  echo "[agent-so] NDK clang not found under $TOOLCHAIN_DIR/bin" >&2
  exit 1
fi
CXX_WRAPPER="$TOOLCHAIN_DIR/bin/${TRIPLE}${ANDROID_API}-clang++"
if [ ! -x "$CXX_WRAPPER" ]; then
  CXX_WRAPPER="$TOOLCHAIN_DIR/bin/clang++"
fi

echo "[agent-so] ABI=$ABI triple=$TRIPLE"
echo "[agent-so] NDK=$NDK_ROOT"
echo "[agent-so] linker=$LINKER"

(
  cd "$AGENT_RS_DIR"
  env \
    "$LINKER_VAR=$LINKER" \
    AR="$AR_TOOL" \
    "AR_${TRIPLE//-/_}=$AR_TOOL" \
    "CC_${TRIPLE}=$CLANG_WRAPPER" \
    "CC_${TARGET_US}=$CLANG_WRAPPER" \
    "CXX_${TRIPLE}=$CXX_WRAPPER" \
    "CXX_${TARGET_US}=$CXX_WRAPPER" \
    "CFLAGS_${TRIPLE}=--sysroot=$TOOLCHAIN_DIR/sysroot" \
    "CFLAGS_${TARGET_US}=--sysroot=$TOOLCHAIN_DIR/sysroot" \
    cargo build --release -p android-shell --target "$TRIPLE"
)

RELEASE_DIR="$AGENT_RS_DIR/target/$TRIPLE/release"
SO_DEST_DIR="$REPO_ROOT/app/src/main/jniLibs/$ABI"
SO_DEST="$SO_DEST_DIR/libtermux_agent.so"

# The cdylib output name follows the crate's `[lib] name` (falling back to
# the package name). Accept the canonical name first, then the crate-name
# default, so the build does not depend on which alias the crate sets.
SO_SRC=""
for so_name in libtermux_agent.so libandroid-shell.so; do
  if [ -f "$RELEASE_DIR/$so_name" ]; then
    SO_SRC="$RELEASE_DIR/$so_name"
    break
  fi
done

if [ -z "$SO_SRC" ]; then
  echo "[agent-so] built library not found under $RELEASE_DIR" >&2
  exit 1
fi

mkdir -p "$SO_DEST_DIR"
cp "$SO_SRC" "$SO_DEST"
echo "[agent-so] installed $SO_DEST"
