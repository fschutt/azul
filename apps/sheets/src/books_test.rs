//! The open workbooks: swapping the one on screen with a parked one exchanges EVERY per-workbook field, a new workbook opens after the
//! shown one, a blank one is replaced, closing shows the neighbour, and the sidebar's rows say what each workbook's save is.

use std::sync::mpsc::channel;

use azul_appkit::docs::DocSync;

use super::*;

fn state() -> AppState {
    AppState::new(std::path::PathBuf::from("data"))
}

fn engine() -> std::io::Result<Sender<EngineMsg>> {
    Ok(channel().0)
}

/// A workbook with every field set to something that depends on `tag` (a literal with every field: a field added to `Book` and not
/// to this list does not compile).
fn book(tag: u32, cache: &Arc<ViewCache>) -> Book {
    Book {
        engine: if tag % 2 == 1 { Some(channel().0) } else { None },
        applied: u64::from(tag),
        in_flight: tag as usize,
        pending: HashMap::new(),
        cache: Arc::clone(cache),
        sheet: tag,
        view: CellGridView::create(),
        zoom: 100 + tag,
        show_headers: tag.is_multiple_of(2),
        doc: DocInfo {
            id: format!("book-{tag}"),
            title: format!("Book {tag}"),
            dirty: tag % 2 == 1,
            origin: None,
            origin_seen: None,
        },
        name_box: Some(format!("name{tag}")),
        renaming: Some((tag, format!("sheet{tag}"))),
        collab: tag % 2 == 1,
        save_failed: tag.is_multiple_of(2),
        saving: tag as usize + 1,
        blank: false,
        last_change: u64::from(tag) * 10,
        kept: u64::from(tag),
        charts: charts_of(tag),
        rule_texts: texts_of(tag),
        chart_log: log_of(tag),
        chart_open: Some(tag + 1),
        chart_title: Some(format!("A1:B{tag}")),
        sheet_menu: Some(tag),
        view_mode: if tag % 2 == 1 { ViewMode::Pages } else { ViewMode::Flow },
    }
}

/// The charts of workbook `tag`: as many as its number, on the sheet of that number.
fn charts_of(tag: u32) -> Vec<ChartSpec> {
    let mut charts = Vec::new();
    for _ in 0..tag {
        crate::charts::add(&mut charts, tag, (3, 2), (1, 1, 4, 2)).expect("room for a chart");
    }
    charts
}

/// The rule texts of workbook `tag`: one over the cell of that number.
fn texts_of(tag: u32) -> Vec<crate::conditional_panel::RuleText> {
    let area = crate::engine::CellArea { sheet: tag, row: 1, column: 1, width: 1, height: 1 };
    vec![crate::conditional_panel::RuleText::of(area, &format!("def style(value): {tag}"), tag % 2 == 1)]
}

/// A history with `tag` steps of the engine in it.
fn log_of(tag: u32) -> History {
    let mut log = History::default();
    for n in 0..tag {
        log.engine_steps(u64::from(n) + 1, 1, &[], &[]);
    }
    log
}

fn same(a: &Book, b: &Book) -> bool {
    a.engine.is_some() == b.engine.is_some()
        && a.applied == b.applied
        && a.in_flight == b.in_flight
        && a.pending.len() == b.pending.len()
        && Arc::ptr_eq(&a.cache, &b.cache)
        && a.sheet == b.sheet
        && a.zoom == b.zoom
        && a.show_headers == b.show_headers
        && a.doc == b.doc
        && a.name_box == b.name_box
        && a.renaming == b.renaming
        && a.collab == b.collab
        && a.save_failed == b.save_failed
        && a.saving == b.saving
        && a.blank == b.blank
        && a.last_change == b.last_change
        && a.kept == b.kept
        && a.charts == b.charts
        && a.rule_texts == b.rule_texts
        && a.chart_log == b.chart_log
        && a.chart_open == b.chart_open
        && a.chart_title == b.chart_title
        && a.sheet_menu == b.sheet_menu
        && a.view_mode == b.view_mode
}

