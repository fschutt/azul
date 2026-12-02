//! Source-level contract tests for `AzulActivity.java` and `AndroidManifest.xml` lifecycle behavior:
//!
//! - Process termination on `onDestroy`: `libazul` hands window options to `android_main` once per
//!   process, so a second activity in the same process cannot reinitialize.
//! - Manifest `android:configChanges`: must cover all config changes (including `screenSize`,
//!   `smallestScreenSize`, `fontScale`) so settings changes do not restart the activity.
//! - Bridge attachment waits until `android_main` publishes its object rather than a focus event.
//! - Sensors pause/resume with the activity and stop only in `onDestroy`.
//! - No automatic media session unless requested via `AppConfig::expose_system_media_controls`.
//!
//! Run: `CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_activity_lifecycle_contract.rs -o /tmp/t && /tmp/t`

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Java source without its comments.
fn java_code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The body of a Java method of `src` starting at `signature` (up to its matching brace).
fn method_body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src
        .find(signature)
        .unwrap_or_else(|| panic!("no `{signature}` in AzulActivity.java"));
    let open = start + src[start..].find('{').unwrap();
    let mut depth = 0;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[open..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces after `{signature}`");
}

#[test]
fn the_process_ends_with_the_activity() {
    let src = java_code("scripts/android/AzulActivity.java");
    let body = method_body(&src, "protected void onDestroy()");
    let super_at = body.find("super.onDestroy()").expect("onDestroy calls super");
    let kill_at = body
        .find("Process.killProcess(")
        .expect("onDestroy must end the process: a second activity in it cannot run (the options are stashed once)");
    assert!(kill_at > super_at, "the process ends AFTER super.onDestroy() returned (the native side has finished)");
}

#[test]
fn the_manifest_lists_every_configuration_change_the_app_handles() {
    let manifest = read("scripts/android/AndroidManifest.xml");
    let at = manifest.find("android:configChanges=\"").expect("the activity declares configChanges");
    let list = manifest[at + 23..].split('"').next().unwrap();
    for needed in [
        "orientation",
        "screenSize",
        "smallestScreenSize",
        "screenLayout",
        "keyboard",
        "keyboardHidden",
        "navigation",
        "density",
        "uiMode",
        "locale",
        "layoutDirection",
        "fontScale",
        "colorMode",
        // "Bold text" (API 31) and the grammatical gender (API 34) are configuration changes too: all 18
        // values of `attr/configChanges` in android-34 are listed, so no setting restarts the activity.
        "fontWeightAdjustment",
        "grammaticalGender",
    ] {
        assert!(
            list.split('|').any(|v| v == needed),
            "android:configChanges lacks `{needed}`: the system would restart the activity and a native app cannot restart in its process"
        );
    }
}

#[test]
fn the_bridges_attach_when_the_native_side_is_ready_not_at_the_next_focus_event() {
    let src = java_code("scripts/android/AzulActivity.java");
    let attach = method_body(&src, "private void attachBridges(");
    assert!(
        attach.contains("postDelayed("),
        "attachBridges must ask again until android_main has published its object"
    );
    let focus = method_body(&src, "public void onWindowFocusChanged(");
    assert!(focus.contains("attachBridges("), "the focus event starts the attach");
}

#[test]
fn sensors_are_paused_and_resumed_with_the_activity_and_stopped_for_good_only_at_the_end() {
    let src = java_code("scripts/android/AzulActivity.java");
    assert!(method_body(&src, "protected void onPause()").contains("AzulSensors.pause("));
    assert!(method_body(&src, "protected void onResume()").contains("AzulSensors.resume("));
    assert!(!method_body(&src, "protected void onPause()").contains("AzulSensors.stop("), "stop forgets what the app asked for");
    assert!(method_body(&src, "protected void onDestroy()").contains("AzulSensors.stop("));
    let sensors = java_code("scripts/android/AzulSensors.java");
    assert!(sensors.contains("wanted"), "the sensors remember that the app asked for readings");
}

