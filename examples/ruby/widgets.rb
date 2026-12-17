require 'azul'
include Azul

GAP = 'margin-bottom:10px;'
BODY_STYLE = 'display:flex;flex-direction:column;height:100%;' +
  'margin:0;padding:0;font-family:sans-serif;'
CONTENT_STYLE = 'flex-grow:1;overflow:auto;padding:20px;' +
  'background:white;'
BROWSER_STYLE = 'display:flex;flex-direction:row;' +
  'height:150px;margin-bottom:10px;'
TREE_STYLE = 'width:200px;margin-right:10px;'
LIST_STYLE = 'flex-grow:1;overflow-y:auto;'

ROWS = [
  ['report.pdf', '120 KB', 'PDF'],
  ['photo.png', '2.4 MB', 'Image'],
  ['notes.txt', '4 KB', 'Text'],
  ['archive.zip', '88 MB', 'Archive'],
  ['slides.key', '12 MB', 'Slides'],
  ['budget.numbers', '340 KB', 'Sheet'],
  ['logo.svg', '18 KB', 'Vector'],
  ['readme.md', '2 KB', 'Text'],
]

COLUMNS = %w[Name Size Type]

TREE_LABELS = [
  'Home', 'Documents', 'report.pdf', 'photo.png',
  'notes.txt', 'Downloads', 'azul-0.2.0.tar.gz',
]

WidgetShowcase = Struct.new(
  :active_tab, :progress_value, :checkbox_checked,
  :selected_row, :expanded_nodes, :selected_node,
  :sort_column,
  keyword_init: true
)

def sorted_order(sort_column)
  ROWS.each_index.sort_by do |index|
    [ROWS[index][sort_column], index]
  end
end

def small(icon, label = '')
  RibbonItem.small_button(RibbonButton.create(icon, label))
end

def menu(icon, label = '')
  RibbonItem.small_button(
    RibbonButton.create(icon, label)
      .with_arrow(RibbonArrow::Menu)
  )
end

def large(icon, label, arrow)
  RibbonItem.large_button(
    RibbonButton.create(icon, label).with_arrow(arrow)
  )
end

def big(icon, label)
  large(icon, label, RibbonArrow::None)
end

def stack(items, container)
  items.reduce(container) { |box, item| box.with_item(item) }
end

def column(items)
  RibbonItem.column(stack(items, RibbonColumn.create))
end

def row(items)
  RibbonItem.row(stack(items, RibbonRow.create))
end

def clipboard_group
  paste = large('content_paste', 'Paste', RibbonArrow::Split)
  edits = column([
    small('content_cut', 'Cut'),
    small('content_copy', 'Copy'),
    small('format_paint', 'Format Painter'),
  ])
  RibbonGroup.create('Clipboard')
    .with_item(paste)
    .with_item(edits)
end

def font_group
  top = row([
    small('text_increase'),
    small('text_decrease'),
    menu('text_fields'),
    small('format_clear'),
  ])
  bottom = row([
    small('format_bold'),
    small('format_italic'),
    small('format_underlined'),
    small('strikethrough_s'),
    RibbonItem.separator,
    menu('format_color_text'),
  ])
  RibbonGroup.create('Font').with_item(column([top, bottom]))
end

def paragraph_group
  top = row([
    menu('format_list_bulleted'),
    menu('format_list_numbered'),
    RibbonItem.separator,
    small('format_indent_decrease'),
    small('format_indent_increase'),
  ])
  bottom = row([
    small('format_align_left'),
    small('format_align_center'),
    small('format_align_right'),
    RibbonItem.separator,
    menu('format_line_spacing'),
  ])
  RibbonGroup.create('Paragraph')
    .with_item(column([top, bottom]))
end

def editing_group
  RibbonGroup.create('Editing').with_item(column([
    menu('search', 'Find'),
    small('find_replace', 'Replace'),
    menu('highlight_alt', 'Select'),
  ]))
end

def home_tab
  RibbonTab.create('HOME')
    .with_group(clipboard_group)
    .with_group(font_group)
    .with_group(paragraph_group)
    .with_group(editing_group)
end

def insert_tab
  tables = RibbonGroup.create('Tables')
    .with_item(large('grid_on', 'Table', RibbonArrow::Menu))
  illustrations = RibbonGroup.create('Illustrations')
    .with_item(big('image', 'Pictures'))
    .with_item(big('insert_chart', 'Chart'))
    .with_item(large('category', 'Shapes', RibbonArrow::Menu))
  RibbonTab.create('INSERT')
    .with_group(tables)
    .with_group(illustrations)
end

def view_tab
  views = RibbonGroup.create('Views')
    .with_item(big('article', 'Read Mode'))
    .with_item(big('description', 'Print Layout'))
    .with_item(big('public', 'Web Layout'))
  zoom = RibbonGroup.create('Zoom')
    .with_item(big('zoom_in', 'Zoom'))
    .with_item(big('fit_screen', 'One Page'))
  RibbonTab.create('VIEW')
    .with_group(views)
    .with_group(zoom)
end

