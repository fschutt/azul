const azul = @import("azul.zig");

const Showcase = struct {
    active_tab: usize = 0,
    progress_value: f32 = 25.0,
    checkbox_checked: bool = false,
};

const C = azul.C;
const Ref = azul.ReflectModel(Showcase).Ref;
const Item = azul.RibbonItem.Raw;
const Arrow = azul.RibbonArrow.Raw;
const Str = []const u8;

fn small(icon: Str, label: Str) Item {
    const button = azul.RibbonButton.create(icon, label);
    return azul.RibbonItem.smallButton(button);
}

fn menu(icon: Str, label: Str) Item {
    var button = azul.RibbonButton.create(icon, label);
    button.setArrow(C.AzRibbonArrow_Menu);
    return azul.RibbonItem.smallButton(button);
}

fn large(icon: Str, label: Str, arrow: Arrow) Item {
    var button = azul.RibbonButton.create(icon, label);
    button.setArrow(arrow);
    return azul.RibbonItem.largeButton(button);
}

fn column(items: []const Item) Item {
    var result = azul.RibbonColumn.create();
    result.addItems(items);
    return azul.RibbonItem.column(result);
}

fn row(items: []const Item) Item {
    var result = azul.RibbonRow.create();
    result.addItems(items);
    return azul.RibbonItem.row(result);
}

fn group(label: Str, items: []const Item) azul.RibbonGroup {
    var result = azul.RibbonGroup.create(label);
    result.addItems(items);
    return result;
}

fn homeTab() azul.RibbonTab {
    const separator = azul.RibbonItem.separator();
    var tab = azul.RibbonTab.create("HOME");
    tab.addGroup(group("Clipboard", &.{
        large("content_paste", "Paste", C.AzRibbonArrow_Split),
        column(&.{
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter"),
        }),
    }));
    tab.addGroup(group("Font", &.{column(&.{
        row(&.{
            small("text_increase", ""),
            small("text_decrease", ""),
            menu("text_fields", ""),
            small("format_clear", ""),
        }),
        row(&.{
            small("format_bold", ""),
            small("format_italic", ""),
            small("format_underlined", ""),
            small("strikethrough_s", ""),
            separator,
            menu("format_color_text", ""),
        }),
    })}));
    tab.addGroup(group("Paragraph", &.{column(&.{
        row(&.{
            menu("format_list_bulleted", ""),
            menu("format_list_numbered", ""),
            separator,
            small("format_indent_decrease", ""),
            small("format_indent_increase", ""),
        }),
        row(&.{
            small("format_align_left", ""),
            small("format_align_center", ""),
            small("format_align_right", ""),
            separator,
            menu("format_line_spacing", ""),
        }),
    })}));
    tab.addGroup(group("Editing", &.{column(&.{
        menu("search", "Find"),
        small("find_replace", "Replace"),
        menu("highlight_alt", "Select"),
    })}));
    return tab;
}

fn ribbon(model: Ref) azul.Dom {
    var result = azul.Ribbon.create(homeTab());
    result.setAppButton(azul.RibbonAppButton.create("FILE"));
    result.setActiveTab(model.get().active_tab);
    return result.dom();
}

fn spaced(widget: azul.Dom) azul.Dom {
    var dom = widget;
    dom.setCss("margin-bottom:10px;");
    return dom;
}

fn onButtonClick(model: Ref, _: azul.CallbackInfo) azul.Update {
    const data = model.get();
    data.progress_value += 10.0;
    if (data.progress_value > 100.0) data.progress_value = 0.0;
    return .RefreshDom;
}

fn onCheckboxToggle(
    model: Ref,
    _: azul.CallbackInfo,
    state: azul.CheckBoxState,
) azul.Update {
    model.get().checkbox_checked = state.getChecked();
    return .RefreshDom;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) azul.Dom {
    const data = model.get();
    const theme: azul.UiTheme.Raw = if (data.checkbox_checked)
        C.AzUiTheme_Flora
    else
        C.AzUiTheme_Flat;

    var button = azul.Button.create("Click me!");
    button.setTheme(theme);
    button.setOnClick(model.clone(), onButtonClick);

    var checkbox = azul.CheckBox.create(data.checkbox_checked);
    checkbox.setTheme(theme);
    checkbox.setOnToggle(model.clone(), onCheckboxToggle);

    var progress = azul.ProgressBar.create(data.progress_value);
    progress.setTheme(theme);

    var text_input = azul.TextInput.create();
    text_input.setPlaceholder("Enter text here...");
    text_input.setTheme(theme);

    const color = azul.ColorU.create(100, 150, 200, 255);
    var color_input = azul.ColorInput.create(color);
    var number_input = azul.NumberInput.create(42.0);

    var content = azul.Dom.createDiv();
    content.setCss(
        "flex-grow:1;overflow:auto;padding:20px;" ++
            "background:white;",
    );
    content.addChild(spaced(button.dom()));
    content.addChild(spaced(checkbox.dom()));
    content.addChild(spaced(progress.dom()));
    content.addChild(spaced(text_input.dom()));
    content.addChild(spaced(color_input.dom()));
    content.addChild(spaced(number_input.dom()));

    var body = azul.Dom.createBody();
    body.setCss(
        "display:flex;flex-direction:column;height:100%;" ++
            "margin:0;padding:0;font-family:sans-serif;",
    );
    body.addChild(ribbon(model));
    body.addChild(content);
    return body;
}

pub fn main() void {
    const window = azul.WindowCreateOptions.create(layout);
    const config = azul.AppConfig.create();
    var app = azul.App.create(Showcase{}, config);
    app.run(window);
}
