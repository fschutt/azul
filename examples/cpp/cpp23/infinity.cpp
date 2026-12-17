#include "azul23.hpp"
#include <algorithm>
#include <array>
#include <format>
#include <ranges>
#include <string>
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

static constexpr int TOTAL_ROWS = 1000000;
static constexpr int ROW_HEIGHT = 22;
static constexpr int VISIBLE_ROWS = 48;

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

static constexpr int COLUMNS = COL_LABELS.size();
static constexpr int COL_WIDTH = 92;
static constexpr int ROW_HEAD_WIDTH = 52;
static constexpr float SHEET_WIDTH =
    ROW_HEAD_WIDTH + COLUMNS * COL_WIDTH;

struct SheetState {
    int total_rows = TOTAL_ROWS;
};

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
            return std::format("SO-{:06}", 100000 + row);
        case 1:
            return std::string(PRODUCTS[h % PRODUCTS.size()]);
        case 2:
            return std::string(REGIONS[h % REGIONS.size()]);
        case 3:
            return std::format("{}", h % 90 + 10);
        default:
            return std::format(
                "{}.{:02}",
                h % 900 + 10,
                h % 100);
    }
}

static Dom cell(std::string_view text, const std::string& css) {
    return Dom::create_div()
        .with_css(css)
        .with_child(Dom::create_p_with_text(text));
}

static Dom corner_cell() {
    std::string css = std::format(
        "box-sizing:border-box;"
        "width:{0}px;min-width:{0}px;height:24px;"
        "line-height:24px;border-right:1px solid #9aa2ae;"
        "background:#d3d8e0;",
        ROW_HEAD_WIDTH);
    return cell(""sv, css);
}

static Dom title_cell(
    std::string_view label,
    std::string_view title) {
    std::string text = std::format("{}   {}", label, title);
    std::string css = std::format(
        "box-sizing:border-box;"
        "width:{0}px;min-width:{0}px;height:24px;"
        "line-height:24px;padding-left:6px;"
        "font-size:11px;font-weight:bold;color:#33404f;"
        "overflow:hidden;border-right:1px solid #9aa2ae;",
        COL_WIDTH);
    return cell(text, css);
}

static Dom column_header() {
    Dom header = Dom::create_div()
        .with_css("display:flex;flex-direction:row;"
                  "background:#dfe3ea;"
                  "border-bottom:1px solid #9aa2ae;"sv);
    header.add_child(corner_cell());
    auto columns = std::views::zip(COL_LABELS, COL_TITLES);
    for (auto [label, title] : columns)
        header.add_child(title_cell(label, title));
    return header;
}

static Dom row_head_cell(int row) {
    std::string css = std::format(
        "box-sizing:border-box;"
        "width:{0}px;min-width:{0}px;height:{1}px;"
        "line-height:{1}px;text-align:center;font-size:11px;"
        "color:#444444;background:#eceff4;"
        "border-right:1px solid #b6bcc6;"
        "border-bottom:1px solid #d7dbe2;",
        ROW_HEAD_WIDTH,
        ROW_HEIGHT);
    return cell(std::format("{}", row + 1), css);
}

static Dom data_cell(int row, int col) {
    const char* align = col >= 3 ? "right" : "left";
    std::string css = std::format(
        "box-sizing:border-box;"
        "width:{0}px;min-width:{0}px;height:{1}px;"
        "line-height:{1}px;padding-left:6px;"
        "padding-right:6px;font-size:12px;color:#1f2933;"
        "text-align:{2};overflow:hidden;"
        "border-right:1px solid #d7dbe2;"
        "border-bottom:1px solid #d7dbe2;",
        COL_WIDTH,
        ROW_HEIGHT,
        align);
    return cell(cell_text(row, col), css);
}

static Dom sheet_row(int row) {
    const char* band = row % 2 == 0 ? "#ffffff" : "#f6f8fb";
    Dom line = Dom::create_div().with_css(std::format(
        "display:flex;flex-direction:row;"
        "height:{}px;background:{};",
        ROW_HEIGHT,
        band));
    line.add_child(row_head_cell(row));
    for (int col : std::views::iota(0, COLUMNS))
        line.add_child(data_cell(row, col));
    return line;
}

static Dom sheet_rows(int first, int count) {
    Dom grid = Dom::create_div();
    for (int row : std::views::iota(first, first + count))
        grid.add_child(sheet_row(row));
    return grid;
}

static LogicalRect sheet_rect(float top, float height) {
    return LogicalRect::create(
        LogicalPosition::create(0.0f, top),
        LogicalSize::create(SHEET_WIDTH, height));
}

ffi::VirtualViewReturn render_rows(
    ffi::RefAny data,
    ffi::VirtualViewCallbackInfo info) {
    RefAny data_wrapper(data);
    auto* sheet = data_wrapper.downcast_ref<SheetState>();
    if (!sheet) return VirtualViewReturn::createDefault();

    int total = sheet->total_rows;
    float scroll_y = std::max(
        0.0f,
        VirtualViewCallbackInfo(info)
            .get_scroll_offset()
            .get_y());
    int first = std::min(
        static_cast<int>(scroll_y / ROW_HEIGHT),
        total - 1);
    int count = std::min(VISIBLE_ROWS, total - first);

    return VirtualViewReturn::with_dom(
        sheet_rows(first, count),
        sheet_rect(first * ROW_HEIGHT, count * ROW_HEIGHT),
        sheet_rect(0.0f, total * ROW_HEIGHT));
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);

    std::string heading = std::format(
        "Sheet1  -  {} rows x {} columns",
        TOTAL_ROWS,
        COLUMNS);
    Dom title = cell(
        heading,
        "padding:8px 12px;background:#217346;"
        "color:white;font-size:13px;font-weight:bold;");

    Dom viewport = Dom::create_virtual_view(
        std::move(data_wrapper),
        render_rows)
        .with_css("display:flex;flex-grow:1;overflow-y:auto;"
                  "overflow-x:hidden;background:#ffffff;"sv);

    Dom status = cell(
        "Ready   -   only the visible band of cells "
        "exists in the DOM",
        "padding:4px 12px;background:#f1f3f6;"
        "border-top:1px solid #c9ced6;"
        "color:#55606e;font-size:11px;");

    Dom body = Dom::create_body();
    body = body.with_css("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"
                         "background:#ffffff;"sv);
    body = body.with_child(std::move(title));
    body = body.with_child(column_header());
    body = body.with_child(std::move(viewport));
    body = body.with_child(std::move(status));
    return body;
}

static WindowCreateOptions window_options() {
    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    auto& state = window.inner().window_state;
    state.title =
        az_string_from_literal("Infinity - 1M row spreadsheet");
    state.size.dimensions.width = SHEET_WIDTH + 18.0f;
    state.size.dimensions.height = 620.0f;
    return window;
}

int main() {
    RefAny data = RefAny::create(SheetState());
    App app = App::create(std::move(data), AppConfig::create());
    app.run(window_options());
    return 0;
}
