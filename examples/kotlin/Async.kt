package com.azul.async

import com.azul.*
import com.azul.AzulHostInvoker.CallbackWithData

const val ZOOM_BUTTON =
    "width: 30px; height: 30px; line-height: 30px; " +
    "text-align: center; background: white; " +
    "color: #333333; border: 1px solid #b0b0b0; " +
    "border-radius: 6px; margin-right: 6px; " +
    "font-size: 18px; cursor: pointer;"

class State {
    val viewport = AzMapViewport.default().apply {
        centre_lat_deg = 48.2082
        centre_lon_deg = 16.3738
        zoom = 6.0f
        bearing_deg = 0.0f
        pitch_deg = 0.0f
    }
    val tiles = HttpClient.create(HttpClientConfig.create())
    val workers = ThreadPool.create(4)
}

fun click() = EventFilterHelpers.hover(
    HoverEventFilter.MouseUp.value)

fun div(css: String) = Dom.createDiv().withCss(css)

fun label(text: String, css: String) =
    Dom.createSpanWithText(text).withCss(css)

fun zoomButton(
    glyph: String,
    name: String,
    data: State,
    callback: CallbackWithData<State>
) = label(glyph, ZOOM_BUTTON)
    .withCallback(click(), data, callback)
    .withAccessibilityInfo(AccessibilityInfo.named(
        name,
        AccessibilityRole.PushButton.value))

fun changeZoom(data: State, delta: Float): Update {
    val zoom = data.viewport.zoom + delta
    data.viewport.zoom = zoom.coerceIn(1.0f, 14.0f)
    return Update.RefreshDom
}

fun onZoomIn(data: State, info: CallbackInfo) =
    changeZoom(data, 1.0f)

fun onZoomOut(data: State, info: CallbackInfo) =
    changeZoom(data, -1.0f)

fun onMapMount(
    data: State,
    info: CallbackInfo,
    setup: MapSetup
) = setup
    .withHttpClient(data.tiles.clone())
    .withThreadPool(data.workers.clone())
    .withMaxInFlight(8)

fun layout(data: State, info: LayoutCallbackInfo): Dom {
    val layer = MapTileLayer.createDefault()
    val credit = layer.attribution

    val mapDom = MapWidget.create(layer)
        .withTheme(MapTheme.System.value)
        .withViewport(data.viewport)
        .withOnMount(data, ::onMapMount)
        .dom()
        .withCss("width: 100%; height: 100%;")

    val header = div("display: flex; flex-direction: row; " +
            "align-items: center; padding: 10px 14px; " +
            "background: #2f3b4f; color: white;")
        .withChild(label("Azul Maps",
            "font-size: 17px; font-weight: bold; " +
            "margin-right: 14px;"))
        .withChild(label(
            "vector tiles over HTTPS   -   zoom %.0f".format(
                data.viewport.zoom),
            "font-size: 12px; color: #c7d0dc;"))

    val zoomIn = zoomButton("+", "Zoom in", data, ::onZoomIn)
    val zoomOut = zoomButton("-", "Zoom out", data, ::onZoomOut)
    val controls = div("position: absolute; left: 12px; " +
            "top: 12px; display: flex; " +
            "flex-direction: row;")
        .withChild(zoomIn)
        .withChild(zoomOut)

    val frame = div("flex-grow: 1; margin: 12px; " +
            "border-radius: 14px; overflow: hidden; " +
            "border: 1px solid #c3cad4; " +
            "background: #dfe5ec; position: relative;")
        .withChild(mapDom)
        .withChild(controls)

    val footer = label(credit,
        "padding: 6px 14px; background: #f7f9fb; " +
        "border-top: 1px solid #d3d9e2; " +
        "color: #55606e; font-size: 11px;")

    return Dom.createBody()
        .withCss("display: flex; flex-direction: column; " +
                "height: 100%; margin: 0; padding: 0; " +
                "background: #eef1f5; " +
                "font-family: sans-serif;")
        .withChild(header)
        .withChild(frame)
        .withChild(footer)
}

fun main() {
    App.create(State(), ::layout).use { app ->
        val options = WindowCreateOptions.create()
        options.editWindowState {
            title = "Azul Maps"
            editSize {
                dimensions.width = 900.0f
                dimensions.height = 620.0f
            }
        }
        app.run(options)
    }
}
