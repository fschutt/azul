package com.azul

import com.azul.AzulHostInvoker.CallbackWithData
import scala.util.Using

class State {
  var rotationDeg = 0.0f
  var stepDeg = 15.0f
}

object Opengl {
  def main(args: Array[String]): Unit = {
    val model = new State
    Using.resource(App.create(model, layout(_, _))) { app =>
      app.run(WindowCreateOptions.create())
    }
  }

  def click(): AzEventFilter.ByValue =
    EventFilterHelpers.hover(HoverEventFilter.MouseUp.value)

  def div(css: String): Dom = Dom.createDiv().withCss(css)

  def text(text: String): Dom = Dom.createPWithText(text)

  def button(
    label: String,
    data: State,
    callback: CallbackWithData[State]
  ): Dom =
    div("padding:6px 14px;margin-right:8px;" +
      "background:#2d3f5e;color:white;" +
      "border:1px solid #4a6a9e;font-size:12px;" +
      "cursor:pointer;")
      .withChild(text(label))
      .withCallback(click(), data, callback)

  def onRotate(data: State, info: CallbackInfo): Update = {
    data.rotationDeg += data.stepDeg
    data.rotationDeg %= 360.0f
    Update.RefreshDom
  }

  def onFaster(data: State, info: CallbackInfo): Update = {
    data.stepDeg = math.min(90.0f, data.stepDeg + 5.0f)
    Update.RefreshDom
  }

  def onSlower(data: State, info: CallbackInfo): Update = {
    data.stepDeg = math.max(5.0f, data.stepDeg - 5.0f)
    Update.RefreshDom
  }

  def layout(data: State, info: LayoutCallbackInfo): Dom = {
    val title = div("color:white;font-size:22px;" +
      "margin-bottom:16px;")
      .withChild(text("OpenGL Integration Demo"))

    val quad = div((
      "width:160px;height:160px;background:#39c0ed;" +
      "border-radius:12px;" +
      "box-shadow:0px 0px 24px rgba(0,0,0,0.6);" +
      "transform:rotate(%.0fdeg);").format(data.rotationDeg))

    val stage = div("flex-grow:1;min-height:280px;" +
      "border-radius:10px;background:#222222;" +
      "display:flex;align-items:center;" +
      "justify-content:center;margin-bottom:16px;")
      .withChild(quad)

    val readout = div("color:#9fb0c4;font-size:12px;")
      .withChild(text(
        "%.0f deg   step %.0f deg".format(
          data.rotationDeg,
          data.stepDeg)))

    val controls = div("display:flex;flex-direction:row;" +
      "align-items:center;")
      .withChild(button("Rotate", data, onRotate(_, _)))
      .withChild(button("Faster", data, onFaster(_, _)))
      .withChild(button("Slower", data, onSlower(_, _)))
      .withChild(readout)

    Dom.createBody()
      .withCss("display:flex;flex-direction:column;" +
        "height:100%;padding:20px;" +
        "background:#16213e;font-family:sans-serif;")
      .withChild(title)
      .withChild(stage)
      .withChild(controls)
  }
}
