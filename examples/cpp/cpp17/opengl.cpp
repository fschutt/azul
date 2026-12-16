#include "azul17.hpp"
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <string>
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

struct OpenGlState {
    float rotation_deg = 0.0f;
    float step_deg = 15.0f;
};

static ffi::EventFilter click() {
    return EventFilter::hover(HoverEventFilter::MouseUp);
}

template <class... Args>
static std::string format(const char* pattern, Args... args) {
    int size = std::snprintf(nullptr, 0, pattern, args...);
    std::string text(size, '\0');
    std::snprintf(text.data(), size + 1, pattern, args...);
    return text;
}

static Dom button(
    std::string_view text,
    RefAny data,
    CallbackType callback) {
    return Dom::create_div()
        .with_css("padding:6px 14px;margin-right:8px;"
                  "background:#2d3f5e;color:white;"
                  "border:1px solid #4a6a9e;font-size:12px;"
                  "cursor:pointer;"sv)
        .with_child(Dom::create_p_with_text(text))
        .with_callback(click(), std::move(data), callback);
}

ffi::Update on_rotate(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<OpenGlState>();
    if (!d) return Update::DoNothing;
    float turned = d->rotation_deg + d->step_deg;
    d->rotation_deg = std::fmod(turned, 360.0f);
    return Update::RefreshDom;
}

ffi::Update on_faster(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<OpenGlState>();
    if (!d) return Update::DoNothing;
    d->step_deg = std::min(90.0f, d->step_deg + 5.0f);
    return Update::RefreshDom;
}

ffi::Update on_slower(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_mut<OpenGlState>();
    if (!d) return Update::DoNothing;
    d->step_deg = std::max(5.0f, d->step_deg - 5.0f);
    return Update::RefreshDom;
}

static Dom quad(float rotation_deg) {
    std::string css = format(
        "width:160px;height:160px;background:#39c0ed;"
        "border-radius:12px;"
        "box-shadow:0px 0px 24px rgba(0,0,0,0.6);"
        "transform:rotate(%.0fdeg);",
        rotation_deg);
    return Dom::create_div().with_css(css);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    auto* d = data_wrapper.downcast_ref<OpenGlState>();
    if (!d) return Dom::create_body();

    Dom title = Dom::create_div()
        .with_css("color:white;font-size:22px;"
                  "margin-bottom:16px;"sv)
        .with_child(Dom::create_p_with_text(
            "OpenGL Integration Demo"sv));

    Dom stage = Dom::create_div()
        .with_css("flex-grow:1;min-height:280px;"
                  "border-radius:10px;background:#222222;"
                  "display:flex;align-items:center;"
                  "justify-content:center;"
                  "margin-bottom:16px;"sv)
        .with_child(quad(d->rotation_deg));

    std::string readout = format(
        "%.0f deg   step %.0f deg",
        d->rotation_deg,
        d->step_deg);

    Dom controls = Dom::create_div()
        .with_css("display:flex;flex-direction:row;"
                  "align-items:center;"sv)
        .with_child(button(
            "Rotate"sv,
            data_wrapper.clone(),
            on_rotate))
        .with_child(button(
            "Faster"sv,
            data_wrapper.clone(),
            on_faster))
        .with_child(button(
            "Slower"sv,
            data_wrapper.clone(),
            on_slower))
        .with_child(Dom::create_div()
            .with_css("color:#9fb0c4;font-size:12px;"sv)
            .with_child(Dom::create_p_with_text(readout)));

    return Dom::create_body()
        .with_css("display:flex;flex-direction:column;"
                  "height:100%;padding:20px;"
                  "background:#16213e;"
                  "font-family:sans-serif;"sv)
        .with_child(std::move(title))
        .with_child(std::move(stage))
        .with_child(std::move(controls));
}

int main() {
    RefAny data = RefAny::create(OpenGlState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
