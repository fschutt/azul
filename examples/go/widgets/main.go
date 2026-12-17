package main

import (
	"slices"
	"strings"

	azul "azul.rs/ui/go"
)

const (
	spacingStyle = "margin-bottom:10px;"
	contentStyle = "flex-grow:1;overflow:auto;" +
		"padding:20px;background:white;"
	pageStyle = "display:flex;flex-direction:column;" +
		"height:100%;margin:0;padding:0;" +
		"font-family:sans-serif;"
	browserStyle = "display:flex;flex-direction:row;" +
		"height:150px;margin-bottom:10px;"
	treeStyle = "width:200px;margin-right:10px;"
	listStyle = "flex-grow:1;overflow-y:auto;"
)

var fileRows = [][]string{
	{"report.pdf", "120 KB", "PDF"},
	{"photo.png", "2.4 MB", "Image"},
	{"notes.txt", "4 KB", "Text"},
	{"archive.zip", "88 MB", "Archive"},
	{"slides.key", "12 MB", "Slides"},
	{"budget.numbers", "340 KB", "Sheet"},
	{"logo.svg", "18 KB", "Vector"},
	{"readme.md", "2 KB", "Text"},
}

var columnNames = []string{"Name", "Size", "Type"}

var treeLabels = []string{
	"Home", "Documents", "report.pdf", "photo.png",
	"notes.txt", "Downloads", "azul-0.2.0.tar.gz",
}

type widgetShowcase struct {
	activeTab       uintptr
	progressValue   float32
	checkboxChecked bool
	selectedRow     uint
	expandedNodes   uint32
	selectedNode    uint
	sortColumn      uint
}

func sortedOrder(column uint) []int {
	order := make([]int, len(fileRows))
	for i := range order {
		order[i] = i
	}
	slices.SortStableFunc(order, func(a, b int) int {
		return strings.Compare(
			fileRows[a][column],
			fileRows[b][column],
		)
	})
	return order
}

func ribbonButton(icon, label string) *azul.RibbonButton {
	return azul.RibbonButtonCreate(
		azul.Str(icon),
		azul.Str(label),
	)
}

func small(icon, label string) azul.RibbonItem {
	button := ribbonButton(icon, label)
	return azul.AzRibbonItem_SmallButton(button.Raw())
}

func menu(icon, label string) azul.RibbonItem {
	button := ribbonButton(icon, label).
		WithArrow(azul.RibbonArrow_Menu)
	return azul.AzRibbonItem_SmallButton(button.Raw())
}

func large(
	icon, label string,
	arrow azul.RibbonArrow,
) azul.RibbonItem {
	button := ribbonButton(icon, label).WithArrow(arrow)
	return azul.AzRibbonItem_LargeButton(button.Raw())
}

func big(icon, label string) azul.RibbonItem {
	return large(icon, label, azul.RibbonArrow_None)
}

func bigMenu(icon, label string) azul.RibbonItem {
	return large(icon, label, azul.RibbonArrow_Menu)
}

func column(items ...azul.RibbonItem) azul.RibbonItem {
	column := azul.RibbonColumnCreate()
	for _, item := range items {
		column.AddItem(item)
	}
	return azul.AzRibbonItem_Column(column.Raw())
}

func row(items ...azul.RibbonItem) azul.RibbonItem {
	row := azul.RibbonRowCreate()
	for _, item := range items {
		row.AddItem(item)
	}
	return azul.AzRibbonItem_Row(row.Raw())
}

func group(name string) *azul.RibbonGroup {
	return azul.RibbonGroupCreate(azul.Str(name))
}

