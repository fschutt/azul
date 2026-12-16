using System;
using Azul;

const string ZoomButtonStyle =
    "width: 30px; height: 30px; line-height: 30px; " +
    "text-align: center; background: white; " +
    "color: #333333; border: 1px solid #b0b0b0; " +
    "border-radius: 6px; margin-right: 6px; " +
    "font-size: 18px; cursor: pointer;";
const string HeaderStyle =
    "display: flex; flex-direction: row; " +
    "align-items: center; padding: 10px 14px; " +
    "background: #2f3b4f; color: white;";
const string HeadingStyle =
    "font-size: 17px; font-weight: bold; margin-right: 14px;";
const string SubtitleStyle = "font-size: 12px; color: #c7d0dc;";
const string ControlsStyle =
    "position: absolute; left: 12px; top: 12px; " +
    "display: flex; flex-direction: row;";
const string FrameStyle =
    "flex-grow: 1; margin: 12px; border-radius: 14px; " +
    "overflow: hidden; border: 1px solid #c3cad4; " +
    "background: #dfe5ec; position: relative;";
const string FooterStyle =
    "padding: 6px 14px; background: #f7f9fb; " +
    "border-top: 1px solid #d3d9e2; " +
    "color: #55606e; font-size: 11px;";
const string PageStyle =
    "display: flex; flex-direction: column; " +
    "height: 100%; margin: 0; padding: 0; " +
    "background: #eef1f5; font-family: sans-serif;";

var window = WindowCreateOptions.Create<MapState>(Layout);
var state = window.WindowState;
state.Title = "Azul Maps";
var size = state.Size;
size.dimensions.width = 900;
size.dimensions.height = 620;
state.Size = size;

using var app = App.Create(new MapState(), AppConfig.Create());
app.Run(window);

static Dom Label(string text, string css) =>
    Dom.CreateSpanWithText(text).WithCss(css);

static Dom ZoomButton(
    string glyph,
    string name,
    MapState data,
    HostInvoker.CallbackWithData<MapState> callback)
{
    var info = AccessibilityInfo.Named(
        name,
        AccessibilityRole.PushButton);
    return Label(glyph, ZoomButtonStyle)
        .WithCallback(
            EventFilterHelpers.Hover(HoverEventFilter.MouseUp),
            data,
            callback)
        .WithAccessibilityInfo(info);
}

static Update ChangeZoom(MapState data, float delta)
{
    var zoom = data.Viewport.zoom + delta;
    data.Viewport.zoom = Math.Max(1f, Math.Min(14f, zoom));
    return Update.RefreshDom;
}

static Update OnZoomIn(MapState data, CallbackInfo info) =>
    ChangeZoom(data, 1f);

static Update OnZoomOut(MapState data, CallbackInfo info) =>
    ChangeZoom(data, -1f);

static MapSetup OnMapMount(
    MapState data,
    CallbackInfo info,
    MapSetup setup) =>
    setup
        .WithHttpClient(data.Tiles.Clone())
        .WithThreadPool(data.Workers.Clone())
        .WithMaxInFlight(8);

static Dom Layout(MapState data, LayoutCallbackInfo info)
{
    var layer = MapTileLayer.CreateDefault();
    var credit = layer.Attribution;

    var mapDom = MapWidget.Create(layer)
        .WithTheme(MapTheme.System)
        .WithViewport(data.Viewport)
        .OnMount(data, OnMapMount)
        .Dom()
        .WithCss("width: 100%; height: 100%;");

    var subtitle =
        "vector tiles over HTTPS   -   " +
        $"zoom {data.Viewport.zoom:F0}";
    var header = Dom.CreateDiv()
        .WithCss(HeaderStyle)
        .WithChild(Label("Azul Maps", HeadingStyle))
        .WithChild(Label(subtitle, SubtitleStyle));

    var zoomIn = ZoomButton("+", "Zoom in", data, OnZoomIn);
    var zoomOut = ZoomButton("-", "Zoom out", data, OnZoomOut);
    var controls = Dom.CreateDiv()
        .WithCss(ControlsStyle)
        .WithChild(zoomIn)
        .WithChild(zoomOut);

    var frame = Dom.CreateDiv()
        .WithCss(FrameStyle)
        .WithChild(mapDom)
        .WithChild(controls);

    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(header)
        .WithChild(frame)
        .WithChild(Label(credit, FooterStyle));
}

class MapState
{
    public AzMapViewport Viewport;
    public HttpClient Tiles;
    public ThreadPool Workers;

    public MapState()
    {
        Viewport = AzMapViewport.CreateDefault();
        Viewport.centre_lat_deg = 48.2082;
        Viewport.centre_lon_deg = 16.3738;
        Viewport.zoom = 6;
        Viewport.bearing_deg = 0;
        Viewport.pitch_deg = 0;
        Tiles = HttpClient.Create(HttpClientConfig.Create());
        Workers = ThreadPool.Create(4);
    }
}
