//! The direct handles of a table in the editor.
//!
//! While the document is editable, every cell of a table carries its part of the handles as islands AFTER its text (like a
//! check item's box): the cell's text (a block of its own beside them) stays child 0, so the engine's `[block, row, cell]` paths hold.
//!
//! - a hit strip on the right edge of every cell that is not in the last column (6 px wide, invisible until hovered, an
//!   accent line on hover, the cursor `col-resize`): the border of the column; the strips of one column stand one above the
//!   other, so the border is one line down the table;
//! - a hit strip on the bottom edge of every cell (the same, `row-resize`): the border of the row;
//! - a grip at the left of each row, outside the table: the same drag as the row's border, big enough for a finger;
//! - a round `+` at the right end of the first row (add a column) and one below the first cell of the last row (add a row).
//!
//! A press on a border or a grip starts a drag: the sizes of the table as they are shown are read from the layout, the two
//! columns beside the border (or the row) follow the pointer while it moves, and when the pointer is up the document takes
//! the new sizes through its history (one undo step) and the editor builds the table again. The moves and the release are
//! window-level events of the editing host (the pointer leaves the strip at once), as the drags of the sidebar family are;
//! a finger drags the same way.

use alloc::{format, string::String, vec::Vec};

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole},
    callbacks::Update,
    dom::{AttributeType, Dom, DomNodeId, EventFilter, HoverEventFilter},
    events::WindowEventFilter,
    refany::RefAny,
};
use azul_css::{
    props::{
        layout::{LayoutHeight, LayoutWidth},
        property::CssProperty,
    },
    AzString,
};

use super::{EditorData, RenderCtx};
use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::{
        pointer::{ancestor_with_class, on_screen_rect, window_point},
        rich_text::{
            doc::RichTable,
            history::RichEditGroup,
            html as rich_html,
            table::{resized_columns, resized_row, whole_px},
        },
    },
};

/// Every handle of a table.
pub const TABLE_HANDLE_CLASS: &str = "__azul-rich-table-handle";
/// The strip on the right edge of a cell: the border between its column and the next.
pub const TABLE_COLUMN_BORDER_CLASS: &str = "__azul-rich-table-col-border";
/// The strip on the bottom edge of a cell: the border below its row.
pub const TABLE_ROW_BORDER_CLASS: &str = "__azul-rich-table-row-border";
/// The grip at the left of a row.
pub const TABLE_ROW_HANDLE_CLASS: &str = "__azul-rich-table-row-handle";
/// The `+` below the table: a row after the last one.
pub const TABLE_ADD_ROW_CLASS: &str = "__azul-rich-table-add-row";
/// The `+` at the right of the table: a column after the last one.
pub const TABLE_ADD_COLUMN_CLASS: &str = "__azul-rich-table-add-col";

/// How far a press must travel, in px, before it is a drag and the sizes follow it.
const DRAG_SLOP: f32 = 3.0;
/// The room an editable table keeps under it, px: the round `+` that adds a row (22 px) stands there, 4 px under the last row, so it
/// covers no text of the table and none of the block that follows.
pub(super) const ROOM_BELOW_PX: f32 = 30.0;
/// The room an editable table keeps at its right for the round `+` that adds a column: the `+` stands 4 px right of the last
/// column, clear of the header's text (it stood on the border, over the last letters of a narrow column's header).
pub(super) const ROOM_RIGHT_PX: f32 = 30.0;

/// What a handle does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HandleKind {
    /// Drags the border after column `index`.
    ColumnBorder,
    /// Drags the bottom border of row `index`.
    RowBorder,
    /// Adds a row after row `index`.
    AddRow,
    /// Adds a column after column `index`.
    AddColumn,
}

/// The payload of a handle's callbacks: the editor, the table's block, what the handle does and where.
struct HandleRef {
    editor: RefAny,
    block: usize,
    kind: HandleKind,
    index: usize,
}

