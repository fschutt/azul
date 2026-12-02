//! Integration regression tests for startup font resolution and disk cache persistence.
//!
//! Covers two failure modes:
//! 1. `should_request_fonts`: an incomplete font build with a non-empty seed cache must still
//!    block on `request_fonts()` so layout does not miss platform UI families.
//! 2. Disk manifest persistence: creating an `App` must write the font cache manifest to disk.
//!
//! Fails loudly if the host has no installed fonts rather than passing vacuously.

use std::{
    cell::RefCell,
    sync::Arc,
    time::{Duration, Instant},
};

use azul::desktop::shell2::{
    common::{layout::should_request_fonts, PlatformWindow},
    headless::HeadlessWindow,
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    dom::{Dom, NodeData},
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
};
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::{
    registry::FcFontRegistry, FcFallbackConfig, FcFont, FcFontCache, FcPattern, GenericFamily,
    OperatingSystem,
};

// 1. should_request_fonts guard

/// Tests all four combinations of `(build_complete, cache_empty)` for `should_request_fonts`.
#[test]
fn should_request_fonts_truth_table() {
    // Build finished → the cache is authoritative, don't re-request.
    assert!(
        !should_request_fonts(true, false),
        "a complete build with a populated cache must not re-request"
    );
    // Complete build with an empty cache must still request fonts.
    assert!(
        should_request_fonts(true, true),
        "an empty cache must always trigger a request"
    );
    // Incomplete build with a non-empty cache must still request fonts.
    assert!(
        should_request_fonts(false, false),
        "an INCOMPLETE build must request fonts even when the cache is non-empty — this is the \
         macOS 'no text renders' bug: two stale patterns are not an excuse to skip the blocking \
         request"
    );
    // Build running and cache empty → obviously request.
    assert!(
        should_request_fonts(false, true),
        "an incomplete build with an empty cache must request fonts"
    );
}

// 2. End-to-end check through regenerate_layout

fn mock_font_bytes() -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("layout")
        .join("tests")
        .join("fonts")
        .join("azul-mock-prop.ttf");
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {p:?}: {e}"))
}

/// Builds a minimal non-empty cache with two mock patterns and no platform UI families.
fn two_pattern_cache() -> FcFontCache {
    let bytes = mock_font_bytes();
    let cache = FcFontCache::default();
    cache.with_memory_fonts(vec![
        (
            FcPattern {
                name: Some("AzulMockA".to_string()),
                family: Some("AzulMockA".to_string()),
                ..Default::default()
            },
            FcFont {
                bytes: bytes.clone().into(),
                font_index: 0,
                id: "azul-mock-a".to_string(),
            },
        ),
        (
            FcPattern {
                name: Some("AzulMockB".to_string()),
                family: Some("AzulMockB".to_string()),
                ..Default::default()
            },
            FcFont {
                bytes: bytes.into(),
                font_index: 0,
                id: "azul-mock-b".to_string(),
            },
        ),
    ]);
    cache
}

extern "C" fn text_layout_cb(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_child(Dom::create_from_data(
        NodeData::create_text_do_not_use_without_block_level_wrapper(
            "The quick brown fox jumps over the lazy dog",
        ),
    ))
}

