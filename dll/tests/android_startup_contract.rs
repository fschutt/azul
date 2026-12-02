//! Source-level contract tests for the Java side of Android cold startup (`AzulActivity.java`,
//! `NativeTextBridge.java`), complementing `dll/tests/android_startup_engine_contract.rs`.
//!
//! Because a `NativeActivity` takes the surface itself, the system hides the starting window
//! immediately unless first draw is held until the engine renders its first frame and insets
//! are captured during the initial traversal.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_startup_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Java source without its comments (line comments and `/* */` blocks: a doc comment names what the code does not use).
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


/// Verify `AzulActivity` holds the first frame via `OnPreDrawListener` (with `FIRST_DRAW_HOLD_MS`
/// timeout) until the engine signals `firstFramePresented`, avoiding `setOnExitAnimationListener`
/// splash-hold regressions and black frames while the initial layout runs.
#[test]
fn the_windows_first_draw_is_held_until_the_first_picture_and_never_trapped() {
    let java = java_code("scripts/android/AzulActivity.java");
    let create = body(&java, "protected void onCreate(Bundle savedInstanceState)");
    let sup = create.find("super.onCreate(savedInstanceState);").expect("NativeActivity makes the content view and takes the surface");
    let hold_call = create.find("holdFirstDraw();").expect("onCreate installs the hold");
    assert!(sup < hold_call, "the hold is installed after the window's content exists, before its first traversal");

    let hold = body(&java, "private void holdFirstDraw()");
    assert!(hold.contains("getViewTreeObserver().addOnPreDrawListener("), "the first draw is held by a pre-draw listener");
    let listener = body(hold, "public boolean onPreDraw()");
    assert!(
        listener.contains("if (!engineSaidSo && SystemClock.uptimeMillis() < deadline) {") && listener.contains("return false;"),
        "the draw is cancelled until the engine's first picture or the deadline"
    );
    assert!(listener.contains("removeOnPreDrawListener(this)") && listener.contains("return true;"), "and let through, once");
    assert!(listener.contains("the engine never said so"), "a draw let through at the limit says so in the log");
    assert!(java.contains("private static final long FIRST_DRAW_HOLD_MS = 4000;"), "the limit: the window must never stay away for good");

    // Activity-scoped flag so a second activity never skips the first-draw hold.
    assert!(java.contains("private boolean firstFrameShown;"), "the flag is a field of the activity");
    assert!(!java.contains("static boolean firstFrameShown"), "not a field of the process: a second activity of a process would not be held");
    assert!(!hold.contains("if (firstFrameShown) {"), "no activity is let through because an earlier one showed its picture");
    let first = body(&java, "public static void firstFramePresented(final android.app.Activity activity)");
    assert!(first.contains("activity instanceof AzulActivity"), "the activity the engine names is the one whose flag is set");
    assert!(first.contains("azul.runOnUiThread(() -> azul.firstFrameShown = true)"), "the engine's word reaches that activity's flag on the UI thread");

    for gone in ["SPLASH_HOLD_MS", "removeSplash", "holdStartingWindow"] {
        assert!(!java.contains(gone), "AzulActivity still has `{gone}`: the hold that held a copy of the starting window nobody draws");
    }

    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let signal = body(&shell, "fnsignal_first_frame(){");
    assert!(signal.contains("\"firstFramePresented\"") && signal.contains("\"com/azul/app/AzulActivity\""));
    let once = body(&shell, "pub(super)fnfirst_frame_posted(&mutself){");
    assert!(once.contains("ifself.first_frame_signalled{return;}"), "once per window");
    let cpu = shell.find(".mark_first_present(").expect("the CPU path marks its first present");
    assert!(shell[cpu..].contains("window.first_frame_posted();"), "the CPU path tells the activity after its first post");
    let gpu = rust_code("dll/src/desktop/shell2/android/gpu.rs");
    assert!(
        gpu.contains("ifself.backend==RenderBackend::Gpu{self.first_frame_posted();}"),
        "the GPU path tells it too, while it is still the GPU path"
    );
}

