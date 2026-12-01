//! Native desktop notifications  -  platform-agnostic model.
//!
//! The same three-layer split as the system tray ([`crate::tray`]):
//!
//! * this module is the DATA the backends agree on;
//! * `azul_layout::managers::notification` holds the queues (a callback's request out to the
//!   platform, the platform's event back in), the routing of an event to the notification it names,
//!   and the headless recorder;
//! * `azul-dll` (`desktop/notifications/`) is the OS plumbing: `UNUserNotificationCenter` on
//!   macOS, `org.freedesktop.Notifications` over D-Bus on Linux, a `Shell_NotifyIconW` balloon on
//!   Windows.
//!
//! # Why the API has this shape
//!
//! * **The APP names each notification.** macOS keys a request by a string identifier, a
//!   freedesktop server hands back a `u32` it chose itself, and Windows shows one balloon per notify
//!   icon. None of those survives as the app's handle, so [`Notification::id`] is a string the app
//!   picks: posting the same id again REPLACES the notification, `withdraw` takes it, and every
//!   [`NotificationEvent`] carries it.
//! * **The result comes back to a callback the notification carries** - exactly how a tray menu
//!   item carries its callback. The platform queues the event, the run loop routes it to the
//!   notification's [`NotificationCallback`] and invokes that against a window, and
//!   `CallbackInfo::get_notification_event` tells the callback what happened.
//! * **Every event ends the notification.** A click, an action button, a dismissal and a failure
//!   are each the LAST thing a notification reports: after any of them its callback is forgotten.
//!   That is what keeps one click from arriving twice - a freedesktop server reports `ActionInvoked`
//!   and then `NotificationClosed` for the same click.
//! * **Posting can fail, and the failure is an event** ([`NotificationEventType::Failed`], with a
//!   reason), not a silently missing banner. An unbundled macOS binary, a Linux session with no
//!   notification server, a denied permission and a full request queue all end up there.
//! * **A notification can outlive the process that posted it**, and its callback cannot. A tap
//!   that cold-launches the app (the normal case on iOS and Android, a relaunch on macOS) names a
//!   notification this process never posted. Such events - and those of a notification posted
//!   without a callback - go to the APP-LEVEL handler, `AppConfig::notification_handler`, and the
//!   one piece of app data that survives the restart is [`Notification::payload`], which comes
//!   back as [`NotificationEvent::payload`].

use azul_css::{AzString, OptionString, OptionU64};

use crate::{callbacks::CoreCallback, refany::RefAny};

/// Action button displayed on a notification.
///
/// Supported on macOS (`UNNotificationAction`) and freedesktop servers advertising `actions`;
/// omitted on Windows balloons (reported by `PlatformCapability::notifications()`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct NotificationAction {
    /// Stable identifier returned in `NotificationEvent::action_id`; must be non-empty
    /// (`"default"` is reserved for freedesktop body clicks).
    pub id: AzString,
    /// The button's text.
    pub label: AzString,
}

impl NotificationAction {
    /// Creates a notification action button with a stable callback `id` and visible `label`.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `NotificationAction` instance ready for configuration or use.
    #[must_use]
    pub const fn create(id: AzString, label: AzString) -> Self {
        Self { id, label }
    }
}

impl_option!(
    NotificationAction,
    OptionNotificationAction,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    NotificationAction,
    NotificationActionVec,
    NotificationActionVecDestructor,
    NotificationActionVecDestructorType,
    NotificationActionVecSlice,
    OptionNotificationAction
);
impl_vec_debug!(NotificationAction, NotificationActionVec);
impl_vec_clone!(
    NotificationAction,
    NotificationActionVec,
    NotificationActionVecDestructor
);
impl_vec_partialeq!(NotificationAction, NotificationActionVec);

/// What a notification sounds like.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C, u8)]
// The C API's repr(C) sound: boxing the name would change its ABI.
#[allow(variant_size_differences)]
pub enum NotificationSound {
    /// The platform's notification sound.
    #[default]
    Default,
    /// No sound. (freedesktop `suppress-sound`, Windows `NIIF_NOSOUND`.)
    Silent,
    /// A named sound: an `.aiff`/`.caf` in the app bundle's resources on
    /// macOS, a freedesktop sound-theme name (`"message-new-instant"`) on
    /// Linux. Windows plays its default sound.
    Named(AzString),
}

/// Callback and user data invoked for notification events.
///
/// Routed on the run loop like `CoreMenuCallback` using a `CallbackInfo` from the most
/// recently focused window (or oldest window), allowing state updates and `Update::RefreshDom`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct NotificationCallback {
    /// Handed to the callback when an event for this notification arrives.
    pub refany: RefAny,
    /// Reads the event with `CallbackInfo::get_notification_event`.
    pub callback: CoreCallback,
}

