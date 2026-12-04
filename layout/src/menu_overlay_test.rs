//! What a window with one surface records of the menus an app opened: their ids, the control that
//! opens and closes its menu, the cap, and the menus a turn of the window closes.

use azul_core::{
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    menu::{Menu, MenuItem, MenuPopupPosition, StringMenuItem},
};

use super::{resolve_open_menu_position, ExpandedSubmenus, MenuOverlays, MAX_OPEN_MENUS};

fn menu() -> Menu {
    Menu::create(vec![MenuItem::String(StringMenuItem::create("Copy".into()))].into())
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
}

fn phone() -> LogicalSize {
    LogicalSize::new(412.0, 915.0)
}

#[test]
fn a_menu_gets_an_id_and_closes_by_it() {
    let mut menus = MenuOverlays::new();
    assert!(menus.is_empty());
    let first = menus.open(&menu(), rect(10.0, 10.0, 100.0, 40.0), phone()).unwrap();
    let second = menus.open(&menu(), rect(10.0, 200.0, 100.0, 40.0), phone()).unwrap();
    assert_ne!(first, second, "every menu has its own id");
    assert_eq!(menus.len(), 2);
    assert_eq!(menus.get(first).map(|m| m.anchor), Some(rect(10.0, 10.0, 100.0, 40.0)));

    assert!(menus.close(first));
    assert!(!menus.close(first), "closed once");
    assert!(menus.get(first).is_none());
    assert_eq!(menus.len(), 1);

    // An id is never given twice in a window: the page that still names the old menu cannot reach
    // a new one.
    let third = menus.open(&menu(), rect(10.0, 10.0, 100.0, 40.0), phone()).unwrap();
    assert!(third > second);
}

/// The control a menu drops out of opens it and closes it again.
#[test]
fn the_same_control_opens_its_menu_and_a_second_tap_closes_it() {
    let mut menus = MenuOverlays::new();
    let control = rect(20.0, 100.0, 160.0, 40.0);
    assert!(menus.open(&menu(), control, phone()).is_some(), "the first tap opens");
    assert_eq!(menus.open(&menu(), control, phone()), None, "the second closes");
    assert!(menus.is_empty());
    assert!(menus.open(&menu(), control, phone()).is_some(), "the third opens again");
}

/// A point is no control: two context menus at one point are two menus, the newer on top.
#[test]
fn a_point_is_no_control_and_opens_a_menu_every_time() {
    let mut menus = MenuOverlays::new();
    let point = rect(50.0, 60.0, 0.0, 0.0);
    assert!(menus.open(&menu(), point, phone()).is_some());
    assert!(menus.open(&menu(), point, phone()).is_some());
    assert_eq!(menus.len(), 2);
}

/// An app that opens a menu on every frame fills no window: the oldest goes.
#[test]
fn a_window_shows_at_most_a_few_menus_and_the_oldest_goes() {
    let mut menus = MenuOverlays::new();
    let ids: Vec<u64> = (0..=MAX_OPEN_MENUS)
        .map(|i| {
            #[allow(clippy::cast_precision_loss)]
            let y = i as f32 * 60.0;
            menus.open(&menu(), rect(0.0, y, 100.0, 40.0), phone()).unwrap()
        })
        .collect();
    assert_eq!(menus.len(), MAX_OPEN_MENUS);
    assert!(menus.get(ids[0]).is_none(), "the oldest was closed");
    assert!(menus.get(*ids.last().unwrap()).is_some(), "the newest is open");
}

/// A menu belongs to the shape of the window it was opened in.
#[test]
fn a_turn_of_the_window_closes_the_menus_opened_before_it() {
    let mut menus = MenuOverlays::new();
    let before = menus.open(&menu(), rect(10.0, 10.0, 100.0, 40.0), phone()).unwrap();
    let landscape = LogicalSize::new(915.0, 412.0);
    let after = menus.open(&menu(), rect(10.0, 100.0, 100.0, 40.0), landscape).unwrap();

    assert_eq!(menus.close_stale(landscape), vec![before]);
    assert!(menus.get(before).is_none());
    assert!(menus.get(after).is_some());
    assert!(menus.close_stale(landscape).is_empty(), "nothing is stale twice");
}

#[test]
fn a_submenu_unfolds_and_folds_by_its_path() {
    let mut folds = ExpandedSubmenus::default();
    assert!(!folds.is_open(&[2]));
    folds.toggle(&[2]);
    assert!(folds.is_open(&[2]));
    assert!(!folds.is_open(&[2, 0]), "the submenu of it is its own item");
    folds.toggle(&[2, 0]);
    assert!(folds.is_open(&[2, 0]));
    folds.toggle(&[2]);
    assert!(!folds.is_open(&[2]));
    assert!(folds.is_open(&[2, 0]), "folding one does not forget the other");
}

