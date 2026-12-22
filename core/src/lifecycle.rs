//! Platform-agnostic application lifecycle event types.
//!
//! Queueing and callback dispatch live in `azul-layout`; platform shells emit events from OS
//! lifecycle hooks (`onPause`, `applicationDidEnterBackground`, etc.). Persist critical state on
//! `Paused`, since mobile OSes may terminate backgrounded processes without sending `WillTerminate`.

/// An event of the app's life, as `CallbackInfo::get_lifecycle_event` reports it inside the lifecycle handler.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum LifecycleEvent {
    /// Application left the foreground (covered by another app, screen off, or home button;
    /// Android `onPause`, iOS `applicationDidEnterBackground`); save state promptly as the process may exit.
    Paused,
    /// The app is in the foreground again (Android `onResume`, iOS `applicationWillEnterForeground`).
    Resumed,
    /// System is low on memory (Android `onTrimMemory`/`onLowMemory`, iOS
    /// `applicationDidReceiveMemoryWarning`); release regenerable caches, decoded images, and tiles.
    LowMemory,
    /// Process is about to terminate (iOS `applicationWillTerminate`, desktop quit, or Android
    /// final `onDestroy`); mobile platforms may kill the process without delivering this event.
    WillTerminate,
    /// The system gave an app that is not on the screen some seconds (`CallbackInfo::start_service`): look for news now,
    /// also when a timer of yours says it is not time yet (its clock may stand while the phone sleeps), and post a
    /// notification when there are any.
    CheckNow,
}

impl_option!(
    LifecycleEvent,
    OptionLifecycleEvent,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
