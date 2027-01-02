# Architecture

This document describes the public structure of the application: how the
Android application, the native UI module, the Rust workspace and the
platform bridges are layered, how processes are isolated, what the four
screens are, and how the code is built and accepted.

## Module layout

| Path | Role |
|---|---|
| `app/` | Android application shell. Main activity entry hook, the agent host foreground service, the JNI bridge, and the browser service/activity with its bridge clients. |
| `shell-ui/` | Native UI module: four-screen host, screen navigation and self-drawn Android Views written in Java. It communicates with the rest of the app only through the documented entry point. |
| `terminal-emulator/`, `terminal-view/`, `termux-shared/` | Upstream terminal emulation and shared utilities, kept unchanged. |
| `agent-rs/` | Rust workspace. The `android-bridge` crate produces the `libtermux_agent.so` shared library loaded by the Android side. |
| `scripts/` | Repository audit gate, local Git hook setup, native library cross-build, and emulator acceptance script. |
| `.github/workflows/` | CI workflows: repository audit, Rust checks, Android build, emulator acceptance. |

Build stack: AGP 4.2.2, Gradle 7.2, JDK 11; `compileSdk 30`, `minSdk 24`,
`targetSdk 28`. The UI is pure Java with no third-party UI library.

## Process topology

| Process | Contents | Lifecycle |
|---|---|---|
| Main process (`com.termux`) | Four-screen host, terminal sessions, agent runtime held by a foreground service. | Started on app launch. The foreground service keeps the runtime alive when the activity is destroyed. |
| Browser process (`:browser`) | Browser service and browser activity. | Lazily started only when the browser feature is first used. It is never bound or started at application startup, from the main activity, or from the terminal service. |

Isolation rules:

- The application class does not load the native agent library or start new
  services.
- The agent runtime is initialized only after the terminal bootstrap has
  finished; before that point no path under the terminal prefix is created or
  written.
- The browser process is reached over Android Binder; its components are
  not exported.

## Four screens

The host presents four fixed screens in this order:

| Index | Screen | Contents |
|---|---|---|
| 0 | Agent | Conversation surface and session entry. Shows an environment-preparing state until the agent runtime reports ready. |
| 1 | Termux | The original terminal session, embedded unchanged inside the host. |
| 2 | Files | File manager surface. |
| 3 | Browser | Browser tab surface. |

Navigation is horizontal swipe between screens. Each screen exposes an
automation marker (`screen=agent`, `screen=termux`, `screen=files`,
`screen=browser`) used by the emulator acceptance checks. The terminal
screen keeps its own focus and input handling; when it is not the active
screen, its focus is cleared and its descendants are blocked from input.

## Layer boundaries

1. **UI layer (`shell-ui`)** — self-drawn views, navigation and screen
   state. It talks to the runtime through command/event messages only; it
   does not hold a mutable reference to the runtime state machine and does
   not depend on upstream app internals.
2. **Application wiring (`app`)** — activity entry hook, foreground service
   lifecycle, JNI loading, bridge clients and browser process binding.
3. **Agent runtime (`agent-rs`)** — orchestration, model access and tool
   execution. It has no dependency on UI code or on the Android platform
   beyond the JNI boundary.
4. **Platform bridge** — JNI between Java and Rust, Binder/AIDL between the
   main and browser processes.
5. **Upstream terminal runtime** — terminal emulation, session model and
   bootstrap installation, preserved as-is.

## Communication protocols

- **UI to runtime (in-process):** typed commands in, ordered event stream
  out, with one-shot responses where needed.
- **Java to Rust:** JNI through `libtermux_agent.so`; the bridge exposes
  startup, command dispatch, event polling and shutdown entry points.
- **Main to browser process:** Binder AIDL, components not exported. Large
  payloads travel by file path rather than across a Binder transaction.
- **External clients:** a local Unix domain socket with a line-oriented
  JSON-RPC protocol, restricted to the owning UID.

## Build and native libraries

- The Rust workspace is checked with `cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace`.
- The agent shared library is cross-compiled for three Android ABIs:
  `arm64-v8a` (`aarch64-linux-android`), `armeabi-v7a`
  (`armv7-linux-androideabi`) and `x86_64` (`x86_64-linux-android`), linked
  with the NDK clang wrappers at API level 24.
- Two NDK revisions are used: one for Gradle's `ndkBuild`, one for the Rust
  cross-build. Staged Rust artifacts live under `agent-rs/jniLibs/<abi>/`
  and are not committed to version control.

## CI workflows

| Workflow | Trigger | Purpose |
|---|---|---|
| `audit.yml` | push, pull request, manual | Tracked-tree hygiene and credential audit, full-history secret scan, and a check that banned internal file names never appear in history. |
| `cargo-test.yml` | Changes under `agent-rs/**` | Rust formatting, clippy and unit tests. |
| `android-build.yml` | Main branch path changes, manual | Cross-compile the native library and build the debug or release APK; APKs are uploaded as an artifact. |
| `emulator-acceptance.yml` | Main branch, pull request, manual | Build the x86_64 debug APK, boot an API 30 emulator and run the functional acceptance script; diagnostics and screenshots are uploaded on every run. |

## Acceptance checks

The emulator acceptance script runs against an x86_64 API 30 `google_apis`
image and verifies functional facts rather than only process liveness:

1. The APK installs and the main activity starts with the process alive.
2. Cold start lands on the agent screen (logcat and UI hierarchy both
   report `screen=agent`).
3. The terminal bootstrap has really completed: `$PREFIX/bin/bash` exists
   and no bootstrap error marker appears in the log.
4. The agent runtime reports a successful start.
5. All four screens are reachable by swipe; the file and browser markers
   appear in the UI hierarchy; one screenshot per screen is saved.
6. The original terminal on screen 2 executes a shell command and produces
   a marker file in `$HOME`.
7. The `:browser` process has not been started.
8. No fatal exception, ANR or native crash marker appears in the log.
9. The four screenshots are present.

On failure the script collects the full logcat, crash buffer, activity and
window dumps, the UI hierarchy and screenshots into the output directory
for inspection.
