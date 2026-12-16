#ifndef _WIN32
#define _POSIX_C_SOURCE 200809L
#endif
#include "azul.h"
#include <stdio.h>
#include <string.h>

typedef struct {
    AzMapViewport viewport;
    AzHttpClient tiles;
    AzThreadPool workers;
} MapState;

void MapState_destructor(void* p) {
    MapState* s = (MapState*)p;
    AzHttpClient_delete(&s->tiles);
    AzThreadPool_delete(&s->workers);
}
AZ_REFLECT(MapState, MapState_destructor);

static AzString str(const char* s) {
    return AzString_copyFromBytes(
        (const uint8_t*)s,
        0,
        strlen(s));
}

static AzDom styled_div(const char* css) {
    AzDom d = AzDom_createDiv();
    AzDom_setCss(&d, str(css));
    return d;
}

static AzDom label(const char* text, const char* css) {
    AzDom d = AzDom_createSpanWithText(str(text));
    AzDom_setCss(&d, str(css));
    return d;
}

static AzDom zoom_button(
    const char* glyph,
    const char* name,
    AzRefAny data,
    AzCallbackType cb) {
    AzDom b = label(
        glyph,
        "width: 30px; height: 30px; line-height: 30px; "
        "text-align: center; background: white; "
        "color: #333333; border: 1px solid #b0b0b0; "
        "border-radius: 6px; margin-right: 6px; "
        "font-size: 18px; cursor: pointer;");
    AzEventFilter filter =
        AzEventFilter_hover(AzHoverEventFilter_mouseUp());
    AzDom_addCallback(&b, filter, data, cb);
    AzAccessibilityInfo access = AzAccessibilityInfo_named(
        str(name),
        AzAccessibilityRole_PushButton);
    return AzDom_withAccessibilityInfo(b, access);
}

static AzUpdate change_zoom(AzRefAny data, float delta) {
    MapStateRefMut m = MapStateRefMut_create(&data);
    if (!MapState_downcastMut(&data, &m)) {
        return AzUpdate_DoNothing;
    }
    float zoom = m.ptr->viewport.zoom + delta;
    if (zoom < 1.0f) {
        zoom = 1.0f;
    }
    if (zoom > 14.0f) {
        zoom = 14.0f;
    }
    m.ptr->viewport.zoom = zoom;
    MapStateRefMut_delete(&m);
    return AzUpdate_RefreshDom;
}

AzUpdate on_zoom_in(AzRefAny data, AzCallbackInfo info) {
    (void)info;
    return change_zoom(data, 1.0f);
}

AzUpdate on_zoom_out(AzRefAny data, AzCallbackInfo info) {
    (void)info;
    return change_zoom(data, -1.0f);
}

AzMapSetup on_map_mount(
    AzRefAny data,
    AzCallbackInfo info,
    AzMapSetup setup) {
    (void)info;
    MapStateRef m = MapStateRef_create(&data);
    if (!MapState_downcastRef(&data, &m)) {
        return setup;
    }
    setup = AzMapSetup_withHttpClient(
        setup,
        AzHttpClient_clone(&m.ptr->tiles));
    setup = AzMapSetup_withThreadPool(
        setup,
        AzThreadPool_clone(&m.ptr->workers));
    setup = AzMapSetup_withMaxInFlight(setup, 8);
    MapStateRef_delete(&m);
    return setup;
}

static AzDom header_bar(float zoom) {
    char text[128];

    AzDom header = styled_div(
        "display: flex; flex-direction: row; "
        "align-items: center; padding: 10px 14px; "
        "background: #2f3b4f; color: white;");
    AzDom title = label(
        "Azul Maps",
        "font-size: 17px; font-weight: bold; "
        "margin-right: 14px;");
    AzDom_addChild(&header, title);
    snprintf(
        text,
        sizeof(text),
        "vector tiles over HTTPS   -   zoom %.0f",
        (double)zoom);
    AzDom_addChild(
        &header,
        label(text, "font-size: 12px; color: #c7d0dc;"));
    return header;
}

static AzDom zoom_controls(AzRefAny* data) {
    AzDom controls = styled_div(
        "position: absolute; left: 12px; top: 12px; "
        "display: flex; flex-direction: row;");
    AzDom zoom_in = zoom_button(
        "+",
        "Zoom in",
        AzRefAny_clone(data),
        on_zoom_in);
    AzDom zoom_out = zoom_button(
        "-",
        "Zoom out",
        AzRefAny_clone(data),
        on_zoom_out);
    AzDom_addChild(&controls, zoom_in);
    AzDom_addChild(&controls, zoom_out);
    return controls;
}

AzDom layout(AzRefAny data, AzLayoutCallbackInfo info) {
    (void)info;
    MapStateRef m = MapStateRef_create(&data);
    if (!MapState_downcastRef(&data, &m)) {
        return AzDom_createBody();
    }
    AzMapViewport viewport = m.ptr->viewport;
    MapStateRef_delete(&m);

    AzMapTileLayer layer = AzMapTileLayer_createDefault();
    AzString credit = AzString_clone(&layer.attribution);

    AzMapWidget widget = AzMapWidget_create(layer);
    widget = AzMapWidget_withTheme(widget, AzMapTheme_System);
    widget = AzMapWidget_withViewport(widget, viewport);
    widget = AzMapWidget_withOnMount(
        widget,
        AzRefAny_clone(&data),
        on_map_mount);

    AzDom map = AzMapWidget_dom(widget);
    AzDom_setCss(&map, str("width: 100%; height: 100%;"));

    AzDom body = styled_div(
        "display: flex; flex-direction: column; "
        "height: 100%; margin: 0; padding: 0; "
        "background: #eef1f5; font-family: sans-serif;");
    AzDom_addChild(&body, header_bar(viewport.zoom));

    AzDom frame = styled_div(
        "flex-grow: 1; margin: 12px; border-radius: 14px; "
        "overflow: hidden; border: 1px solid #c3cad4; "
        "background: #dfe5ec; position: relative;");
    AzDom_addChild(&frame, map);
    AzDom_addChild(&frame, zoom_controls(&data));
    AzDom_addChild(&body, frame);

    AzDom footer = AzDom_createSpanWithText(credit);
    AzDom_setCss(
        &footer,
        str("padding: 6px 14px; background: #f7f9fb; "
            "border-top: 1px solid #d3d9e2; "
            "color: #55606e; font-size: 11px;"));
    AzDom_addChild(&body, footer);

    return body;
}

int main(void) {
    MapState model;
    memset(&model, 0, sizeof(model));
    model.viewport.centre_lat_deg = 48.2082;
    model.viewport.centre_lon_deg = 16.3738;
    model.viewport.zoom = 6.0f;
    model.viewport.bearing_deg = 0.0f;
    model.viewport.pitch_deg = 0.0f;
    model.tiles = AzHttpClient_create(
        AzHttpClientConfig_create());
    model.workers = AzThreadPool_create(4);

    AzRefAny data = MapState_upcast(model);

    AzWindowCreateOptions window =
        AzWindowCreateOptions_create(layout);
    window.window_state.title = str("Azul Maps");
    window.window_state.size.dimensions.width = 900.0;
    window.window_state.size.dimensions.height = 620.0;

    AzAppConfig config = AzAppConfig_create();
    AzApp app = AzApp_create(data, config);
    AzApp_run(&app, window);
    AzApp_delete(&app);
    return 0;
}
