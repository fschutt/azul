from azul import *

GAP = "margin-bottom:10px;"

ROWS = [
    ("report.pdf", "120 KB", "PDF"),
    ("photo.png", "2.4 MB", "Image"),
    ("notes.txt", "4 KB", "Text"),
    ("archive.zip", "88 MB", "Archive"),
    ("slides.key", "12 MB", "Slides"),
    ("budget.numbers", "340 KB", "Sheet"),
    ("logo.svg", "18 KB", "Vector"),
    ("readme.md", "2 KB", "Text"),
]

COLUMNS = ["Name", "Size", "Type"]

TREE_LABELS = [
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz",
]

class WidgetShowcase:
    def __init__(self):
        self.enable_padding = True
        self.active_tab = 0
        self.progress_value = 25.0
        self.checkbox_checked = False
        self.text_input = ""
        self.selected_row = 0
        self.expanded_nodes = (1 << 0) | (1 << 1)
        self.selected_node = 2
        self.sort_column = 0

def sorted_order(column):
    return sorted(
        range(len(ROWS)),
        key=lambda index: ROWS[index][column],
    )

def small(icon, label):
    return RibbonItem.SmallButton(
        RibbonButton.create(icon, label)
    )

def menu(icon, label):
    return RibbonItem.SmallButton(
        RibbonButton.create(icon, label)
        .with_arrow(RibbonArrow.Menu)
    )

def large(icon, label, arrow):
    return RibbonItem.LargeButton(
        RibbonButton.create(icon, label).with_arrow(arrow)
    )

def big(icon, label):
    return large(icon, label, RibbonArrow.None_)

def stack(items, container):
    for item in items:
        container = container.with_item(item)
    return container

def column(items):
    return RibbonItem.Column(
        stack(items, RibbonColumn.create())
    )

def row(items):
    return RibbonItem.Row(
        stack(items, RibbonRow.create())
    )

def clipboard_group():
    paste = large("content_paste", "Paste", RibbonArrow.Split)
    edits = column([
        small("content_cut", "Cut"),
        small("content_copy", "Copy"),
        small("format_paint", "Format Painter"),
    ])
    return (
        RibbonGroup.create("Clipboard")
        .with_item(paste)
        .with_item(edits)
    )

def font_group():
    top = row([
        small("text_increase", ""),
        small("text_decrease", ""),
        menu("text_fields", ""),
        small("format_clear", ""),
    ])
    bottom = row([
        small("format_bold", ""),
        small("format_italic", ""),
        small("format_underlined", ""),
        small("strikethrough_s", ""),
        RibbonItem.Separator(),
        menu("format_color_text", ""),
    ])
    return RibbonGroup.create("Font").with_item(
        column([top, bottom])
    )

def paragraph_group():
    top = row([
        menu("format_list_bulleted", ""),
        menu("format_list_numbered", ""),
        RibbonItem.Separator(),
        small("format_indent_decrease", ""),
        small("format_indent_increase", ""),
    ])
    bottom = row([
        small("format_align_left", ""),
        small("format_align_center", ""),
        small("format_align_right", ""),
        RibbonItem.Separator(),
        menu("format_line_spacing", ""),
    ])
    return RibbonGroup.create("Paragraph").with_item(
        column([top, bottom])
    )

def editing_group():
    return RibbonGroup.create("Editing").with_item(column([
        menu("search", "Find"),
        small("find_replace", "Replace"),
        menu("highlight_alt", "Select"),
    ]))

def home_tab():
    return (
        RibbonTab.create("HOME")
        .with_group(clipboard_group())
        .with_group(font_group())
        .with_group(paragraph_group())
        .with_group(editing_group())
    )

def insert_tab():
    tables = RibbonGroup.create("Tables").with_item(
        large("grid_on", "Table", RibbonArrow.Menu)
    )
    illustrations = (
        RibbonGroup.create("Illustrations")
        .with_item(big("image", "Pictures"))
        .with_item(big("insert_chart", "Chart"))
        .with_item(
            large("category", "Shapes", RibbonArrow.Menu)
        )
    )
    return (
        RibbonTab.create("INSERT")
        .with_group(tables)
        .with_group(illustrations)
    )

def view_tab():
    views = (
        RibbonGroup.create("Views")
        .with_item(big("article", "Read Mode"))
        .with_item(big("description", "Print Layout"))
        .with_item(big("public", "Web Layout"))
    )
    zoom = (
        RibbonGroup.create("Zoom")
        .with_item(big("zoom_in", "Zoom"))
        .with_item(big("fit_screen", "One Page"))
    )
    return (
        RibbonTab.create("VIEW")
        .with_group(views)
        .with_group(zoom)
    )

def ribbon(data):
    return (
        Ribbon.create([home_tab(), insert_tab(), view_tab()])
        .with_app_button(RibbonAppButton.create("FILE"))
        .with_active_tab(data.active_tab)
        .with_on_tab_click(data, on_tab_click)
        .dom()
    )

