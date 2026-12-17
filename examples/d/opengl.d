import azul;
import std.algorithm.iteration : map;
import std.array : array;
import std.file : readText;
import std.json : JSONException, JSONType, JSONValue, parseJSON;
import std.path : buildPath, dirName;
import std.range : slide;
import std.stdio : stderr;
import std.typecons : Nullable;

enum dataPath = buildPath(
    __FILE_FULL_PATH__.dirName,
    "..",
    "assets",
    "testdata.json");

enum bodyCss =
    "background:linear-gradient(blue,black);padding:10px;";

enum imageCss =
    "flex-grow:1;border-radius:50px;box-sizing:border-box;" ~
    "box-shadow:0px 0px 10px black;";

enum buttonCss = "margin-top:50px;margin-left:50px;";

final class OpenGlState
{
    float rotationDeg = 0.0;
    Nullable!TessellatedSvgNode fillToUpload;
    Nullable!TessellatedSvgNode strokeToUpload;
    Nullable!TessellatedGPUSvgNode fillGpu;
    Nullable!TessellatedGPUSvgNode strokeGpu;
}

float number(JSONValue value)
{
    return value.type == JSONType.integer
        ? cast(float) value.integer
        : cast(float) value.floating;
}

SvgPoint project(JSONValue point)
{
    auto pair = point.array;
    auto x = ((number(pair[0]) - 13.804483f) * 50000 + 700) * 2;
    auto y = ((number(pair[1]) - 51.05274f) * 50000 + 700) * 2;
    return SvgPoint(x, y);
}

SvgPath ringPath(JSONValue ring)
{
    SvgPathElement[] items;
    foreach (pair; ring.array.slide(2))
    {
        auto line = SvgLine(project(pair[0]), project(pair[1]));
        items ~= SvgPathElement.line(line);
    }
    return SvgPath(items);
}

SvgMultiPolygon[] parseMultipolygons(string text)
{
    try
    {
        return parseJSON(text).array
            .map!(dataset => SvgMultiPolygon(
                dataset["coordinates"].array[0].array
                    .map!ringPath
                    .array))
            .array;
    }
    catch (JSONException error)
    {
        stderr.writeln("Error parsing JSON: ", error.msg);
        return [];
    }
}

TessellatedSvgNode[] fillNodes(SvgMultiPolygon[] polygons)
{
    auto style = SvgFillStyle();
    return polygons
        .map!(polygon => polygon.tessellateFill(style))
        .array;
}

TessellatedSvgNode[] strokeNodes(SvgMultiPolygon[] polygons)
{
    auto style = SvgStrokeStyle();
    style.lineWidth = 4.0;
    return polygons
        .map!(polygon => polygon.tessellateStroke(style))
        .array;
}

ImageRef nullImage(PhysicalSizeU32 size)
{
    return ImageRef.nullImage(
        size.width, size.height, RawImageFormat.r8, []);
}

StyleTransform[] fillTransforms(float rotationDeg)
{
    auto translate = StyleTransformTranslate2D(
        PixelValue.percent(50.0),
        PixelValue.percent(50.0));
    return [
        StyleTransform.translate(translate),
        StyleTransform.rotate(AngleValue.deg(rotationDeg)),
    ];
}

StyleTransform[] strokeTransforms(float rotationDeg)
{
    return [StyleTransform.rotate(AngleValue.deg(rotationDeg))];
}

Nullable!ImageRef drawTexture(
    OpenGlState data,
    RenderImageCallbackInfo info,
    PhysicalSizeU32 size)
{
    auto glContext = info.glContext;
    if (glContext.isNull || data.fillGpu.isNull
        || data.strokeGpu.isNull)
        return Nullable!ImageRef.init;

    auto texture = Texture.allocateRgba8(
        glContext.get,
        size,
        ColorU.fromStr("#ffffffef"));
    texture.clear();
    texture.drawTesselatedSvgGpuNode(
        data.fillGpu.get.dup,
        size,
        ColorU.fromStr("#cc00cc"),
        fillTransforms(data.rotationDeg));
    texture.drawTesselatedSvgGpuNode(
        data.strokeGpu.get.dup,
        size,
        ColorU.fromStr("#158DE3"),
        strokeTransforms(data.rotationDeg));
    texture.applyFxaa();
    return Nullable!ImageRef(ImageRef.glTexture(texture));
}

ImageRef renderTexture(
    OpenGlState data, RenderImageCallbackInfo info)
{
    auto size = info.bounds.physicalSize;
    auto image = drawTexture(data, info, size);
    return image.isNull ? nullImage(size) : image.get;
}

void uploadBuffers(OpenGlState data, CallbackInfo info)
{
    if (data.fillToUpload.isNull || data.strokeToUpload.isNull)
        return;
    auto fill = data.fillToUpload.get;
    auto stroke = data.strokeToUpload.get;
    data.fillToUpload.nullify();
    data.strokeToUpload.nullify();

    auto glContext = info.glContext;
    if (glContext.isNull)
        return;
    auto gl = glContext.get;
    data.fillGpu = TessellatedGPUSvgNode(fill, gl.dup);
    data.strokeGpu = TessellatedGPUSvgNode(stroke, gl);
}

TimerCallbackReturn animate(
    OpenGlState data, TimerCallbackInfo info)
{
    data.rotationDeg += 1.0;
    return TimerCallbackReturn(
        Update.refreshDom, TerminateTimer.continue_);
}

Update startupWindow(OpenGlState data, CallbackInfo info)
{
    uploadBuffers(data, info);
    auto timer = Timer(data, &animate, info.systemTimeFn);
    info.addTimer(TimerId.unique(), timer);
    return Update.doNothing;
}

Dom layout(OpenGlState data, LayoutCallbackInfo info)
{
    auto callback = RenderImageCallback(&renderTexture);
    auto button = Button("Button drawn on top of OpenGL!")
        .dom()
        .withCss(buttonCss);
    auto image = Dom.image(
            ImageRef.callback(callback.toCore(), data))
        .withCss(imageCss)
        .withChild(button);

    return Dom.body()
        .withCss(bodyCss)
        .withChild(image);
}

void main()
{
    auto multipolygons = parseMultipolygons(readText(dataPath));
    auto state = new OpenGlState;
    state.fillToUpload = TessellatedSvgNode.fromNodes(
        fillNodes(multipolygons));
    state.strokeToUpload = TessellatedSvgNode.fromNodes(
        strokeNodes(multipolygons));

    auto window = WindowCreateOptions(&layout);
    window.windowState.flags.frame = WindowFrame.maximized;
    auto startup = Callback(&startupWindow);
    window.createCallback = Nullable!Callback(startup);
    auto app = App(state, AppConfig());
    app.run(window);
}
