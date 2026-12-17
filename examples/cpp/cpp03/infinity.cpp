#include "azul03.hpp"
#include <algorithm>
#include <cstdarg>
#include <cstdio>
#include <string>

using namespace azul;

static const int TOTAL_ROWS = 1000000;
static const int ROW_HEIGHT = 22;
static const int VISIBLE_ROWS = 48;

static const char* const COL_LABELS[] = {
    "A", "B", "C", "D", "E", "F",
    "G", "H", "I", "J", "K", "L"
};
static const char* const COL_TITLES[] = {
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax", "Total", "Q1", "Q2", "Q3", "Q4"
};
static const char* const PRODUCTS[] = {
    "Widget", "Gasket", "Flange", "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve"
};
static const char* const REGIONS[] = {
    "North", "South", "East", "West", "Central"
};

static const int COL_WIDTH = 92;
static const int ROW_HEAD_WIDTH = 52;

template <class T, size_t N>
static size_t count(const T (&)[N]) {
    return N;
}

static float sheet_width() {
    return ROW_HEAD_WIDTH + count(COL_LABELS) * COL_WIDTH;
}

struct SheetState {
    int total_rows;

    SheetState() : total_rows(TOTAL_ROWS) {}
};

AZ_REFLECT(SheetState)

static std::string format(const char* pattern, ...) {
    char text[512];
    va_list args;
    va_start(args, pattern);
    std::vsnprintf(text, sizeof(text), pattern, args);
    va_end(args);
    return text;
}

static uint32_t hash2(uint32_t row, uint32_t col) {
    uint32_t h = row * 2654435761u ^ col * 40503u;
    h ^= h >> 13;
    h *= 1274126177u;
    return h ^ (h >> 16);
}

static std::string cell_text(uint32_t row, uint32_t col) {
    uint32_t h = hash2(row, col);
    switch (col) {
        case 0:
            return format("SO-%06u", 100000 + row);
        case 1:
            return PRODUCTS[h % count(PRODUCTS)];
        case 2:
            return REGIONS[h % count(REGIONS)];
        case 3:
            return format("%u", h % 90 + 10);
        default:
            return format("%u.%02u", h % 900 + 10, h % 100);
    }
}

static Dom cell(
    const std::string& text,
    const std::string& css) {
    return Dom::create_div()
        .with_css(String(css.c_str()))
        .with_child(Dom::create_p_with_text(
            String(text.c_str())));
}

static Dom corner_cell() {
    std::string css = format(
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:24px;"
        "line-height:24px;border-right:1px solid #9aa2ae;"
        "background:#d3d8e0;",
        ROW_HEAD_WIDTH,
        ROW_HEAD_WIDTH);
    return cell("", css);
}

static Dom title_cell(size_t col) {
    std::string text = format(
        "%s   %s",
        COL_LABELS[col],
        COL_TITLES[col]);
    std::string css = format(
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:24px;"
        "line-height:24px;padding-left:6px;"
        "font-size:11px;font-weight:bold;color:#33404f;"
        "overflow:hidden;border-right:1px solid #9aa2ae;",
        COL_WIDTH,
        COL_WIDTH);
    return cell(text, css);
}

static Dom column_header() {
    Dom header = Dom::create_div()
        .with_css(String("display:flex;flex-direction:row;"
                         "background:#dfe3ea;"
                         "border-bottom:1px solid #9aa2ae;"));
    header.add_child(corner_cell());
    for (size_t col = 0; col < count(COL_LABELS); ++col)
        header.add_child(title_cell(col));
    return header;
}

static Dom row_head_cell(int row) {
    std::string css = format(
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:%dpx;"
        "line-height:%dpx;text-align:center;font-size:11px;"
        "color:#444444;background:#eceff4;"
        "border-right:1px solid #b6bcc6;"
        "border-bottom:1px solid #d7dbe2;",
        ROW_HEAD_WIDTH,
        ROW_HEAD_WIDTH,
        ROW_HEIGHT,
        ROW_HEIGHT);
    return cell(format("%d", row + 1), css);
}

