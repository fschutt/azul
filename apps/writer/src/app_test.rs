//! The app's state: the open documents and which one is shown, what each row of the sidebar says
//! of its document, the close question, the views and the pages of the backstage.

use azul_appkit::docs::DocSync;

use super::*;

fn state() -> AppState {
    AppState::new(RefAny::new(()), PathBuf::from("data"), false)
}

fn typed(id: &str, markdown: &str) -> DocumentModel {
    // a document with typed text that was never saved: it has changes
    DocumentModel::from_doc(
        id.to_string(),
        azul::widgets::RichTextDoc::create_from_markdown(markdown),
        String::new(),
    )
}

fn saved(id: &str, markdown: &str) -> DocumentModel {
    // a document whose file holds exactly what is on screen (the Markdown it writes)
    let mut doc = DocumentModel::from_markdown(id.to_string(), markdown);
    doc.saved = doc.markdown();
    doc
}

#[test]
fn the_backstage_pages_and_the_views_are_found_by_index() {
    for (i, page) in BACKSTAGE_NAV.iter().enumerate() {
        assert_eq!(page.index(), i);
    }
    assert_eq!(View::Pages.index(), 1);
    assert_eq!(View::default(), View::Flow, "the text flows by default; the page layout is a View option");
    assert_eq!(VIEWS[0], View::Flow);
}

#[test]
fn the_ribbon_has_the_four_bands_of_the_card_after_file_and_every_tab_names_an_icon() {
    assert_eq!(TABS.len(), 5);
    assert_eq!(TABS[0], "azwriter-tab-file");
    assert_eq!(
        &TABS[1..],
        ["azwriter-tab-home", "azwriter-tab-insert", "azwriter-tab-layout", "azwriter-tab-review"]
    );
    assert_eq!(TAB_ICONS.len(), TABS.len(), "a phone's pills are icon squares: every tab names one");
    assert!(TAB_ICONS.iter().all(|i| !i.is_empty()));
    assert_eq!(START_TAB, 1, "the window starts on Home, the three rows of the band");
}

#[test]
fn the_other_view_is_where_a_switch_goes() {
    assert_eq!(View::Flow.other(), View::Pages);
    assert_eq!(View::Pages.other(), View::Flow);
}

#[test]
fn nothing_is_open_in_a_fresh_state() {
    let st = state();
    assert!(st.doc().is_none());
    assert!(!st.is_dirty() && !st.any_dirty() && !st.is_saving());
    assert_eq!(st.title(), "AzWriter");
    assert!(st.doc_rows().is_empty());
    assert_eq!(st.sync_of(0), DocSync::Saved, "no document: nothing to say");
    assert!(st.can_open_more());
}

#[test]
fn the_shown_document_is_the_one_at_active_and_its_title_is_the_windows() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(saved("b", "# Beta\n"));
    st.active = 1;
    assert_eq!(st.doc().map(|d| d.id.as_str()), Some("b"));
    assert_eq!(st.title(), "Beta - AzWriter");
    assert_eq!(st.index_of("a"), Some(0));
    assert_eq!(st.index_of("zzz"), None);
    assert!(st.doc_by_id("a").is_some());
    st.active = 7;
    assert!(st.doc().is_none(), "an index past the list shows nothing instead of panicking");
}

#[test]
fn a_row_says_where_the_save_of_its_document_stands() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(typed("b", "# Beta\n\nunsaved words\n"));
    st.open.push(saved("c", "# Gamma\n"));
    assert_eq!(st.sync_of(0), DocSync::Saved);
    assert_eq!(st.sync_of(1), DocSync::Unsaved, "typed text no file has");
    st.pending_saves.push(("b".to_string(), "# Beta\n".to_string()));
    assert_eq!(st.sync_of(1), DocSync::Saving, "a write on its way wins");
    assert_eq!(st.sync_of(0), DocSync::Saved, "another document's write is not this one's");
    st.pending_saves.clear();
    st.open[2].save_failed = true;
    assert_eq!(st.sync_of(2), DocSync::Failed);
}

#[test]
fn the_sidebar_lists_the_open_documents_with_the_shown_one_selected() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(saved("b", "# Beta\n"));
    st.open[1].collab = true;
    st.active = 1;
    let rows = st.doc_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "Alpha");
    assert!(!rows[0].selected && rows[1].selected);
    assert!(!rows[0].collab && rows[1].collab);
}

