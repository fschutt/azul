const std = @import("std");
const azul = @import("azul.zig");

const zoom_button_css =
    "width: 30px; height: 30px; line-height: 30px; " ++
    "text-align: center; background: white; " ++
    "color: #333333; border: 1px solid #b0b0b0; " ++
    "border-radius: 6px; margin-right: 6px; " ++
    "font-size: 18px; cursor: pointer;";

const MapState = struct {
    viewport: azul.MapViewport,
    tiles: azul.HttpClient,
    workers: azul.ThreadPool,

    pub fn deinit(self: *MapState) void {
        self.tiles.deinit();
        self.workers.deinit();
    }
};

const Ref = azul.ReflectModel(MapState).Ref;

fn newState() MapState {
    var viewport = azul.MapViewport.createDefault();
    viewport.setCentreLatDeg(48.2082);
    viewport.setCentreLonDeg(16.3738);
    viewport.setZoom(6.0);
    viewport.setBearingDeg(0.0);
    viewport.setPitchDeg(0.0);
    const config = azul.HttpClientConfig.create();
    return .{
        .viewport = viewport,
        .tiles = azul.HttpClient.create(config),
        .workers = azul.ThreadPool.create(4),
    };
}

fn click() azul.EventFilter.Raw {
    return azul.EventFilter.hover(
        azul.C.AzHoverEventFilter_MouseUp,
    );
}

fn label(text: []const u8, css: []const u8) azul.Dom {
    var span = azul.Dom.createSpanWithText(text);
    return span.withCss(css);
}

fn zoomButton(
    glyph: []const u8,
    name: []const u8,
    model: Ref,
    callback: anytype,
) azul.Dom {
    var button = label(glyph, zoom_button_css);
    button.addCallback(click(), model.clone(), callback);
    const info = azul.AccessibilityInfo.named(
        name,
        azul.C.AzAccessibilityRole_PushButton,
    );
    return button.withAccessibilityInfo(info);
}

fn changeZoom(model: Ref, delta: f32) azul.Update {
    const state = model.get();
    const zoom = state.viewport.getZoom() + delta;
    state.viewport.setZoom(std.math.clamp(zoom, 1.0, 14.0));
    return .RefreshDom;
}

fn onZoomIn(model: Ref, _: azul.CallbackInfo) azul.Update {
    return changeZoom(model, 1.0);
}

fn onZoomOut(model: Ref, _: azul.CallbackInfo) azul.Update {
    return changeZoom(model, -1.0);
}

fn onMapMount(
    model: Ref,
    _: azul.CallbackInfo,
    setup: azul.MapSetup,
) azul.MapSetup {
    const state = model.get();
    var result = setup;
    result.setHttpClient(state.tiles.clone());
    result.setThreadPool(state.workers.clone());
    result.setMaxInFlight(8);
    return result;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) !azul.Dom {
    const state = model.get();
    const page = std.heap.page_allocator;
    var arena = std.heap.ArenaAllocator.init(page);
    defer arena.deinit();
    const allocator = arena.allocator();

    const layer = azul.MapTileLayer.createDefault();
    const credit = try layer.getAttribution(allocator);

    var map = azul.MapWidget.create(layer);
    map = map.withTheme(azul.C.AzMapTheme_System);
    map.setViewport(state.viewport);
    map.setOnMount(model.clone(), onMapMount);
    var map_dom = map.dom();
    map_dom.setCss("width: 100%; height: 100%;");

    const zoom = try std.fmt.allocPrint(
        allocator,
        "vector tiles over HTTPS   -   zoom {d:.0}",
        .{state.viewport.getZoom()},
    );
    var header = azul.Dom.createDiv();
    header.setCss(
        "display: flex; flex-direction: row; " ++
            "align-items: center; padding: 10px 14px; " ++
            "background: #2f3b4f; color: white;",
    );
    header.addChild(label(
        "Azul Maps",
        "font-size: 17px; font-weight: bold; " ++
            "margin-right: 14px;",
    ));
    header.addChild(label(
        zoom,
        "font-size: 12px; color: #c7d0dc;",
    ));

    var controls = azul.Dom.createDiv();
    controls.setCss(
        "position: absolute; left: 12px; top: 12px; " ++
            "display: flex; flex-direction: row;",
    );
    controls.addChild(
        zoomButton("+", "Zoom in", model, onZoomIn),
    );
    controls.addChild(
        zoomButton("-", "Zoom out", model, onZoomOut),
    );

    var frame = azul.Dom.createDiv();
    frame.setCss(
        "flex-grow: 1; margin: 12px; border-radius: 14px; " ++
            "overflow: hidden; border: 1px solid #c3cad4; " ++
            "background: #dfe5ec; position: relative;",
    );
    frame.addChild(map_dom);
    frame.addChild(controls);

    const footer = label(
        credit,
        "padding: 6px 14px; background: #f7f9fb; " ++
            "border-top: 1px solid #d3d9e2; " ++
            "color: #55606e; font-size: 11px;",
    );

    var body = azul.Dom.createBody();
    body.setCss(
        "display: flex; flex-direction: column; " ++
            "height: 100%; margin: 0; padding: 0; " ++
            "background: #eef1f5; font-family: sans-serif;",
    );
    body.addChild(header);
    body.addChild(frame);
    body.addChild(footer);
    return body;
}

pub fn main() void {
    var window = azul.WindowCreateOptions.create(layout);
    var state = window.getWindowState();
    state.setTitle("Azul Maps");
    var size = state.getSize();
    size.setDimensions(azul.LogicalSize.create(900.0, 620.0));
    state.setSize(size);
    window.setWindowState(state);

    const config = azul.AppConfig.create();
    var app = azul.App.create(newState(), config);
    app.run(window);
}
