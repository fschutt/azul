#include "azul20.hpp"
#include <string>
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

struct MyDataModel {
    uint32_t counter;
};

static_assert(ReflectableModel<MyDataModel>);

ffi::Update on_click(ffi::RefAny data, ffi::CallbackInfo);

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_ref<MyDataModel>();
    if (!d) return Dom::create_body();

    String text(std::to_string(d->counter));
    Dom label = Dom::create_p_with_text(std::move(text))
        .with_css("font-size: 32px; margin: 0;"sv);

    Dom button = Button::create("Increase counter"sv)
        .with_button_type(ButtonType::Primary)
        .with_on_click(data_wrapper.clone(), on_click)
        .dom();

    return Dom::create_body()
        .with_child(std::move(label))
        .with_child(std::move(button));
}

ffi::Update on_click(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<MyDataModel>();
    if (!d) return Update::DoNothing;
    d->counter += 1;
    return Update::RefreshDom;
}

int main() {
    MyDataModel model = { 5 };
    RefAny data = RefAny::create(std::move(model));

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