#[test]
fn at_most_the_most_open_documents_may_be_open() {
    let mut st = state();
    for i in 0..azul_appkit::docs::MAX_OPEN_DOCS {
        assert!(st.can_open_more(), "document {i}");
        st.open.push(DocumentModel::untitled(format!("d{i}")));
    }
    assert!(!st.can_open_more());
}

#[test]
fn some_document_with_changes_is_what_the_close_guard_asks_about() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(typed("b", "# Beta\n\nunsaved words\n"));
    st.active = 0;
    assert!(!st.is_dirty(), "the shown one is clean");
    assert!(st.any_dirty(), "another one is not: closing the window would lose it");
}

#[test]
fn dont_save_drops_the_changes_so_the_close_it_asks_for_is_not_held_again() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(typed("b", "# Typed\n\nNot saved.\n"));
    st.active = 1;
    st.asking_close = true;
    assert!(st.any_dirty());
    st.discard_document();
    assert!(
        !st.any_dirty(),
        "the guard judges the close by the DOM rebuilt after the answer: a dirty document \
         there holds the close and asks again"
    );
    assert!(!st.asking_close, "the question is answered");
    assert!(st.pending_saves.is_empty(), "nothing was written");
    assert_eq!(st.open.len(), 1, "the clean document stays open");
    assert_eq!(st.active, 0, "the shown index stays inside the list");
}

#[test]
fn dont_save_on_the_only_document_leaves_nothing_open() {
    let mut st = state();
    st.open.push(typed("a", "# Typed\n\nNot saved.\n"));
    st.asking_close = true;
    st.discard_document();
    assert!(st.open.is_empty());
    assert!(!st.any_dirty());
    assert_eq!(st.active, 0);
}

#[test]
fn a_newer_text_waits_for_the_write_of_the_same_document_that_is_on_its_way() {
    let mut st = state();
    st.open.push(typed("a", "# Alpha\n\nolder words\n"));
    assert!(!st.queue_save("a", "older", 3), "nothing is on its way: it is written now");
    st.pending_saves.push(("a".to_string(), "older".to_string()));
    assert!(st.queue_save("a", "older", 3), "the same text is on its way already");
    assert!(st.take_queued("a").is_none(), "and needs no second write");
    assert!(st.queue_save("a", "newer", 3));
    assert!(st.queue_save("a", "newest", 3), "the newest text takes the place of the one that waited");
    st.pending_saves.clear();
    assert!(st.is_saving(), "a write that waits is a write to wait for");
    assert_eq!(st.take_queued("a"), Some(("a".to_string(), "newest".to_string(), 3)));
    assert!(!st.is_saving());
}

#[test]
fn the_close_question_is_about_changes_that_no_write_carries() {
    let mut st = state();
    st.open.push(typed("a", "# Alpha\n\nunsaved words\n"));
    assert!(st.has_unwritten_changes());
    let now = st.open[0].markdown();
    st.pending_saves.push(("a".to_string(), now.clone()));
    assert!(st.any_dirty() && !st.has_unwritten_changes(), "the window only waits for the write");
    st.pending_saves[0].1 = "# Alpha\n".to_string();
    assert!(st.has_unwritten_changes(), "an older text is on its way: closing now would lose the rest");
    st.queued_saves.push(("a".to_string(), now, 3));
    assert!(!st.has_unwritten_changes());
}

#[test]
fn what_an_undo_took_back_does_not_stay_in_the_file_when_it_was_on_its_way_there() {
    let mut st = state();
    st.open.push(saved("a", "one\n\ntwo"));
    st.pending_saves.push(("a".to_string(), saved("x", "one").saved));
    // The window has the text of the file again, and the file is about to get the shorter one.
    assert!(!st.any_dirty() && st.is_to_be_written(&st.open[0]) && st.has_unwritten_changes());
    st.queued_saves.push(("a".to_string(), st.open[0].markdown(), 3));
    assert!(!st.has_unwritten_changes());
    st.queued_saves.clear();
    st.discard_document();
    assert!(!st.has_unwritten_changes(), "\"Don't Save\" leaves nothing to ask about");
}

