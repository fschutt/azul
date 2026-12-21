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

Setting `AZ_DEBUG=<port>` starts an in-process HTTP debug server bound to `127.0.0.1:<port>`, serving a browser inspector at `/` and accepting JSON commands at `POST /`. `AZ_DEBUG` and `AZ_E2E` need a library [built from source](hello-world/rust.md#building-from-source) with `--features build-dll`; the downloadable library is built without the debug server. The same interface powers automated testing in [End-to-End Testing](debugging/e2e-testing.md) and instrumentation in [Memory and Profiling](debugging/profiling.md).

```bash
AZ_DEBUG=8765 ./my_app &
curl -s http://localhost:8765/health
curl -s -X POST http://localhost:8765/ -d '{"op":"get_dom_tree"}'
```

## Environment flags

Environment variables are read at process startup:

- `AZ_LOG=<level>`: built-in stderr logger (errors only by default, `debug` once `AZ_DEBUG`, `AZ_E2E` or `AZ_RECORD` is set). Values: `off`/`0`/`false`, `error`, `warn`, `info`, `debug`, `trace`. Honors `NO_COLOR`; yields to any logger already registered by the host process.
- `AZ_DEBUG=<port>`: starts the HTTP debug server on `127.0.0.1:<port>` (exits on bind failure).
- `AZ_BACKEND=<mode>`: selects `cpu` (default), `gpu`, `auto`, or `headless`.
- `AZUL_HEADLESS=1`: alias for `AZ_BACKEND=headless`.
- `AZ_RECORD=<path>`: appends all log entries to `<path>`.
- `AZ_E2E=<path>`: runs JSON test suites and exits `0` or `1` (add `AZ_BACKEND=headless` to run them without a window). See [End-to-End Testing](debugging/e2e-testing.md).
- `AZ_PROFILE=<tokens>`: comma-separated profiling flags. See [Memory and Profiling](debugging/profiling.md).
- `AZ_PROFILE_OUT=<path>`: JSONL destination paired with `AZ_PROFILE=heap,jsonl`.
- `RUST_LOG=<filter>`: standard `log` filter string.

Combine `AZUL_HEADLESS=1 AZ_DEBUG=8765` to drive a windowless app over HTTP in CI.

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
- **Queries.** `get_state`, `get_dom_tree`, `get_node_hierarchy`, `get_layout_tree`, `get_display_list`, `get_html_string`, `hit_test`, `get_logs`.
- **DOM mutation.** `insert_node`, `delete_node`, `set_node_text`, `set_node_classes`, `set_node_css_override`.
- **Scrolling.** `get_scroll_states`, `get_scrollable_nodes`, `scroll_node_by`, `scroll_node_to`, `scroll_into_view`.
- **Frame control.** `wait_frame`, `wait`, `relayout`, `redraw`.
- **Screenshots.** `take_screenshot` (CPU compositor), `take_native_screenshot` (current framebuffer).
- **Component and library introspection.** `get_component_registry`, `get_libraries`, `get_library_components`, `resolve_function_pointers`.
- **E2E.** `run_e2e_tests`.

`click` accepts whichever of `selector`, `node_id`, `text`, or `(x, y)` you pass. It resolves to a node, fires the click, and triggers a refresh if your callback returns one. This is the building block every E2E `click` step uses.

`wait_frame` is a barrier: the next step runs only after the window has prepared a frame that follows the request (the frame clock is the per-window `ContentJournal::frame_seq`, bumped once per frame on every backend). After any command that mutates state (`click`, `resize`, `set_node_text`, `text_input`, …) call `wait_frame` before reading state back, otherwise queries can race the relayout pass or the virtual-view re-renders queued for the next paint. A scenario step cannot hang on it: after ~2 s without a frame the barrier logs a warning and opens.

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

The inspector is a single HTML/JS bundle compiled into the binary and served brotli-compressed. Disabling it means stripping the `AZ_DEBUG` codepath in the build, as the downloadable library does. In a build that has it, the server starts only when `AZ_DEBUG` or `AppConfig.remote_control` names a port.

## Logging and crash handling

`App::create` installs a default stderr logger that prints errors unless a host logger is already set. `AZ_LOG=debug` adds backend initialization, display selection, window creation, layout passes, and font loading. Use `AZ_LOG=trace` for verbose output, `AZ_LOG=off` to disable, `RUST_LOG` to filter targets, `AZ_RECORD=<path>` to log to disk, and `{"op":"get_logs"}` to inspect the debug server's ring buffer.

Errors returned from `App::run` write to stderr across all platforms. `App::create` also registers a panic hook that logs the demangled backtrace and displays an error dialog when possible.

## When the timer is not running

`AZ_DEBUG` requires that the application reaches the event loop. If `App::run` is never called — for example, in a Rust unit test that builds a `Dom` and asserts its shape — the debug timer is never registered, and a `POST /` request hangs until `timeout_secs` elapses (default 30 s). For pure layout assertions, prefer the headless renderer covered in [End-to-End Testing](debugging/e2e-testing.md) or the reftest harness rather than `AZ_DEBUG`.
