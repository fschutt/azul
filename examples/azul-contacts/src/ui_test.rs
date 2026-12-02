//! The parts of the window that are plain data: the settings values, the draft of a contact, the
//! date a contact was added (kept in its own file).

use super::*;

/// An app with no kit and no contacts: what a test of the window's parts builds on.
pub(crate) fn empty_app() -> ContactsApp {
    ContactsApp::new(RefAny::new(0u8), &AppArgs::default())
}

/// An app that has the sample book read (nothing is written anywhere).
pub(crate) fn sample_app() -> ContactsApp {
    let mut app = empty_app();
    app.book = sample::sample_book();
    app.loaded = true;
    app
}

#[test]
fn a_picture_file_names_its_image_type() {
    // The photo's base64 is azul_pim::data_uri's (tested there).
    assert_eq!(image_mime("Me.PNG"), "image/png");
    assert_eq!(image_mime("me.jpg"), "image/jpeg");
}

#[test]
fn ignored_pairs_round_trip_through_the_settings_value() {
    let pairs = vec![("a".to_string(), "b".to_string()), ("c".to_string(), "d".to_string())];
    assert_eq!(write_ignored(&pairs), "a|b,c|d");
    assert_eq!(parse_ignored("a|b,c|d"), pairs);
    assert_eq!(parse_ignored(""), Vec::<(String, String)>::new());
    assert_eq!(parse_ignored("broken,|x,y|"), Vec::<(String, String)>::new());
}

#[test]
fn a_saved_draft_drops_empty_rows_and_takes_the_birthday_text() {
    let mut form = Form::new(None);
    form.draft.given = "Robin".into();
    form.draft.phones = vec![Labeled::new("mobile", " +49 151 0000 0001 "), Labeled::new("work", "  ")];
    form.draft.emails = vec![Labeled::new("home", "")];
    form.birthday_text = "14.03.".into();
    form.new_group = "Book club".into();
    let (c, problems) = finished_draft(&form);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(c.phones, vec![Labeled::new("mobile", "+49 151 0000 0001")]);
    assert!(c.emails.is_empty());
    assert_eq!(c.birthday, Some(Birthday { year: None, month: 3, day: 14 }));
    assert_eq!(c.groups, vec!["Book club"]);
    assert!(form.changed());
    form.birthday_text = "32.13.".into();
    assert_eq!(finished_draft(&form).1.len(), 1);
    let empty = Form::new(None);
    assert_eq!(finished_draft(&empty).1, vec![Text::key("azcontacts-problem-no-name")]);
    assert!(!empty.changed());
}

fn person(uid: &str, given: &str) -> Contact {
    Contact {
        uid: uid.into(),
        given: given.into(),
        ..Contact::default()
    }
}

#[test]
fn a_contact_is_dated_once_and_keeps_its_date() {
    let mut c = person("a", "Anna");
    assert_eq!(added_of(&c), None);
    mark_added(&mut c, 1_700_000_000);
    assert_eq!(added_of(&c), Some(1_700_000_000));
    mark_added(&mut c, 1_800_000_000);
    assert_eq!(added_of(&c), Some(1_700_000_000), "a dated contact is not dated again");
    assert_eq!(c.extra.iter().filter(|p| p.name == recent::PROPERTY).count(), 1);
}

#[test]
fn the_date_is_one_line_of_the_contacts_file_and_survives_it() {
    let mut c = person("a", "Anna");
    mark_added(&mut c, 1_700_000_000);
    let text = c.to_vcf(Version::V4);
    assert!(text.contains("X-AZLIN-ADDED:20231114T221320Z"), "{text}");
    let (back, problems) = crate::contact::parse_vcf(&text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(added_of(&back[0]), Some(1_700_000_000));
}

#[test]
fn an_import_of_a_contact_that_exists_carries_its_date_over() {
    let mut old = person("a", "Anna");
    set_added(&mut old, 1_700_000_000);
    let mut new = person("a", "Anna B.");
    carry_added(&old, &mut new);
    assert_eq!(added_of(&new), Some(1_700_000_000));
    // one that was never dated stays undated: it was not added by AzContacts' clock
    let mut undated = person("b", "Ben");
    carry_added(&person("b", "Ben"), &mut undated);
    assert_eq!(added_of(&undated), None);
    // a date the new card brings is its own
    let mut dated = person("a", "Anna");
    set_added(&mut dated, 1_600_000_000);
    carry_added(&old, &mut dated);
    assert_eq!(added_of(&dated), Some(1_600_000_000));
}

#[test]
fn a_merge_that_left_two_dates_keeps_the_earlier() {
    let mut a = person("a", "Anna");
    set_added(&mut a, 1_700_000_000);
    let mut b = person("b", "Anna");
    set_added(&mut b, 1_600_000_000);
    let mut merged = dupes::merge(&a, &b, &MergePlan::default());
    keep_earliest_added(&mut merged);
    assert_eq!(added_of(&merged), Some(1_600_000_000));
    assert_eq!(merged.extra.iter().filter(|p| p.name == recent::PROPERTY).count(), 1);
}

#[test]
fn the_samples_first_contacts_were_added_in_the_last_days_and_no_other() {
    let now = 1_700_000_000;
    let mut book = sample::sample_book();
    assert!(book.iter().all(|c| added_of(c).is_none()), "the sample itself is not dated");
    mark_sample_added(&mut book, now);
    let recent_now = book.iter().filter(|c| recent::is_recent(added_of(c), now)).count();
    assert_eq!(recent_now, SAMPLE_RECENT);
    // a month and a half later none is recent any more
    let later = now + 45 * 86_400;
    assert_eq!(book.iter().filter(|c| recent::is_recent(added_of(c), later)).count(), 0);
}
