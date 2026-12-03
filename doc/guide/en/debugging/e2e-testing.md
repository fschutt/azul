---
slug: debugging/e2e-testing
title: End-to-End Testing
language: en
canonical_slug: debugging/e2e-testing
audience: external
maturity: wip
guide_order: 202
topic_only: false
short_desc: Driving an Azul app from a script for tests
prerequisites: [debugging]
tracked_files:
  - core/src/debug.rs
  - dll/src/desktop/logging.rs
  - dll/src/desktop/shell2/common/debug_server.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T00:00:00Z
---

# End-to-End Testing

## Introduction

*WIP.* Assertion vocabulary, JSON keys, and the in-browser test designer all work today; field names may shift as the assertion engine grows.

A test is a JSON object with a name, optional setup, and an ordered list of steps. A step is one debug command (`click`, `text_input`, `resize`, …) or one assertion (`assert_text`, `assert_layout`, …). The runner drives a real `App` instance and evaluates each assertion against the live DOM. Two ways to run:

- `AZ_E2E=<file> ./my_app` boots your application headlessly and runs the JSON file as a single batch. Prints cargo-test-style output, exits `0` if every test passes, `1` otherwise.
- `POST /e2e/run` from a script or the in-browser inspector queues the same payload against a running app.

## A first test

```json
{
  "name": "Button click increments counter",
  "setup": {
    "window_width": 800,
    "window_height": 600,
    "dpi": 96
  },
  "steps": [
    { "op": "wait_frame" },
    { "op": "click", "selector": "button" },
    { "op": "wait_frame" },
    { "op": "assert_text", "selector": "p", "expected": "6" },
    { "op": "take_screenshot" }
  ]
}
```

Run it:

```bash
AZ_BACKEND=headless AZ_E2E=test.json ./my_app
```

Output mirrors `cargo test`:

```text
running 1 test
test "Button click increments counter" ... ok

test result: ok. 1 passed; 0 failed; finished in 0.21s
```

A test file is either one test object or an array of them.

## File and step shape

```json
{
  "name": "string",
  "description": "string?",
  "expect": "string?",
  "only_on": ["linux", "windows"],
  "config": {
    "continue_on_failure": false,
    "delay_between_steps_ms": 0
  },
  "setup": {
    "window_width":  800,
    "window_height": 600,
    "dpi":           96,
    "app_state":    { "any": "json" }
  },
  "steps": [
    { "op": "...", "screenshot": false, "<params>": "..." }
  ]
}
```

`expect: "fail"` marks a known failure: its FAIL is reported as XFAIL (green), and a PASS as XPASS (red: the bug is fixed, remove the marker).

`only_on` (optional) lists the hosts the test holds on: `"linux"`, `"windows"`, `"macos"`, `"ios"`, `"android"`, `"web"`. Use it when the app itself differs per platform, for example a global hotkey that is `Cmd+Shift+K` on a Mac and `Ctrl+Alt+K` elsewhere: write one variant per host, each gated to its host (`examples/azul-widgets/e2e/global_hotkey.json`). On any other host the test runs no step, not even its `setup`, and reports `SKIP` with the reason (`only on linux, windows; this host is macos`). A skip is never a pass and never a failure: it does not fail the run, whatever `expect` says, and the summary line counts it as `skipped`. Without `only_on` a test runs everywhere. An unknown name (`"macOS"`) or an empty list fails the test, so a typo cannot skip it on every host.

`config.continue_on_failure` keeps running steps after the first failure (still reports the test as failed). `config.delay_between_steps_ms` inserts a sleep, useful for visually inspecting a test that runs against a visible window. `setup.app_state` puts each test into a known state without restarting the process.

`screenshot: true` on any step captures the rendered window after the step and embeds the base64 PNG in that step's result.

## Step operations

Every `op` accepted by `POST /` (covered in [Debugging](..md)) is a valid step. Plus the assertion ops below.

