//! What one e2e test may make the harness allocate or write.
//!
//! Generated tests feed boundary values everywhere: a window of 1e30 px, an
//! image of 1 x 100000 px, a string of a million characters, a wait of a year.
//! The harness has to survive every one of them, so each value that turns into
//! memory, disk or time is held to a cap here, in one place. A value past its
//! cap is REFUSED with an error that names the op, the field, the value and the
//! cap: the step fails, and a step marked `"may_refuse": true` passes with the
//! refusal as its answer. Nothing is clamped, because a clamped value would
//! test something other than what the step says.

use serde_json::Value;

/// The most times one step may be repeated with `"repeat"`. A runaway
/// callback that fires once per event is the volume worth testing, and 10 000
/// is well past any real burst while a run still finishes in seconds.
pub const MAX_STEP_REPEAT: u64 = 10_000;

/// The most steps a test may have once its repeats are unrolled, so a few
/// repeated steps cannot add up to a test that runs for hours.
pub const MAX_UNROLLED_STEPS: u64 = 25_000;

/// The longest side of a frame the harness paints, in device pixels. The
/// runner paints every frame on the CPU at the window's physical size, so this
/// is an allocation. It is the usual largest GPU texture, and the compositor's
/// own layer cap, so no frame passes here that a GPU could not hold.
pub const MAX_FRAME_SIDE_PX: u64 = 16_384;

/// The most pixels in one frame: 8192 x 8192, 256 MiB as RGBA. A frame lives
/// in a few buffers at once (the painted frame, a screenshot's repaint, the
/// PNG encoder's copy), so this keeps one scenario near a gigabyte at worst
/// while an 8K screen (33 Mpx) or a 4K screen at 2x still fits.
pub const MAX_FRAME_PIXELS: u64 = 8_192 * 8_192;

/// The highest DPI a window may be set to: 10x the 96 dpi baseline. Real
/// screens stop near 4x; past that the scale only multiplies glyph and frame
/// sizes.
pub const MAX_DPI: u32 = 960;

/// [`MAX_DPI`] as a scale factor (device px per logical px).
pub const MAX_SCALE: f64 = MAX_DPI as f64 / 96.0;

/// The most logical px a side `render_component_preview` lays a component
/// preview out in (its own limit, mirrored here to work out the preview's
/// physical size before it is rendered).
pub const PREVIEW_MAX_LOGICAL_PX: f32 = 4096.0;

/// The longest side of an image a test op synthesizes, in pixels. Same as a
/// frame's: an image past it could not be uploaded to a GPU either.
pub const MAX_IMAGE_SIDE_PX: u64 = 16_384;

/// The most pixels in an image a test op synthesizes: 4096 x 4096, 64 MiB as
/// RGBA. Smaller than a frame because the image is also copied into the image
/// cache and scaled into the frame, so it costs a few times its size.
pub const MAX_IMAGE_PIXELS: u64 = 4_096 * 4_096;

/// The most bytes of text one step may carry, all its strings together. Far
/// more than any real scenario types or mounts, and small enough that shaping
/// and laying out all of it stays a matter of seconds.
pub const MAX_STEP_STRING_BYTES: usize = 1 << 20;

/// The most JSON values (numbers, strings, array items, ...) in one step. A
/// step lists a few things; a hundred thousand is a test that builds its input
/// by repetition.
pub const MAX_STEP_JSON_VALUES: usize = 100_000;

/// The most engine time one `wait` / `tick_ms` step may advance the clock by:
/// ten minutes. Engine time is ticked in 60 Hz frames, so this is 36 000
/// animation ticks, and a running animation pays for every one.
pub const MAX_ENGINE_TIME_STEP_MS: u64 = 600_000;

/// The most animation ticks one `tick_animations` step may run: ten minutes at
/// 60 Hz, the same as [`MAX_ENGINE_TIME_STEP_MS`].
pub const MAX_TICK_STEPS: u32 = 36_000;

