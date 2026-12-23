use super::*;

const DOUBLE_CLICK: u64 = 500;
const ICONS: ViewLayout = ViewLayout::LargeIcons;

/// A pane that is there for `key`.
fn there(key: &str) -> Pane {
    let mut pane = Pane::default();
    pane.set(Some(key));
    pane
}

/// The pane comes for a file and goes when nothing that it can show is selected.
#[test]
fn the_pane_comes_for_a_file_and_goes_without_one() {
    let mut pane = Pane::default();
    assert_eq!(pane.wants(Some("a.png"), 0), Step::Changed);
    assert_eq!(pane.item(), Some("a.png"));
    assert_eq!(pane.wants(Some("b.txt"), 500), Step::Stays, "it is there: the next file shows at once");
    assert_eq!(pane.item(), Some("b.txt"));
    assert_eq!(pane.wants(None, 0), Step::Changed);
    assert!(!pane.is_there());
}

/// Icons flow into other rows when the pane comes: it waits until no second click can follow, so a double click hits what the first click hit.
#[test]
fn a_double_click_hits_the_item_that_the_first_click_hit() {
    assert_eq!(wait_ms(ICONS, false, By::Click(Under::Files), DOUBLE_CLICK), DOUBLE_CLICK);
    assert_eq!(wait_ms(ViewLayout::Details, false, By::Click(Under::Files), DOUBLE_CLICK), 0, "the rows of the list stay where they are");
    assert_eq!(wait_ms(ViewLayout::Details, false, By::Click(Under::Pane), DOUBLE_CLICK), DOUBLE_CLICK, "the pane would come under the pointer");
    assert_eq!(wait_ms(ViewLayout::Details, true, By::Click(Under::Files), DOUBLE_CLICK), DOUBLE_CLICK, "the sheet may cover the row");

    let mut pane = Pane::default();
    let Step::Waits(number) = pane.wants(Some("a.png"), DOUBLE_CLICK) else { panic!("it waits") };
    assert!(!pane.is_there(), "the second click finds the icons where they were");
    assert!(pane.waited(number, Some("a.png")));
    assert!(pane.is_there());
}

/// Walking through files with the arrow keys: a folder between two pictures takes nothing away.
#[test]
fn a_walk_with_the_arrow_keys_does_not_flicker() {
    let wait = wait_ms(ViewLayout::Details, false, By::Keys, DOUBLE_CLICK);
    assert_eq!(wait, KEYS_MS);
    let mut pane = there("a.png");
    let Step::Waits(number) = pane.wants(None, wait) else { panic!("it waits") };
    assert_eq!(pane.item(), Some("a.png"), "it keeps what it shows while it waits");
    assert_eq!(pane.wants(Some("c.png"), wait), Step::Stays);
    assert!(!pane.waited(number, Some("c.png")), "the walk went on: the wait of the folder is void");
    assert_eq!(pane.item(), Some("c.png"));

    let Step::Waits(number) = pane.wants(None, wait) else { panic!("it waits") };
    assert!(pane.waited(number, None), "the walk rests at the folder");
    assert!(!pane.is_there());
}

/// The same selection once more changes nothing and starts no second wait.
#[test]
fn the_same_selection_is_no_news() {
    let mut pane = Pane::default();
    let Step::Waits(number) = pane.wants(Some("a.png"), DOUBLE_CLICK) else { panic!("it waits") };
    assert_eq!(pane.wants(Some("a.png"), DOUBLE_CLICK), Step::Stays);
    assert!(pane.waited(number, Some("a.png")), "the first wait still counts");
}

/// A sheet that was swiped away stays away for its file until the person chooses again.
#[test]
fn a_sheet_that_was_swiped_away_comes_with_the_next_tap() {
    let mut pane = there("a.png");
    pane.dragged(300.0);
    pane.dragged(120.0);
    assert_eq!(pane.drag_ended(), Some(300.0), "the height before the swipe");
    assert_eq!(pane.drag_ended(), None);
    pane.put_away();
    assert!(!pane.is_there() && pane.is_put_away());
    assert_eq!(pane.wants(Some("a.png"), 0), Step::Stays, "not by itself");
    pane.chosen();
    assert_eq!(pane.wants(Some("a.png"), 0), Step::Changed);

    pane.put_away();
    assert_eq!(pane.wants(Some("b.png"), 0), Step::Changed, "another file");
}

/// While a phone's list scrolls, the sheet shows what lies at the top edge, a folder too, and stays.
#[test]
fn a_sheet_follows_the_list_and_stays() {
    let mut pane = there("a.png");
    pane.moves_to("folder/", None);
    assert_eq!(pane.item(), Some("folder/"));
    assert_eq!(pane.wants(None, 0), Step::Stays);
    pane.leave();
    pane.moves_to("b.png", Some("b.png"));
    assert!(!pane.is_there(), "a pane that is away does not come by a scroll");
}

/// A small window keeps its files.
#[test]
fn a_small_window_has_no_room() {
    assert!(has_room(false, (1200.0, 800.0), 48.0, 320.0));
    assert!(!has_room(false, (640.0, 800.0), 48.0, 320.0));
    assert!(has_room(true, (390.0, 800.0), 0.0, 212.0));
    assert!(!has_room(true, (800.0, 390.0), 0.0, 212.0));
    assert!(has_room(false, (0.0, 0.0), 48.0, 320.0), "not known yet");
}
