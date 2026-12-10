//! A popup is in the picture of the window that opened it (QA run 48475960904: every desktop picture of a sheet showed the page behind it).
//!
//! On a desktop a sheet, a popover and a list are windows of their own. The headless backend runs each as a child
//! window with a CPU frame of its own, and the frame of the window that opened it is the page. The picture of the window
//! (`CallbackInfo::render_screenshot`, which the `take_screenshot` op of a script and the pictures of the site take) held
//! that page and nothing else.
//!
//! A popup of a window a script can ask about publishes its frame to the mailbox it shares with its owner. The owner
//! collects what its popups published after every turn of the loop, and its picture paints them over the page, at the
//! place the popup stands, the last opened on top.
//!
//! The page is a desktop's (800 x 600). The sheet hangs off a row of it, below, 200 x 150, magenta. The list that hangs
//! off a row of the sheet is 200 x 60, cyan, as wide as that row. The picture is taken as the debug server's
//! `take_screenshot` takes it: in a timer of the window.

use super::*;
use azul_core::{
    dom::{DomId, IdOrClass, NodeData, NodeType},
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
};

const MAGENTA: [u8; 3] = [255, 0, 255];
const CYAN: [u8; 3] = [0, 255, 255];

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![IdOrClass::Class(name.into())].into()
}

/// Whether the app has the sheet open: what its layout callback reads.
struct Sheet {
    open: bool,
}

/// `body > [div.top (100 px), div.row (40 px, 120 wide, 20 px from the left) > popover (below its row) > div.sheet
/// (200 x 150, magenta), div.page]`. The popover is open when the app says so.
fn page(data: &mut RefAny, sheet: Dom) -> Dom {
    let open = data.downcast_ref::<Sheet>().is_some_and(|s| s.open);
    let config = if open {
        TransientWindowConfig::opened()
    } else {
        TransientWindowConfig::closed()
    };
    let popover = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        config
            .with_anchor(TransientAnchor::Bottom)
            .with_dismiss(TransientDismiss::None),
    )))
    .with_child(sheet);
    Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_ids_and_classes(class("top")).with_css("height: 100px;"))
        .with_child(
            Dom::create_div()
                .with_ids_and_classes(class("row"))
                .with_css("height: 40px; width: 120px; margin-left: 20px;")
                .with_child(popover),
        )
        .with_child(Dom::create_div().with_ids_and_classes(class("page")).with_css("height: 600px;"))
}

fn sheet() -> Dom {
    Dom::create_div()
        .with_ids_and_classes(class("sheet"))
        .with_css("width: 200px; height: 150px; background-color: #ff00ff;")
}

extern "C" fn page_with_a_sheet(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    page(&mut data, sheet())
}

/// The sheet holds a row of 200 x 40 with a list open below it, as wide as the row: a list that hangs off a sheet, the combobox of a form.
extern "C" fn page_with_a_sheet_that_holds_a_list(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let list = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        TransientWindowConfig::opened()
            .with_anchor(TransientAnchor::Bottom)
            .with_dismiss(TransientDismiss::None),
    )))
    .with_child(
        Dom::create_div()
            .with_ids_and_classes(class("list"))
            .with_css("width: 200px; height: 60px; background-color: #00ffff;"),
    );
    page(
        &mut data,
        sheet().with_child(
            Dom::create_div()
                .with_ids_and_classes(class("field"))
                .with_css("width: 200px; height: 40px;")
                .with_child(list),
        ),
    )
}

/// The page laid out and settled in a desktop window (800 x 600) of a script's run (the frame is published). The sheet
/// is closed.
fn settled(layout: azul_core::callbacks::LayoutCallbackType) -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    let state = Arc::new(RefCell::new(RefAny::new(Sheet { open: false })));
    let mut window = make_window_sized(&state, layout, 800.0, 600.0);
    // What `AZ_E2E` / `AZ_DEBUG` switch on when a window opens.
    window.publish_presented_frame = true;
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();
    (state, window)
}

/// The app opens or closes the sheet, and the pass that follows runs.
fn set_the_sheet_open(state: &Arc<RefCell<RefAny>>, window: &mut HeadlessWindow, open: bool) {
    state
        .borrow_mut()
        .downcast_mut::<Sheet>()
        .expect("the state of the app")
        .open = open;
    window.common.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
    window.regenerate_layout().expect("a pass");
    let _ = window.common.take_regeneration();
}

