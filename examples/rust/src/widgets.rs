use azul::{css::ColorU, prelude::*, widgets::*};

#[derive(Default, Clone)]
struct WidgetShowcase {
    active_tab: usize,
    progress_value: f32,
    checkbox_checked: bool,
    selected_row: usize,
    expanded_nodes: u32,
    selected_node: usize,
    sort_column: usize,
}

static ROWS: [[&str; 3]; 8] = [
    ["report.pdf", "120 KB", "PDF"],
    ["photo.png", "2.4 MB", "Image"],
    ["notes.txt", "4 KB", "Text"],
    ["archive.zip", "88 MB", "Archive"],
    ["slides.key", "12 MB", "Slides"],
    ["budget.numbers", "340 KB", "Sheet"],
    ["logo.svg", "18 KB", "Vector"],
    ["readme.md", "2 KB", "Text"],
];

static COLUMNS: [&str; 3] = ["Name", "Size", "Type"];

static TREE_LABELS: [&str; 7] = [
    "Home",
    "Documents",
    "report.pdf",
    "photo.png",
    "notes.txt",
    "Downloads",
    "azul-0.2.0.tar.gz",
];

fn spaced(dom: Dom) -> Dom {
    dom.with_css("margin-bottom: 10px;")
}

fn sorted_order(column: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..ROWS.len()).collect();
    order
        .sort_by(|a, b| ROWS[*a][column].cmp(ROWS[*b][column]));
    order
}

fn small(icon: &str, label: &str) -> RibbonItem {
    RibbonItem::SmallButton(RibbonButton::create(icon, label))
}

fn menu(icon: &str, label: &str) -> RibbonItem {
    RibbonItem::SmallButton(
        RibbonButton::create(icon, label)
            .with_arrow(RibbonArrow::Menu),
    )
}

fn large(
    icon: &str,
    label: &str,
    arrow: RibbonArrow,
) -> RibbonItem {
    RibbonItem::LargeButton(
        RibbonButton::create(icon, label).with_arrow(arrow),
    )
}

fn big(icon: &str, label: &str) -> RibbonItem {
    large(icon, label, RibbonArrow::None)
}

fn row(items: Vec<RibbonItem>) -> RibbonItem {
    RibbonItem::Row(
        items
            .into_iter()
            .fold(RibbonRow::create(), |r, it| r.with_item(it)),
    )
}

fn column(items: Vec<RibbonItem>) -> RibbonItem {
    RibbonItem::Column(
        items
            .into_iter()
            .fold(RibbonColumn::create(), |c, it| {
                c.with_item(it)
            }),
    )
}

fn home_tab() -> RibbonTab {
    let clipboard = RibbonGroup::create("Clipboard")
        .with_item(large(
            "content_paste",
            "Paste",
            RibbonArrow::Split,
        ))
        .with_item(column(vec![
            small("content_cut", "Cut"),
            small("content_copy", "Copy"),
            small("format_paint", "Format Painter"),
        ]));

    let font =
        RibbonGroup::create("Font").with_item(column(vec![
            row(vec![
                small("text_increase", ""),
                small("text_decrease", ""),
                menu("text_fields", ""),
                small("format_clear", ""),
            ]),
            row(vec![
                small("format_bold", ""),
                small("format_italic", ""),
                small("format_underlined", ""),
                small("strikethrough_s", ""),
                RibbonItem::Separator,
                menu("format_color_text", ""),
            ]),
        ]));

    let paragraph = RibbonGroup::create("Paragraph").with_item(
        column(vec![
            row(vec![
                menu("format_list_bulleted", ""),
                menu("format_list_numbered", ""),
                RibbonItem::Separator,
                small("format_indent_decrease", ""),
                small("format_indent_increase", ""),
            ]),
            row(vec![
                small("format_align_left", ""),
                small("format_align_center", ""),
                small("format_align_right", ""),
                RibbonItem::Separator,
                menu("format_line_spacing", ""),
            ]),
        ]),
    );

    let editing =
        RibbonGroup::create("Editing").with_item(column(vec![
            menu("search", "Find"),
            small("find_replace", "Replace"),
            menu("highlight_alt", "Select"),
        ]));

    RibbonTab::create("HOME")
        .with_group(clipboard)
        .with_group(font)
        .with_group(paragraph)
        .with_group(editing)
}

