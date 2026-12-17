using System;
using System.Linq;
using Azul;

const string Spacing = "margin-bottom:10px;";
const string ContentStyle =
    "flex-grow:1;overflow:auto;" +
    "padding:20px;background:white;";
const string PageStyle =
    "display:flex;flex-direction:column;" +
    "height:100%;margin:0;padding:0;" +
    "font-family:sans-serif;";
const string BrowserStyle =
    "display:flex;flex-direction:row;" +
    "height:150px;margin-bottom:10px;";
const string TreeStyle = "width:200px;margin-right:10px;";
const string ListStyle = "flex-grow:1;overflow-y:auto;";

var window = WindowCreateOptions.Create<WidgetShowcase>(Layout);
var windowState = window.WindowState;
windowState.Title = "Azul Widgets";
var size = windowState.Size;
size.dimensions.width = 900;
size.dimensions.height = 620;
windowState.Size = size;

var model = new WidgetShowcase();
using var app = App.Create(model, AppConfig.Create());
app.Run(window);

static AzRibbonItem SmallButton(string icon, string label)
{
    var button = RibbonButton.Create(icon, label);
    return RibbonItemHelpers.SmallButton(button);
}

static AzRibbonItem MenuButton(string icon, string label)
{
    var button = RibbonButton.Create(icon, label)
        .WithArrow(RibbonArrow.Menu);
    return RibbonItemHelpers.SmallButton(button);
}

static AzRibbonItem LargeButton(
    string icon,
    string label,
    RibbonArrow arrow)
{
    var button = RibbonButton.Create(icon, label)
        .WithArrow(arrow);
    return RibbonItemHelpers.LargeButton(button);
}

static AzRibbonItem BigButton(string icon, string label) =>
    LargeButton(icon, label, RibbonArrow.None);

static AzRibbonItem BigMenu(string icon, string label) =>
    LargeButton(icon, label, RibbonArrow.Menu);

static AzRibbonItem ColumnOf(params AzRibbonItem[] items)
{
    var column = RibbonColumn.Create();
    foreach (var item in items)
    {
        column.AddItem(item);
    }
    return RibbonItemHelpers.Column(column);
}

static AzRibbonItem RowOf(params AzRibbonItem[] items)
{
    var row = RibbonRow.Create();
    foreach (var item in items)
    {
        row.AddItem(item);
    }
    return RibbonItemHelpers.Row(row);
}

static RibbonGroup GroupOf(string name) =>
    RibbonGroup.Create(name);

static RibbonTab HomeTab()
{
    var paste = LargeButton(
        "content_paste",
        "Paste",
        RibbonArrow.Split);
    var clipboard = GroupOf("Clipboard")
        .WithItem(paste)
        .WithItem(ColumnOf(
            SmallButton("content_cut", "Cut"),
            SmallButton("content_copy", "Copy"),
            SmallButton("format_paint", "Format Painter")));

    var font = GroupOf("Font")
        .WithItem(ColumnOf(
            RowOf(
                SmallButton("text_increase", ""),
                SmallButton("text_decrease", ""),
                MenuButton("text_fields", ""),
                SmallButton("format_clear", "")),
            RowOf(
                SmallButton("format_bold", ""),
                SmallButton("format_italic", ""),
                SmallButton("format_underlined", ""),
                SmallButton("strikethrough_s", ""),
                RibbonItemHelpers.Separator(),
                MenuButton("format_color_text", ""))));

    var paragraph = GroupOf("Paragraph")
        .WithItem(ColumnOf(
            RowOf(
                MenuButton("format_list_bulleted", ""),
                MenuButton("format_list_numbered", ""),
                RibbonItemHelpers.Separator(),
                SmallButton("format_indent_decrease", ""),
                SmallButton("format_indent_increase", "")),
            RowOf(
                SmallButton("format_align_left", ""),
                SmallButton("format_align_center", ""),
                SmallButton("format_align_right", ""),
                RibbonItemHelpers.Separator(),
                MenuButton("format_line_spacing", ""))));

    var editing = GroupOf("Editing")
        .WithItem(ColumnOf(
            MenuButton("search", "Find"),
            SmallButton("find_replace", "Replace"),
            MenuButton("highlight_alt", "Select")));

    return RibbonTab.Create("HOME")
        .WithGroup(clipboard)
        .WithGroup(font)
        .WithGroup(paragraph)
        .WithGroup(editing);
}

