#include "azul03.hpp"
#include <algorithm>
#include <cstring>
#include <vector>

using namespace azul;

static const size_t FILE_COUNT = 8;
static const size_t COLUMN_COUNT = 3;
static const size_t NODE_BITS = 32;

static uint32_t node_bit(size_t index) {
    return 1u << index;
}

struct WidgetShowcase {
    size_t active_tab;
    float progress_value;
    bool checkbox_checked;
    size_t selected_row;
    uint32_t expanded_nodes;
    size_t selected_node;
    size_t sort_column;

    WidgetShowcase()
        : active_tab(0),
          progress_value(25.0f),
          checkbox_checked(false),
          selected_row(0),
          expanded_nodes(node_bit(0) | node_bit(1)),
          selected_node(2),
          sort_column(0) {}
};

AZ_REFLECT(WidgetShowcase)

static const char* const SPACED = "margin-bottom:10px;";

static const char* const COLUMNS[COLUMN_COUNT] = {
    "Name", "Size", "Type"
};

static const char* const ROWS[FILE_COUNT][COLUMN_COUNT] = {
    {"report.pdf", "120 KB", "PDF"},
    {"photo.png", "2.4 MB", "Image"},
    {"notes.txt", "4 KB", "Text"},
    {"archive.zip", "88 MB", "Archive"},
    {"slides.key", "12 MB", "Slides"},
    {"budget.numbers", "340 KB", "Sheet"},
    {"logo.svg", "18 KB", "Vector"},
    {"readme.md", "2 KB", "Text"}
};

static const char* const TREE_LABELS[] = {
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz"
};

static bool is_before(size_t a, size_t b, size_t column) {
    return std::strcmp(ROWS[a][column], ROWS[b][column]) < 0;
}

struct RowOrder {
    size_t column;

    explicit RowOrder(size_t column_index)
        : column(column_index) {}

    bool operator()(size_t a, size_t b) const {
        return is_before(a, b, column);
    }
};

static std::vector<size_t> sorted_order(size_t column) {
    std::vector<size_t> order(FILE_COUNT);
    for (size_t i = 0; i < FILE_COUNT; i++) {
        order[i] = i;
    }
    std::stable_sort(
        order.begin(),
        order.end(),
        RowOrder(column));
    return order;
}

static ffi::RibbonItem small_button(
    const char* icon,
    const char* label = "") {
    return RibbonItem::small_button(
        RibbonButton::create(String(icon), String(label)));
}

static ffi::RibbonItem menu_button(
    const char* icon,
    const char* label = "") {
    return RibbonItem::small_button(
        RibbonButton::create(String(icon), String(label))
            .with_arrow(RibbonArrow::Menu));
}

static ffi::RibbonItem large_button(
    const char* icon,
    const char* label,
    ffi::RibbonArrow arrow) {
    return RibbonItem::large_button(
        RibbonButton::create(String(icon), String(label))
            .with_arrow(arrow));
}

static ffi::RibbonItem big_button(
    const char* icon,
    const char* label) {
    return large_button(icon, label, RibbonArrow::None);
}

static RibbonGroup clipboard_group() {
    RibbonColumn edits = RibbonColumn::create()
        .with_item(small_button("content_cut", "Cut"))
        .with_item(small_button("content_copy", "Copy"))
        .with_item(small_button(
            "format_paint",
            "Format Painter"));
    return RibbonGroup::create(String("Clipboard"))
        .with_item(large_button(
            "content_paste",
            "Paste",
            RibbonArrow::Split))
        .with_item(RibbonItem::column(edits));
}