/// The longest `wait` on the wall clock (`"real": true`, or a `wait` sent to
/// the debug server): a minute. The run is blocked for every millisecond.
pub const MAX_REAL_WAIT_MS: u64 = 60_000;

/// The longest `timeout_ms` of a `wait_settled` step: a minute of engine time.
/// It advances 100 ms a turn and renders a frame each turn, so this is 600
/// frames for a window that never settles.
pub const MAX_WAIT_SETTLED_MS: u64 = 60_000;

/// The longest `timeout_ms` of a step that waits for its target node (`click`, `focus_node`, `scroll_into_view` and the other
/// ops of [`super::OPS_WAITING_FOR_TARGET`]): a minute. A node that never comes makes the step run for all of it, one frame a turn.
pub const MAX_TARGET_WAIT_MS: u64 = 60_000;

/// The longest `config.delay_between_steps_ms`: five seconds. It is a real
/// sleep after every step, there for watching a run by eye.
pub const MAX_STEP_DELAY_MS: u64 = 5_000;

/// The most bytes one artifact file may have (a screenshot PNG, a recorded
/// baseline, a damage picture). A PNG of a frame at [`MAX_FRAME_PIXELS`] is
/// far smaller unless the frame is noise.
pub const MAX_ARTIFACT_BYTES: usize = 64 << 20;

/// The most bytes of artifacts one test may hold in its results (screenshot
/// and preview images in the step answers). Results of thousands of tests are
/// kept until the run ends and written out together.
pub const MAX_TEST_ARTIFACT_BYTES: u64 = 256 << 20;

/// The most named frame snapshots (`snapshot_frame`) one window keeps. Each
/// is a PNG kept until the window closes; scenarios name a handful.
pub const MAX_FRAME_SNAPSHOTS: usize = 256;

/// The most bytes all screenshots copied into `AZ_E2E_SHOT_DIR` may take in
/// one process: 2 GiB. The folder is for a human to look at, not an archive.
pub const MAX_SHOT_DIR_BYTES: u64 = 2 << 30;

/// The most bytes of JSON one app state may have when a scenario sets it
/// (`setup.app_state`, the `set_app_state` op, a debug server request): 16 MiB.
/// A state made for a picture or a test lists a few drives, rows and dialogs, and
/// a few hundred KiB at most. The restore parses the text and builds the app's
/// whole state from it, so a larger one is a document, not a state.
pub const MAX_APP_STATE_BYTES: usize = 16 << 20;

/// An app state of `bytes` bytes of JSON that a scenario sets.
pub fn check_app_state_size(op: &str, field: &str, bytes: usize) -> Result<(), String> {
    if bytes > MAX_APP_STATE_BYTES {
        return Err(format!(
            "{op}: '{field}' is {bytes} bytes of JSON, over the cap of {MAX_APP_STATE_BYTES} \
             bytes (16 MiB)"
        ));
    }
    Ok(())
}

/// A window of `width` x `height` logical px at `dpi`: refused when its DPI or
/// the physical frame it paints (logical size times `dpi / 96`) is past the caps.
pub fn check_window_size(
    op: &str,
    field: &str,
    width: f64,
    height: f64,
    dpi: u32,
) -> Result<(), String> {
    check_dpi(op, "dpi", u64::from(dpi))?;
    let scale = f64::from(dpi.max(1)) / 96.0;
    check_frame_px(op, field, width, height, scale)
}

/// A DPI past [`MAX_DPI`] is refused.
pub fn check_dpi(op: &str, field: &str, dpi: u64) -> Result<(), String> {
    if dpi > u64::from(MAX_DPI) {
        return Err(format!(
            "{op}: {field} is {dpi}, over the cap of {MAX_DPI} dpi ({MAX_SCALE}x)"
        ));
    }
    Ok(())
}

