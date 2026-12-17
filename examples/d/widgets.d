import azul;
import std.algorithm : map, sort, SwapStrategy;
import std.array : array;
import std.range : iota;
import std.typecons : Nullable;

immutable string[][] fileRows = [
    ["report.pdf", "120 KB", "PDF"],
    ["photo.png", "2.4 MB", "Image"],
    ["notes.txt", "4 KB", "Text"],
    ["archive.zip", "88 MB", "Archive"],
    ["slides.key", "12 MB", "Slides"],
    ["budget.numbers", "340 KB", "Sheet"],
    ["logo.svg", "18 KB", "Vector"],
    ["readme.md", "2 KB", "Text"],
];

immutable columns = ["Name", "Size", "Type"];

immutable treeLabels = [
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz",
];

final class Showcase
{
    float progressValue = 25.0;
    bool checkboxChecked;
    size_t activeTab;
    size_t selectedRow;
    uint expandedNodes = 3;
    size_t selectedNode = 2;
    size_t sortColumn;
}

size_t[] sortedOrder(size_t key)
{
    auto order = iota(fileRows.length).array;
    order.sort!(
        (a, b) => fileRows[a][key] < fileRows[b][key],
        SwapStrategy.stable);
    return order;
}

uint bit(size_t node)
{
    return 1u << node;
}

RibbonItem small(string icon, string label)
{
    return RibbonItem.smallButton(RibbonButton(icon, label));
}

RibbonItem menu(string icon, string label)
{
    auto button = RibbonButton(icon, label)
        .withArrow(RibbonArrow.menu);
    return RibbonItem.smallButton(button);
}

RibbonItem large(string icon, string label, RibbonArrow arrow)
{
    auto button = RibbonButton(icon, label).withArrow(arrow);
    return RibbonItem.largeButton(button);
}

RibbonItem big(string icon, string label)
{
    return large(icon, label, RibbonArrow.none);
}

RibbonItem column(RibbonItem[] items...)
{
    return RibbonItem.column(RibbonColumn().withItems(items));
}

RibbonItem row(RibbonItem[] items...)
{
    return RibbonItem.row(RibbonRow().withItems(items));
}

RibbonGroup group(string label, RibbonItem[] items...)
{
    return RibbonGroup(label).withItems(items);
}

