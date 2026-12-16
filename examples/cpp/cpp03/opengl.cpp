#include "azul03.hpp"
#include <algorithm>
#include <cmath>
#include <cstdarg>
#include <cstdio>
#include <string>

using namespace azul;

struct OpenGlState {
    float rotation_deg;
    float step_deg;

    OpenGlState() : rotation_deg(0.0f), step_deg(15.0f) {}
};

AZ_REFLECT(OpenGlState)

static std::string format(const char* pattern, ...) {
    char text[512];
    va_list args;
    va_start(args, pattern);
    std::vsnprintf(text, sizeof(text), pattern, args);
    va_end(args);
    return text;
}

static ffi::EventFilter click() {
    return EventFilter::hover(HoverEventFilter::MouseUp);
}

static Dom button(
    const char* text,
    RefAny data,
    CallbackType callback) {
    return Dom::create_div()
        .with_css(String("padding:6px 14px;margin-right:8px;"
                         "background:#2d3f5e;color:white;"
                         "border:1px solid #4a6a9e;"
                         "font-size:12px;cursor:pointer;"))
        .with_child(Dom::create_p_with_text(String(text)))
        .with_callback(click(), data, callback);
}

ffi::Update on_rotate(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    OpenGlState* d = OpenGlState_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    float turned = d->rotation_deg + d->step_deg;
    d->rotation_deg = std::fmod(turned, 360.0f);
    return Update::RefreshDom;
}

ffi::Update on_faster(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    OpenGlState* d = OpenGlState_downcast_mut(data_wrapper);
    if (!d) return Update::DoNothing;
    d->step_deg = std::min(90.0f, d->step_deg + 5.0f);
    return Update::RefreshDom;
}

ffi::Update on_slower(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    OpenGlState* d = OpenGlState_downcast_mut(data_wrapper);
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
    return Dom::create_div().with_css(String(css.c_str()));
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    const OpenGlState* d =
        OpenGlState_downcast_ref(data_wrapper);
    if (!d) return Dom::create_body().release();

    Dom title = Dom::create_div()
        .with_css(String("color:white;font-size:22px;"
                         "margin-bottom:16px;"))
        .with_child(Dom::create_p_with_text(
            String("OpenGL Integration Demo")));

    Dom stage = Dom::create_div()
        .with_css(String("flex-grow:1;min-height:280px;"
                         "border-radius:10px;"
                         "background:#222222;display:flex;"
                         "align-items:center;"
                         "justify-content:center;"
                         "margin-bottom:16px;"))
        .with_child(quad(d->rotation_deg));

    std::string readout = format(
        "%.0f deg   step %.0f deg",
        d->rotation_deg,
        d->step_deg);

    Dom controls = Dom::create_div()
        .with_css(String("display:flex;flex-direction:row;"
                         "align-items:center;"))
        .with_child(button(
            "Rotate",
            data_wrapper.clone(),
            on_rotate))
        .with_child(button(
            "Faster",
            data_wrapper.clone(),
            on_faster))
        .with_child(button(
            "Slower",
            data_wrapper.clone(),
            on_slower))
        .with_child(Dom::create_div()
            .with_css(String("color:#9fb0c4;font-size:12px;"))
            .with_child(Dom::create_p_with_text(
                String(readout.c_str()))));

    return Dom::create_body()
        .with_css(String("display:flex;flex-direction:column;"
                         "height:100%;padding:20px;"
                         "background:#16213e;"
                         "font-family:sans-serif;"))
        .with_child(title)
        .with_child(stage)
        .with_child(controls)
        .release();
}

int main() {
    RefAny data = OpenGlState_upcast(OpenGlState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
