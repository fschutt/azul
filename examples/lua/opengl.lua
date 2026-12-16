local azul = require('azul')

local hover = azul.HoverEventFilter

local CLICK = azul.EventFilter.hover(hover.MouseUp)

local BODY_STYLE = 'display:flex;flex-direction:column;'
  .. 'height:100%;padding:20px;background:#16213e;'
  .. 'font-family:sans-serif;'
local TITLE_STYLE = 'color:white;font-size:22px;'
  .. 'margin-bottom:16px;'
local STAGE_STYLE = 'flex-grow:1;min-height:280px;'
  .. 'border-radius:10px;background:#222222;display:flex;'
  .. 'align-items:center;justify-content:center;'
  .. 'margin-bottom:16px;'
local QUAD_STYLE = 'width:160px;height:160px;'
  .. 'background:#39c0ed;border-radius:12px;'
  .. 'box-shadow:0px 0px 24px rgba(0,0,0,0.6);'
local ROTATE = 'transform:rotate(%.0fdeg);'
local CONTROLS_STYLE = 'display:flex;flex-direction:row;'
  .. 'align-items:center;'
local BUTTON_STYLE = 'padding:6px 14px;margin-right:8px;'
  .. 'background:#2d3f5e;color:white;border:1px solid #4a6a9e;'
  .. 'font-size:12px;cursor:pointer;'
local READOUT_STYLE = 'color:#9fb0c4;font-size:12px;'
local READOUT_TEXT = '%.0f deg   step %.0f deg'

local state = { rotation_deg = 0.0, step_deg = 15.0 }

local function text_box(css, text)
  return azul.Dom.create_div()
    :with_css(css)
    :add_child(azul.Dom.create_p_with_text(text))
end

local function button(text, data, callback)
  return text_box(BUTTON_STYLE, text)
    :with_callback(CLICK, data, callback)
end

local function on_rotate(data, _info)
  local next_deg = data.rotation_deg + data.step_deg
  data.rotation_deg = next_deg % 360.0
  return azul.Update.RefreshDom
end

local function on_faster(data, _info)
  data.step_deg = math.min(90.0, data.step_deg + 5.0)
  return azul.Update.RefreshDom
end

local function on_slower(data, _info)
  data.step_deg = math.max(5.0, data.step_deg - 5.0)
  return azul.Update.RefreshDom
end

local function layout(data, _info)
  local title = text_box(TITLE_STYLE, 'OpenGL Integration Demo')

  local quad = azul.Dom.create_div()
    :with_css(QUAD_STYLE .. ROTATE:format(data.rotation_deg))

  local stage = azul.Dom.create_div()
    :with_css(STAGE_STYLE)
    :add_child(quad)

  local readout = text_box(
    READOUT_STYLE,
    READOUT_TEXT:format(data.rotation_deg, data.step_deg)
  )

  local controls = azul.Dom.create_div()
    :with_css(CONTROLS_STYLE)
    :add_child(button('Rotate', data, on_rotate))
    :add_child(button('Faster', data, on_faster))
    :add_child(button('Slower', data, on_slower))
    :add_child(readout)

  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(title)
    :add_child(stage)
    :add_child(controls)
end

local window = azul.WindowCreateOptions.create(layout)
local app = azul.App.create(state, azul.AppConfig.create())
app:run(window)
