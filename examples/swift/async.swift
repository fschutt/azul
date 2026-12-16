import Foundation
import Azul

typealias Handler = (MapState, CallbackInfo) -> Update

let zoomButtonStyle =
    "width: 30px; height: 30px; line-height: 30px; " +
    "text-align: center; background: white; color: #333333; " +
    "border: 1px solid #b0b0b0; border-radius: 6px; " +
    "margin-right: 6px; font-size: 18px; cursor: pointer;"
let headingStyle =
    "font-size: 17px; font-weight: bold; " +
    "margin-right: 14px;"
let subtitleStyle = "font-size: 12px; color: #c7d0dc;"
let headerStyle =
    "display: flex; flex-direction: row; " +
    "align-items: center; padding: 10px 14px; " +
    "background: #2f3b4f; color: white;"
let controlsStyle =
    "position: absolute; left: 12px; top: 12px; " +
    "display: flex; flex-direction: row;"
let frameStyle =
    "flex-grow: 1; margin: 12px; border-radius: 14px; " +
    "overflow: hidden; border: 1px solid #c3cad4; " +
    "background: #dfe5ec; position: relative;"
let footerStyle =
    "padding: 6px 14px; background: #f7f9fb; " +
    "border-top: 1px solid #d3d9e2; " +
    "color: #55606e; font-size: 11px;"
let pageStyle =
    "display: flex; flex-direction: column; " +
    "height: 100%; margin: 0; padding: 0; " +
    "background: #eef1f5; font-family: sans-serif;"

final class MapState {
    var viewport = MapViewport(
        centreLatDeg: 48.2082,
        centreLonDeg: 16.3738,
        zoom: 6,
        bearingDeg: 0,
        pitchDeg: 0)
    let tiles = HttpClient(HttpClientConfig())
    let workers = ThreadPool(4)
}

func label(_ text: String, _ css: String) -> Dom {
    Dom.spanWithText(text).withCss(css)
}

func zoomButton(
    _ glyph: String,
    _ name: String,
    _ data: MapState,
    _ callback: @escaping Handler
) -> Dom {
    let access = AccessibilityInfo.named(
        name,
        role: .pushButton)
    return label(glyph, zoomButtonStyle)
        .withCallback(
            .hover(.mouseUp),
            data: data,
            callback: callback)
        .withAccessibilityInfo(access)
}

func changeZoom(_ data: MapState, _ delta: Float) -> Update {
    let zoom = data.viewport.zoom + delta
    data.viewport.zoom = max(1, min(14, zoom))
    return .refreshDom
}

func onZoomIn(
    _ data: MapState,
    _ info: CallbackInfo
) -> Update {
    changeZoom(data, 1)
}

func onZoomOut(
    _ data: MapState,
    _ info: CallbackInfo
) -> Update {
    changeZoom(data, -1)
}

func onMapMount(
    _ data: MapState,
    _ info: CallbackInfo,
    _ setup: MapSetup
) -> MapSetup {
    setup
        .withHttpClient(data.tiles.copy())
        .withThreadPool(data.workers.copy())
        .withMaxInFlight(8)
}

func headerBar(_ data: MapState) -> Dom {
    let title = label("Azul Maps", headingStyle)
    let subtitle = label(
        String(
            format: "vector tiles over HTTPS   -   zoom %.0f",
            data.viewport.zoom),
        subtitleStyle)
    return Dom.div()
        .withCss(headerStyle)
        .withChild(title)
        .withChild(subtitle)
}

func zoomControls(_ data: MapState) -> Dom {
    let zoomIn = zoomButton("+", "Zoom in", data, onZoomIn)
    let zoomOut = zoomButton("-", "Zoom out", data, onZoomOut)
    return Dom.div()
        .withCss(controlsStyle)
        .withChild(zoomIn)
        .withChild(zoomOut)
}

func layout(
    _ data: MapState,
    _ info: LayoutCallbackInfo
) -> Dom {
    let layer = MapTileLayer.createDefault()
    let credit = layer.attribution

    let mapDom = MapWidget(layer)
        .withTheme(.system)
        .withViewport(data.viewport)
        .withOnMount(data, callback: onMapMount)
        .dom()
        .withCss("width: 100%; height: 100%;")

    let frame = Dom.div()
        .withCss(frameStyle)
        .withChild(mapDom)
        .withChild(zoomControls(data))

    let footer = label(credit, footerStyle)

    return Dom.body()
        .withCss(pageStyle)
        .withChild(headerBar(data))
        .withChild(frame)
        .withChild(footer)
}

let window = WindowCreateOptions(layout)
let state = window.windowState
state.title = "Azul Maps"
state.size.dimensions.width = 900
state.size.dimensions.height = 620

let app = App(MapState(), AppConfig())
app.run(window)
