//! The Help page's texts: two parts in English and German, each a Markdown document with a
//! title. No window.

use super::*;

#[test]
fn every_part_has_a_title_in_both_languages() {
    for parts in [&EN, &DE] {
        for part in parts {
            assert!(part.starts_with("# "), "{}", &part[..40]);
            assert!(part.len() > 500);
        }
    }
    crate::l10n::in_english();
    azul_appkit::l10n::set_locale("en-US");
    assert!(markdown(0).starts_with("# Using AzCtl"));
    azul_appkit::l10n::set_locale("de-DE");
    assert!(markdown(0).starts_with("# AzCtl benutzen"));
    assert_eq!(markdown(99), DE[1], "past the end: the last part");
    azul_appkit::l10n::set_locale("en-US");
}

/// The third part is the architecture document, the same in every language.
#[test]
fn the_third_part_is_the_architecture() {
    assert_eq!(crate::pages::HELP_SECTIONS[ARCHITECTURE_SECTION].title, "azctl-help-section-architecture");
    assert!(ARCHITECTURE.starts_with("# Azlin architecture"));
    for locale in ["en-US", "de-DE"] {
        azul_appkit::l10n::set_locale(locale);
        assert_eq!(markdown(ARCHITECTURE_SECTION), ARCHITECTURE);
    }
    azul_appkit::l10n::set_locale("en-US");
}

/// The Help page sends the operator to a page or a button, never to an azctl command in a
/// terminal.
#[test]
fn the_help_names_no_azctl_command_to_type() {
    for part in EN.iter().chain(DE.iter()) {
        assert!(!part.contains("`azctl "), "{part}");
        for line in part.lines() {
            let azctl_line = line.contains("azctl ") && (line.contains("--") || line.contains("terminal") || line.contains("Terminal"));
            assert!(!azctl_line, "{line}");
        }
    }
}
