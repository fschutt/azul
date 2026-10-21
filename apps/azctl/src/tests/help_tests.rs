//! The Help page's texts: three parts in English and German, each a Markdown document with a
//! title, and the runbooks name the pages they send the operator to. No window.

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
    assert_eq!(markdown(99), DE[2], "past the end: the last part");
    azul_appkit::l10n::set_locale("en-US");
}

#[test]
fn the_runbooks_send_the_operator_to_pages_azctl_has() {
    for (runbooks, pages) in [
        (EN[1], ["Health", "Alerts", "Servers & disks", "Keys & secrets", "Customers", "Releases"]),
        (DE[1], ["Zustand", "Alarme", "Server & Festplatten", "Schlüssel & Geheimnisse", "Kunden", "Releases"]),
    ] {
        for page in pages {
            assert!(runbooks.contains(&format!("**{page}")), "{page}");
        }
    }
}
