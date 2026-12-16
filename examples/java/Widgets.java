package com.azul;

public class Widgets {
    static class State {
        int activeTab = 0;
        float progressValue = 25.0f;
        boolean checkboxChecked = false;
    }

    public static void main(String[] args) {
        var model = new State();
        var app = App.create(model, Widgets::layout);
        try (app) {
            app.run(WindowCreateOptions.create());
        }
    }

    private static AzRibbonItem.ByValue small(
            String icon,
            String label) {
        var button = RibbonButton.create(icon, label);
        return RibbonItemHelpers.smallButton(button);
    }

    private static AzRibbonItem.ByValue menu(
            String icon,
            String label) {
        var button = RibbonButton.create(icon, label)
            .withArrow(RibbonArrow.Menu.value);
        return RibbonItemHelpers.smallButton(button);
    }

    private static AzRibbonItem.ByValue large(
            String icon,
            String label,
            RibbonArrow arrow) {
        var button = RibbonButton.create(icon, label)
            .withArrow(arrow.value);
        return RibbonItemHelpers.largeButton(button);
    }

    private static AzRibbonItem.ByValue column(
            AzRibbonItem.ByValue... items) {
        var column = RibbonColumn.create();
        for (var item : items) {
            column.addItem(item);
        }
        return RibbonItemHelpers.column(column);
    }

    private static AzRibbonItem.ByValue row(
            AzRibbonItem.ByValue... items) {
        var row = RibbonRow.create();
        for (var item : items) {
            row.addItem(item);
        }
        return RibbonItemHelpers.row(row);
    }

    private static RibbonTab homeTab() {
        var paste = large(
            "content_paste", "Paste", RibbonArrow.Split);
        var clipboard = RibbonGroup.create("Clipboard")
            .withItem(paste)
            .withItem(column(
                small("content_cut", "Cut"),
                small("content_copy", "Copy"),
                small("format_paint", "Format Painter")));

        var fontTop = row(
            small("text_increase", ""),
            small("text_decrease", ""),
            menu("text_fields", ""),
            small("format_clear", ""));
        var fontBottom = row(
            small("format_bold", ""),
            small("format_italic", ""),
            small("format_underlined", ""),
            small("strikethrough_s", ""),
            RibbonItemHelpers.separator(),
            menu("format_color_text", ""));
        var font = RibbonGroup.create("Font")
            .withItem(column(fontTop, fontBottom));

        var paragraphTop = row(
            menu("format_list_bulleted", ""),
            menu("format_list_numbered", ""),
            RibbonItemHelpers.separator(),
            small("format_indent_decrease", ""),
            small("format_indent_increase", ""));
        var paragraphBottom = row(
            small("format_align_left", ""),
            small("format_align_center", ""),
            small("format_align_right", ""),
            RibbonItemHelpers.separator(),
            menu("format_line_spacing", ""));
        var paragraph = RibbonGroup.create("Paragraph")
            .withItem(column(paragraphTop, paragraphBottom));

        var editing = RibbonGroup.create("Editing")
            .withItem(column(
                menu("search", "Find"),
                small("find_replace", "Replace"),
                menu("highlight_alt", "Select")));

        return RibbonTab.create("HOME")
            .withGroup(clipboard)
            .withGroup(font)
            .withGroup(paragraph)
            .withGroup(editing);
    }

    private static Dom ribbon(State data) {
        return Ribbon.create(RibbonTabVec.of(homeTab()))
            .withAppButton(RibbonAppButton.create("FILE"))
            .withActiveTab(data.activeTab)
            .withOnTabClick(data, Widgets::onTabClick)
            .dom();
    }

    private static Dom spaced(Dom dom) {
        return dom.withCss("margin-bottom:10px;");
    }

    static Update onTabClick(
            State data,
            CallbackInfo info,
            long tab) {
        data.activeTab = (int) tab;
        return Update.RefreshDom;
    }

    static Update onButtonClick(State data, CallbackInfo info) {
        data.progressValue += 10.0f;
        if (data.progressValue > 100.0f) {
            data.progressValue = 0.0f;
        }
        return Update.RefreshDom;
    }

    static Update onCheckboxToggle(
            State data,
            CallbackInfo info,
            AzCheckBoxState state) {
        data.checkboxChecked = state.checked != 0;
        return Update.RefreshDom;
    }

    static Dom layout(State data, LayoutCallbackInfo info) {
        var checked = data.checkboxChecked;
        var theme = checked ? UiTheme.Flora : UiTheme.Flat;

        var button = Button.create("Click me!")
            .withTheme(theme.value)
            .withOnClick(data, Widgets::onButtonClick)
            .dom();

        var checkbox = CheckBox.create((byte) (checked ? 1 : 0))
            .withTheme(theme.value)
            .withOnToggle(data, Widgets::onCheckboxToggle)
            .dom();

        var progress = ProgressBar.create(data.progressValue)
            .withTheme(theme.value)
            .dom();

        var textInput = TextInput.create()
            .withPlaceholder("Enter text here...")
            .withTheme(theme.value)
            .dom();

        var color = ColorU.create(
            (byte) 100, (byte) 150, (byte) 200, (byte) 255);
        var colorInput = ColorInput.create(color).dom();

        var numberInput = NumberInput.create(42.0f).dom();

        var content = Dom.createDiv()
            .withCss("flex-grow:1;overflow:auto;padding:20px;"
                + "background:white;")
            .withChild(spaced(button))
            .withChild(spaced(checkbox))
            .withChild(spaced(progress))
            .withChild(spaced(textInput))
            .withChild(spaced(colorInput))
            .withChild(spaced(numberInput));

        return Dom.createBody()
            .withCss("display:flex;flex-direction:column;"
                + "height:100%;margin:0;padding:0;"
                + "font-family:sans-serif;")
            .withChild(ribbon(data))
            .withChild(content);
    }
}