- `assert_text` (params: `selector`, `expected`). First-match text content equals `expected`.
- `assert_exists` (params: `selector`). At least one node matches.
- `assert_not_exists` (params: `selector`). No node matches.
- `assert_node_count` (params: `selector`, `expected` int). Exactly `expected` nodes match.
- `assert_layout` (params: `selector`, `property`, `expected?`, `min?`, `max?`, `below?`, `above?`, `left_of?`, `right_of?`, `tolerance?`). `property` is `x`, `y`, `width`, `height`, or the far edges `right` (`x + width`) and `bottom` (`y + height`), in the window's logical px; `expected` is the value it has (within `tolerance`, default `0.5` px), `min` and `max` the least and the most it may be (`tolerance` more or less). A value is a number of px, `{"em": 2.5}` (2.5 times the font size of the node, the system's text size included: a row that must grow with its text is asserted at every text size by one number), or `{"of": "window", "property": "width", "scale": 0.5}` (half of that property of the window, or of the node's parent with `"of": "parent"`; `scale` is 1 without one): `{"op":"assert_layout","selector":"#list","property":"width","max":{"of":"window","property":"width","scale":0.5}}` holds at every window width where the list is at most half of it, `{"op":"assert_layout","selector":"#card","property":"right","max":{"of":"parent","property":"right"}}` when the card does not cross the right edge of its parent. `below`, `above`, `left_of` and `right_of` take the selector of another node and hold when the node lies wholly there (`{"op":"assert_layout","selector":"#preview","below":"#list"}`), `tolerance` more or less. Every constraint a step gives must hold, so one step can say "at most half of the window and under the list"; a step that gives none, a bound that is no number, a field it does not know or a `property` without a bound is refused, because a bound that is dropped would assert nothing while the step reports green.
- `assert_css` (params: `selector`, `property`, `expected`). Computed CSS value equals `expected`.
- `assert_app_state` (params: `path`, `expected`). Dot-path against the JSON-serialised app data.
- `assert_scroll` (params: `selector`, `x?`, `y?`, `tolerance?`). Scroll position of the first match.
- `assert_screenshot` (params: `reference`, `threshold?`, `max_diff_ratio?`, `save_actual?`). Compares the current screenshot against a reference PNG. **A missing reference PNG is a FAILURE.** Run with `AZ_E2E_RECORD=1` to record a provisional baseline — the step still fails, so an unreviewed baseline can never gate green.

### Mounting a DOM from the test file

`mount` replaces the app's `layout_callback` output with an inline document, so a test does not depend on whatever DOM the host binary happens to build. Markup and CSS are given as an **array of lines** (a single string is also accepted):

```json
{ "op": "mount",
  "html": ["<div class=\"a\">", "  <p>hi</p>", "</div>"],
  "css":  [".a { width: 100px; background: blue; }"] }
```

The lines are joined with `\n`, the CSS is injected as a `<style>` element and the document is parsed by azul's XML→StyledDom parser. `unmount` restores the app's own DOM. `collapse_whitespace: true` drops the white space that only lays the markup out (a line break and indent between two tags), so the node ids count the elements.

#### A list too long to build: `virtual_views`

Markup cannot make a VirtualView (`<virtual-view>` and `<iframe>` mount as plain `<div>`s). A `mount` that needs one names it in `virtual_views`: each entry turns the one **empty** element its `selector` names into a view of `rows` rows of `row_height` px, row `i` built from `row_html` (`{i}` is its zero-based index, `{n}` its number from 1; `row_css` styles the rows, because the page's `css` does not reach into a view's document):

```json
{ "op": "mount",
  "collapse_whitespace": true,
  "html": ["<div id=\"list\"></div>"],
  "css":  ["#list { width: 300px; height: 200px; overflow: auto; }"],
  "virtual_views": [{ "selector": "#list", "rows": 5000, "row_height": 24,
                      "row_html": ["<div class=\"label\">Row {n}</div>"],
                      "row_css":  [".label { font-size: 14px; }"] }] }
```

The host keeps its id, classes and style, and sizes the view (give it a width, a height and `overflow`). Each row sits in `<div class="e2e-row" id="row-{i}">` of `row_height` px. Like an app's list the view builds only the visible rows and a screen of rows either side, and is asked for more when the scroll position comes within 200 px of the edge of what it built (`scroll_node_by`, `wheel`, a dragged thumb) — so a scenario can scroll through 5000 rows and watch how few nodes exist. `get_virtual_view_states` reports the whole document (`virtual_scroll_size_height` is `rows × row_height`) and the rows built (`scroll_size_height`); `get_virtual_view_layout {"node_id": <the host's id>}` lists the nodes of the view's document (with `collapse_whitespace` the html is node 0, the body 1, the first element 2), among them `row-100`. A view that cannot land — a selector that matches no element or several, an element with content, `rows` outside 1 to 10,000,000, a `row_height` that is not above 0 up to 100,000, a `row_html` that is not well-formed — fails the `mount` step with the reason, and `azul-doc gen-e2e` refuses the scenario with the same words. A second `mount` replaces the views (one without `virtual_views` has none), `unmount` drops them.

### Damage, frame-work and resource assertions

`snapshot_frame` (`as`), `snapshot_resources` (`as`), `snapshot_managers` (`as`) and `reset_frame_counters` are plain ops that record state for the assertions below. They read `LayoutWindow::frame_report` (paint/present damage + work counters).

Three more plain ops make the frame report directly observable:

- `tick_ms` (params: `ms`). Advances the engine clock by `ms` **without sleeping** and renders a frame. Animations, scroll momentum, scrollbar fade and cursor blink all read `Instant::now()`, which honours this offset — so an animation can be driven to completion and then asserted to converge (`assert_idle_stable`).
- `get_frame_report`. Returns the whole `FrameReport` as JSON: `paint_damage_kind`/`paint_damage_rects`/`paint_damage_area_ratio`, the same for `present_*`, `relayout_iterations`, `dom_regenerations`, `hit_depth_cap`, `terminal_result`, `frame_index`, `test_clock_offset_ms`.
- `capture_damage_png` (params: `path`, `which?` = `paint`|`present`, `crop?`). Writes the **partial screen update** as a PNG: the frame masked to the damage region (everything else transparent), optionally cropped to the damage bounding box. No damage ⇒ a 1×1 transparent PNG.

The `assert_damage*` ops look at the damage **accumulated since the last `reset_frame_counters`**, not at the last frame — between the step that changed something and the assertion, the engine may render further idle frames whose damage is `None`, and those would otherwise clobber it. Pass `"frame": "last"` to look at the most recent frame only. `assert_idle_stable` always looks at the last frame.

- `assert_damage` (params: `which?` = `paint`|`present`, `kind?` = `none`|`rects`|`full`, `min_rects?`, `max_rects?`, `max_area_ratio?`, `frame?`).
- `assert_changed` (params: `vs`, `min_damage_rects?`, `threshold?`, `which?`, `frame?`). LIVENESS: damage must be non-empty **and** pixels must actually differ from the snapshot. With no damage and a `vs` snapshot, the failure says whose fault it is by rendering the window afresh and comparing: pixels that differ are `STALE SCREEN (engine)` (what the window shows changed and nothing was repainted), pixels that do not are `DEAD CONTROL (the test)` (nothing the scenario did could change a pixel, so a control that expected one proves nothing).
- `assert_damage_covers_changes` (params: `vs`, `threshold?`, `slack_px?`). SOUNDNESS: every changed pixel lies inside the damage rects (under-paint ⇒ stale screen).
- `assert_damage_incremental` (params: `max_area_ratio?`, default `0.5`). The repaint is a PATCH, not a full redraw.
- `assert_idle_stable` (params: `vs?`). No input ⇒ damage drained to `none` (and pixels identical to `vs`). The infinite-redraw detector.
- `assert_idle_frames` (params: `frames`, `step_ms?`, `vs?`, `threshold?`). The window stays idle for `frames` frames (1–120), in one step. It restarts the frame counters, then moves the engine clock by `step_ms` (default 16) a frame at a time, waits for each frame and requires: no paint or present damage so far, a full repaint with the same pixels as the window as the step found it (or as the snapshot `vs`; `threshold` is the per-channel tolerance), and a frame rendered for the turn at all. Every frame is held to the same picture, so a window that goes A, B, A, B fails at the first B; the failure names the frame (`frame 7 of 40 (+112 ms)`). An `assert_work_bounded` after it reads the counters of exactly those frames.
- `assert_work_bounded` (params: `max_relayouts?`, `max_dom_regens?`, `allow_depth_cap?`). Measured since the last `reset_frame_counters`. Fails if `MAX_EVENT_RECURSION_DEPTH` was hit — an invalidation loop is now a red test rather than a `log_warn`.
- `assert_resource_counts` (params: `vs`, then one mode per counter: `"eq"`|`"le"`|`"ge"`|`"gt"`|`"lt"` or an exact number). Every counter given is judged and every red one is reported in the one failure. Counters: `fonts`, `font_hash_map`, `images`, `image_key_map` (a renderer's own tables in a shell; in a host with no renderer - the in-process runner, the headless shell - what the display lists on screen draw: one font per font the text is drawn in, one image per decoded picture, gone the moment no list draws it), `parsed_fonts`, `font_hash_to_families`, `font_chain_cache`, and the legacy `font_id_map` and `font_families_map`, which no shell writes and which stay 0.

### Manager assertions: consistency, and non-interference

The engine keeps ~20 managers on `LayoutWindow` (scroll, focus, hover, gesture, text edit, undo, virtual view, GPU state, the capability managers …). Two different questions can be asked about them, and they need two different assertions.

**Is any manager's state internally wrong?** — `assert_manager_invariants` (params: `managers?`, `cross?`, `min_checked?`). It sweeps for dangling node keys (X10: no manager key may name a node that no longer exists) plus the pairwise invariants. Six of them (`X2 X3 X5 X6 X9 X10`) hold unconditionally and run by default. Four are opt-in because each is a statement *about an interaction* and hard-fails when the scenario never performed it:

- `X1` — after a `scroll_into_view`, the target is inside its container's visible rect according to `ScrollManager`'s own offset.
- `X4` — the `DragState` the public drag API hands out describes the same drag the engine is running.
- `X7` — focus was cleared, so no cursor scroll may still be owed (`cursor_needs_initialization` / `pending_contenteditable_focus`).
- `X8` — during a text-selection drag, the container that autoscrolled is the selection focus node's own scroll container.

Naming a manager the assertion cannot check, or an invariant nobody implemented, is a hard failure with the reason attached — never a silent pass. `min_checked` lets a scenario require that the sweep actually inspected N things, so "nothing was wrong" cannot be confused with "there was no state to inspect".

**Did this op move a manager it has no business touching?** — `snapshot_managers` (`as`) + `assert_only_managers_changed` (params: `vs`, `changed`, `min_populated?`). Record every manager's state, perform one op, and require the set that moved to be *exactly* `changed`. Write `"changed": []` for "this must not touch a single manager".

```json
{ "op": "snapshot_managers", "as": "scrolled_and_settled" },
{ "op": "key_down", "key": "tab" },
{ "op": "key_up",   "key": "tab" },
{ "op": "wait_frame" },
{ "op": "assert_only_managers_changed",
  "vs": "scrolled_and_settled", "changed": ["focus"], "min_populated": 2 }
