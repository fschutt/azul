//! Source-level contract tests for Android cold-start behavior in `dll/src/desktop/shell2/android/mod.rs`.
//!
//! Because `NativeActivity` uses `Window.takeSurface`, Android dismisses its starting window immediately;
//! these tests verify bar colors, early insets, dark mode, and the initial accessibility tree are ready
//! before the first draw (Java side: `dll/tests/android_startup_contract.rs`).
//!
//! `CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_startup_engine_contract.rs -o /tmp/t && /tmp/t`

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Rust source without its line comments and without whitespace (rustfmt breaks the calls over lines).
fn rust_code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// The body of a method or function of `src` starting at `signature` (up to its matching brace).
fn body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src.find(signature).unwrap_or_else(|| panic!("no `{signature}` in the source"));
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


/// Verifies that `set_system_bars_appearance` runs before `window.first_frame_posted()` so system
/// bar icon colors match the first presented frame.
#[test]
fn the_bars_are_told_before_the_window_may_draw() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let render = body(&shell, "fnrender_frame(window:&mutAndroidWindow)->Result<(),WindowError>{");
    let bars = render.find("set_system_bars_appearance(status_light,navigation_light);").expect("the bars are told after a present");
    let first = render.find("window.first_frame_posted();").expect("the first picture is announced");
    assert!(bars < first, "the bars first, then the first picture");
}

/// Verifies that `apply_early_insets` applies surface insets from `NativeTextBridge.insetsSnapshot`
/// after sizing the surface and before requesting the first layout.
#[test]
fn the_windows_first_insets_are_applied_before_the_first_layout() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let arm = shell.find("MainEvent::InitWindow{..}=>{").expect("the surface-created arm") + "MainEvent::InitWindow{..}".len();
    let init = body(&shell[arm..], "=>");
    let size = init.find("apply_surface_size(window,(logical_w,logical_h));").expect("the surface's size is applied");
    let insets = init.find("apply_early_insets(window);").expect("the first insets are applied at the surface");
    let layout = init.find("window.common.request_regeneration(reason)").expect("the layout is requested");
    assert!(size < insets && insets < layout, "the insets are applied after the size and before the layout is requested");
    let asks = body(&shell, "fnearly_insets()->Option<Vec<i32>>{");
    assert!(asks.contains("\"com/azul/text/NativeTextBridge\"") && asks.contains("\"insetsSnapshot\""), "the engine asks Java through JNI");
}

/// Verifies that `android_main` reads `ui_mode_night()` into `config.system_style.mode` before
/// creating `AndroidWindow` so the first frame uses the device's dark/light mode.
#[test]
fn the_phones_night_mode_is_the_windows_from_its_first_picture() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let main = body(&shell, "pubfnandroid_main(app:AndroidApp){");
    let night = main.find("ifletSome(mode)=night_mode_of(&app){config.system_style.mode=mode;}").expect("the phone's mode goes into the style");
    let window = main.find("AndroidWindow::new(").expect("the window is made");
    assert!(night < window, "the style carries the mode before the window takes it");
    let of = body(&shell, "fnnight_mode_of(app:&AndroidApp)->Option<azul_core::window::DarkLightMode>{");
    assert!(of.contains("app.config().ui_mode_night()"), "from the activity's configuration");
    assert!(of.contains("UiModeNight::Yes=>Some(azul_core::window::DarkLightMode::Dark)"));
    assert!(of.contains("UiModeNight::No=>Some(azul_core::window::DarkLightMode::Light)"));
}

/// Verifies that the first layout pass publishes the accessibility tree before clearing regeneration,
/// rather than deferring it past the first frame.
#[test]
fn the_first_accessibility_tree_is_published_by_the_layout_that_makes_the_first_picture() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    assert!(!shell.contains("a11y_first_owed"), "no tree is owed to a later iteration of the loop");
    let layout = body(&shell, "pubfnregenerate_layout_inner(");
    let publish = layout.find("#[cfg(feature=\"a11y\")]self.refresh_accessibility_tree();").expect("the layout pass publishes its tree");
    assert!(
        !layout[publish..].starts_with("#[cfg(feature=\"a11y\")]{") && !layout.contains("first_frame_signalled"),
        "whether or not a picture is out"
    );
    assert!(publish < layout.find("self.common.clear_regeneration_unless_reraised").expect("the pass retires its request"));
}

