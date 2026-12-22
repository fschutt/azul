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

// ---- the list and what follows its top edge ----

#[test]
fn the_rows_of_the_list_are_a_header_per_letter_and_the_contacts_of_the_view_in_order() {
    let _words = crate::l10n::in_english();
    let app = sample_app();
    let list = app.list();
    assert_eq!(list.more, 0);
    assert_eq!(list.view.len(), 300);
    let headers = list.rows.iter().filter(|row| row.is_none()).count();
    assert_eq!(headers, list.sections.len());
    assert_eq!(list.rows.len(), 300 + headers);
    let contacts: Vec<usize> = list.rows.iter().flatten().copied().collect();
    assert_eq!(contacts, list.view, "the rows hold the contacts in the order of the view");
    assert!(list.rows[0].is_none(), "the list starts with a letter");
}

#[test]
fn a_search_narrows_the_list_and_its_rows() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    app.query = "krug".to_string();
    let list = app.list();
    assert!(!list.view.is_empty() && list.view.len() < 300);
    assert_eq!(list.rows.iter().flatten().count(), list.view.len());
}

#[test]
fn recently_added_is_the_samples_dated_contacts_and_nothing_else() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    mark_sample_added(&mut app.book, now_secs());
    app.shown = Shown::Recent;
    assert_eq!(app.view().len(), SAMPLE_RECENT);
    app.shown = Shown::Favorites;
    assert!(app.view().iter().all(|&i| app.book[i].favorite));
    assert_eq!(Facts::of(&app).counts.recent, SAMPLE_RECENT);
}

#[test]
fn what_one_layout_reads_of_the_book_is_counted_once() {
    let _words = crate::l10n::in_english();
    let app = sample_app();
    let facts = Facts::of(&app);
    assert_eq!(facts.counts.all, 300);
    assert_eq!(facts.counts.favorites, app.book.iter().filter(|c| c.favorite).count());
    assert_eq!(facts.counts.duplicates, app.duplicates().len());
    assert!(facts.counts.duplicates >= 3, "the sample has three duplicate pairs");
    assert_eq!(facts.groups, book::group_counts(&app.book));
}

#[test]
fn a_scroll_moves_the_selection_to_the_top_edge_and_a_click_holds_it() {
    let _words = crate::l10n::in_english();
    use azul_appkit::follow::Follow;
    let mut app = sample_app();
    let rows = app.list().rows;
    // nothing selected, the list scrolled to its sixth row: the contact at (or just under) the top edge
    let top = 5;
    let first = rows.iter().enumerate().skip(top).find_map(|(row, item)| item.map(|key| (row, key))).expect("a contact");
    match app.scroll.scrolled(&rows, top, top + 10, None) {
        Follow::Move { row, key } => assert_eq!((row, key), first),
        Follow::Keep => panic!("the top edge holds a contact the Preview does not show"),
    }
    // that contact is shown now: scrolling on to the same top row changes nothing
    assert_eq!(app.scroll.scrolled(&rows, top, top + 10, Some(first.1)), Follow::Keep);
    // a click on a contact holds the selection while the list nudges by a row
    app.selected = Some(app.book[first.1].uid.clone());
    app.chose_selected();
    assert_eq!(app.scroll.scrolled(&rows, top + 1, top + 11, Some(first.1)), Follow::Keep);
    // and a reader who scrolls on takes it away
    assert!(matches!(app.scroll.scrolled(&rows, top + 8, top + 18, Some(first.1)), Follow::Move { .. }));
}

#[test]
fn the_drawer_gives_way_on_a_phone_and_the_sidebar_stays_on_a_desktop() {
    let mut app = empty_app();
    app.sidebar = SidebarState::Expanded;
    app.phone = false;
    app.close_drawer();
    assert_eq!(app.sidebar, SidebarState::Expanded);
    app.phone = true;
    app.close_drawer();
    assert_eq!(app.sidebar, SidebarState::Rail);
}

#[test]
fn a_contact_that_can_be_called_or_written_to_says_so() {
    let mut app = sample_app();
    assert_eq!(app.reachable(), (false, false), "nobody selected");
    let mut c = person("x", "Xenia");
    c.phones = vec![Labeled::new("mobile", "+49 151 0000 0001")];
    c.emails = vec![Labeled::new("home", "not an address")];
    app.book.push(c);
    app.selected = Some("x".to_string());
    assert_eq!(app.reachable(), (true, false));
}

#[test]
fn a_window_that_turns_into_a_phone_shuts_the_drawer_and_a_widened_one_opens_the_sidebar_again() {
    let mut app = empty_app();
    app.phone = false;
    app.form_seen = Some(false);
    app.sidebar = SidebarState::Expanded;
    app.set_phone(false);
    assert_eq!(app.sidebar, SidebarState::Expanded, "a desktop keeps its sidebar");
    app.set_phone(true);
    assert_eq!(app.sidebar, SidebarState::Rail, "a window that became a phone starts with the drawer shut");
    // the drawer opened by hand stays open through the layouts that follow
    app.sidebar = SidebarState::Expanded;
    app.set_phone(true);
    assert_eq!(app.sidebar, SidebarState::Expanded);
    // and a window that is a desktop again has the sidebar of a desktop: open
    app.sidebar = SidebarState::Rail;
    app.set_phone(false);
    assert!(!app.phone);
    assert_eq!(app.sidebar, SidebarState::Expanded);
}

