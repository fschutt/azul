#include "azul23.hpp"
#include <algorithm>
#include <array>
#include <iterator>
#include <ranges>
#include <string_view>
#include <vector>

using namespace azul;
using namespace std::string_view_literals;

static constexpr size_t NODE_BITS = 32;

static constexpr uint32_t node_bit(size_t index) {
    return 1u << index;
}

struct WidgetShowcase {
    size_t active_tab = 0;
    size_t selected_row = 0;
    size_t selected_node = 2;
    size_t sort_column = 0;
    uint32_t expanded_nodes = node_bit(0) | node_bit(1);
    float progress_value = 25.0f;
    bool checkbox_checked = false;
};

static constexpr auto SPACED = "margin-bottom:10px;"sv;
static constexpr std::array COLUMNS = {
    "Name"sv, "Size"sv, "Type"sv,
};
static constexpr std::array ROWS = {
    std::array{"report.pdf"sv, "120 KB"sv, "PDF"sv},
    std::array{"photo.png"sv, "2.4 MB"sv, "Image"sv},
    std::array{"notes.txt"sv, "4 KB"sv, "Text"sv},
    std::array{"archive.zip"sv, "88 MB"sv, "Archive"sv},
    std::array{"slides.key"sv, "12 MB"sv, "Slides"sv},
    std::array{"budget.numbers"sv, "340 KB"sv, "Sheet"sv},
    std::array{"logo.svg"sv, "18 KB"sv, "Vector"sv},
    std::array{"readme.md"sv, "2 KB"sv, "Text"sv},
};
static constexpr std::array TREE_LABELS = {
    "Home"sv, "Documents"sv, "report.pdf"sv, "photo.png"sv,
    "notes.txt"sv, "Downloads"sv, "azul-0.2.0.tar.gz"sv,
};

static ffi::RibbonItem small_button(
    std::string_view icon,
    std::string_view label = ""sv) {
    return RibbonItem::small_button(
        RibbonButton::create(icon, label));
}

static ffi::RibbonItem menu_button(
    std::string_view icon,
    std::string_view label = ""sv) {
    return RibbonItem::small_button(
        RibbonButton::create(icon, label)
            .with_arrow(RibbonArrow::Menu));
}

static ffi::RibbonItem large_button(
    std::string_view icon,
    std::string_view label,
    ffi::RibbonArrow arrow) {
    return RibbonItem::large_button(
        RibbonButton::create(icon, label).with_arrow(arrow));
}

static ffi::RibbonItem big_button(
    std::string_view icon,
    std::string_view label) {
    return large_button(icon, label, RibbonArrow::None);
}

static RibbonGroup clipboard_group() {
    RibbonColumn edits = RibbonColumn::create()
        .with_item(small_button("content_cut", "Cut"))
        .with_item(small_button("content_copy", "Copy"))
        .with_item(small_button(
            "format_paint",
            "Format Painter"));
    return RibbonGroup::create("Clipboard"sv)
        .with_item(large_button(
            "content_paste",
            "Paste",
            RibbonArrow::Split))
        .with_item(RibbonItem::column(std::move(edits)));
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
        .with_item(RibbonItem::row(std::move(top)))
        .with_item(RibbonItem::row(std::move(bottom)));
    return RibbonGroup::create("Font"sv)
        .with_item(RibbonItem::column(std::move(lines)));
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
        .with_item(RibbonItem::row(std::move(top)))
        .with_item(RibbonItem::row(std::move(bottom)));
    return RibbonGroup::create("Paragraph"sv)
        .with_item(RibbonItem::column(std::move(lines)));
}

static RibbonGroup editing_group() {
    RibbonColumn tools = RibbonColumn::create()
        .with_item(menu_button("search", "Find"))
        .with_item(small_button("find_replace", "Replace"))
        .with_item(menu_button("highlight_alt", "Select"));
    return RibbonGroup::create("Editing"sv)
        .with_item(RibbonItem::column(std::move(tools)));
}

