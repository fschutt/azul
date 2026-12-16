require 'azul'
include Azul

ZOOM_BUTTON = 'width: 30px; height: 30px; line-height: 30px; ' +
  'text-align: center; background: white; color: #333333; ' +
  'border: 1px solid #b0b0b0; border-radius: 6px; ' +
  'margin-right: 6px; font-size: 18px; cursor: pointer;'
HEADER_STYLE = 'display: flex; flex-direction: row; ' +
  'align-items: center; padding: 10px 14px; ' +
  'background: #2f3b4f; color: white;'
TITLE_STYLE = 'font-size: 17px; font-weight: bold; ' +
  'margin-right: 14px;'
SUBTITLE_STYLE = 'font-size: 12px; color: #c7d0dc;'
CONTROLS_STYLE = 'position: absolute; left: 12px; top: 12px; ' +
  'display: flex; flex-direction: row;'
FRAME_STYLE = 'flex-grow: 1; margin: 12px; ' +
  'border-radius: 14px; overflow: hidden; ' +
  'border: 1px solid #c3cad4; background: #dfe5ec; ' +
  'position: relative;'
FOOTER_STYLE = 'padding: 6px 14px; background: #f7f9fb; ' +
  'border-top: 1px solid #d3d9e2; color: #55606e; ' +
  'font-size: 11px;'
BODY_STYLE = 'display: flex; flex-direction: column; ' +
  'height: 100%; margin: 0; padding: 0; background: #eef1f5; ' +
  'font-family: sans-serif;'
MAP_STYLE = 'width: 100%; height: 100%;'
ZOOM_TEXT = 'vector tiles over HTTPS   -   zoom %.0f'

WINDOW_STATE = {
  title: 'Azul Maps',
  size: { dimensions: { width: 900.0, height: 620.0 } }
}

MapState = Struct.new(:viewport, :tiles, :workers)

def click
  EventFilter.hover(HoverEventFilter::MouseUp)
end

def new_state
  viewport = MapViewport.default.with(
    centre_lat_deg: 48.2082,
    centre_lon_deg: 16.3738,
    zoom: 6.0,
    bearing_deg: 0.0,
    pitch_deg: 0.0
  )
  tiles = HttpClient.create(HttpClientConfig.create)
  MapState.new(viewport, tiles, ThreadPool.create(4))
end

def label(text, css)
  Dom.create_span_with_text(text).with_css(css)
end

def zoom_button(glyph, name, model, callback)
  role = AccessibilityRole::PushButton
  info = AccessibilityInfo.named(name, role)
  label(glyph, ZOOM_BUTTON)
    .with_callback(click, model, method(callback))
    .with_accessibility_info(info)
end

def change_zoom(model, delta)
  return Update::DoNothing if model.nil?

  zoom = model.viewport.zoom + delta
  model.viewport.zoom = [1.0, [14.0, zoom].min].max
  Update::RefreshDom
end

def on_zoom_in(model, _info)
  change_zoom(model, 1.0)
end

def on_zoom_out(model, _info)
  change_zoom(model, -1.0)
end

def on_map_mount(model, _info, setup)
  setup
    .with_http_client(model.tiles.clone)
    .with_thread_pool(model.workers.clone)
    .with_max_in_flight(8)
end

def header_bar(model)
  title = label('Azul Maps', TITLE_STYLE)
  subtitle = label(
    format(ZOOM_TEXT, model.viewport.zoom), SUBTITLE_STYLE
  )
  Dom.create_div
    .with_css(HEADER_STYLE)
    .with_child(title)
    .with_child(subtitle)
end

def zoom_controls(model)
  plus = zoom_button('+', 'Zoom in', model, :on_zoom_in)
  minus = zoom_button('-', 'Zoom out', model, :on_zoom_out)
  Dom.create_div
    .with_css(CONTROLS_STYLE)
    .with_child(plus)
    .with_child(minus)
end

def layout(model, _info)
  return Dom.create_body if model.nil?

  layer = MapTileLayer.default
  credit = layer.attribution

  map = MapWidget.create(layer)
    .with_theme(MapTheme::System)
    .with_viewport(model.viewport.clone)
    .on_mount(model, method(:on_map_mount))
    .dom
    .with_css(MAP_STYLE)

  frame = Dom.create_div
    .with_css(FRAME_STYLE)
    .with_child(map)
    .with_child(zoom_controls(model))

  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(header_bar(model))
    .with_child(frame)
    .with_child(label(credit, FOOTER_STYLE))
end

window = WindowCreateOptions
  .create_with_layout(method(:layout))
  .with(window_state: WINDOW_STATE)
data = RefAny.wrap(new_state)
app = App.create(data, AppConfig.create)
app.run(window)
