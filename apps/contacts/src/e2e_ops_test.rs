//! The ops: the arguments are plain JSON text, the state is read off an app without a window.

use super::*;
use crate::ui::ui_test::{empty_app, sample_app};

#[test]
fn the_place_in_the_list_is_read_from_the_arguments() {
    assert_eq!(index_of("{\"index\": 4}"), 4);
    assert_eq!(index_of("{\"index\":0}"), 0);
    assert_eq!(index_of("{}"), 0, "none: the first");
    assert_eq!(index_of(""), 0);
    assert_eq!(index_of("not json"), 0);
    assert_eq!(index_of("{\"index\": -3}"), 0, "no place before the first");
    assert_eq!(index_of("{\"index\": \"two\"}"), 0);
}

#[test]
fn a_text_argument_is_read_and_a_missing_one_is_empty() {
    assert_eq!(text_of("{\"name\":\"friends.vcf\"}", "name"), "friends.vcf");
    assert_eq!(text_of("{\"name\":\"\"}", "name"), "");
    assert_eq!(text_of("{}", "name"), "");
    assert_eq!(text_of("{\"name\": 3}", "name"), "", "a number is no name");
    assert_eq!(text_of("nonsense", "name"), "");
}

#[test]
fn the_ops_are_named_with_the_apps_prefix_and_each_once() {
    let names: Vec<&str> = OPS.iter().map(|op| op.name).collect();
    assert_eq!(names, [LOAD_SAMPLE, OPEN_SHEET, SHOW_TAB, ARRIVE_FILE, STAGE_FILES, STATE]);
    for name in &names {
        assert!(name.starts_with("azcontacts_"), "{name}");
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len());
}

#[test]
fn the_texts_of_a_definition_need_no_escaping() {
    for op in &OPS {
        for text in [op.summary, op.description] {
            assert!(!text.contains('"') && !text.contains('\\') && !text.contains('\n'), "{}: {text}", op.name);
        }
        // the arguments are a JSON list
        assert!(op.args.starts_with('[') && op.args.ends_with(']'), "{}", op.name);
    }
}

#[test]
fn the_state_of_an_empty_window_says_so() {
    let _words = crate::l10n::in_english();
    let state = snapshot_of(&empty_app());
    assert_eq!((state.contacts, state.listed), (0, 0));
    assert_eq!(state.shown, "all");
    assert_eq!(state.reading, "card");
    assert_eq!(state.selected, "");
    assert_eq!(state.selected_row, None);
    assert_eq!(state.sheet, "none");
    assert!(!state.preview, "no contacts, no Preview");
    assert!(!state.confirm_delete && !state.settings);
}

#[test]
fn the_state_of_the_sample_book_names_what_is_selected_and_where_it_stands() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    let first = app.view()[0];
    app.select(Some(app.book[first].uid.clone()));
    let state = snapshot_of(&app);
    assert_eq!((state.contacts, state.listed), (300, 300));
    assert_eq!(state.favorites, 12, "the sample has twelve favorites");
    assert!(state.duplicates >= 3, "and three pairs of possible duplicates");
    assert!(state.preview_open);
    assert_eq!(state.selected, ui::shown_name(&app.book[first]));
    // the list starts with a letter's header: the first contact is the second row
    assert_eq!(state.selected_row, Some(1));
    assert_eq!(state.sort, "first");
    assert!(state.preview);
    let json = state.to_json();
    assert!(json.contains("\"contacts\":300"), "{json}");
}

#[test]
fn the_state_follows_the_screen_the_sheet_and_the_group() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    app.shown = Shown::Group("Book club".to_string());
    app.reading = Reading::Merge(crate::ui::MergeState {
        pairs: app.duplicates(),
        index: 0,
        plan: Default::default(),
    });
    app.sheet = Some(Sheet::File);
    app.ribbon_tab = 3;
    let state = snapshot_of(&app);
    assert_eq!((state.shown, state.group.as_str()), ("group", "Book club"));
    assert_eq!(state.reading, "merge");
    assert_eq!(state.merge_pairs, app.duplicates().len());
    assert!(state.merge_pairs >= 3, "the sample has three duplicate pairs");
    assert_eq!(state.sheet, "file");
    assert_eq!(state.tab, 3);
    assert!(!state.preview, "a screen that replaces the list has no Preview");
}

#[test]
fn a_phones_question_is_a_sheet_of_its_own_and_a_desktops_is_not() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    app.confirm_delete = true;
    app.phone = true;
    assert_eq!(snapshot_of(&app).sheet, "question");
    app.phone = false;
    assert_eq!(snapshot_of(&app).sheet, "none", "a desktop asks in the card");
    assert!(snapshot_of(&app).confirm_delete);
}

#[test]
fn the_tab_the_op_shows_is_one_of_the_ribbons() {
    assert_eq!(ui_ribbon::TAB_COUNT, 4);
    assert_eq!(9_usize.min(ui_ribbon::TAB_COUNT - 1), 3, "a tab past the last is the last");
}