#[test]
fn the_import_field_shows_the_name_of_a_file_that_arrived_not_its_folders() {
    let _words = crate::l10n::in_english();
    let mut st = empty_import();
    st.path = "/home/runner/work/azul/examples/contacts.vcf".into();
    assert_eq!(import_field_text(&st), "/home/runner/work/azul/examples/contacts.vcf", "what was typed stays as typed");
    st.arrived = true;
    assert_eq!(import_field_text(&st), "contacts.vcf");
    assert_eq!(st.path, "/home/runner/work/azul/examples/contacts.vcf", "the file is still read from its path");
}

#[test]
fn a_file_with_no_folder_and_a_path_with_no_name_are_shown_whole() {
    let _words = crate::l10n::in_english();
    let mut st = empty_import();
    st.arrived = true;
    st.path = "people.csv".into();
    assert_eq!(import_field_text(&st), "people.csv");
    st.path = String::new();
    assert_eq!(import_field_text(&st), "");
}

#[test]
fn a_close_of_the_window_asks_about_an_unsaved_form() {
    let mut s = sample_app();
    assert!(!holds_unsaved_form(&mut s), "the list");
    s.reading = Reading::edit(Some(&s.book[0].clone()));
    assert!(!holds_unsaved_form(&mut s), "nothing was changed");
    if let Reading::Edit(form) = &mut s.reading {
        form.draft.notes.push_str("met at the fair");
    }
    assert!(holds_unsaved_form(&mut s));
    assert!(matches!(&s.reading, Reading::Edit(form) if form.confirm_discard), "the form asks");
}

#[test]
fn a_merge_deletes_the_other_file_only_once_the_merged_one_is_written() {
    let mut s = empty_app();
    s.merged_away = vec![
        ("contacts/a.vcf".into(), "contacts/b.vcf".into()),
        ("contacts/a.vcf".into(), "contacts/c.vcf".into()),
    ];
    assert_eq!(take_merged_away(&mut s, "contacts/x.vcf"), None);
    assert_eq!(take_merged_away(&mut s, "contacts/a.vcf").as_deref(), Some("contacts/b.vcf"));
    assert_eq!(take_merged_away(&mut s, "contacts/a.vcf").as_deref(), Some("contacts/c.vcf"));
    assert_eq!(take_merged_away(&mut s, "contacts/a.vcf"), None);
}

/// Another device wrote into the contact that is merged away, before its file went: it is a contact again, and stays.
#[test]
fn a_contact_that_came_back_with_an_edit_is_not_deleted_by_the_merge() {
    let mut s = sample_app();
    let gone = store::contact_key(&s.book[1].uid);
    s.merged_away = vec![("contacts/a.vcf".into(), gone.clone())];
    assert_eq!(take_merged_away(&mut s, "contacts/a.vcf"), None);
    assert!(s.merged_away.is_empty(), "no later save deletes it either");
    let other = s.book.remove(1);
    s.merged_away = vec![("contacts/a.vcf".into(), gone.clone())];
    assert_eq!(take_merged_away(&mut s, "contacts/a.vcf"), Some(gone), "{}", other.uid);
}

// ---- the merge screen ----

/// What the screen lists as kept is in the merged contact, whatever is picked, and what is in neither the list nor the merged contact
/// was asked about.
#[test]
fn the_merge_screen_says_kept_only_of_what_the_merge_keeps() {
    let _words = crate::l10n::in_english();
    let who = |org: &str, department: &str, title: &str, notes: &str, photo: &str| Contact {
        org: org.into(),
        department: department.into(),
        title: title.into(),
        notes: notes.into(),
        photo: photo.into(),
        ..person("p", "Anna")
    };
    let all = [
        who("Northwind", "", "", "", ""),
        who("Acme", "", "Engineer", "Met at the fair.", "data:image/png;base64,AAAA"),
        who("Northwind", "Finance", "Accountant", "", "data:image/png;base64,BBBB"),
        who("", "", "Accountant", "Calls on Monday.", ""),
        who("", "", "", "", ""),
    ];
    for a in &all {
        for b in &all {
            for pick in [Pick::A, Pick::B] {
                let plan = MergePlan { name: pick, company: pick, birthday: pick, photo: pick, notes: pick, notes_both: false };
                let merged = dupes::merge(a, b, &plan);
                for (from_a, c) in [(true, a), (false, b)] {
                    let kept = kept_lines(a, b, from_a);
                    if !company_text(c).is_empty() && kept.contains(&company_text(c)) {
                        for part in [&c.org, &c.department, &c.title].into_iter().filter(|p| !p.is_empty()) {
                            assert!([&merged.org, &merged.department, &merged.title].contains(&part), "{part} is listed as kept and is gone: {a:?} {b:?}");
                        }
                    }
                    for (value, now, field) in [(&c.notes, &merged.notes, dupes::Single::Notes), (&c.photo, &merged.photo, dupes::Single::Photo)] {
                        assert!(value.is_empty() || value == now || dupes::asks(a, b, field), "{value} is gone without a question");
                    }
                }
            }
        }
    }
}