/// A drag in flight: what the editor remembers between the press on a handle and the release.
#[derive(Debug, Clone)]
pub(super) struct TableDrag {
    /// The table's block.
    block: usize,
    /// A column border or a row border.
    kind: HandleKind,
    /// The border's column, or the row.
    index: usize,
    /// The table's element, which the sizes shown while moving are written below.
    table: DomNodeId,
    /// Where the pointer was at the press.
    start: (f32, f32),
    /// The width of every column at the press, in px.
    widths: Vec<u32>,
    /// The height of the dragged row at the press, in px.
    height: u32,
    /// The pointer has gone farther than the slop.
    moved: bool,
    /// Where the pointer was at its last move (a lifted finger has no place of its own).
    last: (f32, f32),
}

// ==== The DOM ====

/// The CSS of a hit strip on the edge of a cell: invisible until the pointer is over it, then an accent line 2 px wide.
fn strip_css(side: &str, cursor: &str, narrow_phone: &str) -> String {
    format!(
        "position: absolute; {position} box-sizing: border-box; border-{side}: 2px solid rgba(0, 0, 0, 0); \
         cursor: {cursor}; user-select: none; z-index: 2; \
         :hover {{ border-{side}: 2px solid system:accent; }} \
         @media (max-width: 600px) {{ {narrow_phone} }}",
        position = if side == "right" {
            "top: 0px; bottom: 0px; right: 0px; width: 6px;"
        } else {
            "left: 0px; right: 0px; bottom: 0px; height: 6px;"
        },
    )
}

/// A handle island: not text, named for a screen reader, found by its class and its id.
fn island(class: &str, id: String, name: &str, role: AccessibilityRole) -> Dom {
    Dom::create_div()
        .with_id(AzString::from(id))
        .with_class(AzString::from_const_str(rich_html::ISLAND_CLASS))
        .with_class(AzString::from_const_str(TABLE_HANDLE_CLASS))
        .with_class(AzString::from(class))
        .with_attribute(AttributeType::ContentEditable(false))
        .with_accessibility_info(AccessibilityInfo {
            accessibility_name: Some(AzString::tr(name)).into(),
            role,
            ..AccessibilityInfo::default()
        })
}

/// The handles that belong inside the cell at (`row`, `column`) of the table of block `block`, to go after its text. None
/// while the editor is read-only.
pub(super) fn cell_handles(ctx: &RenderCtx<'_>, block: usize, table: &RichTable, row: usize, column: usize) -> Vec<Dom> {
    let Some(data) = ctx.data else {
        return Vec::new();
    };
    let rows = table.rows.as_ref().len();
    let columns = table.columns();
    let host = ctx.host_id;
    let handle = |kind: HandleKind, index: usize| HandleRef {
        editor: data.clone(),
        block,
        kind,
        index,
    };
    let press = |dom: Dom, kind: HandleKind, index: usize| {
        dom.with_callback(
            EventFilter::Hover(HoverEventFilter::MouseDown),
            RefAny::new(handle(kind, index)),
            Callback::from_ptr(on_press),
        )
        .with_callback(
            EventFilter::Hover(HoverEventFilter::TouchStart),
            RefAny::new(handle(kind, index)),
            Callback::from_ptr(on_press),
        )
    };
    let mut out = Vec::new();
    // the grip of the row, at the left of its first cell
    if column == 0 {
        let grip = island(
            TABLE_ROW_HANDLE_CLASS,
            format!("{host}-{block}-rowh-{row}"),
            "azul-editor-row",
            AccessibilityRole::Grip,
        )
        .with_css(
            "position: absolute; left: -14px; top: 0px; bottom: 0px; width: 12px; display: flex; align-items: center; \
             justify-content: center; cursor: row-resize; user-select: none; z-index: 2; \
             :hover { background: rgba(127, 127, 127, 0.22); }",
        )
        .with_child(Dom::create_div().with_css(
            "width: 4px; height: 16px; border-radius: 2px; background: system:separator;",
        ));
        out.push(press(grip, HandleKind::RowBorder, row));
    }
    if column + 1 < columns {
        let strip = island(
            TABLE_COLUMN_BORDER_CLASS,
            format!("{host}-{block}-colb-{column}-{row}"),
            "azul-editor-column-resize",
            AccessibilityRole::Grip,
        )
        .with_css(&strip_css("right", "col-resize", "width: 10px;"));
        out.push(press(strip, HandleKind::ColumnBorder, column));
    }
    {
        let strip = island(
            TABLE_ROW_BORDER_CLASS,
            format!("{host}-{block}-rowb-{row}-{column}"),
            "azul-editor-row-resize",
            AccessibilityRole::Grip,
        )
        .with_css(&strip_css("bottom", "row-resize", "height: 10px;"));
        out.push(press(strip, HandleKind::RowBorder, row));
    }
    // the two round `+`: a column after the last, from the first row; a row after the last, from the last row
    if row == 0 && column + 1 == columns {
        out.push(add_button(
            block,
            HandleKind::AddColumn,
            columns - 1,
            "azul-editor-column-add",
            TABLE_ADD_COLUMN_CLASS,
            "right: -26px; top: 50%; margin-top: -11px;", // 4 px right of the last column, inside ROOM_RIGHT_PX
            format!("{host}-{block}-addcol"),
            data,
        ));
    }
    if column == 0 && row + 1 == rows {
        out.push(add_button(
            block,
            HandleKind::AddRow,
            rows - 1,
            "azul-editor-row-add",
            TABLE_ADD_ROW_CLASS,
            "left: 8px; bottom: -26px;", // 4 px under the last row, inside ROOM_BELOW_PX
            format!("{host}-{block}-addrow"),
            data,
        ));
    }
    out
}

