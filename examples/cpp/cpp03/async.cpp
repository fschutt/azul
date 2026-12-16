#include "azul03.hpp"
#include <algorithm>
#include <cstdarg>
#include <cstdio>
#include <string>

using namespace azul;

struct MapState {
    ffi::MapViewport viewport;
    HttpClient tiles;
    ThreadPool workers;
};

AZ_REFLECT(MapState)

static const char* const ZOOM_BUTTON =
    "width: 30px; height: 30px; line-height: 30px; "
    "text-align: center; background: white; "
    "color: #333333; border: 1px solid #b0b0b0; "
    "border-radius: 6px; margin-right: 6px; "
    "font-size: 18px; cursor: pointer;";

static std::string format(const char* pattern, ...) {
    char text[256];
    va_list args;
    va_start(args, pattern);
    std::vsnprintf(text, sizeof(text), pattern, args);
    va_end(args);
    return text;
}

static ffi::EventFilter click() {
    return EventFilter::hover(HoverEventFilter::MouseUp);
}

static Dom label(const char* text, const char* css) {
    return Dom::create_span_with_text(String(text))
        .with_css(String(css));
}

static Dom zoom_button(
    const char* glyph,
    const char* name,
    RefAny data,
    CallbackType callback) {
    return label(glyph, ZOOM_BUTTON)
        .with_callback(click(), data, callback)
        .with_accessibility_info(AccessibilityInfo::named(
            String(name),
            AccessibilityRole::PushButton));
}

static ffi::Update change_zoom(ffi::RefAny data, float delta) {
    RefAny data_wrapper(data);
    MapState* m = MapState_downcast_mut(data_wrapper);
    if (!m) return Update::DoNothing;
    float zoom = m->viewport.zoom + delta;
    m->viewport.zoom = std::max(1.0f, std::min(14.0f, zoom));
    return Update::RefreshDom;
}

ffi::Update on_zoom_in(ffi::RefAny data, ffi::CallbackInfo) {
    return change_zoom(data, 1.0f);
}

ffi::Update on_zoom_out(ffi::RefAny data, ffi::CallbackInfo) {
    return change_zoom(data, -1.0f);
}

ffi::MapSetup on_map_mount(
    ffi::RefAny data,
    ffi::CallbackInfo,
    ffi::MapSetup setup) {
    RefAny data_wrapper(data);
    MapSetup result(setup);
    const MapState* m = MapState_downcast_ref(data_wrapper);
    if (!m) return result.release();
    return result
        .with_http_client(m->tiles.clone())
        .with_thread_pool(m->workers.clone())
        .with_max_in_flight(8)
        .release();
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    const MapState* m = MapState_downcast_ref(data_wrapper);
    if (!m) return Dom::create_body().release();
    ffi::MapViewport viewport = m->viewport;

    MapTileLayer layer = MapTileLayer::createDefault();
    String credit(AzString_clone(&layer.inner().attribution));

    Dom map = MapWidget::create(layer)
        .with_theme(MapTheme::System)
        .with_viewport(viewport)
        .with_on_mount(data_wrapper.clone(), on_map_mount)
        .dom()
        .with_css(String("width: 100%; height: 100%;"));

    std::string zoom_text = format(
        "vector tiles over HTTPS   -   zoom %.0f",
        viewport.zoom);

    Dom header = Dom::create_div()
        .with_css(String("display: flex; flex-direction: row; "
                         "align-items: center; "
                         "padding: 10px 14px; "
                         "background: #2f3b4f; color: white;"))
        .with_child(label(
            "Azul Maps",
            "font-size: 17px; font-weight: bold; "
            "margin-right: 14px;"))
        .with_child(label(
            zoom_text.c_str(),
            "font-size: 12px; color: #c7d0dc;"));

    Dom controls = Dom::create_div()
        .with_css(String("position: absolute; left: 12px; "
                         "top: 12px; display: flex; "
                         "flex-direction: row;"))
        .with_child(zoom_button(
            "+",
            "Zoom in",
            data_wrapper.clone(),
            on_zoom_in))
        .with_child(zoom_button(
            "-",
            "Zoom out",
            data_wrapper.clone(),
            on_zoom_out));

    Dom frame = Dom::create_div()
        .with_css(String("flex-grow: 1; margin: 12px; "
                         "border-radius: 14px; "
                         "overflow: hidden; "
                         "border: 1px solid #c3cad4; "
                         "background: #dfe5ec; "
                         "position: relative;"))
        .with_child(map)
        .with_child(controls);

    Dom footer = Dom::create_span_with_text(credit)
        .with_css(String("padding: 6px 14px; "
                         "background: #f7f9fb; "
                         "border-top: 1px solid #d3d9e2; "
                         "color: #55606e; font-size: 11px;"));

    return Dom::create_body()
        .with_css(String("display: flex; "
                         "flex-direction: column; "
                         "height: 100%; margin: 0; "
                         "padding: 0; background: #eef1f5; "
                         "font-family: sans-serif;"))
        .with_child(header)
        .with_child(frame)
        .with_child(footer)
        .release();
}

int main() {
    MapState model = {
        MapViewport::createDefault().release(),
        HttpClient::create(HttpClientConfig::create()),
        ThreadPool::create(4)
    };
    model.viewport.centre_lat_deg = 48.2082;
    model.viewport.centre_lon_deg = 16.3738;
    model.viewport.zoom = 6.0f;
    model.viewport.bearing_deg = 0.0f;
    model.viewport.pitch_deg = 0.0f;
    RefAny data = MapState_upcast(model);

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    ffi::FullWindowState& state = window.inner().window_state;
    state.title = az_string_from_literal("Azul Maps");
    state.size.dimensions.width = 900.0f;
    state.size.dimensions.height = 620.0f;

    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
