#include "azul23.hpp"
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

struct WidgetShowcase {
    size_t active_tab = 0;
    float progress_value = 25.0f;
    bool checkbox_checked = false;
};

static constexpr auto SPACED = "margin-bottom:10px;"sv;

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

static Dom ribbon(const WidgetShowcase& showcase) {
    return Ribbon::create(RibbonTabVec::from_item(home_tab()))
        .with_app_button(RibbonAppButton::create("FILE"sv))
        .with_active_tab(showcase.active_tab)
        .dom();
}

ffi::Update on_button_click(
    ffi::RefAny data,
    ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<WidgetShowcase>();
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
    auto* d = data_wrapper.downcast_mut<WidgetShowcase>();
    if (!d) return Update::DoNothing;
    d->checkbox_checked = state.checked;
    return Update::RefreshDom;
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
        .with_child(std::move(number_input));

    Dom body = Dom::create_body();
    body = body.with_css("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"sv);
    body = body.with_child(ribbon(*d));
    body = body.with_child(std::move(content));
    return body;
}

int main() {
    RefAny data = RefAny::create(WidgetShowcase());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
