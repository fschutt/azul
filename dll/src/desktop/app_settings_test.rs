use azul_css::env::{MapEnv, NoEnv};

use super::*;

#[test]
fn the_default_is_the_empty_environment_of_every_part() {
    let none = AppSettings::from_lookup(&NoEnv);
    assert_eq!(none, AppSettings::default());
    assert_eq!(none.layout, LayoutSettings::default());
    assert_eq!(none.shell, ShellSettings::default());
    assert_eq!(none.webrender, WebRenderSettings::default());
    assert_eq!(none.css, azul_css::settings::CssSettings::default());
    assert_eq!(none.core, azul_core::settings::CoreSettings::default());
}

/// Layout solver and text switches share the same environment lookup as shell settings.
#[test]
fn the_layout_settings_are_built_from_the_one_environment() {
    use azul_layout::settings::DenseTextMode;

    let env = MapEnv::new()
        .with("AZ_NO_DL_PATCH", "1")
        .with("AZ_DENSE_TEXT", "verify")
        .with("AZ_TEXT_HINTING", "0")
        .with("AZ_BACKEND", "cpu");
    let settings = AppSettings::from_lookup(&env);
    assert!(!settings.layout.solver.patching);
    assert_eq!(settings.layout.solver.dense_text, DenseTextMode::Verify);
    assert!(!settings.layout.text.hinting);
    assert_eq!(settings.shell.backend.as_deref(), Some("cpu"));
    assert_eq!(settings.layout, LayoutSettings::from_lookup(&env));
}

#[test]
fn every_part_is_built_from_the_one_environment() {
    let env = MapEnv::new()
        .with("AZ_BACKEND", "cpu")
        .with("AZ_WR_ZOOM_TILES", "0");
    let settings = AppSettings::from_lookup(&env);
    assert_eq!(settings.shell.backend.as_deref(), Some("cpu"));
    assert!(!settings.webrender.zoom_tiles);
    // the rest stays what an empty environment says
    let mut expected = AppSettings::default();
    expected.shell.backend = Some(String::from("cpu"));
    expected.webrender.zoom_tiles = false;
    assert_eq!(settings, expected);
}

#[test]
fn the_css_and_core_parts_are_built_from_the_same_environment() {
    let env = MapEnv::new()
        .with("AZ_RICING", "off")
        .with("AZ_MODE", "dark")
        .with("AZ_SUPPRESS", "var_fallback");
    let settings = AppSettings::from_lookup(&env);
    assert_eq!(settings.css.ricing, azul_css::system::RicingMode::Off);
    assert_eq!(
        settings.css.theme.mode,
        Some(azul_css::system::DarkLightMode::Dark)
    );
    assert!(settings.core.diag.suppress.contains("var_fallback"));
}

#[test]
fn a_closure_is_an_environment_too() {
    let by_closure = |name: &str| (name == "AZ_HIT_DEBUG").then(|| String::from("1"));
    assert!(AppSettings::from_lookup(&by_closure).shell.hit_debug);
}

#[test]
fn the_platform_lookups_and_the_linux_switches_come_from_the_same_environment() {
    let none = AppSettings::from_lookup(&NoEnv);
    assert_eq!(none.platform, PlatformEnv::default());
    #[cfg(az_x11)]
    assert_eq!(none.linux, LinuxSettings::default());

    let env = MapEnv::new()
        .with("HOME", "/home/u")
        .with("WAYLAND_DISPLAY", "wayland-0")
        .with("AZ_NO_PACE", "1");
    let settings = AppSettings::from_lookup(&env);
    assert_eq!(settings.platform.home(), Some("/home/u"));
    assert_eq!(settings.platform.wayland_display.as_deref(), Some("wayland-0"));
    #[cfg(az_x11)]
    assert!(settings.linux.no_pace);
    // the other parts did not see them
    assert_eq!(settings.shell, ShellSettings::default());
}

