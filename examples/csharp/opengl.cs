using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.CompilerServices;
using Azul;

const string BodyStyle =
    "background:linear-gradient(blue,black);padding:10px;";
const string ImageStyle =
    "flex-grow:1;border-radius:50px;box-sizing:border-box;" +
    "box-shadow:0px 0px 10px black;";
const string ButtonStyle = "margin-top:50px;margin-left:50px;";

var polygons = ParseMultipolygons(File.ReadAllText(DataPath()));
Console.WriteLine($"parsed {polygons.Count} multipolygons!");

var state = new OpenGlState
{
    FillToUpload = Join(polygons.Select(Fill)),
    StrokeToUpload = Join(polygons.Select(Stroke)),
};

var window = WindowCreateOptions.Create<OpenGlState>(Layout);
window.SetCreateCallback<OpenGlState>(StartupWindow);
var windowState = window.WindowState;
var flags = windowState.Flags;
flags.frame = WindowFrame.Maximized;
windowState.Flags = flags;

using var app = App.Create(state, AppConfig.Create());
app.Run(window);

static string DataPath([CallerFilePath] string path = "") =>
    Path.GetFullPath(
        Path.Combine(path, "../../assets/testdata.json"));

static float Project(double value, float origin) =>
    (((float)value - origin) * 50000f + 700f) * 2f;

static IEnumerable<Json> Elements(Json array)
{
    for (nuint index = 0; index < array.Len(); index++)
    {
        var item = array.GetIndex(index);
        if (item is not null)
        {
            yield return item;
        }
    }
}

static AzSvgPoint? PointOf(Json point)
{
    var x = point.GetIndex(0)?.AsFloat();
    var y = point.GetIndex(1)?.AsFloat();
    if (x is null || y is null)
    {
        return null;
    }
    return new AzSvgPoint
    {
        x = Project(x.Value, 13.804483f),
        y = Project(y.Value, 51.05274f),
    };
}

static SvgPath RingPath(Json ring)
{
    var items = new List<AzSvgPathElement>();
    AzSvgPoint? last = null;
    foreach (var point in Elements(ring).Select(PointOf))
    {
        if (point is not { } current)
        {
            continue;
        }
        if (last is { } start)
        {
            var line = new AzSvgLine
            {
                start = start,
                end = current,
            };
            items.Add(SvgPathElementHelpers.Line(line));
        }
        last = current;
    }
    var elements = SvgPathElementVec.FromList(items.ToArray());
    return SvgPath.Create(elements);
}

static SvgMultiPolygon? MultiPolygon(Json dataset)
{
    var rings = dataset.GetKey("coordinates")?.GetIndex(0);
    if (rings is null)
    {
        return null;
    }
    var paths = Elements(rings).Select(RingPath).ToArray();
    return SvgMultiPolygon.Create(SvgPathVec.FromList(paths));
}

static List<SvgMultiPolygon> ParseMultipolygons(string data)
{
    try
    {
        return Elements(Json.Parse(data))
            .Select(MultiPolygon)
            .OfType<SvgMultiPolygon>()
            .ToList();
    }
    catch (InvalidOperationException error)
    {
        Console.Error.WriteLine(
            $"Error parsing JSON: {error.Message}");
        return [];
    }
}

static TessellatedSvgNode Fill(SvgMultiPolygon polygon) =>
    polygon.TessellateFill(AzSvgFillStyle.CreateDefault());

static TessellatedSvgNode Stroke(SvgMultiPolygon polygon)
{
    var style = AzSvgStrokeStyle.CreateDefault();
    style.line_width = 4f;
    return polygon.TessellateStroke(style);
}

static TessellatedSvgNode Join(
    IEnumerable<TessellatedSvgNode> nodes) =>
    TessellatedSvgNode.FromNodes(nodes.ToArray());

static StyleTransformVec FillTransforms(float degrees)
{
    var center = new AzStyleTransformTranslate2D
    {
        x = PixelValue.Percent(50),
        y = PixelValue.Percent(50),
    };
    return StyleTransformVec.FromList(
        StyleTransformHelpers.Translate(center),
        StyleTransformHelpers.Rotate(AngleValue.Deg(degrees)));
}

static StyleTransformVec StrokeTransforms(float degrees) =>
    StyleTransformVec.FromList(
        StyleTransformHelpers.Rotate(AngleValue.Deg(degrees)));

static ImageRef RenderTexture(
    OpenGlState data,
    RenderImageCallbackInfo info)
{
    var size = info.GetBounds().GetPhysicalSize();
    var gl = info.GetGlContext();
    var fill = data.FillBuffer;
    var stroke = data.StrokeBuffer;
    if (gl is null || fill is null || stroke is null)
    {
        return ImageRef.NullImage(
            size.width,
            size.height,
            RawImageFormat.R8,
            Array.Empty<byte>());
    }

    var texture = Texture.AllocateRgba8(
        gl,
        size,
        ColorU.FromStr("#ffffffef"));
    texture.Clear();
    texture.DrawTesselatedSvgGpuNode(
        fill.Clone(),
        size,
        ColorU.FromStr("#cc00cc"),
        FillTransforms(data.RotationDeg));
    texture.DrawTesselatedSvgGpuNode(
        stroke.Clone(),
        size,
        ColorU.FromStr("#158DE3"),
        StrokeTransforms(data.RotationDeg));
    texture.ApplyFxaa();
    return ImageRef.GlTexture(texture);
}

static TessellatedGPUSvgNode UploadNode(
    TessellatedSvgNode node,
    GlContextPtr gl) =>
    TessellatedGPUSvgNode.Create(node, gl);

static Update StartupWindow(OpenGlState data, CallbackInfo info)
{
    var fill = data.FillToUpload;
    var stroke = data.StrokeToUpload;
    data.FillToUpload = null;
    data.StrokeToUpload = null;
    var gl = info.GetGlContext();
    if (gl is null || fill is null || stroke is null)
    {
        return Update.DoNothing;
    }

    data.FillBuffer = UploadNode(fill, gl.Clone());
    data.StrokeBuffer = UploadNode(stroke, gl);

    var clock = info.GetSystemTimeFn();
    var timer = Timer.Create(data, Animate, clock);
    info.AddTimer(TimerId.Unique(), timer);
    return Update.DoNothing;
}

static AzTimerCallbackReturn Animate(
    OpenGlState data,
    TimerCallbackInfo info)
{
    data.RotationDeg += 1f;
    return TimerCallbackReturn.ContinueAndRefreshDom();
}

static Dom Layout(OpenGlState data, LayoutCallbackInfo info)
{
    var button = Button.Create("Button drawn on top of OpenGL!")
        .Dom()
        .WithCss(ButtonStyle);
    var texture = ImageRef.Callback(RenderTexture, data);
    var image = Dom.CreateImage(texture)
        .WithCss(ImageStyle)
        .WithChild(button);
    return Dom.CreateBody().WithCss(BodyStyle).WithChild(image);
}

class OpenGlState
{
    public float RotationDeg;
    public TessellatedSvgNode? FillToUpload;
    public TessellatedSvgNode? StrokeToUpload;
    public TessellatedGPUSvgNode? FillBuffer;
    public TessellatedGPUSvgNode? StrokeBuffer;
}
