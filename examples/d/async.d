import azul;
import std.algorithm : max, min;
import std.format : format;

enum zoomButtonCss =
    "width: 30px; height: 30px; line-height: 30px; " ~
    "text-align: center; background: white; " ~
    "color: #333333; border: 1px solid #b0b0b0; " ~
    "border-radius: 6px; margin-right: 6px; " ~
    "font-size: 18px; cursor: pointer;";

final class MapState
{
    MapViewport viewport;
    HttpClient tiles;
    ThreadPool workers;

    this()
    {
        viewport = MapViewport.defaultValue();
        viewport.centreLatDeg = 48.2082;
        viewport.centreLonDeg = 16.3738;
        viewport.zoom = 6.0;
        viewport.bearingDeg = 0.0;
        viewport.pitchDeg = 0.0;
        tiles = HttpClient(HttpClientConfig());
        workers = ThreadPool(4);
    }
}

alias Callback = Update function(MapState, CallbackInfo);

Dom label(string text, string css)
{
    return Dom.spanWithText(text).withCss(css);
}

Dom zoomButton(
    string glyph, string name, MapState data, Callback callback)
{
    auto role = AccessibilityRole.pushButton;
    auto info = AccessibilityInfo.named(name, role);
    return label(glyph, zoomButtonCss)
        .withCallback(
            EventFilter.hover(HoverEventFilter.mouseUp),
            data,
            callback)
        .withAccessibilityInfo(info);
}

Update changeZoom(MapState data, double delta)
{
    auto zoom = data.viewport.zoom + delta;
    data.viewport.zoom = max(1.0, min(14.0, zoom));
    return Update.refreshDom;
}

Update onZoomIn(MapState data, CallbackInfo info)
{
    return changeZoom(data, 1.0);
}

Update onZoomOut(MapState data, CallbackInfo info)
{
    return changeZoom(data, -1.0);
}

MapSetup onMapMount(
    MapState data, CallbackInfo info, MapSetup setup)
{
    return setup
        .withHttpClient(data.tiles.dup())
        .withThreadPool(data.workers.dup())
        .withMaxInFlight(8);
}

Dom layout(MapState data, LayoutCallbackInfo info)
{
    auto layer = MapTileLayer.defaultValue();
    auto credit = layer.attribution;

    auto map = MapWidget(layer)
        .withTheme(MapTheme.system)
        .withViewport(data.viewport)
        .withOnMount(data, &onMapMount)
        .dom()
        .withCss("width: 100%; height: 100%;");

    auto header = Dom.div()
        .withCss(
            "display: flex; flex-direction: row; " ~
            "align-items: center; padding: 10px 14px; " ~
            "background: #2f3b4f; color: white;")
        .withChild(label(
            "Azul Maps",
            "font-size: 17px; font-weight: bold; " ~
            "margin-right: 14px;"))
        .withChild(label(
            format(
                "vector tiles over HTTPS   -   zoom %.0f",
                data.viewport.zoom),
            "font-size: 12px; color: #c7d0dc;"));

    auto controls = Dom.div()
        .withCss(
            "position: absolute; left: 12px; top: 12px; " ~
            "display: flex; flex-direction: row;")
        .withChild(
            zoomButton("+", "Zoom in", data, &onZoomIn))
        .withChild(
            zoomButton("-", "Zoom out", data, &onZoomOut));

    auto frame = Dom.div()
        .withCss(
            "flex-grow: 1; margin: 12px; " ~
            "border-radius: 14px; overflow: hidden; " ~
            "border: 1px solid #c3cad4; " ~
            "background: #dfe5ec; position: relative;")
        .withChild(map)
        .withChild(controls);

    auto footer = label(
        credit,
        "padding: 6px 14px; background: #f7f9fb; " ~
        "border-top: 1px solid #d3d9e2; " ~
        "color: #55606e; font-size: 11px;");

    return Dom.body()
        .withCss(
            "display: flex; flex-direction: column; " ~
            "height: 100%; margin: 0; padding: 0; " ~
            "background: #eef1f5; font-family: sans-serif;")
        .withChild(header)
        .withChild(frame)
        .withChild(footer);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    window.windowState.title = "Azul Maps";
    window.windowState.size.dimensions = LogicalSize(900, 620);
    auto app = App(new MapState, AppConfig());
    app.run(window);
}