#[test]
fn a_text_is_written_by_itself_when_it_rests_and_at_the_latest_after_half_a_minute() {
    assert!(!autosave_due(AUTOSAVE_TICKS - 1, AUTOSAVE_REST_TICKS, false), "not so soon after the last time");
    assert!(autosave_due(AUTOSAVE_TICKS, AUTOSAVE_REST_TICKS, false));
    assert!(!autosave_due(AUTOSAVE_TICKS, 1, false), "the person is typing");
    assert!(autosave_due(AUTOSAVE_LATEST_TICKS, 0, false), "and has been typing for half a minute");
    assert!(!autosave_due(AUTOSAVE_LATEST_TICKS, AUTOSAVE_LATEST_TICKS + 1, false), "nothing changed since the last time");
    assert!(!autosave_due(AUTOSAVE_TICKS, AUTOSAVE_REST_TICKS, true), "a full disk is not asked every ten seconds");
    assert!(autosave_due(AUTOSAVE_LATEST_TICKS, 500, true), "a write that failed is tried again, whether or not the text changed");
}

#[test]
fn a_document_that_was_closed_on_a_full_disk_is_open_again() {
    let mut st = state();
    st.keep_unwritten("a", "# Alpha\n\nthe only copy\n");
    assert_eq!(st.open.len(), 1);
    assert!(st.open[0].is_dirty(), "its text is in no file");
    st.keep_unwritten("a", "# Alpha\n");
    assert_eq!(st.open.len(), 1, "a document that is open has its text");
    st.queued_saves.push(("b".to_string(), "# Beta\n".to_string(), 3));
    st.keep_unwritten("b", "older");
    st.deleted.push("c".to_string());
    st.keep_unwritten("c", "# Gone\n");
    assert_eq!(st.open.len(), 1);
}

#[test]
fn a_document_changed_on_another_device_becomes_one_of_its_own() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(RefAny::new(()), std::path::PathBuf::from("data"), false);
    st.open.push(DocumentModel::from_markdown(String::from("a"), "# Mine\n\ntext\n"));
    st.on_disk.insert(String::from("a"), Mark::of(b"old"));
    assert_eq!(st.known("a"), Was::Known(Mark::of(b"old")));
    assert_eq!(st.known("b"), Was::Absent);
    assert_eq!(st.part_from_file("a", "# Mine\n\ntext\n", "new").as_deref(), Some("Mine"));
    assert_eq!(st.open[0].id, "new");
    assert!(st.open[0].is_dirty(), "it has no file yet");
    assert_eq!(st.known("new"), Was::Absent);
}

#[test]
fn a_document_closed_while_its_file_changed_elsewhere_comes_back_with_the_newest_text() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(RefAny::new(()), std::path::PathBuf::from("data"), false);
    st.pending_saves.push((String::from("a"), String::from("first\n")));
    assert!(st.queue_save("a", "second\n", 0), "it waits for the write on its way");
    assert!(st.part_from_file("a", "first\n", "new").is_some());
    assert_eq!(st.open[0].id, "new");
    assert!(st.open[0].markdown().contains("second"));
    assert!(st.queued_saves.is_empty());
    // a document that was deleted stays deleted
    st.deleted.push(String::from("gone"));
    assert!(st.part_from_file("gone", "text", "x").is_none());
}

#[test]
fn a_document_opened_again_while_it_is_being_written_has_the_newest_text_and_its_word_file() {
    let mut st = state();
    st.pending_saves.push((String::from("a"), String::from("first\n")));
    st.closed_origins.insert(String::from("a"), Some(DocxOrigin { bytes: std::sync::Arc::new(vec![1]), doc: None }));
    assert_eq!(st.text_on_its_way("b"), None);
    st.closed_files.insert(String::from("a"), ClosedFile { text: String::from("zero\n"), by: Writers::One });
    assert!(st.queue_save("a", "second\n", 0));
    let model = st.reopened("a").expect("on its way");
    assert!(model.markdown().contains("second"));
    assert!(model.docx_origin.is_some(), "changes are still made in the Word file");
    // The file has not got the text yet: it has changes, and they need no second write.
    assert_eq!((model.saved.as_str(), model.is_dirty()), ("zero\n", true));
    st.open.push(model);
    let newest = st.open[0].markdown();
    st.queued_saves[0].1 = newest;
    assert!(!st.has_unwritten_changes());
}