/// Turns of the loop of a window that opens popups: its children are made and pumped, and what they published is collected.
fn turns(window: &mut HeadlessWindow, n: usize) {
    for _ in 0..n {
        window.pump_once(true);
        window.pump_children();
    }
}

/// A script's run switches the frame of every window on, a popup's included. A popup is made when the owner's turn
/// finds it, so the test switches it on and has the popup paint once more.
fn publish_the_frames_of_the_popups(window: &mut HeadlessWindow) {
    for child in &mut window.children {
        child.publish_presented_frame = true;
        child.regenerate_layout().expect("the popup paints");
        let _ = child.common.take_regeneration();
    }
}

/// A script's `dpi_changed`: the window keeps its logical size and is painted again on the new display.
fn set_the_density(window: &mut HeadlessWindow, dpi: u32) {
    window.snapshot_window_state_baseline("headless.test.popup_picture_density");
    window
        .common
        .update_window_state(event::WindowStateSource::Os, |ws| {
            ws.size.dpi = dpi;
        });
    let _ = window.process_window_events(0);
    window
        .common
        .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
    window.regenerate_layout().expect("the pass on the new display");
    let _ = window.common.take_regeneration();
}

/// What the picture of the window holds: its size in device pixels and its pixels.
struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

#[derive(Default)]
struct Shots {
    taken: Vec<Picture>,
    error: Option<String>,
}

/// What the debug server's timer runs for a `take_screenshot`: the pixels of the window, rendered where the window is.
extern "C" fn take_the_screenshot(
    mut data: RefAny,
    info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    if let Some(mut shots) = data.downcast_mut::<Shots>() {
        match info.callback_info.render_screenshot(DomId::ROOT_ID) {
            Ok(pixmap) => shots.taken.push(Picture {
                width: pixmap.width(),
                height: pixmap.height(),
                rgba: pixmap.data().to_vec(),
            }),
            Err(e) => shots.error = Some(e.as_str().to_string()),
        }
    }
    azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
}

/// The picture of the window as a script takes it, on the next turn.
fn the_picture(window: &mut HeadlessWindow) -> Picture {
    let shots = RefAny::new(Shots::default());
    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            shots.clone(),
            take_the_screenshot as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..3 {
        window.pump_once(true);
    }
    let mut cell = shots;
    let mut shots = cell.downcast_mut::<Shots>().expect("the shots of the test");
    assert_eq!(shots.error, None, "the picture is taken");
    shots.taken.pop().expect("the timer took a picture")
}

