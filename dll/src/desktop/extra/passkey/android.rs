//! Android passkeys through the system's Credential Manager (`android.credentials`, Android 14): the Rust half of
//! `scripts/android/AzulPasskey.java`. The system asks the person which of their password managers answers, and that app keeps the
//! passkey. No Google service has a part in it. Below Android 14 there is only Google's, which is not used: `NotAvailable`.
//!
//! The relying party names the app in its Digital Asset Links file (`https://<rp_id>/.well-known/assetlinks.json`: package and signing
//! certificate); a password manager that does not find it there refuses (`Security`).
//!
//! A running request is owned by its poll in the request queue: an answer or the timeout ends it there, and `Passkey::cancel` drops
//! the poll, which closes the system's sheet.

use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use jni::objects::{GlobalRef, JObject, JString, JValue};

use super::{
    pending::{fill, on_cancel, result_of, take, wait_of, Kind, Outcome, Slot, Started},
    web_json,
};
use crate::{
    desktop::notifications::android::with_class,
    unified::passkey::{PasskeyCapabilities, PasskeyCreateOptions, PasskeyGetOptions, PasskeyStatus},
};

const HELPER: &str = "com/azul/passkey/AzulPasskey";

/// Whether the system has a Credential Manager.
fn is_there() -> bool {
    let answer = with_class(HELPER, |env, activity, class| {
        env.call_static_method(class, "isThere", "(Landroid/app/Activity;)Z", &[JValue::Object(activity)])?.z()
    });
    answer.unwrap_or_else(|why| {
        crate::plog_warn!("[passkey] {why}");
        false
    })
}

/// What the password manager can do is not told before it is asked: `prf_enabled` of a registration says it for that passkey.
pub(super) fn capabilities() -> PasskeyCapabilities {
    let there = is_there();
    PasskeyCapabilities {
        platform_authenticator: there,
        user_verifying_platform_authenticator: there,
        prf: there,
        conditional_get: false,
        hybrid_transport: false,
    }
}

pub(super) fn create(options: &PasskeyCreateOptions) -> Result<Started, (PasskeyStatus, String)> {
    let (name, shown) = (options.user_name.as_str(), web_json::display_name(options));
    start(Kind::Create, &web_json::create_request(options), name, shown, options.timeout_ms)
}

pub(super) fn get(options: &PasskeyGetOptions) -> Result<Started, (PasskeyStatus, String)> {
    start(Kind::Get, &web_json::get_request(options), "", "", options.timeout_ms)
}

/// The system's sheet, closed when this goes.
struct Sheet(GlobalRef);

impl Drop for Sheet {
    fn drop(&mut self) {
        // (Cancelling what has ended does nothing.)
        if let Err(why) = with_class(HELPER, |env, _activity, _class| env.call_method(&self.0, "cancel", "()V", &[]).map(|_| ())) {
            crate::plog_warn!("[passkey] {why}");
        }
    }
}

fn start(kind: Kind, request: &str, name: &str, shown: &str, timeout_ms: u32) -> Result<Started, (PasskeyStatus, String)> {
    if !is_there() {
        return Err((PasskeyStatus::NotAvailable, "passkeys need Android 14 and a password manager that keeps them".to_string()));
    }
    let slot: Slot = Arc::new(Mutex::new(None));
    // Java hands it back once (`AzulPasskey.Answer`), with the answer.
    let handed = Arc::into_raw(Arc::clone(&slot)) as i64;
    let sheet = with_class(HELPER, |env, activity, class| {
        let request = env.new_string(request)?;
        let (name, shown) = (env.new_string(name)?, env.new_string(shown)?);
        let signal = env
            .call_static_method(
                class,
                "start",
                "(Landroid/app/Activity;JZLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)Landroid/os/CancellationSignal;",
                &[
                    JValue::Object(activity),
                    JValue::Long(handed),
                    JValue::Bool(u8::from(kind == Kind::Create)),
                    JValue::Object(&request),
                    JValue::Object(&name),
                    JValue::Object(&shown),
                ],
            )?
            .l()?;
        env.new_global_ref(signal)
    });
    // Without a sheet nobody answers, and what was handed over stays with Java, which may still have it.
    let sheet = Sheet(sheet.map_err(|why| (PasskeyStatus::Unknown, why))?);
    let (since, wait) = (Instant::now(), wait_of(timeout_ms));
    Ok(Started {
        poll: Box::new(move || {
            let _ = &sheet;
            let outcome = take(&slot).or_else(|| (since.elapsed() > wait).then(Outcome::timed_out))?;
            Some(result_of(kind, outcome))
        }),
        on_cancel: on_cancel(kind),
    })
}

/// What Java has to say: the JSON of the answer (`kind` null), or the type of the exception and its words.
fn outcome(create: bool, kind: Option<&str>, text: &str) -> Outcome {
    let read = match kind {
        Some(kind) => return Outcome::Ended(web_json::android_status(kind), format!("{kind}: {text}")),
        None if create => web_json::registration(text).map(Outcome::Registration),
        None => web_json::assertion(text).map(Outcome::Assertion),
    };
    read.unwrap_or_else(|why| Outcome::Ended(PasskeyStatus::Unknown, why))
}

/// `AzulPasskey.nativeAnswer(slot, create, kind, text)`: once for each `start`, on the UI thread.
///
/// # Safety
///
/// Called by Java with the `slot` that [`start`] handed over, one time only (`AzulPasskey.Answer` sees to it).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_passkey_AzulPasskey_nativeAnswer(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    slot: i64,
    create: u8,
    kind: jni::sys::jstring,
    text: jni::sys::jstring,
) {
    if slot == 0 {
        return;
    }
    let slot: Slot = unsafe { Arc::from_raw(slot as *const Mutex<Option<Outcome>>) };
    let Ok(mut env) = (unsafe { jni::JNIEnv::from_raw(env) }) else {
        return;
    };
    let mut string = |s: jni::sys::jstring| -> Option<String> {
        let s = JString::from(unsafe { JObject::from_raw(s) });
        (!s.is_null()).then(|| env.get_string(&s).ok().map(String::from)).flatten()
    };
    let (kind, text) = (string(kind), string(text).unwrap_or_default());
    fill(&slot, outcome(create != 0, kind.as_deref(), &text));
}
