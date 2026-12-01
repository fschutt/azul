//! The life of the app, as the app hears of it: sent to the background, brought back, short of memory, about to end.
//!
//! The data model only. The queue and the handler live in `azul-layout` (`managers::lifecycle`), the shells raise the
//! events (`azul-dll`, `desktop/lifecycle`: Android's `onPause` / `onTrimMemory`, iOS's `applicationDidEnterBackground`
//! and `applicationDidReceiveMemoryWarning`), and the app learns of them in the handler it installs with
//! `CallbackInfo::set_lifecycle_handler`, which reads the event with `CallbackInfo::get_lifecycle_event`.
//!
//! A phone does not ask an app whether it may stop: after `Paused` the process may be ended without another word
//! (Android kills a background process whenever it needs the memory). What a person would lose - the document, the
//! drawing, the half-typed message - is written in the handler of `Paused`, not in `WillTerminate`.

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
}

impl_option!(
    LifecycleEvent,
    OptionLifecycleEvent,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
