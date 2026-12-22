//! Android native notifications via `NotificationManager` and `scripts/android/AzulNotifications.java`.
//!
//! Rust passes notification payloads across JNI; Java owns `Notification.Builder`, the API 26+
//! notification channel, `PendingIntent`s (keyed by `wire::android_request_code` so extras differ),
//! and the manifest `BroadcastReceiver` for swipe dismissals (persisted via `SharedPreferences` if
//! the library is unloaded). A delivery time goes to `AlarmManager` (`AzulAlarms.java`), which
//! shows the notification without the app; an APK whose manifest has no alarm receiver leaves it
//! to the process (`ScheduledNotifications`).
//!
//! - **Tap / cold start**: `AzulActivity.onNewIntent` / `onCreate` forwards to
//!   [`Java_com_azul_notify_AzulNotifications_nativeOnNotificationEvent`] (`launchedApp` routes
//!   cold-start events to the app handler).
//! - **Permission**: Android 13+ requires `POST_NOTIFICATIONS`; ungranted posts are silently dropped
//!   by Android, so `post` checks permission state first and requests the OS dialog if unasked.

use azul_core::notification::{Notification, NotificationSound};
use azul_layout::managers::{
    notification::wire,
    permission::{Capability, PermissionQuality, PermissionState},
};

use super::{push_async_result, queue_notification_event};
use jni::objects::{JClass, JObject, JObjectArray, JString, JValue};

/// The helper class, in the slashed form `find_app_class` takes.
const HELPER: &str = "com/azul/notify/AzulNotifications";
/// The helper that keeps delivery times.
const ALARMS: &str = "com/azul/notify/AzulAlarms";
/// The user-visible name of azul's channel (Settings > Apps > Notifications).
const CHANNEL_NAME: &str = "Notifications";

/// What `AzulNotifications.permissionState` answers.
const STATE_NOT_ASKED: i32 = 0;
const STATE_DENIED: i32 = 1;
const STATE_GRANTED: i32 = 2;

/// [`with_class`] on `AzulNotifications`.
fn with_helper<R, F>(f: F) -> Result<R, String>
where
    F: for<'a> FnOnce(
        &mut jni::JNIEnv<'a>,
        &JObject<'a>,
        &JClass<'a>,
    ) -> Result<R, jni::errors::Error>,
{
    with_class(HELPER, f)
}

/// Attaches to the JVM, resolves the helper class `name` via the activity's classloader (required
/// on native threads), and invokes `f`.
pub(crate) fn with_class<R, F>(name: &str, f: F) -> Result<R, String>
where
    F: for<'a> FnOnce(
        &mut jni::JNIEnv<'a>,
        &JObject<'a>,
        &JClass<'a>,
    ) -> Result<R, jni::errors::Error>,
{
    let vm_ptr = crate::desktop::shell2::android::java_vm_ptr();
    let activity_ptr = crate::desktop::shell2::android::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return Err("the activity is not published yet (android_main has not started)".into());
    }
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }
        .map_err(|e| format!("JavaVM::from_raw: {e:?}"))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("attach_current_thread: {e:?}"))?;
    // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
    let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
    let activity = unsafe { JObject::from_raw(activity_ptr as jni::sys::jobject) };
    let class = crate::desktop::extra::find_app_class(&mut env, &activity, name)
        .ok_or_else(|| format!("{name} is not in this APK (scripts/android)"))?;
    f(&mut env, &activity, &class).map_err(|e| {
        // A pending exception left unhandled aborts the process at the next
        // JNI boundary, which would surface far from here.
        let _ = env.exception_clear();
        format!("{name}: {e:?}")
    })
}

/// `AzulNotifications.permissionState(activity)`.
fn permission_code() -> Result<i32, String> {
    with_helper(|env, activity, class| {
        env.call_static_method(
            class,
            "permissionState",
            "(Landroid/app/Activity;)I",
            &[JValue::Object(activity)],
        )?
        .i()
    })
}

/// A `String[]` of `items`.
fn string_array<'a>(
    env: &mut jni::JNIEnv<'a>,
    items: &[&str],
) -> Result<JObjectArray<'a>, jni::errors::Error> {
    let len = i32::try_from(items.len()).unwrap_or(0);
    let array = env.new_object_array(len, "java/lang/String", JObject::null())?;
    for (i, item) in items.iter().enumerate() {
        let s = env.new_string(*item)?;
        env.set_object_array_element(&array, i32::try_from(i).unwrap_or(0), &s)?;
        env.delete_local_ref(s)?;
    }
    Ok(array)
}

