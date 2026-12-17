package com.azul.widgets

import com.azul.*

val ROWS = arrayOf(
    arrayOf("report.pdf", "120 KB", "PDF"),
    arrayOf("photo.png", "2.4 MB", "Image"),
    arrayOf("notes.txt", "4 KB", "Text"),
    arrayOf("archive.zip", "88 MB", "Archive"),
    arrayOf("slides.key", "12 MB", "Slides"),
    arrayOf("budget.numbers", "340 KB", "Sheet"),
    arrayOf("logo.svg", "18 KB", "Vector"),
    arrayOf("readme.md", "2 KB", "Text"))

val COLUMNS = arrayOf("Name", "Size", "Type")

val TREE_LABELS = arrayOf(
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz")

class State {
    var activeTab = 0L
    var progressValue = 25.0f
    var checkboxChecked = false
    var selectedRow = 0
    var expandedNodes = (1 shl 0) or (1 shl 1)
    var selectedNode = 2
    var sortColumn = 0
}

fun small(icon: String, label: String) =
    RibbonItemHelpers.smallButton(
        RibbonButton.create(icon, label))

fun menu(icon: String, label: String) =
    RibbonItemHelpers.smallButton(
        RibbonButton.create(icon, label)
            .withArrow(RibbonArrow.Menu.value))

fun large(icon: String, label: String, arrow: RibbonArrow) =
    RibbonItemHelpers.largeButton(
        RibbonButton.create(icon, label)
            .withArrow(arrow.value))

fun big(icon: String, label: String) =
    large(icon, label, RibbonArrow.None)

fun column(vararg items: AzRibbonItem.ByValue) =
    RibbonItemHelpers.column(RibbonColumn.create().apply {
        items.forEach { addItem(it) }
    })

fun row(vararg items: AzRibbonItem.ByValue) =
    RibbonItemHelpers.row(RibbonRow.create().apply {
        items.forEach { addItem(it) }
    })

fun homeTab(): RibbonTab {
    val paste = large(
        "content_paste", "Paste", RibbonArrow.Split)
    val clipboard = RibbonGroup.create("Clipboard")
        .withItem(paste)
        .withItem(column(
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter")))

    val fontTop = row(
        small("text_increase", ""),
        small("text_decrease", ""),
        menu("text_fields", ""),
        small("format_clear", ""))
    val fontBottom = row(
        small("format_bold", ""),
        small("format_italic", ""),
        small("format_underlined", ""),
        small("strikethrough_s", ""),
        RibbonItemHelpers.separator(),
        menu("format_color_text", ""))
    val font = RibbonGroup.create("Font")
        .withItem(column(fontTop, fontBottom))

    val paragraphTop = row(
        menu("format_list_bulleted", ""),
        menu("format_list_numbered", ""),
        RibbonItemHelpers.separator(),
        small("format_indent_decrease", ""),
        small("format_indent_increase", ""))
    val paragraphBottom = row(
        small("format_align_left", ""),
        small("format_align_center", ""),
        small("format_align_right", ""),
        RibbonItemHelpers.separator(),
        menu("format_line_spacing", ""))
    val paragraph = RibbonGroup.create("Paragraph")
        .withItem(column(paragraphTop, paragraphBottom))

    val editing = RibbonGroup.create("Editing")
        .withItem(column(
            menu("search", "Find"),
            small("find_replace", "Replace"),
            menu("highlight_alt", "Select")))

    return RibbonTab.create("HOME")
        .withGroup(clipboard)
        .withGroup(font)
        .withGroup(paragraph)
        .withGroup(editing)
}

fun insertTab(): RibbonTab {
    val tables = RibbonGroup.create("Tables")
        .withItem(large("grid_on", "Table", RibbonArrow.Menu))
    val illustrations = RibbonGroup.create("Illustrations")
        .withItem(big("image", "Pictures"))
        .withItem(big("insert_chart", "Chart"))
        .withItem(large("category", "Shapes", RibbonArrow.Menu))

    return RibbonTab.create("INSERT")
        .withGroup(tables)
        .withGroup(illustrations)
}

fun viewTab(): RibbonTab {
    val views = RibbonGroup.create("Views")
        .withItem(big("article", "Read Mode"))
        .withItem(big("description", "Print Layout"))
        .withItem(big("public", "Web Layout"))
    val zoom = RibbonGroup.create("Zoom")
        .withItem(big("zoom_in", "Zoom"))
        .withItem(big("fit_screen", "One Page"))

    return RibbonTab.create("VIEW")
        .withGroup(views)
        .withGroup(zoom)
}

fun ribbon(data: State): Dom {
    val tabs = RibbonTabVec.of(
        homeTab(), insertTab(), viewTab())
    return Ribbon.create(tabs)
        .withAppButton(RibbonAppButton.create("FILE"))
        .withActiveTab(data.activeTab)
        .withOnTabClick(data, ::onTabClick)
        .dom()
}

fun spaced(dom: Dom) = dom.withCss("margin-bottom:10px;")

fun onTabClick(
    data: State,
    info: CallbackInfo,
    tab: Long
): Update {
    data.activeTab = tab
    return Update.RefreshDom
}

fun onButtonClick(data: State, info: CallbackInfo): Update {
    data.progressValue += 10.0f
    if (data.progressValue > 100.0f) {
        data.progressValue = 0.0f
    }
    return Update.RefreshDom
}

fun onCheckboxToggle(
    data: State,
    info: CallbackInfo,
    state: AzCheckBoxState
): Update {
    data.checkboxChecked = state.checked.toInt() != 0
    return Update.RefreshDom
}

fun onListRowClick(
    data: State,
    info: CallbackInfo,
    state: ListViewState,
    row: Long
): Update {
    data.selectedRow = row.toInt()
    return Update.RefreshDom
}

fun onListColumnClick(
    data: State,
    info: CallbackInfo,
    state: ListViewState,
    column: Long
): Update {
    data.sortColumn = column.toInt()
    return Update.RefreshDom
}

fun onTreeNodeClick(
    data: State,
    info: CallbackInfo,
    node: Long
): Update {
    val bit = 1 shl node.toInt()
    data.selectedNode = node.toInt()
    data.expandedNodes = data.expandedNodes xor bit
    return Update.RefreshDom
}

fun onTreeNodeToggle(
    data: State,
    info: CallbackInfo,
    node: Long,
    expand: Boolean
): Update {
    if (node >= 32) {
        return Update.DoNothing
    }
    val bit = 1 shl node.toInt()
    data.expandedNodes =
        if (expand) data.expandedNodes or bit
        else data.expandedNodes and bit.inv()
    return Update.RefreshDom
}

fun flag(on: Boolean): Byte = if (on) 1 else 0

fun sortedOrder(column: Int) =
    ROWS.indices.sortedBy { ROWS[it][column] }

fun listRow(row: Int): ListViewRow {
    val cells = ROWS[row].map { Dom.createSpanWithText(it) }
    return ListViewRow.create(
        DomVec.of(*cells.toTypedArray()),
        null)
}

fun fileList(data: State): Dom {
    val rows = sortedOrder(data.sortColumn).map(::listRow)
    return ListView.create(StringVec.of(*COLUMNS))
        .withRows(ListViewRowVec.of(*rows.toTypedArray()))
        .withSortedBy(data.sortColumn.toLong())
        .withOnRowClick(data, ::onListRowClick)
        .withOnColumnClick(data, ::onListColumnClick)
        .dom()
        .withCss("flex-grow: 1; overflow-y: auto;")
}

fun treeNode(data: State, index: Int): TreeViewNode {
    val open = (data.expandedNodes and (1 shl index)) != 0
    val chosen = index == data.selectedNode
    return TreeViewNode.create(TREE_LABELS[index])
        .withExpanded(flag(open))
        .withSelected(flag(chosen))
}

fun fileTree(data: State): Dom {
    val documents = treeNode(data, 1)
        .withChild(treeNode(data, 2))
        .withChild(treeNode(data, 3))
        .withChild(treeNode(data, 4))
    val downloads = treeNode(data, 5)
        .withChild(treeNode(data, 6))
    val root = treeNode(data, 0)
        .withChild(documents)
        .withChild(downloads)
    return TreeView.create(root)
        .withOnNodeClick(data, ::onTreeNodeClick)
        .withOnNodeToggle(data, ::onTreeNodeToggle)
        .dom()
        .withCss("width: 200px; margin-right: 10px;")
}

fun browser(data: State) = Dom.createDiv()
    .withCss("display: flex; flex-direction: row; " +
            "height: 150px; margin-bottom: 10px;")
    .withChild(fileTree(data))
    .withChild(fileList(data))

fun windowOptions(): WindowCreateOptions {
    val options = WindowCreateOptions.create()
    options.editWindowState {
        title = "Azul Widgets"
        editSize {
            dimensions.width = 900.0f
            dimensions.height = 620.0f
        }
    }
    return options
}

fun layout(data: State, info: LayoutCallbackInfo): Dom {
    val checked = data.checkboxChecked
    val theme = if (checked) UiTheme.Flora else UiTheme.Flat

    val button = Button.create("Click me!")
        .withTheme(theme.value)
        .withOnClick(data, ::onButtonClick)
        .dom()

    val checkbox = CheckBox.create(if (checked) 1 else 0)
        .withTheme(theme.value)
        .withOnToggle(data, ::onCheckboxToggle)
        .dom()

    val progress = ProgressBar.create(data.progressValue)
        .withTheme(theme.value)
        .dom()

    val textInput = TextInput.create()
        .withPlaceholder("Enter text here...")
        .withTheme(theme.value)
        .dom()

    val color = ColorU.create(
        100.toByte(),
        150.toByte(),
        200.toByte(),
        255.toByte())
    val colorInput = ColorInput.create(color).dom()

    val numberInput = NumberInput.create(42.0f).dom()

    val content = Dom.createDiv()
        .withCss("flex-grow:1;overflow:auto;padding:20px;" +
                "background:white;")
        .withChild(spaced(button))
        .withChild(spaced(checkbox))
        .withChild(spaced(progress))
        .withChild(spaced(textInput))
        .withChild(spaced(colorInput))
        .withChild(spaced(numberInput))
        .withChild(browser(data))

    return Dom.createBody()
        .withCss("display:flex;flex-direction:column;" +
                "height:100%;margin:0;padding:0;" +
                "font-family:sans-serif;")
        .withChild(ribbon(data))
        .withChild(content)
}

fun main() {
    App.create(State(), ::layout).use { app ->
        app.run(windowOptions())
    }
}