def list_row(index):
    cells = [
        Dom.create_span_with_text(text) for text in ROWS[index]
    ]
    return ListViewRow.create(cells, None)

def file_list(data):
    rows = [
        list_row(index)
        for index in sorted_order(data.sort_column)
    ]
    return (
        ListView.create(COLUMNS)
        .with_rows(rows)
        .with_sorted_by(data.sort_column)
        .with_on_row_click(data, on_list_row_click)
        .with_on_column_click(data, on_list_column_click)
        .dom()
        .with_css("flex-grow:1;overflow-y:auto;")
    )

def tree_node(data, index):
    opened = (data.expanded_nodes >> index) & 1 == 1
    return (
        TreeViewNode.create(TREE_LABELS[index])
        .with_expanded(opened)
        .with_selected(index == data.selected_node)
    )

def with_children(node, children):
    for child in children:
        node = node.with_child(child)
    return node

def file_tree(data):
    nodes = [
        tree_node(data, index)
        for index in range(len(TREE_LABELS))
    ]
    documents = with_children(nodes[1], nodes[2:5])
    downloads = with_children(nodes[5], nodes[6:])
    root = with_children(nodes[0], [documents, downloads])
    return (
        TreeView.create(root)
        .with_on_node_click(data, on_tree_node_click)
        .with_on_node_toggle(data, on_tree_node_toggle)
        .dom()
        .with_css("width:200px;margin-right:10px;")
    )

def browser(data):
    return (
        Dom.create_div()
        .with_css(
            "display:flex;flex-direction:row;"
            "height:150px;margin-bottom:10px;"
        )
        .with_child(file_tree(data))
        .with_child(file_list(data))
    )

def layout(data, info):
    if data.checkbox_checked:
        theme = UiTheme.Flora
    else:
        theme = UiTheme.Flat

    button = (
        Button.create("Click me!")
        .with_theme(theme)
        .with_on_click(data, on_button_click)
        .dom()
        .with_css(GAP)
    )

    checkbox = (
        CheckBox.create(data.checkbox_checked)
        .with_theme(theme)
        .with_on_toggle(data, on_checkbox_toggle)
        .dom()
        .with_css(GAP)
    )

    progress = (
        ProgressBar.create(data.progress_value)
        .with_theme(theme)
        .dom()
        .with_css(GAP)
    )

    text_input = (
        TextInput.create()
        .with_placeholder("Enter text here...")
        .with_theme(theme)
        .dom()
        .with_css(GAP)
    )

    color_input = (
        ColorInput.create(ColorU.create(100, 150, 200, 255))
        .dom()
        .with_css(GAP)
    )

    number_input = (
        NumberInput.create(42.0)
        .dom()
        .with_css(GAP)
    )

    content = (
        Dom.create_div()
        .with_css(
            "flex-grow:1;overflow:auto;padding:20px;"
            "background:white;"
        )
        .with_child(button)
        .with_child(checkbox)
        .with_child(progress)
        .with_child(text_input)
        .with_child(color_input)
        .with_child(number_input)
        .with_child(browser(data))
    )

    return (
        Dom.create_body()
        .with_css(
            "display:flex;flex-direction:column;height:100%;"
            "margin:0;padding:0;font-family:sans-serif;"
        )
        .with_child(ribbon(data))
        .with_child(content)
    )

def on_tab_click(data, info, index):
    data.active_tab = index
    return Update.RefreshDom

def on_button_click(data, info):
    data.progress_value += 10.0
    if data.progress_value > 100.0:
        data.progress_value = 0.0
    return Update.RefreshDom

def on_list_row_click(data, info, state, row_index):
    data.selected_row = row_index
    return Update.RefreshDom

def on_list_column_click(data, info, state, column_index):
    data.sort_column = column_index
    return Update.RefreshDom

def on_tree_node_click(data, info, node_index):
    data.selected_node = node_index
    data.expanded_nodes ^= 1 << node_index
    return Update.RefreshDom

def on_tree_node_toggle(data, info, node_index, expand):
    if node_index >= 32:
        return Update.DoNothing
    if expand:
        data.expanded_nodes |= 1 << node_index
    else:
        data.expanded_nodes &= ~(1 << node_index)
    return Update.RefreshDom

def on_checkbox_toggle(data, info, state):
    data.checkbox_checked = state.checked
    return Update.RefreshDom

def window_options():
    window = WindowCreateOptions.create(layout)
    state = window.window_state
    state.title = "Azul Widgets"
    size = state.size
    dimensions = size.dimensions
    dimensions.width = 900.0
    dimensions.height = 620.0
    size.dimensions = dimensions
    state.size = size
    window.window_state = state
    return window

model = WidgetShowcase()
app = App.create(model, AppConfig.create())
app.run(window_options())
