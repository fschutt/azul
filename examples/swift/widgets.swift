import Azul

final class WidgetShowcase {
    var progressValue: Float = 25
    var checkboxChecked = false
    var activeTab = 0
    var selectedRow = 0
    var expandedNodes: UInt32 = 3
    var selectedNode = 2
    var sortColumn = 0
}

let files = [
    ["report.pdf", "120 KB", "PDF"],
    ["photo.png", "2.4 MB", "Image"],
    ["notes.txt", "4 KB", "Text"],
    ["archive.zip", "88 MB", "Archive"],
    ["slides.key", "12 MB", "Slides"],
    ["budget.numbers", "340 KB", "Sheet"],
    ["logo.svg", "18 KB", "Vector"],
    ["readme.md", "2 KB", "Text"],
]

let columns = ["Name", "Size", "Type"]

let treeLabels = [
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz",
]

let spacing = "margin-bottom:10px;"
let contentStyle =
    "flex-grow:1;overflow:auto;" +
    "padding:20px;background:white;"
let pageStyle =
    "display:flex;flex-direction:column;" +
    "height:100%;margin:0;padding:0;" +
    "font-family:sans-serif;"

func small(_ icon: String, _ label: String) -> RibbonItem {
    .smallButton(RibbonButton(icon, label: label))
}

func menu(_ icon: String, _ label: String) -> RibbonItem {
    let button = RibbonButton(icon, label: label)
        .withArrow(.menu)
    return .smallButton(button)
}

func large(
    _ icon: String,
    _ label: String,
    _ arrow: RibbonArrow
) -> RibbonItem {
    let button = RibbonButton(icon, label: label)
        .withArrow(arrow)
    return .largeButton(button)
}

func big(_ icon: String, _ label: String) -> RibbonItem {
    large(icon, label, .none)
}

func column(_ items: [RibbonItem]) -> RibbonItem {
    .column(RibbonColumn().withItems(items))
}

func row(_ items: [RibbonItem]) -> RibbonItem {
    .row(RibbonRow().withItems(items))
}

func homeTab() -> RibbonTab {
    let clipboard = RibbonGroup("Clipboard")
        .withItem(large("content_paste", "Paste", .split))
        .withItem(column([
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter"),
        ]))

    let font = RibbonGroup("Font").withItem(column([
        row([
            small("text_increase", ""),
            small("text_decrease", ""),
            menu("text_fields", ""),
            small("format_clear", ""),
        ]),
        row([
            small("format_bold", ""),
            small("format_italic", ""),
            small("format_underlined", ""),
            small("strikethrough_s", ""),
            .separator,
            menu("format_color_text", ""),
        ]),
    ]))

    let paragraph = RibbonGroup("Paragraph").withItem(column([
        row([
            menu("format_list_bulleted", ""),
            menu("format_list_numbered", ""),
            .separator,
            small("format_indent_decrease", ""),
            small("format_indent_increase", ""),
        ]),
        row([
            small("format_align_left", ""),
            small("format_align_center", ""),
            small("format_align_right", ""),
            .separator,
            menu("format_line_spacing", ""),
        ]),
    ]))

    let editing = RibbonGroup("Editing").withItem(column([
        menu("search", "Find"),
        small("find_replace", "Replace"),
        menu("highlight_alt", "Select"),
    ]))

    return RibbonTab("HOME")
        .withGroup(clipboard)
        .withGroup(font)
        .withGroup(paragraph)
        .withGroup(editing)
}

func insertTab() -> RibbonTab {
    let tables = RibbonGroup("Tables")
        .withItem(large("grid_on", "Table", .menu))
    let illustrations = RibbonGroup("Illustrations")
        .withItem(big("image", "Pictures"))
        .withItem(big("insert_chart", "Chart"))
        .withItem(large("category", "Shapes", .menu))

    return RibbonTab("INSERT")
        .withGroup(tables)
        .withGroup(illustrations)
}

func viewTab() -> RibbonTab {
    let views = RibbonGroup("Views")
        .withItem(big("article", "Read Mode"))
        .withItem(big("description", "Print Layout"))
        .withItem(big("public", "Web Layout"))
    let zoom = RibbonGroup("Zoom")
        .withItem(big("zoom_in", "Zoom"))
        .withItem(big("fit_screen", "One Page"))

    return RibbonTab("VIEW")
        .withGroup(views)
        .withGroup(zoom)
}

func ribbon(_ data: WidgetShowcase) -> Dom {
    Ribbon([homeTab(), insertTab(), viewTab()])
        .withAppButton(RibbonAppButton("FILE"))
        .withActiveTab(data.activeTab)
        .withOnTabClick(data, cb: onTabClick)
        .dom()
}

func bit(_ node: Int) -> UInt32 {
    1 << node
}

func before(_ a: Int, _ b: Int, _ column: Int) -> Bool {
    let (x, y) = (files[a][column], files[b][column])
    if x == y {
        return a < b
    }
    return x.utf8.lexicographicallyPrecedes(y.utf8)
}