/// Verifies that `apply_insets` returns early without requesting layout when incoming insets match
/// the current layout's `safe_area_insets` and `inset_px`.
#[test]
fn insets_the_layout_already_has_are_no_layout_pass() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let apply = body(&shell, "fnapply_insets(window:&mutAndroidWindow,px:[i32;5]){");
    let same = apply
        .find("ifwindow.inset_px==px&&window.common.layout_window.as_ref().is_some_and(|lw|lw.safe_area_insets==insets){return;}")
        .expect("insets that equal the ones the layout has return before anything is asked for");
    let asks = apply.find("request_regeneration(RelayoutReason::RefreshDom)").expect("a change of the insets is a pass");
    assert!(same < asks, "the equality is decided before the regeneration is requested");
    let early = body(&shell, "fnapply_early_insets(window:&mutAndroidWindow){");
    assert!(
        early.contains("request_regeneration(RelayoutReason::Initial)"),
        "the first layout keeps the reason `Initial` the app's layout callback reads: a change of the insets or of the display features raises its own reason over it"
    );
}

/// Verifies that `apply_early_insets` polls `insetsSnapshot` (up to 16 x 5 ms = 80 ms) until
/// requested system bar or cutout changes appear in display features before falling back.
#[test]
fn an_app_that_asks_for_the_bars_to_change_gets_the_snapshot_that_shows_the_request_done() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let arm = shell.find("MainEvent::InitWindow{..}=>{").expect("the surface-created arm") + "MainEvent::InitWindow{..}".len();
    let init = body(&shell[arm..], "=>");
    let apply_at = init.find("apply_early_insets(window);").expect("the snapshot is applied at the surface");
    let layout = init.find("window.common.request_regeneration(reason)").expect("the layout is requested");
    let request = init[layout..].find("apply_system_bars_if_changed(window);").expect("the request goes to the activity") + layout;
    assert!(apply_at < layout && layout < request, "the snapshot comes before the layout, the request after it as it always did");

    let early = body(&shell, "fnapply_early_insets(window:&mutAndroidWindow){");
    let asks = early
        .find("if!bars_request_moves_insets(decode(features).as_ref(),status_hidden,navigation_hidden,draw_into_cutout){breaksnapshot;}")
        .expect("the snapshot is taken only when it shows the request done");
    let limit = early.find("ifasked_again>=EARLY_INSETS_POLLS{").expect("the asking is bounded");
    let again = early.find("std::thread::sleep(EARLY_INSETS_POLL);").expect("Java is asked again after a pause");
    assert!(asks < limit && limit < again, "done -> the limit -> the pause");
    assert!(early[limit..again].contains("return;"), "past the limit the first layout is made as it always was");
    assert!(shell.contains("constEARLY_INSETS_POLLS:u32=16;") && shell.contains("EARLY_INSETS_POLL:std::time::Duration=std::time::Duration::from_millis(5);"), "80 ms in all");
    assert!(!shell.contains("fnearly_insets_fit_the_request"), "the gate that skipped the snapshot for every such app is gone");
}

/// Verifies that `MainEvent::WindowResized` ignores redundant resize events whose logical size
/// bitwise-matches the current surface size.
#[test]
fn a_resize_that_names_the_size_the_window_has_asks_for_no_layout() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let arm = shell.find("MainEvent::WindowResized{..}=>{").expect("the resized arm") + "MainEvent::WindowResized{..}".len();
    let resized = body(&shell[arm..], "=>");
    let differs = resized.find("letdiffers=surface_size_differs(window,logical);").expect("the size is compared with the window's own");
    let owed = resized.find("ifowed{").expect("the pass is owed only for another size");
    let layout = resized.find("window.common.request_regeneration(reason);").expect("the layout is requested");
    assert!(differs < owed && owed < layout, "the comparison, then the gate, then the layout");
    assert!(resized.contains("None=>true,"), "no surface to compare with: as before");
    let same = body(&shell, "fnsurface_size_differs(window:&AndroidWindow,(logical_w,logical_h):(f32,f32))->bool{");
    assert!(same.contains("now.width.to_bits()!=logical_w.to_bits()||now.height.to_bits()!=logical_h.to_bits()"), "bit for bit");
    let apply = body(&shell, "fnapply_surface_size(window:&mutAndroidWindow,logical:(f32,f32)){");
    assert!(apply.contains("ifsurface_size_differs(window,logical){window.cpu_backend.force_full_repaint=true;}"), "one comparison for both");
}