```

A scroll that quietly cleared focus, or a Tab that reset a scroll offset, renders identically to one that did not: it is invisible in the DOM, in the pixels and in the resource counters. This is the only assertion that sees it.

The check is **two-sided**. A manager that moved without being listed is a leak; a manager listed in `changed` that did *not* move is a scenario that has stopped exercising what it claims to. Without the second half, `"changed": [every, manager]` would pass forever while asserting nothing. `min_populated` is the third guard: two empty snapshots always compare equal, so it requires that at least N managers were actually holding state.

Settle the frames (`wait_frame` + `wait`, and `tick_ms` past any running fade or animation) before **both** the snapshot and the assertion. Transient repaint flags are real manager state and are recorded, so comparing a settled window against a mid-flight one correctly reports them as moved.

Selector resolution accepts CSS selectors (`.btn`, `#counter`, `div > span`), explicit `node_id` integers, or a `text` substring match. Pick whichever is least brittle. `selector` is preferred because the inspector can build them by clicking nodes in the DOM tree.

### Mocking OS requests: dialogs, HTTP, files and devices

A *request* (`FileDialog::open_file`, `HttpRequestConfig::http_get`, `FilePath::read_bytes`, `Db::sync_now`, ...) asks the OS for something and resumes the app later through its resume callback. A scenario cannot click a native file picker or reach the network, so under `AZ_E2E` / `AZ_BACKEND=headless` every request first consults a **mock store** that the scenario fills with the `mock` op. A mocked answer resumes the app through the same pump and the same callback a real answer takes; the app code under test is unchanged.