static Dom data_cell(int row, int col) {
    const char* align = col >= 3 ? "right" : "left";
    std::string css = format(
        "box-sizing:border-box;"
        "width:%dpx;min-width:%dpx;height:%dpx;"
        "line-height:%dpx;padding-left:6px;"
        "padding-right:6px;font-size:12px;color:#1f2933;"
        "text-align:%s;overflow:hidden;"
        "border-right:1px solid #d7dbe2;"
        "border-bottom:1px solid #d7dbe2;",
        COL_WIDTH,
        COL_WIDTH,
        ROW_HEIGHT,
        ROW_HEIGHT,
        align);
    return cell(cell_text(row, col), css);
}

static Dom sheet_row(int row) {
    const char* band = row % 2 == 0 ? "#ffffff" : "#f6f8fb";
    std::string css = format(
        "display:flex;flex-direction:row;"
        "height:%dpx;background:%s;",
        ROW_HEIGHT,
        band);
    Dom line = Dom::create_div().with_css(String(css.c_str()));
    line.add_child(row_head_cell(row));
    for (size_t col = 0; col < count(COL_LABELS); ++col)
        line.add_child(data_cell(row, col));
    return line;
}

static LogicalRect rows_rect(float first_row, float rows) {
    return LogicalRect::create(
        LogicalPosition::create(0.0f, first_row * ROW_HEIGHT),
        LogicalSize::create(sheet_width(), rows * ROW_HEIGHT));
}

static Dom sheet_rows(int first_row, int visible) {
    Dom rows = Dom::create_div();
    for (int row = first_row; row < first_row + visible; ++row)
        rows.add_child(sheet_row(row));
    return rows;
}

static float scroll_top(ffi::VirtualViewCallbackInfo info) {
    VirtualViewCallbackInfo info_wrapper(info);
    LogicalPosition offset = info_wrapper.get_scroll_offset();
    return std::max(0.0f, offset.get_y());
}

ffi::VirtualViewReturn render_rows(
    ffi::RefAny data,
    ffi::VirtualViewCallbackInfo info) {
    RefAny data_wrapper(data);
    const SheetState* sheet =
        SheetState_downcast_ref(data_wrapper);
    if (!sheet)
        return VirtualViewReturn::createDefault().release();

    int total = sheet->total_rows;
    int first_row = std::min(
        static_cast<int>(scroll_top(info) / ROW_HEIGHT),
        total - 1);
    int visible = std::min(VISIBLE_ROWS, total - first_row);

    return VirtualViewReturn::with_dom(
        sheet_rows(first_row, visible),
        rows_rect(first_row, visible),
        rows_rect(0, total)).release();
}

static Dom sheet_view(RefAny data) {
    Dom view = Dom::create_virtual_view(data, render_rows);
    return view.with_css(String("display:flex;flex-grow:1;"
                                "overflow-y:auto;"
                                "overflow-x:hidden;"
                                "background:#ffffff;"));
}

static Dom title_bar() {
    std::string heading = format(
        "Sheet1  -  %d rows x %d columns",
        TOTAL_ROWS,
        static_cast<int>(count(COL_LABELS)));
    return cell(
        heading,
        "padding:8px 12px;background:#217346;color:white;"
        "font-size:13px;font-weight:bold;");
}

static Dom status_bar() {
    return cell(
        "Ready   -   only the visible band of cells "
        "exists in the DOM",
        "padding:4px 12px;background:#f1f3f6;"
        "border-top:1px solid #c9ced6;color:#55606e;"
        "font-size:11px;");
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);

    return Dom::create_body()
        .with_css(String("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"
                         "background:#ffffff;"))
        .with_child(title_bar())
        .with_child(column_header())
        .with_child(sheet_view(data_wrapper.clone()))
        .with_child(status_bar())
        .release();
}

static void size_window(
    WindowCreateOptions& window,
    const char* title,
    float width,
    float height) {
    FullWindowState state = window.get_window_state();
    state.set_title(String(title));
    WindowSize size = state.get_size();
    LogicalSize dimensions = size.get_dimensions();
    dimensions.set_width(width);
    dimensions.set_height(height);
    size.set_dimensions(dimensions);
    state.set_size(size);
    window.set_window_state(state);
}

int main() {
    RefAny data = SheetState_upcast(SheetState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    size_window(
        window,
        "Infinity - 1M row spreadsheet",
        sheet_width() + 18.0f,
        620.0f);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