/// A round `+` button of 22 px at `place`.
#[allow(clippy::too_many_arguments)]
fn add_button(
    block: usize,
    kind: HandleKind,
    index: usize,
    name: &str,
    class: &str,
    place: &str,
    id: String,
    data: &RefAny,
) -> Dom {
    island(class, id, name, AccessibilityRole::PushButton)
        .with_css(&format!(
            "position: absolute; {place} width: 22px; height: 22px; border-radius: 11px; display: flex; \
             align-items: center; justify-content: center; background: system:accent; color: system:accent-text; \
             cursor: pointer; user-select: none; z-index: 3;"
        ))
        .with_child(Dom::create_icon("add").with_css("font-size: 16px;"))
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(HandleRef {
                editor: data.clone(),
                block,
                kind,
                index,
            }),
            Callback::from_ptr(on_add),
        )
}

/// The host with the window-level callbacks a drag needs: its moves, its release and its cancel. They are the editor's
/// own data, and do nothing while no drag is on.
pub(super) fn with_drag_callbacks(host: Dom, data: &RefAny) -> Dom {
    host.with_callback(
        EventFilter::Window(WindowEventFilter::MouseMove),
        data.clone(),
        Callback::from_ptr(on_move),
    )
    .with_callback(
        EventFilter::Window(WindowEventFilter::TouchMove),
        data.clone(),
        Callback::from_ptr(on_move),
    )
    .with_callback(
        EventFilter::Window(WindowEventFilter::MouseUp),
        data.clone(),
        Callback::from_ptr(on_release),
    )
    .with_callback(
        EventFilter::Window(WindowEventFilter::TouchEnd),
        data.clone(),
        Callback::from_ptr(on_release),
    )
    .with_callback(
        EventFilter::Window(WindowEventFilter::TouchCancel),
        data.clone(),
        Callback::from_ptr(on_cancel),
    )
}

// ==== Reading the layout ====

/// The table element a handle (or a node of it) belongs to: the handle's cell, its row, its table.
fn table_of(info: &CallbackInfo, handle: DomNodeId) -> Option<DomNodeId> {
    let cell = info.get_parent(handle)?;
    let row = info.get_parent(cell)?;
    info.get_parent(row)
}