- `mock` (params: `set` object). Arms the store and queues answers. Keys of `set`:
  - `reset: true` - empties every queue and the records. Put it first in every scenario.
  - `file_open: { "path": "..." }` or `null` - the next `FileDialog::open_file` resumes with that path, or as cancelled. Queued: one answer per call, in order.
  - `file_open_multi: { "paths": [...] }` - the next `FileDialog::open_multiple_files`.
  - `color_pick: { "r": 0, "g": 0, "b": 0 }` or `null` - the next `ColorPickerDialog::open`.
  - `save_file: { "path": "..." }` or `null` - the next `FileDialog::save_file`.
  - `save_bytes: { "accept": true }` - what `FileDialog::save_bytes` reports (default `true`). The bytes are recorded either way, for `assert_saved_file`.
  - `file_read: { "<path>": { "text": "..." } }` or `{ "b64": "..." }` per path - canned content for `FilePath::read_bytes` / `read_string`. Paths without an entry read the real file.
  - `http: { "<pattern>": { "status": 200, "text": "...", "content_type": "..." } }` or `{ "error": "..." }` per pattern - canned answers for `http_get`, `http_post`, `http_request`, `download_bytes`, `is_url_reachable` and the Db sync endpoints. A pattern is an exact URL, a prefix ending in `*`, or `*`; `b64` replaces `text` for binary bodies.
  - `audio_devices: { "outputs": [...], "inputs": [...] }` - `AudioDeviceList::enumerate`.
  - `video_decode: { "none": true }` - `decode_mp4_h264` resumes without a video.
  - `microphone: "tone"`, `camera: "pattern"`, `screen: "pattern"`, `audio_sink: "count"` (or `null`) - the synthetic stand-in a device opened after this step gets, see below.

