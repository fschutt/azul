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
