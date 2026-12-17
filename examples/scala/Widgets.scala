package com.azul

import scala.util.Using

class State {
  var activeTab = 0
  var progressValue = 25.0f
  var checkboxChecked = false
  var selectedRow = 0
  var expandedNodes = (1 << 0) | (1 << 1)
  var selectedNode = 2
  var sortColumn = 0
}

object Widgets {
  val Rows = Array(
    Array("report.pdf", "120 KB", "PDF"),
    Array("photo.png", "2.4 MB", "Image"),
    Array("notes.txt", "4 KB", "Text"),
    Array("archive.zip", "88 MB", "Archive"),
    Array("slides.key", "12 MB", "Slides"),
    Array("budget.numbers", "340 KB", "Sheet"),
    Array("logo.svg", "18 KB", "Vector"),
    Array("readme.md", "2 KB", "Text"))

  val Columns = Array("Name", "Size", "Type")

  val TreeLabels = Array(
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz")

  def main(args: Array[String]): Unit = {
    val model = new State
    Using.resource(App.create(model, layout(_, _))) { app =>
      app.run(windowOptions())
    }
  }

  def windowOptions(): WindowCreateOptions = {
    val options = WindowCreateOptions.create()
    options.editWindowState { window =>
      window.setTitle("Azul Widgets")
      window.editSize { size =>
        size.dimensions.width = 900.0f
        size.dimensions.height = 620.0f
      }
    }
    options
  }

  def small(icon: String, label: String): AzRibbonItem.ByValue =
    RibbonItemHelpers.smallButton(
      RibbonButton.create(icon, label))

  def menu(icon: String, label: String): AzRibbonItem.ByValue =
    RibbonItemHelpers.smallButton(
      RibbonButton.create(icon, label)
        .withArrow(RibbonArrow.Menu.value))

  def large(
    icon: String,
    label: String,
    arrow: RibbonArrow
  ): AzRibbonItem.ByValue =
    RibbonItemHelpers.largeButton(
      RibbonButton.create(icon, label)
        .withArrow(arrow.value))

  def big(icon: String, label: String): AzRibbonItem.ByValue =
    large(icon, label, RibbonArrow.None)

  def column(
    items: AzRibbonItem.ByValue*
  ): AzRibbonItem.ByValue = {
    val column = RibbonColumn.create()
    items.foreach(column.addItem)
    RibbonItemHelpers.column(column)
  }

  def row(
    items: AzRibbonItem.ByValue*
  ): AzRibbonItem.ByValue = {
    val row = RibbonRow.create()
    items.foreach(row.addItem)
    RibbonItemHelpers.row(row)
  }

  def homeTab(): RibbonTab = {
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

    RibbonTab.create("HOME")
      .withGroup(clipboard)
      .withGroup(font)
      .withGroup(paragraph)
      .withGroup(editing)
  }

  def insertTab(): RibbonTab = {
    val tables = RibbonGroup.create("Tables")
      .withItem(large("grid_on", "Table", RibbonArrow.Menu))
    val illustrations = RibbonGroup.create("Illustrations")
      .withItem(big("image", "Pictures"))
      .withItem(big("insert_chart", "Chart"))
      .withItem(large("category", "Shapes", RibbonArrow.Menu))

    RibbonTab.create("INSERT")
      .withGroup(tables)
      .withGroup(illustrations)
  }

  def viewTab(): RibbonTab = {
    val views = RibbonGroup.create("Views")
      .withItem(big("article", "Read Mode"))
      .withItem(big("description", "Print Layout"))
      .withItem(big("public", "Web Layout"))
    val zoom = RibbonGroup.create("Zoom")
      .withItem(big("zoom_in", "Zoom"))
      .withItem(big("fit_screen", "One Page"))

    RibbonTab.create("VIEW")
      .withGroup(views)
      .withGroup(zoom)
  }

  def ribbon(data: State): Dom = {
    val tabs = RibbonTabVec.of(
      homeTab(), insertTab(), viewTab())
    Ribbon.create(tabs)
      .withAppButton(RibbonAppButton.create("FILE"))
      .withActiveTab(data.activeTab)
      .withOnTabClick(data, onTabClick(_, _, _))
      .dom()
  }

  def spaced(dom: Dom): Dom = dom.withCss("margin-bottom:10px;")

  def onTabClick(
    data: State,
    info: CallbackInfo,
    tab: Long
  ): Update = {
    data.activeTab = tab.toInt
    Update.RefreshDom
  }

  def onButtonClick(data: State, info: CallbackInfo): Update = {
    data.progressValue += 10.0f
    if (data.progressValue > 100.0f) {
      data.progressValue = 0.0f
    }
    Update.RefreshDom
  }

  def onCheckboxToggle(
    data: State,
    info: CallbackInfo,
    state: AzCheckBoxState
  ): Update = {
    data.checkboxChecked = state.checked != 0
    Update.RefreshDom
  }

  def onListRowClick(
    data: State,
    info: CallbackInfo,
    state: ListViewState,
    row: Long
  ): Update = {
    data.selectedRow = row.toInt
    Update.RefreshDom
  }

  def onListColumnClick(
    data: State,
    info: CallbackInfo,
    state: ListViewState,
    column: Long
  ): Update = {
    data.sortColumn = column.toInt
    Update.RefreshDom
  }

  def onTreeNodeClick(
    data: State,
    info: CallbackInfo,
    node: Long
  ): Update = {
    data.selectedNode = node.toInt
    data.expandedNodes ^= 1 << node
    Update.RefreshDom
  }

  def onTreeNodeToggle(
    data: State,
    info: CallbackInfo,
    node: Long,
    expand: Byte
  ): Update =
    if (node >= 32) {
      Update.DoNothing
    } else {
      val bit = 1 << node
      if (expand != 0) data.expandedNodes |= bit
      else data.expandedNodes &= ~bit
      Update.RefreshDom
    }

  def flag(on: Boolean): Byte = if (on) 1 else 0

  def sortedOrder(column: Int): Seq[Int] =
    Rows.indices.sortBy(row => Rows(row)(column))

  def listRow(row: Int): ListViewRow = {
    val cells = Rows(row).map(Dom.createSpanWithText(_))
    ListViewRow.create(DomVec.of(cells: _*), null)
  }

  def fileList(data: State): Dom = {
    val rows = sortedOrder(data.sortColumn).map(listRow)
    ListView.create(StringVec.of(Columns: _*))
      .withRows(ListViewRowVec.of(rows: _*))
      .withSortedBy(Long.box(data.sortColumn.toLong))
      .withOnRowClick(data, onListRowClick(_, _, _, _))
      .withOnColumnClick(data, onListColumnClick(_, _, _, _))
      .dom()
      .withCss("flex-grow: 1; overflow-y: auto;")
  }

  def treeNode(data: State, index: Int): TreeViewNode = {
    val open = (data.expandedNodes & (1 << index)) != 0
    val chosen = index == data.selectedNode
    TreeViewNode.create(TreeLabels(index))
      .withExpanded(flag(open))
      .withSelected(flag(chosen))
  }

  def fileTree(data: State): Dom = {
    val documents = treeNode(data, 1)
      .withChild(treeNode(data, 2))
      .withChild(treeNode(data, 3))
      .withChild(treeNode(data, 4))
    val downloads = treeNode(data, 5)
      .withChild(treeNode(data, 6))
    val root = treeNode(data, 0)
      .withChild(documents)
      .withChild(downloads)
    TreeView.create(root)
      .withOnNodeClick(data, onTreeNodeClick(_, _, _))
      .withOnNodeToggle(data, onTreeNodeToggle(_, _, _, _))
      .dom()
      .withCss("width: 200px; margin-right: 10px;")
  }

  def browser(data: State): Dom =
    Dom.createDiv()
      .withCss("display: flex; flex-direction: row; " +
        "height: 150px; margin-bottom: 10px;")
      .withChild(fileTree(data))
      .withChild(fileList(data))

  def layout(data: State, info: LayoutCallbackInfo): Dom = {
    val checked = data.checkboxChecked
    val theme = if (checked) UiTheme.Flora else UiTheme.Flat

    val button = Button.create("Click me!")
      .withTheme(theme.value)
      .withOnClick(data, onButtonClick(_, _))
      .dom()

    val checkbox = CheckBox.create(if (checked) 1 else 0)
      .withTheme(theme.value)
      .withOnToggle(data, onCheckboxToggle(_, _, _))
      .dom()

    val progress = ProgressBar.create(data.progressValue)
      .withTheme(theme.value)
      .dom()

    val textInput = TextInput.create()
      .withPlaceholder("Enter text here...")
      .withTheme(theme.value)
      .dom()

    val color = ColorU.create(
      100.toByte,
      150.toByte,
      200.toByte,
      255.toByte)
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

    Dom.createBody()
      .withCss("display:flex;flex-direction:column;" +
        "height:100%;margin:0;padding:0;" +
        "font-family:sans-serif;")
      .withChild(ribbon(data))
      .withChild(content)
  }
}
