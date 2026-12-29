//! The Java side is compiled into the APK and never on the computer that runs the tests, so what it does with a password is
//! read here from its source.

use super::{published, SET_CLIPBOARD_SIGNATURE};
use crate::desktop::shell2::common::clipboard::Published;

const JAVA: &str = include_str!("../../../../../scripts/android/NativeTextBridge.java");

/// The body of `setClipboard`.
fn set_clipboard() -> &'static str {
    let start = JAVA
        .find("public static int setClipboard(")
        .expect("the bridge has setClipboard");
    let body = &JAVA[start..];
    &body[..body.find("\n    }\n").expect("the end of setClipboard")]
}

/// The number that the Java side calls `name`.
fn java_answer(name: &str) -> i32 {
    let line = format!("private static final int {name} = ");
    let rest = JAVA
        .split_once(line.as_str())
        .unwrap_or_else(|| panic!("{name} is not in the bridge"))
        .1;
    rest.split(';')
        .next()
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("{name} is no number"))
}

/// Without this key Android shows the password in the preview after the copy, and the keyboard keeps it in its list.
#[test]
fn a_copied_password_carries_the_key_that_keyboards_honour_before_it_is_on_the_clipboard() {
    let body = set_clipboard();
    let mark = body
        .find("putBoolean(\"android.content.extra.IS_SENSITIVE\", true)")
        .expect("the key of ClipDescription.EXTRA_IS_SENSITIVE");
    let set = body
        .find("setExtras(extras)")
        .expect("the key is put on the clip");
    let publish = body
        .find("cm.setPrimaryClip(clip)")
        .expect("the clip is published");
    assert!(
        mark < set && set < publish,
        "a mark that comes after the copy is seen by no keyboard"
    );
}

#[test]
fn both_sides_mean_the_same_by_an_answer() {
    assert_eq!(published(java_answer("CLIP_DONE")), Published::Done);
    assert_eq!(published(java_answer("CLIP_UNMARKED")), Published::Unmarked);
    assert_eq!(
        published(java_answer("CLIP_NOT_KNOWN")),
        Published::NotKnown
    );
    assert_eq!(published(java_answer("CLIP_REFUSED")), Published::Refused);
    // An answer from a newer bridge is no reason to delete the text of a cut.
    assert_eq!(published(7), Published::Refused);
}

/// The clipboard service drops a copy that a rule of the phone forbids, and `setPrimaryClip` returns as if it had worked. So the
/// bridge asks before and after which clip is there. It must not read the clip for that: when the copy was dropped it is the one
/// of another app, and Android tells the person that this app has pasted it.
#[test]
fn a_copy_that_android_dropped_is_refused_without_reading_what_another_app_copied() {
    let body = set_clipboard();
    let at = |what: &str| {
        body.find(what)
            .unwrap_or_else(|| panic!("setClipboard has no `{what}`"))
    };
    let before = at("Long before = primaryClipTime(cm);");
    let publish = at("cm.setPrimaryClip(clip);");
    let after = at("Long after = primaryClipTime(cm);");
    let compare =
        at("if (after != null && after.equals(before)) {\n                return CLIP_REFUSED;");
    assert!(before < publish && publish < after && after < compare);

    let start = JAVA
        .find("private static Long primaryClipTime(")
        .expect("the bridge asks when the clip was put there");
    let time = &JAVA[start..];
    let time = &time[..time.find("\n    }\n").expect("the end of primaryClipTime")];
    assert!(time.contains("getPrimaryClipDescription()"));
    for reads in ["getPrimaryClip()", "getText(", "coerceToText("] {
        assert!(
            !body.contains(reads) && !time.contains(reads),
            "`{reads}` reads the clip"
        );
    }
}

/// A call with another signature than the method has throws, and nothing at all would be copied.
#[test]
fn the_call_names_the_parameters_that_the_method_has() {
    assert!(set_clipboard().starts_with(
        "public static int setClipboard(Activity activity, String text, String html, boolean secret)"
    ));
    assert_eq!(
        SET_CLIPBOARD_SIGNATURE,
        "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Z)I"
    );
}
