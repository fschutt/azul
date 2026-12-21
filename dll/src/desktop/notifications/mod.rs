//! Native notification dispatch across desktop and mobile platforms.
//!
//! Bridges `azul_core::notification` and `azul_layout::managers::notification` to platform
//! backends: Apple (`UNUserNotificationCenter`), Linux (`org.freedesktop.Notifications` /
//! Flatpak portal over D-Bus), Windows (WinRT toast with HKCU AUMID + COM activator, or
//! `Shell_NotifyIconW` balloon fallback), and Android (`NotificationManager` via
//! `AzulNotifications.java` JNI).
//!
//! `CallbackInfo::post_notification` queues requests; [`dispatch_queued_requests`] and
//! [`pump_notifications`] submit on the main thread, drain OS callbacks into live
//! handlers or `AppConfig::notification_handler` via [`invoke_deliveries`], and defer via
//! [`defer_deliveries`] when no window exists. `deliver_at` uses native scheduling on Apple,
//! WinRT toast and Android (`AlarmManager`), and `ScheduledNotifications` + the deadline wakeup
//! thread elsewhere.
//! Unavailable backends report their reason via `PlatformCapability::notifications()` and
//! convert posts into `Failed` events.

use core::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use azul_core::notification::{Notification, NotificationEvent, OptionNotificationCallback};
use azul_css::{AzString, OptionU64};
use azul_layout::managers::{
    app_services::AppServices,
    notification::{
        self as queue, NotificationDelivery, NotificationRegistry, NotificationRequest,
        ScheduledNotifications,
    },
    permission::{Capability, PermissionQuality, PermissionState},
};

use crate::desktop::{extra::capability::PlatformCapability, process_app};

/// Enqueues a platform notification event into [`process_app`]'s mailbox from any OS thread.
/// Returns `false` if the mailbox is full or no `App` is running.
pub(super) fn queue_notification_event(event: NotificationEvent) -> bool {
    process_app::services()
        .is_some_and(|services| services.notifications.queue_notification_event(event))
}

/// Enqueues an async notification permission state update for [`process_app`]
/// (no-op if no `App` is running).
pub(super) fn push_async_result(capability: Capability, state: PermissionState) {
    if let Some(services) = process_app::services() {
        services.permission.push((capability, state));
    }
}

/// How well the system keeps the delivery time of a notification while the app is closed
/// (Android; the other systems' answer follows from their backend).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsAlarms {
    /// Not at all: the process holds it.
    None,
    /// It may be some minutes late.
    Inexact,
    /// To the minute.
    Exact,
}

/// Android's `AlarmManager` as this APK may use it; [`OsAlarms::None`] on every other system.
#[must_use]
pub fn os_alarms() -> OsAlarms {
    #[cfg(all(target_os = "android", feature = "jni"))]
    {
        android::alarms()
    }
    #[cfg(not(all(target_os = "android", feature = "jni")))]
    {
        OsAlarms::None
    }
}

/// `pub` for its JNI entry point (`nativeOnNotificationEvent`), which Java
/// resolves by symbol name - like `extra::media_keys::android`.
#[cfg(all(target_os = "android", feature = "jni"))]
pub mod android;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
mod linux;
#[cfg(target_os = "windows")]
mod windows;
/// Source-text invariants for the platform code a host cannot run.
#[cfg(test)]
mod platform_invariants;
#[cfg(test)]
mod sound_invariants;

/// Enabled by `App::create` for `AZ_BACKEND=headless` or by the headless run loop;
/// notifications are recorded for tests and `assert_notification` instead of shown.
static HEADLESS: AtomicBool = AtomicBool::new(false);

/// Why a target without a backend cannot show a notification.
#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    all(target_os = "linux", not(target_arch = "wasm32")),
    all(target_os = "android", feature = "jni")
)))]
const UNSUPPORTED: &str = "native notifications are not implemented on this target (macOS, iOS, \
                           Android with the `jni` feature, Linux and Windows have them)";

/// Record instead of show. Called by the headless run loop before its window
/// exists, i.e. before anything can post.
pub fn use_headless_backend() {
    HEADLESS.store(true, Ordering::Relaxed);
}

