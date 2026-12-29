//! The plan of the sidebar, the quick-access buttons, the sheets, the place File says, the rows the
//! Preview follows and the links Call and Mail open: plain data, no window.

use super::*;

fn words() -> Words {
    Words {
        address_books: "Address books".into(),
        groups: "Groups".into(),
        all: "All contacts".into(),
        favorites: "Favorites".into(),
        duplicates: "Possible duplicates".into(),
        recent: "Recently added".into(),
    }
}

fn counts() -> Counts {
    Counts { all: 412, favorites: 12, duplicates: 3, recent: 0 }
}

fn groups() -> Vec<(String, usize)> {
    vec![("Family".to_string(), 16), ("Print shops".to_string(), 14), ("Work".to_string(), 87)]
}

fn plan_for(shown: &Shown, merge_open: bool, groups: &[(String, usize)]) -> Vec<NavSection> {
    let words = words();
    plan(&NavInput {
        words: &words,
        counts: counts(),
        groups,
        shown,
        merge_open,
        sections_open: [true, true],
    })
}

fn labels(section: &NavSection) -> Vec<&str> {
    section.rows.iter().map(|r| r.label.as_str()).collect()
}

fn selected(sections: &[NavSection]) -> Vec<&str> {
    sections
        .iter()
        .flat_map(|s| s.rows.iter())
        .filter(|r| r.selected)
        .map(|r| r.label.as_str())
        .collect()
}

#[test]
fn the_first_section_is_the_address_books_with_their_counts_and_the_second_the_groups() {
    let g = groups();
    let sections = plan_for(&Shown::All, false, &g);
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].title, "Address books");
    assert_eq!(labels(&sections[0]), vec!["All contacts", "Favorites", "Possible duplicates", "Recently added"]);
    let badges: Vec<&str> = sections[0].rows.iter().map(|r| r.badge.as_str()).collect();
    assert_eq!(badges, vec!["412", "12", "3", ""], "a list with none carries no 0");
    assert_eq!(sections[1].title, "Groups");
    assert_eq!(labels(&sections[1]), vec!["Family", "Print shops", "Work"]);
    let badges: Vec<&str> = sections[1].rows.iter().map(|r| r.badge.as_str()).collect();
    assert_eq!(badges, vec!["16", "14", "87"]);
}

#[test]
fn the_smart_lists_are_the_rails_buttons_and_the_groups_are_not() {
    let g = groups();
    let sections = plan_for(&Shown::All, false, &g);
    assert!(sections[0].rows.iter().all(|r| r.in_rail && !r.icon.is_empty()));
    assert!(sections[1].rows.iter().all(|r| !r.in_rail));
}

#[test]
fn the_section_of_groups_is_left_out_while_no_contact_has_a_group() {
    let sections = plan_for(&Shown::All, false, &[]);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].title, "Address books");
}

#[test]
fn the_row_of_what_the_main_view_shows_is_the_lit_one() {
    let g = groups();
    assert_eq!(selected(&plan_for(&Shown::All, false, &g)), vec!["All contacts"]);
    assert_eq!(selected(&plan_for(&Shown::Favorites, false, &g)), vec!["Favorites"]);
    assert_eq!(selected(&plan_for(&Shown::Recent, false, &g)), vec!["Recently added"]);
    assert_eq!(selected(&plan_for(&Shown::Group("Work".into()), false, &g)), vec!["Work"]);
    // a group nobody has any more lights nothing
    assert!(selected(&plan_for(&Shown::Group("Gone".into()), false, &g)).is_empty());
}

#[test]
fn the_merge_screen_lights_possible_duplicates_and_nothing_else() {
    let g = groups();
    for shown in [Shown::All, Shown::Favorites, Shown::Group("Work".into())] {
        assert_eq!(selected(&plan_for(&shown, true, &g)), vec!["Possible duplicates"]);
    }
}

#[test]
fn a_collapsed_section_says_so() {
    let words = words();
    let g = groups();
    let sections = plan(&NavInput {
        words: &words,
        counts: counts(),
        groups: &g,
        shown: &Shown::All,
        merge_open: false,
        sections_open: [true, false],
    });
    assert!(sections[0].open);
    assert!(!sections[1].open);
}

