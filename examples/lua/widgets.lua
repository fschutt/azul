local azul = require('azul')
local bit = require('bit')

local Arrow = azul.RibbonArrow

local BODY_STYLE = 'display:flex;flex-direction:column;'
  .. 'height:100%;margin:0;padding:0;font-family:sans-serif;'
local CONTENT_STYLE = 'flex-grow:1;overflow:auto;padding:20px;'
  .. 'background:white;'
local BROWSER_STYLE = 'display:flex;flex-direction:row;'
  .. 'height:150px;margin-bottom:10px;'
local TREE_STYLE = 'width:200px;margin-right:10px;'
local LIST_STYLE = 'flex-grow:1;overflow-y:auto;'
local GAP = 'margin-bottom:10px;'

local COLUMNS = { 'Name', 'Size', 'Type' }
local ROWS = {
  { 'report.pdf', '120 KB', 'PDF' },
  { 'photo.png', '2.4 MB', 'Image' },
  { 'notes.txt', '4 KB', 'Text' },
  { 'archive.zip', '88 MB', 'Archive' },
  { 'slides.key', '12 MB', 'Slides' },
  { 'budget.numbers', '340 KB', 'Sheet' },
  { 'logo.svg', '18 KB', 'Vector' },
  { 'readme.md', '2 KB', 'Text' },
}
local TREE_LABELS = {
  'Home', 'Documents', 'report.pdf', 'photo.png',
  'notes.txt', 'Downloads', 'azul-0.2.0.tar.gz',
}

local function node_bit(index)
  return bit.lshift(1, index)
end

local function is_open(mask, index)
  return bit.band(mask, node_bit(index)) ~= 0
end

local function with_node(mask, index, open)
  if open then
    return bit.bor(mask, node_bit(index))
  end
  return bit.band(mask, bit.bnot(node_bit(index)))
end

local model = {
  active_tab = 0,
  progress_value = 25.0,
  checkbox_checked = false,
  selected_row = 0,
  expanded_nodes = bit.bor(node_bit(0), node_bit(1)),
  selected_node = 2,
  sort_column = 0,
}

local function on_button_click(data, _info)
  data.progress_value = data.progress_value + 10.0
  if data.progress_value > 100.0 then
    data.progress_value = 0.0
  end
  return azul.Update.RefreshDom
end

local function on_checkbox_toggle(data, _info, state)
  data.checkbox_checked = state.checked
  return azul.Update.RefreshDom
end

local function on_tab_click(data, _info, index)
  data.active_tab = index
  return azul.Update.RefreshDom
end

local function on_list_row_click(data, _info, _state, row_index)
  data.selected_row = row_index
  return azul.Update.RefreshDom
end

local function on_list_column_click(
  data, _info, _state, column_index
)
  data.sort_column = column_index
  return azul.Update.RefreshDom
end

local function on_tree_node_click(data, _info, node_index)
  data.selected_node = node_index
  data.expanded_nodes = with_node(
    data.expanded_nodes,
    node_index,
    not is_open(data.expanded_nodes, node_index)
  )
  return azul.Update.RefreshDom
end

local function on_tree_node_toggle(
  data, _info, node_index, expand
)
  if node_index >= 32 then
    return azul.Update.DoNothing
  end
  data.expanded_nodes = with_node(
    data.expanded_nodes, node_index, expand
  )
  return azul.Update.RefreshDom
end

local function small(icon, label)
  return azul.RibbonItem.smallButton(
    azul.RibbonButton.create(icon, label or '')
  )
end

local function menu(icon, label)
  return azul.RibbonItem.smallButton(
    azul.RibbonButton.create(icon, label or '')
      :with_arrow(Arrow.Menu)
  )
end

local function large(icon, label, arrow)
  return azul.RibbonItem.largeButton(
    azul.RibbonButton.create(icon, label):with_arrow(arrow)
  )
end

local function big(icon, label)
  return large(icon, label, Arrow.None)
end

local function stack(items, container)
  for _, item in ipairs(items) do
    container:add_item(item)
  end
  return container
end

local function column(items)
  return azul.RibbonItem.column(
    stack(items, azul.RibbonColumn.create())
  )
end

local function row(items)
  return azul.RibbonItem.row(
    stack(items, azul.RibbonRow.create())
  )
end

local function clipboard_group()
  local paste = large('content_paste', 'Paste', Arrow.Split)
  local edits = column({
    small('content_cut', 'Cut'),
    small('content_copy', 'Copy'),
    small('format_paint', 'Format Painter'),
  })
  return azul.RibbonGroup.create('Clipboard')
    :with_item(paste)
    :with_item(edits)
end

local function font_group()
  local top = row({
    small('text_increase'),
    small('text_decrease'),
    menu('text_fields'),
    small('format_clear'),
  })
  local bottom = row({
    small('format_bold'),
    small('format_italic'),
    small('format_underlined'),
    small('strikethrough_s'),
    azul.RibbonItem.separator(),
    menu('format_color_text'),
  })
  return azul.RibbonGroup.create('Font')
    :with_item(column({ top, bottom }))
end

local function paragraph_group()
  local top = row({
    menu('format_list_bulleted'),
    menu('format_list_numbered'),
    azul.RibbonItem.separator(),
    small('format_indent_decrease'),
    small('format_indent_increase'),
  })
  local bottom = row({
    small('format_align_left'),
    small('format_align_center'),
    small('format_align_right'),
    azul.RibbonItem.separator(),
    menu('format_line_spacing'),
  })
  return azul.RibbonGroup.create('Paragraph')
    :with_item(column({ top, bottom }))
