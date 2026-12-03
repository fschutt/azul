---
slug: debugging
title: Debugging
language: en
canonical_slug: debugging
audience: external
maturity: wip
guide_order: 200
topic_only: false
short_desc: Debug overlays, the inspector, and structured logging
prerequisites: [hello-world]
tracked_files:
  - core/src/debug.rs
  - dll/src/desktop/logging.rs
  - dll/src/desktop/shell2/common/debug_server.rs
  - dll/src/desktop/shell2/common/x11_host.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T00:00:00Z
default-search-keys:
  - App
  - CallbackInfo
  - take_screenshot
  - take_native_screenshot
  - Dom
---

# Debugging

## Introduction

*WIP.* The flag set, the HTTP debug server, and the in-browser debugger all work today; names of endpoints and env vars may shift.

Azul ships an HTTP debug server that runs inside your application process. Set `AZ_DEBUG=<port>` and a thread binds `127.0.0.1:<port>`, serves an inspector UI at `/`, and accepts JSON commands at `POST /` that drive the application as if a user were clicking it. The same channel powers programmatic E2E tests (covered in [End-to-End Testing](debugging/e2e-testing.md)) and memory probes (covered in [Memory and Profiling](debugging/profiling.md)).

```bash
AZ_DEBUG=8765 ./my_app &
curl -s http://localhost:8765/health
curl -s -X POST http://localhost:8765/ -d '{"op":"get_dom_tree"}'
```

## Environment flags

Every flag is read once at process start. Unset means off — **except `AZ_LOG`, whose default is errors only** (see below). All are independent and can be combined.

