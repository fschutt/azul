import Foundation
import Azul

typealias Handler = (OpenGlState, CallbackInfo) -> Update

final class OpenGlState {
    var rotationDeg = 0.0
    var stepDeg = 15.0
}

let buttonStyle =
    "padding:6px 14px;margin-right:8px;" +
    "background:#2d3f5e;color:white;" +
    "border:1px solid #4a6a9e;font-size:12px;" +
    "cursor:pointer;"
let titleStyle =
    "color:white;font-size:22px;margin-bottom:16px;"
let quadStyle =
    "width:160px;height:160px;background:#39c0ed;" +
    "border-radius:12px;" +
    "box-shadow:0px 0px 24px rgba(0,0,0,0.6);" +
    "transform:rotate(%.0fdeg);"
let stageStyle =
    "flex-grow:1;min-height:280px;border-radius:10px;" +
    "background:#222222;display:flex;" +
    "align-items:center;justify-content:center;" +
    "margin-bottom:16px;"
let controlsStyle =
    "display:flex;flex-direction:row;" +
    "align-items:center;"
let statusStyle = "color:#9fb0c4;font-size:12px;"
let pageStyle =
    "display:flex;flex-direction:column;height:100%;" +
    "padding:20px;background:#16213e;" +
    "font-family:sans-serif;"

func button(
    _ text: String,
    _ data: OpenGlState,
    _ callback: @escaping Handler
) -> Dom {
    Dom.div()
        .withCss(buttonStyle)
        .withChild(Dom.pWithText(text))
        .withCallback(
            .hover(.mouseUp),
            data: data,
            callback: callback)
}

func onRotate(
    _ data: OpenGlState,
    _ info: CallbackInfo
) -> Update {
    let turned = data.rotationDeg + data.stepDeg
    let wrapped = turned.truncatingRemainder(dividingBy: 360)
    data.rotationDeg = wrapped
    return .refreshDom
}

func onFaster(
    _ data: OpenGlState,
    _ info: CallbackInfo
) -> Update {
    data.stepDeg = min(90, data.stepDeg + 5)
    return .refreshDom
}

func onSlower(
    _ data: OpenGlState,
    _ info: CallbackInfo
) -> Update {
    data.stepDeg = max(5, data.stepDeg - 5)
    return .refreshDom
}

func layout(
    _ data: OpenGlState,
    _ info: LayoutCallbackInfo
) -> Dom {
    let title = Dom.div()
        .withCss(titleStyle)
        .withChild(Dom.pWithText("OpenGL Integration Demo"))

    let quad = Dom.div()
        .withCss(String(format: quadStyle, data.rotationDeg))

    let stage = Dom.div()
        .withCss(stageStyle)
        .withChild(quad)

    let status = String(
        format: "%.0f deg   step %.0f deg",
        data.rotationDeg,
        data.stepDeg)
    let readout = Dom.div()
        .withCss(statusStyle)
        .withChild(Dom.pWithText(status))

    let controls = Dom.div()
        .withCss(controlsStyle)
        .withChild(button("Rotate", data, onRotate))
        .withChild(button("Faster", data, onFaster))
        .withChild(button("Slower", data, onSlower))
        .withChild(readout)

    return Dom.body()
        .withCss(pageStyle)
        .withChild(title)
        .withChild(stage)
        .withChild(controls)
}

let window = WindowCreateOptions(layout)
let app = App(OpenGlState(), AppConfig())
app.run(window)
