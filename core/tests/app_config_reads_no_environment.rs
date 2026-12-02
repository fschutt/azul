//! Verifies that `azul_core::app::AppConfig::create` ignores process environment variables
//! (environment reads live in `TextAntialiasing::from_lookup` and `azul_dll::env`).
//! Runs in a dedicated integration-test binary so env vars can be set without racing other tests.

#![cfg(feature = "std")]

use azul_core::resources::{AppConfig, TextAntialiasMode, TextAntialiasing};

#[test]
fn the_config_is_the_same_whatever_the_environment_holds() {
    let before = AppConfig::create().text_antialiasing;
    assert_eq!(before, TextAntialiasing::default());

    std::env::set_var("AZ_TEXT_AA", "grayscale");
    std::env::set_var("AZ_LCD_CONTRAST", "77");
    std::env::set_var("AZ_LCD_PRETILE", "0");

    let config = AppConfig::create();
    assert_eq!(
        config.text_antialiasing,
        TextAntialiasing::default(),
        "AppConfig::create read the process environment"
    );
    assert_eq!(
        AppConfig::default().text_antialiasing,
        TextAntialiasing::default()
    );

    // The environment is really set: the reader that is asked for it sees it.
    let asked = TextAntialiasing::from_lookup(&|name: &str| std::env::var(name).ok());
    assert_eq!(asked.mode, TextAntialiasMode::Grayscale);
    assert_eq!(asked.lcd_contrast, 77);
    assert!(!asked.lcd_pretile);
}