- `AZ_LOG=<level>`. Controls Azul's built-in stderr logger, **errors only by default**. Azul installs a logger automatically at `App::create` so the platform layer (windowing, event loop, layout, device backends) never fails silently — if your app exits unexpectedly, the reason is on stderr. Levels: `off`/`0`/`false` silences it entirely; `error` (the default when none of `AZ_LOG`, `AZ_LOG_FILE`, `AZ_LOG_STDERR`, `AZ_DEBUG`, `AZ_E2E` or `AZ_RECORD` is set), `warn`, `info`, `debug` (what a set-but-empty `AZ_LOG`, `AZ_LOG=1`, or any of the other variables above asks for), `trace` (everything, including per-frame). Before 2026-11-20 the default was `debug`, which printed every display-list item of every frame (3.4 million lines in two minutes of a map editor). It honors `NO_COLOR` and only colorizes a TTY. If your host already installs a logger (Python's `pyo3-log`, Android's `android_logger`, your own `env_logger`), Azul's logger steps aside and does not override it.
- `AZ_DEBUG=<port>`. Binds the HTTP debug server on `127.0.0.1:<port>`. A bind failure exits the process. A port the app sets itself (`AppConfig::remote_control.debug_port`) takes precedence over the variable.
- `AZ_BACKEND=<mode>`. One of `auto`, `gpu`, `cpu`, or `headless`. Resolves the rendering backend. `headless` skips the OS window and is required by the E2E runner. Default `auto`. On a phone the variable comes from the system property `debug.az.env` and nothing asked is the CPU renderer; `gpu` and `auto` choose OpenGL ES where the platform has a GPU path, see [Rendering: CPU or GPU (OpenGL ES)](deploying/mobile.md#rendering-cpu-or-gpu-opengl-es).
- `AZ_WINDOW=<x11|wayland|auto>`. The windowing system, a separate axis from the renderer: on Linux it overrides the `WAYLAND_DISPLAY`/`DISPLAY` detection (`AZ_BACKEND=x11|wayland` is the older spelling). On macOS, `x11` opens X11 windows through XQuartz (the `x11-macos` feature, part of `build-dll`), see [Reproducing X11 bugs on macOS](#reproducing-x11-bugs-on-macos-xquartz).
- `AZ_RECORD=<path>`. Appends every internal log message to `<path>` as plain text.
- `AZ_E2E=<path>`. Reads JSON tests from `<path>`, runs them, exits `0` (all pass) or `1` (any fail). See [End-to-End Testing](debugging/e2e-testing.md).
- `AZ_PROFILE=<tokens>`. Comma-separated profiler tokens for per-frame instrumentation. See [Memory and Profiling](debugging/profiling.md).
- `AZ_PROFILE_OUT=<path>`. JSONL output destination paired with `AZ_PROFILE=heap,jsonl`.
- `AZ_MODE=<light|dark|system>`. Pins light or dark mode over the app's choice, the window's and the desktop's, so a screenshot run renders the same on every machine. `system` pins nothing. See [Choosing the theme and the mode from the environment](styling/themes.md#choosing-the-theme-and-the-mode-from-the-environment).
- `AZ_THEME=<theme>`. The app theme (`flat`, `flora`, a spin-off such as `xyz:pink`), outranking the app's own `AppConfig::with_theme` / `CallbackInfo::set_theme`. `AZ_THEME=light|dark` is the deprecated spelling of `AZ_MODE` and still pins the mode for one release, with a warning at startup.
- `RUST_LOG=<filter>`. Standard `log` crate filter (env_logger syntax).

`AZ_DEBUG` and `AZ_BACKEND=headless` compose: a CI run with `AZ_BACKEND=headless AZ_DEBUG=8765 ./my_app` boots a windowless process you can drive over HTTP. This is the supported configuration for screenshot diffing in CI.

## The HTTP debug server

When `AZ_DEBUG=<port>` is set, the server binds the port and registers a per-window timer that drains the request channel during the normal event loop. Commands therefore execute on the same thread that runs the layout, callback, and render passes. No shared-state races, no need to think about thread safety in your callback.

- `GET /`. Serves the inspector UI.
- `GET /health`. Status JSON: port, pending log count, recent log lines.
- `GET /material-icons.ttf`. Embedded Material Icons font used by the inspector.
- `POST /`. One JSON command. Blocks until the timer responds.
- `POST /debug/compile?lang=<rust|cpp|python>`. Compiles a CSS source body to a standalone project ZIP.

A request body is one debug event plus optional `window_id`, `wait_for_render`, and `timeout_secs`:

```json
{
  "op": "click",
  "selector": ".increment-btn",
  "wait_for_render": true,
  "timeout_secs": 30
}
```

The response is wrapped in a `{ "status": "ok" | "error", "request_id": <u64>, "data": {...}, "window_state": {...} }` envelope. The server pretty-prints `application/json` with `Connection: close`, so `curl` and `jq` work without ceremony:

```bash
curl -s -X POST http://localhost:8765/ \
     -H 'Content-Type: application/json' \
     -d '{"op":"click","selector":"button"}' | jq
```

## The command vocabulary

Each command's `op` field selects one debug event variant. Categories overlap with the in-browser inspector's panels.

- **Mouse.** `mouse_move`, `mouse_down`, `mouse_up`, `click`, `double_click`, `scroll` (programmatic `scroll_to` on the node under the point), `wheel` (a hardware wheel notch through the shells' hit-test + scroll-physics path).
- **Keyboard.** `key_down`, `key_up`, `text_input`.
- **Window.** `resize`, `move`, `focus`, `blur`, `close`, `dpi_changed`.
- **Mode and theme.** `get_mode`, `set_mode` (`light`, `dark` or `system`), `get_theme`, `set_theme`. See [Light / dark mode and the app theme](#light--dark-mode-and-the-app-theme).
- **The display a window sits on.** `get_display_features` answers the cutouts, the system bars, the rounded corners, the fingerprint sensor, the safe-area insets the window has and the on-screen keyboard (`keyboard`: `{"top", "height"}`, `null` while none is up); `set_display_preset` (`pixel8`, `iphone_island`, `iphone_notch`, `iphone_home_button`, `corner_hole`, `double_hole`, or `off` for what the platform reports) makes any window behave as if it sat on that phone (`WindowFlags::display_preset`), so one scenario file runs on a desktop and on a phone. See the guide's section on cutouts and system bars (Deploying to a phone).
- **The on-screen keyboard.** `set_keyboard_inset` puts one up on a window that has none, `{"height": 336}` px tall from the window's bottom edge (`{"height": 0}` takes it away): the window stores it as its keyboard inset (`get_safe_area_insets().keyboard`) as a phone's shell does, the layout is built again, and the focused node is scrolled above it (follow the op with a `wait_frame`). `assert_above_keyboard` (`selector?`, `tolerance?`: the focused node when there is no selector) holds when the node is drawn above the keyboard's top edge, and fails while no keyboard is up, so it never holds for any layout; on a phone it checks the real keyboard (tap a field, then assert).
- **Popups, dialogs and menus.** `list_popups` answers every popup, dialog, drop-down list, menu and popover that is open in the window - `{"popup_count": 1, "popups": [{"shown": "overlay", "anchor": "dialog", "is_menu": false, "rect": {...}, "covers_window": true, "top": true, ...}]}`, oldest first. A desktop shows each as a window of its own (`"shown": "window"`, listed by `list_windows`); a phone has one surface and shows each INSIDE the window, over the page (`"shown": "overlay"`): its content is part of the window's own document, so the ordinary ops (`click` with a selector or a text, `assert_text`, `take_screenshot`) reach it, and one scenario file runs on both. A menu's rows are `.__azul-menu-item`. `back` presses the system's BACK as the shells handle it (the app's Escape handlers hear it first, then the top popup closes, then the top pushed view - a second window of the app on a phone - closes through its close protocol); unlike the real key it never leaves the app. A callback can tell it from a keyboard's Escape with `CallbackInfo::is_system_back`.
- **The system's settings and language.** `get_system_accessibility` / `set_system_accessibility` answer and say what the user's accessibility and display settings are for this window (the text size, bold text, contrast, reduced motion and transparency, differentiate without colour, ...: `{"op":"set_system_accessibility","text_scale":1.5}`, `"reset":true` puts back what the platform reports) and `get_system_language` / `set_system_language` the language the system reports (`{"op":"set_system_language","locale":"de-DE"}`, without a `locale` the platform's again). The window follows a said setting or language as it follows the person changing it, live and without a restart; the same file of a scenario runs on a desktop, an emulator and a phone. See [The user's display settings](system/accessibility.md#the-users-display-settings).
- **The accessibility tree.** `get_accessibility_tree` answers every node the platform adapter publishes (role, effective name, description, value, states, bounds, children). `get_node_accessibility` answers ONE node's entry by `selector`, `node_id` or visible `text` - `{"op":"get_node_accessibility","selector":"#save"}`, then `{"op":"assert_response","path":"name","equals":"Save"}`: the name a screen reader reads, taken from a text child where the node declares none. A node the tree does not publish on its own (a text node) answers with the control it is part of (`"ancestor": true`, `"node_id"` the control's), and `{"found": false}` when nothing up to the root is published.
- **The tab content.** `toggle_tab_content` folds the window's tab content away or shows it (`{"hidden": true}` sets it; what the tab strip's chevron flips: `WindowFlags::tab_content_hidden`) and `get_tab_content` answers `{"hidden": false}`.
- **Queries.** `get_state`, `get_dom_tree`, `get_node_hierarchy`, `get_layout_tree`, `get_display_list`, `get_html_string`, `hit_test`, `get_logs`.
- **DOM mutation.** `insert_node`, `delete_node`, `set_node_text`, `set_node_classes`, `set_node_css_override`, `set_node_image`.
- **Scrolling.** `get_scroll_states`, `get_scrollable_nodes`, `scroll_node_by`, `scroll_node_to`, `scroll_into_view`.
- **Frame control.** `wait_frame`, `wait`, `relayout`, `redraw`.
- **Screenshots.** `take_screenshot` (CPU compositor; `{"op":"take_screenshot","name":"settings-stacked"}` names the picture: the name is part of its file name in the shot folder, `shot-001-settings-stacked.png`, and comes back in the answer, so a caption pairs with its picture by name and not by the order of the captures; a safe file stem of 1 to 64 letters, digits, `.`, `_` and `-`, anything else is refused with the reason), `take_native_screenshot` (current framebuffer).
- **Component and library introspection.** `get_component_registry`, `get_libraries`, `get_library_components`, `get_function_pointers`.
- **E2E.** `run_e2e_tests`.

`click` accepts whichever of `selector`, `node_id`, `text`, or `(x, y)` you pass. It resolves to a node, fires the click, and triggers a refresh if your callback returns one. This is the building block every E2E `click` step uses.

A `text` target (`click`, `double_click`, `scroll_into_view`, `get_node_layout`, `get_node_css_properties`, `scroll_node_by`, `scroll_node_to`, `get_scrollbar_info`, `key_down`, `accessibility_action`) names the node that SHOWS that text, typed text included. The order of the resolution: the first node whose text equals the target (surrounding whitespace aside), and only when there is none, the first node whose text contains it. So `{"op":"click","text":"VIEW"}` presses the tab "VIEW" even when a tab "REVIEW" comes first, and `{"op":"click","text":"EVIEW"}` still finds "REVIEW". The envelope key `text_exact`, a sibling of `op` like `dom_id`, drops the second step: `{"op":"click","text":"VIEW","text_exact":true}` is the tab "VIEW" or nothing (the step fails with "No node found"), never the tab "REVIEW".

A node with no text, an icon-only pill or a ribbon button, is named the way a person who cannot see it is told: by its ACCESSIBLE NAME, the name the accessibility tree publishes for it (`get_accessibility_tree`, `get_node_accessibility`). The envelope keys `accessible_name` and `index`, siblings of `op` like `dom_id`, make that the target of any op that names a node: `{"op":"click","accessible_name":"New page"}` presses the first node of that name in document order, `{"op":"click","accessible_name":"New page","index":1}` the second; the name is matched whole, a part of it names nothing, and a name nobody has is a miss (the step fails with "No node found"), never a node of a similar name. It ranks after `node_id` and `selector` and before `text`. `assert_exists` and `assert_not_exists` take it too: `{"op":"assert_exists","accessible_name":"Page info"}`, and with an `index` the assertion holds when that many nodes carry the name. The name outlives a restyling: the class of an icon pill changes, what a screen reader announces does not.

The DOM-mutation ops and `mouse_move` name their target by a CSS `selector` or by a numeric `node_id`: exactly one of the two (`insert_node` names its parent by `parent_selector` or `parent_id`; `mouse_move` moves to `x` + `y` or to the centre of the box of the `selector`). Prefer the selector. A `node_id` counts every node of the document, so `<html>` is 0, `<body>` is 1, and each newline or indent between two tags is a whitespace text node with an id of its own: the number you count is rarely the box you mean. A selector must match exactly one node; one that matches nothing or several is refused by name (the answer lists the nodes it matched), where `click` takes the first match. `set_node_text` with a `selector` writes the one text node inside the element the selector names, and refuses an element that has none or several (a `node_id` names the text node itself).

```bash
curl -s -X POST http://localhost:8765/ -d '{"op":"set_node_css_override","selector":"#box","property":"width","value":"120px"}'
curl -s -X POST http://localhost:8765/ -d '{"op":"mouse_move","selector":"#box"}'
```

`wait_frame` is a barrier: the next step runs only after the window has prepared a frame that follows the request (the frame clock is the per-window `ContentJournal::frame_seq`, bumped once per frame on every backend). After any command that mutates state (`click`, `resize`, `set_node_text`, `text_input`, …) call `wait_frame` before reading state back, otherwise queries can race the relayout pass or the virtual-view re-renders queued for the next paint. A scenario step cannot hang on it: after ~2 s without a frame the barrier logs a warning and opens.

### Light / dark mode and the app theme

The app's light / dark MODE and its THEME are the settings an app's own toggles switch with `CallbackInfo::set_mode` and `CallbackInfo::set_theme`, and these ops take the same path: `set_mode` restyles every window, `set_theme` rebuilds every window's DOM in the new theme. `get_mode` answers the app's choice (`system` follows the desktop, `light` / `dark` are pinned) and what the window shows (`resolved`):

```bash
curl -s -X POST http://localhost:8765/ -d '{"op":"get_mode"}' | jq '.data.value'
# { "mode": "system", "resolved": "dark" }
curl -s -X POST http://localhost:8765/ -d '{"op":"set_mode","mode":"light"}'
curl -s -X POST http://localhost:8765/ -d '{"op":"set_mode","mode":"system"}'
curl -s -X POST http://localhost:8765/ -d '{"op":"get_theme"}' | jq -r '.data.value.theme'
# flat
curl -s -X POST http://localhost:8765/ -d '{"op":"set_theme","theme":"flora"}'
```

A switch lands on the window's next frame: `wait_frame` before reading `get_mode` back. `set_mode` refuses any name but the three; `set_theme` refuses an empty one. The in-browser inspector (and AzBuilder's page) uses the same ops: its Auto / Light / Dark toggle IS the app's mode - it reads `get_mode` on load and on a poll, so it follows when the app switches itself, and the toggle calls `set_mode` (Auto = `system`).

## A simple driver script

Drive a running app from bash. The Hello World sample's [`tests/e2e/hello-world.sh`](https://github.com/fschutt/azul/blob/master/tests/e2e/hello-world.sh) is built on the same five primitives:

```bash
#!/usr/bin/env bash
set -e
PORT=8765
APP=./target/release/hello-world
AZ_DEBUG=$PORT "$APP" &
APP_PID=$!
trap 'kill $APP_PID 2>/dev/null || true' EXIT

post() { curl -s -X POST "http://127.0.0.1:$PORT/" -d "$1"; }

# 1. Wait for the server to come up
until post '{"op":"get_state"}' >/dev/null 2>&1; do sleep 0.1; done

# 2. Wait for the first frame
post '{"op":"wait_frame"}' >/dev/null

# 3. Click a button by CSS selector
post '{"op":"click","selector":"button"}' | jq -r '.status'

# 4. Read the rendered HTML back
post '{"op":"get_html_string"}' | jq -r '.data.value.html'

# 5. Capture a PNG (base64 data URI)
post '{"op":"take_native_screenshot"}' \
  | jq -r '.data.value' \
  | sed 's|^data:image/png;base64,||' \
  | base64 -d > out.png
```

This pattern — `AZ_DEBUG`, wait, drive, query — is the foundation for both ad-hoc debugging and the JSON-described E2E tests in [End-to-End Testing](debugging/e2e-testing.md).

## The in-browser inspector

Navigate to `http://localhost:<port>/` in any browser and the server returns the bundled inspector: DOM tree, layout box overlay, computed CSS, scroll-state monitor, log stream, and an E2E test designer. The same `POST /` endpoints power its panels, so anything you see in the browser can be reproduced from a script.

The inspector is a single HTML/JS bundle compiled into the binary and served brotli-compressed. Disabling it means stripping the `AZ_DEBUG` codepath in the build. There is no runtime toggle.

## Logging and crash handling

By default Azul installs a built-in stderr logger at `App::create` (the `AZ_LOG` flag above) that prints errors: an app that "just exits with no error" says why on stderr. For the platform-layer traces (`App::run` entry, the selected display backend and `WAYLAND_DISPLAY`/`DISPLAY` on Linux, window creation, each layout pass, font loading) set `AZ_LOG=debug`, `AZ_LOG=trace` for the full firehose, `AZ_LOG=off` to silence it, or install your own logger (which takes precedence). `RUST_LOG` further filters by target/level once a logger is installed, and `AZ_RECORD=<path>` mirrors every internal message (including the debug-server categories) to disk. The debug server also keeps its own ring buffer of recent entries; query it with `{"op":"get_logs"}` to see what fired during the last command.

If `App::run` returns an error (e.g. no display server could be opened), it is always written to stderr on every platform — on Linux the GUI message box silently no-ops without `zenity`/`kdialog`, so stderr is the guaranteed channel.

`App::create` installs a panic handler that captures and demangles the backtrace, logs the formatted panic at error level (visible in stdout, in `RUST_LOG`, in `AZ_RECORD`, and in `{"op":"get_logs"}`), and optionally opens a native `MsgBox` summarising the failure for the end user.

## When the timer is not running

`AZ_DEBUG` requires that the application reaches the event loop. If `App::run` is never called — for example, in a Rust unit test that builds a `Dom` and asserts its shape — the debug timer is never registered, and a `POST /` request hangs until `timeout_secs` elapses (default 30 s). For pure layout assertions, prefer the headless renderer covered in [End-to-End Testing](debugging/e2e-testing.md) or the reftest harness rather than `AZ_DEBUG`.

## Reproducing X11 bugs on macOS (XQuartz)

The Linux X11 backend also runs on a Mac, against XQuartz. It is the same backend and the same window loop that ship on Linux, not an emulation of them, so X11 behaviour - event handling, override-redirect menus and popups, focus and pointer grabs, keyboard mapping, the frame rules behind `WindowDecorations` - reproduces without a Linux machine. It is opt-in twice: compiled in by a cargo feature, and selected per run by an environment variable. A build with the feature and without the variable behaves exactly like a build without either.

```bash
# 1. The X server. After installing, log out and back in once so launchd
#    exports DISPLAY to new processes.
brew install --cask xquartz
open -a XQuartz

# 2. libazul - every macOS build-dll has the X11 backend (`x11-macos` is part of it;
#    a link-static app adds `--features x11-macos`).
cargo build --release -p azul-dll --features build-dll

# 3. Any app on that libazul, with X11 windows instead of AppKit ones.
cargo build --release -p AzWidgets
AZ_BACKEND=x11 ./target/release/AzWidgets
```

- `AZ_BACKEND=x11` and `AZ_WINDOW=x11` are equivalent, with `AZ_WINDOW` winning when both are set, and the windowing choice combines with a render one: `AZ_WINDOW=x11 AZ_BACKEND=gpu`. There is no auto-detection - XQuartz exports `DISPLAY` to every process in the session - so only an explicit `x11` leaves AppKit. A build without the feature says so on stderr and opens an AppKit window.
- `DISPLAY` is XQuartz's launchd socket (`/private/tmp/com.apple.launchd.…/org.xquartz:0`); `DISPLAY=:0` works too while XQuartz runs. The X libraries are loaded from `/opt/X11/lib`. To use other builds of them, put their directory in `DYLD_LIBRARY_PATH`, which dyld consults first. The same variable finds libazul itself if it is not next to the binary: `DYLD_LIBRARY_PATH=target/release`.
- Rendering is the CPU path (`XPutImage`), the desktop default. XQuartz ships no libEGL, so `AZ_BACKEND=gpu` falls back to it.
- XQuartz draws one X pixel per point. The window scale is X11's own answer, as on Linux: `Xft.dpi` if set, else an estimate from the screen's size in millimetres, which can round to 1.25 on a laptop panel. Pin it with `echo "Xft.dpi: 96" | xrdb -merge` before starting the app, or set `192` to exercise the HiDPI paths.
- Shortcuts follow Linux while X11 draws the windows: Ctrl+C, Ctrl+V, Ctrl+A, Ctrl+Z and Ctrl+arrow word jumps. XQuartz delivers the Command key as `Meta`, which X11 reads as Alt.
- Text goes through libX11's own input method, which composes dead keys from the locale's Compose file. libxkbcommon is optional (XQuartz has none; `brew install libxkbcommon` adds the compose table the backend falls back to when no input method opens). Without an input method, a character the locale cannot spell is read from its keysym.
- An XQuartz window is a real macOS window, owned by the XQuartz process rather than by the app. `scripts/cgevent_input.py` drives it unchanged when given XQuartz's PID where it expects the app's - `./scripts/cgevent_input.py windows $(pgrep -x X11.bin)` lists the windows with their ids and origins, then `moveto`, `click`, `wheel` and `key` work as usual - and `screencapture -l <window id> shot.png` captures one. XQuartz turns key CODES into X keys and ignores the Unicode string an event carries, so `type` reaches it only for the characters the script maps to a physical key (letters, digits and the punctuation in its table); anything else goes through `key`. Turn on *Click-through Inactive Windows* in XQuartz's window settings, or the first click into an inactive window only activates it; *Option keys send Alt_L and Alt_R* in its input settings makes Option an Alt key.

What does not behave like Linux:

- The clipboard goes through `NSPasteboard`, which XQuartz mirrors to the X `CLIPBOARD` selection. `PRIMARY` (select, then middle-click) works inside the app and is not visible to other X clients.
- No Wayland, and none of the Linux desktop's D-Bus services (GNOME global menu, the portal's colour scheme, screensaver inhibition, the tray) or AT-SPI accessibility. `App::set_tray` and `App::set_app_icon` are skipped with a warning.
- The system style is the Mac's, detected at startup; a later light/dark switch is not followed.
- The window manager is quartz-wm, whose EWMH support is partial: interactive move/resize hand-off, `_NET_WM_STATE` changes and window-type hints may be ignored where a Linux window manager would honour them.
