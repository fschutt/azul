//! Source-level contract of the first picture and the window's insets (ledger WPS-3): the starting window stays, bounded, for a first
//! picture that was laid out without the window's final insets, and goes with the first picture that has them.
//!
//! The pure decision is tested in `shell2/android_core/first_picture_test.rs`; this file pins what joins it to the activity and to
//! the engine's layout, like `android_startup_contract.rs`.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_first_picture_insets_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Java source without its comments (line comments and `/* */` blocks).
fn java_code(rel: &str) -> String {
    let mut text = read(rel);
    while let Some(start) = text.find("/*") {
        let end = text[start..].find("*/").map(|e| start + e + 2).expect("an unterminated block comment");
        text.replace_range(start..end, "");
    }
    text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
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

/// The window's first draw waits for the insets of the first picture only when the engine said they were missing, and only for a bounded
/// time after it saw the picture; the engine's two words reach the activity's flag on the UI thread, in the order they were told.
#[test]
fn the_first_draw_waits_bounded_for_the_insets_the_first_picture_lacked() {
    let java = java_code("scripts/android/AzulActivity.java");
    assert!(java.contains("private static final long INSETS_WAIT_MS = 800;"), "the wait has a limit: insets that never become final must not hold the window for good");
    assert!(java.contains("private boolean insetsMissing;"), "the flag is a field of the activity, like the hold's");
    assert!(!java.contains("static boolean insetsMissing"), "not a field of the process");

    let hold = body(&java, "private void holdFirstDraw()");
    let listener = body(hold, "public boolean onPreDraw()");
    let wait = listener.find("engineSaidSo && insetsMissing").expect("only a picture the engine said lacked its insets is waited for");
    let limit = listener.find("firstPictureSeenAt + INSETS_WAIT_MS").expect("the wait ends INSETS_WAIT_MS after the hold saw the picture");
    let go = listener.find("firstFrameShown = true;").expect("the draw goes ahead");
    assert!(wait < go && limit < go, "the wait is decided before the draw is let through");
    assert!(
        listener.contains("if (!engineSaidSo && SystemClock.uptimeMillis() < deadline) {"),
        "the hold's own limit (an engine that never says anything) is untouched"
    );

    // The limit follows the engine's word: 4 s for an engine that says nothing, ENGINE_HOLD_MS for one that said it runs, none for one that failed.
    assert!(java.contains("private static final long ENGINE_HOLD_MS = 15000;"), "an engine at work on a slow phone is held for longer than 4 s, bounded");
    assert!(
        listener.contains("final long deadline = pictureFailed ? 0 : started + (engineStarted ? ENGINE_HOLD_MS : FIRST_DRAW_HOLD_MS);"),
        "the limit is read at every draw from what the engine has said"
    );
    for word in ["engineStarted", "firstPictureFailed"] {
        let m = body(&java, &format!("public static void {word}(final android.app.Activity activity)"));
        assert!(m.contains("activity instanceof AzulActivity") && m.contains("azul.runOnUiThread("), "{word} reaches the activity's flag on the UI thread");
    }

    let missing = body(&java, "public static void insetsMissing(final android.app.Activity activity)");
    assert!(missing.contains("activity instanceof AzulActivity") && missing.contains("azul.runOnUiThread(() -> azul.insetsMissing = true)"));
    let fin = body(&java, "public static void insetsFinal(final android.app.Activity activity)");
    assert!(fin.contains("activity instanceof AzulActivity") && fin.contains("azul.runOnUiThread(() -> azul.insetsMissing = false)"));
}

/// The engine tells the activity that the first picture lacked its insets BEFORE it announces the picture, tells that a picture has them
/// when one is posted (and at the end of a turn of the loop on the CPU path), and decides it from the layout the picture shows.
#[test]
fn the_engine_tells_the_activity_what_the_first_picture_has_of_the_insets() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let tell = body(&shell, "fntell_activity(method:&str){");
    assert!(tell.contains("\"com/azul/app/AzulActivity\"") && tell.contains("\"(Landroid/app/Activity;)V\""), "one static of the activity, with the activity");
    assert!(tell.contains("LocalFrame::push("), "a JNI scope that releases its local references");
    let java = java_code("scripts/android/AzulActivity.java");
    for method in ["insetsMissing", "insetsFinal", "engineStarted", "firstPictureFailed"] {
        assert!(java.contains(&format!("public static void {method}(final android.app.Activity activity)")), "{method} is a static of the activity");
        assert!(shell.contains(&format!("tell_activity(\"{method}\")")), "the engine tells {method}");
    }

    let posted = body(&shell, "pub(super)fnfirst_frame_posted(&mutself){");
    let missing = posted.find("self.first_picture.first_posted(self.picture_is_final())").expect("the first picture is told with whether its layout had the final insets");
    let announce = posted.find("signal_first_frame();").expect("the first picture is announced");
    assert!(missing < announce, "told missing BEFORE the picture: the activity's UI thread runs them in this order");
    assert!(posted.contains("self.settle_first_picture();"), "a posted picture that has the insets lets the starting window go");
    assert!(
        !posted.contains("regeneration_pending"),
        "the relayout the loop raises after the first picture (E76) is no reason to keep the starting window"
    );

    let layout = body(&shell, "pubfnregenerate_layout_inner(");
    let retired = layout.find("self.common.clear_regeneration_unless_reraised(regen_epoch_seen);").expect("the pass retires its request");
    let made = layout.find("self.first_picture.layout_made();").expect("the insets and features the layout was made with are kept");
    assert!(retired < made, "kept only when the pass succeeded");

    let apply = body(&shell, "fnapply_insets(window:&mutAndroidWindow,px:[i32;5]){");
    assert!(apply.contains("window.first_picture.insets_arrived(px);"), "a dispatch of the insets is known to the engine");
    let features = body(&shell, "fnapply_display_features(window:&mutAndroidWindow,flat:&[i32]){");
    assert!(features.contains("window.first_picture.features_arrived(flat);"), "the features of the latest dispatch say whether the app's request is in the insets");

    assert!(
        shell.contains("ifwindow.backend!=RenderBackend::Gpu{window.settle_first_picture();}"),
        "the CPU path tells at the end of the turn that presented; the GPU path tells when its frame is presented (`first_frame_posted`)"
    );
}
