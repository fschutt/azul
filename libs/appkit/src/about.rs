//! What an app's About section says (build ledger F6).
//!
//! The facts, as label / value rows, so the settings page's About section
//! and the About box (azul's `AboutDialog`, `ui::about_modal`) show the same
//! thing.

use std::path::Path;

/// The facts of one app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AboutInfo {
    /// `AzCalculator`.
    pub name: &'static str,
    /// The crate version (`env!("CARGO_PKG_VERSION")`).
    pub version: &'static str,
    /// One sentence: what the app is for.
    pub summary: &'static str,
    /// `MIT`.
    pub license: &'static str,
    /// The app's folder in the data root (`calculator`).
    pub app_folder: &'static str,
}

/// The credit of azul's own icons, which every app draws: (what, its license).
pub const MATERIAL_ICONS_CREDIT: (&str, &str) = ("Material Icons (Google)", "Apache-2.0");

/// The icon sets compiled into the app, each as (what, its license), the first one searched
/// first. This build has the `haiku-icons` feature: Haiku's icons come before the Material ones.
#[cfg(feature = "haiku-icons")]
pub static ICON_CREDITS: &[(&str, &str)] = &[azul_icons_haiku::CREDIT, MATERIAL_ICONS_CREDIT];

/// The icon sets compiled into the app, each as (what, its license), the first one searched
/// first. Without the `haiku-icons` feature there is one: azul's Material Icons.
#[cfg(not(feature = "haiku-icons"))]
pub static ICON_CREDITS: &[(&str, &str)] = &[MATERIAL_ICONS_CREDIT];

/// The About rows: version, license, where the data lives, the toolkit and the icon
/// sets ([`ICON_CREDITS`]).
#[must_use]
pub fn about_rows(info: &AboutInfo, data_root: &Path) -> Vec<(String, String)> {
    about_rows_with_fonts(info, data_root, &[])
}

/// The About rows of [`about_rows`], and after them one row for the typefaces the app ships
/// (`fonts`: each as (what, its license), from [`crate::ui::add_font_credit`]); none, no row.
#[must_use]
pub fn about_rows_with_fonts(
    info: &AboutInfo,
    data_root: &Path,
    fonts: &[(String, String)],
) -> Vec<(String, String)> {
    let icons: Vec<String> = ICON_CREDITS
        .iter()
        .map(|(what, license)| format!("{what}, {license}"))
        .collect();
    let mut rows = vec![
        ("kit-about-version".to_string(), info.version.to_string()),
        ("kit-about-license".to_string(), info.license.to_string()),
        (
            "kit-about-data-folder".to_string(),
            crate::data::local_path(data_root, info.app_folder)
                .display()
                .to_string(),
        ),
        ("kit-about-built-with".to_string(), "azul (azul.rs)".to_string()),
        ("kit-about-icons".to_string(), icons.join("; ")),
    ];
    if !fonts.is_empty() {
        let shipped: Vec<String> = fonts
            .iter()
            .map(|(what, license)| format!("{what}, {license}"))
            .collect();
        rows.push(("kit-about-fonts".to_string(), shipped.join("; ")));
    }
    rows
}

/// The window title: the app's name, with the screen when it is not the main one.
#[must_use]
pub fn window_title(app: &str, screen: Option<&str>) -> String {
    match screen.map(str::trim).filter(|s| !s.is_empty()) {
        Some(screen) => format!("{screen} - {app}"),
        None => app.to_string(),
    }
}

#[cfg(test)]
#[path = "about_fonts_test.rs"]
mod fonts_test;

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: AboutInfo = AboutInfo {
        name: "AzTest",
        version: "0.1.0",
        summary: "tests",
        license: "MIT",
        app_folder: "test",
    };

    #[test]
    fn the_about_rows_name_the_version_license_and_data_folder() {
        let rows = about_rows(&INFO, Path::new("/data"));
        let labels: Vec<&str> = rows.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "kit-about-version",
                "kit-about-license",
                "kit-about-data-folder",
                "kit-about-built-with",
                "kit-about-icons"
            ]
        );
        // Every app says which icons it ships: Material Icons, and Haiku's only when they are in.
        #[cfg(not(feature = "haiku-icons"))]
        assert_eq!(rows[4].1, "Material Icons (Google), Apache-2.0");
        #[cfg(feature = "haiku-icons")]
        assert_eq!(
            rows[4].1,
            "Haiku's icon set (Haiku, Inc.), MIT; Material Icons (Google), Apache-2.0"
        );
        assert_eq!(rows[0].1, "0.1.0");
        assert_eq!(
            rows[2].1,
            std::path::PathBuf::from("/data/test").display().to_string()
        );
    }

    #[test]
    fn the_title_names_the_screen_before_the_app() {
        assert_eq!(window_title("AzTest", None), "AzTest");
        assert_eq!(
            window_title("AzTest", Some("Settings")),
            "Settings - AzTest"
        );
        assert_eq!(window_title("AzTest", Some(" ")), "AzTest");
    }
}