/// What `AzulAlarms.support` answers: how well the system keeps a delivery time for this APK.
pub(super) fn alarms() -> super::OsAlarms {
    let code = with_class(ALARMS, |env, activity, class| {
        env.call_static_method(
            class,
            "support",
            "(Landroid/app/Activity;)I",
            &[JValue::Object(activity)],
        )?
        .i()
    });
    match code {
        Ok(2) => super::OsAlarms::Exact,
        Ok(1) => super::OsAlarms::Inexact,
        Ok(_) => super::OsAlarms::None,
        Err(e) => {
            crate::plog_warn!("[notifications] no alarms: {e}");
            super::OsAlarms::None
        }
    }
}

/// `(available, reason)` for `PlatformCapability::notifications()`.
pub(super) fn probe() -> (bool, String) {
    match permission_code() {
        Err(e) => (false, e),
        Ok(STATE_DENIED) => (
            false,
            "notifications are turned off for this app, or POST_NOTIFICATIONS was denied \
             (Settings > Apps > Notifications)"
                .to_string(),
        ),
        Ok(STATE_NOT_ASKED) => (
            true,
            "Android 13+: the POST_NOTIFICATIONS permission is not granted yet - ask with \
             CallbackInfo::request_notification_permission (the first post asks too, and fails)"
                .to_string(),
        ),
        Ok(_) => (true, String::new()),
    }
}

/// Handles `CallbackInfo::request_notification_permission`, delivering an immediate result if
/// already decided or requesting the OS dialog via `onRequestPermissionsResult`.
pub(super) fn request_permission() {
    match permission_code() {
        Ok(STATE_GRANTED) => push_async_result(
            Capability::Notifications,
            PermissionState::Granted(PermissionQuality::Full),
        ),
        Ok(STATE_DENIED) => push_async_result(Capability::Notifications, PermissionState::Denied),
        Ok(_) => {
            // Never asked (API 33+): the dialog. `Requested` keeps the
            // capability pump draining until the answer arrives.
            if crate::desktop::extra::permission::android::request(Capability::Notifications) {
                push_async_result(Capability::Notifications, PermissionState::Requested);
            } else {
                crate::plog_warn!(
                    "[notifications] the POST_NOTIFICATIONS dialog could not be requested"
                );
            }
        }
        Err(e) => {
            crate::plog_warn!("[notifications] cannot ask for the permission: {e}");
            push_async_result(Capability::Notifications, PermissionState::Restricted);
        }
    }
}

pub(super) struct PlatformNotifier {
    /// `Build.VERSION.SDK_INT`, for the `PendingIntent` flags.
    sdk: i32,
    /// The system keeps delivery times (`AzulAlarms`).
    schedules: bool,
    /// The permission was asked for on behalf of a scheduled notification (once: an app plans
    /// many at a time).
    asked: bool,
}

impl PlatformNotifier {
    pub(super) fn new() -> Result<Self, String> {
        let sdk = with_helper(|env, _activity, class| {
            env.call_static_method(class, "sdkInt", "()I", &[])?.i()
        })?;
        let alarms = alarms();
        crate::plog_info!("[notifications] NotificationManager backend ready (API {sdk}, alarms: {alarms:?})");
        Ok(Self {
            sdk,
            schedules: alarms != super::OsAlarms::None,
            asked: false,
        })
    }

    /// The system keeps a delivery time, also while the app is closed.
    pub(super) fn can_schedule(&self) -> bool {
        self.schedules
    }

