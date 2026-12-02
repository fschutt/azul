//! Verifies that builds with the `test-hooks` Cargo feature serve hooks installed once from an
//! `EnvSource` (counterpart to `run_mode_release.rs`, which proves non-feature builds keep none).
//!
//! Skipped when `test-hooks` is disabled (`required-features` in `core/Cargo.toml`).

#![cfg(all(feature = "std", feature = "test-hooks"))]

use std::ffi::OsStr;

use azul_core::run_mode::{self, test_hooks, TestHooks};
use azul_css::env::MapEnv;

#[test]
fn a_build_with_the_feature_serves_the_hooks_installed_once() {
    // Before install, no hooks are registered or read.
    assert_eq!(test_hooks(), &TestHooks::NONE);

    let env = MapEnv::new()
        .with("AZ_BACKEND", "headless")
        .with("AZ_KEYRING", "memory")
        .with("AZ_KEYRING_FILE", "/tmp/a-stack/keyring.json")
        .with("AZ_AUTH_SESSION_REDIRECT", "cancel")
        .with("AZ_GPU_FAIL", "surface:1");
    run_mode::install(TestHooks::from_lookup(&env));

    // `black_box`: the constant is known to be true here, and a plain `assert!(true)` is what
    // clippy rejects as an assertion that can never fail.
    assert!(std::hint::black_box(run_mode::AVAILABLE));
    let hooks = test_hooks();
    assert!(hooks.fake_sign_in && hooks.open_nothing && hooks.no_biometric);
    assert!(hooks.no_sensors && hooks.no_speech && hooks.keyring_headless);
    assert!(
        hooks.mocks && !hooks.scripted,
        "a bare headless launch has no script"
    );
    assert_eq!(hooks.keyring_choice.as_deref(), Some(OsStr::new("memory")));
    assert_eq!(
        hooks.keyring_file.as_deref(),
        Some(OsStr::new("/tmp/a-stack/keyring.json"))
    );
    assert_eq!(hooks.fake_redirect.as_deref(), Some("cancel"));
    assert_eq!(hooks.gpu_fail.as_deref(), Some("surface:1"));

    // Installed once: a later install (another environment) is not seen.
    run_mode::install(TestHooks::from_lookup(&MapEnv::new()));
    assert!(std::ptr::eq(test_hooks(), hooks));
    assert!(test_hooks().fake_sign_in);
}
