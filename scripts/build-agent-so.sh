#!/usr/bin/env bash
#
# build-agent-so.sh — cross-compile the agent cdylib (libtermux_agent.so)
# for the requested Android ABIs with the NDK toolchain, then stage the
# resulting shared libraries under agent-rs/jniLibs/<abi>/.
#
# Usage:
#   scripts/build-agent-so.sh [abi...]
#
#   abi: arm64-v8a | armeabi-v7a | x86_64
#
#   With no arguments, all three ABIs are built:
#     arm64-v8a armeabi-v7a x86_64
#
# Environment:
#   ANDROID_NDK_HOME  NDK root (preferred).
#   ANDROID_NDK_ROOT   Fallback NDK root.
#   ANDROID_HOME       Fallback: <ANDROID_HOME>/ndk/<NDK_VERSION>.
#   NDK_VERSION        Pinned NDK revision (default 25.2.9519653).
#   ANDROID_API        Min SDK API level used by the NDK clang wrappers.

set -euo pipefail

NDK_VERSION="${NDK_VERSION:-25.2.9519653}"
ANDROID_API="${ANDROID_API:-24}"
DEFAULT_ABIs=(arm64-v8a armeabi-v7a x86_64)

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
AGENT_RS_DIR="$REPO_ROOT/agent-rs"

if [ ! -d "$AGENT_RS_DIR" ]; then
  echo "[agent-so] agent-rs directory not found: $AGENT_RS_DIR" >&2
  exit 1
fi

if [ "$#" -gt 0 ]; then
  ABIs=("$@")
else
  ABIs=("${DEFAULT_ABIs[@]}")
fi

# ABI → Rust target triple and NDK clang wrapper name.
abi_to_triple() {
  case "$1" in
    arm64-v8a)    printf 'aarch64-linux-android' ;;
    armeabi-v7a)  printf 'armv7-linux-androideabi' ;;
    x86_64)       printf 'x86_64-linux-android' ;;
    *) return 1 ;;
  esac
}

abi_to_linker_name() {
  case "$1" in
    arm64-v8a)    printf "aarch64-linux-android${ANDROID_API}-clang" ;;
    armeabi-v7a)  printf "armv7a-linux-androideabi${ANDROID_API}-clang" ;;
    x86_64)       printf "x86_64-linux-android${ANDROID_API}-clang" ;;
    *) return 1 ;;
  esac
}

# Resolve the NDK root once, before per-ABI work begins.
NDK_ROOT="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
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

AR_TOOL="$TOOLCHAIN_DIR/bin/llvm-ar"
if [ ! -x "$AR_TOOL" ]; then
  echo "[agent-so] NDK llvm-ar not found: $AR_TOOL" >&2
  exit 1
fi

is_elf_shared_object() {
  local so="$1" magic
  [ -f "$so" ] || return 1
  [ -s "$so" ] || return 1
  magic="$(head -c 4 "$so" | od -An -tx1 | tr -d ' \n')"
  [ "$magic" = "7f454c46" ]
}

build_abi() {
  local abi="$1"
  local triple linker_name linker clang_wrapper
  triple="$(abi_to_triple "$abi")" || {
    echo "[agent-so] unknown ABI: '$abi' (expected arm64-v8a | armeabi-v7a | x86_64)" >&2
    exit 2
  }
  linker_name="$(abi_to_linker_name "$abi")"

  linker="$TOOLCHAIN_DIR/bin/$linker_name"
  if [ ! -x "$linker" ]; then
    echo "[agent-so] NDK linker not found: $linker" >&2
    exit 1
  fi

  clang_wrapper="$TOOLCHAIN_DIR/bin/$linker_name"
  [ -x "$clang_wrapper" ] || clang_wrapper="$TOOLCHAIN_DIR/bin/clang"

  # CARGO_TARGET_<TRIPLE>_LINKER: aarch64-linux-android → AARCH64_LINUX_ANDROID.
  local target_upper target_us
  target_upper="$(printf '%s' "$triple" | tr '[:lower:]-' '[:upper:]_')"
  target_us="$(printf '%s' "$triple" | tr '-' '_')"

  echo "[agent-so] ABI=$abi triple=$triple"
  echo "[agent-so] NDK=$NDK_ROOT"
  echo "[agent-so] linker=$linker"

  (
    cd "$AGENT_RS_DIR"
    env \
      "CARGO_TARGET_${target_upper}_LINKER=$linker" \
      AR="$AR_TOOL" \
      "AR_${target_us}=$AR_TOOL" \
      "CC_${triple}=$clang_wrapper" \
      "CC_${target_us}=$clang_wrapper" \
      "CXX_${triple}=${linker_name%clang}clang++" \
      "CXX_${target_us}=${linker_name%clang}clang++" \
      cargo build --release --locked -p android-bridge --target "$triple"
  )

  local src_so dest_dir dest_so
  src_so="$AGENT_RS_DIR/target/$triple/release/libtermux_agent.so"
  if [ ! -f "$src_so" ]; then
    echo "[agent-so] built library not found: $src_so" >&2
    exit 1
  fi

  dest_dir="$REPO_ROOT/agent-rs/jniLibs/$abi"
  dest_so="$dest_dir/libtermux_agent.so"
  mkdir -p "$dest_dir"
  cp "$src_so" "$dest_so"

  if ! is_elf_shared_object "$dest_so"; then
    echo "[agent-so] staged artifact is not an ELF shared object: $dest_so" >&2
    exit 1
  fi

  echo "[agent-so] installed $dest_so"
}

for abi in "${ABIs[@]}"; do
  build_abi "$abi"
done

echo "[agent-so] done: ${ABIs[*]}"
