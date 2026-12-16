require "azul"

alias Info = Azul::CallbackInfo

ZOOM_BUTTON =
  "width: 30px; height: 30px; line-height: 30px; " +
    "text-align: center; background: white; " +
    "color: #333333; border: 1px solid #b0b0b0; " +
    "border-radius: 6px; margin-right: 6px; " +
    "font-size: 18px; cursor: pointer;"

class MapState
  property viewport : Azul::MapViewport
  property tiles : Azul::HttpClient
  property workers : Azul::ThreadPool

  def initialize
    @viewport = Azul::MapViewport.create_default
    @viewport.centre_lat_deg = 48.2082
    @viewport.centre_lon_deg = 16.3738
    @viewport.zoom = 6.0
    @viewport.bearing_deg = 0.0
    @viewport.pitch_deg = 0.0
    @tiles = Azul::HttpClient.new(Azul::HttpClientConfig.new)
    @workers = Azul::ThreadPool.new(4)
  end
end

def click
  Azul::EventFilter::Hover.new(Azul::HoverEventFilter::MouseUp)
end

def label(text, css)
  Azul::Dom.span_with_text(text).with_css(css)
end

def zoom_button(glyph, name, data, callback)
  label(glyph, ZOOM_BUTTON)
    .with_callback(click, data, callback)
    .with_accessibility_info(
      Azul::AccessibilityInfo.named(name, :push_button)
    )
end

def change_zoom(data, delta)
  zoom = data.viewport.zoom + delta
  data.viewport.zoom = zoom.clamp(1.0, 14.0)
  Azul::Update::RefreshDom
end

def on_zoom_in(data, info)
  change_zoom(data, 1.0)
end

def on_zoom_out(data, info)
  change_zoom(data, -1.0)
end

def on_map_mount(data, info, setup)
  setup
    .with_http_client(data.tiles.clone)
    .with_thread_pool(data.workers.clone)
    .with_max_in_flight(8)
end

def layout(data, info)
  layer = Azul::MapTileLayer.create_default
  credit = layer.attribution

  map = Azul::MapWidget.new(layer)
    .with_theme(:system)
    .with_viewport(data.viewport)
    .with_on_mount(
      data,
      ->on_map_mount(MapState, Info, Azul::MapSetup)
    )
    .dom
    .with_css("width: 100%; height: 100%;")

  zoom = data.viewport.zoom.round.to_i
  header = Azul::Dom.div
    .with_css(
      "display: flex; flex-direction: row; " +
      "align-items: center; padding: 10px 14px; " +
      "background: #2f3b4f; color: white;"
    )
    .with_child(
      label(
        "Azul Maps",
        "font-size: 17px; font-weight: bold; " +
        "margin-right: 14px;"
      )
    )
    .with_child(
      label(
        "vector tiles over HTTPS   -   zoom #{zoom}",
        "font-size: 12px; color: #c7d0dc;"
      )
    )

  zoom_in = ->on_zoom_in(MapState, Info)
  zoom_out = ->on_zoom_out(MapState, Info)
  controls = Azul::Dom.div
    .with_css(
      "position: absolute; left: 12px; top: 12px; " +
      "display: flex; flex-direction: row;"
    )
    .with_child(zoom_button("+", "Zoom in", data, zoom_in))
    .with_child(zoom_button("-", "Zoom out", data, zoom_out))

  frame = Azul::Dom.div
    .with_css(
      "flex-grow: 1; margin: 12px; border-radius: 14px; " +
      "overflow: hidden; border: 1px solid #c3cad4; " +
      "background: #dfe5ec; position: relative;"
    )
    .with_child(map)
    .with_child(controls)

  footer = label(
    credit,
    "padding: 6px 14px; background: #f7f9fb; " +
    "border-top: 1px solid #d3d9e2; " +
    "color: #55606e; font-size: 11px;"
  )

  Azul::Dom.body
    .with_css(
      "display: flex; flex-direction: column; height: 100%; " +
      "margin: 0; padding: 0; background: #eef1f5; " +
      "font-family: sans-serif;"
    )
    .with_child(header)
    .with_child(frame)
    .with_child(footer)
end

window = Azul::WindowCreateOptions.new(
  ->layout(MapState, Azul::LayoutCallbackInfo)
)
window.window_state.title = "Azul Maps"
size = window.window_state.size
size.dimensions = Azul::LogicalSize.new(900, 620)
app = Azul::App.new(MapState.new, Azul::AppConfig.new)
app.run(window)