/// Verifies an incomplete registry build (`lazy-scout` mode) paired with a non-empty seed
/// cache still populates system UI families during layout.
#[test]
fn incomplete_build_with_nonempty_cache_still_loads_system_fonts() {
    // Discover an installed platform UI family independently before testing to avoid circular skips.
    let Some(expected) = installed_platform_ui_family() else {
        eprintln!(
            "\n=====================================================================\nSKIPPED: \
             none of {:?}'s declared sans-serif UI families\n({:?})\nare installed on this \
             machine, so there is no family whose\nresolution this test could assert. Install any \
             one of them to get\nreal coverage \
             here.\n=====================================================================\n",
            OperatingSystem::current(),
            platform_sans_serif_families(),
        );
        return;
    };
    let expected_family: &str = &expected;
    eprintln!("ground truth: {expected_family:?} is installed on this machine");

    let registry = FcFontRegistry::new();
    // Lazy scout: enumerate paths, queue no build jobs. `build_complete` can
    // then only be reached via an explicit request, making "incomplete" stable
    // instead of a race against a 190ms background scan.
    registry.set_scout_lazy(true);
    registry.spawn_scout_and_builders();

    let deadline = Instant::now() + Duration::from_secs(60);
    while !registry.is_scan_complete() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        registry.is_scan_complete(),
        "the font scout did not finish enumerating within 60s"
    );
    assert!(
        !registry.is_build_complete(),
        "lazy-scout mode must leave the build INCOMPLETE; without that this test would not \
         reproduce the buggy condition at all"
    );

    let seeded = two_pattern_cache();
    assert_eq!(seeded.len(), 2, "seed cache must hold exactly 2 patterns");

    let app_data = Arc::new(RefCell::new(RefAny::new(0u32)));
    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: text_layout_cb,
        ctx: azul_core::refany::OptionRefAny::None,
    };

    let mut window = HeadlessWindow::new(
        options,
        app_data,
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        AppConfig::default(),
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(seeded),
        Some(Arc::clone(&registry)),
    )
    .expect("HeadlessWindow construction must succeed");

    // LayoutWindow::new adds built-in mock faces, so assert by target family name rather than pattern count.
    let before = families_in(&window);
    assert!(
        !before.contains(expected_family),
        "the pre-layout cache already contains {expected_family:?}; this test cannot then prove \
         that regenerate_layout is what put it there"
    );

    window.regenerate_layout().expect("regenerate_layout");

    let after = families_in(&window);
    assert!(
        after.contains(expected_family),
        "after one layout pass the font cache still does NOT contain the system family \
         {expected_family:?}, which an independent full scan proves IS installed on this \
         machine.\nregenerate_layout never called request_fonts(): the registry build was \
         incomplete and the cache non-empty, which is exactly the condition the old `cache_empty \
         || build_complete` guard got wrong. Every UI family missed and text fell through to \
         LAST-RESORT.\ncache holds {} families after layout.",
        after.len()
    );
    eprintln!("resolved {expected_family:?} through an INCOMPLETE registry build");
}

/// The families currently present in the window's layout font cache.
fn families_in(window: &HeadlessWindow) -> std::collections::BTreeSet<String> {
    window
        .common
        .layout_window
        .as_ref()
        .expect("layout window")
        .font_manager
        .fc_cache
        .list()
        .into_iter()
        .filter_map(|(p, _)| p.family.clone())
        .collect()
}

/// Returns an installed platform sans-serif UI family from a separate eager scan, or `None` if unavailable.
fn installed_platform_ui_family() -> Option<String> {
    let probe = FcFontRegistry::new();
    probe.spawn_scout_and_builders();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !probe.is_build_complete() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        probe.is_build_complete(),
        "the ground-truth font scan did not finish within 60s"
    );
    assert!(
        !probe.list().is_empty(),
        "the ground-truth scan found ZERO fonts on this machine. This test          cannot run \
         without any installed fonts — failing loudly rather than          passing vacuously."
    );
    let installed: std::collections::BTreeSet<String> = probe
        .list()
        .into_iter()
        .filter_map(|(p, _)| p.family.clone())
        .collect();
    platform_sans_serif_families()
        .into_iter()
        .find(|f| installed.contains(f))
}

/// Returns `rust-fontconfig` default sans-serif families for the current OS.
fn platform_sans_serif_families() -> Vec<String> {
    FcFallbackConfig::os_defaults(OperatingSystem::current())
        .expand_generic(GenericFamily::SansSerif, &[])
}

// 3. App startup font cache persistence