#[test]
fn a_document_closed_while_it_is_being_written_goes_on_only_with_the_file_it_was_closed_with() {
    let (file, other) = (saved("x", "one").saved, saved("x", "one from the phone").saved);
    let closed = || {
        let mut st = state();
        st.pending_saves.push((String::from("a"), saved("x", "one and two").saved));
        st.closed_files.insert(String::from("a"), ClosedFile { text: file.clone(), by: Writers::One });
        st
    };
    let mut st = closed();
    assert_eq!((st.meets("a", &file), st.meets("a", &other)), (Meets::SameText, Meets::Parts));
    // Opened again: "and two" is in no file, so the text from the phone does not take its place.
    let model = st.reopened("a").expect("on its way");
    st.open.push(model);
    assert_eq!((st.meets("a", &file), st.meets("a", &other)), (Meets::SameText, Meets::Parts));
    // One that comes back because its write failed, and one that had no file.
    let mut st = closed();
    let (_, text) = st.pending_saves.remove(0);
    st.keep_unwritten("a", &text);
    assert_eq!((st.meets("a", &file), st.meets("a", &other)), (Meets::SameText, Meets::Parts));
    let mut st = closed();
    st.closed_files.insert(String::from("a"), ClosedFile { text: String::new(), by: Writers::One });
    assert_eq!((st.meets("a", ""), st.meets("a", &file)), (Meets::Parts, Meets::Parts));
}

#[test]
fn a_shared_document_opened_again_while_it_is_being_written_is_not_put_on_top_of_its_older_file() {
    use azlin_together_ui::program::Program as _;
    let mut st = state();
    st.pending_saves.push((String::from("a"), saved("x", "one and two").saved));
    st.closed_files.insert(String::from("a"), ClosedFile { text: saved("x", "one").saved, by: Writers::Several });
    let model = st.reopened("a").expect("on its way");
    st.open.push(model);
    // (The others have "and two": with the older file it would go to them once more.)
    assert!(st.older_file("a").is_none() && !st.has_unwritten_changes());
    // The write failed: "and two" is in no file, and closing does not pass over that.
    st.pending_saves.clear();
    assert!(st.has_unwritten_changes());
}

#[test]
fn a_document_that_nobody_changed_stays_closed_when_its_write_fails() {
    let mut st = state();
    let one = saved("x", "one").saved;
    for by in [Writers::One, Writers::Several] {
        st.closed_files.insert(String::from("a"), ClosedFile { text: one.clone(), by });
        assert!(st.had_nothing_new("a", &one) && !st.had_nothing_new("a", "one and two\n"));
        st.keep_unwritten("a", &one);
        assert!(st.open.is_empty() && st.closed_files.is_empty());
    }
    // One that never had a file has its text only here.
    st.closed_files.insert(String::from("a"), ClosedFile { text: String::new(), by: Writers::One });
    st.keep_unwritten("a", &one);
    assert_eq!(st.open.len(), 1);
}

#[test]
fn a_text_that_was_taken_back_stays_when_both_of_its_writes_fail_and_the_first_one_reached_the_file() {
    let mut st = state();
    let one = saved("x", "one").saved;
    // "one" was removed and written so, the removal was taken back, and the document closed: "one" waits for the first write.
    st.closed_files.insert(String::from("a"), ClosedFile { text: one.clone(), by: Writers::One });
    st.queued_saves.push((String::from("a"), one.clone(), 0));
    st.keep_unwritten("a", "");
    assert!(st.open.is_empty(), "its own write answers for it");
    let (_, text, _) = st.take_queued("a").expect("it waited");
    st.keep_unwritten("a", &text);
    assert!(st.doc_by_id("a").is_some_and(|d| d.markdown() == one) && st.has_unwritten_changes());
    // Everything was removed while a longer text was on its way, and no write landed: the empty one is tried again.
    let mut st = state();
    st.closed_files.insert(String::from("a"), ClosedFile { text: one, by: Writers::One });
    st.queued_saves.push((String::from("a"), String::new(), 0));
    st.keep_unwritten("a", "one and two\n");
    let (_, text, _) = st.take_queued("a").expect("it waited");
    st.keep_unwritten("a", &text);
    assert!(st.has_unwritten_changes());
}

#[test]
fn a_shared_document_whose_write_failed_after_it_was_closed_comes_back_with_changes_and_no_older_file() {
    use azlin_together_ui::program::Program as _;
    let mut st = state();
    st.closed_files.insert(String::from("a"), ClosedFile { text: saved("x", "one").saved, by: Writers::Several });
    st.keep_unwritten("a", "one and two");
    assert!(st.older_file("a").is_none() && st.has_unwritten_changes());
}

