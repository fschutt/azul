//! File's pages: the names of the rows, their ids and the PDF's name.

use super::*;

/// A subject becomes a file name of letters, digits and dashes; nothing usable is
/// "message".
#[test]
fn a_subject_becomes_a_safe_pdf_name() {
    assert_eq!(pdf_name("Re: Garden plan for October"), "Re-Garden-plan-for-October");
    assert_eq!(pdf_name("  ../../etc/passwd  "), "etc-passwd");
    assert_eq!(pdf_name("Grüße aus München"), "Gr-e-aus-M-nchen");
    assert_eq!(pdf_name(""), "message");
    assert_eq!(pdf_name("???"), "message");
    assert!(pdf_name(&"x".repeat(200)).len() <= 60);
}

/// Every row of the list has a glyph, an id name and words in both languages, and the page ids are the names.
#[test]
fn every_row_has_a_glyph_a_name_for_its_id_and_its_words() {
    assert_eq!((ICONS.len(), NAMES.len()), (NAV.len(), NAV.len()));
    let english = include_str!("../resources/en.ftl");
    let german = include_str!("../resources/de.ftl");
    for (row, key) in NAV.iter().enumerate() {
        assert!(!ICONS[row].is_empty(), "{key} has no glyph");
        let line = format!("{key} =");
        assert!(english.lines().any(|l| l.starts_with(&line)), "en.ftl has no {key}");
        assert!(german.lines().any(|l| l.starts_with(&line)), "de.ftl has no {key}");
        assert_eq!(ids::backstage_page(NAMES[row]).as_str(), format!("__azmail_backstage-{}", NAMES[row]));
    }
    assert_eq!(NAMES[PAGE_OPTIONS], "options");
    assert_eq!(NAMES[PAGE_EXIT], "exit");
}

/// The wizard and Account Settings light Info; the other pages light themselves.
#[test]
fn the_account_pages_light_info() {
    assert_eq!(nav_item(PAGE_ADD_ACCOUNT), PAGE_INFO);
    assert_eq!(nav_item(PAGE_SETTINGS), PAGE_INFO);
    assert_eq!(nav_item(PAGE_MIGRATE), PAGE_INFO);
    assert_eq!(nav_item(PAGE_RULES), PAGE_INFO);
    assert_eq!(nav_item(PAGE_SPAM), PAGE_INFO);
    assert_eq!(nav_item(PAGE_PRINT), PAGE_PRINT);
    assert_eq!(nav_item(PAGE_HELP), PAGE_HELP);
    assert_eq!(nav_item(PAGE_EXIT), PAGE_EXIT);
}