/// What the state holds on screen, as a book (to compare with the parked ones).
fn on_screen(s: &mut AppState) -> Book {
    let mut holder = book(0, &Arc::new(ViewCache::default()));
    s.swap_book(&mut holder);
    // `holder` has the screen's fields now; put them back and return a copy of what they were
    let copy = Book {
        engine: holder.engine.clone(),
        applied: holder.applied,
        in_flight: holder.in_flight,
        pending: HashMap::new(),
        cache: Arc::clone(&holder.cache),
        sheet: holder.sheet,
        view: holder.view.clone(),
        zoom: holder.zoom,
        show_headers: holder.show_headers,
        doc: holder.doc.clone(),
        name_box: holder.name_box.clone(),
        renaming: holder.renaming.clone(),
        collab: holder.collab,
        save_failed: holder.save_failed,
        saving: holder.saving,
        blank: holder.blank,
        last_change: holder.last_change,
        kept: holder.kept,
        charts: holder.charts.clone(),
        rule_texts: holder.rule_texts.clone(),
        chart_log: holder.chart_log.clone(),
        chart_open: holder.chart_open,
        chart_title: holder.chart_title.clone(),
        sheet_menu: holder.sheet_menu,
        view_mode: holder.view_mode,
    };
    s.swap_book(&mut holder);
    copy
}

/// Opens a workbook the way the app does: room first, then the caller fills what is on screen.
fn open(s: &mut AppState, id: &str, title: &str) {
    assert!(s.make_room(id, engine), "room for {id}");
    s.doc.title = title.to_string();
    s.blank = false;
}

#[test]
fn swapping_the_screen_with_a_parked_workbook_exchanges_every_field_both_ways() {
    let _words = crate::l10n::in_english();
    let cache1 = Arc::new(ViewCache::default());
    let cache2 = Arc::new(ViewCache::default());
    let mut s = state();
    let mut first = book(1, &cache1);
    s.swap_book(&mut first);
    assert!(same(&on_screen(&mut s), &book(1, &cache1)), "the first workbook is on screen");
    let mut second = book(2, &cache2);
    s.swap_book(&mut second);
    assert!(same(&on_screen(&mut s), &book(2, &cache2)), "the second took the screen");
    assert!(same(&second, &book(1, &cache1)), "and the first is what the parked one holds now");
    s.swap_book(&mut second);
    assert!(same(&on_screen(&mut s), &book(1, &cache1)), "swapping back restores the first");
    assert!(same(&second, &book(2, &cache2)));
}

#[test]
fn each_workbook_keeps_its_own_charts_and_the_state_of_their_view() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    open(&mut s, "a", "A");
    crate::charts::add(&mut s.charts, 0, (2, 2), (1, 1, 3, 3)).expect("room for a chart");
    s.chart_open = Some(1);
    s.view_mode = ViewMode::Pages;
    open(&mut s, "b", "B");
    assert!(s.charts.is_empty(), "the workbook opened beside it starts without charts");
    assert_eq!((s.chart_open, s.view_mode), (None, ViewMode::Flow));
    crate::charts::add(&mut s.charts, 0, (9, 9), (1, 1, 1, 1)).expect("room for a chart");
    assert!(s.show_book("a"));
    assert_eq!(s.charts.len(), 1);
    assert_eq!((s.charts[0].row, s.charts[0].column), (2, 2), "a shows its chart, not the one of b");
    assert_eq!((s.chart_open, s.view_mode), (Some(1), ViewMode::Pages));
    let seen = s.with_book("b", |b| (b.charts.len(), b.charts[0].row)).expect("b is open");
    assert_eq!(seen, (1, 9), "a reply for b works on the charts of b");
    assert_eq!(s.charts[0].row, 2, "and a has its own back afterwards");
}

#[test]
fn a_new_state_has_one_open_workbook_that_is_blank_and_in_the_order() {
    let _words = crate::l10n::in_english();
    let s = state();
    assert_eq!(s.open_count(), 1);
    assert_eq!(s.order, vec![s.doc.id.clone()]);
    assert!(s.blank, "nothing was typed yet");
    assert!(s.is_open(&s.doc.id));
    assert!(!s.any_dirty());
    assert_eq!(s.saving_total(), 0);
}

#[test]
fn a_blank_workbook_is_replaced_by_the_next_one_not_parked() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let before = s.doc.id.clone();
    assert!(s.make_room("fresh", || panic!("a blank workbook keeps its engine")));
    assert_eq!(s.doc.id, "fresh");
    assert_eq!(s.order, vec!["fresh".to_string()], "the blank one is gone from the list");
    assert!(s.parked.is_empty());
    assert!(!s.is_open(&before));
}

#[test]
fn a_new_workbook_opens_right_after_the_shown_one_and_the_shown_one_is_parked() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    open(&mut s, "third", "Third");
    assert_eq!(s.order, vec![first.clone(), "second".to_string(), "third".to_string()]);
    // the shown one is the newest; the others are parked, in the order they were opened
    assert_eq!(s.doc.id, "third");
    let parked: Vec<&str> = s.parked.iter().map(|b| b.doc.id.as_str()).collect();
    assert_eq!(parked, vec![first.as_str(), "second"]);
    // a workbook opened while the FIRST is shown goes right after it, not at the end
    assert!(s.show_book(&first));
    open(&mut s, "fourth", "Fourth");
    assert_eq!(s.order, vec![first.clone(), "fourth".to_string(), "second".to_string(), "third".to_string()]);
}