impl_option!(
    NotificationCallback,
    OptionNotificationCallback,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// A native notification, as posted by `CallbackInfo::post_notification`.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct Notification {
    /// Application-assigned notification identifier (`withdraw_notification` key and replacement
    /// key; empty strings receive a generated ID that cannot be withdrawn).
    pub id: AzString,
    /// The bold first line.
    pub title: AzString,
    /// The text under the title. May be empty.
    pub body: AzString,
    /// Path to an icon image file (PNG is widely supported; Windows uses `.ico`) or a freedesktop
    /// icon-theme name on Linux; the system still displays the app icon.
    pub icon: OptionString,
    /// Buttons, in order. See `NotificationAction` for where they appear.
    pub actions: NotificationActionVec,
    /// Sound cue policy played when the OS presents this notification.
    pub sound: NotificationSound,
    /// Persistent application payload echoed back in `NotificationEvent::payload` (empty for none).
    ///
    /// Unlike `RefAny`, this string travels with the notification across process restarts (via
    /// macOS/iOS `userInfo`, Android `Intent`, or Windows toast launch arguments).
    pub payload: AzString,
    /// Per-notification event callback; `None` falls back to `AppConfig::notification_handler` if
    /// set, or ignores events otherwise.
    pub callback: OptionNotificationCallback,
    /// Scheduled delivery timestamp in UTC milliseconds since the Unix epoch (`None` or timestamps
    /// under 1 second away deliver immediately).
    ///
    /// - OS-scheduled even after exit on macOS/iOS (`UNTimeIntervalNotificationTrigger`) and
    ///   Windows (scheduled toast, ~5-minute window); held in-process on Linux, Android, and
    ///   Windows balloons.
    /// - Withdrawing the notification ID cancels delivery; repeating notifications must be
    ///   scheduled per occurrence.
    pub deliver_at: OptionU64,
}

impl Notification {
    /// A notification with a title, no body, no icon, no actions, the
    /// platform's default sound and no callback.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Notification` instance ready for configuration or use.
    #[must_use]
    pub const fn create(id: AzString, title: AzString) -> Self {
        Self {
            id,
            title,
            body: AzString::from_const_str(""),
            icon: OptionString::None,
            actions: NotificationActionVec::from_const_slice(&[]),
            sound: NotificationSound::Default,
            payload: AzString::from_const_str(""),
            callback: OptionNotificationCallback::None,
            deliver_at: OptionU64::None,
        }
    }

    /// Show it at `unix_ms` (milliseconds since 1970, UTC) instead of now -
    /// see `Notification::deliver_at`.
    ///
    /// # Arguments
    ///
    /// * `unix_ms` - Unix ms value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `deliver at` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_deliver_at(mut self, unix_ms: u64) -> Self {
        self.deliver_at = OptionU64::Some(unix_ms);
        self
    }

    /// See `Notification::payload`.
    ///
    /// # Arguments
    ///
    /// * `payload` - Payload string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `payload` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_payload(mut self, payload: AzString) -> Self {
        self.payload = payload;
        self
    }

    /// Sets the notification body message and returns the updated builder.
    ///
    /// # Arguments
    ///
    /// * `body` - Body string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `body` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_body(mut self, body: AzString) -> Self {
        self.body = body;
        self
    }

    /// See `Notification::icon`.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `icon` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_icon(mut self, path: AzString) -> Self {
        self.icon = OptionString::Some(path);
        self
    }

    /// Append one button.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `action` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_action(mut self, id: AzString, label: AzString) -> Self {
        let mut actions = self.actions.as_ref().to_vec();
        actions.push(NotificationAction::create(id, label));
        self.actions = NotificationActionVec::from_vec(actions);
        self
    }

    /// Replace all buttons.
    ///
    /// # Arguments
    ///
    /// * `actions` - Actions parameter (`NotificationActionVec`, passed as `NotificationActionVec`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `actions` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_actions(mut self, actions: NotificationActionVec) -> Self {
        self.actions = actions;
        self
    }

    /// Sets the notification sound behavior and returns the updated builder.
    ///
    /// # Arguments
    ///
    /// * `sound` - Sound parameter (`NotificationSound`, passed as `NotificationSound`).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `sound` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_sound(mut self, sound: NotificationSound) -> Self {
        self.sound = sound;
        self
    }

    /// Report this notification's click / action / dismissal / failure to
    /// `callback`, with `data`. Inside it, `CallbackInfo::get_notification_event`
    /// says which of them it was.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `Notification::with_callback` (`CallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Notification` with `callback` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_callback<I: Into<CoreCallback>>(mut self, data: RefAny, callback: I) -> Self {
        self.callback = OptionNotificationCallback::Some(NotificationCallback {
            refany: data,
            callback: callback.into(),
        });
        self
    }
}

