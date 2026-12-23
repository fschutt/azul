//! The About's Fonts row: the typefaces an app ships and whose licenses ask for a credit, said
//! after the icons. An app that ships none has no such row.

use std::path::Path;

use super::*;

const APP: AboutInfo = AboutInfo {
    name: "AzFonts",
    version: "0.1.0",
    summary: "tests",
    license: "MIT",
    app_folder: "fonts",
};

fn credit(what: &str, license: &str) -> (String, String) {
    (what.to_string(), license.to_string())
}

#[test]
fn an_app_with_no_font_credit_has_no_fonts_row() {
    let root = Path::new("/data");
    assert_eq!(about_rows_with_fonts(&APP, root, &[], ""), about_rows(&APP, root));
    assert!(about_rows(&APP, root).iter().all(|(label, _)| label != "kit-about-fonts"));
}

#[test]
fn the_fonts_an_app_ships_are_one_row_after_the_icons() {
    let root = Path::new("/data");
    let fonts = [
        credit("EB Garamond (The EB Garamond Project Authors)", "SIL OFL 1.1"),
        credit("AzCalc Math (derived from DejaVu Sans)", "Bitstream Vera license"),
    ];
    let rows = about_rows_with_fonts(&APP, root, &fonts, "");
    let plain = about_rows(&APP, root);
    assert_eq!(rows.len(), plain.len() + 1);
    assert_eq!(rows[..plain.len()], plain[..], "the other rows stay as they are");
    assert_eq!(
        rows.last(),
        Some(&(
            "kit-about-fonts".to_string(),
            "EB Garamond (The EB Garamond Project Authors), SIL OFL 1.1; AzCalc Math (derived from DejaVu Sans), Bitstream Vera license"
                .to_string()
        ))
    );
}

/// A style file of this person: its theme, version, path, and how many of its rules hold.
#[cfg(feature = "look")]
fn style_file(theme: &str, version: &str, path: &str, state: RiceFileState, live_rules: usize) -> RiceFileStatus {
    RiceFileStatus {
        path: path.into(),
        theme: theme.into(),
        version: version.into(),
        app: "".into(),
        requires: "".into(),
        requires_check: "".into(),
        note: "".into(),
        first_rule: 0,
        rule_count: 4,
        live_rules,
        inert_rules: 4 - live_rules,
        state,
        priority: azul::css::RicePriority::App,
        rule_priority: 0,
        per_app: false,
        requires_ok: true,
    }
}

#[cfg(feature = "look")]
#[test]
fn the_about_rows_name_the_style_files_that_changed_the_look_and_no_others() {
    let files = [
        style_file("nord", "1.2", "/css/nord/a.css", RiceFileState::Applied, 3),
        style_file("nord", "1.2", "/css/nord/b.css", RiceFileState::Applied, 1),
        style_file("", "", "/css/mine.css", RiceFileState::Applied, 1),
        style_file("dark", "", "/css/dark/a.css", RiceFileState::Applied, 0),
        style_file("other", "", "/css/other/a.css", RiceFileState::OtherApp, 0),
    ];
    let look = look_changed_by(&files);
    assert_eq!(look, "nord 1.2, mine.css");
    let rows = about_rows_with_fonts(&APP, Path::new("/data"), &[], &look);
    assert_eq!(rows.last(), Some(&(String::from("kit-about-look"), look)));
    assert_eq!(look_changed_by(&[]), "");
}