static RibbonTab home_tab() {
    return RibbonTab::create("HOME"sv)
        .with_group(clipboard_group())
        .with_group(font_group())
        .with_group(paragraph_group())
        .with_group(editing_group());
}

static RibbonTab insert_tab() {
    RibbonGroup tables = RibbonGroup::create("Tables"sv)
        .with_item(large_button(
            "grid_on",
            "Table",
            RibbonArrow::Menu));
    RibbonGroup illustrations =
        RibbonGroup::create("Illustrations"sv)
            .with_item(big_button("image", "Pictures"))
            .with_item(big_button("insert_chart", "Chart"))
            .with_item(large_button(
                "category",
                "Shapes",
                RibbonArrow::Menu));
    return RibbonTab::create("INSERT"sv)
        .with_group(std::move(tables))
        .with_group(std::move(illustrations));
}

static RibbonTab view_tab() {
    RibbonGroup views = RibbonGroup::create("Views"sv)
        .with_item(big_button("article", "Read Mode"))
        .with_item(big_button("description", "Print Layout"))
        .with_item(big_button("public", "Web Layout"));
    RibbonGroup zoom = RibbonGroup::create("Zoom"sv)
        .with_item(big_button("zoom_in", "Zoom"))
        .with_item(big_button("fit_screen", "One Page"));
    return RibbonTab::create("VIEW"sv)
        .with_group(std::move(views))
        .with_group(std::move(zoom));
}

static RibbonTabVec ribbon_tabs() {
    std::vector<RibbonTab> tabs;
    tabs.push_back(home_tab());
    tabs.push_back(insert_tab());
    tabs.push_back(view_tab());
    return RibbonTabVec::from_std_vector(tabs);
}

static std::vector<size_t> sorted_order(size_t column) {
    std::vector<size_t> order;
    std::ranges::copy(
        std::views::iota(size_t{0}, ROWS.size()),
        std::back_inserter(order));
    std::ranges::stable_sort(
        order,
        {},
        [column](size_t file) { return ROWS[file][column]; });
    return order;
}

static StringVec column_names() {
    std::vector<String> names;
    for (std::string_view name : COLUMNS)
        names.emplace_back(name);
    return StringVec::from_std_vector(names);
}

template <class Change>
static ffi::Update update(ffi::RefAny data, Change change) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<WidgetShowcase>();
    if (!d) return Update::DoNothing;
    change(*d);
    return Update::RefreshDom;
}

ffi::Update on_tab_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    size_t index) {
    return update(data, [=](WidgetShowcase& d) {
        d.active_tab = index;
    });
}

ffi::Update on_button_click(
    ffi::RefAny data,
    ffi::CallbackInfo) {
    return update(data, [](WidgetShowcase& d) {
        d.progress_value += 10.0f;
        if (d.progress_value > 100.0f) d.progress_value = 0.0f;
    });
}

ffi::Update on_checkbox_toggle(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::CheckBoxState state) {
    return update(data, [=](WidgetShowcase& d) {
        d.checkbox_checked = state.checked;
    });
}

ffi::Update on_list_row_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::ListViewState state,
    size_t row_index) {
    AzListViewState_delete(&state);
    return update(data, [=](WidgetShowcase& d) {
        d.selected_row = row_index;
    });
}

ffi::Update on_list_column_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::ListViewState state,
    size_t column_index) {
    AzListViewState_delete(&state);
    return update(data, [=](WidgetShowcase& d) {
        d.sort_column = column_index;
    });
}

ffi::Update on_tree_node_click(
    ffi::RefAny data,
    ffi::CallbackInfo,
    size_t node_index) {
    return update(data, [=](WidgetShowcase& d) {
        d.selected_node = node_index;
        d.expanded_nodes ^= node_bit(node_index);
    });
}

ffi::Update on_tree_node_toggle(
    ffi::RefAny data,
    ffi::CallbackInfo,
    size_t node_index,
    bool expand) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<WidgetShowcase>();
    if (!d || node_index >= NODE_BITS)
        return Update::DoNothing;
    if (expand)
        d->expanded_nodes |= node_bit(node_index);
    else
        d->expanded_nodes &= ~node_bit(node_index);
    return Update::RefreshDom;
}