/// A frame of `width` x `height` logical px at `scale` device px per logical
/// px: refused when a size is not finite (it would saturate to `u32::MAX` px)
/// or the physical frame is past [`MAX_FRAME_SIDE_PX`] / [`MAX_FRAME_PIXELS`].
/// A negative size paints nothing and passes.
pub fn check_frame_px(
    op: &str,
    field: &str,
    width: f64,
    height: f64,
    scale: f64,
) -> Result<(), String> {
    if !width.is_finite() || !height.is_finite() || !scale.is_finite() {
        return Err(format!(
            "{op}: {field} is {width}x{height} at scale {scale}, which is not a finite size"
        ));
    }
    let px = |v: f64| (v * scale).ceil().max(0.0);
    let (pw, ph) = (px(width), px(height));
    #[allow(clippy::cast_precision_loss)]
    let (side, all) = (MAX_FRAME_SIDE_PX as f64, MAX_FRAME_PIXELS as f64);
    if pw > side || ph > side || pw * ph > all {
        return Err(format!(
            "{op}: {field} is {width}x{height} logical px at scale {scale}, a {pw}x{ph} px \
             frame, over the cap of {MAX_FRAME_SIDE_PX} px a side and {MAX_FRAME_PIXELS} px in \
             all (8192x8192)"
        ));
    }
    Ok(())
}

/// A component preview (`get_component_preview`): `width` / `height` default to
/// and stop at [`PREVIEW_MAX_LOGICAL_PX`], `dpi` is a scale factor (default 1).
/// Refused when the scale is not finite or past [`MAX_SCALE`], or the frame it
/// renders is past the frame caps.
pub fn check_preview(
    op: &str,
    width: Option<f32>,
    height: Option<f32>,
    dpi: Option<f32>,
) -> Result<(), String> {
    let scale = f64::from(dpi.unwrap_or(1.0));
    if !scale.is_finite() || scale > MAX_SCALE {
        return Err(format!(
            "{op}: dpi is {scale}, over the cap of {MAX_SCALE} (or not a finite number)"
        ));
    }
    // `f32::min` takes the other side of a NaN, as the renderer's own clamp does.
    let side = |v: Option<f32>| {
        f64::from(v.unwrap_or(PREVIEW_MAX_LOGICAL_PX).min(PREVIEW_MAX_LOGICAL_PX))
    };
    check_frame_px(op, "width x height", side(width), side(height), scale)
}

/// An image of `width` x `height` px a test op builds (a zero side is made 1 px).
pub fn check_image_size(op: &str, field: &str, width: u64, height: u64) -> Result<(), String> {
    let (w, h) = (width.max(1), height.max(1));
    if w > MAX_IMAGE_SIDE_PX || h > MAX_IMAGE_SIDE_PX || w.saturating_mul(h) > MAX_IMAGE_PIXELS {
        return Err(format!(
            "{op}: {field} is {width}x{height} px, over the cap of {MAX_IMAGE_SIDE_PX} px a side \
             and {MAX_IMAGE_PIXELS} px in all (4096x4096)"
        ));
    }
    Ok(())
}

/// One string argument of `len` bytes.
pub fn check_string_len(op: &str, field: &str, len: usize) -> Result<(), String> {
    if len > MAX_STEP_STRING_BYTES {
        return Err(format!(
            "{op}: '{field}' is a string of {len} bytes, over the cap of {MAX_STEP_STRING_BYTES} \
             bytes (1 MiB)"
        ));
    }
    Ok(())
}

/// One array argument of `len` items.
pub fn check_array_len(op: &str, field: &str, len: usize) -> Result<(), String> {
    if len > MAX_STEP_JSON_VALUES {
        return Err(format!(
            "{op}: '{field}' is an array of {len} items, over the cap of {MAX_STEP_JSON_VALUES}"
        ));
    }
    Ok(())
}

