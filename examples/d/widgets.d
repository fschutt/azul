import azul;

final class Showcase
{
    float progressValue = 25.0;
    bool checkboxChecked;
}

RibbonItem small(string icon, string label)
{
    return RibbonItem.smallButton(RibbonButton(icon, label));
}

RibbonItem menu(string icon, string label)
{
    auto button = RibbonButton(icon, label)
        .withArrow(RibbonArrow.menu);
    return RibbonItem.smallButton(button);
}

RibbonItem large(string icon, string label, RibbonArrow arrow)
{
    auto button = RibbonButton(icon, label).withArrow(arrow);
    return RibbonItem.largeButton(button);
}

RibbonItem column(RibbonItem[] items...)
{
    return RibbonItem.column(RibbonColumn().withItems(items));
}

RibbonItem row(RibbonItem[] items...)
{
    return RibbonItem.row(RibbonRow().withItems(items));
}

RibbonGroup group(string label, RibbonItem[] items...)
{
    return RibbonGroup(label).withItems(items);
}

RibbonGroup clipboardGroup()
{
    return group(
        "Clipboard",
        large("content_paste", "Paste", RibbonArrow.split),
        column(
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter")));
}

RibbonGroup fontGroup()
{
    return group(
        "Font",
        column(
            row(
                small("text_increase", ""),
                small("text_decrease", ""),
                menu("text_fields", ""),
                small("format_clear", "")),
            row(
                small("format_bold", ""),
                small("format_italic", ""),
                small("format_underlined", ""),
                small("strikethrough_s", ""),
                RibbonItem.separator(),
                menu("format_color_text", ""))));
}

RibbonGroup paragraphGroup()
{
    return group(
        "Paragraph",
        column(
            row(
                menu("format_list_bulleted", ""),
                menu("format_list_numbered", ""),
                RibbonItem.separator(),
                small("format_indent_decrease", ""),
                small("format_indent_increase", "")),
            row(
                small("format_align_left", ""),
                small("format_align_center", ""),
                small("format_align_right", ""),
                RibbonItem.separator(),
                menu("format_line_spacing", ""))));
}

RibbonGroup editingGroup()
{
    return group(
        "Editing",
        column(
            menu("search", "Find"),
            small("find_replace", "Replace"),
            menu("highlight_alt", "Select")));
}

RibbonTab homeTab()
{
    return RibbonTab("HOME")
        .withGroup(clipboardGroup())
        .withGroup(fontGroup())
        .withGroup(paragraphGroup())
        .withGroup(editingGroup());
}

Dom ribbon()
{
    return Ribbon([homeTab()])
        .withAppButton(RibbonAppButton("FILE"))
        .dom();
}

Dom spaced(Dom widget)
{
    return widget.withCss("margin-bottom:10px;");
}

Update onButtonClick(Showcase data, CallbackInfo info)
{
    data.progressValue += 10.0;
    if (data.progressValue > 100.0)
        data.progressValue = 0.0;
    return Update.refreshDom;
}

Update onCheckboxToggle(
    Showcase data, CallbackInfo info, CheckBoxState state)
{
    data.checkboxChecked = state.checked;
    return Update.refreshDom;
}

Dom layout(Showcase data, LayoutCallbackInfo info)
{
    auto theme = data.checkboxChecked
        ? UiTheme.flora : UiTheme.flat;

    auto button = Button("Click me!")
        .withTheme(theme)
        .withOnClick(data, &onButtonClick)
        .dom()
        .spaced();

    auto checkbox = CheckBox(data.checkboxChecked)
        .withTheme(theme)
        .withOnToggle(data, &onCheckboxToggle)
        .dom()
        .spaced();

    auto progress = ProgressBar(data.progressValue)
        .withTheme(theme)
        .dom()
        .spaced();

    auto textInput = TextInput()
        .withPlaceholder("Enter text here...")
        .withTheme(theme)
        .dom()
        .spaced();

    auto colorInput = ColorInput(ColorU(100, 150, 200, 255))
        .dom()
        .spaced();

    auto numberInput = NumberInput(42.0)
        .dom()
        .spaced();

    auto content = Dom.div()
        .withCss(
            "flex-grow:1;overflow:auto;padding:20px;" ~
            "background:white;")
        .withChild(button)
        .withChild(checkbox)
        .withChild(progress)
        .withChild(textInput)
        .withChild(colorInput)
        .withChild(numberInput);

    return Dom.body()
        .withCss(
            "display:flex;flex-direction:column;height:100%;" ~
            "margin:0;padding:0;font-family:sans-serif;")
        .withChild(ribbon())
        .withChild(content);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    auto app = App(new Showcase, AppConfig());
    app.run(window);
}
