//! The app's background service on Android (`CallbackInfo::start_service`): the Rust half of
//! `scripts/android/AzulBackground.java`, which says what wakes the app and how often. When the loop turns meanwhile is
//! `android_core::off_screen`.

use azul_core::{
    background::{ServiceConfig, ServiceSupport},
    lifecycle::LifecycleEvent,
    task::ThreadId,
};
use jni::objects::JValue;

use super::{bridge, AndroidWindow};
use crate::desktop::{
    notifications::android::with_class,
    shell2::{
        android_core::{off_screen::CHECK_MS, ui_bridge::UiEvent},
        common::event::PlatformWindow,
    },
};

const HELPER: &str = "com/azul/app/AzulBackground";
/// What Java calls no kind; the others are numbered as `ServiceKind`.
const KIND_NONE: i32 = -1;

/// What this APK may do in the background (`AzulBackground.support`).
fn support() -> ServiceSupport {
    let answer = with_class(HELPER, |env, activity, class| {
        env.call_static_method(class, "support", "(Landroid/app/Activity;)I", &[JValue::Object(activity)])?.i()
    });
    match answer {
        Ok(2) => ServiceSupport::Full,
        Ok(1) => ServiceSupport::PeriodicOnly,
        Ok(_) => ServiceSupport::Unavailable,
        Err(e) => {
            crate::plog_warn!("[background] {e}");
            ServiceSupport::Unavailable
        }
    }
}

/// Hands what the app wants to Java (`AzulBackground.configure`).
fn configure(wanted: Option<&ServiceConfig>) {
    let line = |of: fn(&ServiceConfig) -> &str| wanted.map_or("", of);
    let told = with_class(HELPER, |env, activity, class| {
        let title = env.new_string(line(|w| w.title.as_str()))?;
        let text = env.new_string(line(|w| w.text.as_str()))?;
        let stop = env.new_string(line(|w| w.stop.as_str()))?;
        let ended = env.new_string(line(|w| w.ended.as_str()))?;
        env.call_static_method(
            class,
            "configure",
            "(Landroid/app/Activity;IILjava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
            &[
                JValue::Object(activity),
                JValue::Int(wanted.map_or(KIND_NONE, |w| w.kind as i32)),
                JValue::Int(wanted.map_or(0, |w| i32::try_from(w.minutes()).unwrap_or(i32::MAX))),
                JValue::Object(&title),
                JValue::Object(&text),
                JValue::Object(&stop),
                JValue::Object(&ended),
            ],
        )
        .map(|_| ())
    });
    if let Err(e) = told {
        crate::plog_warn!("[background] {e}");
    }
}

/// The phone may sleep again (`AzulBackground.checkDone`).
fn check_done() {
    if let Err(e) = with_class(HELPER, |env, _activity, class| {
        env.call_static_method(class, "checkDone", "()V", &[]).map(|_| ())
    }) {
        crate::plog_warn!("[background] {e}");
    }
}

impl AndroidWindow {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.clock_start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Says what the app can ask for, before the first callback of it runs.
    pub(super) fn tell_background_support(&self) {
        if let Some(lw) = self.common.layout_window.as_ref() {
            lw.app_services.background.set_support(support());
        }
    }

    /// What the app asked for since the last turn of the loop goes to the system, and a check that is over ends.
    pub(super) fn follow_background_service(&mut self) {
        let Some(service) = self.common.layout_window.as_ref().map(|lw| lw.app_services.background.clone()) else {
            return;
        };
        if let Some(wanted) = service.take_change() {
            self.off_screen.keepalive =
                wanted.as_ref().is_some_and(|w| w.kind == azul_core::background::ServiceKind::Keepalive);
            configure(wanted.as_ref());
        }
        let over = if self.native_window.is_some() {
            self.off_screen.end_check()
        } else {
            let mut off_screen = self.off_screen;
            let running = self.layout_windows().flat_map(|lw| lw.threads.keys().copied());
            let answered = azul_layout::request::answers_within(core::time::Duration::from_millis(CHECK_MS));
            let over = off_screen.check_ended(self.now_ms(), running, answered);
            self.off_screen = off_screen;
            over
        };
        if over {
            check_done();
        }
    }

    /// A worker of the app off the screen has something to say: an app that runs on follows it up before the phone sleeps again.
    pub(super) fn stay_awake_for_news(&mut self) {
        if self.off_screen.news(self.now_ms(), ThreadId::unique()) {
            if let Err(e) = with_class(HELPER, |env, activity, class| {
                env.call_static_method(class, "stayAwake", "(Landroid/content/Context;)V", &[JValue::Object(activity)]).map(|_| ())
            }) {
                crate::plog_warn!("[background] {e}");
            }
        }
    }

    /// The system woke the app for a look: its handler hears of it.
    pub(super) fn begin_background_check(&mut self) {
        if self.native_window.is_some() {
            // The person was faster: the app is on the screen.
            check_done();
            return;
        }
        self.off_screen.start_check(self.now_ms(), ThreadId::unique());
        let result = crate::desktop::lifecycle::raise(self, LifecycleEvent::CheckNow);
        super::follow_ui_result(self, result);
    }

    /// How long the loop of the app off the screen may wait for an event.
    pub(super) fn off_screen_wait(&self) -> Option<core::time::Duration> {
        let clock = azul_layout::callbacks::ExternalSystemCallbacks::rust_internal().get_system_time_fn;
        let next = self.layout_windows().filter_map(|lw| lw.time_until_next_timer_ms(&clock)).min();
        self.off_screen.wait(next)
    }

    /// The window on the screen, or that was on it, and the ones under it.
    fn layout_windows(&self) -> impl Iterator<Item = &azul_layout::window::LayoutWindow> {
        core::iter::once(&self.common).chain(&self.views_below).filter_map(|common| common.layout_window.as_ref())
    }
}

/// `AzulBackground.nativeCheck()`: the alarm rang. False when no loop runs.
#[no_mangle]
pub extern "system" fn Java_com_azul_app_AzulBackground_nativeCheck(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
) -> u8 {
    let Some(bridge) = bridge::published().filter(|bridge| !bridge.queues.is_closed()) else {
        return 0;
    };
    bridge.push(UiEvent::CheckNow);
    1
}