/// Registers `AppConfig::notification_handler` before the run loop starts so launch-time
/// notification taps without a live callback are handled.
pub fn set_app_handler(services: &AppServices, handler: OptionNotificationCallback) {
    services.notifications.set_app_notification_handler(handler);
}

/// Registers launch-time notification hooks before the app finishes launching so
/// launch activations are not lost:
///
/// * macOS/iOS: installs the `UNUserNotificationCenter` delegate before `finishLaunching`
///   and reads initial authorization.
/// * Windows: registers the COM toast activator before the first window opens.
/// * Android: no setup required (`AzulActivity` forwards launch intents).
pub fn install_launch_hooks() {
    if HEADLESS.load(Ordering::Relaxed) {
        return;
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    apple::install_launch_hooks();
    #[cfg(target_os = "windows")]
    windows::install_launch_hooks();
}

/// `applicationDidFinishLaunching:` (macOS): remember which notification, if
/// any, launched the app, so its response is reported with
/// `NotificationEvent::launched_app`. `notification` is the `NSNotification`
/// that method receives.
///
/// # Safety
///
/// `notification` must be null or a live `NSNotification`.
#[cfg(target_os = "macos")]
pub unsafe fn note_launch_notification(notification: *mut core::ffi::c_void) {
    if HEADLESS.load(Ordering::Relaxed) {
        return;
    }
    unsafe { apple::note_launch_notification(notification.cast()) };
}

/// Handles `applicationDidBecomeActive:` on macOS/iOS: refreshes notification permissions
/// (which may have changed in Settings) and ends launch-response tracking on iOS so later
/// activations do not set `launched_app`.
pub fn app_became_active() {
    if HEADLESS.load(Ordering::Relaxed) {
        return;
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    apple::app_became_active();
}

/// The bundle's `CFBundleIdentifier` when this process runs from a `.app`,
/// else `None` - what `desktop::app_identity` declares on macOS and iOS.
/// Touches only `NSBundle`, never UN.
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[must_use]
pub fn apple_bundle_id() -> Option<String> {
    apple::bundle_status().ok()
}

/// The notification permission as last read from `UNUserNotificationCenter`
/// (`NotDetermined` before the first reading). What the Apple permission
/// backends answer for `Capability::Notifications`.
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[must_use]
pub fn apple_permission_state() -> PermissionState {
    apple::permission_state()
}

/// Takes the `ActivationToken` sent by a freedesktop server with the last notification
/// click so Wayland can raise the window (`xdg_activation_v1.activate`) without an input serial.
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
#[must_use]
pub fn take_activation_token() -> Option<String> {
    linux::take_activation_token()
}

/// No freedesktop server, no activation token.
#[cfg(not(all(target_os = "linux", not(target_arch = "wasm32"))))]
#[must_use]
pub fn take_activation_token() -> Option<String> {
    None
}

/// Whatever shows (or records) the notifications.
enum Backend {
    /// `AZ_BACKEND=headless`: record, never show.
    Headless,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    Apple(apple::PlatformNotifier),
    #[cfg(all(target_os = "android", feature = "jni"))]
    Android(android::PlatformNotifier),
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    Linux(linux::PlatformNotifier),
    #[cfg(target_os = "windows")]
    Windows(windows::PlatformNotifier),
    /// No backend could start; every post fails with this reason.
    Unavailable(String),
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn platform_backend() -> Backend {
    match apple::PlatformNotifier::new() {
        Ok(n) => Backend::Apple(n),
        Err(reason) => Backend::Unavailable(reason),
    }
}

#[cfg(all(target_os = "android", feature = "jni"))]
fn platform_backend() -> Backend {
    match android::PlatformNotifier::new() {
        Ok(n) => Backend::Android(n),
        Err(reason) => Backend::Unavailable(reason),
    }
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn platform_backend() -> Backend {
    match linux::PlatformNotifier::new() {
        Ok(n) => Backend::Linux(n),
        Err(reason) => Backend::Unavailable(reason),
    }
}

#[cfg(target_os = "windows")]
fn platform_backend() -> Backend {
    match windows::PlatformNotifier::new() {
        Ok(n) => Backend::Windows(n),
        Err(reason) => Backend::Unavailable(reason),
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    all(target_os = "linux", not(target_arch = "wasm32")),
    all(target_os = "android", feature = "jni")
)))]
fn platform_backend() -> Backend {
    Backend::Unavailable(UNSUPPORTED.to_string())
}

impl Backend {
    /// Returns whether this backend schedules `deliver_at` natively in the OS, or relies
    /// on `ScheduledNotifications`. Unavailable backends fail posts immediately.
    fn schedules_itself(&self) -> bool {
        match self {
            Backend::Headless | Backend::Unavailable(_) => true,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            Backend::Apple(_) => true,
            #[cfg(target_os = "windows")]
            Backend::Windows(n) => n.can_schedule(),
            #[cfg(all(target_os = "android", feature = "jni"))]
            Backend::Android(n) => n.can_schedule(),
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            Backend::Linux(_) => false,
        }
    }
}

/// Milliseconds since 1970 by the wall clock (a delivery time is wall time).
fn wall_clock_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Background timer thread waking the run loop when a held `ScheduledNotifications` entry
/// is due (sleeps at most 30 s on the wall clock to limit suspend/clock-change drift).
mod deadline {
    use std::sync::{Mutex, OnceLock, PoisonError};

    /// The earliest held notification's time (ms since 1970).
    static NEXT: Mutex<Option<u64>> = Mutex::new(None);
    static THREAD: OnceLock<Option<std::thread::Thread>> = OnceLock::new();
    const MAX_SLEEP_MS: u64 = 30_000;

    /// Updates the earliest pending deadline (`None` when empty).
    pub(super) fn set(next: Option<u64>) {
        *NEXT.lock().unwrap_or_else(PoisonError::into_inner) = next;
        let thread = if next.is_some() {
            THREAD.get_or_init(spawn).as_ref()
        } else {
            THREAD.get().and_then(Option::as_ref)
        };
        if let Some(thread) = thread {
            thread.unpark();
        }
    }

    fn spawn() -> Option<std::thread::Thread> {
        match std::thread::Builder::new()
            .name("azul-notification-deadline".to_string())
            .spawn(run)
        {
            Ok(handle) => Some(handle.thread().clone()),
            Err(e) => {
                crate::plog_warn!(
                    "[notifications] no deadline thread ({e}): a held notification shows at the \
                     next event the loop wakes for"
                );
                None
            }
        }
    }

    fn run() {
        loop {
            let next = *NEXT.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(at) = next else {
                std::thread::park();
                continue;
            };
            let now = super::wall_clock_ms();
            if now >= at {
                {
                    let mut slot = NEXT.lock().unwrap_or_else(PoisonError::into_inner);
                    if *slot == Some(at) {
                        // The pump sets the next one after it posted this.
                        *slot = None;
                    }
                }
                crate::desktop::loop_waker::wake();
            } else {
                std::thread::park_timeout(std::time::Duration::from_millis(
                    (at - now).min(MAX_SLEEP_MS),
                ));
            }
        }
    }
}

fn start_backend() -> Backend {
    if HEADLESS.load(Ordering::Relaxed) {
        crate::plog_info!(
            "[notifications] headless: posted notifications are recorded, not shown"
        );
        return Backend::Headless;
    }
    let backend = platform_backend();
    if let Backend::Unavailable(reason) = &backend {
        // Loud on purpose, like the tray: a notification that silently never
        // appears is indistinguishable from one the user simply missed.
        crate::plog_warn!("[notifications] no notification backend: {reason}");
    }
    backend
}

/// The backend plus the registry that routes its events.
struct NotificationService {
    backend: Backend,
    registry: NotificationRegistry,
    /// Scheduled notifications the backend cannot keep, until they are due.
    held: ScheduledNotifications,
}

impl NotificationService {
    fn post(&mut self, notification: Notification) {
        let later =
            queue::wire::delivery_delay_ms(notification.deliver_at.into_option(), wall_clock_ms())
                .is_some();
        if later && !self.backend.schedules_itself() {
            self.hold(notification);
            return;
        }
        let notification = self.registry.admit(notification);
        let result: Result<(), String> = match &mut self.backend {
            Backend::Headless => {
                if let Some(services) = process_app::services() {
                    services.notifications.record_posted_notification(&notification);
                }
                Ok(())
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            Backend::Apple(n) => n.post(&notification),
            #[cfg(all(target_os = "android", feature = "jni"))]
            Backend::Android(n) => n.post(&notification),
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            Backend::Linux(n) => n.post(&notification),
            #[cfg(target_os = "windows")]
            Backend::Windows(n) => n.post(&notification),
            Backend::Unavailable(reason) => Err(reason.clone()),
        };
        if let Err(reason) = result {
            crate::plog_warn!(
                "[notifications] could not show {:?}: {}",
                notification.id.as_str(),
                reason
            );
            // Routed by the next pump to the notification's own callback.
            let mut event =
                NotificationEvent::failed(notification.id.clone(), AzString::from(reason));
            event.payload = notification.payload.clone();
            if !queue_notification_event(event) {
                crate::plog_warn!(
                    "[notifications] the failure of {:?} was not reported to the app: the \
                     event mailbox is full",
                    notification.id.as_str()
                );
            }
        }
    }

    /// Keep a scheduled notification until it is due (a backend that cannot
    /// schedule); the deadline thread wakes the loop then.
    fn hold(&mut self, notification: Notification) {
        let notification = self.registry.admit(notification);
        if let Err(refused) = self.held.schedule(notification) {
            crate::plog_warn!(
                "[notifications] could not schedule {:?}: too many are waiting",
                refused.id.as_str()
            );
            let mut event = NotificationEvent::failed(
                refused.id.clone(),
                AzString::from_const_str(
                    "too many scheduled notifications are waiting in this process",
                ),
            );
            event.payload = refused.payload.clone();
            let _ = queue_notification_event(event);
        }
        deadline::set(self.held.next_due_ms());
    }

    /// Post the held notifications that are due.
    fn post_due(&mut self) {
        if self.held.is_empty() {
            return;
        }
        for mut notification in self.held.take_due(wall_clock_ms()) {
            notification.deliver_at = OptionU64::None;
            self.post(notification);
        }
        deadline::set(self.held.next_due_ms());
    }

    fn withdraw(&mut self, id: &str) {
        self.registry.forget(id);
        if self.held.withdraw(id) {
            deadline::set(self.held.next_due_ms());
        }
        match &mut self.backend {
            Backend::Headless => {
                if let Some(services) = process_app::services() {
                    services.notifications.record_withdrawn_notification(id);
                }
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            Backend::Apple(n) => n.withdraw(id),
            #[cfg(all(target_os = "android", feature = "jni"))]
            Backend::Android(n) => n.withdraw(id),
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            Backend::Linux(n) => n.withdraw(id),
            #[cfg(target_os = "windows")]
            Backend::Windows(n) => n.withdraw(id),
            Backend::Unavailable(_) => {}
        }
    }

    /// Polls synchronous OS notification sources (no-op on macOS, iOS, and Android,
    /// where callbacks enqueue events directly).
    fn pump_platform(&mut self) {
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        if let Backend::Linux(n) = &mut self.backend {
            n.pump();
        }
        #[cfg(target_os = "windows")]
        if let Backend::Windows(n) = &mut self.backend {
            n.pump();
        }
    }

    fn shutdown(&mut self) {
        #[cfg(target_os = "windows")]
        if let Backend::Windows(n) = &mut self.backend {
            n.shutdown();
        }
    }
}

thread_local! {
    /// Thread-local notification service on the event-loop thread (holds Objective-C
    /// objects on macOS and a window on Windows), initialized lazily on first use.
    static SERVICE: RefCell<Option<NotificationService>> = const { RefCell::new(None) };
}

fn with_service<R>(f: impl FnOnce(&mut NotificationService) -> R) -> Option<R> {
    SERVICE
        .try_with(|cell| {
            let mut slot = cell.try_borrow_mut().ok()?;
            let service = slot.get_or_insert_with(|| NotificationService {
                backend: start_backend(),
                registry: NotificationRegistry::new(),
                held: ScheduledNotifications::new(),
            });
            Some(f(service))
        })
        .ok()
        .flatten()
}

/// Dispatches queued posts, withdrawals, and permission requests on the main thread
/// (no-op until an item is queued).
pub fn dispatch_queued_requests(services: &AppServices) {
    if services.notifications.take_notification_permission_request() {
        request_permission();
    }
    let requests = services.notifications.drain_notification_requests();
    if requests.is_empty() {
        return;
    }
    let count = requests.len();
    let dispatched = with_service(|service| {
        for request in requests {
            match request {
                NotificationRequest::Post(notification) => service.post(notification),
                NotificationRequest::Withdraw(id) => service.withdraw(id.as_str()),
            }
        }
    });
    if dispatched.is_none() {
        // Only reachable from a re-entrant dispatch (the service is borrowed
        // for a post already in progress) or during thread teardown. Neither
        // happens in the run loops as written; say so if it ever does.
        crate::plog_warn!(
            "[notifications] {count} request(s) dropped: the notification service was busy"
        );
    }
}

/// Handles `CallbackInfo::request_notification_permission` on the main thread and
/// reports the result asynchronously to `Capability::Notifications`.
pub(crate) fn request_permission() {
    if HEADLESS.load(Ordering::Relaxed) {
        // Every post is recorded: as granted as it gets.
        push_async_result(
            Capability::Notifications,
            PermissionState::Granted(PermissionQuality::Full),
        );
        return;
    }
    platform_request_permission();
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn platform_request_permission() {
    apple::request_permission();
}

#[cfg(all(target_os = "android", feature = "jni"))]
fn platform_request_permission() {
    android::request_permission();
}

/// freedesktop has no permission to ask for: notifications can be shown if a
/// server answers, and cannot otherwise - which no prompt changes.
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn platform_request_permission() {
    let (available, _, _) = linux::probe();
    push_async_result(
        Capability::Notifications,
        if available {
            PermissionState::Granted(PermissionQuality::Full)
        } else {
            PermissionState::Restricted
        },
    );
}

/// Windows has no prompt either; the toast notifier says whether the user
/// (or a policy) turned this app's notifications off.
#[cfg(target_os = "windows")]
fn platform_request_permission() {
    push_async_result(Capability::Notifications, windows::permission_state());
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    all(target_os = "linux", not(target_arch = "wasm32")),
    all(target_os = "android", feature = "jni")
)))]
fn platform_request_permission() {
    push_async_result(Capability::Notifications, PermissionState::Restricted);
}

/// Per-iteration run-loop pump: dispatches queued requests, polls OS events, and
/// returns routed deliveries (deferred ones first) for [`invoke_deliveries`], or
/// [`defer_deliveries`] if no window is open.
#[must_use]
pub fn pump_notifications() -> Vec<NotificationDelivery> {
    let Some(services) = process_app::services() else {
        return Vec::new();
    };
    dispatch_queued_requests(&services);
    let notifications = &services.notifications;
    let mut out = notifications.drain_notification_deliveries();
    let started = SERVICE
        .try_with(|cell| cell.try_borrow().map(|s| s.is_some()).unwrap_or(false))
        .unwrap_or(false);
    if !started && !notifications.has_queued_events() {
        return out;
    }
    let routed = with_service(|service| {
        service.post_due();
        service.pump_platform();
        let events = notifications.drain_notification_events();
        if events.is_empty() {
            return Vec::new();
        }
        service
            .registry
            .set_app_handler(notifications.app_notification_handler());
        service.registry.route(events)
    })
    .unwrap_or_default();
    out.extend(routed);
    out
}

/// Defers deliveries until a window is available (drops newest with a warning if bounded
/// capacity is exceeded).
pub fn defer_deliveries(deliveries: Vec<NotificationDelivery>) {
    let count = deliveries.len();
    let mut dropped = 0usize;
    let services = process_app::services();
    for delivery in deliveries {
        let parked = services
            .as_ref()
            .is_some_and(|s| s.notifications.queue_notification_delivery(delivery));
        if !parked {
            dropped += 1;
        }
    }
    if dropped > 0 {
        crate::plog_warn!(
            "[notifications] {dropped} of {count} event(s) dropped: no window to run them \
             against, and the queue of waiting ones is full"
        );
    } else {
        crate::plog_debug!(
            "[notifications] {count} event(s) wait for a window to run against"
        );
    }
}

/// Returns `true` if notifications, requests, or events need polling (Linux run loops
/// monitor the D-Bus socket and `loop_waker::must_not_park` instead).
#[must_use]
pub fn needs_polling() -> bool {
    let live = SERVICE
        .try_with(|cell| {
            cell.try_borrow()
                .map(|s| s.as_ref().is_some_and(|s| s.registry.live_count() > 0))
                .unwrap_or(false)
        })
        .unwrap_or(false);
    live || process_app::services().is_some_and(|services| {
        services.notifications.has_queued_requests() || services.notifications.has_queued_events()
    })
}

/// Tear the backend down before the process exits: on Windows this removes
/// the notify icon, which the shell would otherwise leave in the
/// notification area until the mouse passes over it.
pub fn shutdown() {
    let _ = SERVICE.try_with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            if let Some(service) = slot.as_mut() {
                service.shutdown();
            }
            *slot = None;
        }
    });
}