#[test]
fn the_activity_does_not_start_the_media_session() {
    let src = java_code("scripts/android/AzulActivity.java");
    assert!(
        !src.contains("AzulMediaSession.start("),
        "an app asks for a media session (AppConfig::expose_system_media_controls); the activity must not claim one for every app"
    );
}

/// Hardware keyboard characters (and `adb shell input text`) bypass the IME and native input
/// queue; Java reads `KeyEvent.getUnicodeChar()` and forwards it to the shell.
#[test]
fn the_activity_forwards_the_character_of_a_key_nobody_consumed() {
    let src = java_code("scripts/android/AzulActivity.java");
    let body = method_body(&src, "public boolean dispatchKeyEvent(");
    assert!(
        body.contains("NativeTextBridge.keyText("),
        "dispatchKeyEvent must hand the key's character to the shell (a hardware keyboard could not type at all)"
    );
}

/// Verifies that `HOME`, `XDG_*`, and `TMPDIR` are populated from `getFilesDir()` / `getCacheDir()`
/// before `System.loadLibrary` runs (Android lacks them by default, causing `dirs::home_dir()`
/// to return `None` and `std::env::temp_dir()` to point to unwritable `/data/local/tmp`).
#[test]
fn the_apps_private_folders_are_in_the_environment_before_the_library_loads() {
    let src = java_code("scripts/android/AzulActivity.java");
    let on_create = method_body(&src, "protected void onCreate(");
    let prepare_at = on_create.find("prepareAppDirs()").expect("onCreate prepares the app's folders");
    let load_at = on_create.find("System.loadLibrary(").expect("onCreate loads the library");
    assert!(prepare_at < load_at, "the folders are set BEFORE System.loadLibrary (the constructor runs inside it)");
    let prepare = method_body(&src, "private void prepareAppDirs()");
    for var in ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "TMPDIR"] {
        assert!(prepare.contains(&format!("\"{var}\"")), "{var} must be set from the app's private folders");
    }
    assert!(prepare.contains("getFilesDir()") && prepare.contains("getCacheDir()"));
}

/// Verifies that `MainEvent::Resume` requests a full redraw and re-render because the surface
/// buffer may be discarded while backgrounded without `RedrawNeeded` being emitted.
///
/// Mutation guard: making `Resume` a no-op leaves the window black after returning from home.
#[test]
fn resuming_posts_the_frame_the_shell_holds_once_whole() {
    let src = read("dll/src/desktop/shell2/android/mod.rs");
    let at = src.find("MainEvent::Resume { .. } =>").expect("the shell handles Resume");
    let arm = method_body(&src[at..], "=>");
    assert!(arm.contains("present.redraw_needed()"), "Resume must post the held frame whole: {arm}");
    assert!(arm.contains("needs_rerender = true"), "and ask for the frame to be made again: {arm}");
}

/// Verifies that repaint-only frames (e.g., scrolling) mark the accessibility snapshot dirty via
/// `note_repaint` and rebuild it once repaints settle via `refresh_accessibility_tree`.
///
/// Mutation guard: omitting `note_repaint` leaves uiautomator bounds stale after scrolling.
#[test]
fn the_accessibility_snapshot_is_rebuilt_after_the_repaints_of_a_scroll_settle() {
    // the code without its comments and without whitespace: the calls are broken over lines
    let src: String = read("dll/src/desktop/shell2/android/mod.rs")
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let repaint = src.find("FrameWork::Repaint=>").expect("the loop's repaint arm");
    let arm = &src[repaint..repaint + src[repaint..].find("}}").expect("the end of the arm")];
    assert!(
        arm.contains("a11y_scroll.note_repaint("),
        "a repaint-only frame must note that the accessibility snapshot is behind"
    );
    let due = src.find("a11y_scroll.is_due(").expect("the loop asks whether the snapshot is due");
    let refresh = src[due..].find("refresh_accessibility_tree()").expect("and rebuilds it");
    assert!(refresh < 120, "the rebuild follows the due check");
    assert!(
        src.contains("a11y_scroll.note_rebuilt()"),
        "a published snapshot settles what the repaints owed (otherwise it is rebuilt again and again)"
    );
}