#[test]
fn no_more_than_the_cap_are_open_and_the_refusal_says_so() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.blank = false;
    for i in 1..MAX_BOOKS {
        open(&mut s, &format!("b{i}"), "Book");
    }
    assert_eq!(s.open_count(), MAX_BOOKS);
    assert!(!s.make_room("one-too-many", engine), "refused");
    assert_eq!(s.open_count(), MAX_BOOKS, "nothing changed");
    assert!(!s.is_open("one-too-many"));
    assert!(s.message.contains(&MAX_BOOKS.to_string()), "{}", s.message);
}

#[test]
fn an_engine_that_cannot_start_leaves_the_workbook_on_screen_and_says_why() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.blank = false;
    let shown = s.doc.id.clone();
    assert!(!s.make_room("x", || Err(std::io::Error::other("no threads"))));
    assert_eq!(s.doc.id, shown);
    assert_eq!(s.open_count(), 1);
    assert!(s.message.contains("no threads"), "{}", s.message);
}

#[test]
fn showing_a_parked_workbook_takes_the_screen_and_parks_the_one_that_was_there() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    s.zoom = 150;
    assert!(s.show_book(&first));
    assert_eq!(s.doc.id, first);
    assert_eq!(s.zoom, 100, "each workbook has its own zoom");
    assert!(s.show_book("second"));
    assert_eq!(s.zoom, 150, "and gets it back");
    assert!(!s.show_book("second"), "the one on screen is not parked");
    assert!(!s.show_book("nobody"));
    assert_eq!(s.order.len(), 2, "showing changes no order");
}

#[test]
fn with_a_workbook_on_screen_for_a_moment_puts_everything_back() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    let parked_before: Vec<String> = s.parked.iter().map(|b| b.doc.id.clone()).collect();
    let seen = s.with_book(&first, |s| {
        s.doc.dirty = true;
        s.doc.id.clone()
    });
    assert_eq!(seen, Some(first.clone()), "the closure saw it on screen");
    assert_eq!(s.doc.id, "second", "the screen is back as it was");
    let parked_after: Vec<String> = s.parked.iter().map(|b| b.doc.id.clone()).collect();
    assert_eq!(parked_before, parked_after, "in the same place");
    assert!(s.parked[0].doc.dirty, "what the closure changed stayed with that workbook");
    assert_eq!(s.with_book("nobody", |_| ()), None);
    assert_eq!(s.with_book("second", |s| s.doc.title.clone()), Some("Second".to_string()), "the one on screen needs no swap");
}

#[test]
fn closing_the_shown_workbook_shows_the_one_that_slid_into_its_place() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    open(&mut s, "third", "Third");
    // order: first, second, third; show the middle one and close it
    assert!(s.show_book("second"));
    assert_eq!(s.drop_book("second"), Some("third".to_string()), "the next slides in");
    assert_eq!(s.order, vec![first.clone(), "third".to_string()]);
    assert!(!s.is_open("second"));
    // closing the last one shows the one before it
    assert_eq!(s.drop_book("third"), Some(first.clone()));
    assert_eq!(s.order, vec![first.clone()]);
    // the only one cannot be dropped: the caller starts a blank one
    assert_eq!(s.drop_book(&first), None);
    assert_eq!(s.order, vec![first]);
}

#[test]
fn closing_a_parked_workbook_leaves_the_shown_one_shown() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    assert_eq!(s.drop_book(&first), Some("second".to_string()));
    assert_eq!(s.doc.id, "second");
    assert!(s.parked.is_empty());
    assert_eq!(s.drop_book("nobody"), None);
}

#[test]
fn the_rows_say_what_each_workbooks_save_is_and_which_is_shown() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    s.doc.title = "Budget".to_string();
    open(&mut s, "second", "Prices");
    // the first (parked) has unwritten changes, the second (shown) is being written
    s.parked[0].doc.dirty = true;
    s.saving = 1;
    let rows = s.doc_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "Budget");
    assert_eq!(rows[0].sync, DocSync::Unsaved);
    assert!(!rows[0].selected);
    assert_eq!(rows[1].name, "Prices");
    assert_eq!(rows[1].sync, DocSync::Saving);
    assert!(rows[1].selected);
    // a failed write is louder than the changes; a write on its way wins over a failure
    s.parked[0].save_failed = true;
    assert_eq!(s.doc_rows()[0].sync, DocSync::Failed);
    s.parked[0].saving = 1;
    assert_eq!(s.doc_rows()[0].sync, DocSync::Saving);
    assert_eq!(s.saving_total(), 2);
    assert!(s.any_dirty());
    assert_eq!(s.dirty_ids(), vec![first.clone()]);
    assert_eq!(s.row_of(&first).map(|(t, sync, _)| (t, sync)), Some(("Budget".to_string(), DocSync::Saving)));
    assert_eq!(s.row_of("nobody"), None);
}