#[test]
fn every_row_has_its_own_tag_and_a_tag_leads_back_to_its_target() {
    let g = groups();
    let sections = plan_for(&Shown::All, false, &g);
    let tags: Vec<usize> = sections.iter().flat_map(|s| s.rows.iter()).map(|r| r.tag).collect();
    let mut unique = tags.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), tags.len(), "{tags:?}");
    assert_eq!(target_of(tags[0]), Some(NavTarget::Smart(Smart::All)));
    assert_eq!(target_of(tags[2]), Some(NavTarget::Smart(Smart::Duplicates)));
    assert_eq!(target_of(tags[4]), Some(NavTarget::Group(0)));
    assert_eq!(target_of(tags[6]), Some(NavTarget::Group(2)));
    for target in [NavTarget::Smart(Smart::Recent), NavTarget::Group(0), NavTarget::Group(MAX_GROUPS - 1)] {
        assert_eq!(target_of(tag_of(target)), Some(target));
    }
    assert_eq!(target_of(0), None);
    assert_eq!(target_of(SMART.len() + 1), None);
    assert_eq!(target_of(GROUP_BASE + MAX_GROUPS), None);
}

#[test]
fn the_groups_are_capped_and_the_cap_says_how_many_it_left_out() {
    let many: Vec<(String, usize)> = (0..MAX_GROUPS + 7).map(|i| (format!("g{i}"), 1)).collect();
    let sections = plan_for(&Shown::All, false, &many);
    assert_eq!(sections[1].rows.len(), MAX_GROUPS);
    assert_eq!(groups_dropped(many.len()), 7);
    assert_eq!(groups_dropped(3), 0);
    assert_eq!(tag_of(NavTarget::Group(10 * MAX_GROUPS)), GROUP_BASE + MAX_GROUPS - 1, "a place past the cap holds");
}

#[test]
fn a_smart_list_says_what_the_main_view_shows_and_the_merge_screen_replaces_it() {
    assert_eq!(Smart::All.shown(), Some(Shown::All));
    assert_eq!(Smart::Favorites.shown(), Some(Shown::Favorites));
    assert_eq!(Smart::Recent.shown(), Some(Shown::Recent));
    assert_eq!(Smart::Duplicates.shown(), None);
}

#[test]
fn a_group_is_found_by_its_place() {
    let g = groups();
    assert_eq!(group_name(&g, 1), Some("Print shops"));
    assert_eq!(group_name(&g, 3), None);
}

// ---- quick access ----

fn quick_states(input: QuickInput) -> Vec<(Quick, QuickState)> {
    quick_plan(input).into_iter().map(|p| (p.quick, p.state)).collect()
}

#[test]
fn the_rail_has_three_buttons_and_the_most_used_one_is_the_last() {
    let plan = quick_plan(QuickInput { selected: true, has_phone: true });
    assert_eq!(plan.len(), 3);
    assert_eq!(plan.last().map(|p| p.quick), Some(Quick::New), "nearest the thumb");
    assert!(plan.iter().all(|p| !p.icon.is_empty() && p.label.starts_with("azcontacts-")));
}

#[test]
fn without_a_contact_only_new_works() {
    let states = quick_states(QuickInput { selected: false, has_phone: false });
    assert_eq!(
        states,
        vec![
            (Quick::Call, QuickState::Disabled),
            (Quick::Edit, QuickState::Disabled),
            (Quick::New, QuickState::Plain),
        ]
    );
}

#[test]
fn call_needs_a_number_and_edit_a_contact() {
    let without = quick_states(QuickInput { selected: true, has_phone: false });
    assert_eq!(without[0], (Quick::Call, QuickState::Disabled));
    assert_eq!(without[1], (Quick::Edit, QuickState::Plain));
    let with = quick_states(QuickInput { selected: true, has_phone: true });
    assert_eq!(with[0], (Quick::Call, QuickState::Plain));
}

