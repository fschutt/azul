#include "azul03.hpp"

using namespace azul;

struct WidgetShowcase {
    size_t active_tab;
    float progress_value;
    bool checkbox_checked;

    WidgetShowcase()
        : active_tab(0),
          progress_value(25.0f),
          checkbox_checked(false) {}
};

AZ_REFLECT(WidgetShowcase)

static const char* const SPACED = "margin-bottom:10px;";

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

static RibbonAppButton file_button() {
    return RibbonAppButton::create(String("FILE"));
}

static Dom ribbon(const WidgetShowcase& showcase) {
    RibbonTabVec tabs = RibbonTabVec::from_item(home_tab());
    return Ribbon::create(tabs)
        .with_app_button(file_button())
        .with_active_tab(showcase.active_tab)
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
        .with_child(number_input);

    return Dom::create_body()
        .with_css(String("display:flex;flex-direction:column;"
                         "height:100%;margin:0;padding:0;"
                         "font-family:sans-serif;"))
        .with_child(ribbon(*d))
        .with_child(content)
        .release();
}

int main() {
    RefAny data = WidgetShowcase_upcast(WidgetShowcase());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
