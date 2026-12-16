using System;
using System.Linq;
using Azul;

const int RowHeight = 22;
const int VisibleRows = 60;
const int ColWidth = 92;
const int RowHeadWidth = 52;
const int PageRows = 25;

const string HeaderStyle =
    "display:flex;flex-direction:row;" +
    "background:#dfe3ea;border-bottom:1px solid #9aa2ae;";
const string PagerStyle =
    "padding:2px 10px;margin-right:6px;" +
    "background:#ffffff;color:#33404f;" +
    "border:1px solid #b6bcc6;font-size:11px;cursor:pointer;";
const string TitleStyle =
    "padding:8px 12px;background:#217346;" +
    "color:white;font-size:13px;font-weight:bold;";
const string ViewportStyle =
    "flex-grow:1;overflow-y:auto;" +
    "overflow-x:hidden;background:#ffffff;";
const string StatusStyle =
    "display:flex;flex-direction:row;" +
    "align-items:center;padding:4px 12px;" +
    "background:#f1f3f6;border-top:1px solid #c9ced6;" +
    "color:#55606e;font-size:11px;";
const string PageStyle =
    "display:flex;flex-direction:column;" +
    "height:100%;margin:0;padding:0;" +
    "font-family:sans-serif;background:#ffffff;";

var state = new SheetState();
using var app = App.Create(state, AppConfig.Create());
app.Run(WindowCreateOptions.Create<SheetState>(Layout));

static AzEventFilter Scroll() =>
    EventFilterHelpers.Hover(HoverEventFilter.Scroll);

static AzEventFilter MouseUp() =>
    EventFilterHelpers.Hover(HoverEventFilter.MouseUp);

static string CornerStyle(int width) =>
    $"width:{width}px;min-width:{width}px;" +
    "height:24px;line-height:24px;" +
    "border-right:1px solid #9aa2ae;background:#d3d8e0;";

static string TitleCellStyle(int width) =>
    $"width:{width}px;min-width:{width}px;" +
    "height:24px;line-height:24px;padding-left:6px;" +
    "font-size:11px;font-weight:bold;color:#33404f;" +
    "overflow:hidden;border-right:1px solid #9aa2ae;";

static string RowStyle(int height, string band) =>
    "display:flex;flex-direction:row;" +
    $"height:{height}px;background:{band};";

static string RowHeadStyle(int width, int height) =>
    $"width:{width}px;min-width:{width}px;" +
    $"height:{height}px;line-height:{height}px;" +
    "text-align:center;font-size:11px;color:#444444;" +
    "background:#eceff4;border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;";

static string DataCellStyle(
    int width,
    int height,
    string align) =>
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

static Dom SheetRows(SheetState data)
{
    var grid = Dom.CreateDiv();
    var last = data.FirstRow + VisibleRows;
    var end = Math.Min(last, data.TotalRows);
    for (var index = data.FirstRow; index < end; index++)
    {
        grid.AddChild(SheetRow(index));
    }
    return grid;
}

static Update ScrollBy(SheetState data, int rows)
{
    var last = data.TotalRows - VisibleRows;
    var target = data.FirstRow + rows;
    var first = Math.Max(0, Math.Min(last, target));
    if (first == data.FirstRow)
    {
        return Update.DoNothing;
    }
    data.FirstRow = first;
    return Update.RefreshDom;
}

static Update OnScroll(SheetState data, CallbackInfo info)
{
    var delta = info.GetScrollDelta(
        default(AzDomId),
        NodeId.Create(UIntPtr.Zero));
    if (delta is null)
    {
        return Update.DoNothing;
    }
    var rows = delta.Value.y > 0 ? -PageRows : PageRows;
    return ScrollBy(data, rows);
}

static Update OnPageDown(SheetState data, CallbackInfo info) =>
    ScrollBy(data, PageRows);

static Update OnPageUp(SheetState data, CallbackInfo info) =>
    ScrollBy(data, -PageRows);

static Dom PagerButton(
    string text,
    SheetState data,
    HostInvoker.CallbackWithData<SheetState> callback) =>
    Dom.CreateDiv()
        .WithCss(PagerStyle)
        .WithChild(Dom.CreatePWithText(text))
        .WithCallback(MouseUp(), data, callback);

static Dom Layout(SheetState data, LayoutCallbackInfo info)
{
    var caption =
        $"Sheet1  -  {data.TotalRows} rows x " +
        $"{Sheet.ColLabels.Length} columns";
    var title = Dom.CreateDiv()
        .WithCss(TitleStyle)
        .WithChild(Dom.CreatePWithText(caption));

    var viewport = Dom.CreateDiv()
        .WithCss(ViewportStyle)
        .WithCallback(Scroll(), data, OnScroll)
        .WithChild(SheetRows(data));

    var visible =
        $"rows {data.FirstRow + 1} - " +
        $"{data.FirstRow + VisibleRows} of {data.TotalRows}";
    var status = Dom.CreateDiv()
        .WithCss(StatusStyle)
        .WithChild(PagerButton("Prev", data, OnPageUp))
        .WithChild(PagerButton("Next", data, OnPageDown))
        .WithChild(Dom.CreatePWithText(visible));

    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(title)
        .WithChild(ColumnHeader())
        .WithChild(viewport)
        .WithChild(status);
}

class SheetState
{
    public int TotalRows = 1000000;
    public int FirstRow;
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