#[test]
fn a_quick_tag_leads_back_to_its_button() {
    for quick in QUICK {
        assert_eq!(quick_of(quick_tag(quick)), Some(quick));
    }
    assert_eq!(quick_of(0), None);
    assert_eq!(quick_of(QUICK.len() + 1), None);
}

// ---- the sheet ----

#[test]
fn the_sheet_lists_call_mail_share_favorite_edit_and_delete_last_and_in_red() {
    let actions: Vec<SheetAction> = SHEET.iter().map(|r| r.action).collect();
    assert_eq!(
        actions,
        vec![
            SheetAction::Call,
            SheetAction::Mail,
            SheetAction::Share,
            SheetAction::Favorite,
            SheetAction::Edit,
            SheetAction::Delete
        ]
    );
    assert!(SHEET.last().is_some_and(|r| r.danger && r.action == SheetAction::Delete));
    assert_eq!(SHEET.iter().filter(|r| r.danger).count(), 1);
}

#[test]
fn a_sheet_tag_leads_back_to_its_row() {
    for (i, row) in SHEET.iter().enumerate() {
        assert_eq!(sheet_row_of(sheet_tag(i)).map(|r| r.action), Some(row.action));
    }
    assert!(sheet_row_of(0).is_none());
    assert!(sheet_row_of(SHEET.len() + 1).is_none());
}

#[test]
fn the_favorite_row_says_what_a_tap_does_now() {
    assert_eq!(favorite_row(false), ("star_border", "azcontacts-favorite-add"));
    assert_eq!(favorite_row(true), ("star", "azcontacts-favorite-remove"));
}

#[test]
fn a_command_says_why_it_cannot_run() {
    assert_eq!(why_not(Need::Contact, false, false, false), Some("azcontacts-select-first"));
    assert_eq!(why_not(Need::Phone, false, true, true), Some("azcontacts-select-first"), "no contact comes first");
    assert_eq!(why_not(Need::Phone, true, false, true), Some("azcontacts-no-phone"));
    assert_eq!(why_not(Need::Email, true, true, false), Some("azcontacts-no-email"));
    assert_eq!(why_not(Need::Contact, true, false, false), None);
    assert_eq!(why_not(Need::Phone, true, true, false), None);
    assert_eq!(why_not(Need::Email, true, false, true), None);
}

#[test]
fn the_sheet_rows_need_what_they_use() {
    assert_eq!(need_of(SheetAction::Call), Need::Phone);
    assert_eq!(need_of(SheetAction::Mail), Need::Email);
    for action in [SheetAction::Share, SheetAction::Favorite, SheetAction::Edit, SheetAction::Delete] {
        assert_eq!(need_of(action), Need::Contact);
    }
}

// ---- File's `...` ----

#[test]
fn file_keeps_its_old_items_behind_the_more_button() {
    // (a phone has no keys to name and no window to close: those two are the menu's alone)
    let named = |a| MORE.iter().any(|r| matches!(r, MoreRow::Item { action, .. } if *action == a));
    assert!(named(MoreAction::Shortcuts) && named(MoreAction::Close));
    let actions: Vec<MoreAction> = more_sheet_rows().into_iter().map(|(_, _, a)| a).collect();
    assert_eq!(
        actions,
        vec![
            MoreAction::Import,
            MoreAction::ImportOther,
            MoreAction::ExportList,
            MoreAction::PrintList,
            MoreAction::Settings,
            MoreAction::About,
        ]
    );
    // the menu has the lines the sheet leaves out
    assert_eq!(MORE.iter().filter(|r| matches!(r, MoreRow::Separator)).count(), 2);
    assert!(more_sheet_rows().iter().all(|(label, icon, _)| (label.starts_with("azcontacts-") || *label == azul_importer::ui::COMMAND) && !icon.is_empty()));
}

#[test]
fn only_the_exports_need_contacts_in_the_list() {
    assert!(needs_contacts(MoreAction::ExportList));
    assert!(needs_contacts(MoreAction::PrintList));
    for action in [MoreAction::Import, MoreAction::Settings, MoreAction::Shortcuts, MoreAction::About, MoreAction::Close] {
        assert!(!needs_contacts(action));
    }
}

