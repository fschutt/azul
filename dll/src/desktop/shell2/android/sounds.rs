//! Android system sounds via `scripts/android/AzulSounds.java`.
//!
//! `common::event::play_sound_native` passes an admitted `azul_core::sound::SoundRoute` to
//! [`play_system_sound`], which calls `AzulSounds` over JNI (`AudioManager.playSoundEffect`,
//! `RingtoneManager`, or `MediaActionSound`) and parses the returned line into `SoundOutcome`.
//! Calls run on the attached `android_main` thread using a [`LocalFrame`](crate::desktop::extra::LocalFrame)
//! so local JNI references are freed before return.

use azul_core::sound::{SoundOutcome, SoundRoute};

/// The helper class, in the slashed form `find_app_class` takes.
#[cfg(feature = "jni")]
const HELPER: &str = "com/azul/sound/AzulSounds";

/// Play one admitted route through the Java helper and say how that went.
#[cfg(feature = "jni")]
pub fn play_system_sound(route: &SoundRoute) -> SoundOutcome {
    match with_helper(|env, activity, class| call(env, activity, class, route)) {
        Ok(line) => SoundOutcome::from_helper_line(&line),
        Err(why) => SoundOutcome::Failed(why),
    }
}

/// Without `jni` there is no way to reach the platform's sounds.
#[cfg(not(feature = "jni"))]
pub fn play_system_sound(route: &SoundRoute) -> SoundOutcome {
    SoundOutcome::Failed(format!(
        "this build has no JNI, so {} cannot play",
        route.label()
    ))
}

/// Whether the user has "Touch sounds" on (`Settings.System.SOUND_EFFECTS_ENABLED`); `None` when
/// the helper cannot be reached.
#[cfg(feature = "jni")]
#[must_use]
pub fn touch_sounds_enabled() -> Option<bool> {
    with_helper(|env, activity, class| {
        env.call_static_method(
            class,
            "touchSoundsEnabled",
            "(Landroid/app/Activity;)Z",
            &[jni::objects::JValue::Object(activity)],
        )?
        .z()
    })
    .ok()
}

/// Without `jni` the setting cannot be read.
#[cfg(not(feature = "jni"))]
#[must_use]
pub fn touch_sounds_enabled() -> Option<bool> {
    None
}

/// Attaches to the JVM, resolves the helper class via the activity's classloader (required on
/// native threads where bare `find_class` misses APK classes), and runs `f`.
#[cfg(feature = "jni")]
fn with_helper<R, F>(f: F) -> Result<R, String>
where
    F: for<'a> FnOnce(
        &mut jni::JNIEnv<'a>,
        &jni::objects::JObject<'a>,
        &jni::objects::JClass<'a>,
    ) -> Result<R, jni::errors::Error>,
{
    let vm_ptr = super::java_vm_ptr();
    let activity_ptr = super::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return Err("the activity is not published yet (android_main has not started)".into());
    }
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }
        .map_err(|e| format!("JavaVM::from_raw: {e:?}"))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("attach_current_thread: {e:?}"))?;
    // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
    let _frame = crate::desktop::extra::LocalFrame::push(
        &env,
        crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY,
    );
    let activity = unsafe { jni::objects::JObject::from_raw(activity_ptr as jni::sys::jobject) };
    let class =
        crate::desktop::extra::find_app_class(&mut env, &activity, HELPER).ok_or_else(|| {
            "AzulSounds is not in this APK (scripts/android/AzulSounds.java)".to_string()
        })?;
    f(&mut env, &activity, &class).map_err(|e| {
        // A pending exception left unhandled aborts the process at the next JNI boundary.
        drop(env.exception_clear());
        format!("AzulSounds: {e:?}")
    })
}

/// The Java call of one route: the line the helper answers (`played`, `skipped:<why>`,
/// `failed:<why>`).
#[cfg(feature = "jni")]
fn call<'a>(
    env: &mut jni::JNIEnv<'a>,
    activity: &jni::objects::JObject<'a>,
    class: &jni::objects::JClass<'a>,
    route: &SoundRoute,
) -> Result<String, jni::errors::Error> {
    use jni::objects::{JObject, JValue};

    let answer = match route {
        SoundRoute::Effect { name, fallback, .. } => {
            let name = env.new_string(*name)?;
            let fallback = match fallback {
                Some(fallback) => JObject::from(env.new_string(*fallback)?),
                None => JObject::null(),
            };
            env.call_static_method(
                class,
                "playEffect",
                "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[
                    JValue::Object(activity),
                    JValue::Object(&name),
                    JValue::Object(&fallback),
                ],
            )?
            .l()?
        }
        SoundRoute::Ringtone { kind, .. } => {
            let kind = env.new_string(*kind)?;
            env.call_static_method(
                class,
                "playTone",
                "(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(activity), JValue::Object(&kind)],
            )?
            .l()?
        }
        SoundRoute::MediaAction {
            name,
            only_if_required,
            ..
        } => {
            let name = env.new_string(*name)?;
            env.call_static_method(
                class,
                "playCamera",
                "(Landroid/app/Activity;Ljava/lang/String;Z)Ljava/lang/String;",
                &[
                    JValue::Object(activity),
                    JValue::Object(&name),
                    JValue::Bool(u8::from(*only_if_required)),
                ],
            )?
            .l()?
        }
        SoundRoute::Silent(_) | SoundRoute::Haptic(_) => {
            return Ok(String::from(
                "failed:not a route of the Android sound player",
            ));
        }
    };
    if answer.is_null() {
        return Ok(String::from("failed:the helper answered nothing"));
    }
    let answer = jni::objects::JString::from(answer);
    let text: String = env.get_string(&answer)?.into();
    Ok(text)
}
