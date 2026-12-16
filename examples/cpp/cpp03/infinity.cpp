#include "azul03.hpp"
#include <algorithm>
#include <cstdarg>
#include <cstdio>
#include <string>

using namespace azul;

static const int TOTAL_ROWS = 1000000;
static const int ROW_HEIGHT = 22;
static const int VISIBLE_ROWS = 60;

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
static const int PAGE = 25;

template <class T, size_t N>
static size_t count(const T (&)[N]) {
    return N;
}

struct SheetState {
    int total_rows;
    int first_row;

    SheetState() : total_rows(TOTAL_ROWS), first_row(0) {}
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

static ffi::EventFilter scroll() {
    return EventFilter::hover(HoverEventFilter::Scroll);
}

static ffi::EventFilter click() {
    return EventFilter::hover(HoverEventFilter::MouseUp);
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

static Dom sheet_rows(const SheetState& sheet) {
    Dom grid = Dom::create_div();
    int first = sheet.first_row;
    int end = std::min(first + VISIBLE_ROWS, sheet.total_rows);
    for (int row = first; row < end; ++row)
        grid.add_child(sheet_row(row));
    return grid;
}

static ffi::Update scroll_by(ffi::RefAny data, int rows) {
    RefAny data_wrapper(data);
    SheetState* sheet = SheetState_downcast_mut(data_wrapper);
    if (!sheet) return Update::DoNothing;
    int last = sheet->total_rows - VISIBLE_ROWS;
    int target = sheet->first_row + rows;
    int first = std::max(0, std::min(last, target));
    if (first == sheet->first_row) return Update::DoNothing;
    sheet->first_row = first;
    return Update::RefreshDom;
}

ffi::Update on_scroll(
    ffi::RefAny data,
    ffi::CallbackInfo info) {
    CallbackInfo info_wrapper(info);
    OptionLogicalPosition wheel =
        info_wrapper.get_scroll_delta(
            DomId::createDefault(),
            NodeId::create(0));
    if (!wheel.isSome()) return Update::DoNothing;
    return scroll_by(data, wheel.unwrap().y > 0 ? -PAGE : PAGE);
}

ffi::Update on_page_down(ffi::RefAny data, ffi::CallbackInfo) {
    return scroll_by(data, PAGE);
}

ffi::Update on_page_up(ffi::RefAny data, ffi::CallbackInfo) {
    return scroll_by(data, -PAGE);
}

static Dom pager_button(
    const char* text,
    RefAny data,
    CallbackType callback) {
    return Dom::create_div()
        .with_css(String("padding:2px 10px;margin-right:6px;"
                         "background:#ffffff;color:#33404f;"
                         "border:1px solid #b6bcc6;"
                         "font-size:11px;cursor:pointer;"))
        .with_child(Dom::create_p_with_text(String(text)))
        .with_callback(click(), data, callback);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    const SheetState* sheet =
        SheetState_downcast_ref(data_wrapper);
    if (!sheet) return Dom::create_body().release();

    std::string heading = format(
        "Sheet1  -  %d rows x %d columns",
        sheet->total_rows,
        static_cast<int>(count(COL_LABELS)));
    Dom title = Dom::create_div()
        .with_css(String("padding:8px 12px;background:#217346;"
                         "color:white;font-size:13px;"
                         "font-weight:bold;"))
        .with_child(Dom::create_p_with_text(
            String(heading.c_str())));

    Dom viewport = Dom::create_div()
        .with_css(String("flex-grow:1;overflow-y:auto;"
                         "overflow-x:hidden;"
                         "background:#ffffff;"))
        .with_callback(
            scroll(),
            data_wrapper.clone(),
            on_scroll)
        .with_child(sheet_rows(*sheet));

    std::string range = format(
        "rows %d - %d of %d",
        sheet->first_row + 1,
        sheet->first_row + VISIBLE_ROWS,
        sheet->total_rows);
    Dom status = Dom::create_div()
        .with_css(String("display:flex;flex-direction:row;"
                         "align-items:center;"
                         "padding:4px 12px;"
                         "background:#f1f3f6;"
                         "border-top:1px solid #c9ced6;"
                         "color:#55606e;font-size:11px;"))
        .with_child(pager_button(
            "Prev",
            data_wrapper.clone(),
            on_page_up))
        .with_child(pager_button(
            "Next",
            data_wrapper.clone(),
            on_page_down))
        .with_child(Dom::create_p_with_text(
            String(range.c_str())));

    return Dom::create_body()
        .with_css(String("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"
                         "background:#ffffff;"))
        .with_child(title)
        .with_child(column_header())
        .with_child(viewport)
        .with_child(status)
        .release();
}

int main() {
    RefAny data = SheetState_upcast(SheetState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