// ---- the place ----

fn place_words() -> PlaceWords {
    PlaceWords {
        contacts: "Contacts".into(),
        all: "All contacts".into(),
        favorites: "Favorites".into(),
        recent: "Recently added".into(),
        duplicates: "Possible duplicates".into(),
        new_contact: "New contact".into(),
        edit_contact: "Edit contact".into(),
        import: "Import contacts".into(),
    }
}

#[test]
fn file_says_contacts_over_the_name_of_what_is_shown() {
    let words = place_words();
    let place = place_of(&Shown::Group("Work".into()), Screen::Card, &words);
    assert_eq!(place, Place { parent: "Contacts".into(), name: "Work".into() });
    assert_eq!(place_of(&Shown::All, Screen::Card, &words).name, "All contacts");
    assert_eq!(place_of(&Shown::Favorites, Screen::Card, &words).name, "Favorites");
    assert_eq!(place_of(&Shown::Recent, Screen::Card, &words).name, "Recently added");
}

#[test]
fn a_view_that_replaces_the_list_names_itself() {
    let words = place_words();
    let shown = Shown::Group("Work".into());
    assert_eq!(place_of(&shown, Screen::Edit { new: true }, &words).name, "New contact");
    assert_eq!(place_of(&shown, Screen::Edit { new: false }, &words).name, "Edit contact");
    assert_eq!(place_of(&shown, Screen::Import, &words).name, "Import contacts");
    assert_eq!(place_of(&shown, Screen::Merge, &words).name, "Possible duplicates");
    assert!(place_of(&shown, Screen::Merge, &words).parent == "Contacts");
}

// ---- the rows the Preview follows ----

fn sections() -> Vec<(char, Vec<usize>)> {
    vec![('A', vec![4, 0]), ('B', vec![2]), ('#', vec![1, 3])]
}

#[test]
fn the_rows_are_a_header_per_letter_then_its_contacts() {
    assert_eq!(
        rows_of(&sections(), 0),
        vec![None, Some(4), Some(0), None, Some(2), None, Some(1), Some(3)]
    );
    assert!(rows_of(&[], 0).is_empty());
    assert_eq!(letters_of(&sections()), vec!['A', 'B', '#']);
}

#[test]
fn the_line_that_says_how_many_are_left_out_is_a_row_without_a_contact() {
    let rows = rows_of(&sections(), 12);
    assert_eq!(rows.len(), 9);
    assert_eq!(rows.last().copied(), Some(None));
    assert_eq!(rows_of(&sections(), 0).len(), 8);
}

#[test]
fn a_long_list_is_cut_and_says_how_many_it_leaves_out() {
    let view: Vec<usize> = (0..MAX_LIST_ROWS + 5).collect();
    let (shown, more) = capped(&view);
    assert_eq!(shown.len(), MAX_LIST_ROWS);
    assert_eq!(more, 5);
    assert_eq!(shown.last().copied(), Some(MAX_LIST_ROWS - 1), "the first ones, in order");
    let (all, none) = capped(&view[..10]);
    assert_eq!((all.len(), none), (10, 0));
    assert_eq!(capped(&[]).1, 0);
}

#[test]
fn a_contact_is_found_at_its_row_and_a_stranger_is_not() {
    let rows = rows_of(&sections(), 0);
    assert_eq!(row_of(&rows, 4), Some(1));
    assert_eq!(row_of(&rows, 2), Some(4));
    assert_eq!(row_of(&rows, 3), Some(7));
    assert_eq!(row_of(&rows, 9), None);
}

#[test]
fn the_top_edge_names_the_contact_of_the_first_row_or_the_next_one_below_a_header() {
    // the rule is azul_appkit::follow's; here the rows are the ones the list builds
    let rows = rows_of(&sections(), 0);
    let top = |first: usize| rows.iter().enumerate().skip(first).find_map(|(row, item)| item.map(|key| (row, key)));
    assert_eq!(top(0), Some((1, 4)), "a header at the top: the contact under it");
    assert_eq!(top(2), Some((2, 0)));
    assert_eq!(top(3), Some((4, 2)));
    assert_eq!(top(8), None);
}

