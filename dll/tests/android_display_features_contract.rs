//! Contract test pinning the `NativeTextBridge.featuresArray` integer layout against `android_core/display.rs`
//! and ensuring only public Android APIs are used.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_display_features_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Java source without its comments (line comments and `/* */` blocks: the doc comment names the hidden API it does not use).
fn java_code(rel: &str) -> String {
    let mut text = read(rel);
    while let Some(start) = text.find("/*") {
        let end = text[start..].find("*/").map(|e| start + e + 2).expect("an unterminated block comment");
        text.replace_range(start..end, "");
    }
    text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

fn body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src.find(signature).unwrap_or_else(|| panic!("no `{signature}`"));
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

/// Verifies `featuresArray` uses version 1 layout (`[version, count, cutouts..., 4 corners TL/TR/BR/BL,
/// status bar, nav bar, fingerprint]`) and forwards updates on every insets dispatch.
#[test]
fn the_array_of_the_java_bridge_is_the_layout_the_rust_decoder_reads() {
    let java = java_code("scripts/android/NativeTextBridge.java");
    let dispatch = body(&java, "private static int[] featuresArray(");
    assert!(dispatch.contains("new int[2 + 4 * count + 4 + 6 + 6 + 1]"), "version + count, 4 per cutout, 4 corners, two bars of 6, the sensor");
    let order = [
        "flat[at++] = 1;",
        "flat[at++] = count;",
        "RoundedCorner.POSITION_TOP_LEFT",
        "RoundedCorner.POSITION_TOP_RIGHT",
        "RoundedCorner.POSITION_BOTTOM_RIGHT",
        "RoundedCorner.POSITION_BOTTOM_LEFT",
        "at = putBar(flat, at, statusHeight > 0,",
        "at = putBar(flat, at, true, 0, height - navBottom,",
        "flat[at] = fingerprint ? 0 : -1;",
        "return flat;",
    ];
    let mut from = 0;
    for needle in order {
        let at = dispatch[from..].find(needle).unwrap_or_else(|| panic!("`{needle}` is missing or out of order"));
        from += at + needle.len();
    }
    let put = body(&java, "private static int putBar(");
    // present, left, top, right, bottom, visible: the six of a bar in `display.rs`
    let fields = ["present ? 1 : 0", "= left;", "= top;", "= right;", "= bottom;", "visible ? 1 : 0"];
    let mut from = 0;
    for needle in fields {
        from += put[from..].find(needle).unwrap_or_else(|| panic!("putBar: `{needle}`")) + needle.len();
    }
    assert!(java.contains("private static native void nativeOnDisplayFeatures(long nativePtr, int[] flat);"));
    // the features are kept and forwarded with every insets dispatch (a rotation moves the cutout to another edge), the first one included
    for listener in ["root.setOnApplyWindowInsetsListener((v, insets) -> {"] {
        assert!(body(&java, listener).contains("rememberInsets(activity, v, insets);"), "the window's insets listener hands every dispatch to rememberInsets");
    }
    let remember = body(&java, "private static void rememberInsets(");
    assert!(remember.contains("featuresArray(activity, root, insets)"), "the features are built from the insets of the same dispatch");
    assert!(remember.contains("nativeOnDisplayFeatures(target, features);"), "and forwarded to the engine's bridge when it has one");
}

/// Verifies fingerprint presence uses `PackageManager.FEATURE_FINGERPRINT` without reflection or hidden APIs.
#[test]
fn the_fingerprint_sensor_is_told_by_the_public_api_only() {
    let java = java_code("scripts/android/NativeTextBridge.java");
    for forbidden in ["getDeclaredMethod", "Class.forName", "FingerprintSensorProperties", "getSensorLocation"] {
        assert!(!java.contains(forbidden), "NativeTextBridge uses `{forbidden}`: hidden API, no reflection");
    }
    let dispatch = body(&java, "private static int[] featuresArray(");
    assert!(dispatch.contains("PackageManager.FEATURE_FINGERPRINT"));
    assert!(dispatch.contains("catch (RuntimeException e)"), "a refused call must not end the insets dispatch");
}