**Devices.** While the store is armed no microphone, camera, screen capture or audio output is opened for real: no camera light, no sound, no permission prompt. `MicrophoneWidget`, `CameraWidget`, `ScreenCaptureWidget` and `AudioSink::open` get the synthetic stand-in the run asked for (a 440 Hz tone, a colour-cycle pattern, a moving band, a sink that counts frames and plays nothing), else nothing: the widget delivers no frame, `AudioSink::is_open` is `false`, stderr says `not available in a headless run` once, and each attempt is recorded (`assert_unmocked_request` with `"CameraWidget capture"`, `"MicrophoneWidget capture"`, `"ScreenCaptureWidget capture"` or `"AudioSink::open"`). Name the stand-ins at launch with `AZ_SYNTHETIC_DEVICES=microphone,camera,screen,audio_sink` (or `all`), or with the `mock` keys above. The `mock` op makes a run scripted, so an unmocked HTTP request is then refused; a bare headless run that needs the network (two AzMeet clients meeting through a local server) names its devices with the environment variable instead.

A request that runs while the store is armed but has no queued answer never opens a native dialog and never touches the network: it resumes as cancelled (dialogs), unreachable (HTTP) or empty (devices), **and is recorded**. That keeps a scenario that forgot to mock something from hanging on a dialog nobody can click; three assertions turn the record into a verdict:

- `assert_no_unmocked_requests`. Every request since the last `reset` had a canned answer. End every scenario that mocks what it needs with it.
- `assert_unmocked_request` (params: `request`, a substring of the record such as `"FileDialog::open_file"` or `"http https://..."`). The opposite: proves that a request ran without an answer, for scenarios that test the cancelled path.
- `assert_saved_file` (params: `name` or `name_ends_with`, `mime?`, `min_len?`, `contains?`). An export recorded by `FileDialog::save_bytes` matches; the newest matching export wins.
- `assert_file` (params: `path`, `contains?`, `min_bytes?`, `absent?`). A file the app wrote under its data folder, read from the disk: an export that is a file, not bytes handed to a dialog. `path` is `data:<path>`, relative to the folder `AZ_E2E_DATA_DIR` names, which is the folder the app was given as its data folder (`--data-dir`, `AZLIN_DATA`, ...; every app picks its own, so whoever starts the run says it: `AZ_E2E_DATA_DIR=$DATA AZ_E2E=tests.json ./my_app --data-dir $DATA`). Without it the step fails and says so. `{"op":"assert_file","path":"data:exports/Tasks.ics","contains":"BEGIN:VCALENDAR","min_bytes":100}` holds when the file exists, is at least 100 bytes and holds the text; `{"op":"assert_file","path":"data:exports/Tasks.ics","absent":true}` holds when no such file exists (a stale export from an earlier run does not pass for a new one). The step's answer carries the size (`data:exports/Tasks.ics is 1234 bytes and contains "BEGIN:VCALENDAR"`), and a file that is not there says what its folder holds instead. The path stays inside the data folder: a `..`, an absolute path, a NUL byte and a link that really leads outside it are refused before the disk is read. `contains` reads the file up to `AZ_E2E_FILE_READ_CAP` bytes (16 MiB; `0` reads without a limit): a text that is not in the part read fails and the answer says that only a part was read; `min_bytes` and `absent` never read the file.

```json
{ "op": "mock", "set": { "reset": true,
    "file_open": { "path": "/tmp/report" },
    "file_read": { "/tmp/report": { "text": "a,b\n1,2\n" } } } },
{ "op": "click", "text": "Open file" },
{ "op": "wait_frame" },
{ "op": "assert_text", "selector": "#file", "expected": "file: /tmp/report (8 bytes)" },
{ "op": "assert_no_unmocked_requests" }
```

Mocked answers are delivered by the pump that also runs timers, and the pump keeps going while a resume callback issues further requests, so one `wait_frame` after the click settles a whole chain such as open -> read. The `resume` example (`examples/rust/src/resume.rs`) has one button per request kind, and the specs in `tests/e2e/resume_*.json` drive all of them, including the "forgot to mock" case.

### Native notifications

Under `AZ_BACKEND=headless` the notification backend records what the app posts and withdraws instead of showing it. A scenario asserts on the recording and plays the user's side:

- `assert_notification` (params, all optional: `id`, `title`, `body`, `action`, `payload`, `withdrawn`, `count`). `id` / `title` / `body` pick the most recent matching post; `action` requires a button with that id; `payload` requires exactly the payload the app attached (`Notification::with_payload`); `withdrawn` requires it to be withdrawn or not; `count` is the number of posts with that `id`.
- `notification_event` (params: `id`, `kind`, `action?`, `reason?`, `payload?`, `launched_app?`). Reports what the user did to the notification with that `id`, as if the OS had: `kind` is `click` (the notification itself), `action` (a button: `action` is its id), `dismiss` or `failed` (both take an optional `reason`). A `payload` rides along like the one a platform carries back; without one, the notification's own payload is filled in. The run loop's notification pump runs the notification's callback (or the app-level handler), which reads the event with `CallbackInfo::get_notification_event`, before the next `wait_frame` completes. An unknown `kind`, an `action` kind without `action`, or an empty `id` fails the step.

