//! A right click on a data table through the engine's dispatcher: the event holds the pointer in WINDOW pixels (the table sits 30 px
//! from the window's left edge and 10 px from its top here), the whole selection in the order shown, and the keys the right click was
//! made with. The last test runs the flow of `examples/rust/src/data_table_menu.rs` step for step: the app opens a menu at the pointer
//! from the `ContextMenu` event, the menu item carries the selected rows, and picking it acts on every one of them. The headless host has
//! no layout callback, so no menu is drawn into its page: the test takes the item's callback data where the app made it and runs the
//! item's action on it. The menu rows of a window are the engine's (`layout/tests/a_menu_of_a_window_with_one_surface_opens_inside_it.rs`).

use std::sync::{Arc, Mutex};

use azul_core::{
    callbacks::Update,
    dom::Dom,
    geom::LogicalPosition,
    menu::{Menu, MenuItem, MenuItemVec, StringMenuItem},
    refany::RefAny,
    styled_dom::StyledDom,
};

use super::data_table_mouse_ops_tests::{assert_passes, hold, keys, primary_key, release_all, row_y, run, X};
use crate::{
    callbacks::CallbackInfo,
    widgets::{
        data_table::{fixtures::small, DataTable, DataTableEvent, DataTableEventKind, DataTableOnEventCallbackType},
        themes::UiTheme,
    },
};

/// What the app hears and does: every event, and the rows each picked menu item acted on.
#[derive(Default)]
struct Model {
    events: Vec<DataTableEvent>,
    acted_on: Vec<Vec<u32>>,
    /// The menus the app opened: the label of its one item, the window pixels it was opened at, and the data its callback carries.
    opened: Vec<(String, (f32, f32), RefAny)>,
}

type Shared = Arc<Mutex<Model>>;

/// What a menu item carries (the example's `Delete`): the app, and the rows the menu was opened for.
struct Pick {
    model: Shared,
    rows: Vec<u32>,
}

/// The example's `on_table_event`: store what happened, and on a `ContextMenu` open the menu for the whole selection at the pointer.
extern "C" fn on_event(mut data: RefAny, mut info: CallbackInfo, event: DataTableEvent) -> Update {
    let Some(model) = data.downcast_ref::<Shared>().map(|m| (*m).clone()) else {
        return Update::DoNothing;
    };
    let rows = event.view.selected_rows_shown(1000).as_slice().to_vec();
    let at = LogicalPosition::new(event.window_x, event.window_y);
    let menu_asked = event.kind == DataTableEventKind::ContextMenu;
    model.lock().expect("model").events.push(event);
    if menu_asked && !rows.is_empty() {
        let label = format!("Delete {} rows", rows.len());
        let carried = RefAny::new(Pick { model: model.clone(), rows });
        let item = StringMenuItem::create(label.clone().into()).with_callback(carried.clone(), on_pick as usize);
        info.open_menu_at(Menu::create(MenuItemVec::from_vec(vec![MenuItem::String(item)])), at);
        model.lock().expect("model").opened.push((label, (at.x, at.y), carried));
    }
    Update::DoNothing
}

/// The example's `on_delete`: the item acts on every row it carries.
extern "C" fn on_pick(mut data: RefAny, _info: CallbackInfo) -> Update {
    act(&mut data);
    Update::DoNothing
}

fn act(data: &mut RefAny) {
    let Some(pick) = data.downcast_ref::<Pick>() else {
        return;
    };
    pick.model.lock().expect("model").acted_on.push(pick.rows.clone());
}

fn table(model: &Shared) -> DataTable {
    small()
        .with_theme(UiTheme::Flat)
        .with_on_event(RefAny::new(model.clone()), on_event as DataTableOnEventCallbackType)
}

/// The table in a 400 x 300 px box 30 px from the window's left edge and 10 px from its top.
fn offset_page(table: DataTable) -> StyledDom {
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; width: 400px; height: 300px; margin-left: 30px; margin-top: 10px;")
            .with_child(table.dom()),
    );
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 430px; height: 310px; }");
    StyledDom::create(&mut dom, css)
}

/// A click of the window at the table's `(x, y)`: the box is 30 px right and 10 px down.
fn at(x: f32, y: f32, button: &str) -> serde_json::Value {
    serde_json::json!({ "op": "click", "x": 30.0 + x, "y": 10.0 + y, "button": button })
}

fn left(position: u32) -> serde_json::Value {
    at(X, row_y(position), "left")
}

fn right(position: u32) -> serde_json::Value {
    at(X, row_y(position), "right")
}

