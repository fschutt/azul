const std = @import("std");
const azul = @import("azul.zig");

const Showcase = struct {
    active_tab: usize = 0,
    progress_value: f32 = 25.0,
    checkbox_checked: bool = false,
    selected_row: usize = 0,
    expanded_nodes: u32 = (1 << 0) | (1 << 1),
    selected_node: usize = 2,
    sort_column: usize = 0,
};

const C = azul.C;
const Ref = azul.ReflectModel(Showcase).Ref;
const Item = azul.RibbonItem.Raw;
const Arrow = azul.RibbonArrow.Raw;
const Str = []const u8;

const files = [_][3]Str{
    .{ "report.pdf", "120 KB", "PDF" },
    .{ "photo.png", "2.4 MB", "Image" },
    .{ "notes.txt", "4 KB", "Text" },
    .{ "archive.zip", "88 MB", "Archive" },
    .{ "slides.key", "12 MB", "Slides" },
    .{ "budget.numbers", "340 KB", "Sheet" },
    .{ "logo.svg", "18 KB", "Vector" },
    .{ "readme.md", "2 KB", "Text" },
};

const column_names = [_]Str{ "Name", "Size", "Type" };

const tree_labels = [_]Str{
    "Home",
    "Documents",
    "report.pdf",
    "photo.png",
    "notes.txt",
    "Downloads",
    "azul-0.2.0.tar.gz",
};

fn precedes(by: usize, a: usize, b: usize) bool {
    const left = files[a][by];
    const right = files[b][by];
    return std.mem.lessThan(u8, left, right);
}

fn sortedOrder(by: usize) [files.len]usize {
    var order: [files.len]usize = undefined;
    for (&order, 0..) |*slot, index| slot.* = index;
    for (1..order.len) |start| {
        const key = order[start];
        var at = start;
        while (at > 0) : (at -= 1) {
            const before = order[at - 1];
            if (!precedes(by, key, before)) break;
            order[at] = before;
        }
        order[at] = key;
    }
    return order;
}

fn nodeBit(index: usize) u32 {
    return @as(u32, 1) << @intCast(index);
}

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

