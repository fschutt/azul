require "azul"

alias Info = Azul::CallbackInfo

class State
  property rotation_deg = 0.0
  property step_deg = 15.0
end

def click
  Azul::EventFilter::Hover.new(Azul::HoverEventFilter::MouseUp)
end

def button(text, data, callback)
  Azul::Dom.div
    .with_css(
      "padding:6px 14px;margin-right:8px;" +
      "background:#2d3f5e;color:white;" +
      "border:1px solid #4a6a9e;font-size:12px;" +
      "cursor:pointer;"
    )
    .with_child(Azul::Dom.p_with_text(text))
    .with_callback(click, data, callback)
end

def on_rotate(data, info)
  turned = data.rotation_deg + data.step_deg
  data.rotation_deg = turned % 360.0
  Azul::Update::RefreshDom
end

def on_faster(data, info)
  data.step_deg = Math.min(90.0, data.step_deg + 5.0)
  Azul::Update::RefreshDom
end

def on_slower(data, info)
  data.step_deg = Math.max(5.0, data.step_deg - 5.0)
  Azul::Update::RefreshDom
end

def layout(data, info)
  rotation = data.rotation_deg.round.to_i
  step = data.step_deg.round.to_i

  title = Azul::Dom.div
    .with_css(
      "color:white;font-size:22px;" +
      "margin-bottom:16px;"
    )
    .with_child(
      Azul::Dom.p_with_text("OpenGL Integration Demo")
    )

  quad = Azul::Dom.div
    .with_css(
      "width:160px;height:160px;background:#39c0ed;" +
      "border-radius:12px;" +
      "box-shadow:0px 0px 24px rgba(0,0,0,0.6);" +
      "transform:rotate(#{rotation}deg);"
    )

  stage = Azul::Dom.div
    .with_css(
      "flex-grow:1;min-height:280px;border-radius:10px;" +
      "background:#222222;display:flex;" +
      "align-items:center;justify-content:center;" +
      "margin-bottom:16px;"
    )
    .with_child(quad)

  status = "#{rotation} deg   step #{step} deg"
  readout = Azul::Dom.div
    .with_css("color:#9fb0c4;font-size:12px;")
    .with_child(Azul::Dom.p_with_text(status))

  controls = Azul::Dom.div
    .with_css(
      "display:flex;flex-direction:row;" +
      "align-items:center;"
    )
    .with_child(
      button("Rotate", data, ->on_rotate(State, Info))
    )
    .with_child(
      button("Faster", data, ->on_faster(State, Info))
    )
    .with_child(
      button("Slower", data, ->on_slower(State, Info))
    )
    .with_child(readout)

  Azul::Dom.body
    .with_css(
      "display:flex;flex-direction:column;height:100%;" +
      "padding:20px;background:#16213e;" +
      "font-family:sans-serif;"
    )
    .with_child(title)
    .with_child(stage)
    .with_child(controls)
end

window = Azul::WindowCreateOptions.new(
  ->layout(State, Azul::LayoutCallbackInfo)
)
app = Azul::App.new(State.new, Azul::AppConfig.new)
app.run(window)
