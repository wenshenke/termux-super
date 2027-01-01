# Architecture

This document describes the public module structure of `termux-super`: how the
Android application, the Rust workspace, and the platform bridges are layered,
and the dependency rules that keep the agent kernel, UI and platform code
decoupled.

## Process topology

| Process | Contents | Lifecycle |
|---|---|---|
| Main process (`com.termux`) | Four-screen host, agent runtime (Tokio), terminal sessions, agent shell subprocesses | Started on app launch; the agent runtime is held by a foreground service and survives the activity being destroyed. |
| Browser process (`:browser`) | Browser service (WebView pool, tab state) and full-screen browser activity | Lazily started when the browser view is first used; the WebView is returned to the service after the activity closes. |
| External extension subprocess | Optional user-provided script extension (shell / Python / Node) | Spawned on demand when an extension is loaded; restarted with backoff on crash, and retired when the session closes. |

Communication:

- In-process UI ↔ agent kernel: typed in-memory channels (commands in,
  ordered event stream out, one-shot responses).
- Main process ↔ browser process: Android Binder (AIDL), exported as false.
- Large payloads (screenshots, long DOM snapshots, large text) travel by
  file path rather than across Binder, to stay under the single-transaction
  size limit.
- External scripts talk to the runtime over a local Unix domain socket with
  a line-oriented JSON-RPC protocol, restricted to the owning UID.

## Layer boundaries

1. **UI layer** — self-drawn views and tool cards. It talks to the kernel
   only through the command / event message types; it never holds a mutable
   reference to the runtime state machine.
2. **Session runtime** — owns the agent runtime handle, command dispatch,
   event subscription and session snapshots.
3. **Agent kernel** — the orchestration loop, message model, tool registry,
   tool scheduling and cancellation. It has no dependency on networking
   implementation, UI, or the Android platform.
4. **Adaptation layer** — model provider adapters, session store, extension
   host and the built-in extensions.
5. **Platform abstraction** — pure Rust traits describing what the agent
   can do (run shell, drive terminal, drive browser, reveal files, file
  engine), independent of how it is implemented.
6. **Android shell** — JNI bridge, service wiring, and the top-level
   assembly of all crates into the native library.

## Rust workspace layout

The Rust workspace lives under `agent-rs/`. Crates are organized as a layered
directed acyclic graph; a crate may only depend on crates at or below its
layer.

| Crate | Role | Allowed to depend on | Must not depend on |
|---|---|---|---|
| `agent-protocol` | Pure message DTOs: agent commands, events, session snapshot, tool details | `serde` | Runtime logic, Android, JNI |
| `bridge-api` | Platform traits and plain data DTOs for shell / terminal / browser / files / file engine | `serde`, `async-trait`, `thiserror` | Android, JNI, drawing, `agent-core` |
| `agent-core` | Orchestration loop, message model, tool trait, registry, queues, cancellation, tool-change declarations | `tokio`, `serde`, `serde_json`, `async-trait`, `futures`, `thiserror`, `bridge-api` | Model provider implementation, HTTP client, JNI, UI, any `ext-*` |
| `model-providers` | Provider adapters and streaming parsing; implements the kernel's model client | `agent-core`, `reqwest` (rustls), `tokio`, `serde_json` | Android, UI, `ext-*` |
| `session-store` | Conversation tree, history and settings persistence, context compaction | `agent-core`, `tokio`, `serde`, `serde_json`, `chrono`, `uuid` | Android UI, extension implementations |
| `extension-host` | Extension trait, event hooks, per-file mutation queue, search tool, external subprocess extension manager | `agent-core`, `session-store`, `bridge-api`, `tokio`, `serde_json` | Concrete UI implementations, concrete `ext-*` |
| `ext-terminal` | Terminal built-in extension (deferred tool, help text) | `extension-host`, `bridge-api`, `agent-core` | Other `ext-*`, JNI, drawing |
| `ext-browser` | Browser built-in extension (deferred tool, result truncation) | `extension-host`, `bridge-api`, `agent-core` | Other `ext-*`, JNI, drawing |
| `ext-files-ui` | File manager linkage extension (deferred tool, commands) | `extension-host`, `bridge-api`, `agent-core` | Other `ext-*`, JNI, drawing |
| `file-engine` | File operations, archives, SQLite, hex, encoding detection, root/shell channel | `bridge-api`, `tokio`, archive / SQLite / encoding crates | UI, JNI |
| `ui-core` | Design tokens, theme, layout, rasterization, text layout, base components, dirty-region scheduling | Layout, drawing, text-layout crates | `agent-core` internals, JNI, Android View |
| `ui-pages` | Screen views, four-screen container, tool card registry and styles | `ui-core`, `agent-protocol` | Agent kernel loop, model providers, `ext-*`, JNI |
| `android-shell` | JNI exports, platform trait implementations, runtime assembly; compiled to the cdylib `libtermux_agent.so` | All internal crates, `jni` | Does not export a Rust ABI |
| `agent-runtime` | Runtime assembly and wiring of kernel, providers, extensions and engine | `agent-core`, `agent-protocol`, `bridge-api` | UI, Android details |
| `agent-cli` | Command-line entry for headless / local development | `agent-runtime`, internal crates | Android, UI |

### Rules of thumb

- The kernel defines the model client and tool interfaces as traits; concrete
  implementations are injected by the assembly layer.
- Built-in extensions live in their own `ext-*` crates, are registered by
  the assembly layer, and stay inactive by default until activated.
- Shared types crossing the UI ↔ kernel boundary live in `agent-protocol`,
  so the UI engine and the kernel do not depend on each other's internals.
- No dependency cycles are allowed between crates.
- JNI and Android types are confined to `android-shell`; pure crates must
  stay buildable and testable on a plain Linux host.

## Native library linkage

`android-shell` is compiled to `libtermux_agent.so` by the CI build and
placed under `app/src/main/jniLibs/<abi>/`. The Android side loads the
library lazily when agent features are first used, rather than at cold
startup. The library is produced by the build pipeline and is not committed
to the repository.

## Android side

The Java layer stays a thin glue: the custom view that hosts the Rust-rendered
surface, the JNI bridge, and the browser service / activity. All orchestration,
tool logic, file operations and UI state live in the Rust workspace.
