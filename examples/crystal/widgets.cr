require "azul"

alias Info = Azul::CallbackInfo
alias Item = Azul::RibbonItem
alias Arrow = Azul::RibbonArrow
alias ListState = Azul::ListViewState
alias Index = LibC::SizeT

SPACED = "margin-bottom:10px;"

FILES = [
  ["report.pdf", "120 KB", "PDF"],
  ["photo.png", "2.4 MB", "Image"],
  ["notes.txt", "4 KB", "Text"],
  ["archive.zip", "88 MB", "Archive"],
  ["slides.key", "12 MB", "Slides"],
  ["budget.numbers", "340 KB", "Sheet"],
  ["logo.svg", "18 KB", "Vector"],
  ["readme.md", "2 KB", "Text"],
]

COLUMNS = %w(Name Size Type)

TREE_LABELS = [
  "Home", "Documents", "report.pdf", "photo.png",
  "notes.txt", "Downloads", "azul-0.2.0.tar.gz",
]

class Showcase
  property progress_value = 25.0
  property checkbox_checked = false
  property active_tab = 0
  property selected_row = 0
  property expanded_nodes = 3_u32
  property selected_node = 2
  property sort_column = 0
end

def small(icon, label) : Item
  button = Azul::RibbonButton.new(icon, label)
  Azul::RibbonItem::SmallButton.new(button)
end

def menu(icon, label) : Item
  button = Azul::RibbonButton.new(icon, label).with_arrow(:menu)
  Azul::RibbonItem::SmallButton.new(button)
end

def large(icon, label, arrow : Arrow) : Item
  button = Azul::RibbonButton.new(icon, label).with_arrow(arrow)
  Azul::RibbonItem::LargeButton.new(button)
end

def big(icon, label) : Item
  large(icon, label, :none)
end

def column(*items : Item) : Item
  Azul::RibbonItem::Column.new(
    Azul::RibbonColumn.new.with_items(items.to_a)
  )
end

def row(*items : Item) : Item
  Azul::RibbonItem::Row.new(
    Azul::RibbonRow.new.with_items(items.to_a)
  )
end

def group(label, *items : Item)
  Azul::RibbonGroup.new(label).with_items(items.to_a)
end

def separator : Item
  Azul::RibbonItem::Separator.new
end

def clipboard_group
  group(
    "Clipboard",
    large("content_paste", "Paste", :split),
    column(
      small("content_cut", "Cut"),
      small("content_copy", "Copy"),
      small("format_paint", "Format Painter")
    )
  )
end

def font_group
  group(
    "Font",
    column(
      row(
        small("text_increase", ""),
        small("text_decrease", ""),
        menu("text_fields", ""),
        small("format_clear", "")
      ),
      row(
        small("format_bold", ""),
        small("format_italic", ""),
        small("format_underlined", ""),
        small("strikethrough_s", ""),
        separator,
        menu("format_color_text", "")
      )
    )
  )
end

def paragraph_group
  group(
    "Paragraph",
    column(
      row(
        menu("format_list_bulleted", ""),
        menu("format_list_numbered", ""),
        separator,
        small("format_indent_decrease", ""),
        small("format_indent_increase", "")
      ),
      row(
        small("format_align_left", ""),
        small("format_align_center", ""),
        small("format_align_right", ""),
        separator,
        menu("format_line_spacing", "")
      )
    )
  )
end

def editing_group
  group(
    "Editing",
    column(
      menu("search", "Find"),
      small("find_replace", "Replace"),
      menu("highlight_alt", "Select")
    )
  )
end

def home_tab
  Azul::RibbonTab.new("HOME")
    .with_group(clipboard_group)
    .with_group(font_group)
    .with_group(paragraph_group)
    .with_group(editing_group)
end

def tables_group
  group("Tables", large("grid_on", "Table", :menu))
end

def illustrations_group
  group(
    "Illustrations",
    big("image", "Pictures"),
    big("insert_chart", "Chart"),
    large("category", "Shapes", :menu)
  )
end

def insert_tab
  Azul::RibbonTab.new("INSERT")
    .with_group(tables_group)
    .with_group(illustrations_group)
end

def views_group
  group(
    "Views",
    big("article", "Read Mode"),
    big("description", "Print Layout"),
    big("public", "Web Layout")
  )
end

def zoom_group
  group(
    "Zoom",
    big("zoom_in", "Zoom"),
    big("fit_screen", "One Page")
  )
end

def view_tab
  Azul::RibbonTab.new("VIEW")
    .with_group(views_group)
    .with_group(zoom_group)
end

def ribbon(data)
  Azul::Ribbon.new([home_tab, insert_tab, view_tab])
    .with_app_button(Azul::RibbonAppButton.new("FILE"))
    .with_active_tab(data.active_tab)
    .with_on_tab_click(
      data,
      ->on_tab_click(Showcase, Info, Index)
    )
    .dom
end

def on_button_click(data, info)
  data.progress_value += 10.0
  data.progress_value = 0.0 if data.progress_value > 100.0
  Azul::Update::RefreshDom
end

