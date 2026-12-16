local azul = require('azul')

local Arrow = azul.RibbonArrow

local BODY_STYLE = 'display:flex;flex-direction:column;'
  .. 'height:100%;margin:0;padding:0;font-family:sans-serif;'
local CONTENT_STYLE = 'flex-grow:1;overflow:auto;padding:20px;'
  .. 'background:white;'
local GAP = 'margin-bottom:10px;'

local model = {
  active_tab = 0,
  progress_value = 25.0,
  checkbox_checked = false,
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

local function ribbon(data)
  local tabs = azul.RibbonTabVec.from_list({ home_tab() })
  return azul.Ribbon.create(tabs)
    :with_app_button(azul.RibbonAppButton.create('FILE'))
    :with_active_tab(data.active_tab)
    :dom()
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

  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(ribbon(data))
    :add_child(content)
end

local window = azul.WindowCreateOptions.create(layout)
local app = azul.App.create(model, azul.AppConfig.create())
app:run(window)