static Dom ribbon(const RefAny& data, size_t active_tab) {
    return Ribbon::create(ribbon_tabs())
        .with_app_button(RibbonAppButton::create("FILE"sv))
        .with_active_tab(active_tab)
        .with_on_tab_click(data.clone(), on_tab_click)
        .dom();
}

static DomVec file_cells(size_t file) {
    std::vector<Dom> cells;
    for (std::string_view text : ROWS[file])
        cells.push_back(Dom::create_span_with_text(text));
    return DomVec::from_std_vector(cells);
}

static ListViewRow file_row(size_t file) {
    return ListViewRow(ffi::ListViewRow{
        .cells = file_cells(file).release(),
        .height = OptionPixelValueNoPercent::none().release()});
}

static ListViewRowVec file_rows(size_t sort_column) {
    std::vector<ListViewRow> rows;
    for (size_t file : sorted_order(sort_column))
        rows.push_back(file_row(file));
    return ListViewRowVec::from_std_vector(rows);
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
        .with_css("flex-grow:1;overflow-y:auto;"sv);
}

static TreeViewNode tree_node(
    size_t index,
    uint32_t expanded,
    size_t selected) {
    return TreeViewNode::create(TREE_LABELS[index])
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
        .with_child(std::move(documents))
        .with_child(std::move(downloads));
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
        .with_css("width:200px;margin-right:10px;"sv);
}

static Dom file_browser(
    const RefAny& data,
    const WidgetShowcase& model) {
    return Dom::create_div()
        .with_css("display:flex;flex-direction:row;"
                  "height:150px;margin-bottom:10px;"sv)
        .with_child(file_tree(
            data,
            model.expanded_nodes,
            model.selected_node))
        .with_child(file_list(data, model.sort_column));
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_ref<WidgetShowcase>();
    if (!d) return Dom::create_body();

    ffi::UiTheme theme =
        d->checkbox_checked ? UiTheme::Flora : UiTheme::Flat;

    Dom button = Button::create("Click me!"sv)
        .with_theme(theme)
        .with_on_click(data_wrapper.clone(), on_button_click)
        .dom()
        .with_css(SPACED);

    Dom checkbox = CheckBox::create(d->checkbox_checked)
        .with_theme(theme)
        .with_on_toggle(
            data_wrapper.clone(),
            on_checkbox_toggle)
        .dom()
        .with_css(SPACED);

    Dom progress = ProgressBar::create(d->progress_value)
        .with_theme(theme)
        .dom()
        .with_css(SPACED);

    Dom text_input = TextInput::create()
        .with_placeholder("Enter text here..."sv)
        .with_theme(theme)
        .dom()
        .with_css(SPACED);

    ColorU color = ColorU::create(100, 150, 200, 255);
    Dom color_input = ColorInput::create(color)
        .dom()
        .with_css(SPACED);

    Dom number_input = NumberInput::create(42.0f)
        .dom()
        .with_css(SPACED);

    Dom content = Dom::create_div()
        .with_css("flex-grow:1;overflow:auto;padding:20px;"
                  "background:white;"sv)
        .with_child(std::move(button))
        .with_child(std::move(checkbox))
        .with_child(std::move(progress))
        .with_child(std::move(text_input))
        .with_child(std::move(color_input))
        .with_child(std::move(number_input))
        .with_child(file_browser(data_wrapper, *d));

    Dom body = Dom::create_body();
    body = body.with_css("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"sv);
    body = body.with_child(ribbon(data_wrapper, d->active_tab));
    body = body.with_child(std::move(content));
    return body;
}

static WindowCreateOptions window_options() {
    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    auto& state = window.inner().window_state;
    state.title = az_string_from_literal("Azul Widgets");
    state.size.dimensions.width = 900.0f;
    state.size.dimensions.height = 620.0f;
    return window;
}

int main() {
    RefAny data = RefAny::create(WidgetShowcase());
    App app = App::create(std::move(data), AppConfig::create());
    app.run(window_options());
    return 0;
}
