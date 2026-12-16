package com.azul.widgets

import com.azul.*

class State {
    var activeTab = 0L
    var progressValue = 25.0f
    var checkboxChecked = false
}

fun small(icon: String, label: String) =
    RibbonItemHelpers.smallButton(
        RibbonButton.create(icon, label))

fun menu(icon: String, label: String) =
    RibbonItemHelpers.smallButton(
        RibbonButton.create(icon, label)
            .withArrow(RibbonArrow.Menu.value))

fun large(icon: String, label: String, arrow: RibbonArrow) =
    RibbonItemHelpers.largeButton(
        RibbonButton.create(icon, label)
            .withArrow(arrow.value))

fun column(vararg items: AzRibbonItem.ByValue) =
    RibbonItemHelpers.column(RibbonColumn.create().apply {
        items.forEach { addItem(it) }
    })

fun row(vararg items: AzRibbonItem.ByValue) =
    RibbonItemHelpers.row(RibbonRow.create().apply {
        items.forEach { addItem(it) }
    })

fun homeTab(): RibbonTab {
    val paste = large(
        "content_paste", "Paste", RibbonArrow.Split)
    val clipboard = RibbonGroup.create("Clipboard")
        .withItem(paste)
        .withItem(column(
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter")))

    val fontTop = row(
        small("text_increase", ""),
        small("text_decrease", ""),
        menu("text_fields", ""),
        small("format_clear", ""))
    val fontBottom = row(
        small("format_bold", ""),
        small("format_italic", ""),
        small("format_underlined", ""),
        small("strikethrough_s", ""),
        RibbonItemHelpers.separator(),
        menu("format_color_text", ""))
    val font = RibbonGroup.create("Font")
        .withItem(column(fontTop, fontBottom))

    val paragraphTop = row(
        menu("format_list_bulleted", ""),
        menu("format_list_numbered", ""),
        RibbonItemHelpers.separator(),
        small("format_indent_decrease", ""),
        small("format_indent_increase", ""))
    val paragraphBottom = row(
        small("format_align_left", ""),
        small("format_align_center", ""),
        small("format_align_right", ""),
        RibbonItemHelpers.separator(),
        menu("format_line_spacing", ""))
    val paragraph = RibbonGroup.create("Paragraph")
        .withItem(column(paragraphTop, paragraphBottom))

    val editing = RibbonGroup.create("Editing")
        .withItem(column(
            menu("search", "Find"),
            small("find_replace", "Replace"),
            menu("highlight_alt", "Select")))

    return RibbonTab.create("HOME")
        .withGroup(clipboard)
        .withGroup(font)
        .withGroup(paragraph)
        .withGroup(editing)
}

fun ribbon(data: State): Dom {
    val tabs = RibbonTabVec.of(homeTab())
    return Ribbon.create(tabs)
        .withAppButton(RibbonAppButton.create("FILE"))
        .withActiveTab(data.activeTab)
        .withOnTabClick(data, ::onTabClick)
        .dom()
}

fun spaced(dom: Dom) = dom.withCss("margin-bottom:10px;")

fun onTabClick(
    data: State,
    info: CallbackInfo,
    tab: Long
): Update {
    data.activeTab = tab
    return Update.RefreshDom
}

fun onButtonClick(data: State, info: CallbackInfo): Update {
    data.progressValue += 10.0f
    if (data.progressValue > 100.0f) {
        data.progressValue = 0.0f
    }
    return Update.RefreshDom
}

fun onCheckboxToggle(
    data: State,
    info: CallbackInfo,
    state: AzCheckBoxState
): Update {
    data.checkboxChecked = state.checked.toInt() != 0
    return Update.RefreshDom
}

fun layout(data: State, info: LayoutCallbackInfo): Dom {
    val checked = data.checkboxChecked
    val theme = if (checked) UiTheme.Flora else UiTheme.Flat

    val button = Button.create("Click me!")
        .withTheme(theme.value)
        .withOnClick(data, ::onButtonClick)
        .dom()

    val checkbox = CheckBox.create(if (checked) 1 else 0)
        .withTheme(theme.value)
        .withOnToggle(data, ::onCheckboxToggle)
        .dom()

    val progress = ProgressBar.create(data.progressValue)
        .withTheme(theme.value)
        .dom()

    val textInput = TextInput.create()
        .withPlaceholder("Enter text here...")
        .withTheme(theme.value)
        .dom()

    val color = ColorU.create(
        100.toByte(),
        150.toByte(),
        200.toByte(),
        255.toByte())
    val colorInput = ColorInput.create(color).dom()

    val numberInput = NumberInput.create(42.0f).dom()

    val content = Dom.createDiv()
        .withCss("flex-grow:1;overflow:auto;padding:20px;" +
                "background:white;")
        .withChild(spaced(button))
        .withChild(spaced(checkbox))
        .withChild(spaced(progress))
        .withChild(spaced(textInput))
        .withChild(spaced(colorInput))
        .withChild(spaced(numberInput))

    return Dom.createBody()
        .withCss("display:flex;flex-direction:column;" +
                "height:100%;margin:0;padding:0;" +
                "font-family:sans-serif;")
        .withChild(ribbon(data))
        .withChild(content)
}

fun main() {
    App.create(State(), ::layout).use { app ->
        app.run(WindowCreateOptions.create())
    }
}
