//! A right click on a data table opens a menu, and the menu acts on EVERY selected row.
//!
//! The table itself selects the row under the pointer when it was not selected, then tells the app with a `ContextMenu` event. The
//! event holds the pointer in window pixels (`window_x`, `window_y`, what `open_menu_at` takes), and `view.selected_rows_shown`
//! lists the selected rows in the order the table shows them. A row that is already selected keeps the whole selection, so a right
//! click on one of three selected rows opens the menu for three rows.
//!
//! The menu item carries the rows with its callback. Picking it deletes them all and clears the selection. The same flow runs through
//! the engine's dispatcher in `layout/src/e2e/data_table_menu_ops_tests.rs`.

use azul::{
    callbacks::{DataTableDataSourceCallbackType, DataTableOnEventCallbackType},
    menu::{Menu, MenuItem, StringMenuItem},
    prelude::*,
    widgets::{
        DataTable, DataTableCell, DataTableCellRef, DataTableColumn, DataTableEvent,
        DataTableEventKind, DataTableSortKind, DataTableView,
    },
};

/// What the app keeps: the rows and the table's view (store every event's view).
struct Orders {
    names: Vec<String>,
    view: DataTableView,
}

/// What a menu item carries: the app, and the rows the menu was opened for.
struct Delete {
    app: RefAny,
    rows: Vec<u32>,
}

/// The data callback: the one cell the table asks for.
extern "C" fn cell(mut app: RefAny, at: DataTableCellRef) -> DataTableCell {
    let Some(orders) = app.downcast_ref::<Orders>() else {
        return DataTableCell::empty();
    };
    match (at.column, orders.names.get(at.row as usize)) {
        (0, Some(name)) => DataTableCell::create_text(name.as_str()),
        (1, Some(_)) => DataTableCell::create_text(format!("#{:04}", at.row).as_str()),
        _ => DataTableCell::empty(),
    }
}

/// Every event of the table. A `ContextMenu` opens the menu for the whole selection, at the pointer.
extern "C" fn on_table_event(mut app: RefAny, mut info: CallbackInfo, event: DataTableEvent) -> Update {
    let rows = {
        let Some(mut orders) = app.downcast_mut::<Orders>() else {
            return Update::DoNothing;
        };
        let count = u32::try_from(orders.names.len()).unwrap_or(u32::MAX);
        let rows = event.view.selected_rows_shown(count).as_slice().to_vec();
        orders.view = event.view.clone();
        rows
    };
    if event.kind == DataTableEventKind::ContextMenu && !rows.is_empty() {
        let label = format!("Delete {} rows", rows.len());
        let item = StringMenuItem::create(label.as_str())
            .with_callback(RefAny::new(Delete { app: app.clone(), rows }), on_delete);
        info.open_menu_at(
            Menu::create(vec![MenuItem::string(item)]),
            LogicalPosition::create(event.window_x, event.window_y),
        );
    }
    Update::RefreshDom
}

/// The menu item: every row the menu was opened for goes, and the selection with them.
extern "C" fn on_delete(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, mut rows)) = data
        .downcast_ref::<Delete>()
        .map(|d| (d.app.clone(), d.rows.clone()))
    else {
        return Update::DoNothing;
    };
    let Some(mut orders) = app.downcast_mut::<Orders>() else {
        return Update::DoNothing;
    };
    // Last row first: a row removed does not move the ones before it.
    rows.sort_unstable_by(|a, b| b.cmp(a));
    for row in rows {
        if (row as usize) < orders.names.len() {
            orders.names.remove(row as usize);
        }
    }
    orders.view = DataTableView::create();
    Update::RefreshDom
}

extern "C" fn layout(mut app: RefAny, _: LayoutCallbackInfo) -> Dom {
    let (count, view) = {
        let Some(orders) = app.downcast_ref::<Orders>() else {
            return Dom::create_body();
        };
        (u32::try_from(orders.names.len()).unwrap_or(u32::MAX), orders.view.clone())
    };
    let columns = vec![
        DataTableColumn::create("Customer", 200.0, DataTableSortKind::Text),
        DataTableColumn::create("Order", 100.0, DataTableSortKind::Text),
    ];
    let table = DataTable::create(columns, count)
        .with_row_checkboxes(true)
        .with_view(view)
        .with_data_source(app.clone(), cell as DataTableDataSourceCallbackType)
        .with_on_event(app.clone(), on_table_event as DataTableOnEventCallbackType);
    Dom::create_body()
        .with_css("display: flex; flex-direction: column; height: 100%; margin: 0; padding: 0;")
        .with_child(table.dom())
}

fn main() {
    let names = ["Abe", "Berger", "Chen", "Dietz", "Evans", "Fischer", "Garcia", "Hoang"]
        .iter()
        .map(|n| (*n).to_string())
        .collect();
    let data = RefAny::new(Orders {
        names,
        view: DataTableView::create(),
    });
    let app = App::create(data, AppConfig::create());
    let mut options = WindowCreateOptions::create(layout);
    options.window_state.title = "Right click on selected rows".into();
    options.window_state.size.dimensions.width = 480.0;
    options.window_state.size.dimensions.height = 360.0;
    app.run(options);
}