/// What a step's JSON holds before any op reads it: all its text together
/// within [`MAX_STEP_STRING_BYTES`], all its values within
/// [`MAX_STEP_JSON_VALUES`], and the waits the step loop runs itself within
/// their caps (a `wait`, a `wait_settled`, and the `timeout_ms` of a step that waits for its target node). `params` is the
/// step's object without its `op`.
pub fn check_step(op: &str, params: &Value) -> Result<(), String> {
    let mut size = JsonSize::default();
    match params {
        Value::Object(fields) => {
            for (key, value) in fields {
                size.add_str(key);
                size.add(value);
                size.check(op, key)?;
            }
        }
        other => {
            size.add(other);
            size.check(op, "params")?;
        }
    }
    match op {
        "wait" => {
            let real = params.get("real").and_then(Value::as_bool).unwrap_or(false);
            let cap = if real {
                MAX_REAL_WAIT_MS
            } else {
                MAX_ENGINE_TIME_STEP_MS
            };
            check_number(op, "ms", params.get("ms"), cap, "ms")
        }
        "wait_settled" => check_number(
            op,
            "timeout_ms",
            params.get("timeout_ms"),
            MAX_WAIT_SETTLED_MS,
            "ms",
        ),
        _ if super::waits_for_target(op) => check_target_wait(op, params.get("timeout_ms")),
        _ => Ok(()),
    }
}

/// The `timeout_ms` of a step that waits for its target node: a whole number of milliseconds, within [`MAX_TARGET_WAIT_MS`].
fn check_target_wait(op: &str, value: Option<&Value>) -> Result<(), String> {
    match value {
        None | Some(Value::Null) => Ok(()),
        Some(v) if v.as_u64().is_none() => Err(format!(
            "{op}: timeout_ms is {v}, which is not a whole number of milliseconds"
        )),
        Some(v) => check_number(op, "timeout_ms", Some(v), MAX_TARGET_WAIT_MS, "ms"),
    }
}

/// A number field past `cap` is refused; a missing or non-number field is left
/// to the op, which knows what it takes.
fn check_number(
    op: &str,
    field: &str,
    value: Option<&Value>,
    cap: u64,
    unit: &str,
) -> Result<(), String> {
    #[allow(clippy::cast_precision_loss)]
    let limit = cap as f64;
    match value.and_then(Value::as_f64) {
        Some(n) if n > limit => Err(format!(
            "{op}: {field} is {n}, over the cap of {cap} {unit}"
        )),
        _ => Ok(()),
    }
}

/// A number of engine-time milliseconds (`tick_ms`).
pub fn check_engine_time(op: &str, field: &str, ms: u64) -> Result<(), String> {
    if ms > MAX_ENGINE_TIME_STEP_MS {
        return Err(format!(
            "{op}: {field} is {ms}, over the cap of {MAX_ENGINE_TIME_STEP_MS} ms (ten minutes of \
             engine time)"
        ));
    }
    Ok(())
}

/// A number of animation ticks (`tick_animations`).
pub fn check_tick_steps(op: &str, steps: u32) -> Result<(), String> {
    if steps > MAX_TICK_STEPS {
        return Err(format!(
            "{op}: steps is {steps}, over the cap of {MAX_TICK_STEPS} ticks"
        ));
    }
    Ok(())
}

/// A wall-clock wait (the debug server's `wait`).
pub fn check_real_wait(op: &str, ms: u64) -> Result<(), String> {
    if ms > MAX_REAL_WAIT_MS {
        return Err(format!(
            "{op}: ms is {ms}, over the cap of {MAX_REAL_WAIT_MS} ms of wall-clock waiting"
        ));
    }
    Ok(())
}

/// A test's `setup` window (`window_width` x `window_height` at `dpi`) and its
/// `config.delay_between_steps_ms`. Refused before the test runs anything.
pub fn check_test_config(
    window: Option<(u32, u32, u32)>,
    delay_between_steps_ms: u64,
) -> Result<(), String> {
    if let Some((width, height, dpi)) = window {
        check_window_size(
            "setup",
            "window_width x window_height",
            f64::from(width),
            f64::from(height),
            dpi,
        )?;
    }
    if delay_between_steps_ms > MAX_STEP_DELAY_MS {
        return Err(format!(
            "config: delay_between_steps_ms is {delay_between_steps_ms}, over the cap of \
             {MAX_STEP_DELAY_MS} ms"
        ));
    }
    Ok(())
}