static RibbonGroup font_group() {
    RibbonRow top = RibbonRow::create()
        .with_item(small_button("text_increase"))
        .with_item(small_button("text_decrease"))
        .with_item(menu_button("text_fields"))
        .with_item(small_button("format_clear"));
    RibbonRow bottom = RibbonRow::create()
        .with_item(small_button("format_bold"))
        .with_item(small_button("format_italic"))
        .with_item(small_button("format_underlined"))
        .with_item(small_button("strikethrough_s"))
        .with_item(RibbonItem::separator())
        .with_item(menu_button("format_color_text"));
    RibbonColumn lines = RibbonColumn::create()
        .with_item(RibbonItem::row(top))
        .with_item(RibbonItem::row(bottom));
    return RibbonGroup::create(String("Font"))
        .with_item(RibbonItem::column(lines));
}

static RibbonGroup paragraph_group() {
    RibbonRow top = RibbonRow::create()
        .with_item(menu_button("format_list_bulleted"))
        .with_item(menu_button("format_list_numbered"))
        .with_item(RibbonItem::separator())
        .with_item(small_button("format_indent_decrease"))
        .with_item(small_button("format_indent_increase"));
    RibbonRow bottom = RibbonRow::create()
        .with_item(small_button("format_align_left"))
        .with_item(small_button("format_align_center"))
        .with_item(small_button("format_align_right"))
        .with_item(RibbonItem::separator())
        .with_item(menu_button("format_line_spacing"));
    RibbonColumn lines = RibbonColumn::create()
        .with_item(RibbonItem::row(top))
        .with_item(RibbonItem::row(bottom));
    return RibbonGroup::create(String("Paragraph"))
        .with_item(RibbonItem::column(lines));
}

static RibbonGroup editing_group() {
    RibbonColumn tools = RibbonColumn::create()
        .with_item(menu_button("search", "Find"))
        .with_item(small_button("find_replace", "Replace"))
        .with_item(menu_button("highlight_alt", "Select"));
    return RibbonGroup::create(String("Editing"))
        .with_item(RibbonItem::column(tools));
}

static RibbonTab home_tab() {
    return RibbonTab::create(String("HOME"))
        .with_group(clipboard_group())
        .with_group(font_group())
        .with_group(paragraph_group())
        .with_group(editing_group());
}

static RibbonGroup tables_group() {
    return RibbonGroup::create(String("Tables"))
        .with_item(large_button(
            "grid_on",
            "Table",
            RibbonArrow::Menu));
}

static RibbonGroup illustrations_group() {
    return RibbonGroup::create(String("Illustrations"))
        .with_item(big_button("image", "Pictures"))
        .with_item(big_button("insert_chart", "Chart"))
        .with_item(large_button(
            "category",
            "Shapes",
            RibbonArrow::Menu));
}

static RibbonTab insert_tab() {
    return RibbonTab::create(String("INSERT"))
        .with_group(tables_group())
        .with_group(illustrations_group());
}

static RibbonGroup views_group() {
    return RibbonGroup::create(String("Views"))
        .with_item(big_button("article", "Read Mode"))
        .with_item(big_button("description", "Print Layout"))
        .with_item(big_button("public", "Web Layout"));
}

static RibbonGroup zoom_group() {
    return RibbonGroup::create(String("Zoom"))
        .with_item(big_button("zoom_in", "Zoom"))
        .with_item(big_button("fit_screen", "One Page"));
}

static RibbonTab view_tab() {
    return RibbonTab::create(String("VIEW"))
        .with_group(views_group())
        .with_group(zoom_group());
}

static RibbonAppButton file_button() {
    return RibbonAppButton::create(String("FILE"));
}

static RibbonTabVec all_tabs() {
    RibbonTab home = home_tab();
    RibbonTab insert = insert_tab();
    RibbonTab view = view_tab();
    AzRibbonTab tabs[3] = {
        home.inner(),
        insert.inner(),
        view.inner()
    };
    return RibbonTabVec::copy_from_ptr(tabs, 3);
}

ffi::Update on_tab_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    size_t index) {
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->active_tab = index;
    return Update::RefreshDom;
}