#[test]
fn the_collaboration_icon_is_a_switch_of_each_workbook() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    s.set_collab(&first, true);
    assert!(!s.collab, "the shown one is untouched");
    assert!(s.parked[0].collab, "the parked one switched");
    s.set_collab("second", true);
    assert!(s.collab);
    let rows = s.doc_rows();
    assert!(rows[0].collab && rows[1].collab);
    s.set_collab("nobody", true);
}

#[test]
fn the_command_switches_collaboration_of_the_shown_workbook_alone() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.blank = false;
    open(&mut s, "second", "Second");
    assert!(s.toggle_collab(), "off becomes on");
    assert!(s.collab);
    assert!(!s.parked[0].collab, "the parked workbook is untouched");
    assert!(s.doc_rows()[1].collab);
    assert!(!s.toggle_collab(), "on becomes off");
    assert!(!s.doc_rows()[1].collab);
}

#[test]
fn a_row_of_the_sidebar_names_its_workbook_by_position() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    assert_eq!(s.id_at(0), Some(first));
    assert_eq!(s.id_at(1), Some("second".to_string()));
    assert_eq!(s.id_at(2), None);
    assert_eq!(s.shown_index(), 1);
}

#[test]
fn save_as_keeps_the_workbooks_row_and_a_reply_under_the_old_id_still_finds_it() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    assert!(s.show_book(&first));
    s.rename_shown("copy-of-first");
    assert_eq!(s.doc.id, "copy-of-first");
    assert_eq!(s.order, vec!["copy-of-first".to_string(), "second".to_string()], "the row stays where it was");
    assert!(!s.is_open(&first));
    assert_eq!(s.current_id(&first), "copy-of-first", "a reply sent under the old id is for the copy now");
    assert_eq!(s.current_id("second"), "second", "an open workbook is itself");
    assert_eq!(s.current_id("never-was"), "never-was", "an id nobody renamed stays as it is");
    // renamed again: the chain is followed
    s.rename_shown("copy-two");
    assert_eq!(s.current_id(&first), "copy-two");
    assert_eq!(s.doc_rows()[0].name, s.doc.title);
}

#[test]
fn a_workbook_that_got_an_id_of_its_own_keeps_its_place_and_what_names_it() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    s.blank = false;
    open(&mut s, "second", "Second");
    // the first one is parked, waits for two writes, is about to close, and cells were copied in it
    s.with_book(&first, |s| {
        s.pending.insert(7, Pending::Kept);
        s.pending.insert(8, Pending::Saved);
    });
    s.closing.push(first.clone());
    s.clipboard = Some(crate::clip::Clip { book: first.clone(), area: crate::engine::CellArea::spanning(0, 1, 1, 1, 1), cut: true, text: String::new() });
    assert_eq!(s.book_of(&first, 7), first);
    s.moved_to(&first, "own");
    assert_eq!(s.order, vec!["own".to_string(), "second".to_string()]);
    assert_eq!((s.doc.id.as_str(), s.is_open(&first)), ("second", false));
    assert_eq!(s.closing, ["own"]);
    assert_eq!(s.clipboard.as_ref().map(|clip| clip.book.as_str()), Some("own"));
    assert_eq!(s.book_of(&first, 8), "own");
    // the other device's workbook is opened from the list under the id that was given up: the answer still finds the one that waits for it
    open(&mut s, &first, "Theirs");
    assert_eq!(s.book_of(&first, 8), "own");
    assert_eq!(s.book_of(&first, 9), first);
    // a workbook that is not open is not moved
    s.moved_to("never-was", "nowhere");
    assert_eq!(s.order.len(), 3);
}

#[test]
fn only_the_newest_renames_are_kept() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let first = s.doc.id.clone();
    for i in 0..(MAX_RENAMES + 5) {
        s.rename_shown(&format!("id-{i}"));
    }
    assert_eq!(s.renamed.len(), MAX_RENAMES);
    assert_eq!(s.current_id(&first), first, "the oldest rename is forgotten: its id is nobody's");
}