#[test]
fn a_document_that_was_deleted_comes_back_only_when_it_is_shown_again() {
    let mut st = state();
    st.pending_saves.push((String::from("a"), String::from("one\n")));
    st.deleted.push(String::from("a"));
    assert!(st.reopened("a").is_none());
    assert!(crate::commands::show_document(&mut st, typed("a", "from its link")));
    assert!(st.deleted.is_empty(), "its next write stays");
}

#[test]
fn a_write_that_did_not_land_brings_the_document_back_with_its_word_file() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.closed_origins.insert(String::from("a"), Some(DocxOrigin { bytes: std::sync::Arc::new(vec![1]), doc: None }));
    st.keep_unwritten("a", "text\n");
    assert!(st.open[0].docx_origin.is_some());
    st.closed_origins.insert(String::from("b"), Some(DocxOrigin { bytes: std::sync::Arc::new(vec![1]), doc: None }));
    assert!(st.part_from_file("b", "text\n", "c").is_some());
    assert!(st.doc_by_id("c").is_some_and(|d| d.docx_origin.is_some()));
    // one whose Word file is missing still says so
    st.closed_origins.insert(String::from("d"), None);
    assert!(st.is_from_word("d"));
    st.keep_unwritten("d", "text\n");
    assert!(st.doc_by_id("d").is_some_and(|d| d.docx_missing) && st.is_from_word("d"));
}

#[test]
fn two_versions_of_a_document_have_two_titles_until_the_person_names_one() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.keep_unwritten("a", "# Budget\n");
    assert_eq!(st.part_from_file("a", "# Budget\n", "b").as_deref(), Some("Budget"), "the sentence names it as the person knows it");
    let own = st.doc_by_id("b").expect("open");
    assert_eq!(own.title(), "Budget");
    assert!(own.shown_title().starts_with("Budget (") && own.shown_title().ends_with(')'), "{}", own.shown_title());
    let mark = st.own_mark("b").expect("for its file").to_string();
    // closed while its text is on the way: the write still says it, and a document that comes back has it
    st.open.clear();
    st.closed_marks.insert(String::from("b"), mark.clone());
    assert_eq!(st.own_mark("b"), Some(mark.as_str()));
    st.keep_unwritten("b", "# Budget\n");
    assert_eq!(st.doc_by_id("b").and_then(|d| d.own_mark().map(str::to_string)), Some(mark));
    // another title tells the two apart: the mark goes, from the lists and from the file
    let doc = st.open.iter_mut().find(|d| d.id == "b").expect("open");
    let named = crate::model::retitled(doc.doc(), "Budget 2028").expect("another title");
    doc.editor.doc = named;
    assert_eq!((doc.shown_title().as_str(), doc.own_mark()), ("Budget 2028", None));
}

#[test]
fn a_file_that_is_to_say_what_it_was_made_from_is_written_and_its_document_has_no_changes() {
    use azlin_together_ui::{program::Program as _, TextMark};
    let mut st = state();
    st.open.push(saved("a", "one"));
    st.open.push(typed("b", "two"));
    let mark = TextMark::read(&"a".repeat(32)).expect("a mark");
    for id in ["a", "b"] {
        st.set_text_mark(id, mark);
    }
    // (The second one has no file yet.)
    assert_eq!(st.unmarked_files(), [0]);
    assert!(!st.open[0].is_dirty());
    // The first text of the second one is being written, without the mark: it is written once more.
    st.pending_saves.push((String::from("b"), st.open[1].markdown()));
    st.set_text_mark("b", mark);
    assert_eq!(st.unmarked_files(), [0, 1]);
    st.open[1].is_mark_old = false;
    st.open[0].save_failed = true;
    assert!(st.unmarked_files().is_empty(), "it is tried again with the others that failed");
}

#[test]
fn a_document_goes_on_with_a_file_that_another_device_wrote_unless_both_were_changed() {
    let mut st = state();
    st.open.push(saved("a", "one"));
    let (known, other) = (st.open[0].saved.clone(), saved("b", "one from the phone").saved);
    assert_eq!((st.meets("a", &known), st.meets("a", &other)), (Meets::SameText, Meets::Follows));
    // The person wrote something: a file that only says more is no reason for a second document.
    st.open[0].editor.doc = azul::widgets::RichTextDoc::create_from_markdown("one and two");
    assert_eq!((st.meets("a", &known), st.meets("a", &other)), (Meets::SameText, Meets::Parts));
    // One that has no file yet, and one that is not open.
    st.open.push(typed("c", "three"));
    assert_eq!((st.meets("c", &known), st.meets("d", &known)), (Meets::Parts, Meets::Parts));
}