func homeTab() *azul.RibbonTab {
	paste := large(
		"content_paste",
		"Paste",
		azul.RibbonArrow_Split,
	)
	clipboard := group("Clipboard").
		WithItem(paste).
		WithItem(column(
			small("content_cut", "Cut"),
			small("content_copy", "Copy"),
			small("format_paint", "Format Painter"),
		))

	font := group("Font").
		WithItem(column(
			row(
				small("text_increase", ""),
				small("text_decrease", ""),
				menu("text_fields", ""),
				small("format_clear", ""),
			),
			row(
				small("format_bold", ""),
				small("format_italic", ""),
				small("format_underlined", ""),
				small("strikethrough_s", ""),
				azul.AzRibbonItem_Separator(),
				menu("format_color_text", ""),
			),
		))

	paragraph := group("Paragraph").
		WithItem(column(
			row(
				menu("format_list_bulleted", ""),
				menu("format_list_numbered", ""),
				azul.AzRibbonItem_Separator(),
				small("format_indent_decrease", ""),
				small("format_indent_increase", ""),
			),
			row(
				small("format_align_left", ""),
				small("format_align_center", ""),
				small("format_align_right", ""),
				azul.AzRibbonItem_Separator(),
				menu("format_line_spacing", ""),
			),
		))

	editing := group("Editing").
		WithItem(column(
			menu("search", "Find"),
			small("find_replace", "Replace"),
			menu("highlight_alt", "Select"),
		))

	return azul.RibbonTabCreate(azul.Str("HOME")).
		WithGroup(clipboard).
		WithGroup(font).
		WithGroup(paragraph).
		WithGroup(editing)
}

func insertTab() *azul.RibbonTab {
	tables := group("Tables").
		WithItem(bigMenu("grid_on", "Table"))

	illustrations := group("Illustrations").
		WithItem(big("image", "Pictures")).
		WithItem(big("insert_chart", "Chart")).
		WithItem(bigMenu("category", "Shapes"))

	return azul.RibbonTabCreate(azul.Str("INSERT")).
		WithGroup(tables).
		WithGroup(illustrations)
}

func viewTab() *azul.RibbonTab {
	views := group("Views").
		WithItem(big("article", "Read Mode")).
		WithItem(big("description", "Print Layout")).
		WithItem(big("public", "Web Layout"))

	zoom := group("Zoom").
		WithItem(big("zoom_in", "Zoom")).
		WithItem(big("fit_screen", "One Page"))

	return azul.RibbonTabCreate(azul.Str("VIEW")).
		WithGroup(views).
		WithGroup(zoom)
}

func ribbon(model *widgetShowcase) *azul.Dom {
	tabs := azul.RibbonTabVecFromList([]*azul.RibbonTab{
		homeTab(),
		insertTab(),
		viewTab(),
	})
	file := azul.RibbonAppButtonCreate(azul.Str("FILE"))
	return azul.RibbonCreate(tabs).
		WithAppButton(file).
		WithActiveTab(model.activeTab).
		WithOnTabClick(model, azul.Bind3(onTabClick)).
		Dom()
}

func listRow(index int) *azul.ListViewRow {
	texts := fileRows[index]
	cells := make([]*azul.Dom, 0, len(texts))
	for _, text := range texts {
		span := azul.DomCreateSpanWithText(azul.Str(text))
		cells = append(cells, span)
	}
	return azul.ListViewRowCreate(
		azul.DomVecFromList(cells),
		nil,
	)
}

func fileList(model *widgetShowcase) *azul.Dom {
	var rows []*azul.ListViewRow
	for _, index := range sortedOrder(model.sortColumn) {
		rows = append(rows, listRow(index))
	}
	columns := azul.StringVecFromList(columnNames)
	sorted := uintptr(model.sortColumn)
	return azul.ListViewCreate(columns).
		WithRows(azul.ListViewRowVecFromList(rows)).
		WithSortedBy(&sorted).
		WithOnRowClick(model, azul.Bind4(onListRowClick)).
		WithOnColumnClick(model, azul.Bind4(onListColumnClick)).
		Dom().
		WithCss(azul.Str(listStyle))
}

func treeNode(
	model *widgetShowcase,
	index uint,
) *azul.TreeViewNode {
	open := model.expandedNodes&(1<<index) != 0
	return azul.TreeViewNodeCreate(azul.Str(treeLabels[index])).
		WithExpanded(open).
		WithSelected(index == model.selectedNode)
}

func withChildren(
	parent *azul.TreeViewNode,
	children ...*azul.TreeViewNode,
) *azul.TreeViewNode {
	for _, child := range children {
		parent = parent.WithChild(child)
	}
	return parent
}

