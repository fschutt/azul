package com.azul;

import com.azul.AzulHostInvoker.CallbackWithData;

public class Async {
    private static final String ZOOM_BUTTON =
        "width: 30px; height: 30px; line-height: 30px; "
        + "text-align: center; background: white; "
        + "color: #333333; border: 1px solid #b0b0b0; "
        + "border-radius: 6px; margin-right: 6px; "
        + "font-size: 18px; cursor: pointer;";

    static class State {
        AzMapViewport.ByValue viewport;
        HttpClient tiles;
        ThreadPool workers;

        State() {
            viewport = AzMapViewport.createDefault();
            viewport.centre_lat_deg = 48.2082;
            viewport.centre_lon_deg = 16.3738;
            viewport.zoom = 6.0f;
            viewport.bearing_deg = 0.0f;
            viewport.pitch_deg = 0.0f;
            var config = HttpClientConfig.create();
            tiles = HttpClient.create(config);
            workers = ThreadPool.create(4);
        }
    }

    public static void main(String[] args) {
        var model = new State();
        var app = App.create(model, Async::layout);
        try (app) {
            var options = WindowCreateOptions.create();
            options.editWindowState(window -> {
                window.setTitle("Azul Maps");
                window.editSize(size -> {
                    size.dimensions.width = 900.0f;
                    size.dimensions.height = 620.0f;
                });
            });
            app.run(options);
        }
    }

    private static AzEventFilter.ByValue click() {
        return EventFilterHelpers.hover(
            HoverEventFilter.MouseUp.value);
    }

    private static Dom div(String css) {
        return Dom.createDiv().withCss(css);
    }

    private static Dom label(String text, String css) {
        return Dom.createSpanWithText(text).withCss(css);
    }

    private static Dom zoomButton(
            String glyph,
            String name,
            State data,
            CallbackWithData<State> callback) {
        var role = AccessibilityRole.PushButton.value;
        return label(glyph, ZOOM_BUTTON)
            .withCallback(click(), data, callback)
            .withAccessibilityInfo(
                AccessibilityInfo.named(name, role));
    }

    private static Update changeZoom(State data, float delta) {
        var viewport = data.viewport;
        float zoom = Math.min(14.0f, viewport.zoom + delta);
        viewport.zoom = Math.max(1.0f, zoom);
        return Update.RefreshDom;
    }

    static Update onZoomIn(State data, CallbackInfo info) {
        return changeZoom(data, 1.0f);
    }

    static Update onZoomOut(State data, CallbackInfo info) {
        return changeZoom(data, -1.0f);
    }

    static MapSetup onMapMount(
            State data, CallbackInfo info, MapSetup setup) {
        return setup
            .withHttpClient(data.tiles.clone_())
            .withThreadPool(data.workers.clone_())
            .withMaxInFlight(8);
    }

    static Dom layout(State data, LayoutCallbackInfo info) {
        var layer = MapTileLayer.createDefault();
        var credit = layer.getAttribution();

        var mapDom = MapWidget.create(layer)
            .withTheme(MapTheme.System.value)
            .withViewport(data.viewport)
            .withOnMount(data, Async::onMapMount)
            .dom()
            .withCss("width: 100%; height: 100%;");

        var header = div("display: flex; flex-direction: row; "
                + "align-items: center; padding: 10px 14px; "
                + "background: #2f3b4f; color: white;")
            .withChild(label("Azul Maps",
                "font-size: 17px; font-weight: bold; "
                + "margin-right: 14px;"))
            .withChild(label(String.format(
                "vector tiles over HTTPS   -   zoom %.0f",
                data.viewport.zoom),
                "font-size: 12px; color: #c7d0dc;"));

        var controls = div("position: absolute; left: 12px; "
                + "top: 12px; display: flex; "
                + "flex-direction: row;")
            .withChild(zoomButton(
                "+", "Zoom in", data, Async::onZoomIn))
            .withChild(zoomButton(
                "-", "Zoom out", data, Async::onZoomOut));

        var frame = div("flex-grow: 1; margin: 12px; "
                + "border-radius: 14px; overflow: hidden; "
                + "border: 1px solid #c3cad4; "
                + "background: #dfe5ec; position: relative;")
            .withChild(mapDom)
            .withChild(controls);

        var footer = label(credit,
            "padding: 6px 14px; background: #f7f9fb; "
            + "border-top: 1px solid #d3d9e2; "
            + "color: #55606e; font-size: 11px;");

        return Dom.createBody()
            .withCss("display: flex; flex-direction: column; "
                + "height: 100%; margin: 0; padding: 0; "
                + "background: #eef1f5; "
                + "font-family: sans-serif;")
            .withChild(header)
            .withChild(frame)
            .withChild(footer);
    }
}
