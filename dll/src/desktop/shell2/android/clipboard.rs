//! Android clipboard transport via `android.content.ClipboardManager`.
//!
//! Delegates the `ClipboardManager` JNI calls to `NativeTextBridge` (one static call per
//! operation) and tags payloads as [`Platform::Unix`] (`text/plain` and `text/html`).
//!
//! Platform constraints:
//! - Reading is focus-gated on Android 10+ (`getPrimaryClip` returns `null` when unfocused;
//!   Android 12+ shows a system toast).
//! - Binder transactions are size-capped; oversized clips fail in `NativeTextBridge` and
//!   are [`Published::Refused`], so `CutToClipboard` does not delete selected text. So is a clip
//!   that a rule of the phone forbids: `setClipboard` asks afterwards whether another clip is there.

use rich_clipboard::{ClipboardPayload, Platform};

use crate::desktop::shell2::common::clipboard::{ClipboardCopy, Published};
#[cfg(all(target_os = "android", feature = "jni"))]
use crate::{
    desktop::shell2::{
        android_core::clip_answer,
        common::{clipboard::Secrecy, debug_server::LogCategory},
    },
    log_debug,
};

/// `text/plain` -- MIME name mapped to `Flavor::PlainText` under `Platform::Unix`.
const MIME_TEXT: &str = "text/plain";
/// `text/html` -- MIME name mapped to `Flavor::Html`.
const MIME_HTML: &str = "text/html";

/// Read the primary clip as a typed payload.
///
/// `None` for an empty clipboard, an unfocused app (see the module note), or
/// a build without the `jni` feature.
#[cfg(all(target_os = "android", feature = "jni"))]
pub fn read_payload() -> Option<ClipboardPayload> {
    let text = call_string("getClipboardText")?;
    if text.is_empty() {
        return None;
    }
    let mut payload = ClipboardPayload::new(Platform::Unix).with(MIME_TEXT, text.into_bytes());
    // The markup, when the source published a rich clip. Absent for the
    // overwhelmingly common plain-text clip, which is not an error.
    if let Some(html) = call_string("getClipboardHtml").filter(|h| !h.is_empty()) {
        payload = payload.with(MIME_HTML, html.into_bytes());
    }
    Some(payload)
}

/// Puts `copy` on the clipboard as the primary clip.
#[cfg(all(target_os = "android", feature = "jni"))]
pub fn write_copy(copy: &ClipboardCopy) -> Published {
    use rclip_core::Flavor;

    let payload = copy.payload();
    // Plain text is mandatory: clips with only HTML paste empty into plain-text fields.
    let Some(text) = payload
        .get(Flavor::PlainText)
        .and_then(|item| String::from_utf8(item.bytes.clone()).ok())
    else {
        return Published::Refused;
    };
    let html = payload
        .get(Flavor::Html)
        .and_then(|item| String::from_utf8(item.bytes.clone()).ok());
    set_clip(&text, html.as_deref(), copy.secrecy())
}

/// Plain text only -- caret-level paste path.
#[cfg(all(target_os = "android", feature = "jni"))]
pub fn get_clipboard_content() -> Option<String> {
    call_string("getClipboardText").filter(|t| !t.is_empty())
}

/// Whether the clipboard holds anything pasteable.
#[cfg(all(target_os = "android", feature = "jni"))]
#[must_use]
pub fn has_text() -> bool {
    get_clipboard_content().is_some()
}