def on_checkbox_toggle(data, info, state)
  data.checkbox_checked = state.checked
  Azul::Update::RefreshDom
end

def on_tab_click(data, info, index)
  data.active_tab = index.to_i
  Azul::Update::RefreshDom
end

def on_list_row_click(data, info, state, index)
  data.selected_row = index.to_i
  Azul::Update::RefreshDom
end

def on_list_column_click(data, info, state, index)
  data.sort_column = index.to_i
  Azul::Update::RefreshDom
end

def on_tree_node_click(data, info, node)
  data.selected_node = node.to_i
  data.expanded_nodes ^= bit(node)
  Azul::Update::RefreshDom
end

def on_tree_node_toggle(data, info, node, expand)
  return Azul::Update::DoNothing if node >= 32
  if expand
    data.expanded_nodes |= bit(node)
  else
    data.expanded_nodes &= ~bit(node)
  end
  Azul::Update::RefreshDom
end

def bit(node) : UInt32
  1_u32 << node
end

def sorted_order(column)
  (0...FILES.size).to_a.sort_by { |i| {FILES[i][column], i} }
end

def list_row(index)
  cells = FILES[index].map do |text|
    Azul::Dom.span_with_text(text)
  end
  Azul::ListViewRow.new(cells, nil)
end

def file_list(data)
  rows = sorted_order(data.sort_column).map do |index|
    list_row(index)
  end
  Azul::ListView.new(COLUMNS)
    .with_rows(rows)
    .with_sorted_by(data.sort_column)
    .with_on_row_click(
      data,
      ->on_list_row_click(Showcase, Info, ListState, Index)
    )
    .with_on_column_click(
      data,
      ->on_list_column_click(Showcase, Info, ListState, Index)
    )
    .dom
    .with_css("flex-grow: 1; overflow-y: auto;")
end

def tree_node(data, index)
  open = (data.expanded_nodes & bit(index)) != 0
  Azul::TreeViewNode.new(TREE_LABELS[index])
    .with_expanded(open)
    .with_selected(index == data.selected_node)
end

def file_tree(data)
  documents = tree_node(data, 1)
    .with_child(tree_node(data, 2))
    .with_child(tree_node(data, 3))
    .with_child(tree_node(data, 4))
  downloads = tree_node(data, 5)
    .with_child(tree_node(data, 6))
  root = tree_node(data, 0)
    .with_child(documents)
    .with_child(downloads)
  Azul::TreeView.new(root)
    .with_on_node_click(
      data,
      ->on_tree_node_click(Showcase, Info, Index)
    )
    .with_on_node_toggle(
      data,
      ->on_tree_node_toggle(Showcase, Info, Index, Bool)
    )
    .dom
    .with_css("width: 200px; margin-right: 10px;")
end

def browser(data)
  Azul::Dom.div
    .with_css(
      "display: flex; flex-direction: row; " +
      "height: 150px; margin-bottom: 10px;"
    )
    .with_child(file_tree(data))
    .with_child(file_list(data))
end

def layout(data, info)
  theme = Azul::UiTheme::Flat
  theme = Azul::UiTheme::Flora if data.checkbox_checked

  button = Azul::Button.new("Click me!")
    .with_theme(theme)
    .with_on_click(
      data,
      ->on_button_click(Showcase, Info)
    )
    .dom
    .with_css(SPACED)

  checkbox = Azul::CheckBox.new(data.checkbox_checked)
    .with_theme(theme)
    .with_on_toggle(
      data,
      ->on_checkbox_toggle(Showcase, Info, Azul::CheckBoxState)
    )
    .dom
    .with_css(SPACED)

  progress = Azul::ProgressBar.new(data.progress_value)
    .with_theme(theme)
    .dom
    .with_css(SPACED)

  text_input = Azul::TextInput.new
    .with_placeholder("Enter text here...")
    .with_theme(theme)
    .dom
    .with_css(SPACED)

  color = Azul::ColorU.new(100, 150, 200, 255)
  color_input = Azul::ColorInput.new(color)
    .dom
    .with_css(SPACED)

  number_input = Azul::NumberInput.new(42.0)
    .dom
    .with_css(SPACED)

  content = Azul::Dom.div
    .with_css(
      "flex-grow:1;overflow:auto;padding:20px;" +
      "background:white;"
    )
    .with_child(button)
    .with_child(checkbox)
    .with_child(progress)
    .with_child(text_input)
    .with_child(color_input)
    .with_child(number_input)
    .with_child(browser(data))

  Azul::Dom.body
    .with_css(
      "display:flex;flex-direction:column;height:100%;" +
      "margin:0;padding:0;font-family:sans-serif;"
    )
    .with_child(ribbon(data))
    .with_child(content)
end

window = Azul::WindowCreateOptions.new(
  ->layout(Showcase, Azul::LayoutCallbackInfo)
)
window.window_state.title = "Azul Widgets"
size = window.window_state.size
size.dimensions = Azul::LogicalSize.new(900, 620)
app = Azul::App.new(Showcase.new, Azul::AppConfig.new)
app.run(window)