```json
{ "op": "click", "text": "Post a notification" },
{ "op": "wait_frame" },
{ "op": "assert_notification", "id": "azul-widgets-demo", "action": "show-me",
  "payload": "azul-widgets-demo:show" },
{ "op": "notification_event", "id": "azul-widgets-demo", "kind": "action", "action": "show-me" },
{ "op": "wait_frame" },
{ "op": "find_node_by_text", "text": "Button pressed: \"show-me\"." },
{ "op": "assert_response", "contains": "\"found\":true" }
```

(`examples/azul-widgets/e2e/notifications.json` is the whole scenario.) `find_node_by_text` answers `found: false` rather than failing, so pair it with `assert_response`.

The in-crate headless runner (`azul-doc e2e`) has no notification service: there `notification_event` only queues the event, and nothing runs it.

- `share` (params: `files?`, `text?`, `url?`, `title?`, `mime?`, `open_with?`). What an app's Share button does: hands the files, the text and / or the link to the system's share sheet (`CallbackInfo::share`). In a headless / scripted run no sheet is shown: the request is checked against the limits (a request the phone would refuse fails the step with the reason) and recorded, and `assert_shared` (`count?`, `title?`, `file?`, `files?`, `mime?`, `text?`, `open_with?`) reads the recording. On a phone the real chooser (Android) or activity view (iOS) comes up.
- `simulate_open` (params: `action?` (`view`, `edit`, `send`), `files?`, `urls?`, `texts?`, `mime?`, `uri?`, `launched_app?`). What the system asks the app to open, as a phone's shell reports it: every path of `files` is an existing file (the working copy the shell would have made; its name, type and size come from it), `urls` are links, `texts` are shared texts. The request is queued and the dll's event pass runs the handler the app set with `CallbackInfo::set_open_handler`, which reads it with `CallbackInfo::get_open_request`, before the next `wait_frame` completes; an app without a handler keeps the request until it installs one. An unknown `action`, a missing file or a request with nothing in it fails the step.
- `simulate_lifecycle` (param: `event`, one of `paused`, `resumed`, `low_memory`, `will_terminate`). Reports the app's life as a phone's shell does: the event is queued and the dll's event pass runs the handler the app set with `CallbackInfo::set_lifecycle_handler`, which reads it with `CallbackInfo::get_lifecycle_event`, before the next `wait_frame` completes. An app without a handler hears nothing; an unknown `event` fails the step. The in-crate headless runner has no event pass: there the event only waits in the mailbox.

### Secrets: the keyring and the biometric sensor