fn insert_tab() -> RibbonTab {
    let tables = RibbonGroup::create("Tables").with_item(
        large("grid_on", "Table", RibbonArrow::Menu),
    );
    let illustrations = RibbonGroup::create("Illustrations")
        .with_item(big("image", "Pictures"))
        .with_item(big("insert_chart", "Chart"))
        .with_item(large(
            "category",
            "Shapes",
            RibbonArrow::Menu,
        ));

    RibbonTab::create("INSERT")
        .with_group(tables)
        .with_group(illustrations)
}

fn view_tab() -> RibbonTab {
    let views = RibbonGroup::create("Views")
        .with_item(big("article", "Read Mode"))
        .with_item(big("description", "Print Layout"))
        .with_item(big("public", "Web Layout"));
    let zoom = RibbonGroup::create("Zoom")
        .with_item(big("zoom_in", "Zoom"))
        .with_item(big("fit_screen", "One Page"));

    RibbonTab::create("VIEW").with_group(views).with_group(zoom)
}

fn ribbon(data: &RefAny, active_tab: usize) -> Dom {
    Ribbon::create(vec![home_tab(), insert_tab(), view_tab()])
        .with_app_button(RibbonAppButton::create("FILE"))
        .with_active_tab(active_tab)
        .with_on_tab_click(data.clone(), on_tab_click)
        .dom()
}

fn file_list(data: &RefAny, sort_column: usize) -> Dom {
    let columns: Vec<azul::str::String> =
        COLUMNS.iter().map(|c| (*c).into()).collect();
    let rows: Vec<ListViewRow> = sorted_order(sort_column)
        .into_iter()
        .map(|r| ListViewRow {
            cells: ROWS[r]
                .iter()
                .map(|text| Dom::create_span_with_text(*text))
                .collect::<Vec<Dom>>()
                .into(),
            height: None.into(),
        })
        .collect();
    ListView::create(columns)
        .with_rows(rows)
        .with_sorted_by(Some(sort_column))
        .with_on_row_click(data.clone(), on_list_row_click)
        .with_on_column_click(
            data.clone(),
            on_list_column_click,
        )
        .dom()
        .with_css("flex-grow: 1; overflow-y: auto;")
}

fn file_tree(
    data: &RefAny,
    expanded: u32,
    selected: usize,
) -> Dom {
    let node = |i: usize| {
        TreeViewNode::create(TREE_LABELS[i])
            .with_expanded(expanded & (1u32 << i) != 0)
            .with_selected(i == selected)
    };
    let documents = node(1)
        .with_child(node(2))
        .with_child(node(3))
        .with_child(node(4));
    let downloads = node(5).with_child(node(6));
    let root =
        node(0).with_child(documents).with_child(downloads);
    TreeView::create(root)
        .with_on_node_click(data.clone(), on_tree_node_click)
        .with_on_node_toggle(data.clone(), on_tree_node_toggle)
        .dom()
        .with_css("width: 200px; margin-right: 10px;")
}

fn button_dom(data: &RefAny, theme: UiTheme) -> Dom {
    let mut button =
        Button::create("Click me!").with_theme(theme);
    button.set_on_click(data.clone(), on_button_click);
    spaced(button.dom())
}

fn checkbox_dom(
    data: &RefAny,
    checked: bool,
    theme: UiTheme,
) -> Dom {
    let mut checkbox =
        CheckBox::create(checked).with_theme(theme);
    checkbox.set_on_toggle(data.clone(), on_checkbox_toggle);
    spaced(checkbox.dom())
}

fn progress_dom(value: f32, theme: UiTheme) -> Dom {
    spaced(ProgressBar::create(value).with_theme(theme).dom())
}

fn text_input_dom(theme: UiTheme) -> Dom {
    spaced(
        TextInput::create()
            .with_placeholder("Enter text here...")
            .with_theme(theme)
            .dom(),
    )
}

