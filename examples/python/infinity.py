from azul import *

TOTAL_ROWS = 1000000
ROW_HEIGHT = 22.0
VISIBLE_ROWS = 48

COL_LABELS = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"
]
COL_TITLES = [
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax", "Total", "Q1", "Q2", "Q3", "Q4",
]
PRODUCTS = [
    "Widget", "Gasket", "Flange", "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve",
]
REGIONS = ["North", "South", "East", "West", "Central"]

COL_WIDTH = 92
ROW_HEAD_WIDTH = 52

SHEET_WIDTH = ROW_HEAD_WIDTH + len(COL_LABELS) * COL_WIDTH

class SheetState:
    def __init__(self):
        self.total_rows = TOTAL_ROWS

def hash2(row, col):
    h = (row * 2654435761 ^ col * 40503) & 0xFFFFFFFF
    h ^= h >> 13
    h = (h * 1274126177) & 0xFFFFFFFF
    return h ^ (h >> 16)

def cell_text(row, col):
    h = hash2(row, col)
    if col == 0:
        return "SO-%06d" % (100000 + row)
    if col == 1:
        return PRODUCTS[h % len(PRODUCTS)]
    if col == 2:
        return REGIONS[h % len(REGIONS)]
    if col == 3:
        return str(h % 90 + 10)
    return "%d.%02d" % (h % 900 + 10, h % 100)

def cell(text, css):
    return (
        Dom.create_div()
        .with_css(css)
        .with_child(Dom.create_p_with_text(text))
    )

def corner_cell():
    css = (
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:24px;"
        "line-height:24px;border-right:1px solid #9aa2ae;"
        "background:#d3d8e0;"
    ) % (ROW_HEAD_WIDTH, ROW_HEAD_WIDTH)
    return cell("", css)

def title_cell(label, title):
    css = (
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:24px;"
        "line-height:24px;padding-left:6px;font-size:11px;"
        "font-weight:bold;color:#33404f;overflow:hidden;"
        "border-right:1px solid #9aa2ae;"
    ) % (COL_WIDTH, COL_WIDTH)
    return cell("%s   %s" % (label, title), css)

def column_header():
    header = (
        Dom.create_div()
        .with_css(
            "display:flex;flex-direction:row;"
            "background:#dfe3ea;"
            "border-bottom:1px solid #9aa2ae;"
        )
        .with_child(corner_cell())
    )
    for label, title in zip(COL_LABELS, COL_TITLES):
        header = header.with_child(title_cell(label, title))
    return header

def number_cell(row_idx):
    css = (
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:%dpx;"
        "line-height:%dpx;text-align:center;font-size:11px;"
        "color:#444444;background:#eceff4;"
        "border-right:1px solid #b6bcc6;"
        "border-bottom:1px solid #d7dbe2;"
    ) % (ROW_HEAD_WIDTH, ROW_HEAD_WIDTH, ROW_HEIGHT, ROW_HEIGHT)
    return cell(str(row_idx + 1), css)

def data_cell(row_idx, col):
    align = "right" if col >= 3 else "left"
    css = (
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:%dpx;"
        "line-height:%dpx;padding-left:6px;padding-right:6px;"
        "font-size:12px;color:#1f2933;text-align:%s;"
        "overflow:hidden;border-right:1px solid #d7dbe2;"
        "border-bottom:1px solid #d7dbe2;"
    ) % (COL_WIDTH, COL_WIDTH, ROW_HEIGHT, ROW_HEIGHT, align)
    return cell(cell_text(row_idx, col), css)

def sheet_row(row_idx):
    band = "#ffffff" if row_idx % 2 == 0 else "#f6f8fb"
    css = (
        "display:flex;flex-direction:row;height:%dpx;"
        "background:%s;"
    ) % (ROW_HEIGHT, band)
    row = (
        Dom.create_div()
        .with_css(css)
        .with_child(number_cell(row_idx))
    )
    for col in range(len(COL_LABELS)):
        row = row.with_child(data_cell(row_idx, col))
    return row

def sheet_rows(first_row, count):
    grid = Dom.create_div()
    for row_idx in range(first_row, first_row + count):
        grid = grid.with_child(sheet_row(row_idx))
    return grid

def sheet_rect(top, height):
    return LogicalRect.create(
        LogicalPosition.create(0.0, top),
        LogicalSize.create(SHEET_WIDTH, height),
    )

def render_rows(data, info):
    total = data.total_rows
    scroll_y = max(0.0, info.scroll_offset.y)
    first_row = min(int(scroll_y / ROW_HEIGHT), total - 1)
    count = min(VISIBLE_ROWS, total - first_row)
    return VirtualViewReturn.with_dom(
        sheet_rows(first_row, count),
        sheet_rect(first_row * ROW_HEIGHT, count * ROW_HEIGHT),
        sheet_rect(0.0, total * ROW_HEIGHT),
    )

def layout(data, info):
    title = (
        Dom.create_div()
        .with_css(
            "padding:8px 12px;background:#217346;color:white;"
            "font-size:13px;font-weight:bold;"
        )
        .with_child(
            Dom.create_p_with_text(
                "Sheet1  -  %d rows x %d columns"
                % (data.total_rows, len(COL_LABELS))
            )
        )
    )

    viewport = Dom.create_virtual_view(
        data, render_rows
    ).with_css(
        "display:flex;flex-grow:1;overflow-y:auto;"
        "overflow-x:hidden;background:#ffffff;"
    )

    status = (
        Dom.create_div()
        .with_css(
            "padding:4px 12px;background:#f1f3f6;"
            "border-top:1px solid #c9ced6;"
            "color:#55606e;font-size:11px;"
        )
        .with_child(
            Dom.create_p_with_text(
                "Ready   -   only the visible band of cells "
                "exists in the DOM"
            )
        )
    )

    return (
        Dom.create_body()
        .with_css(
            "display:flex;flex-direction:column;height:100%;"
            "margin:0;padding:0;font-family:sans-serif;"
            "background:#ffffff;"
        )
        .with_child(title)
        .with_child(column_header())
        .with_child(viewport)
        .with_child(status)
    )

def window_options():
    window = WindowCreateOptions.create(layout)
    state = window.window_state
    state.title = "Infinity - 1M row spreadsheet"
    size = state.size
    dimensions = size.dimensions
    dimensions.width = SHEET_WIDTH + 18.0
    dimensions.height = 620.0
    size.dimensions = dimensions
    state.size = size
    window.window_state = state
    return window

state = SheetState()
app = App.create(state, AppConfig.create())
app.run(window_options())