/// Executes routed notification callbacks against `window` via `invoke_menu_callback`
/// with `CallbackInfo::get_notification_event` populated; returns whether a repaint was
/// requested (callers trigger redraw because `request_redraw` is outside `PlatformWindow`).
pub(crate) fn invoke_deliveries<W: crate::desktop::shell2::common::event::PlatformWindow>(
    window: &mut W,
    deliveries: Vec<NotificationDelivery>,
) -> bool {
    use azul_core::events::ProcessEventResult;

    use crate::desktop::shell2::common::event::MenuInvocation;

    let mut needs_redraw = false;
    // The window's handle on the App's notification queues: the slot its callbacks read the
    // event from.
    let channels = window
        .get_layout_window()
        .map(|lw| lw.app_services.notifications.clone());
    for delivery in deliveries {
        let NotificationDelivery { callback, event } = delivery;
        let menu_callback = azul_core::menu::CoreMenuCallback {
            refany: callback.refany,
            callback: callback.callback,
        };
        let run = || {
            window.invoke_menu_callback(
                menu_callback,
                MenuInvocation::Native {
                    site: "notification",
                },
            )
        };
        let result = match &channels {
            Some(slot) => slot.with_current_notification_event(&event, run),
            None => run(),
        };
        if !matches!(result, ProcessEventResult::DoNothing) {
            needs_redraw = true;
        }
    }
    needs_redraw
}