/// What happened to a notification.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum NotificationEventType {
    /// The user clicked the notification itself (not one of its buttons).
    Activated,
    /// The user clicked a button; `NotificationEvent::action_id` says which.
    ActionInvoked,
    /// Notification closed without clicking (user-dismissed, expired, or hidden);
    /// `NotificationEvent::reason` gives details on freedesktop and Windows (macOS reports only
    /// manual Notification Center clears).
    Dismissed,
    /// Notification could not be displayed; `NotificationEvent::reason` gives the cause (such as
    /// missing server, unbundled macOS binary, denied permission, or unsupported target).
    Failed,
}

/// One thing that happened to a posted notification. Every event is the
/// notification's last (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct NotificationEvent {
    /// `Notification::id` of the notification it happened to.
    pub notification_id: AzString,
    /// For `NotificationEventType::ActionInvoked`: the button's
    /// `NotificationAction::id`. Empty otherwise.
    pub action_id: AzString,
    /// For `Dismissed` and `Failed`: a human-readable why, where known.
    /// Empty otherwise.
    pub reason: AzString,
    /// `Notification::payload` associated with this notification, restored from platform launch
    /// data (`userInfo`, Android extras, or toast arguments) when launching a new process.
    pub payload: AzString,
    /// What happened.
    pub kind: NotificationEventType,
    /// `true` if tapping this notification launched the application process.
    ///
    /// Set from platform launch metadata on Android (`Intent`), macOS
    /// (`NSApplicationLaunchUserNotificationKey`), and Windows COM toast activation
    /// (`-ToastActivated`), and on iOS for the first response arriving before initial activation
    /// (`false` on Linux).
    pub launched_app: bool,
}

impl NotificationEvent {
    /// Constructs a notification activation event indicating the user tapped the notification body.
    ///
    /// # Arguments
    ///
    /// * `notification_id` - Notification id string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NotificationEvent` instance initialized via `activated` (for example `NotificationEvent::activated(...)`).
    #[must_use]
    pub const fn activated(notification_id: AzString) -> Self {
        Self {
            kind: NotificationEventType::Activated,
            notification_id,
            action_id: AzString::from_const_str(""),
            reason: AzString::from_const_str(""),
            payload: AzString::from_const_str(""),
            launched_app: false,
        }
    }

    /// Constructs a notification event indicating the user clicked action button `action_id`.
    ///
    /// # Arguments
    ///
    /// * `notification_id` - Notification id string (for example `"Hello"`).
    /// * `action_id` - Action id string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NotificationEvent` instance initialized via `action_invoked` (for example `NotificationEvent::action_invoked(...)`).
    #[must_use]
    pub const fn action_invoked(notification_id: AzString, action_id: AzString) -> Self {
        Self {
            kind: NotificationEventType::ActionInvoked,
            notification_id,
            action_id,
            reason: AzString::from_const_str(""),
            payload: AzString::from_const_str(""),
            launched_app: false,
        }
    }

    /// Constructs a notification dismissal event with no platform reason string.
    ///
    /// # Arguments
    ///
    /// * `notification_id` - Notification id string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NotificationEvent` instance initialized via `dismissed` (for example `NotificationEvent::dismissed(...)`).
    #[must_use]
    pub const fn dismissed(notification_id: AzString) -> Self {
        Self {
            kind: NotificationEventType::Dismissed,
            notification_id,
            action_id: AzString::from_const_str(""),
            reason: AzString::from_const_str(""),
            payload: AzString::from_const_str(""),
            launched_app: false,
        }
    }

    /// A dismissal with the platform's reason attached.
    ///
    /// # Arguments
    ///
    /// * `notification_id` - Notification id string (for example `"Hello"`).
    /// * `reason` - Reason string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NotificationEvent` instance initialized via `dismissed_because` (for example `NotificationEvent::dismissed_because(...)`).
    #[must_use]
    pub const fn dismissed_because(notification_id: AzString, reason: AzString) -> Self {
        Self {
            kind: NotificationEventType::Dismissed,
            notification_id,
            action_id: AzString::from_const_str(""),
            reason,
            payload: AzString::from_const_str(""),
            launched_app: false,
        }
    }

    /// Constructs a notification delivery failure event carrying the platform `reason`.
    ///
    /// # Arguments
    ///
    /// * `notification_id` - Notification id string (for example `"Hello"`).
    /// * `reason` - Reason string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `NotificationEvent` instance initialized via `failed` (for example `NotificationEvent::failed(...)`).
    #[must_use]
    pub const fn failed(notification_id: AzString, reason: AzString) -> Self {
        Self {
            kind: NotificationEventType::Failed,
            notification_id,
            action_id: AzString::from_const_str(""),
            reason,
            payload: AzString::from_const_str(""),
            launched_app: false,
        }
    }
}

impl_option!(
    NotificationEvent,
    OptionNotificationEvent,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