/// One artifact of `bytes` (`what` names it: a path, "screenshot", ...).
pub fn check_artifact(op: &str, what: &str, bytes: usize) -> Result<(), String> {
    if bytes > MAX_ARTIFACT_BYTES {
        return Err(format!(
            "{op}: {what} is {bytes} bytes, over the cap of {MAX_ARTIFACT_BYTES} bytes (64 MiB) \
             for one artifact"
        ));
    }
    Ok(())
}

/// A test that holds `used` artifact bytes takes `more`: the new total, or a
/// refusal past [`MAX_TEST_ARTIFACT_BYTES`] (or past [`MAX_ARTIFACT_BYTES`] for
/// the one artifact).
pub fn add_test_artifact_bytes(op: &str, used: u64, more: usize) -> Result<u64, String> {
    check_artifact(op, "the answer's image", more)?;
    let total = used.saturating_add(more as u64);
    if total > MAX_TEST_ARTIFACT_BYTES {
        return Err(format!(
            "{op}: the answer's image of {more} bytes brings the test's artifacts to {total} \
             bytes, over the cap of {MAX_TEST_ARTIFACT_BYTES} bytes (256 MiB) for one test"
        ));
    }
    Ok(total)
}

/// A frame snapshot of `more` bytes named `name`, in a window that keeps
/// `count` other snapshots of `bytes` together.
pub fn check_frame_snapshot(
    op: &str,
    name: &str,
    count: usize,
    bytes: u64,
    more: usize,
) -> Result<(), String> {
    check_artifact(op, &format!("snapshot '{name}'"), more)?;
    if count >= MAX_FRAME_SNAPSHOTS {
        return Err(format!(
            "{op}: snapshot '{name}' would be number {}, over the cap of {MAX_FRAME_SNAPSHOTS} \
             named snapshots in one window",
            count + 1
        ));
    }
    let total = bytes.saturating_add(more as u64);
    if total > MAX_TEST_ARTIFACT_BYTES {
        return Err(format!(
            "{op}: snapshot '{name}' brings the window's snapshots to {total} bytes, over the cap \
             of {MAX_TEST_ARTIFACT_BYTES} bytes (256 MiB)"
        ));
    }
    Ok(())
}

/// How much text and how many values a JSON value holds.
#[derive(Default)]
struct JsonSize {
    string_bytes: usize,
    values: usize,
}

impl JsonSize {
    const fn add_str(&mut self, s: &str) {
        self.string_bytes = self.string_bytes.saturating_add(s.len());
    }

    fn add(&mut self, value: &Value) {
        self.values = self.values.saturating_add(1);
        match value {
            Value::String(s) => self.add_str(s),
            Value::Array(items) => items.iter().for_each(|item| self.add(item)),
            Value::Object(fields) => {
                for (key, item) in fields {
                    self.add_str(key);
                    self.add(item);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    /// Refused once the step is past a cap; `field` is the field that took it there.
    fn check(&self, op: &str, field: &str) -> Result<(), String> {
        if self.string_bytes > MAX_STEP_STRING_BYTES {
            return Err(format!(
                "{op}: '{field}' brings the step's text to {} bytes, over the cap of \
                 {MAX_STEP_STRING_BYTES} bytes (1 MiB)",
                self.string_bytes
            ));
        }
        if self.values > MAX_STEP_JSON_VALUES {
            return Err(format!(
                "{op}: '{field}' brings the step to {} JSON values, over the cap of \
                 {MAX_STEP_JSON_VALUES}",
                self.values
            ));
        }
        Ok(())
    }
}
