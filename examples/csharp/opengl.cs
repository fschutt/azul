using System;
using Azul;

const string ButtonStyle =
    "padding:6px 14px;margin-right:8px;" +
    "background:#2d3f5e;color:white;" +
    "border:1px solid #4a6a9e;font-size:12px;cursor:pointer;";
const string TitleStyle =
    "color:white;font-size:22px;margin-bottom:16px;";
const string StageStyle =
    "flex-grow:1;min-height:280px;border-radius:10px;" +
    "background:#222222;display:flex;align-items:center;" +
    "justify-content:center;margin-bottom:16px;";
const string ControlsStyle =
    "display:flex;flex-direction:row;align-items:center;";
const string StatusStyle = "color:#9fb0c4;font-size:12px;";
const string PageStyle =
    "display:flex;flex-direction:column;height:100%;" +
    "padding:20px;background:#16213e;font-family:sans-serif;";

var state = new OpenGlState();
using var app = App.Create(state, AppConfig.Create());
app.Run(WindowCreateOptions.Create<OpenGlState>(Layout));

static string QuadStyle(double degrees) =>
    "width:160px;height:160px;background:#39c0ed;" +
    "border-radius:12px;" +
    "box-shadow:0px 0px 24px rgba(0,0,0,0.6);" +
    $"transform:rotate({degrees:F0}deg);";

static Dom ActionButton(
    string text,
    OpenGlState data,
    HostInvoker.CallbackWithData<OpenGlState> callback) =>
    Dom.CreateDiv()
        .WithCss(ButtonStyle)
        .WithChild(Dom.CreatePWithText(text))
        .WithCallback(
            EventFilterHelpers.Hover(HoverEventFilter.MouseUp),
            data,
            callback);

static Update OnRotate(OpenGlState data, CallbackInfo info)
{
    data.RotationDeg = (data.RotationDeg + data.StepDeg) % 360;
    return Update.RefreshDom;
}

static Update OnFaster(OpenGlState data, CallbackInfo info)
{
    data.StepDeg = Math.Min(90, data.StepDeg + 5);
    return Update.RefreshDom;
}

static Update OnSlower(OpenGlState data, CallbackInfo info)
{
    data.StepDeg = Math.Max(5, data.StepDeg - 5);
    return Update.RefreshDom;
}

static Dom Layout(OpenGlState data, LayoutCallbackInfo info)
{
    var label = Dom.CreatePWithText("OpenGL Integration Demo");
    var title = Dom.CreateDiv()
        .WithCss(TitleStyle)
        .WithChild(label);

    var quad = Dom.CreateDiv()
        .WithCss(QuadStyle(data.RotationDeg));

    var stage = Dom.CreateDiv()
        .WithCss(StageStyle)
        .WithChild(quad);

    var status =
        $"{data.RotationDeg:F0} deg   " +
        $"step {data.StepDeg:F0} deg";
    var controls = Dom.CreateDiv()
        .WithCss(ControlsStyle)
        .WithChild(ActionButton("Rotate", data, OnRotate))
        .WithChild(ActionButton("Faster", data, OnFaster))
        .WithChild(ActionButton("Slower", data, OnSlower))
        .WithChild(Dom.CreateDiv()
            .WithCss(StatusStyle)
            .WithChild(Dom.CreatePWithText(status)));

    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(title)
        .WithChild(stage)
        .WithChild(controls);
}

class OpenGlState
{
    public double RotationDeg;
    public double StepDeg = 15;
}
