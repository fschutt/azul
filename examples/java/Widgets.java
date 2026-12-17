package com.azul;

import java.util.Arrays;
import java.util.Comparator;

public class Widgets {
    private static final String[][] ROWS = {
        {"report.pdf", "120 KB", "PDF"},
        {"photo.png", "2.4 MB", "Image"},
        {"notes.txt", "4 KB", "Text"},
        {"archive.zip", "88 MB", "Archive"},
        {"slides.key", "12 MB", "Slides"},
        {"budget.numbers", "340 KB", "Sheet"},
        {"logo.svg", "18 KB", "Vector"},
        {"readme.md", "2 KB", "Text"}
    };

    private static final String[] COLUMNS = {
        "Name", "Size", "Type"
    };

    private static final String[] TREE_LABELS = {
        "Home", "Documents", "report.pdf", "photo.png",
        "notes.txt", "Downloads", "azul-0.2.0.tar.gz"
    };

    static class State {
        int activeTab = 0;
        float progressValue = 25.0f;
        boolean checkboxChecked = false;
        int selectedRow = 0;
        int expandedNodes = (1 << 0) | (1 << 1);
        int selectedNode = 2;
        int sortColumn = 0;
    }

    public static void main(String[] args) {
        var model = new State();
        var app = App.create(model, Widgets::layout);
        try (app) {
            app.run(windowOptions());
        }
    }

    private static WindowCreateOptions windowOptions() {
        var options = WindowCreateOptions.create();
        options.editWindowState(window -> {
            window.setTitle("Azul Widgets");
            window.editSize(size -> {
                size.dimensions.width = 900.0f;
                size.dimensions.height = 620.0f;
            });
        });
        return options;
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

    private static AzRibbonItem.ByValue big(
            String icon,
            String label) {
        return large(icon, label, RibbonArrow.None);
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

    private static RibbonTab insertTab() {
        var tables = RibbonGroup.create("Tables")
            .withItem(large(
                "grid_on", "Table", RibbonArrow.Menu));
        var illustrations = RibbonGroup.create("Illustrations")
            .withItem(big("image", "Pictures"))
            .withItem(big("insert_chart", "Chart"))
            .withItem(large(
                "category", "Shapes", RibbonArrow.Menu));

        return RibbonTab.create("INSERT")
            .withGroup(tables)
            .withGroup(illustrations);
    }

    private static RibbonTab viewTab() {
        var views = RibbonGroup.create("Views")
            .withItem(big("article", "Read Mode"))
            .withItem(big("description", "Print Layout"))
            .withItem(big("public", "Web Layout"));
        var zoom = RibbonGroup.create("Zoom")
            .withItem(big("zoom_in", "Zoom"))
            .withItem(big("fit_screen", "One Page"));

        return RibbonTab.create("VIEW")
            .withGroup(views)
            .withGroup(zoom);
    }

    private static Dom ribbon(State data) {
        var tabs = RibbonTabVec.of(
            homeTab(), insertTab(), viewTab());
        return Ribbon.create(tabs)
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

    static Update onListRowClick(
            State data,
            CallbackInfo info,
            ListViewState state,
            long row) {
        data.selectedRow = (int) row;
        return Update.RefreshDom;
    }

    static Update onListColumnClick(
            State data,
            CallbackInfo info,
            ListViewState state,
            long column) {
        data.sortColumn = (int) column;
        return Update.RefreshDom;
    }

    static Update onTreeNodeClick(
            State data,
            CallbackInfo info,
            long node) {
        data.selectedNode = (int) node;
        data.expandedNodes ^= 1 << node;
        return Update.RefreshDom;
    }

    static Update onTreeNodeToggle(
            State data,
            CallbackInfo info,
            long node,
            byte expand) {
        if (node >= 32) {
            return Update.DoNothing;
        }
        if (expand != 0) {
            data.expandedNodes |= 1 << node;
        } else {
            data.expandedNodes &= ~(1 << node);
        }
        return Update.RefreshDom;
    }

    private static byte flag(boolean on) {
        return (byte) (on ? 1 : 0);
    }

    private static Integer[] sortedOrder(int column) {
        var order = new Integer[ROWS.length];
        Arrays.setAll(order, row -> row);
        Arrays.sort(order, Comparator.comparing(
            (Integer row) -> ROWS[row][column]));
        return order;
    }

    private static ListViewRow listRow(int row) {
        var cells = Arrays.stream(ROWS[row])
            .map(Dom::createSpanWithText)
            .toArray(Dom[]::new);
        return ListViewRow.create(DomVec.of(cells), null);
    }

    private static Dom fileList(State data) {
        var rows = Arrays.stream(sortedOrder(data.sortColumn))
            .map(Widgets::listRow)
            .toArray(ListViewRow[]::new);
        return ListView.create(StringVec.of(COLUMNS))
            .withRows(ListViewRowVec.of(rows))
            .withSortedBy((long) data.sortColumn)
            .withOnRowClick(data, Widgets::onListRowClick)
            .withOnColumnClick(data, Widgets::onListColumnClick)
            .dom()
            .withCss("flex-grow: 1; overflow-y: auto;");
    }

    private static TreeViewNode treeNode(
            State data,
            int index) {
        var open = (data.expandedNodes & (1 << index)) != 0;
        var chosen = index == data.selectedNode;
        return TreeViewNode.create(TREE_LABELS[index])
            .withExpanded(flag(open))
            .withSelected(flag(chosen));
    }

    private static Dom fileTree(State data) {
        var documents = treeNode(data, 1)
            .withChild(treeNode(data, 2))
            .withChild(treeNode(data, 3))
            .withChild(treeNode(data, 4));
        var downloads = treeNode(data, 5)
            .withChild(treeNode(data, 6));
        var root = treeNode(data, 0)
            .withChild(documents)
            .withChild(downloads);
        return TreeView.create(root)
            .withOnNodeClick(data, Widgets::onTreeNodeClick)
            .withOnNodeToggle(data, Widgets::onTreeNodeToggle)
            .dom()
            .withCss("width: 200px; margin-right: 10px;");
    }

    private static Dom browser(State data) {
        return Dom.createDiv()
            .withCss("display: flex; flex-direction: row; "
                + "height: 150px; margin-bottom: 10px;")
            .withChild(fileTree(data))
            .withChild(fileList(data));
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
            .withChild(spaced(numberInput))
            .withChild(browser(data));

        return Dom.createBody()
            .withCss("display:flex;flex-direction:column;"
                + "height:100%;margin:0;padding:0;"
                + "font-family:sans-serif;")
            .withChild(ribbon(data))
            .withChild(content);
    }
}
