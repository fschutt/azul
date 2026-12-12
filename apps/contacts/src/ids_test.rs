//! The names the window gives its parts: the app's prefix on every one, the made ones by their stems.

use super::*;

#[test]
fn every_name_carries_the_app_prefix() {
    for name in [FRAME, RIBBON, SIDEBAR, PREVIEW, CONTACT_ROW_CLASS, CARD_NAME, EDIT_SAVE, IMPORT_RUN, SET_SORT] {
        assert!(name.as_str().starts_with(PREFIX), "{}", name.as_str());
    }
    assert_eq!(edit_phone(2).as_str(), "__azcontacts_edit-phone-2");
    assert_eq!(import_column(0).as_str(), "__azcontacts_import-column-0");
    assert_eq!(card_call(1).as_str(), "__azcontacts_card-call-1");
    assert_eq!(card_mail(0).as_str(), "__azcontacts_card-mail-0");
}

#[test]
fn the_section_ids_name_the_letters() {
    assert_eq!(section('A').as_str(), "__azcontacts_section-A");
    assert_eq!(section('#').as_str(), "__azcontacts_section-hash");
    assert_eq!(jump('#').as_str(), "__azcontacts_jump-hash");
}

#[test]
fn a_contacts_row_is_named_by_its_uid() {
    assert_eq!(row("a71c0000-0000-4069").as_str(), "__azcontacts_row-a71c0000-0000-4069");
}