fn menus(model: &Shared) -> Vec<DataTableEvent> {
    model
        .lock()
        .expect("model")
        .events
        .iter()
        .filter(|e| e.kind == DataTableEventKind::ContextMenu)
        .cloned()
        .collect()
}

#[test]
fn a_right_click_hands_over_the_pointer_in_window_pixels_and_the_selected_rows_in_shown_order() {
    let model: Shared = Arc::new(Mutex::new(Model::default()));
    let result = run(
        "table_right_click_window_px",
        offset_page(table(&model)),
        vec![
            left(2),
            hold("shift", false),
            left(4),
            release_all(),
            right(3),
        ],
    );
    assert_passes(&result);
    let menu = menus(&model);
    assert_eq!(menu.len(), 1);
    let e = &menu[0];
    assert_eq!(e.cell.row, 3, "the row under the pointer");
    assert_eq!(keys(e), vec![2, 3, 4], "a right click on a selected row keeps the whole selection");
    assert_eq!(e.view.selected_rows_shown(1000).as_slice(), &[2, 3, 4]);
    assert!(e.x.is_finite() && e.y.is_finite(), "the table's own pixels are there too");
    assert_eq!((e.window_x, e.window_y), (30.0 + X, 10.0 + row_y(3)), "the window's pixels: what open_menu_at takes");
}

#[test]
fn a_right_click_on_a_row_that_is_not_selected_selects_it_as_a_left_click_with_the_same_keys_does() {
    let model: Shared = Arc::new(Mutex::new(Model::default()));
    let result = run(
        "table_right_click_keys",
        offset_page(table(&model)),
        vec![
            left(2),
            left(3),
            // Ctrl: the row is added to the selection (the anchor is row 3 from the left click before)
            hold(primary_key(), false),
            right(6),
            release_all(),
            // Shift: the rows from the anchor (6, the row the Ctrl right click made the anchor) to the row
            hold("shift", false),
            right(7),
            release_all(),
            // no key: the row alone
            right(0),
            // a row that is selected keeps the selection, whatever is held
            hold(primary_key(), false),
            right(0),
            release_all(),
        ],
    );
    assert_passes(&result);
    let menu = menus(&model);
    assert_eq!(menu.len(), 4, "one menu for each right click");
    assert_eq!(keys(&menu[0]), vec![3, 6], "plain click 3, Ctrl right click on 6 adds it");
    assert!(menu[0].ctrl && !menu[0].shift, "the event says Ctrl was held");
    assert_eq!(keys(&menu[1]), vec![6, 7], "Shift right click on 7: the rows from the anchor 6");
    assert!(menu[1].shift && !menu[1].ctrl);
    assert_eq!(keys(&menu[2]), vec![0], "no key: the row alone");
    assert!(!menu[2].shift && !menu[2].ctrl);
    assert_eq!(keys(&menu[3]), vec![0], "Ctrl on the row that is selected keeps the selection and does not toggle the row out");
    assert!(menu[3].ctrl);
}

#[test]
fn a_menu_from_the_event_acts_on_every_selected_row_of_a_sorted_table() {
    let model: Shared = Arc::new(Mutex::new(Model::default()));
    let result = run(
        "table_menu_acts_on_every_selected_row",
        offset_page(table(&model)),
        vec![
            // sort by Date (the third column, x = 250): the rows shown are no longer in the app's order. Its days repeat every 366 rows, so
            // the rows at positions 2 to 4 are three rows of two different days: 732, then 169 and 535 (or the ties the other way round)
            at(250.0, 15.0, "left"),
            left(2),
            hold("shift", false),
            left(4),
            release_all(),
            right(3),
        ],
    );
    assert_passes(&result);
    let menu = menus(&model);
    assert_eq!(menu.len(), 1, "the menu was asked for once");
    let mut opened = std::mem::take(&mut model.lock().expect("model").opened);
    assert_eq!(opened.len(), 1, "the app opened one menu");
    assert_eq!(opened[0].0, "Delete 3 rows", "its item says how many rows it acts on");
    assert_eq!(opened[0].1, (30.0 + X, 10.0 + row_y(3)), "opened at the pointer, in the window's pixels");
    act(&mut opened[0].2);
    let shown = menu[0].view.selected_rows_shown(1000).as_slice().to_vec();
    assert_eq!(shown.len(), 3, "three rows are selected");
    let mut ascending = shown.clone();
    ascending.sort_unstable();
    assert_ne!(shown, ascending, "the rows come in the order the table shows them, not the app's order: {shown:?}");
    let acted = model.lock().expect("model").acted_on.clone();
    assert_eq!(acted, vec![shown], "the picked item acted on all three rows, in that order");
}