static Dom ribbon(RefAny data, size_t active_tab) {
    return Ribbon::create(all_tabs())
        .with_app_button(file_button())
        .with_active_tab(active_tab)
        .with_on_tab_click(data, on_tab_click)
        .dom();
}

ffi::Update on_button_click(
    ffi::RefAny data,
    ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->progress_value += 10.0f;
    if (d->progress_value > 100.0f) d->progress_value = 0.0f;
    return Update::RefreshDom;
}

ffi::Update on_checkbox_toggle(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::CheckBoxState state) {
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->checkbox_checked = state.checked;
    return Update::RefreshDom;
}

ffi::Update on_list_row_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::ListViewState state,
    size_t row_index) {
    AzListViewState_delete(&state);
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->selected_row = row_index;
    return Update::RefreshDom;
}

ffi::Update on_list_column_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::ListViewState state,
    size_t column_index) {
    AzListViewState_delete(&state);
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->sort_column = column_index;
    return Update::RefreshDom;
}

ffi::Update on_tree_node_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    size_t node_index) {
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->selected_node = node_index;
    d->expanded_nodes ^= node_bit(node_index);
    return Update::RefreshDom;
}

ffi::Update on_tree_node_toggle(
    ffi::RefAny data,
    ffi::CallbackInfo,
    size_t node_index,
    bool expand) {
    RefAny data_wrapper(data);
    WidgetShowcase* d =
        WidgetShowcase_downcast_mut(data_wrapper);
    if (!d || node_index >= NODE_BITS)
        return Update::DoNothing;
    if (expand)
        d->expanded_nodes |= node_bit(node_index);
    else
        d->expanded_nodes &= ~node_bit(node_index);
    return Update::RefreshDom;
}

static StringVec column_names() {
    AzString names[COLUMN_COUNT];
    for (size_t i = 0; i < COLUMN_COUNT; ++i)
        names[i] = az_string_from_literal(COLUMNS[i]);
    StringVec list =
        StringVec::copy_from_ptr(names, COLUMN_COUNT);
    for (size_t i = 0; i < COLUMN_COUNT; ++i)
        AzString_delete(&names[i]);
    return list;
}

static AzDom file_cell(size_t file, size_t column) {
    String text(ROWS[file][column]);
    return Dom::create_span_with_text(text).release();
}

static DomVec file_cells(size_t file) {
    AzDom cells[COLUMN_COUNT];
    for (size_t i = 0; i < COLUMN_COUNT; ++i)
        cells[i] = file_cell(file, i);
    DomVec list = DomVec::copy_from_ptr(cells, COLUMN_COUNT);
    for (size_t i = 0; i < COLUMN_COUNT; ++i)
        AzDom_delete(&cells[i]);
    return list;
}

static ListViewRow file_row(size_t file) {
    AzListViewRow row = {
        file_cells(file).release(),
        OptionPixelValueNoPercent::none().release()
    };
    return ListViewRow(row);
}

static ListViewRowVec file_rows(size_t sort_column) {
    std::vector<size_t> order = sorted_order(sort_column);
    AzListViewRow rows[FILE_COUNT];
    for (size_t i = 0; i < FILE_COUNT; ++i)
        rows[i] = file_row(order[i]).release();
    ListViewRowVec list =
        ListViewRowVec::copy_from_ptr(rows, FILE_COUNT);
    for (size_t i = 0; i < FILE_COUNT; ++i)
        AzListViewRow_delete(&rows[i]);
    return list;
}

static Dom file_list(const RefAny& data, size_t sort_column) {
    return ListView::create(column_names())
        .with_rows(file_rows(sort_column))
        .with_sorted_by(OptionUsize::some(sort_column))
        .with_on_row_click(data.clone(), on_list_row_click)
        .with_on_column_click(
            data.clone(),
            on_list_column_click)
        .dom()
        .with_css(String("flex-grow:1;overflow-y:auto;"));
}

