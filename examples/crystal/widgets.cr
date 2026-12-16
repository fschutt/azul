require "azul"

alias Info = Azul::CallbackInfo
alias Item = Azul::RibbonItem
alias Arrow = Azul::RibbonArrow

SPACED = "margin-bottom:10px;"

class Showcase
  property progress_value = 25.0
  property checkbox_checked = false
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

def ribbon
  Azul::Ribbon.new([home_tab])
    .with_app_button(Azul::RibbonAppButton.new("FILE"))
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

  Azul::Dom.body
    .with_css(
      "display:flex;flex-direction:column;height:100%;" +
      "margin:0;padding:0;font-family:sans-serif;"
    )
    .with_child(ribbon)
    .with_child(content)
end

window = Azul::WindowCreateOptions.new(
  ->layout(Showcase, Azul::LayoutCallbackInfo)
)
app = Azul::App.new(Showcase.new, Azul::AppConfig.new)
app.run(window)