/// Verify `NativeTextBridge.installEarlyInsetsListener` runs in `onCreate` before the first
/// traversal so initial window insets (status/nav bars, cutouts) are captured and available
/// via `insetsSnapshot()` before first layout.
#[test]
fn the_windows_first_insets_are_kept_by_a_listener_installed_in_on_create() {
    let java = java_code("scripts/android/AzulActivity.java");
    let create = body(&java, "protected void onCreate(Bundle savedInstanceState)");
    assert!(create.contains("NativeTextBridge.installEarlyInsetsListener(this);"), "onCreate installs the listener that sees the first dispatch");
    assert!(
        create.find("super.onCreate(savedInstanceState);").unwrap() < create.find("NativeTextBridge.installEarlyInsetsListener(this);").unwrap(),
        "after the window's decor exists"
    );
    let bridge = java_code("scripts/android/NativeTextBridge.java");
    let early = body(&bridge, "public static void installEarlyInsetsListener(final Activity activity)");
    assert!(early.contains("root.setOnApplyWindowInsetsListener((v, insets) -> {") && early.contains("rememberInsets(activity, v, insets);"));
    let remember = body(&bridge, "private static void rememberInsets(");
    assert!(remember.contains("lastInsets = values;") && remember.contains("lastFeatures = features;"), "what the first dispatch gave is kept");
    let snapshot = body(&bridge, "public static int[] insetsSnapshot()");
    assert!(snapshot.contains("if (insets == null) {") && snapshot.contains("return null;"), "no dispatch yet: no snapshot, not zeros");
    // a late attach hands the engine what the window has been given so far
    let late = body(&bridge, "public static void installInsetsListener(final Activity activity, final long nativePtr)");
    assert!(late.contains("insetsTarget = nativePtr;") && late.contains("nativeOnWindowInsets(nativePtr, insets[0]"), "a late attach forwards what was kept");
}

/// Verify `installEarlyInsetsListener` clears stale `lastInsets`, `lastFeatures`, and
/// `insetsTarget` before attaching a listener for a recreated activity window.
#[test]
fn a_window_made_again_starts_with_no_insets_of_the_one_before() {
    let bridge = java_code("scripts/android/NativeTextBridge.java");
    let early = body(&bridge, "public static void installEarlyInsetsListener(final Activity activity)");
    let listener = early.find("root.setOnApplyWindowInsetsListener(").expect("the listener");
    for (reset, what) in [("lastInsets = null;", "the insets"), ("lastFeatures = null;", "the display features"), ("insetsTarget = 0L;", "the engine they are forwarded to")] {
        let at = early.find(reset).unwrap_or_else(|| panic!("a new window forgets {what}: `{reset}` is missing"));
        assert!(at < listener, "{what} are forgotten before the new window's listener can keep its own");
    }
}

/// Verify Android 12+ (`Splash31`) installs a non-delayed exit listener that immediately
/// removes the starting window copy so night-mode launches transition in a single frame.
#[test]
fn the_starting_window_goes_in_one_frame_when_the_window_draws() {
    let java = java_code("scripts/android/AzulActivity.java");
    let create = body(&java, "protected void onCreate(Bundle savedInstanceState)");
    let hold = create.find("holdFirstDraw();").expect("the first draw is held");
    let cut = create
        .find("if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {Splash31.cut(this);}")
        .or_else(|| create.find("Splash31.cut(this);"))
        .expect("onCreate sets the exit listener, on Android 12 and later");
    assert!(hold < cut, "after the hold is in place");
    assert!(create[..cut].contains("VERSION_CODES.S"), "only where the API exists");
    let listener = body(&java, "private static final class Splash31");
    assert!(
        listener.contains("activity.getSplashScreen().setOnExitAnimationListener(view -> view.remove());"),
        "the copy of the starting window is removed the moment the system hands it over: {listener}"
    );
    assert!(!listener.contains("postDelayed") && !listener.contains("Handler") && !listener.contains("static Runnable"), "no timer, nothing kept for later");
    assert!(listener.contains("catch (RuntimeException"), "a system that refuses leaves its own exit, not a crash");
}