/// The rows of a table element, top to bottom.
fn rows_of(info: &CallbackInfo, table: DomNodeId) -> Vec<DomNodeId> {
    let mut rows = Vec::new();
    let mut next = info.get_first_child(table);
    while let Some(row) = next {
        rows.push(row);
        next = info.get_next_sibling(row);
    }
    rows
}

/// The cells of a row element, left to right.
fn cells_of(info: &CallbackInfo, row: DomNodeId) -> Vec<DomNodeId> {
    let mut cells = Vec::new();
    let mut next = info.get_first_child(row);
    while let Some(cell) = next {
        cells.push(cell);
        next = info.get_next_sibling(cell);
    }
    cells
}

/// A size in px as the model keeps it: a whole number.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole(px: f32) -> u32 {
    if px.is_finite() {
        px.round().clamp(0.0, 100_000.0) as u32
    } else {
        0
    }
}

/// The width of every column as it is shown: the cells of the first row. When the document has the width, it is that
/// one if the layout agrees to within a px, so a drag does not wear a width down by a rounding at a time.
fn shown_widths(info: &CallbackInfo, table: DomNodeId, own: Option<&[u32]>) -> Option<Vec<u32>> {
    let first = *rows_of(info, table).first()?;
    let mut widths = Vec::new();
    for (column, cell) in cells_of(info, first).into_iter().enumerate() {
        let shown = whole(on_screen_rect(info, cell)?.size.width);
        let width = match own.and_then(|own| own.get(column)) {
            Some(own) if own.abs_diff(shown) <= 1 => *own,
            _ => shown,
        };
        widths.push(width);
    }
    Some(widths)
}

/// The height of row `row` as it is shown: its first cell.
fn shown_height(info: &CallbackInfo, table: DomNodeId, row: usize) -> Option<u32> {
    let row = *rows_of(info, table).get(row)?;
    let cell = *cells_of(info, row).first()?;
    Some(whole(on_screen_rect(info, cell)?.size.height))
}

/// The width of every cell of column `column`, written like any restyle: the table lays out at once.
fn show_width(info: &mut CallbackInfo, table: DomNodeId, column: usize, px: u32) {
    for row in rows_of(info, table) {
        if let Some(cell) = cells_of(info, row).get(column).copied() {
            info.set_css_property(cell, CssProperty::const_width(LayoutWidth::px(px as f32)));
        }
    }
}

/// The height of every cell of row `row`.
fn show_height(info: &mut CallbackInfo, table: DomNodeId, row: usize, px: u32) {
    if let Some(row) = rows_of(info, table).get(row).copied() {
        for cell in cells_of(info, row) {
            info.set_css_property(cell, CssProperty::const_height(LayoutHeight::px(px as f32)));
        }
    }
}

// ==== The callbacks ====

/// A press on a border or a grip: the drag begins, from the sizes the table shows now.
extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut editor_data, block, kind, index)) = data
        .downcast_ref::<HandleRef>()
        .map(|r| (r.editor.clone(), r.block, r.kind, r.index))
    else {
        return Update::DoNothing;
    };
    let Some(start) = window_point(&info) else {
        return Update::DoNothing;
    };
    let Some(handle) = ancestor_with_class(&info, info.get_hit_node(), TABLE_HANDLE_CLASS) else {
        return Update::DoNothing;
    };
    let Some(table) = table_of(&info, handle) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = editor_data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let Some(model) = guard.state.doc.block(block).and_then(|b| b.table()) else {
        return Update::DoNothing;
    };
    let (widths, height) = match kind {
        HandleKind::ColumnBorder => (shown_widths(&info, table, model.column_widths_px()), Some(0)),
        _ => (Some(Vec::new()), shown_height(&info, table, index)),
    };
    let (Some(widths), Some(height)) = (widths, height) else {
        return Update::DoNothing;
    };
    guard.table_drag = Some(TableDrag {
        block,
        kind,
        index,
        table,
        start,
        widths,
        height,
        moved: false,
        last: start,
    });
    // the press is the handle's: it starts no text selection under it
    info.prevent_default();
    Update::DoNothing
}