func sortedOrder(_ column: Int) -> [Int] {
    files.indices.sorted { before($0, $1, column) }
}

func listRow(_ index: Int) -> ListViewRow {
    let cells = files[index].map { Dom.spanWithText($0) }
    return ListViewRow(cells: cells, height: nil)
}

func fileList(_ data: WidgetShowcase) -> Dom {
    let rows = sortedOrder(data.sortColumn).map(listRow)
    return ListView(columns)
        .withRows(rows)
        .withSortedBy(data.sortColumn)
        .withOnRowClick(data, onRowClick: onListRowClick)
        .withOnColumnClick(
            data,
            onColumnClick: onListColumnClick)
        .dom()
        .withCss("flex-grow: 1; overflow-y: auto;")
}

func treeNode(
    _ data: WidgetShowcase,
    _ index: Int
) -> TreeViewNode {
    let isOpen = data.expandedNodes & bit(index) != 0
    return TreeViewNode(treeLabels[index])
        .withExpanded(isOpen)
        .withSelected(index == data.selectedNode)
}

func fileTree(_ data: WidgetShowcase) -> Dom {
    let documents = treeNode(data, 1)
        .withChild(treeNode(data, 2))
        .withChild(treeNode(data, 3))
        .withChild(treeNode(data, 4))
    let downloads = treeNode(data, 5)
        .withChild(treeNode(data, 6))
    let root = treeNode(data, 0)
        .withChild(documents)
        .withChild(downloads)
    return TreeView(root)
        .withOnNodeClick(data, callback: onTreeNodeClick)
        .withOnNodeToggle(data, callback: onTreeNodeToggle)
        .dom()
        .withCss("width: 200px; margin-right: 10px;")
}

func browser(_ data: WidgetShowcase) -> Dom {
    Dom.div()
        .withCss(
            "display: flex; flex-direction: row; " +
            "height: 150px; margin-bottom: 10px;")
        .withChild(fileTree(data))
        .withChild(fileList(data))
}

func layout(
    _ data: WidgetShowcase,
    _ info: LayoutCallbackInfo
) -> Dom {
    let theme: UiTheme = data.checkboxChecked ? .flora : .flat

    let button = Button("Click me!")
        .withTheme(theme)
        .withOnClick(data, onClick: onButtonClick)
        .dom()
        .withCss(spacing)

    let checkbox = CheckBox(data.checkboxChecked)
        .withTheme(theme)
        .withOnToggle(data, onToggle: onCheckboxToggle)
        .dom()
        .withCss(spacing)

    let progress = ProgressBar(data.progressValue)
        .withTheme(theme)
        .dom()
        .withCss(spacing)

    let textInput = TextInput()
        .withPlaceholder("Enter text here...")
        .withTheme(theme)
        .dom()
        .withCss(spacing)

    let color = ColorU(r: 100, g: 150, b: 200, a: 255)
    let colorInput = ColorInput(color)
        .dom()
        .withCss(spacing)

    let numberInput = NumberInput(42)
        .dom()
        .withCss(spacing)

    let content = Dom.div()
        .withCss(contentStyle)
        .withChild(button)
        .withChild(checkbox)
        .withChild(progress)
        .withChild(textInput)
        .withChild(colorInput)
        .withChild(numberInput)
        .withChild(browser(data))

    return Dom.body()
        .withCss(pageStyle)
        .withChild(ribbon(data))
        .withChild(content)
}

func onButtonClick(
    _ data: WidgetShowcase,
    _ info: CallbackInfo
) -> Update {
    data.progressValue += 10
    if data.progressValue > 100 {
        data.progressValue = 0
    }
    return .refreshDom
}

func onTabClick(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ index: Int
) -> Update {
    data.activeTab = index
    return .refreshDom
}

func onListRowClick(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ state: ListViewState,
    _ row: Int
) -> Update {
    data.selectedRow = row
    return .refreshDom
}

func onListColumnClick(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ state: ListViewState,
    _ column: Int
) -> Update {
    data.sortColumn = column
    return .refreshDom
}

func onTreeNodeClick(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ node: Int
) -> Update {
    data.selectedNode = node
    data.expandedNodes ^= bit(node)
    return .refreshDom
}

func onTreeNodeToggle(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ node: Int,
    _ expand: Bool
) -> Update {
    if node >= 32 {
        return .doNothing
    }
    if expand {
        data.expandedNodes |= bit(node)
    } else {
        data.expandedNodes &= ~bit(node)
    }
    return .refreshDom
}

func onCheckboxToggle(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ state: CheckBoxState
) -> Update {
    data.checkboxChecked = state.checked
    return .refreshDom
}

let window = WindowCreateOptions(layout)
let state = window.windowState
state.title = "Azul Widgets"
state.size.dimensions.width = 900
state.size.dimensions.height = 620

let app = App(WidgetShowcase(), AppConfig())
app.run(window)