func fileTree(model *widgetShowcase) *azul.Dom {
	nodes := make([]*azul.TreeViewNode, len(treeLabels))
	for i := range nodes {
		nodes[i] = treeNode(model, uint(i))
	}
	documents := withChildren(nodes[1], nodes[2:5]...)
	downloads := withChildren(nodes[5], nodes[6])
	root := withChildren(nodes[0], documents, downloads)
	return azul.TreeViewCreate(root).
		WithOnNodeClick(model, azul.Bind3(onTreeNodeClick)).
		WithOnNodeToggle(model, azul.Bind4(onTreeNodeToggle)).
		Dom().
		WithCss(azul.Str(treeStyle))
}

func browser(model *widgetShowcase) *azul.Dom {
	return azul.DomCreateDiv().
		WithCss(azul.Str(browserStyle)).
		WithChild(fileTree(model)).
		WithChild(fileList(model))
}

func spaced(dom *azul.Dom) *azul.Dom {
	return dom.WithCss(azul.Str(spacingStyle))
}

func layout(
	model *widgetShowcase,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	theme := azul.UiTheme_Flat
	if model.checkboxChecked {
		theme = azul.UiTheme_Flora
	}

	button := azul.ButtonCreate(azul.Str("Click me!")).
		WithTheme(theme)
	button.OnClick(model, azul.Bind(onButtonClick))

	checkbox := azul.CheckBoxCreate(model.checkboxChecked).
		WithTheme(theme)
	checkbox.OnToggle(model, azul.Bind3(onCheckboxToggle))

	progress := azul.ProgressBarCreate(model.progressValue).
		WithTheme(theme)

	textInput := azul.TextInputCreate().
		WithPlaceholder(azul.Str("Enter text here...")).
		WithTheme(theme)

	color := azul.ColorUCreate(100, 150, 200, 255)
	colorInput := azul.ColorInputCreate(color)
	numberInput := azul.NumberInputCreate(42)

	content := azul.DomCreateDiv().
		WithCss(azul.Str(contentStyle)).
		WithChild(spaced(button.Dom())).
		WithChild(spaced(checkbox.Dom())).
		WithChild(spaced(progress.Dom())).
		WithChild(spaced(textInput.Dom())).
		WithChild(spaced(colorInput.Dom())).
		WithChild(spaced(numberInput.Dom())).
		WithChild(browser(model))

	return azul.DomCreateBody().
		WithCss(azul.Str(pageStyle)).
		WithChild(ribbon(model)).
		WithChild(content)
}

func onTabClick(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	index uint,
) azul.Update {
	model.activeTab = uintptr(index)
	return azul.Update_RefreshDom
}

func onListRowClick(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	_ *azul.ListViewState,
	row uint,
) azul.Update {
	model.selectedRow = row
	return azul.Update_RefreshDom
}

func onListColumnClick(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	_ *azul.ListViewState,
	column uint,
) azul.Update {
	model.sortColumn = column
	return azul.Update_RefreshDom
}

func onTreeNodeClick(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	node uint,
) azul.Update {
	model.selectedNode = node
	model.expandedNodes ^= 1 << node
	return azul.Update_RefreshDom
}

func onTreeNodeToggle(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	node uint,
	expand bool,
) azul.Update {
	if node >= 32 {
		return azul.Update_DoNothing
	}
	if expand {
		model.expandedNodes |= 1 << node
	} else {
		model.expandedNodes &^= 1 << node
	}
	return azul.Update_RefreshDom
}

func onButtonClick(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
) azul.Update {
	model.progressValue += 10
	if model.progressValue > 100 {
		model.progressValue = 0
	}
	return azul.Update_RefreshDom
}

func onCheckboxToggle(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	state *azul.CheckBoxState,
) azul.Update {
	model.checkboxChecked = state.Checked()
	return azul.Update_RefreshDom
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	model := &widgetShowcase{
		progressValue: 25,
		expandedNodes: 1<<0 | 1<<1,
		selectedNode:  2,
	}
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	windowState := window.WindowState()
	windowState.SetTitle("Azul Widgets")
	size := windowState.Size()
	size.Dimensions.Width = 900
	size.Dimensions.Height = 620
	windowState.SetSize(size)

	app := azul.AppCreate(model, azul.AppConfigCreate())
	app.Run(window)
}