#[test]
fn an_arrow_key_goes_to_the_next_contact_and_the_ends_hold() {
    let view = [7, 3, 9];
    assert_eq!(step(&view, Some(7), true), Some(3));
    assert_eq!(step(&view, Some(3), true), Some(9));
    assert_eq!(step(&view, Some(9), true), Some(9), "the end holds");
    assert_eq!(step(&view, Some(3), false), Some(7));
    assert_eq!(step(&view, Some(7), false), Some(7), "the start holds");
    assert_eq!(step(&view, None, true), Some(7), "nothing selected: the first");
    assert_eq!(step(&view, Some(42), false), Some(7), "a contact outside the list: the first");
    assert_eq!(step(&[], Some(1), true), None);
}

// ---- Call and Mail ----

#[test]
fn a_number_as_people_write_it_becomes_a_tel_link_of_its_digits() {
    assert_eq!(tel_uri("+49 7071 000000").as_deref(), Some("tel:+497071000000"));
    assert_eq!(tel_uri("  (0151) 123-45 ").as_deref(), Some("tel:015112345"));
    assert_eq!(tel_uri("+1 555 0000 0760").as_deref(), Some("tel:+155500000760"));
    assert_eq!(tel_uri("070 71/00 00 00").as_deref(), Some("tel:07071000000"));
}

#[test]
fn an_extension_is_not_dialled_and_text_is_no_number() {
    assert_eq!(tel_uri("+49 7071 000000 ext. 12").as_deref(), Some("tel:+497071000000"));
    assert_eq!(tel_uri("0707 1000 x42").as_deref(), Some("tel:07071000"));
    assert_eq!(tel_uri(""), None);
    assert_eq!(tel_uri("   "), None);
    assert_eq!(tel_uri("none"), None);
    assert_eq!(tel_uri("+"), None);
    assert_eq!(tel_uri("1234567890123456789012345"), None, "more digits than any number has");
}

#[test]
fn an_address_becomes_a_mailto_link_and_anything_else_does_not() {
    assert_eq!(mailto_uri("anna@example.org").as_deref(), Some("mailto:anna@example.org"));
    assert_eq!(mailto_uri("  anna@example.org ").as_deref(), Some("mailto:anna@example.org"));
    assert_eq!(mailto_uri(""), None);
    assert_eq!(mailto_uri("anna"), None);
    assert_eq!(mailto_uri("anna berg@example.org"), None);
    assert_eq!(mailto_uri("anna@example.org\nbcc:x@y.z"), None, "no second header in a link");
    assert_eq!(mailto_uri("service@bank.example?bcc=evil@evil.example"), None, "a contact card names no second receiver");
    assert_eq!(mailto_uri("service@bank.example?subject=pay").as_deref(), Some("mailto:service@bank.example%3Fsubject%3Dpay"));
}

#[test]
fn the_badge_of_none_is_empty() {
    assert_eq!(badge(0), "");
    assert_eq!(badge(7), "7");
    assert_eq!(badge(412), "412");
}

#[test]
fn a_file_is_named_after_the_contact_in_plain_ascii() {
    assert_eq!(file_stem("anna berger"), "anna-berger");
    assert_eq!(file_stem("  anna   berger  "), "anna-berger");
    assert_eq!(file_stem("o'brien, pat (work)"), "o-brien-pat-work");
    assert_eq!(file_stem("kruger"), "kruger");
    assert_eq!(file_stem("../../etc/passwd"), "etc-passwd", "no path gets through");
    assert_eq!(file_stem(".hidden"), "hidden");
    assert_eq!(file_stem(""), "contact");
    assert_eq!(file_stem("   "), "contact");
    assert_eq!(file_stem("\u{738b}\u{82b3}"), "contact", "a name with no ascii letter in it");
}

#[test]
fn a_long_name_is_cut() {
    let long = "x".repeat(200);
    assert_eq!(file_stem(&long).len(), 48);
    assert!(!file_stem(&format!("{} {}", "y".repeat(47), "z".repeat(10))).ends_with('-'));
}
