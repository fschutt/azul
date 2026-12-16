import Azul

final class WidgetShowcase {
    var progressValue: Float = 25
    var checkboxChecked = false
}

let spacing = "margin-bottom:10px;"
let contentStyle =
    "flex-grow:1;overflow:auto;" +
    "padding:20px;background:white;"
let pageStyle =
    "display:flex;flex-direction:column;" +
    "height:100%;margin:0;padding:0;" +
    "font-family:sans-serif;"

func small(_ icon: String, _ label: String) -> RibbonItem {
    .smallButton(RibbonButton(icon, label: label))
}

func menu(_ icon: String, _ label: String) -> RibbonItem {
    let button = RibbonButton(icon, label: label)
        .withArrow(.menu)
    return .smallButton(button)
}

func large(
    _ icon: String,
    _ label: String,
    _ arrow: RibbonArrow
) -> RibbonItem {
    let button = RibbonButton(icon, label: label)
        .withArrow(arrow)
    return .largeButton(button)
}

func column(_ items: [RibbonItem]) -> RibbonItem {
    .column(RibbonColumn().withItems(items))
}

func row(_ items: [RibbonItem]) -> RibbonItem {
    .row(RibbonRow().withItems(items))
}

func homeTab() -> RibbonTab {
    let clipboard = RibbonGroup("Clipboard")
        .withItem(large("content_paste", "Paste", .split))
        .withItem(column([
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter"),
        ]))

    let font = RibbonGroup("Font").withItem(column([
        row([
            small("text_increase", ""),
            small("text_decrease", ""),
            menu("text_fields", ""),
            small("format_clear", ""),
        ]),
        row([
            small("format_bold", ""),
            small("format_italic", ""),
            small("format_underlined", ""),
            small("strikethrough_s", ""),
            .separator,
            menu("format_color_text", ""),
        ]),
    ]))

    let paragraph = RibbonGroup("Paragraph").withItem(column([
        row([
            menu("format_list_bulleted", ""),
            menu("format_list_numbered", ""),
            .separator,
            small("format_indent_decrease", ""),
            small("format_indent_increase", ""),
        ]),
        row([
            small("format_align_left", ""),
            small("format_align_center", ""),
            small("format_align_right", ""),
            .separator,
            menu("format_line_spacing", ""),
        ]),
    ]))

    let editing = RibbonGroup("Editing").withItem(column([
        menu("search", "Find"),
        small("find_replace", "Replace"),
        menu("highlight_alt", "Select"),
    ]))

    return RibbonTab("HOME")
        .withGroup(clipboard)
        .withGroup(font)
        .withGroup(paragraph)
        .withGroup(editing)
}

func ribbon() -> Dom {
    Ribbon([homeTab()])
        .withAppButton(RibbonAppButton("FILE"))
        .dom()
}

func layout(
    _ data: WidgetShowcase,
    _ info: LayoutCallbackInfo
) -> Dom {
    let theme: UiTheme = data.checkboxChecked ? .flora : .flat

    let button = Button("Click me!")
        .withTheme(theme)
        .withOnClick(data, onClick: onButtonClick)
        .dom()
        .withCss(spacing)

    let checkbox = CheckBox(data.checkboxChecked)
        .withTheme(theme)
        .withOnToggle(data, onToggle: onCheckboxToggle)
        .dom()
        .withCss(spacing)

    let progress = ProgressBar(data.progressValue)
        .withTheme(theme)
        .dom()
        .withCss(spacing)

    let textInput = TextInput()
        .withPlaceholder("Enter text here...")
        .withTheme(theme)
        .dom()
        .withCss(spacing)

    let color = ColorU(r: 100, g: 150, b: 200, a: 255)
    let colorInput = ColorInput(color)
        .dom()
        .withCss(spacing)

    let numberInput = NumberInput(42)
        .dom()
        .withCss(spacing)

    let content = Dom.div()
        .withCss(contentStyle)
        .withChild(button)
        .withChild(checkbox)
        .withChild(progress)
        .withChild(textInput)
        .withChild(colorInput)
        .withChild(numberInput)

    return Dom.body()
        .withCss(pageStyle)
        .withChild(ribbon())
        .withChild(content)
}

func onButtonClick(
    _ data: WidgetShowcase,
    _ info: CallbackInfo
) -> Update {
    data.progressValue += 10
    if data.progressValue > 100 {
        data.progressValue = 0
    }
    return .refreshDom
}

func onCheckboxToggle(
    _ data: WidgetShowcase,
    _ info: CallbackInfo,
    _ state: CheckBoxState
) -> Update {
    data.checkboxChecked = state.checked
    return .refreshDom
}

let window = WindowCreateOptions(layout)
let app = App(WidgetShowcase(), AppConfig())
app.run(window)
