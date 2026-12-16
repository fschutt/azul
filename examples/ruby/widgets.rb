require 'azul'
include Azul

GAP = 'margin-bottom:10px;'
BODY_STYLE = 'display:flex;flex-direction:column;height:100%;' +
  'margin:0;padding:0;font-family:sans-serif;'
CONTENT_STYLE = 'flex-grow:1;overflow:auto;padding:20px;' +
  'background:white;'

WidgetShowcase = Struct.new(
  :active_tab, :progress_value, :checkbox_checked
)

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

def ribbon(model)
  tabs = RibbonTabVec.from_list([home_tab])
  Ribbon.create(tabs)
    .with_app_button(RibbonAppButton.create('FILE'))
    .with_active_tab(model.active_tab)
    .dom
end

def on_button_click(model, _info)
  return Update::DoNothing if model.nil?

  model.progress_value += 10.0
  model.progress_value = 0.0 if model.progress_value > 100.0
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

  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(ribbon(model))
    .with_child(content)
end

model = WidgetShowcase.new(0, 25.0, false)
data = RefAny.wrap(model)
window = WindowCreateOptions.create_with_layout(method(:layout))
app = App.create(data, AppConfig.create)
app.run(window)
