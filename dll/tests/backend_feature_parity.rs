//! Source-scanning contract tests ensuring every frame-driving backend wires shared per-frame pumps.
//!
//! Until a shared backend trait enforces these statically, scanning prevents silent per-platform
//! omissions for timers/threads, accessibility action dispatch, and runtime system theme updates.

use std::path::PathBuf;

fn backend_src(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/desktop/shell2")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// Backends that drive their own frame loop and therefore owe the shared pumps.
/// headless is included: it is the backend the E2E suite runs on, so a gap there
/// is a gap in everything the corpus claims to prove.
const FRAME_DRIVING_BACKENDS: &[&str] = &[
    "windows/mod.rs",
    "macos/mod.rs",
    "linux/x11/mod.rs",
    "linux/wayland/mod.rs",
    "ios/mod.rs",
    "android/mod.rs",
    "headless/mod.rs",
];

#[test]
fn every_backend_pumps_timers_and_threads() {
    let missing: Vec<&str> = FRAME_DRIVING_BACKENDS
        .iter()
        .copied()
        .filter(|b| !backend_src(b).contains("process_timers_and_threads()"))
        .collect();

    assert!(
        missing.is_empty(),
        "these backends never pump timers/threads, so no Timer fires, no Thread writeback is \
         collected and no animation advances on them: {missing:?}",
    );
}

/// Every frame-driving backend must implement `process_accessibility_actions` (or an explicit stub).
#[test]
fn every_backend_dispatches_accessibility_actions() {
    let missing: Vec<&str> = FRAME_DRIVING_BACKENDS
        .iter()
        .copied()
        .filter(|b| !backend_src(b).contains("process_accessibility_actions"))
        .collect();

    assert!(
        missing.is_empty(),
        "these backends never dispatch accessibility actions, so a11y is inert on them: \
         {missing:?}",
    );
}

/// Every frame-driving backend must observe runtime system theme changes and request a
/// [`RelayoutReason::ModeChange`] regeneration (directly or via `PlatformWindow::adopt_system_style`).
///
/// Platform notifications: Windows (`WM_SETTINGCHANGE | WM_THEMECHANGED`), macOS
/// (`NSView::viewDidChangeEffectiveAppearance` + poll), X11/Wayland
/// (`org.freedesktop.portal.Settings.SettingChanged` via eventfd), iOS
/// (`UITraitCollection.userInterfaceStyle`), Android (`onConfigurationChanged` + `UI_MODE_NIGHT_MASK`),
/// and headless (`HeadlessWindow::set_system_theme`).
#[test]
fn every_backend_reacts_to_a_runtime_theme_change() {
    let missing: Vec<&str> = FRAME_DRIVING_BACKENDS
        .iter()
        .copied()
        .filter(|b| {
            let src = backend_src(b);
            !src.contains("RelayoutReason::ModeChange") && !src.contains("adopt_system_style(")
        })
        .collect();

    assert!(
        missing.is_empty(),
        "these backends never request a regeneration tagged ModeChange, so a user toggling dark \
         mode sees no change until restart: {missing:?}",
    );

    // The other half of the key above: routing through the shared helper is
    // only as good as what the helper does. If this ever fails, every backend
    // in the list that delegates has silently stopped tagging its rebuild.
    let policy =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/desktop/shell2/common/event.rs");
    let policy_src = std::fs::read_to_string(&policy)
        .unwrap_or_else(|e| panic!("read {}: {e}", policy.display()));
    let adopt = policy_src
        .split_once("fn adopt_system_style(")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| {
            panic!(
                "PlatformWindow::adopt_system_style is gone from {}; the backends that delegate \
                 to it are no longer covered by the scan above",
                policy.display()
            )
        });
    // Bounded to the helper's own body — the next `fn` at the same nesting
    // starts the following method.
    let body = adopt.split("\n    fn ").next().unwrap_or(adopt);
    assert!(
        body.contains("RelayoutReason::ModeChange"),
        "PlatformWindow::adopt_system_style no longer requests a ModeChange regeneration, so \
         every backend that delegates its theme switch to it now rebuilds under some other reason \
         (or not at all) — and LayoutCallbackInfo::relayout_reason() stops telling callbacks to \
         re-read system colours",
    );
}

/// Each backend must reference its OS theme-change notification symbol in source,
/// since `adopt_system_style` can be called from constructors without runtime OS observation.
const THEME_OBSERVATION: &[(&str, &str)] = &[
    // The window message Windows broadcasts for an appearance change.
    ("windows/mod.rs", "WM_SETTINGCHANGE"),
    // AppKit's per-view announcement; the backstop poll sits behind it.
    ("macos/mod.rs", "viewDidChangeEffectiveAppearance"),
    // Both Linux backends read the portal watcher's answer through this.
    ("linux/x11/mod.rs", "adopt_observed_theme"),
    ("linux/wayland/mod.rs", "adopt_observed_theme"),
    // UIKit's trait collection, polled on the main-thread tick.
    ("ios/mod.rs", "adopt_device_appearance"),
    // Latched by the Java UI thread's onConfigurationChanged, drained here.
    ("android/mod.rs", "drain_pending_theme"),
    // No OS to hear: the injection is the ingress.
    ("headless/mod.rs", "set_system_theme"),
];

#[test]
fn every_backend_names_the_os_notification_it_observes() {
    // Every frame-driving backend must appear in THEME_OBSERVATION to verify OS notification wiring.
    let untabled: Vec<&str> = FRAME_DRIVING_BACKENDS
        .iter()
        .copied()
        .filter(|b| !THEME_OBSERVATION.iter().any(|(name, _)| name == b))
        .collect();
    assert!(
        untabled.is_empty(),
        "these frame-driving backends have no entry in THEME_OBSERVATION, so nothing checks that \
         they can hear a theme switch at all: {untabled:?}",
    );

    let missing: Vec<(&str, &str)> = THEME_OBSERVATION
        .iter()
        .copied()
        .filter(|(backend, symbol)| !backend_src(backend).contains(symbol))
        .collect();

    assert!(
        missing.is_empty(),
        "these backends no longer name the OS notification that tells them the theme changed, so \
         they can still ADOPT a new system style but nothing will ever hand them one: {missing:?}",
    );
}