    pub(super) fn post(&mut self, notification: &Notification) -> Result<(), String> {
        let at = notification
            .deliver_at
            .into_option()
            .filter(|at| wire::delivery_delay_ms(Some(*at), super::wall_clock_ms()).is_some());
        match permission_code()? {
            // It is due later: the answer to the question counts then.
            STATE_NOT_ASKED if at.is_some() => {
                if !std::mem::replace(&mut self.asked, true) {
                    request_permission();
                }
            }
            STATE_NOT_ASKED => {
                // Posting now would be dropped by the system in silence. Ask,
                // and say so; the app posts again on `PermissionChanged`.
                request_permission();
                return Err(
                    "not shown: Android 13+ needs the POST_NOTIFICATIONS permission, which is \
                     being asked for now"
                        .to_string(),
                );
            }
            STATE_DENIED => {
                return Err(
                    "not shown: notifications are turned off for this app, or \
                     POST_NOTIFICATIONS was denied (Settings > Apps > Notifications)"
                        .to_string(),
                );
            }
            _ => {}
        }

        let id = notification.id.as_str();
        let request_code = wire::android_request_code(id);
        let actions: Vec<(&str, &str)> = notification
            .actions
            .as_ref()
            .iter()
            .filter(|a| {
                let action = a.id.as_str();
                !action.is_empty()
                    && action != wire::ANDROID_DEFAULT_ACTION
                    && action != wire::ANDROID_DISMISS_ACTION
                    && action != wire::ANDROID_FAILED_ACTION
            })
            .take(wire::ANDROID_MAX_ACTIONS)
            .map(|a| (a.id.as_str(), a.label.as_str()))
            .collect();
        if notification.actions.as_ref().len() > actions.len() {
            crate::plog_info!(
                "[notifications] {id:?}: Android shows at most {} buttons; the rest are dropped",
                wire::ANDROID_MAX_ACTIONS
            );
        }
        let action_ids: Vec<&str> = actions.iter().map(|a| a.0).collect();
        let action_labels: Vec<&str> = actions.iter().map(|a| a.1).collect();
        let silent = matches!(notification.sound, NotificationSound::Silent);
        let flags = wire::android_pending_intent_flags(self.sdk);

        let helper = if at.is_some() { ALARMS } else { HELPER };
        let error: String = with_class(helper, |env, activity, class| {
            let channel = env.new_string(CHANNEL_NAME)?;
            let tag = env.new_string(id)?;
            let title = env.new_string(notification.title.as_str())?;
            let body = env.new_string(notification.body.as_str())?;
            let payload = env.new_string(notification.payload.as_str())?;
            let ids = string_array(env, &action_ids)?;
            let labels = string_array(env, &action_labels)?;
            let rest = [
                JValue::Object(&channel),
                JValue::Object(&tag),
                JValue::Int(request_code),
                JValue::Object(&title),
                JValue::Object(&body),
                JValue::Object(&ids),
                JValue::Object(&labels),
                JValue::Object(&payload),
                JValue::Bool(u8::from(silent)),
                JValue::Int(flags),
            ];
            let mut args = vec![JValue::Object(activity)];
            let result = match at {
                Some(at) => {
                    args.push(JValue::Long(i64::try_from(at).unwrap_or(i64::MAX)));
                    args.extend(rest);
                    env.call_static_method(
                        class,
                        "schedule",
                        "(Landroid/app/Activity;JLjava/lang/String;Ljava/lang/String;ILjava/lang/\
                         String;Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;Ljava/lang/\
                         String;ZI)Ljava/lang/String;",
                        &args,
                    )?
                }
                None => {
                    args.extend(rest);
                    env.call_static_method(
                        class,
                        "post",
                        "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;ILjava/lang/\
                         String;Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;Ljava/lang/\
                         String;ZI)Ljava/lang/String;",
                        &args,
                    )?
                }
            }
            .l()?;
            if result.is_null() {
                return Ok(String::new());
            }
            let result = JString::from(result);
            let text: String = env.get_string(&result)?.into();
            Ok(text)
        })?;
        if error.is_empty() {
            Ok(())
        } else {
            Err(error)
        }
    }

    pub(super) fn withdraw(&mut self, id: &str) {
        let result = with_helper(|env, activity, class| {
            let tag = env.new_string(id)?;
            env.call_static_method(
                class,
                "cancel",
                "(Landroid/app/Activity;Ljava/lang/String;)V",
                &[JValue::Object(activity), JValue::Object(&tag)],
            )?;
            Ok(())
        });
        if let Err(e) = result {
            crate::plog_warn!("[notifications] could not withdraw {id:?}: {e}");
        }
    }
}

/// JNI callback from `AzulNotifications.java` (UI thread) on tap, action button, or dismissal;
/// queues the event and wakes the event loop.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_notify_AzulNotifications_nativeOnNotificationEvent(
    raw_env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    id: jni::sys::jstring,
    action: jni::sys::jstring,
    payload: jni::sys::jstring,
    launched_app: jni::sys::jboolean,
) {
    if raw_env.is_null() || id.is_null() {
        return;
    }
    let Ok(mut env) = (unsafe { jni::JNIEnv::from_raw(raw_env) }) else {
        return;
    };
    // Owned `String`s, so each borrowing `JavaStr` drops before its `JString`.
    let mut read = |raw: jni::sys::jstring| -> String {
        if raw.is_null() {
            return String::new();
        }
        let jstr = unsafe { JString::from_raw(raw) };
        let owned: Option<String> = env.get_string(&jstr).ok().map(Into::into);
        owned.unwrap_or_default()
    };
    let id = read(id);
    let action = read(action);
    let payload = read(payload);
    if id.is_empty() {
        return;
    }
    queue_notification_event(wire::android_event(
        &id,
        &action,
        &payload,
        launched_app != 0,
    ));
    // The loop may be parked with no timeout (the app is in the background
    // while a receiver runs).
    crate::desktop::shell2::android::wake_event_loop();
}