fn color_input_dom() -> Dom {
    let color = ColorU {
        r: 100,
        g: 150,
        b: 200,
        a: 255,
    };
    spaced(ColorInput::create(color).dom())
}

fn number_input_dom() -> Dom {
    spaced(NumberInput::create(42.0).dom())
}

extern "C" fn layout(
    mut data: RefAny,
    _: LayoutCallbackInfo,
) -> Dom {
    let showcase = match data.downcast_ref::<WidgetShowcase>() {
        Some(s) => (*s).clone(),
        None => return Dom::create_body(),
    };

    let checked = showcase.checkbox_checked;
    let theme = if checked {
        UiTheme::Flora
    } else {
        UiTheme::Flat
    };

    let browser = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; \
             height: 150px; margin-bottom: 10px;",
        )
        .with_child(file_tree(
            &data,
            showcase.expanded_nodes,
            showcase.selected_node,
        ))
        .with_child(file_list(&data, showcase.sort_column));

    let content = Dom::create_div()
        .with_css(
            "flex-grow: 1; padding: 20px; overflow: auto;",
        )
        .with_child(button_dom(&data, theme))
        .with_child(checkbox_dom(&data, checked, theme))
        .with_child(progress_dom(
            showcase.progress_value,
            theme,
        ))
        .with_child(text_input_dom(theme))
        .with_child(color_input_dom())
        .with_child(number_input_dom())
        .with_child(browser);

    Dom::create_body()
        .with_css(
            "display: flex; flex-direction: column; \
             height: 100%; margin: 0; padding: 0;",
        )
        .with_child(ribbon(&data, showcase.active_tab))
        .with_child(content)
}

extern "C" fn on_tab_click(
    mut data: RefAny,
    _: CallbackInfo,
    index: usize,
) -> Update {
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    data.active_tab = index;
    Update::RefreshDom
}

extern "C" fn on_button_click(
    mut data: RefAny,
    _: CallbackInfo,
) -> Update {
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    data.progress_value += 10.0;
    if data.progress_value > 100.0 {
        data.progress_value = 0.0;
    }
    Update::RefreshDom
}

extern "C" fn on_list_row_click(
    mut data: RefAny,
    _: CallbackInfo,
    _: ListViewState,
    row_index: usize,
) -> Update {
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    data.selected_row = row_index;
    Update::RefreshDom
}

extern "C" fn on_tree_node_click(
    mut data: RefAny,
    _: CallbackInfo,
    node_index: usize,
) -> Update {
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    data.selected_node = node_index;
    data.expanded_nodes ^= 1u32 << node_index;
    Update::RefreshDom
}

extern "C" fn on_tree_node_toggle(
    mut data: RefAny,
    _: CallbackInfo,
    node_index: usize,
    expand: bool,
) -> Update {
    if node_index >= 32 {
        return Update::DoNothing;
    }
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    if expand {
        data.expanded_nodes |= 1u32 << node_index;
    } else {
        data.expanded_nodes &= !(1u32 << node_index);
    }
    Update::RefreshDom
}

extern "C" fn on_list_column_click(
    mut data: RefAny,
    _: CallbackInfo,
    _: ListViewState,
    column_index: usize,
) -> Update {
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    data.sort_column = column_index;
    Update::RefreshDom
}

extern "C" fn on_checkbox_toggle(
    mut data: RefAny,
    _: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    let mut data = match data.downcast_mut::<WidgetShowcase>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };

    data.checkbox_checked = state.checked;
    Update::RefreshDom
}

fn main() {
    let data = RefAny::new(WidgetShowcase {
        active_tab: 0,
        progress_value: 25.0,
        checkbox_checked: false,
        selected_row: 0,
        expanded_nodes: (1 << 0) | (1 << 1),
        selected_node: 2,
        sort_column: 0,
    });
    let app = App::create(data, AppConfig::create());
    let mut options = WindowCreateOptions::create(layout);
    options.window_state.title = "Azul Widgets".into();
    options.window_state.size.dimensions.width = 900.0;
    options.window_state.size.dimensions.height = 620.0;
    app.run(options);
}