A run that is a stand-in (a debug build, or a build with the cargo feature `test-hooks` under `AZ_BACKEND=headless`) never reaches the system keyring or a real sensor: the keyring is a map and the sensor is a *pretend user* the scenario scripts. Three ops of the engine itself (an app's own command of the same name would be shadowed) drive the flows of [Secrets and Biometrics](../system/secrets.md):

- `standin_user` (params, all optional: `enrolled`, `passcode`, `script`, `enrollment_changed`). `enrolled` / `passcode` say what the device has set up; `script` is the list of what the user does at the next sheets - `match`, `mismatch`, `cancel`, `lockout`, `passcode`, `not_enrolled` - and once it runs out the user matches; `enrollment_changed: true` adds or removes a finger, so a `Biometric` item is invalidated and a `UserPresence` one is not.
- `keyring` (params: `action` = `store`, `store_protected`, `get`, `unlock` or `delete`; `key`; `secret` and, for `store_protected`, `protection` = `device_unlocked`, `user_presence` or `biometric`; `reason`, `cancel_label`, `namespace`; `expect`, `expect_secret`). Asks the keyring exactly what a callback's `keyring_*` call asks, waits for the answer (the step says pending until the pump has delivered it) and fails when it is not the one in `expect`: `stored`, `retrieved`, `deleted`, `not_found`, `denied`, `unavailable`, `error`, `cancelled`, `failed`, `locked_out`, `not_enrolled`, `invalidated` or `would_prompt`. `expect_secret` checks the secret read and the step's answer never repeats it.
- `biometric_prompt` (params: `reason`, `cancel_label`, `allow_device_credential`, `expect` = `authenticated`, `failed`, `cancelled`, `fell_back_to_passcode`, `unavailable`, `error`, `locked_out` or `not_enrolled`). The standalone biometric gate, asked and awaited the same way.

A run whose keyring is the system's (a release build without the hooks) refuses `keyring` and `biometric_prompt`: the step fails with a sentence saying so and touches nothing, so a scenario can never write to the user's own keychain or show a sheet.

```json
{ "op": "standin_user", "enrolled": true, "passcode": true, "script": ["mismatch", "cancel", "match"] },
{ "op": "keyring", "action": "store_protected", "key": "vault", "secret": "s3cr3t",
  "protection": "biometric", "reason": "Turn on unlocking", "expect": "stored" },
{ "op": "keyring", "action": "get", "key": "vault", "expect": "would_prompt" },
{ "op": "keyring", "action": "unlock", "key": "vault", "reason": "Unlock", "expect": "failed" },
{ "op": "keyring", "action": "unlock", "key": "vault", "reason": "Unlock", "expect": "cancelled" },
{ "op": "keyring", "action": "unlock", "key": "vault", "reason": "Unlock",
  "expect": "retrieved", "expect_secret": "s3cr3t" },
{ "op": "standin_user", "enrollment_changed": true },
{ "op": "keyring", "action": "unlock", "key": "vault", "reason": "Unlock", "expect": "invalidated" }
```

(`tests/e2e/keyring_protection_flow.json` is the whole scenario; it is marked pending until the matrix's desktop host is a stand-in build.)

### System sounds

`CallbackInfo::play_system_sound` asks for a sound by meaning (see [Sounds](../system/sounds.md)). The window's `SoundManager` decides each request and RECORDS it, with the route the platform has for it and the reason it did not play when it did not; a headless run plays nothing and records everything, so the same scenario runs unchanged on every desktop and on the phones:

- `assert_sound` (params, all optional: `sound`, `class`, `route`, `suppressed_by`, `played`, `since`, `count`). The filters pick the requests of the recording: `sound` is the variant's name (`TabChange`, any case), `class` is `input` or `event`, `route` is the exact text of the route (`system:android:FX_KEY_CLICK`, `haptic:Selection`, `none:no-system-route`), `suppressed_by` is the exact reason a request did not play (`coalesced`, `min-interval`, `repeat-limit`, `app-muted`, `no-system-route`, `os:input-feedback-sounds-off`, `os:event-sounds-off`), `played` is whether the route was handed to the platform, and `since` keeps the requests after that sequence number (the first request of a window is 1). With `count` exactly that many requests match; without it at least one does.
- `assert_no_sound` (the same filters, no `count`). No request matches.

`count` counts REQUESTS, which is what the app did and is the same on every host; whether a request played depends on the platform (Android has a route for `TabChange`, a desktop has none), so a scenario that must run everywhere asserts `sound` and `count`, and one that is about a platform asserts `route` or `played` as well. A headless run applies no pacing (no clock), so five `TabChange` requests of a fling are five records.

```json
{ "op": "click", "text": "TabChange" },
{ "op": "wait_frame" },
{ "op": "assert_sound", "sound": "TabChange", "count": 1 },
{ "op": "assert_no_sound", "sound": "Error" }
```

(`examples/azul-widgets/e2e/sounds.json` is the whole scenario.)

## Step results

Each step returns:

```json
{
  "step_index": 1,
  "op": "click",
  "status": "pass",
  "duration_ms": 12,
  "logs": ["[Input] click at (200, 300)", "..."],
  "screenshot": "data:image/png;base64,...",
  "response": { "...command-specific data..." },
  "error": null
}
```

A test rolls steps up:

```json
{
  "name": "Button click increments counter",
  "status": "pass",
  "duration_ms": 156,
  "step_count": 5,
  "steps_passed": 5,
  "steps_failed": 0,
  "steps": [ ... ],
  "final_screenshot": "data:image/png;base64,..."
}
```

`final_screenshot` is the screenshot from the last step that requested one, or `null`.

## Driving with curl

The debug server's `POST /` accepts a `run_e2e_tests` op that bypasses the file-based runner:

```bash
curl -s -X POST http://127.0.0.1:8765/ \
     -H 'Content-Type: application/json' \
     -d @tests.json | jq '.data.value.results'
```

Default request timeout is 30 s; tests that take longer must either pass `"timeout_secs": 600` in the request body or use `AZ_E2E=` (which uses a 600 s timeout internally). The Hello World shell driver in [Debugging](..md) shows the same wait-frame / click / read-back pattern that an E2E step performs internally. You can build a test scenario incrementally as a curl script, then crystallise it into a JSON file once it works.

## Continuation across relayout

Some steps (`resize`, `set_node_text`, `delete_node`) require a relayout pass to complete before the next step can read the resulting state. The runner detects these and yields back to the timer; the test resumes on the next tick. From the test author's perspective this is invisible: write `resize` followed by `assert_layout` and the runner handles the suspension.

This is why `AZ_E2E` requires the application to reach the event loop. The test cannot make progress while the timer is not running. With `AZ_BACKEND=headless` the event loop runs without an OS window, which is the standard CI configuration.

## CI integration

A typical workflow:

1. Build the application once: `cargo build --release`.
2. Run the test bundle headlessly: `AZ_BACKEND=headless AZ_E2E=tests/smoke.json ./target/release/my_app`.
3. Process exit code is the test verdict. Use it as the CI step's exit code.
4. For screenshot diffs, set `assert_screenshot` steps with a `reference` PNG path; commit the references to the repo and update them via a `BLESS=1` workflow when intentional UI changes land.

For per-PR feedback, every shell script in [`tests/e2e/`](https://github.com/fschutt/azul/tree/master/tests/e2e) is a `curl`-against-`AZ_DEBUG` driver that became a JSON test once it was stable.

The language-binding board ([`scripts/e2e_language_matrix.sh`](https://github.com/fschutt/azul/blob/master/scripts/e2e_language_matrix.sh)) runs the same counter scenario against every binding and prints a status table. On a `--gate-shipped` failure it now dumps the tail of each failed binding's build/run log **and** its `AZ_RECORD` trace, so CI logs explain the failure without a local repro.

## Language toolchain prerequisites

Each binding drives the prebuilt library (built with `--features build-dll,debug-server`, which compiles in the `AZ_E2E` runner) and needs its own toolchain to build and run the hello-world. Missing toolchains report `⊘ SKIP` (they do not gate); a present-but-broken toolchain reports `✗ FAILS`. The shipped tier:

| Binding | Toolchain | Notes / common gotchas |
|---|---|---|
| Rust   | `cargo`/`rustc` 1.91+ | The example links the prebuilt DLL with `--no-default-features --features link-dynamic` (not `link-static`, which rebuilds Azul without the `debug-server` E2E runner). On Windows the import lib must be reachable as both `azul.dll.lib` and `azul.lib`. |
| C      | `clang`/`gcc`; MinGW on Windows (links `azul.dll.lib`) | Include the generated `azul.h`. |
| C++    | `clang++`/`g++` with `-std=c++20` (also 03–23) | Include `azul20.hpp`. Wrapper types are move-only RAII; pass owning values with `std::move` — never copy a moved-from wrapper. |
| Python | CPython 3.10+ | Uses the `azul` extension module (a separate build), not FFI. |
| Node   | `node` + the `koffi` npm package | macOS strips `DYLD_*` from the hardened `node`, so `koffi` must find the lib by an explicit path or the lib must sit next to the script. |
| C#     | .NET SDK (`dotnet`) | P/Invoke; the native lib must be loadable next to the build output. |
| **Java**   | **JDK 17+** and **Maven (`mvn`)** + **JNA 5.14** | The build targets release 11, so a JDK older than 11 fails with `invalid target release: 11` — pin JDK 17 (e.g. `actions/setup-java@v4` with Temurin 17). On macOS the JVM needs `-XstartOnFirstThread`. |
| **Kotlin** | **JDK 17+**, `kotlinc` (or Gradle) + **JNA 5.14** | Same JDK requirement as Java; `kotlinc` compiles `Azul.kt` + `HelloWorld.kt` against the JNA jar. |
| **Ruby**   | `ruby` + the **`ffi` gem** | `require 'ffi'` fails with `LoadError` unless the gem is installed: `gem install ffi`. It is **not** preinstalled on CI runners. |
| **Lua**    | **LuaJIT** (the stock PUC `lua` has no FFI); full E2E runs on **arm64/macOS**, not x86-64 | LuaJIT's `ffi` cannot call a C function that passes an aggregate **by value** on some ABIs: on **x86-64 (SysV)**, `App.create(.., AppConfig)` raises `NYI: cannot call this C function (yet)`. This is a LuaJIT limitation, **not** a version issue (a freshly-built current LuaJIT 2.1 still NYIs) and **not** a binding bug — the same `azul.lua` runs on arm64/macOS, where the struct is passed differently. CI therefore reports lua as `⊘ SKIP` on x86-64 (a toolchain limit, which never gates). |
| Go     | `go` toolchain + a C compiler (cgo) | — |

`AZ_LOG` defaults to errors only (see [Debugging](..md)): a binding that builds but exits early prints its error on stderr, which the board captures; set `AZ_LOG=debug` for the platform-layer trace.

## Recording a test from the inspector

The in-browser inspector at `http://localhost:<port>/` includes an E2E designer. Click "Record", interact with the running window normally, and the inspector captures each click, text input, scroll, and resize as a step. Click "Stop", review the steps, and either run them in place or export to JSON for `AZ_E2E`.

The recorder uses the same selector resolver as `assert_*`, so the captured steps are robust to layout shifts as long as your DOM has stable IDs and classes.

## Limitations

- A test runs against the *current* application instance — there is no per-test sandbox. Use `setup.app_state` to put the app in a known state before each test.
- `take_native_screenshot` returns the actual framebuffer of the running window. Pixel-identical comparison across platforms is unrealistic; use `assert_screenshot` with a `max_diff_ratio` tolerance, or pin the diff job to one platform in CI.
- The runner does not multi-thread tests. Each test runs to completion before the next starts. If you need parallel runs, spawn N processes on N ports.