static TreeViewNode tree_node(
    size_t index,
    uint32_t expanded,
    size_t selected) {
    return TreeViewNode::create(String(TREE_LABELS[index]))
        .with_expanded((expanded & node_bit(index)) != 0)
        .with_selected(index == selected);
}

static TreeViewNode tree_root(
    uint32_t expanded,
    size_t selected) {
    TreeViewNode documents = tree_node(1, expanded, selected)
        .with_child(tree_node(2, expanded, selected))
        .with_child(tree_node(3, expanded, selected))
        .with_child(tree_node(4, expanded, selected));
    TreeViewNode downloads = tree_node(5, expanded, selected)
        .with_child(tree_node(6, expanded, selected));
    return tree_node(0, expanded, selected)
        .with_child(documents)
        .with_child(downloads);
}

static Dom file_tree(
    const RefAny& data,
    uint32_t expanded,
    size_t selected) {
    return TreeView::create(tree_root(expanded, selected))
        .with_on_node_click(data.clone(), on_tree_node_click)
        .with_on_node_toggle(
            data.clone(),
            on_tree_node_toggle)
        .dom()
        .with_css(String("width:200px;margin-right:10px;"));
}

static Dom file_browser(
    const RefAny& data,
    const WidgetShowcase& model) {
    return Dom::create_div()
        .with_css(String("display:flex;flex-direction:row;"
                         "height:150px;margin-bottom:10px;"))
        .with_child(file_tree(
            data,
            model.expanded_nodes,
            model.selected_node))
        .with_child(file_list(data, model.sort_column));
}

static void size_window(
    WindowCreateOptions& window,
    const char* title,
    float width,
    float height) {
    FullWindowState state = window.get_window_state();
    state.set_title(String(title));
    WindowSize size = state.get_size();
    LogicalSize dimensions = size.get_dimensions();
    dimensions.set_width(width);
    dimensions.set_height(height);
    size.set_dimensions(dimensions);
    state.set_size(size);
    window.set_window_state(state);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    const WidgetShowcase* d =
        WidgetShowcase_downcast_ref(data_wrapper);
    if (!d) return Dom::create_body().release();

    ffi::UiTheme theme =
        d->checkbox_checked ? UiTheme::Flora : UiTheme::Flat;

    Dom button = Button::create(String("Click me!"))
        .with_theme(theme)
        .with_on_click(data_wrapper.clone(), on_button_click)
        .dom()
        .with_css(String(SPACED));

    Dom checkbox = CheckBox::create(d->checkbox_checked)
        .with_theme(theme)
        .with_on_toggle(
            data_wrapper.clone(),
            on_checkbox_toggle)
        .dom()
        .with_css(String(SPACED));

    Dom progress = ProgressBar::create(d->progress_value)
        .with_theme(theme)
        .dom()
        .with_css(String(SPACED));

    Dom text_input = TextInput::create()
        .with_placeholder(String("Enter text here..."))
        .with_theme(theme)
        .dom()
        .with_css(String(SPACED));

    ColorU color = ColorU::create(100, 150, 200, 255);
    Dom color_input = ColorInput::create(color)
        .dom()
        .with_css(String(SPACED));

    Dom number_input = NumberInput::create(42.0f)
        .dom()
        .with_css(String(SPACED));

    Dom content = Dom::create_div()
        .with_css(String("flex-grow:1;overflow:auto;"
                         "padding:20px;background:white;"))
        .with_child(button)
        .with_child(checkbox)
        .with_child(progress)
        .with_child(text_input)
        .with_child(color_input)
        .with_child(number_input)
        .with_child(file_browser(data_wrapper, *d));

    return Dom::create_body()
        .with_css(String("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"))
        .with_child(ribbon(data_wrapper.clone(), d->active_tab))
        .with_child(content)
        .release();
}

int main() {
    RefAny data = WidgetShowcase_upcast(WidgetShowcase());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    size_window(window, "Azul Widgets", 900.0f, 620.0f);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
