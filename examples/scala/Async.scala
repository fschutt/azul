package com.azul

import com.azul.AzulHostInvoker.CallbackWithData
import scala.util.Using

class State {
  val viewport = AzMapViewport.createDefault()
  viewport.centre_lat_deg = 48.2082
  viewport.centre_lon_deg = 16.3738
  viewport.zoom = 6.0f
  viewport.bearing_deg = 0.0f
  viewport.pitch_deg = 0.0f
  val tiles = HttpClient.create(HttpClientConfig.create())
  val workers = ThreadPool.create(4)
}

object Async {
  val ZoomButton =
    "width: 30px; height: 30px; line-height: 30px; " +
    "text-align: center; background: white; " +
    "color: #333333; border: 1px solid #b0b0b0; " +
    "border-radius: 6px; margin-right: 6px; " +
    "font-size: 18px; cursor: pointer;"

  def main(args: Array[String]): Unit = {
    val model = new State
    Using.resource(App.create(model, layout(_, _))) { app =>
      val options = WindowCreateOptions.create()
      options.editWindowState { window =>
        window.setTitle("Azul Maps")
        window.editSize { size =>
          size.dimensions.width = 900.0f
          size.dimensions.height = 620.0f
        }
      }
      app.run(options)
    }
  }

  def click(): AzEventFilter.ByValue =
    EventFilterHelpers.hover(HoverEventFilter.MouseUp.value)

  def div(css: String): Dom = Dom.createDiv().withCss(css)

  def label(text: String, css: String): Dom =
    Dom.createSpanWithText(text).withCss(css)

  def zoomButton(
    glyph: String,
    name: String,
    data: State,
    callback: CallbackWithData[State]
  ): Dom =
    label(glyph, ZoomButton)
      .withCallback(click(), data, callback)
      .withAccessibilityInfo(AccessibilityInfo.named(
        name,
        AccessibilityRole.PushButton.value))

  def changeZoom(data: State, delta: Float): Update = {
    val zoom = data.viewport.zoom + delta
    data.viewport.zoom = zoom.min(14.0f).max(1.0f)
    Update.RefreshDom
  }

  def onZoomIn(data: State, info: CallbackInfo): Update =
    changeZoom(data, 1.0f)

  def onZoomOut(data: State, info: CallbackInfo): Update =
    changeZoom(data, -1.0f)

  def onMapMount(
    data: State,
    info: CallbackInfo,
    setup: MapSetup
  ): MapSetup =
    setup
      .withHttpClient(data.tiles.clone_())
      .withThreadPool(data.workers.clone_())
      .withMaxInFlight(8)

  def layout(data: State, info: LayoutCallbackInfo): Dom = {
    val layer = MapTileLayer.createDefault()
    val credit = layer.getAttribution

    val mapDom = MapWidget.create(layer)
      .withTheme(MapTheme.System.value)
      .withViewport(data.viewport)
      .withOnMount(data, onMapMount(_, _, _))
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

    val zoomIn = zoomButton(
      "+", "Zoom in", data, onZoomIn(_, _))
    val zoomOut = zoomButton(
      "-", "Zoom out", data, onZoomOut(_, _))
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

    Dom.createBody()
      .withCss("display: flex; flex-direction: column; " +
        "height: 100%; margin: 0; padding: 0; " +
        "background: #eef1f5; " +
        "font-family: sans-serif;")
      .withChild(header)
      .withChild(frame)
      .withChild(footer)
  }
}