RibbonGroup clipboardGroup()
{
    return group(
        "Clipboard",
        large("content_paste", "Paste", RibbonArrow.split),
        column(
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter")));
}

RibbonGroup fontGroup()
{
    return group(
        "Font",
        column(
            row(
                small("text_increase", ""),
                small("text_decrease", ""),
                menu("text_fields", ""),
                small("format_clear", "")),
            row(
                small("format_bold", ""),
                small("format_italic", ""),
                small("format_underlined", ""),
                small("strikethrough_s", ""),
                RibbonItem.separator(),
                menu("format_color_text", ""))));
}

RibbonGroup paragraphGroup()
{
    return group(
        "Paragraph",
        column(
            row(
                menu("format_list_bulleted", ""),
                menu("format_list_numbered", ""),
                RibbonItem.separator(),
                small("format_indent_decrease", ""),
                small("format_indent_increase", "")),
            row(
                small("format_align_left", ""),
                small("format_align_center", ""),
                small("format_align_right", ""),
                RibbonItem.separator(),
                menu("format_line_spacing", ""))));
}

RibbonGroup editingGroup()
{
    return group(
        "Editing",
        column(
            menu("search", "Find"),
            small("find_replace", "Replace"),
            menu("highlight_alt", "Select")));
}

RibbonTab homeTab()
{
    return RibbonTab("HOME")
        .withGroup(clipboardGroup())
        .withGroup(fontGroup())
        .withGroup(paragraphGroup())
        .withGroup(editingGroup());
}

RibbonGroup tablesGroup()
{
    return group(
        "Tables",
        large("grid_on", "Table", RibbonArrow.menu));
}

RibbonGroup illustrationsGroup()
{
    return group(
        "Illustrations",
        big("image", "Pictures"),
        big("insert_chart", "Chart"),
        large("category", "Shapes", RibbonArrow.menu));
}

RibbonTab insertTab()
{
    return RibbonTab("INSERT")
        .withGroup(tablesGroup())
        .withGroup(illustrationsGroup());
}

RibbonGroup viewsGroup()
{
    return group(
        "Views",
        big("article", "Read Mode"),
        big("description", "Print Layout"),
        big("public", "Web Layout"));
}

RibbonGroup zoomGroup()
{
    return group(
        "Zoom",
        big("zoom_in", "Zoom"),
        big("fit_screen", "One Page"));
}

RibbonTab viewTab()
{
    return RibbonTab("VIEW")
        .withGroup(viewsGroup())
        .withGroup(zoomGroup());
}

Dom ribbon(Showcase data)
{
    return Ribbon([homeTab(), insertTab(), viewTab()])
        .withAppButton(RibbonAppButton("FILE"))
        .withActiveTab(data.activeTab)
        .withOnTabClick(data, &onTabClick)
        .dom();
}

Dom spaced(Dom widget)
{
    return widget.withCss("margin-bottom:10px;");
}

Update onButtonClick(Showcase data, CallbackInfo info)
{
    data.progressValue += 10.0;
    if (data.progressValue > 100.0)
        data.progressValue = 0.0;
    return Update.refreshDom;
}

Update onCheckboxToggle(
    Showcase data, CallbackInfo info, CheckBoxState state)
{
    data.checkboxChecked = state.checked;
    return Update.refreshDom;
}

Update onTabClick(
    Showcase data, CallbackInfo info, size_t index)
{
    data.activeTab = index;
    return Update.refreshDom;
}

Update onListRowClick(
    Showcase data,
    CallbackInfo info,
    ListViewState state,
    size_t index)
{
    data.selectedRow = index;
    return Update.refreshDom;
}

Update onListColumnClick(
    Showcase data,
    CallbackInfo info,
    ListViewState state,
    size_t index)
{
    data.sortColumn = index;
    return Update.refreshDom;
}

Update onTreeNodeClick(
    Showcase data, CallbackInfo info, size_t node)
{
    data.selectedNode = node;
    data.expandedNodes ^= bit(node);
    return Update.refreshDom;
}

Update onTreeNodeToggle(
    Showcase data, CallbackInfo info, size_t node, bool expand)
{
    if (node >= 32)
        return Update.doNothing;
    if (expand)
        data.expandedNodes |= bit(node);
    else
        data.expandedNodes &= ~bit(node);
    return Update.refreshDom;
}

Dom cell(string text)
{
    return Dom.spanWithText(text);
}

ListViewRow listRow(size_t index)
{
    auto cells = fileRows[index].map!cell.array;
    Nullable!PixelValueNoPercent height;
    return ListViewRow(cells, height);
}

Dom fileList(Showcase data)
{
    auto rows = sortedOrder(data.sortColumn).map!listRow.array;
    return ListView(columns)
        .withRows(rows)
        .withSortedBy(Nullable!size_t(data.sortColumn))
        .withOnRowClick(data, &onListRowClick)
        .withOnColumnClick(data, &onListColumnClick)
        .dom()
        .withCss("flex-grow: 1; overflow-y: auto;");
}

TreeViewNode treeNode(Showcase data, size_t index)
{
    auto open = (data.expandedNodes & bit(index)) != 0;
    return TreeViewNode(treeLabels[index])
        .withExpanded(open)
        .withSelected(index == data.selectedNode);
}

Dom fileTree(Showcase data)
{
    auto documents = treeNode(data, 1)
        .withChild(treeNode(data, 2))
        .withChild(treeNode(data, 3))
        .withChild(treeNode(data, 4));
    auto downloads = treeNode(data, 5)
        .withChild(treeNode(data, 6));
    auto root = treeNode(data, 0)
        .withChild(documents)
        .withChild(downloads);
    return TreeView(root)
        .withOnNodeClick(data, &onTreeNodeClick)
        .withOnNodeToggle(data, &onTreeNodeToggle)
        .dom()
        .withCss("width: 200px; margin-right: 10px;");
}

Dom browser(Showcase data)
{
    return Dom.div()
        .withCss(
            "display: flex; flex-direction: row; " ~
            "height: 150px; margin-bottom: 10px;")
        .withChild(fileTree(data))
        .withChild(fileList(data));
}

Dom layout(Showcase data, LayoutCallbackInfo info)
{
    auto theme = data.checkboxChecked
        ? UiTheme.flora : UiTheme.flat;

    auto button = Button("Click me!")
        .withTheme(theme)
        .withOnClick(data, &onButtonClick)
        .dom()
        .spaced();

    auto checkbox = CheckBox(data.checkboxChecked)
        .withTheme(theme)
        .withOnToggle(data, &onCheckboxToggle)
        .dom()
        .spaced();

    auto progress = ProgressBar(data.progressValue)
        .withTheme(theme)
        .dom()
        .spaced();

    auto textInput = TextInput()
        .withPlaceholder("Enter text here...")
        .withTheme(theme)
        .dom()
        .spaced();

    auto colorInput = ColorInput(ColorU(100, 150, 200, 255))
        .dom()
        .spaced();

    auto numberInput = NumberInput(42.0)
        .dom()
        .spaced();

    auto content = Dom.div()
        .withCss(
            "flex-grow:1;overflow:auto;padding:20px;" ~
            "background:white;")
        .withChild(button)
        .withChild(checkbox)
        .withChild(progress)
        .withChild(textInput)
        .withChild(colorInput)
        .withChild(numberInput)
        .withChild(browser(data));

    return Dom.body()
        .withCss(
            "display:flex;flex-direction:column;height:100%;" ~
            "margin:0;padding:0;font-family:sans-serif;")
        .withChild(ribbon(data))
        .withChild(content);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    window.windowState.title = "Azul Widgets";
    window.windowState.size.dimensions = LogicalSize(900, 620);
    auto app = App(new Showcase, AppConfig());
    app.run(window);
}
