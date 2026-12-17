import azul;
import std.algorithm : max, min;
import std.conv : to;
import std.format : format;
import std.range : zip;

enum totalRows = 1_000_000;
enum rowHeight = 22;
enum visibleRows = 48;
enum colWidth = 92;
enum headWidth = 52;
enum sheetWidth = headWidth + colLabels.length * colWidth;

immutable colLabels = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"
];
immutable colTitles = [
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax", "Total", "Q1", "Q2", "Q3", "Q4"
];
immutable products = [
    "Widget", "Gasket", "Flange", "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve"
];
immutable regions = [
    "North", "South", "East", "West", "Central"
];

enum cornerCss = format(
    "box-sizing:border-box;" ~
    "width:%1$dpx;min-width:%1$dpx;height:24px;" ~
    "line-height:24px;border-right:1px solid #9aa2ae;" ~
    "background:#d3d8e0;",
    headWidth);

enum titleCss = format(
    "box-sizing:border-box;" ~
    "width:%1$dpx;min-width:%1$dpx;height:24px;" ~
    "line-height:24px;padding-left:6px;font-size:11px;" ~
    "font-weight:bold;color:#33404f;overflow:hidden;" ~
    "border-right:1px solid #9aa2ae;",
    colWidth);

enum numberCss = format(
    "box-sizing:border-box;" ~
    "width:%1$dpx;min-width:%1$dpx;height:%2$dpx;" ~
    "line-height:%2$dpx;text-align:center;" ~
    "font-size:11px;color:#444444;background:#eceff4;" ~
    "border-right:1px solid #b6bcc6;" ~
    "border-bottom:1px solid #d7dbe2;",
    headWidth, rowHeight);

string rowCss(string band)
{
    return format(
        "display:flex;flex-direction:row;height:%dpx;" ~
        "background:%s;",
        rowHeight, band);
}

string cellCss(string alignment)
{
    return format(
        "box-sizing:border-box;" ~
        "width:%1$dpx;min-width:%1$dpx;height:%2$dpx;" ~
        "line-height:%2$dpx;padding-left:6px;" ~
        "padding-right:6px;font-size:12px;color:#1f2933;" ~
        "text-align:%3$s;overflow:hidden;" ~
        "border-right:1px solid #d7dbe2;" ~
        "border-bottom:1px solid #d7dbe2;",
        colWidth, rowHeight, alignment);
}

final class SheetState
{
    int total = totalRows;
}

uint hash2(uint row, uint col)
{
    auto mixed = ulong(row) * 2654435761 ^ ulong(col) * 40503;
    auto h = cast(uint) mixed;
    h ^= h >> 13;
    h *= 1274126177;
    return h ^ (h >> 16);
}

string cellText(uint row, size_t col)
{
    immutable h = hash2(row, cast(uint) col);
    switch (col)
    {
        case 0:
            return format("SO-%06d", 100_000 + row);
        case 1:
            return products[h % products.length];
        case 2:
            return regions[h % regions.length];
        case 3:
            return (h % 90 + 10).to!string;
        default:
            return format("%d.%02d", h % 900 + 10, h % 100);
    }
}

Dom cell(string text, string css)
{
    return Dom.div()
        .withCss(css)
        .withChild(Dom.pWithText(text));
}

Dom columnHeader()
{
    auto header = Dom.div()
        .withCss(
            "display:flex;flex-direction:row;" ~
            "background:#dfe3ea;" ~
            "border-bottom:1px solid #9aa2ae;")
        .withChild(cell("", cornerCss));
    foreach (label, title; zip(colLabels, colTitles))
        header.addChild(cell(label ~ "   " ~ title, titleCss));
    return header;
}

Dom sheetRow(int row)
{
    auto band = row % 2 == 0 ? "#ffffff" : "#f6f8fb";
    auto line = Dom.div()
        .withCss(rowCss(band))
        .withChild(cell((row + 1).to!string, numberCss));
    foreach (col; 0 .. colLabels.length)
    {
        auto alignment = col >= 3 ? "right" : "left";
        auto text = cellText(row, col);
        line.addChild(cell(text, cellCss(alignment)));
    }
    return line;
}

Dom sheetRows(int firstRow, int count)
{
    auto grid = Dom.div();
    foreach (row; firstRow .. firstRow + count)
        grid.addChild(sheetRow(row));
    return grid;
}

VirtualViewReturn renderRows(
    SheetState data, VirtualViewCallbackInfo info)
{
    auto total = data.total;
    auto scrollY = max(info.scrollOffset.y, 0.0f);
    auto topRow = cast(int)(scrollY / rowHeight);
    auto firstRow = min(topRow, total - 1);
    auto count = min(visibleRows, total - firstRow);

    auto materialized = LogicalRect(
        LogicalPosition(0, firstRow * rowHeight),
        LogicalSize(sheetWidth, count * rowHeight));
    auto virtualRect = LogicalRect(
        LogicalPosition(0, 0),
        LogicalSize(sheetWidth, total * rowHeight));
    return VirtualViewReturn.withDom(
        sheetRows(firstRow, count),
        materialized,
        virtualRect);
}

Dom layout(SheetState data, LayoutCallbackInfo info)
{
    auto title = cell(
        format(
            "Sheet1  -  %d rows x %d columns",
            totalRows, colLabels.length),
        "padding:8px 12px;background:#217346;color:white;" ~
        "font-size:13px;font-weight:bold;");

    auto viewport = Dom.virtualView(data, &renderRows)
        .withCss(
            "display:flex;flex-grow:1;overflow-y:auto;" ~
            "overflow-x:hidden;background:#ffffff;");

    auto status = cell(
        "Ready   -   only the visible band of cells " ~
        "exists in the DOM",
        "padding:4px 12px;background:#f1f3f6;" ~
        "border-top:1px solid #c9ced6;color:#55606e;" ~
        "font-size:11px;");

    return Dom.body()
        .withCss(
            "display:flex;flex-direction:column;height:100%;" ~
            "margin:0;padding:0;font-family:sans-serif;" ~
            "background:#ffffff;")
        .withChild(title)
        .withChild(columnHeader())
        .withChild(viewport)
        .withChild(status);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    window.windowState.title = "Infinity - 1M row spreadsheet";
    window.windowState.size.dimensions =
        LogicalSize(sheetWidth + 18, 620);
    auto app = App(new SheetState, AppConfig());
    app.run(window);
}