static RibbonTab InsertTab()
{
    var tables = GroupOf("Tables")
        .WithItem(BigMenu("grid_on", "Table"));
    var illustrations = GroupOf("Illustrations")
        .WithItem(BigButton("image", "Pictures"))
        .WithItem(BigButton("insert_chart", "Chart"))
        .WithItem(BigMenu("category", "Shapes"));
    return RibbonTab.Create("INSERT")
        .WithGroup(tables)
        .WithGroup(illustrations);
}

static RibbonTab ViewTab()
{
    var views = GroupOf("Views")
        .WithItem(BigButton("article", "Read Mode"))
        .WithItem(BigButton("description", "Print Layout"))
        .WithItem(BigButton("public", "Web Layout"));
    var zoom = GroupOf("Zoom")
        .WithItem(BigButton("zoom_in", "Zoom"))
        .WithItem(BigButton("fit_screen", "One Page"));
    return RibbonTab.Create("VIEW")
        .WithGroup(views)
        .WithGroup(zoom);
}

static Dom RibbonDom(WidgetShowcase data)
{
    var tabs = RibbonTabVec.FromList(
        HomeTab(),
        InsertTab(),
        ViewTab());
    return Ribbon.Create(tabs)
        .WithAppButton(RibbonAppButton.Create("FILE"))
        .WithActiveTab(data.ActiveTab)
        .OnTabClick(data, OnTabClick)
        .Dom();
}

static int[] SortedOrder(int column) =>
    Enumerable.Range(0, FileData.Rows.Length)
        .OrderBy(
            row => FileData.Rows[row][column],
            StringComparer.Ordinal)
        .ToArray();

static ListViewRow ListRow(int index)
{
    var cells = FileData.Rows[index]
        .Select(text => Dom.CreateSpanWithText(text))
        .ToArray();
    return ListViewRow.Create(DomVec.FromList(cells), null);
}

static Dom FileList(WidgetShowcase data)
{
    var rows = SortedOrder(data.SortColumn)
        .Select(ListRow)
        .ToArray();
    return ListView.Create(StringVec.FromList(FileData.Columns))
        .WithRows(ListViewRowVec.FromList(rows))
        .WithSortedBy((nuint)data.SortColumn)
        .OnRowClick(data, OnListRowClick)
        .OnColumnClick(data, OnListColumnClick)
        .Dom()
        .WithCss(ListStyle);
}

static TreeViewNode TreeNode(WidgetShowcase data, int index)
{
    var open = (data.ExpandedNodes & (1u << index)) != 0;
    return TreeViewNode.Create(FileData.TreeLabels[index])
        .WithExpanded(open)
        .WithSelected(index == data.SelectedNode);
}

static TreeViewNode WithChildren(
    TreeViewNode parent,
    params TreeViewNode[] children)
{
    foreach (var child in children)
    {
        parent = parent.WithChild(child);
    }
    return parent;
}

static Dom FileTree(WidgetShowcase data)
{
    var nodes = Enumerable.Range(0, FileData.TreeLabels.Length)
        .Select(index => TreeNode(data, index))
        .ToArray();
    var documents = WithChildren(nodes[1], nodes[2..5]);
    var downloads = WithChildren(nodes[5], nodes[6]);
    var root = WithChildren(nodes[0], documents, downloads);
    return TreeView.Create(root)
        .OnNodeClick(data, OnTreeNodeClick)
        .OnNodeToggle(data, OnTreeNodeToggle)
        .Dom()
        .WithCss(TreeStyle);
}

static Dom Browser(WidgetShowcase data) =>
    Dom.CreateDiv()
        .WithCss(BrowserStyle)
        .WithChild(FileTree(data))
        .WithChild(FileList(data));

