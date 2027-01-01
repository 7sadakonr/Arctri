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

## Ownership (stage 3: parity with the old app)

`layout/` is the grid (splits, groups, tabs); `Store::{arrange, open_file, close_key, split}` change it; `ui/main_area.rs`
draws panes; `ui/tabs.rs::strip` draws a group's tabs; `ui/viewer/FileView` is what a file tab shows.

| Area | Owns | New strings |
|---|---|---|
| panes | `layout/**`, `ui/main_area.rs`, `ui/tabs.rs`, `ui/titlebar.rs`, new `ui/statusbar.rs`, `ui/root.rs`, `ui/actions.rs`, `platform/commands.rs`, `platform/menu.rs` | `assets/i18n/{en,th}.panes.json` |
| viewers | `ui/viewer/**`, `ui/side_panel/**`, `icons.rs` | `…viewer.json` |
| parity | `terminal/**`, `ui/blocks*`, `ui/editor*`, `ui/rail*`, `ui/welcome.rs`, `ui/palette.rs` (entries of its own), new `ui/agent*`, `ui/transcript*`, `ui/worktree*`, `ui/notify*`, `platform/{mod,recent,sound}.rs` | `…parity.json` |

Edit another area's files only if you cannot avoid it, keep it small, and say so in your report. Shared files
(`store.rs`, `components.rs`, `theme.rs`, `main.rs`, `i18n.rs`, `Cargo.toml`) take small additive changes: add your own
methods in a block of your own at the end, or in your own module with `impl Store`.

## Stability (part of done, not an afterthought)

- No file, process or PDF work on the UI thread; use `Backend` or `cx.background_executor()`.
- Bound memory: file size, cached PDF pages, images, lists. Closing a tab frees its memory and ends its `fs:watch`.
- Unsaved edits are never lost or written over a file that changed outside. A broken saved layout must not stop the app
  from starting, nor be overwritten.
- No `unwrap`/`expect`/indexing on data from outside. A bad file shows a message.

## Rules

- The UI thread never does I/O: go through `Backend`. Hidden tabs are not drawn. Long lists use `uniform_list` or `list`.
- Every visible string is translated, in Thai and English. Reuse the keys in `en.json` before adding one.
- Both themes. Window from 640x400 up. Sizes through `sz()` so the interface size setting works.
- Pure logic ported from TypeScript brings its tests along.
- Before you report: `cargo fmt -p arctri-app`, `cargo clippy -p arctri-app --all-targets -- -D warnings`,
  `cargo test -p arctri-app`, and look at your screens in a screenshot (below). Debug builds only, `CARGO_INCREMENTAL=0` (disk is short). Commit on your branch with a
  descriptive message and no attribution lines. Do not push.

## Running it

`cargo` is in `~/.cargo/bin`. Never run the app with the real `HOME`: it would read and change the person's own data.

```sh
cargo build -p arctri-app --features screenshot
env -i HOME=<temp home> ARCTRI_USER_DATA=<temp dir> SHELL=/bin/zsh PATH=/usr/bin:/bin:/usr/sbin:/sbin LANG=en_US.UTF-8 \
  ARCTRI_SHOT=<out.png> ARCTRI_SHOT_MS=3000 ARCTRI_SHOT_DO="terminal settings" target/debug/arctri-gpui
```

The app stays open after saving the image: stop it yourself (only the process you started). `ARCTRI_SHOT_DO` takes
`terminal`, `settings`, `palette`, `split-right`, `split-down`, `open:<file>` and keystrokes such as `cmd-b`. Theme and language come from
`<temp dir>/preferences.json`.