// Where a menu a callback opened appears when the callback named no position (`CallbackInfo::open_menu`,
// `TimerCallbackInfo::open_menu`). Pure: the cursor and the anchor are handed in.

fn cursor() -> Option<LogicalPosition> {
    Some(LogicalPosition::new(300.0, 200.0))
}

/// Verifies `open_menu` without an explicit position opens at the cursor for cursor-relative strategies.
#[test]
fn a_menu_opened_without_a_position_opens_at_the_cursor() {
    let pos =
        resolve_open_menu_position(None, MenuPopupPosition::AutoCursor, cursor(), None);
    assert_eq!((pos.x, pos.y), (300.0, 200.0));
    // Every cursor-relative strategy starts from the pointer too; the
    // backend decides the side.
    for strategy in [
        MenuPopupPosition::BottomLeftOfCursor,
        MenuPopupPosition::BottomRightOfCursor,
        MenuPopupPosition::TopLeftOfCursor,
        MenuPopupPosition::TopRightOfCursor,
    ] {
        let pos = resolve_open_menu_position(None, strategy, cursor(), None);
        assert_eq!((pos.x, pos.y), (300.0, 200.0), "{strategy:?}");
    }
}

/// A position the callback named (`open_menu_at`, `open_menu_for_node`)
/// is where the menu opens, whatever the menu's own strategy and
/// wherever the pointer is.
#[test]
fn a_menu_opened_at_an_explicit_position_keeps_it() {
    let named = Some(LogicalPosition::new(40.0, 60.0));
    for strategy in [
        MenuPopupPosition::AutoCursor,
        MenuPopupPosition::AutoHitRect,
        MenuPopupPosition::BottomOfHitRect,
    ] {
        let pos = resolve_open_menu_position(named, strategy, cursor(), None);
        assert_eq!((pos.x, pos.y), (40.0, 60.0), "{strategy:?}");
    }
}

/// A hit-rect strategy hangs the menu off the anchor's bottom-left
/// corner, as `open_menu_for_node` does; without an anchor it falls back
/// to the pointer rather than to the window's corner.
#[test]
fn a_hit_rect_menu_without_a_position_hangs_off_its_anchor_or_the_cursor() {
    let anchor = Some(LogicalRect::new(
        LogicalPosition::new(100.0, 50.0),
        LogicalSize::new(120.0, 24.0),
    ));
    let pos =
        resolve_open_menu_position(None, MenuPopupPosition::AutoHitRect, cursor(), anchor);
    assert_eq!((pos.x, pos.y), (100.0, 74.0));
    let pos =
        resolve_open_menu_position(None, MenuPopupPosition::BottomOfHitRect, cursor(), None);
    assert_eq!((pos.x, pos.y), (300.0, 200.0));
}

/// Verifies menu placement falls back to `(0, 0)` when neither cursor nor anchor is available.
#[test]
fn a_menu_with_nothing_to_open_at_opens_at_the_origin() {
    let pos = resolve_open_menu_position(None, MenuPopupPosition::AutoCursor, None, None);
    assert_eq!((pos.x, pos.y), (0.0, 0.0));
}

/// A menu a callback opened at a point, on no control, hangs from that point as a rect with no size.
#[test]
fn a_menu_opened_on_no_control_hangs_from_its_point() {
    let mut lw = crate::window::LayoutWindow::new(rust_fontconfig::FcFontCache::default())
        .expect("a layout window");
    let at = LogicalPosition::new(30.0, 40.0);
    assert!(lw.open_menu_at(&menu(), at, None, phone()));
    let anchor = lw.menu_overlays.menus().first().map(|m| m.anchor);
    assert_eq!(anchor, Some(LogicalRect::new(at, LogicalSize::zero())));
}

/// A menu opened for a control hangs from the control's rect, whatever point was resolved.
#[test]
fn a_menu_opened_for_a_control_hangs_from_its_rect() {
    let mut lw = crate::window::LayoutWindow::new(rust_fontconfig::FcFontCache::default())
        .expect("a layout window");
    let control = rect(10.0, 20.0, 100.0, 30.0);
    assert!(lw.open_menu_at(&menu(), LogicalPosition::new(10.0, 50.0), Some(control), phone()));
    assert_eq!(lw.menu_overlays.menus().first().map(|m| m.anchor), Some(control));
}
