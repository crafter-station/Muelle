# Contributing to Muelle

Thanks for helping. This guide covers how the code is laid out, how to build and test it, and how to debug the dock when something goes wrong. To get a development copy running, follow [Try it on Windows](README.md#try-it-on-windows) in the README first.

## Before you open a pull request

Run what CI runs, from the repository root:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

If you changed Settings:

```powershell
cd apps\settings
pnpm test
pnpm build
```

Then:

- **Changelog:** add an entry to `CHANGELOG.md` under `[Unreleased]`, in both English and Spanish. The release workflow copies that section into the GitHub release.
- **Scope:** keep each pull request to one change. A fix plus an unrelated refactor is easier to review as two.

## Architecture

Muelle is a Cargo workspace with two apps and four libraries.

| Path | What it is |
|---|---|
| `apps/dock` | `muelle.exe`: the dock, the menu bar and their popups. Native Win32 with Windows.UI.Composition; Direct2D and DirectWrite draw icons and text onto composition surfaces. |
| `apps/settings` | `muelle-settings.exe`: Tauri 2 with a React and TypeScript front end (`src/`) and a Rust backend (`src-tauri/`). It edits the config file and tells the dock to reload. |
| `crates/muelle-core` | Platform-independent logic, tested without Windows: dock layout, magnification, springs. |
| `crates/muelle-shell` | Windows shell integration: window tracking, launching, icons, badges, taskbar control, logging. |
| `crates/muelle-config` | The settings model, stored in `%APPDATA%\Muelle\config.json`, shared by both apps. |
| `crates/muelle-weather` | Weather parsing and requests. It starts no threads of its own. |
| `spikes` | Throwaway experiments against Windows APIs. They aren't shipped. |
| `muelle` | The website (Astro). |

### Inside the dock

**Coordinator.** `apps/dock/src/app.rs` owns the dock's state, `App`. It lives in a thread-local `RefCell` on the UI thread. Window procedures reach it through `with_app` and `with_app_then`:

- **Reentrancy:** if the state is already borrowed (a reentrant message), the message is dropped and logged.
- **Modal work:** anything that runs a modal loop, such as a menu, a shell call or a dialog, is returned as an `Outside` value. It runs after the borrow is released (`app/menus.rs`).

**Files under `app/`**, by concern:

| File | Concern |
|---|---|
| `events.rs` | The window procedure and Win32 callbacks |
| `input.rs`, `drag.rs` | Pointer, clicks, reordering and file drops |
| `activation.rs` | Window tracking, minimize and restore, Alt+Tab following |
| `rendering.rs` | Building the scene and per-frame rendering |
| `visibility.rs` | Auto-hide, smart hiding, full screen and screen edges |
| `lifecycle.rs` | Startup, shutdown, taskbar takeover and the message loop |

**Drawing.**
- `scene.rs` builds the dock's visual tree once per configuration. Only positions change per frame.
- `appearance.rs` resolves the theme. Everything that draws reads it when it builds.

**Menu bar.** `menubar.rs`, with `menubar/` for the parts split out so far (`layout.rs`, `keyboard.rs`), is the menu bar across the top of the screen. It has its own windows and window procedure.

**Slow or risky work runs off the UI thread or in another process:**
- **Shell work** (`shell_work.rs`): file operations and shell verbs run in a disposable child `muelle.exe`.
- **Accessories and AI usage** (`accessories.rs`, `usage.rs`): these readers also run in child processes.
- **Background threads:** icons (`assets.rs`), media sessions (`media.rs`) and the tray (`tray.rs`) load on their own threads. Only plain data crosses back to the UI thread.

**Watchdog.** `guard.rs` is a second, minimal `muelle.exe --guard <pid>`. It restores the Windows taskbar when the dock exits for any reason. Release builds use `panic = "abort"` and rely on it.

### Conventions

- **No `unwrap` or `expect`:** outside tests they are lint warnings, and CI fails on warnings.
- **Safety comments:** put a `// SAFETY:` comment on each `unsafe` block, saying why the call is sound.
- **Text:** user-facing text lives in `apps/dock/src/strings/<language>.rs`. Add a new field to every language file; the compiler lists any you miss.
- **Language of comments and logs:** code comments are in English. Log messages are in Spanish today. Either is fine in new code; match the file you're in.

## Debugging

### Logs and settings

| What | Where |
|---|---|
| Log | `%LOCALAPPDATA%\Muelle\muelle.log` |
| Settings | `%APPDATA%\Muelle\config.json` |

To follow the log while you reproduce a problem:

```powershell
Get-Content "$env:LOCALAPPDATA\Muelle\muelle.log" -Wait -Tail 50
```

The log records startup steps, errors the dock recovered from, and messages it had to drop.

### If the taskbar doesn't come back

The watchdog restores it when the dock exits. If you killed both processes, restore it yourself:

```powershell
cargo run -p muelle -- --restore
```

Or, with an installed copy, run `muelle.exe --restore`.

### Rebuilding while the dock runs

A running `muelle.exe` locks its own file, so a build of the same profile fails to replace it. Stop the dock first with `--restore`, build, then start it again.

### Tests that need a desktop

More than 100 tests are marked `#[ignore]`, because they create real windows, read the tray or use the compositor. Run them on a Windows desktop you can leave alone for a minute:

```powershell
cargo test --workspace --locked -- --ignored --test-threads=1
```

They may briefly show windows. A few depend on what's installed or running on your machine, such as tray icons and media sessions, so a failure there isn't always a regression. If one fails, compare with `main`.

## Reporting bugs

Use the bug report form when you open an issue. Include:
- your Windows version
- your Muelle version
- the steps to reproduce
- the end of `muelle.log`

Check the log for anything you'd rather not share first. It contains app names and paths.