/// The box around the pixels of `rgb` in `picture`: `(left, top, right, bottom)` in device pixels, and how many there are.
fn box_of(picture: &Picture, rgb: [u8; 3]) -> Option<((u32, u32, u32, u32), usize)> {
    let mut found: Option<(u32, u32, u32, u32)> = None;
    let mut count = 0;
    for y in 0..picture.height {
        for x in 0..picture.width {
            let i = ((y * picture.width + x) * 4) as usize;
            if picture.rgba[i..i + 3] == rgb && picture.rgba[i + 3] == 255 {
                count += 1;
                found = Some(match found {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
    }
    found.map(|b| (b, count))
}

/// The sheet is open in a window of its own: the owner has one child, the popup.
fn assert_one_popup(window: &HeadlessWindow) {
    assert_eq!(window.children.len(), 1, "the sheet is a window of its own");
    assert_eq!(
        window.children[0].common.current_window_state().window_id.as_str(),
        "azul-transient",
        "and it is the window of a transient window"
    );
}

/// THE case: the picture of a window with a sheet open holds the sheet, magenta, where it stands.
#[test]
fn the_picture_of_a_window_holds_the_sheet_that_is_open_over_it() {
    let (state, mut window) = settled(page_with_a_sheet);
    let page_only = the_picture(&mut window);
    assert_eq!((page_only.width, page_only.height), (800, 600), "the picture is the window");
    assert!(box_of(&page_only, MAGENTA).is_none(), "premise: the page holds no magenta");

    set_the_sheet_open(&state, &mut window, true);
    turns(&mut window, 2);
    assert_one_popup(&window);
    publish_the_frames_of_the_popups(&mut window);
    turns(&mut window, 2);

    let shown = the_picture(&mut window);
    let (found, count) = box_of(&shown, MAGENTA).expect("the sheet is in the picture");
    // The row is at (20, 100), 120 x 40: the sheet opens below it, 200 x 150.
    assert_eq!(found, (20, 140, 219, 289), "the sheet is where it stands, at its measured size");
    assert_eq!(count, 200 * 150, "and all of it is there");
    assert_eq!((shown.width, shown.height), (800, 600), "the picture is still the window");
}

/// What the picture holds follows the sheet: gone with it.
#[test]
fn the_picture_of_a_window_does_not_hold_a_sheet_that_closed() {
    let (state, mut window) = settled(page_with_a_sheet);
    set_the_sheet_open(&state, &mut window, true);
    turns(&mut window, 2);
    publish_the_frames_of_the_popups(&mut window);
    turns(&mut window, 2);
    assert!(box_of(&the_picture(&mut window), MAGENTA).is_some(), "premise: the sheet is in the picture");

    set_the_sheet_open(&state, &mut window, false);
    // The pass that closed the sheet came before this picture; the popup window itself is closed by the turns after it.
    let at_once = the_picture(&mut window);
    assert!(box_of(&at_once, MAGENTA).is_none(), "the sheet is gone with the owner's pass that closed it");
    turns(&mut window, 3);
    assert!(window.children.is_empty(), "the popup window is closed");
    assert!(box_of(&the_picture(&mut window), MAGENTA).is_none());
}

/// A list that hangs off the sheet is a window of its own the owner of the sheet does not know: the sheet collects it,
/// and the picture of the window holds both, the list over the sheet.
#[test]
fn the_picture_of_a_window_holds_a_list_that_hangs_off_the_sheet() {
    let (state, mut window) = settled(page_with_a_sheet_that_holds_a_list);
    set_the_sheet_open(&state, &mut window, true);
    // The sheet is made, lays itself out, and opens the list; the list is made by the next turn.
    turns(&mut window, 4);
    assert_eq!(window.children.len(), 2, "the sheet and its list are windows of the window");
    publish_the_frames_of_the_popups(&mut window);
    turns(&mut window, 3);

    let shown = the_picture(&mut window);
    let (sheet, sheet_pixels) = box_of(&shown, MAGENTA).expect("the sheet is in the picture");
    let (list, list_pixels) = box_of(&shown, CYAN).expect("the list is in the picture");
    assert_eq!((sheet.0, sheet.1), (20, 140), "the sheet is where it stands");
    // The row of the sheet is 40 high: the list opens below it, at the left edge of the sheet.
    assert_eq!((list.0, list.1), (20, 180), "the list stands in the coordinates of the window, not of the sheet");
    assert_eq!(list_pixels, 200 * 60, "all of the list is there, over the sheet");
    assert_eq!(sheet_pixels, 200 * 150 - 200 * 60, "and it covers the sheet where it stands");
}

/// A popup is on the display of its window: when a script gives the window twice the density, the sheet that is open
/// has it too, and the picture holds it at twice the pixels, in the same place.
#[test]
fn the_picture_of_a_window_holds_a_sheet_at_the_density_of_the_window() {
    let (state, mut window) = settled(page_with_a_sheet);
    set_the_sheet_open(&state, &mut window, true);
    turns(&mut window, 2);
    publish_the_frames_of_the_popups(&mut window);
    turns(&mut window, 2);
    let at_one = the_picture(&mut window);
    assert_eq!(box_of(&at_one, MAGENTA).map(|(b, _)| b), Some((20, 140, 219, 289)), "premise: the sheet at 1x");

    set_the_density(&mut window, 192);
    turns(&mut window, 4);
    let at_two = the_picture(&mut window);
    assert_eq!((at_two.width, at_two.height), (1600, 1200), "the picture is the window at 2x");
    let (found, count) = box_of(&at_two, MAGENTA).expect("the sheet is in the picture");
    assert_eq!(found, (40, 280, 439, 579), "the sheet is in the same place, in twice the pixels");
    assert_eq!(count, 400 * 300, "and all of it is there, at the density of the window");
}
