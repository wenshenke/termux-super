# termux-super

An Android app built on top of the [Termux](https://termux.com) terminal environment,
with an integrated on-device AI agent. The application keeps the Termux package
identifier `com.termux` and the native Termux bootstrap / `pkg` ecosystem, and
groups the surface into four screens:

1. **Agent** — conversation view for the on-device agent, streaming replies,
   tool status and result cards.
2. **Terminal** — the original Termux terminal, unchanged in behavior.
3. **Files** — file manager view over the device file system.
4. **Browser** — an in-app browser, running in a separate background process.

> Status: the project is under active development. Some modules are still
> stubs; builds and behavior evolve between releases.

## ⚠️ Installation note — read before installing

This app carries its own signing key and is **not signed by the official
Termux developer**. You cannot install it over an existing official Termux
installation — Android reports a signature conflict and refuses the install.

Before installing:

1. Back up your Termux data: export any files you keep under the Termux
   home directory, and back up session / configuration data you want to keep.
2. Uninstall the official Termux installation.
3. Install the APK from the release artifact you obtained.

Your backed-up home directory can be restored after installation.

## Architecture overview

```text
┌──────────────────────────── UI layer (self-drawn, Rust) ────────────────────────────┐
│  Agent screen · Terminal view · Files view · Browser panel · tool result cards       │
└──────────────▲───────────────────────────────────────────────────────────┬───────────┘
               │ AgentEvent stream (ordered events)                          │ AgentCommand
┌──────────────┴───────────────────────────────────────────────────────────▼───────────┐
│                        Agent session boundary (runtime)                              │
│              command / event channels · session snapshot · reconnect              │
├────────────────────────────────────────────────────────────────────────────────────┤
│  Agent kernel: two-level loop · steering / follow-up queues · tool registry          │
│  · model provider adapters (OpenAI Chat, OpenAI Responses, Anthropic Messages)         │
│  · session store (conversation tree, history, context compaction)                  │
│  · extension host and built-in terminal / browser / file extensions                  │
├────────────────────────────────────────────────────────────────────────────────────┤
│  Platform abstraction traits (pure Rust): shell runner, terminal, browser, files,    │
│  file engine — implemented by the Android shell and mockable for tests.             │
└────────────────────────────────────────────────────────────────────────────────────┘
                                   ▲ implemented via JNI
┌──────────────────────────────── Android platform layer ─────────────────────────────┐
│  Java thin glue · JNI bridge · agent service · browser service (separate process)   │
└────────────────────────────────────────────────────────────────────────────────────┘
```

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the Rust crate layering
and dependency rules.

## Repository layout

| Path | Contents |
|---|---|
| `app/` | Android application module (Java thin glue, activities, services, resources) |
| `terminal-view/`, `terminal-emulator/`, `termux-shared/` | Upstream Termux library modules, retained from the Termux app |
| `agent-rs/` | Rust workspace: agent kernel, model providers, session store, extensions, file engine, UI engine, Android shell |
| `scripts/` | Repository audit gate, hook installer, native library build and artifact cleanup scripts |
| `.github/workflows/` | CI: audit gate, Rust tests/clippy, Android APK build |
| `docs/` | Public architecture documentation |

## Building

### Pure Rust checks (no Android SDK required)

The Rust workspace lives under `agent-rs/`. On a machine with a Rust toolchain:

```bash
cd agent-rs
cargo test --workspace --exclude android-shell
cargo fmt --all -- --check
```

### Android APK

Android builds (NDK cross-compilation, Gradle packaging) run in GitHub Actions:

- **Android build** workflow can be triggered manually from the Actions tab,
  choosing the target ABI (`arm64-v8a`, `armeabi-v7a`, `x86_64`, or all),
  the build type (`debug` / `release`), and whether to attach the APK to a
  prerelease.
- Pushes to `main` that touch app or Rust sources build a `debug` APK for
  `arm64-v8a` automatically.

### Where to get the APK

- **Development / verification builds** are uploaded as Actions artifacts
  with a short retention period. They require access to the Actions area.
- **Installable builds** are attached to GitHub Releases as prereleases.
  Public release APKs can be downloaded directly from the release page.

## Repository hygiene and audit

The repository keeps internal notes, secrets, keystores, local configuration
and build artifacts out of the source tree:

- A local pre-commit hook audits staged changes before a commit. Enable it
  once after cloning:

  ```bash
  scripts/setup-hooks.sh
  ```

- The CI audit workflow audits the full tracked tree and entire history
  (secret scanning, blacklisted paths, oversized files, local machine paths)
  before any build or release job runs.

If an audit rule flags a legitimate source file, register it in the whitelist
section of `scripts/audit_repo.sh` and document the reason.

## License

- The application code inherited from [termux/termux-app](https://github.com/termux/termux-app)
  is released under **GPLv3 only**; original upstream copyright and license
  notices are retained. See [`LICENSE.md`](LICENSE.md).
- Bundled third-party modules carry their own license exceptions: the terminal
  emulator code is Apache-2.0, and the shared library is MIT — see the
  `LICENSE.md` files under `terminal-view/`, `terminal-emulator/` and
  `termux-shared/`.
- The agent orchestration kernel is a clean-room reimplementation following a
  MIT-licensed open-source coding agent reference; the third-party license
  terms of that reference apply to its attributed portions.
- Additions and the Rust workspace are contributed under the same GPLv3
  terms unless a crate states otherwise.

## Contributing

- Read [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) before changing crate
  boundaries.
- Run the Rust checks and the local audit hook before opening a pull request.
- Keep secrets, personal data, local paths and internal notes out of every
  commit.
