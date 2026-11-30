# AMII for OpenIDEA (Anime Meme IDE Integration)

A native OpenIDEA port of **[ani-memes/AMII](https://github.com/ani-memes/AMII)** and **[xirf/amii-vscode](https://github.com/xirf/amii-vscode)** featuring the **MIKU** personality engine, **native floating anime overlays with 9-point screen positioning** via OpenIDEA Plugin API 1.18 (`[[contributes.overlays]]`), an integrated sidebar control panel, a full Control Center dialog, Web Audio sound effects, and custom local asset support — with **zero IDE patching and zero high-risk capabilities**.

> **Inspired by & Ported from [ani-memes/AMII](https://github.com/ani-memes/AMII) & [xirf/amii-vscode](https://github.com/xirf/amii-vscode)**
> Massive credit and thanks to **[Unthrottled](https://github.com/Unthrottled)** and the **`ani-memes`** team for creating the original JetBrains AMII plugin, designing the MIKU personality system, and maintaining the public meme asset catalog.

---

## Features

- **Native Floating Overlays (OpenIDEA API 1.18 `[[contributes.overlays]]`):**
  - Renders animated GIFs/WebPs directly over the OpenIDEA workbench without taking keyboard focus or patching any IDE files.
  - **9-Grid Anchor Positioning** (`top-left`, `top-center`, `top-right`, `middle-left`, `center`, `middle-right`, `bottom-left`, `bottom-center`, `bottom-right`), separately configurable for normal memes and idle memes.
  - **Dimension Capping** with preserved aspect ratio (clamped cleanly to `40–800` px).
  - **Dismissal Modes:** `timed` (left-click a meme to pin it into `focus-loss` mode) and `focus-loss` (dismisses on editor/IDE activity after a configurable grace period; right-click to dismiss immediately).
  - **Web Audio Sound Effects:** Decodes and plays AMII audio clips via Web Audio API with volume control.
- **MIKU Control Sidebar & Control Center Dialog:**
  - Dedicated **AMII (MIKU)** right tool window (`[[contributes.views]]`) with live mood status, compact 3×3 position grid, quick toggles, and instant mood preview buttons.
  - Full **MIKU Control Center** modal dialog (`[[contributes.dialogs]]`) with side-by-side Main/Idle position grids, personality & display tuning, live preview, and custom asset management.
  - **Status Bar Menu** (`😌 MIKU: Calm`) with one-click quick actions.
- **MIKU Personality Engine:**
  - Full 14-mood state machine: Calm, Attentive, Happy, Excited, Relieved, Smug, Shocked, Pouting, Disappointed, Frustrated, Enraged, Waiting, Bored, and Tired.
  - Automatic frustration cool-down every 5 minutes + `AMII: Relax MIKU` reset command.
- **OpenIDEA Event Triggers:**
  - Startup greeting (cooldown-guarded across WASM idle reclaim), Diagnostics / Error watcher (`problems-changed`), VCS reactions (`vcs-changed`), Idle/Waiting progression (`Patient` → `Bored` → `Tired`), Silence Breaker, and On-Demand memes.
- **AI Tool & CLI Hooks (`agy`, `claude`, `codex`, generic CLI):**
  - Whitelist-first hook integration using OpenIDEA API 1.18 `watch_paths` (`hook_event.json` inside `fs.plugin-dir`) with **zero extra capabilities**.
  - Celebrates only passing whitelisted test commands (`test-pass`) by default, with configurable event & command whitelists in Settings or the Control Center (`test-fail`, `agent-stop`, `agent-error`, `agent-cancel`, `agent-waiting`, `session-start`, `command-pass`, `command-fail`, or custom event names).
- **AMII Public Catalog + Custom Local Assets:**
  - Auto-syncs and caches AMII's visual, audio, character, and anime metadata (`amii.api.unthrottled.io` / `amii.assets.unthrottled.io`) in the plugin's private directory (`fs.plugin-dir`).
  - Import custom GIFs/WebPs/PNGs directly from the Control Center (`openidea.openFile`) or drop categorized subfolders (`frustration/`, `celebration/`, `suggestive/`, etc.) into `<pluginDir>/custom/`.

---

## Requirements

- **OpenIDEA `0.1.55`+** (Plugin API `1.18.0`, with `[[contributes.overlays]]` and `[[contributes.dialogs]]`)
- Rust toolchain with `wasm32-wasip2` target (`rustup target add wasm32-wasip2`)
- `openidea-plugin` CLI matching `v0.1.55`

---

## Build & Install

```bash
# Run unit tests
cargo test

# Compile dist/plugin.wasm and validate the package
openidea-plugin build
openidea-plugin check

# Load the plugin directly in OpenIDEA during development
openidea-plugin link .

# Or package a distributable .oiplugin archive
openidea-plugin pack
```

---

## AI Tool & CLI Hooks (`agy`, `claude`, `codex`, CLI)

AMII automatically writes zero-dependency helper scripts (`amii-hook.sh` for macOS/Linux POSIX `sh` and `amii-hook.ps1` for Windows PowerShell) and watches `hook_event.json` inside its private plugin directory (`fs.plugin-dir`, requiring zero extra permissions and zero Python/Node/`jq` dependencies). By default, **only passing whitelisted test commands (`test-pass`) trigger a celebration meme**.

Open **AMII: Open Control Center & Position Grid** (`Tools` menu or sidebar) to:
- View your exact `amii-hook.sh` / `amii-hook.ps1` path and copy ready-to-paste snippets for **Antigravity (`agy`)**, **Claude Code (`claude`)**, **OpenAI Codex CLI (`codex`)**, or generic shell commands.
- Whitelist additional built-in events (`test-fail`, `agent-stop`, `agent-error`, `agent-cancel`, `agent-waiting`, `session-start`, `command-pass`, `command-fail`) or add **custom event names** (e.g. `deploy`, `lint-pass`).
- Add custom test command prefixes (e.g. `make test`, `just test`) to `hookCommandWhitelist`.

Example generic CLI usage:
```bash
# macOS / Linux (POSIX sh)
sh "<pluginDir>/amii-hook.sh" --cmd "cargo test" --exit $?
sh "<pluginDir>/amii-hook.sh" --event deploy --outcome positive --category smug --title "Shipped!"
```
```powershell
# Windows (PowerShell 5.1+ / pwsh)
powershell -NoProfile -ExecutionPolicy Bypass -File "<pluginDir>\amii-hook.ps1" --cmd "cargo test" --exit $LASTEXITCODE
```

---

## Capabilities & Permissions

| Capability | Required | Why |
| --- | --- | --- |
| `net:amii.api.unthrottled.io` | yes | Fetches the public AMII visual, audio, character, and anime catalog metadata. |
| `net:amii.assets.unthrottled.io` | yes | Downloads meme GIF/WebP visuals and audio clips into the plugin's private cache directory (`fs.plugin-dir`). |
| `storage` | yes | Persists MIKU's mood, recent meme history, interactive setting overrides, and hook event deduplication state. |
| `events` | yes | Subscribes to IDE lifecycle, diagnostics, VCS, activity, settings, and private `hook_event.json` file-watch events. |
| `project.read` | yes | Resolves project roots for per-project diagnostic baselines and AI hook workspace matching. |
| `events.input` | optional | Detects editor activity to dismiss `focus-loss` overlays when you resume working. |
| `clipboard` | optional | Lets the Control Center "Copy Snippet" button copy AI tool hook snippets. |

---

## Credits & Attribution

This is an unofficial community port for OpenIDEA. See [NOTICE.md](NOTICE.md) for full third-party attribution.

- **Original Project:** [ani-memes/AMII](https://github.com/ani-memes/AMII) (Apache-2.0) by **[Unthrottled](https://github.com/Unthrottled)** and the `ani-memes` team — original concept, MIKU personality state machine design, meme categories, and asset ecosystem (`amii.api.unthrottled.io` / `amii.assets.unthrottled.io`).
- **VS Code Port:** [xirf/amii-vscode](https://github.com/xirf/amii-vscode) (MIT License) — TypeScript MIKU emotion core, UI layout, and cat-ear mascot icon design.
- **OpenIDEA Port:** [xirf/openIDEA-AMII](https://github.com/xirf/openIDEA-AMII) (MIT License).
