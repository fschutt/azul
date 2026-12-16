#include "azul17.hpp"
#include <algorithm>
#include <array>
#include <cstdio>
#include <optional>
#include <string>
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

static constexpr int TOTAL_ROWS = 1000000;
static constexpr int ROW_HEIGHT = 22;
static constexpr int VISIBLE_ROWS = 60;

static constexpr std::array COL_LABELS = {
    "A"sv, "B"sv, "C"sv, "D"sv, "E"sv, "F"sv,
    "G"sv, "H"sv, "I"sv, "J"sv, "K"sv, "L"sv,
};
static constexpr std::array COL_TITLES = {
    "Order"sv, "Product"sv, "Region"sv, "Qty"sv,
    "Unit"sv, "Net"sv, "Tax"sv, "Total"sv,
    "Q1"sv, "Q2"sv, "Q3"sv, "Q4"sv,
};
static constexpr std::array PRODUCTS = {
    "Widget"sv, "Gasket"sv, "Flange"sv, "Bearing"sv,
    "Bracket"sv, "Spindle"sv, "Coupler"sv, "Sleeve"sv,
};
static constexpr std::array REGIONS = {
    "North"sv, "South"sv, "East"sv, "West"sv, "Central"sv,
};

static constexpr int COL_WIDTH = 92;
static constexpr int ROW_HEAD_WIDTH = 52;
static constexpr int PAGE = 25;

struct SheetState {
    int total_rows = TOTAL_ROWS;
    int first_row = 0;
};

template <class... Args>
static std::string format(const char* pattern, Args... args) {
    int size = std::snprintf(nullptr, 0, pattern, args...);
    std::string text(size, '\0');
    std::snprintf(text.data(), size + 1, pattern, args...);
    return text;
}

static ffi::EventFilter scroll() {
    return EventFilter::hover(HoverEventFilter::Scroll);
}

static ffi::EventFilter click() {
    return EventFilter::hover(HoverEventFilter::MouseUp);
}

static constexpr uint32_t hash2(uint32_t row, uint32_t col) {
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
            return std::string(PRODUCTS[h % PRODUCTS.size()]);
        case 2:
            return std::string(REGIONS[h % REGIONS.size()]);
        case 3:
            return std::to_string(h % 90 + 10);
        default:
            return format("%u.%02u", h % 900 + 10, h % 100);
    }
}

static Dom cell(std::string_view text, const std::string& css) {
    return Dom::create_div()
        .with_css(css)
        .with_child(Dom::create_p_with_text(text));
}

static Dom corner_cell() {
    std::string css = format(
        "width:%dpx;min-width:%dpx;height:24px;"
        "line-height:24px;border-right:1px solid #9aa2ae;"
        "background:#d3d8e0;",
        ROW_HEAD_WIDTH,
        ROW_HEAD_WIDTH);
    return cell(""sv, css);
}

static Dom title_cell(size_t col) {
    std::string text(COL_LABELS[col]);
    text += "   ";
    text += COL_TITLES[col];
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
        .with_css("display:flex;flex-direction:row;"
                  "background:#dfe3ea;"
                  "border-bottom:1px solid #9aa2ae;"sv);
    header.add_child(corner_cell());
    for (size_t col = 0; col < COL_LABELS.size(); ++col)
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
    return cell(std::to_string(row + 1), css);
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
    Dom line = Dom::create_div().with_css(format(
        "display:flex;flex-direction:row;"
        "height:%dpx;background:%s;",
        ROW_HEIGHT,
        band));
    line.add_child(row_head_cell(row));
    for (size_t col = 0; col < COL_LABELS.size(); ++col)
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
    auto* sheet = data_wrapper.downcast_mut<SheetState>();
    if (!sheet) return Update::DoNothing;
    int last = sheet->total_rows - VISIBLE_ROWS;
    int target = sheet->first_row + rows;
    int first = std::clamp(target, 0, last);
    if (first == sheet->first_row) return Update::DoNothing;
    sheet->first_row = first;
    return Update::RefreshDom;
}

ffi::Update on_scroll(
    ffi::RefAny data,
    ffi::CallbackInfo info) {
    CallbackInfo info_wrapper(info);
    std::optional<LogicalPosition> wheel =
        info_wrapper.get_scroll_delta(
            DomId::createDefault(),
            NodeId::create(0));
    if (!wheel) return Update::DoNothing;
    return scroll_by(data, wheel->get_y() > 0 ? -PAGE : PAGE);
}

ffi::Update on_page_down(ffi::RefAny data, ffi::CallbackInfo) {
    return scroll_by(data, PAGE);
}

ffi::Update on_page_up(ffi::RefAny data, ffi::CallbackInfo) {
    return scroll_by(data, -PAGE);
}

static Dom pager_button(
    std::string_view text,
    RefAny data,
    CallbackType callback) {
    return Dom::create_div()
        .with_css("padding:2px 10px;margin-right:6px;"
                  "background:#ffffff;color:#33404f;"
                  "border:1px solid #b6bcc6;font-size:11px;"
                  "cursor:pointer;"sv)
        .with_child(Dom::create_p_with_text(text))
        .with_callback(click(), std::move(data), callback);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    auto* sheet = data_wrapper.downcast_ref<SheetState>();
    if (!sheet) return Dom::create_body();

    std::string heading = format(
        "Sheet1  -  %d rows x %zu columns",
        sheet->total_rows,
        COL_LABELS.size());
    Dom title = Dom::create_div()
        .with_css("padding:8px 12px;background:#217346;"
                  "color:white;font-size:13px;"
                  "font-weight:bold;"sv)
        .with_child(Dom::create_p_with_text(heading));

    Dom viewport = Dom::create_div()
        .with_css("flex-grow:1;overflow-y:auto;"
                  "overflow-x:hidden;background:#ffffff;"sv)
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
        .with_css("display:flex;flex-direction:row;"
                  "align-items:center;padding:4px 12px;"
                  "background:#f1f3f6;"
                  "border-top:1px solid #c9ced6;"
                  "color:#55606e;font-size:11px;"sv)
        .with_child(pager_button(
            "Prev"sv,
            data_wrapper.clone(),
            on_page_up))
        .with_child(pager_button(
            "Next"sv,
            data_wrapper.clone(),
            on_page_down))
        .with_child(Dom::create_p_with_text(range));

    return Dom::create_body()
        .with_css("display:flex;flex-direction:column;"
                  "height:100%;margin:0;padding:0;"
                  "font-family:sans-serif;"
                  "background:#ffffff;"sv)
        .with_child(std::move(title))
        .with_child(column_header())
        .with_child(std::move(viewport))
        .with_child(std::move(status));
}

int main() {
    RefAny data = RefAny::create(SheetState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
