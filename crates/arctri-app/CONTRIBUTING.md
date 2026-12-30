# The GPUI port: working rules for the team

Goal and decisions: the app is rebuilt natively in `crates/arctri-app` (GPUI) around `arctri-core`, following the Figma
design "Monochrome Rounded". The Tauri shell and the React page stay as the reference until the port is complete, then
they are removed. Behaviour is the Electron/React app's (`src/renderer`); looks are Figma's.

## The skeleton

- `store.rs`: the one state. Views observe it; `CoreEvent` carries every core event for views that follow their own
  channel. `Backend::call` / `send` reach `Core::invoke` (channels: `src/shared/ipc/contract.ts`, `src/preload`).
- `ui/theme.rs` (tokens, `sz()` for every UI length), `ui/components.rs` (panel, button, icon, switch, chip),
  `ui/actions.rs` (commands and keys), `ui/root.rs` (window layout and overlays), `i18n.rs`.
- Icons are lucide, by file name: `icon("git-branch", 14.0, color)`.

## Ownership (stage 2: the look)

| Area | Owns | New strings |
|---|---|---|
| terminal | `terminal/**`, `ui/tabs.rs`, `ui/main_area.rs`, new `ui/blocks*`, `ui/editor*` | `assets/i18n/{en,th}.terminal.json` |
| panels | `ui/rail.rs`, `ui/side_panel*` (a folder is fine), new `ui/files*`, `ui/git*` | `…panels.json` |
| system | `ui/titlebar.rs`, `ui/welcome.rs`, `ui/palette.rs`, `ui/settings*`, new `platform/**` | `…system.json` |

Edit another area's files only if you cannot avoid it, and say so in your report. Shared files (`store.rs`, `root.rs`,
`theme.rs`, `components.rs`, `actions.rs`, `main.rs`, `Cargo.toml`) take small additive changes; list them in your report.

## Rules

- The UI thread never does I/O: go through `Backend`. Hidden tabs are not drawn. Long lists use `uniform_list` or `list`.
- Every visible string is translated, in Thai and English. Reuse the keys in `en.json` before adding one.
- Both themes. Window from 640x400 up. Sizes through `sz()` so the interface size setting works.
- Pure logic ported from TypeScript brings its tests along.
- Before you report: `cargo fmt -p arctri-app`, `cargo clippy -p arctri-app --all-targets -- -D warnings`,
  `cargo test -p arctri-app`, and look at your screens in a screenshot (below). Commit on your branch with a
  descriptive message and no attribution lines. Do not push.

## Running it

`cargo` is in `~/.cargo/bin`. Never run the app with the real `HOME`: it would read and change the person's own data.

```sh
cargo build -p arctri-app --features screenshot
env -i HOME=<temp home> ARCTRI_USER_DATA=<temp dir> SHELL=/bin/zsh PATH=/usr/bin:/bin:/usr/sbin:/sbin LANG=en_US.UTF-8 \
  ARCTRI_SHOT=<out.png> ARCTRI_SHOT_MS=3000 ARCTRI_SHOT_DO="terminal settings" target/debug/arctri-gpui
```

The app stays open after saving the image: stop it yourself (only the process you started). `ARCTRI_SHOT_DO` takes
`terminal`, `settings`, `palette` and keystrokes such as `cmd-b`. Theme and language come from
`<temp dir>/preferences.json`.