fn big(icon: Str, label: Str) Item {
    return large(icon, label, C.AzRibbonArrow_None);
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

fn insertTab() azul.RibbonTab {
    var tab = azul.RibbonTab.create("INSERT");
    tab.addGroup(group("Tables", &.{
        large("grid_on", "Table", C.AzRibbonArrow_Menu),
    }));
    tab.addGroup(group("Illustrations", &.{
        big("image", "Pictures"),
        big("insert_chart", "Chart"),
        large("category", "Shapes", C.AzRibbonArrow_Menu),
    }));
    return tab;
}

fn viewTab() azul.RibbonTab {
    var tab = azul.RibbonTab.create("VIEW");
    tab.addGroup(group("Views", &.{
        big("article", "Read Mode"),
        big("description", "Print Layout"),
        big("public", "Web Layout"),
    }));
    tab.addGroup(group("Zoom", &.{
        big("zoom_in", "Zoom"),
        big("fit_screen", "One Page"),
    }));
    return tab;
}

fn ribbon(model: Ref) azul.Dom {
    const tabs = [_]C.AzRibbonTab{
        homeTab().inner,
        insertTab().inner,
        viewTab().inner,
    };
    var result = azul.Ribbon.create(tabs);
    result.setAppButton(azul.RibbonAppButton.create("FILE"));
    result.setActiveTab(model.get().active_tab);
    result.setOnTabClick(model.clone(), onTabClick);
    return result.dom();
}

fn spaced(widget: azul.Dom) azul.Dom {
    var dom = widget;
    dom.setCss("margin-bottom:10px;");
    return dom;
}

fn onTabClick(
    model: Ref,
    _: azul.CallbackInfo,
    index: usize,
) azul.Update {
    model.get().active_tab = index;
    return .RefreshDom;
}

fn onListRowClick(
    model: Ref,
    _: azul.CallbackInfo,
    _: azul.ListViewState,
    row_index: usize,
) azul.Update {
    model.get().selected_row = row_index;
    return .RefreshDom;
}

fn onListColumnClick(
    model: Ref,
    _: azul.CallbackInfo,
    _: azul.ListViewState,
    column_index: usize,
) azul.Update {
    model.get().sort_column = column_index;
    return .RefreshDom;
}

fn onTreeNodeClick(
    model: Ref,
    _: azul.CallbackInfo,
    node_index: usize,
) azul.Update {
    const data = model.get();
    data.selected_node = node_index;
    data.expanded_nodes ^= nodeBit(node_index);
    return .RefreshDom;
}

fn onTreeNodeToggle(
    model: Ref,
    _: azul.CallbackInfo,
    node_index: usize,
    expand: bool,
) azul.Update {
    if (node_index >= 32) return .DoNothing;
    const data = model.get();
    if (expand) {
        data.expanded_nodes |= nodeBit(node_index);
    } else {
        data.expanded_nodes &= ~nodeBit(node_index);
    }
    return .RefreshDom;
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

fn headerNames() [column_names.len]C.AzString {
    var names: [column_names.len]C.AzString = undefined;
    for (column_names, 0..) |name, index| {
        names[index] = C.AzString_fromUtf8(name.ptr, name.len);
    }
    return names;
}

fn fileRow(file: usize) C.AzListViewRow {
    var cells: [3]C.AzDom = undefined;
    for (files[file], 0..) |text, at| {
        cells[at] = azul.Dom.createSpanWithText(text).inner;
    }
    const result = C.AzListViewRow{
        .cells = C.AzDomVec_copyFromPtr(&cells, cells.len),
        .height = C.AzOptionPixelValueNoPercent_none(),
    };
    for (&cells) |*cell| C.AzDom_delete(cell);
    return result;
}

fn fileList(model: Ref) azul.Dom {
    const sort_column = model.get().sort_column;
    var names = headerNames();
    var list = azul.ListView.create(names);
    for (&names) |*name| C.AzString_delete(name);

    var rows: [files.len]C.AzListViewRow = undefined;
    const order = sortedOrder(sort_column);
    for (order, 0..) |file, index| rows[index] = fileRow(file);
    list.setRows(rows);
    for (&rows) |*made| C.AzListViewRow_delete(made);

    list.setSortedBy(sort_column);
    list.setOnRowClick(model.clone(), onListRowClick);
    list.setOnColumnClick(model.clone(), onListColumnClick);
    var dom = list.dom();
    dom.setCss("flex-grow: 1; overflow-y: auto;");
    return dom;
}

fn treeNode(
    data: *const Showcase,
    index: usize,
) azul.TreeViewNode {
    const open = (data.expanded_nodes & nodeBit(index)) != 0;
    var node = azul.TreeViewNode.create(tree_labels[index]);
    node = node.withExpanded(open);
    return node.withSelected(index == data.selected_node);
}

fn fileTree(model: Ref) azul.Dom {
    const data = model.get();
    var nodes: [tree_labels.len]azul.TreeViewNode = undefined;
    for (&nodes, 0..) |*node, index| {
        node.* = treeNode(data, index);
    }
    nodes[1].addChild(nodes[2]);
    nodes[1].addChild(nodes[3]);
    nodes[1].addChild(nodes[4]);
    nodes[5].addChild(nodes[6]);
    nodes[0].addChild(nodes[1]);
    nodes[0].addChild(nodes[5]);

    var tree = azul.TreeView.create(nodes[0]);
    tree.setOnNodeClick(model.clone(), onTreeNodeClick);
    tree.setOnNodeToggle(model.clone(), onTreeNodeToggle);
    var dom = tree.dom();
    dom.setCss("width: 200px; margin-right: 10px;");
    return dom;
}

fn browser(model: Ref) azul.Dom {
    var dom = azul.Dom.createDiv();
    dom.setCss(
        "display: flex; flex-direction: row; " ++
            "height: 150px; margin-bottom: 10px;",
    );
    dom.addChild(fileTree(model));
    dom.addChild(fileList(model));
    return dom;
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
    content.addChild(browser(model));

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
    var window = azul.WindowCreateOptions.create(layout);
    var state = window.getWindowState();
    state.setTitle("Azul Widgets");
    var size = state.getSize();
    size.setDimensions(azul.LogicalSize.create(900.0, 620.0));
    state.setSize(size);
    window.setWindowState(state);

    const config = azul.AppConfig.create();
    var app = azul.App.create(Showcase{}, config);
    app.run(window);
}
