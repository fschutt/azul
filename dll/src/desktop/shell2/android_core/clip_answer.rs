//! What `NativeTextBridge.setClipboard` answers, and how it is called.

use crate::desktop::shell2::common::clipboard::Published;

/// `int setClipboard(Activity, String text, String htmlOrNull, boolean secret)`.
pub const SET_CLIPBOARD_SIGNATURE: &str =
    "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Z)I";

/// The `CLIP_...` numbers of the Java side.
const DONE: i32 = 1;
const UNMARKED: i32 = 2;
const NOT_KNOWN: i32 = 3;

/// The answer as every system gives it. A number that the Java side does not have is no copy: a cut keeps its text.
pub const fn published(answer: i32) -> Published {
    match answer {
        DONE => Published::Done,
        UNMARKED => Published::Unmarked,
        NOT_KNOWN => Published::NotKnown,
        _ => Published::Refused,
    }
}

#[cfg(test)]
#[path = "clip_answer_test.rs"]
mod clip_answer_test;