fn cap(available: bool, backend: String, reason: String) -> PlatformCapability {
    PlatformCapability {
        available,
        backend: AzString::from(backend),
        reason: AzString::from(reason),
    }
}

/// Queries the process environment directly for `AZ_BACKEND=headless` when probing
/// before `App::create` has initialized `HEADLESS`.
fn headless_asked_of_the_process() -> bool {
    let shell = crate::desktop::shell_settings::ShellSettings::from_lookup(
        &crate::env::ProcessEnv::new(),
    );
    crate::desktop::shell2::common::compositor::AzBackend::headless_selected_by(
        shell.backend.as_deref(),
    )
}

/// Probes `PlatformCapability::notifications()` non-destructively without starting any
/// backend (on macOS, avoids touching `UNUserNotificationCenter` before bundle checks pass).
#[must_use]
pub fn probe() -> PlatformCapability {
    // Check process env directly if probing before `App::create` initializes `HEADLESS`.
    if HEADLESS.load(Ordering::Relaxed) || headless_asked_of_the_process() {
        return cap(
            false,
            "headless (recorded)".to_string(),
            "no notification server in a headless run: posts are recorded for tests and the \
             `assert_notification` E2E assertion instead"
                .to_string(),
        );
    }
    platform_probe()
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn platform_probe() -> PlatformCapability {
    let (available, reason) = apple::probe();
    cap(available, "UNUserNotificationCenter".to_string(), reason)
}

#[cfg(all(target_os = "android", feature = "jni"))]
fn platform_probe() -> PlatformCapability {
    let (available, reason) = android::probe();
    cap(
        available,
        "NotificationManager (AzulNotifications.java)".to_string(),
        reason,
    )
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn platform_probe() -> PlatformCapability {
    let (available, backend, reason) = linux::probe();
    cap(available, backend, reason)
}

#[cfg(target_os = "windows")]
fn platform_probe() -> PlatformCapability {
    let (available, backend, reason) = windows::probe();
    cap(available, backend, reason)
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    all(target_os = "linux", not(target_arch = "wasm32")),
    all(target_os = "android", feature = "jni")
)))]
fn platform_probe() -> PlatformCapability {
    cap(false, "none".to_string(), UNSUPPORTED.to_string())
}
