using System;
using System.Linq;
using Azul;

const int RowHeight = 22;
const int VisibleRows = 48;
const int ColWidth = 92;
const int RowHeadWidth = 52;
const int SheetWidth = RowHeadWidth + 12 * ColWidth;

const string HeaderStyle =
    "display:flex;flex-direction:row;" +
    "background:#dfe3ea;border-bottom:1px solid #9aa2ae;";
const string TitleStyle =
    "padding:8px 12px;background:#217346;" +
    "color:white;font-size:13px;font-weight:bold;";
const string ViewStyle =
    "display:flex;flex-grow:1;overflow-y:auto;" +
    "overflow-x:hidden;background:#ffffff;";
const string StatusStyle =
    "padding:4px 12px;background:#f1f3f6;" +
    "border-top:1px solid #c9ced6;color:#55606e;" +
    "font-size:11px;";
const string PageStyle =
    "display:flex;flex-direction:column;" +
    "height:100%;margin:0;padding:0;" +
    "font-family:sans-serif;background:#ffffff;";

var state = new SheetState();
using var app = App.Create(state, AppConfig.Create());
var window = WindowCreateOptions.Create<SheetState>(Layout);
var windowState = window.WindowState;
windowState.Title = "Infinity - 1M row spreadsheet";
var size = windowState.Size;
size.dimensions.width = SheetWidth + 18;
size.dimensions.height = 620;
windowState.Size = size;
app.Run(window);

static string CornerStyle(int width) =>
    "box-sizing:border-box;" +
    $"width:{width}px;min-width:{width}px;" +
    "height:24px;line-height:24px;" +
    "border-right:1px solid #9aa2ae;background:#d3d8e0;";

static string TitleCellStyle(int width) =>
    "box-sizing:border-box;" +
    $"width:{width}px;min-width:{width}px;" +
    "height:24px;line-height:24px;padding-left:6px;" +
    "font-size:11px;font-weight:bold;color:#33404f;" +
    "overflow:hidden;border-right:1px solid #9aa2ae;";

static string RowStyle(int height, string band) =>
    "display:flex;flex-direction:row;" +
    $"height:{height}px;background:{band};";

static string RowHeadStyle(int width, int height) =>
    "box-sizing:border-box;" +
    $"width:{width}px;min-width:{width}px;" +
    $"height:{height}px;line-height:{height}px;" +
    "text-align:center;font-size:11px;color:#444444;" +
    "background:#eceff4;border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;";

static string DataCellStyle(
    int width,
    int height,
    string align) =>
    "box-sizing:border-box;" +
    $"width:{width}px;min-width:{width}px;" +
    $"height:{height}px;line-height:{height}px;" +
    "padding-left:6px;padding-right:6px;" +
    $"font-size:12px;color:#1f2933;text-align:{align};" +
    "overflow:hidden;border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;";

static Dom Cell(string text, string css) =>
    Dom.CreateDiv()
        .WithCss(css)
        .WithChild(Dom.CreatePWithText(text));

static Dom ColumnHeader()
{
    var header = Dom.CreateDiv().WithCss(HeaderStyle);
    header.AddChild(Cell("", CornerStyle(RowHeadWidth)));
    var columns = Sheet.ColLabels.Zip(Sheet.ColTitles);
    foreach (var (label, title) in columns)
    {
        var text = $"{label}   {title}";
        header.AddChild(Cell(text, TitleCellStyle(ColWidth)));
    }
    return header;
}

static Dom SheetRow(int index)
{
    var band = index % 2 == 0 ? "#ffffff" : "#f6f8fb";
    var css = RowStyle(RowHeight, band);
    var row = Dom.CreateDiv().WithCss(css);
    row.AddChild(Cell(
        (index + 1).ToString(),
        RowHeadStyle(RowHeadWidth, RowHeight)));
    for (var col = 0; col < Sheet.ColLabels.Length; col++)
    {
        var align = col >= 3 ? "right" : "left";
        row.AddChild(Cell(
            Sheet.CellText(index, col),
            DataCellStyle(ColWidth, RowHeight, align)));
    }
    return row;
}

static LogicalRect Rect(
    float x,
    float y,
    float width,
    float height) =>
    LogicalRect.Create(
        LogicalPosition.Create(x, y),
        LogicalSize.Create(width, height));

static VirtualViewReturn RenderRows(
    SheetState data,
    VirtualViewCallbackInfo info)
{
    var total = data.TotalRows;
    var scrollY = Math.Max(info.ScrollOffset.y, 0f);
    var first = Math.Min((int)(scrollY / RowHeight), total - 1);
    var count = Math.Min(VisibleRows, total - first);

    var container = Dom.CreateDiv();
    for (var index = first; index < first + count; index++)
    {
        container.AddChild(SheetRow(index));
    }

    var materialized = Rect(
        0,
        first * RowHeight,
        SheetWidth,
        count * RowHeight);
    var virtualRect = Rect(0, 0, SheetWidth, total * RowHeight);
    return VirtualViewReturn.WithDom(
        container,
        materialized,
        virtualRect);
}

static Dom Layout(SheetState data, LayoutCallbackInfo info)
{
    var caption =
        $"Sheet1  -  {data.TotalRows} rows x " +
        $"{Sheet.ColLabels.Length} columns";
    var title = Cell(caption, TitleStyle);

    var view = Dom.CreateVirtualView(data, RenderRows)
        .WithCss(ViewStyle);

    var status = Cell(
        "Ready   -   only the visible band of cells " +
        "exists in the DOM",
        StatusStyle);

    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(title)
        .WithChild(ColumnHeader())
        .WithChild(view)
        .WithChild(status);
}

class SheetState
{
    public int TotalRows = 1000000;
}

static class Sheet
{
    public static readonly string[] ColLabels =
    [
        "A", "B", "C", "D", "E", "F",
        "G", "H", "I", "J", "K", "L",
    ];

    public static readonly string[] ColTitles =
    [
        "Order", "Product", "Region", "Qty", "Unit", "Net",
        "Tax", "Total", "Q1", "Q2", "Q3", "Q4",
    ];

    static readonly string[] Products =
    [
        "Widget", "Gasket", "Flange", "Bearing",
        "Bracket", "Spindle", "Coupler", "Sleeve",
    ];

    static readonly string[] Regions =
        ["North", "South", "East", "West", "Central"];

    public static string CellText(int row, int col)
    {
        var h = Hash(row, col);
        return col switch
        {
            0 => $"SO-{100000 + row:D6}",
            1 => Products[h % Products.Length],
            2 => Regions[h % Regions.Length],
            3 => (h % 90 + 10).ToString(),
            _ => $"{h % 900 + 10}.{h % 100:D2}",
        };
    }

    static uint Hash(int row, int col)
    {
        var a = (ulong)row * 2654435761;
        var b = (ulong)col * 40503;
        var h = (uint)(a ^ b);
        h ^= h >> 13;
        h *= 1274126177;
        return h ^ (h >> 16);
    }
}