def ribbon(model)
  tabs = RibbonTabVec.from_list(
    [home_tab, insert_tab, view_tab]
  )
  Ribbon.create(tabs)
    .with_app_button(RibbonAppButton.create('FILE'))
    .with_active_tab(model.active_tab)
    .on_tab_click(model, method(:on_tab_click))
    .dom
end

def list_row(index)
  cells = ROWS[index].map do |text|
    Dom.create_span_with_text(text)
  end
  ListViewRow.create(DomVec.from_list(cells), nil)
end

def file_list(model)
  rows = sorted_order(model.sort_column).map do |index|
    list_row(index)
  end
  ListView.create(StringVec.from_list(COLUMNS))
    .with_rows(ListViewRowVec.from_list(rows))
    .with_sorted_by(model.sort_column)
    .on_row_click(model, method(:on_list_row_click))
    .on_column_click(model, method(:on_list_column_click))
    .dom
    .with_css(LIST_STYLE)
end

def tree_node(model, index)
  TreeViewNode.create(TREE_LABELS[index])
    .with_expanded(model.expanded_nodes[index] == 1)
    .with_selected(index == model.selected_node)
end

def with_children(node, children)
  children.reduce(node) do |parent, child|
    parent.with_child(child)
  end
end

def file_tree(model)
  nodes = TREE_LABELS.each_index.map do |index|
    tree_node(model, index)
  end
  documents = with_children(nodes[1], nodes[2..4])
  downloads = with_children(nodes[5], nodes[6..])
  root = with_children(nodes[0], [documents, downloads])
  TreeView.create(root)
    .on_node_click(model, method(:on_tree_node_click))
    .on_node_toggle(model, method(:on_tree_node_toggle))
    .dom
    .with_css(TREE_STYLE)
end

def browser(model)
  Dom.create_div
    .with_css(BROWSER_STYLE)
    .with_child(file_tree(model))
    .with_child(file_list(model))
end

def on_tab_click(model, _info, index)
  return Update::DoNothing if model.nil?

  model.active_tab = index
  Update::RefreshDom
end

def on_button_click(model, _info)
  return Update::DoNothing if model.nil?

  model.progress_value += 10.0
  model.progress_value = 0.0 if model.progress_value > 100.0
  Update::RefreshDom
end

def on_list_row_click(model, _info, _state, row_index)
  return Update::DoNothing if model.nil?

  model.selected_row = row_index
  Update::RefreshDom
end

def on_list_column_click(model, _info, _state, column_index)
  return Update::DoNothing if model.nil?

  model.sort_column = column_index
  Update::RefreshDom
end

def on_tree_node_click(model, _info, node_index)
  return Update::DoNothing if model.nil?

  model.selected_node = node_index
  model.expanded_nodes ^= 1 << node_index
  Update::RefreshDom
end

def on_tree_node_toggle(model, _info, node_index, expand)
  return Update::DoNothing if model.nil? || node_index >= 32

  if expand
    model.expanded_nodes |= 1 << node_index
  else
    model.expanded_nodes &= ~(1 << node_index)
  end
  Update::RefreshDom
end

def on_checkbox_toggle(model, _info, state)
  return Update::DoNothing if model.nil?

  model.checkbox_checked = state.checked
  Update::RefreshDom
end

def layout(model, _info)
  return Dom.create_body if model.nil?

  checked = model.checkbox_checked
  theme = checked ? UiTheme::Flora : UiTheme::Flat

  button = Button.create('Click me!')
    .with_theme(theme)
    .on_click(model, method(:on_button_click))
    .dom
    .with_css(GAP)

  checkbox = CheckBox.create(checked)
    .with_theme(theme)
    .on_toggle(model, method(:on_checkbox_toggle))
    .dom
    .with_css(GAP)

  progress = ProgressBar.create(model.progress_value)
    .with_theme(theme)
    .dom
    .with_css(GAP)

  text_input = TextInput.create
    .with_placeholder('Enter text here...')
    .with_theme(theme)
    .dom
    .with_css(GAP)

  color = ColorU.create(100, 150, 200, 255)
  color_input = ColorInput.create(color)
    .dom
    .with_css(GAP)

  number_input = NumberInput.create(42.0)
    .dom
    .with_css(GAP)

  content = Dom.create_div
    .with_css(CONTENT_STYLE)
    .with_child(button)
    .with_child(checkbox)
    .with_child(progress)
    .with_child(text_input)
    .with_child(color_input)
    .with_child(number_input)
    .with_child(browser(model))

  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(ribbon(model))
    .with_child(content)
end

WINDOW_STATE = {
  title: 'Azul Widgets',
  size: { dimensions: { width: 900, height: 620 } },
}

model = WidgetShowcase.new(
  active_tab: 0,
  progress_value: 25.0,
  checkbox_checked: false,
  selected_row: 0,
  expanded_nodes: (1 << 0) | (1 << 1),
  selected_node: 2,
  sort_column: 0
)
data = RefAny.wrap(model)
window = WindowCreateOptions
  .create_with_layout(method(:layout))
  .with(window_state: WINDOW_STATE)
app = App.create(data, AppConfig.create)
app.run(window)