#[test]
fn the_layout_group_is_built_from_the_same_environment() {
    let env = MapEnv::new()
        .with("AZ_E2E_SHOT_DIR", "/tmp/azul-shots")
        .with("AZ_NO_DL_PATCH", "1")
        .with("AZ_DEBUG", "8765");
    let settings = AppSettings::from_lookup(&env);
    assert_eq!(
        settings.layout.e2e.shot_dir,
        Some(std::path::PathBuf::from("/tmp/azul-shots"))
    );
    assert_eq!(settings.layout.e2e.debug_port, Some(8765));
    assert!(!settings.layout.solver.patching);
    // an empty environment is the layout default
    assert_eq!(
        AppSettings::from_lookup(&NoEnv).layout,
        azul_layout::settings::LayoutSettings::default()
    );
}

/// The windows of a running app are screens: they draw the optical sizes of a variable face at
/// the steps. What `from_lookup` gives is for a host that is not a screen.
#[test]
fn the_settings_of_a_running_app_quantize_the_optical_size_and_the_environment_can_turn_it_off() {
    let plain = AppSettings::from_lookup(&NoEnv);
    assert!(!plain.layout.text.quantize_optical_size, "a tool and a test keep the exact size");

    let screens = plain.clone().for_screens(&NoEnv);
    assert!(screens.layout.text.quantize_optical_size);
    // nothing else of the settings moved
    let mut expected = plain.clone();
    expected.layout.text.quantize_optical_size = true;
    assert_eq!(screens, expected);

    let off = MapEnv::new().with("AZ_OPTICAL_SIZE_STEPS", "0");
    let screens = AppSettings::from_lookup(&off).for_screens(&off);
    assert!(!screens.layout.text.quantize_optical_size, "AZ_OPTICAL_SIZE_STEPS=0");
    assert_eq!(screens, AppSettings::from_lookup(&NoEnv).for_screens(&off));
}

/// `AZUL_HEADLESS=1` is `AZ_BACKEND=headless` for every part that asks, and gives way to a backend that is named.
#[test]
fn azul_headless_is_the_headless_backend_of_every_part() {
    use crate::desktop::shell2::common::compositor::AzBackend;

    let named = AppSettings::from_lookup(&MapEnv::new().with("AZ_BACKEND", "headless"));
    for value in ["1", "true", "yes"] {
        let alias = AppSettings::from_lookup(&MapEnv::new().with("AZUL_HEADLESS", value));
        assert_eq!(alias, named, "AZUL_HEADLESS={value}");
        assert!(AzBackend::headless_selected_by(alias.shell.backend.as_deref()));
    }
    for value in ["", "0", "off", "false"] {
        let off = AppSettings::from_lookup(&MapEnv::new().with("AZUL_HEADLESS", value));
        assert_eq!(off, AppSettings::default(), "AZUL_HEADLESS={value:?}");
    }
    let cpu = AppSettings::from_lookup(&MapEnv::new().with("AZUL_HEADLESS", "1").with("AZ_BACKEND", "cpu"));
    assert_eq!(cpu.shell.backend.as_deref(), Some("cpu"));
}

/// `AzBuilder` asks for a debug server with a key: the tests that run there come with projects of other people. Whoever names a scenario
/// at the start, or debugs their own app, runs their own.
#[test]
fn an_app_with_a_key_for_its_server_runs_the_tests_of_others() {
    use azul_core::resources::RemoteControlConfig;
    use azul_layout::settings::Scenarios;

    let with_key = RemoteControlConfig { require_key: true, ..RemoteControlConfig::default() };
    let whose = |env: &MapEnv, server: &RemoteControlConfig| AppSettings::from_lookup(env).for_server(server).layout.e2e.scenarios;
    assert_eq!(AppSettings::default().layout.e2e.scenarios, Scenarios::OfOthers, "nobody has said whose they are");
    assert_eq!(whose(&MapEnv::new(), &with_key), Scenarios::OfOthers);
    assert_eq!(whose(&MapEnv::new().with("AZ_DEBUG", "8765"), &with_key), Scenarios::OfOthers);
    assert_eq!(whose(&MapEnv::new().with("AZ_DEBUG", "8765"), &RemoteControlConfig::default()), Scenarios::Own);
    assert_eq!(whose(&MapEnv::new().with("AZ_E2E", "save.json"), &with_key), Scenarios::Own);
}