/// The pointer moves while a drag is on: the two columns beside the border, or the row, take the size it asks for.
extern "C" fn on_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let Some(drag) = guard.table_drag.as_mut() else {
        return Update::DoNothing;
    };
    let Some((x, y)) = window_point(&info) else {
        return Update::DoNothing;
    };
    let (dx, dy) = (x - drag.start.0, y - drag.start.1);
    let along = if drag.kind == HandleKind::ColumnBorder { dx } else { dy };
    if !drag.moved && along.abs() <= DRAG_SLOP {
        return Update::DoNothing;
    }
    drag.moved = true;
    drag.last = (x, y);
    match drag.kind {
        HandleKind::ColumnBorder => {
            let widths = resized_columns(&drag.widths, drag.index, whole_px(dx)).unwrap_or_else(|| drag.widths.clone());
            for column in [drag.index, drag.index + 1] {
                if let Some(width) = widths.get(column) {
                    show_width(&mut info, drag.table, column, *width);
                }
            }
        }
        HandleKind::RowBorder => {
            let height = resized_row(drag.height, whole_px(dy)).unwrap_or(drag.height);
            show_height(&mut info, drag.table, drag.index, height);
        }
        HandleKind::AddRow | HandleKind::AddColumn => {}
    }
    Update::DoNothing
}

/// The pointer is up: the document takes the sizes the drag ended on (one undo step) and the editor builds the table again.
extern "C" fn on_release(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    let Some(drag) = editor.table_drag.take() else {
        return Update::DoNothing;
    };
    if !drag.moved {
        return Update::DoNothing;
    }
    // the sizes shown while moving are dropped by the new build, whatever came of the drag
    let (x, y) = drag.last;
    // Typing not folded in yet goes in first.
    let _ = editor.state.sync_text(&mut info, false);
    let before = editor.state.doc.clone();
    let changed = match drag.kind {
        HandleKind::ColumnBorder => editor.state.doc.resize_table_column(
            drag.block,
            drag.index,
            whole_px(x - drag.start.0),
            &drag.widths,
        ),
        HandleKind::RowBorder => editor.state.doc.resize_table_row(
            drag.block,
            drag.index,
            whole_px(y - drag.start.1),
            drag.height,
        ),
        HandleKind::AddRow | HandleKind::AddColumn => false,
    };
    if !changed {
        return Update::RefreshDom;
    }
    editor.state.history.record(&before, RichEditGroup::None);
    editor.state.revision += 1;
    let mut update = Update::RefreshDom;
    update.max_self(editor.notify(info));
    update
}

/// The system took the touch: the drag ends where it is, the table as it was.
extern "C" fn on_cancel(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    match guard.table_drag.take() {
        Some(drag) if drag.moved => Update::RefreshDom,
        _ => Update::DoNothing,
    }
}

/// A click on a `+`: a row or a column goes in after the last one (one undo step).
extern "C" fn on_add(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut editor_data, block, kind, index)) = data
        .downcast_ref::<HandleRef>()
        .map(|r| (r.editor.clone(), r.block, r.kind, r.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut guard) = editor_data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    // Typing not folded in yet goes in first.
    let _ = editor.state.sync_text(&mut info, false);
    let before = editor.state.doc.clone();
    let changed = match kind {
        HandleKind::AddRow => editor.state.doc.insert_table_row(block, index),
        HandleKind::AddColumn => editor.state.doc.insert_table_column(block, index),
        HandleKind::ColumnBorder | HandleKind::RowBorder => false,
    };
    if !changed {
        return Update::DoNothing;
    }
    editor.state.history.record(&before, RichEditGroup::None);
    editor.state.revision += 1;
    let mut update = Update::RefreshDom;
    update.max_self(editor.notify(info));
    update
}

#[cfg(test)]
#[path = "rich_text_table_handles_test.rs"]
mod rich_text_table_handles_test;