end

local function editing_group()
  return azul.RibbonGroup.create('Editing')
    :with_item(column({
      menu('search', 'Find'),
      small('find_replace', 'Replace'),
      menu('highlight_alt', 'Select'),
    }))
end

local function home_tab()
  return azul.RibbonTab.create('HOME')
    :with_group(clipboard_group())
    :with_group(font_group())
    :with_group(paragraph_group())
    :with_group(editing_group())
end

local function insert_tab()
  local tables = azul.RibbonGroup.create('Tables')
    :with_item(large('grid_on', 'Table', Arrow.Menu))
  local illustrations = azul.RibbonGroup.create('Illustrations')
    :with_item(big('image', 'Pictures'))
    :with_item(big('insert_chart', 'Chart'))
    :with_item(large('category', 'Shapes', Arrow.Menu))
  return azul.RibbonTab.create('INSERT')
    :with_group(tables)
    :with_group(illustrations)
end

local function view_tab()
  local views = azul.RibbonGroup.create('Views')
    :with_item(big('article', 'Read Mode'))
    :with_item(big('description', 'Print Layout'))
    :with_item(big('public', 'Web Layout'))
  local zoom = azul.RibbonGroup.create('Zoom')
    :with_item(big('zoom_in', 'Zoom'))
    :with_item(big('fit_screen', 'One Page'))
  return azul.RibbonTab.create('VIEW')
    :with_group(views)
    :with_group(zoom)
end

local function ribbon(data)
  local tabs = azul.RibbonTabVec.from_list({
    home_tab(),
    insert_tab(),
    view_tab(),
  })
  return azul.Ribbon.create(tabs)
    :with_app_button(azul.RibbonAppButton.create('FILE'))
    :with_active_tab(data.active_tab)
    :with_on_tab_click(data, on_tab_click)
    :dom()
end

local function sorted_order(column)
  local order = {}
  for index = 1, #ROWS do
    order[index] = index
  end
  table.sort(order, function(a, b)
    local left = ROWS[a][column + 1]
    local right = ROWS[b][column + 1]
    if left == right then
      return a < b
    end
    return left < right
  end)
  return order
end

local function file_row(index)
  local cells = {}
  for column, text in ipairs(ROWS[index]) do
    cells[column] = azul.Dom.create_span_with_text(text)
  end
  return azul.ListViewRow.create(
    azul.DomVec.from_list(cells), nil
  )
end

local function file_list(data, sort_column)
  local rows = {}
  for i, index in ipairs(sorted_order(sort_column)) do
    rows[i] = file_row(index)
  end
  return azul.ListView.create(azul.StringVec.from_list(COLUMNS))
    :with_rows(azul.ListViewRowVec.from_list(rows))
    :with_sorted_by(sort_column)
    :with_on_row_click(data, on_list_row_click)
    :with_on_column_click(data, on_list_column_click)
    :dom()
    :with_css(LIST_STYLE)
end

local function tree_node(index, expanded, selected)
  return azul.TreeViewNode.create(TREE_LABELS[index + 1])
    :with_expanded(is_open(expanded, index))
    :with_selected(index == selected)
end

local function file_tree(data, expanded, selected)
  local function node(index)
    return tree_node(index, expanded, selected)
  end
  local documents = node(1)
    :with_child(node(2))
    :with_child(node(3))
    :with_child(node(4))
  local downloads = node(5):with_child(node(6))
  local root = node(0)
    :with_child(documents)
    :with_child(downloads)
  return azul.TreeView.create(root)
    :with_on_node_click(data, on_tree_node_click)
    :with_on_node_toggle(data, on_tree_node_toggle)
    :dom()
    :with_css(TREE_STYLE)
end

local function browser(data)
  local tree = file_tree(
    data, data.expanded_nodes, data.selected_node
  )
  return azul.Dom.create_div()
    :with_css(BROWSER_STYLE)
    :add_child(tree)
    :add_child(file_list(data, data.sort_column))
end

local function layout(data, _info)
  local theme = data.checkbox_checked and azul.UiTheme.Flora
    or azul.UiTheme.Flat

  local button = azul.Button.create('Click me!')
    :with_theme(theme)
    :with_on_click(data, on_button_click)
    :dom()
    :with_css(GAP)

  local checkbox = azul.CheckBox.create(data.checkbox_checked)
    :with_theme(theme)
    :with_on_toggle(data, on_checkbox_toggle)
    :dom()
    :with_css(GAP)

  local progress = azul.ProgressBar.create(data.progress_value)
    :with_theme(theme)
    :dom()
    :with_css(GAP)

  local text_input = azul.TextInput.create()
    :with_placeholder('Enter text here...')
    :with_theme(theme)
    :dom()
    :with_css(GAP)

  local color = azul.ColorU.create(100, 150, 200, 255)
  local color_input = azul.ColorInput.create(color)
    :dom()
    :with_css(GAP)

  local number_input = azul.NumberInput.create(42.0)
    :dom()
    :with_css(GAP)

  local content = azul.Dom.create_div()
    :with_css(CONTENT_STYLE)
    :add_child(button)
    :add_child(checkbox)
    :add_child(progress)
    :add_child(text_input)
    :add_child(color_input)
    :add_child(number_input)
    :add_child(browser(data))

  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(ribbon(data))
    :add_child(content)
end

local window = azul.WindowCreateOptions.create(layout):with({
  window_state = {
    title = 'Azul Widgets',
    size = { dimensions = { width = 900, height = 620 } },
  },
})
local app = azul.App.create(model, azul.AppConfig.create())
app:run(window)