static Dom Layout(WidgetShowcase data, LayoutCallbackInfo info)
{
    var theme = data.IsChecked ? UiTheme.Flora : UiTheme.Flat;

    var button = Button.Create("Click me!")
        .WithTheme(theme)
        .OnClick(data, OnButtonClick)
        .Dom()
        .WithCss(Spacing);

    var checkbox = CheckBox.Create(data.IsChecked)
        .WithTheme(theme)
        .OnToggle(data, OnCheckboxToggle)
        .Dom()
        .WithCss(Spacing);

    var progress = ProgressBar.Create(data.ProgressValue)
        .WithTheme(theme)
        .Dom()
        .WithCss(Spacing);

    var textInput = TextInput.Create()
        .WithPlaceholder("Enter text here...")
        .WithTheme(theme)
        .Dom()
        .WithCss(Spacing);

    var color = ColorU.Create(100, 150, 200, 255);
    var colorInput = ColorInput.Create(color)
        .Dom()
        .WithCss(Spacing);

    var numberInput = NumberInput.Create(42f)
        .Dom()
        .WithCss(Spacing);

    var content = Dom.CreateDiv()
        .WithCss(ContentStyle)
        .WithChild(button)
        .WithChild(checkbox)
        .WithChild(progress)
        .WithChild(textInput)
        .WithChild(colorInput)
        .WithChild(numberInput)
        .WithChild(Browser(data));

    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(RibbonDom(data))
        .WithChild(content);
}

static Update OnTabClick(
    WidgetShowcase data,
    CallbackInfo info,
    nuint index)
{
    data.ActiveTab = index;
    return Update.RefreshDom;
}

static Update OnListRowClick(
    WidgetShowcase data,
    CallbackInfo info,
    ListViewState state,
    nuint row)
{
    data.SelectedRow = (int)row;
    return Update.RefreshDom;
}

static Update OnListColumnClick(
    WidgetShowcase data,
    CallbackInfo info,
    ListViewState state,
    nuint column)
{
    data.SortColumn = (int)column;
    return Update.RefreshDom;
}

static Update OnTreeNodeClick(
    WidgetShowcase data,
    CallbackInfo info,
    nuint node)
{
    data.SelectedNode = (int)node;
    data.ExpandedNodes ^= 1u << (int)node;
    return Update.RefreshDom;
}

static Update OnTreeNodeToggle(
    WidgetShowcase data,
    CallbackInfo info,
    nuint node,
    bool expand)
{
    if (node >= 32)
    {
        return Update.DoNothing;
    }
    var bit = 1u << (int)node;
    data.ExpandedNodes = expand
        ? data.ExpandedNodes | bit
        : data.ExpandedNodes & ~bit;
    return Update.RefreshDom;
}

static Update OnButtonClick(
    WidgetShowcase data,
    CallbackInfo info)
{
    data.ProgressValue += 10f;
    if (data.ProgressValue > 100f)
    {
        data.ProgressValue = 0f;
    }
    return Update.RefreshDom;
}

static Update OnCheckboxToggle(
    WidgetShowcase data,
    CallbackInfo info,
    AzCheckBoxState state)
{
    data.IsChecked = state.@checked;
    return Update.RefreshDom;
}

static class FileData
{
    public static readonly string[][] Rows =
    [
        ["report.pdf", "120 KB", "PDF"],
        ["photo.png", "2.4 MB", "Image"],
        ["notes.txt", "4 KB", "Text"],
        ["archive.zip", "88 MB", "Archive"],
        ["slides.key", "12 MB", "Slides"],
        ["budget.numbers", "340 KB", "Sheet"],
        ["logo.svg", "18 KB", "Vector"],
        ["readme.md", "2 KB", "Text"],
    ];

    public static readonly string[] Columns =
        ["Name", "Size", "Type"];

    public static readonly string[] TreeLabels =
    [
        "Home", "Documents", "report.pdf", "photo.png",
        "notes.txt", "Downloads", "azul-0.2.0.tar.gz",
    ];
}

class WidgetShowcase
{
    public nuint ActiveTab = 0;
    public int SelectedRow;
    public uint ExpandedNodes = 0b11;
    public int SelectedNode = 2;
    public int SortColumn;
    public float ProgressValue = 25f;
    public bool IsChecked;
}
