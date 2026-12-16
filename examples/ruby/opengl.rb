require 'azul'
include Azul

BODY_STYLE = 'display:flex;flex-direction:column;height:100%;' +
  'padding:20px;background:#16213e;font-family:sans-serif;'
TITLE_STYLE = 'color:white;font-size:22px;margin-bottom:16px;'
STAGE_STYLE = 'flex-grow:1;min-height:280px;' +
  'border-radius:10px;background:#222222;display:flex;' +
  'align-items:center;justify-content:center;' +
  'margin-bottom:16px;'
QUAD_STYLE = 'width:160px;height:160px;background:#39c0ed;' +
  'border-radius:12px;' +
  'box-shadow:0px 0px 24px rgba(0,0,0,0.6);'
ROTATE = 'transform:rotate(%.0fdeg);'
CONTROLS_STYLE = 'display:flex;flex-direction:row;' +
  'align-items:center;'
BUTTON_STYLE = 'padding:6px 14px;margin-right:8px;' +
  'background:#2d3f5e;color:white;border:1px solid #4a6a9e;' +
  'font-size:12px;cursor:pointer;'
READOUT_STYLE = 'color:#9fb0c4;font-size:12px;'
READOUT_TEXT = '%.0f deg   step %.0f deg'

OpenGlState = Struct.new(:rotation_deg, :step_deg)

def click
  EventFilter.hover(HoverEventFilter::MouseUp)
end

def text_box(css, text)
  Dom.create_div
    .with_css(css)
    .with_child(Dom.create_p_with_text(text))
end

def button(text, model, callback)
  text_box(BUTTON_STYLE, text)
    .with_callback(click, model, callback)
end

def on_rotate(model, _info)
  return Update::DoNothing if model.nil?

  turned = model.rotation_deg + model.step_deg
  model.rotation_deg = turned % 360.0
  Update::RefreshDom
end

def on_faster(model, _info)
  return Update::DoNothing if model.nil?

  model.step_deg = [90.0, model.step_deg + 5.0].min
  Update::RefreshDom
end

def on_slower(model, _info)
  return Update::DoNothing if model.nil?

  model.step_deg = [5.0, model.step_deg - 5.0].max
  Update::RefreshDom
end

def layout(model, _info)
  return Dom.create_body if model.nil?

  title = text_box(TITLE_STYLE, 'OpenGL Integration Demo')

  turn = format(ROTATE, model.rotation_deg)
  quad = Dom.create_div
    .with_css(QUAD_STYLE + turn)

  stage = Dom.create_div
    .with_css(STAGE_STYLE)
    .with_child(quad)

  readout = text_box(
    READOUT_STYLE,
    format(READOUT_TEXT, model.rotation_deg, model.step_deg)
  )

  controls = Dom.create_div
    .with_css(CONTROLS_STYLE)
    .with_child(button('Rotate', model, method(:on_rotate)))
    .with_child(button('Faster', model, method(:on_faster)))
    .with_child(button('Slower', model, method(:on_slower)))
    .with_child(readout)

  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(title)
    .with_child(stage)
    .with_child(controls)
end

model = OpenGlState.new(0.0, 15.0)
data = RefAny.wrap(model)
window = WindowCreateOptions.create_with_layout(method(:layout))
app = App.create(data, AppConfig.create)
app.run(window)
