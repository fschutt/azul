import azul;
import std.algorithm : max, min;
import std.format : format;

final class OpenGlState
{
    double rotationDeg = 0.0;
    double stepDeg = 15.0;
}

alias Callback = Update function(OpenGlState, CallbackInfo);

EventFilter click()
{
    return EventFilter.hover(HoverEventFilter.mouseUp);
}

Dom button(string text, OpenGlState data, Callback callback)
{
    return Dom.div()
        .withCss(
            "padding:6px 14px;margin-right:8px;" ~
            "background:#2d3f5e;color:white;" ~
            "border:1px solid #4a6a9e;font-size:12px;" ~
            "cursor:pointer;")
        .withChild(Dom.pWithText(text))
        .withCallback(click(), data, callback);
}

Update onRotate(OpenGlState data, CallbackInfo info)
{
    auto turned = data.rotationDeg + data.stepDeg;
    data.rotationDeg = turned % 360.0;
    return Update.refreshDom;
}

Update onFaster(OpenGlState data, CallbackInfo info)
{
    data.stepDeg = min(90.0, data.stepDeg + 5.0);
    return Update.refreshDom;
}

Update onSlower(OpenGlState data, CallbackInfo info)
{
    data.stepDeg = max(5.0, data.stepDeg - 5.0);
    return Update.refreshDom;
}

Dom layout(OpenGlState data, LayoutCallbackInfo info)
{
    auto title = Dom.div()
        .withCss(
            "color:white;font-size:22px;margin-bottom:16px;")
        .withChild(Dom.pWithText("OpenGL Integration Demo"));

    auto quad = Dom.div()
        .withCss(
            "width:160px;height:160px;background:#39c0ed;" ~
            "border-radius:12px;" ~
            "box-shadow:0px 0px 24px rgba(0,0,0,0.6);" ~
            format(
                "transform:rotate(%.0fdeg);",
                data.rotationDeg));

    auto stage = Dom.div()
        .withCss(
            "flex-grow:1;min-height:280px;border-radius:10px;" ~
            "background:#222222;display:flex;" ~
            "align-items:center;justify-content:center;" ~
            "margin-bottom:16px;")
        .withChild(quad);

    auto readout = Dom.div()
        .withCss("color:#9fb0c4;font-size:12px;")
        .withChild(Dom.pWithText(format(
            "%.0f deg   step %.0f deg",
            data.rotationDeg,
            data.stepDeg)));

    auto controls = Dom.div()
        .withCss(
            "display:flex;flex-direction:row;" ~
            "align-items:center;")
        .withChild(button("Rotate", data, &onRotate))
        .withChild(button("Faster", data, &onFaster))
        .withChild(button("Slower", data, &onSlower))
        .withChild(readout);

    return Dom.body()
        .withCss(
            "display:flex;flex-direction:column;height:100%;" ~
            "padding:20px;background:#16213e;" ~
            "font-family:sans-serif;")
        .withChild(title)
        .withChild(stage)
        .withChild(controls);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    auto app = App(new OpenGlState, AppConfig());
    app.run(window);
}