/// Verifies `AppInternal::create` writes the font manifest in an isolated `HOME`/`XDG_CACHE_HOME` child process.
#[test]
fn app_startup_persists_the_font_cache() {
    const CHILD_ENV: &str = "AZUL_FONT_CACHE_PERSIST_CHILD";
    const TEST_NAME: &str = "app_startup_persists_the_font_cache";

    if std::env::var_os(CHILD_ENV).is_some() {
        // ---- child ----
        let _app = azul::desktop::app::AppInternal::create(RefAny::new(0u32), AppConfig::default());

        let path = rust_fontconfig::disk_cache::get_font_cache_path()
            .expect("child: get_font_cache_path returned None");
        println!("child: expecting manifest at {path:?}");

        let deadline = Instant::now() + Duration::from_secs(90);
        while !path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            path.exists(),
            "child: App creation did not persist a font manifest at {path:?}. \
             load_from_disk_cache() in AppInternal::create can therefore never hit, and every \
             launch re-scans every font on the system."
        );
        assert!(
            std::fs::metadata(&path).unwrap().len() > 0,
            "child: manifest exists but is empty"
        );
        return;
    }

    // ---- parent ----
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "azul-font-cache-test-{}-{nanos}",
        std::process::id()
    ));
    let home = root.join("home");
    std::fs::create_dir_all(home.join("Library").join("Caches")).unwrap();
    let xdg = root.join("xdg-cache");
    std::fs::create_dir_all(&xdg).unwrap();

    let exe = std::env::current_exe().expect("current_exe");
    let out = std::process::Command::new(exe)
        .args(["--exact", TEST_NAME, "--nocapture", "--test-threads", "1"])
        .env(CHILD_ENV, "1")
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", &xdg)
        .env("AZ_BACKEND", "headless")
        .output()
        .expect("spawn child test process");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let ok = out.status.success();

    let candidates = [
        home.join("Library")
            .join("Caches")
            .join("rfc")
            .join("fonts")
            .join("manifest.bin"),
        xdg.join("rfc").join("fonts").join("manifest.bin"),
        home.join(".cache")
            .join("rfc")
            .join("fonts")
            .join("manifest.bin"),
    ];
    let found: Vec<_> = candidates.iter().filter(|p| p.exists()).cloned().collect();
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        ok,
        "child process failed.\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}"
    );
    assert!(
        !found.is_empty(),
        "App startup wrote no font manifest under the redirected cache roots.\nchecked: \
         {candidates:?}\n--- child stdout ---\n{stdout}"
    );
}

// 4. App font manager configuration and bundled fonts

/// Verifies `AppSettings` text flags propagate to the app and window font managers.
#[test]
fn an_apps_font_manager_carries_the_text_settings_its_environment_asked_for() {
    use azul::desktop::{app::AppInternal, app_settings::AppSettings};
    use azul_css::env::MapEnv;
    use azul_layout::settings::TextSettings;

    let settings = AppSettings::from_lookup(
        &MapEnv::new()
            .with("AZ_TEXT_SUBPIXEL", "0")
            .with("AZ_FONT_FALLBACK_DEBUG", "1"),
    );
    assert_ne!(settings.layout.text, TextSettings::default());
    let app = AppInternal::create_with_settings(RefAny::new(0u32), AppConfig::default(), settings.clone());
    let manager = app.font_manager.as_ref().expect("the app's font manager");
    assert_eq!(manager.settings, settings.layout.text);
    assert!(!manager.settings.subpixel && manager.settings.trace_font_fallback);
    assert_eq!(manager.clone_shared().settings, settings.layout.text, "so is a window's");
    assert_eq!(*app.app_shared.settings(), settings, "the app owns what it was given");

    let other = AppInternal::create(RefAny::new(0u32), AppConfig::default());
    let other_manager = other.font_manager.as_ref().expect("the font manager of another app");
    assert_eq!(other_manager.settings, TextSettings::default());
}

/// Verifies `AppConfig::add_font` registers faces in the app's per-instance font manager and cloned windows.
#[test]
fn an_apps_shipped_face_is_in_the_font_manager_of_its_app() {
    use azul_layout::text3::cache::MemoryFontTier;

    const FAMILY: &str = "Azul App Shipped Face";
    let norm = rust_fontconfig::utils::normalize_family_name(FAMILY);
    let face = azul_layout::text3::ui_fonts::bundled_ui_fonts()[0].bytes.clone();
    let mut config = AppConfig::default();
    config.add_font(FAMILY.into(), face.into());

    let app = azul::desktop::app::AppInternal::create(RefAny::new(0u32), config);
    let manager = app.font_manager.as_ref().expect("the app's font manager");
    let faces = manager
        .memory_families
        .get(&norm)
        .expect("the family of the shipped face is indexed in the font manager of its app");
    assert_eq!(faces.len(), 1, "one face");
    assert_eq!(faces[0].tier, MemoryFontTier::Fallback, "in the tier the faces azul bundles are in");

    let window = manager.clone_shared();
    assert!(
        Arc::ptr_eq(&window.registered_fonts, &manager.registered_fonts),
        "a window of the app draws with the registered fonts of the app"
    );
    assert!(window.memory_families.contains_key(&norm));

    // Separate App instances without bundled fonts must not see the family.
    let other = azul::desktop::app::AppInternal::create(RefAny::new(0u32), AppConfig::default());
    let other_manager = other.font_manager.as_ref().expect("the font manager of another app");
    assert!(!other_manager.memory_families.contains_key(&norm));
    assert!(!Arc::ptr_eq(&other_manager.registered_fonts, &manager.registered_fonts));
}