/// One `String`-returning static call on `NativeTextBridge`.
///
/// Failures (missing JNI context, missing class, or pending exception) log at debug and
/// return `None` rather than crashing mid-paste.
#[cfg(all(target_os = "android", feature = "jni"))]
fn call_string(method: &str) -> Option<String> {
    use jni::JavaVM;

    let vm_ptr = super::java_vm_ptr();
    let activity_ptr = super::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return None;
    }
    let result = (|| -> Result<Option<String>, String> {
        let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }
            .map_err(|e| format!("JavaVM::from_raw: {e:?}"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|e| format!("attach_current_thread: {e:?}"))?;
        // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
        let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
        let activity =
            unsafe { jni::objects::JObject::from_raw(activity_ptr as jni::sys::jobject) };
        let class = crate::desktop::extra::find_app_class(
            &mut env,
            &activity,
            "com/azul/text/NativeTextBridge",
        )
        .ok_or_else(|| "NativeTextBridge not in this APK".to_string())?;
        let value = env
            .call_static_method(
                &class,
                method,
                "(Landroid/app/Activity;)Ljava/lang/String;",
                &[jni::objects::JValue::Object(&activity)],
            )
            .and_then(|v| v.l())
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("call {method}: {e:?}")
            })?;
        if value.is_null() {
            return Ok(None);
        }
        let s: String = env
            .get_string(&jni::objects::JString::from(value))
            .map_err(|e| {
                let _ = env.exception_clear();
                format!("get_string: {e:?}")
            })?
            .into();
        Ok(Some(s))
    })();
    match result {
        Ok(v) => v,
        Err(e) => {
            log_debug!(LogCategory::Input, "[Android] clipboard {e}");
            None
        }
    }
}

/// `NativeTextBridge.setClipboard(activity, text, htmlOrNull, secret)`.
#[cfg(all(target_os = "android", feature = "jni"))]
fn set_clip(text: &str, html: Option<&str>, secrecy: Secrecy) -> Published {
    use jni::JavaVM;

    let vm_ptr = super::java_vm_ptr();
    let activity_ptr = super::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return Published::Refused;
    }
    let secret = match secrecy {
        Secrecy::Ordinary => jni::sys::JNI_FALSE,
        Secrecy::Secret => jni::sys::JNI_TRUE,
    };
    let result = (|| -> Result<i32, String> {
        let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }
            .map_err(|e| format!("JavaVM::from_raw: {e:?}"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|e| format!("attach_current_thread: {e:?}"))?;
        // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
        let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
        let activity =
            unsafe { jni::objects::JObject::from_raw(activity_ptr as jni::sys::jobject) };
        let class = crate::desktop::extra::find_app_class(
            &mut env,
            &activity,
            "com/azul/text/NativeTextBridge",
        )
        .ok_or_else(|| "NativeTextBridge not in this APK".to_string())?;
        let j_text = env
            .new_string(text)
            .map_err(|e| format!("new_string(text): {e:?}"))?;
        // A null second argument is the "plain clip" signal on the Java side;
        // `JObject::null()` is how jni spells it.
        let j_html = match html {
            Some(h) => env
                .new_string(h)
                .map_err(|e| format!("new_string(html): {e:?}"))?,
            None => jni::objects::JString::from(jni::objects::JObject::null()),
        };
        env.call_static_method(
            &class,
            "setClipboard",
            clip_answer::SET_CLIPBOARD_SIGNATURE,
            &[
                jni::objects::JValue::Object(&activity),
                jni::objects::JValue::Object(&j_text),
                jni::objects::JValue::Object(&j_html),
                jni::objects::JValue::Bool(secret),
            ],
        )
        .and_then(|v| v.i())
        .map_err(|e| {
            // drop: the call has failed already, and its own error is what goes on
            let _ = env.exception_clear();
            format!("call setClipboard: {e:?}")
        })
    })();
    match result {
        Ok(answer) => clip_answer::published(answer),
        Err(e) => {
            log_debug!(LogCategory::Input, "[Android] clipboard {e}");
            Published::Refused
        }
    }
}

// Without the `jni` feature there is no Java side to call: the clipboard is
// simply absent, which is what the shared layer already handles.
#[cfg(all(target_os = "android", not(feature = "jni")))]
pub fn read_payload() -> Option<ClipboardPayload> {
    None
}

#[cfg(all(target_os = "android", not(feature = "jni")))]
pub fn write_copy(_copy: &ClipboardCopy) -> Published {
    Published::Refused
}

#[cfg(all(target_os = "android", not(feature = "jni")))]
pub fn get_clipboard_content() -> Option<String> {
    None
}

#[cfg(all(target_os = "android", not(feature = "jni")))]
#[must_use]
pub fn has_text() -> bool {
    false
}
