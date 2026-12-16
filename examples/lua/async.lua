local azul = require('azul')

local hover = azul.HoverEventFilter

local CLICK = azul.EventFilter.hover(hover.MouseUp)

local ZOOM_BUTTON = 'width: 30px; height: 30px; '
  .. 'line-height: 30px; text-align: center; '
  .. 'background: white; color: #333333; '
  .. 'border: 1px solid #b0b0b0; border-radius: 6px; '
  .. 'margin-right: 6px; font-size: 18px; cursor: pointer;'
local HEADER_STYLE = 'display: flex; flex-direction: row; '
  .. 'align-items: center; padding: 10px 14px; '
  .. 'background: #2f3b4f; color: white;'
local TITLE_STYLE = 'font-size: 17px; font-weight: bold; '
  .. 'margin-right: 14px;'
local SUBTITLE_STYLE = 'font-size: 12px; color: #c7d0dc;'
local CONTROLS_STYLE = 'position: absolute; left: 12px; '
  .. 'top: 12px; display: flex; flex-direction: row;'
local FRAME_STYLE = 'flex-grow: 1; margin: 12px; '
  .. 'border-radius: 14px; overflow: hidden; '
  .. 'border: 1px solid #c3cad4; background: #dfe5ec; '
  .. 'position: relative;'
local FOOTER_STYLE = 'padding: 6px 14px; background: #f7f9fb; '
  .. 'border-top: 1px solid #d3d9e2; color: #55606e; '
  .. 'font-size: 11px;'
local BODY_STYLE = 'display: flex; flex-direction: column; '
  .. 'height: 100%; margin: 0; padding: 0; '
  .. 'background: #eef1f5; font-family: sans-serif;'
local MAP_STYLE = 'width: 100%; height: 100%;'
local ZOOM_TEXT = 'vector tiles over HTTPS   -   zoom %.0f'

local function new_state()
  local viewport = azul.MapViewport.createDefault():with({
    centre_lat_deg = 48.2082,
    centre_lon_deg = 16.3738,
    zoom = 6.0,
    bearing_deg = 0.0,
    pitch_deg = 0.0,
  })
  local config = azul.HttpClientConfig.create()
  return {
    viewport = viewport,
    tiles = azul.HttpClient.create(config),
    workers = azul.ThreadPool.create(4),
  }
end

local function label(text, css)
  return azul.Dom.create_span_with_text(text):with_css(css)
end

local function zoom_button(glyph, name, data, callback)
  local info = azul.AccessibilityInfo.named(
    name, azul.AccessibilityRole.PushButton
  )
  return label(glyph, ZOOM_BUTTON)
    :with_callback(CLICK, data, callback)
    :with_accessibility_info(info)
end

local function change_zoom(data, delta)
  local zoom = data.viewport.zoom + delta
  data.viewport.zoom = math.max(1.0, math.min(14.0, zoom))
  return azul.Update.RefreshDom
end

local function on_zoom_in(data, _info)
  return change_zoom(data, 1.0)
end

local function on_zoom_out(data, _info)
  return change_zoom(data, -1.0)
end

local function on_map_mount(data, _info, setup)
  return setup
    :with_http_client(data.tiles:clone())
    :with_thread_pool(data.workers:clone())
    :with_max_in_flight(8)
end

local function header_bar(data)
  local title = label('Azul Maps', TITLE_STYLE)
  local subtitle = label(
    ZOOM_TEXT:format(data.viewport.zoom), SUBTITLE_STYLE
  )
  return azul.Dom.create_div()
    :with_css(HEADER_STYLE)
    :add_child(title)
    :add_child(subtitle)
end

local function zoom_controls(data)
  local plus = zoom_button('+', 'Zoom in', data, on_zoom_in)
  local minus = zoom_button('-', 'Zoom out', data, on_zoom_out)
  return azul.Dom.create_div()
    :with_css(CONTROLS_STYLE)
    :add_child(plus)
    :add_child(minus)
end

local function layout(data, _info)
  local layer = azul.MapTileLayer.createDefault()
  local credit = layer:get_attribution()

  local map = azul.MapWidget.create(layer)
    :with_theme(azul.MapTheme.System)
    :with_viewport(data.viewport)
    :with_on_mount(data, on_map_mount)
    :dom()
    :with_css(MAP_STYLE)

  local frame = azul.Dom.create_div()
    :with_css(FRAME_STYLE)
    :add_child(map)
    :add_child(zoom_controls(data))

  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(header_bar(data))
    :add_child(frame)
    :add_child(label(credit, FOOTER_STYLE))
end

local window = azul.WindowCreateOptions.create(layout):with({
  window_state = {
    title = 'Azul Maps',
    size = {
      dimensions = { width = 900.0, height = 620.0 },
    },
  },
})
local model = new_state()
local app = azul.App.create(model, azul.AppConfig.create())
app:run(window)
