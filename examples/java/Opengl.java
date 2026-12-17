package com.azul;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;

public class Opengl {
    private static final Path DATA_PATH =
        Path.of("..", "assets", "testdata.json");

    private static final String BODY_CSS =
        "background: linear-gradient(blue, black); "
        + "padding: 10px;";
    private static final String IMAGE_CSS =
        "flex-grow: 1; border-radius: 50px; "
        + "box-sizing: border-box; "
        + "box-shadow: 0px 0px 10px black;";
    private static final String BUTTON_CSS =
        "margin-top: 50px; margin-left: 50px;";

    static class State {
        float rotationDeg = 0.0f;
        TessellatedSvgNode fillToUpload;
        TessellatedSvgNode strokeToUpload;
        TessellatedGPUSvgNode fillBuffer;
        TessellatedGPUSvgNode strokeBuffer;
    }

    public static void main(String[] args) throws IOException {
        var multipolygons = parseMultipolygons(
            Files.readString(DATA_PATH));

        var fillStyle = AzSvgFillStyle.createDefault();
        var strokeStyle = AzSvgStrokeStyle.createDefault();
        strokeStyle.line_width = 4.0f;

        var model = new State();
        model.fillToUpload = TessellatedSvgNode.fromNodes(
            multipolygons.stream()
                .map(mp -> mp.tessellateFill(fillStyle))
                .toArray(TessellatedSvgNode[]::new));
        model.strokeToUpload = TessellatedSvgNode.fromNodes(
            multipolygons.stream()
                .map(mp -> mp.tessellateStroke(strokeStyle))
                .toArray(TessellatedSvgNode[]::new));

        var app = App.create(model, Opengl::layout);
        try (app) {
            app.run(windowOptions());
        }
    }

    private static WindowCreateOptions windowOptions() {
        var startup = AzulHostInvoker.registerCallback(
            State.class, Opengl::startup);
        var options = WindowCreateOptions.create();
        options.editWindowState(window ->
            window.editFlags(flags ->
                flags.frame = WindowFrame.Maximized.value));
        options.setCreateCallback(
            OptionCallbackHelpers.some(startup));
        return options;
    }

    private static float project(
            Json point,
            long axis,
            float origin) {
        float value = point.getIndex(axis)
            .flatMap(Json::asFloat)
            .orElseThrow()
            .floatValue();
        value -= origin;
        value *= 50000.0f;
        value += 700.0f;
        value *= 2.0f;
        return value;
    }

    private static AzSvgPoint projected(Json point) {
        var current = new AzSvgPoint();
        current.x = project(point, 0, 13.804483f);
        current.y = project(point, 1, 51.05274f);
        return current;
    }

    private static AzSvgPathElement.ByValue line(
            AzSvgPoint start,
            AzSvgPoint end) {
        var line = new AzSvgLine.ByValue();
        line.start = start;
        line.end = end;
        return SvgPathElementHelpers.line(line);
    }

    private static SvgPath ringPath(Json ring) {
        var items = new ArrayList<AzSvgPathElement.ByValue>();
        AzSvgPoint last = null;
        for (long i = 0; i < ring.len(); i++) {
            var point = ring.getIndex(i).orElseThrow();
            var current = projected(point);
            if (last != null) {
                items.add(line(last, current));
            }
            last = current;
        }
        var path = SvgPathElementVec.of(
            items.toArray(new AzSvgPathElement.ByValue[0]));
        return SvgPath.create(path);
    }

    private static SvgMultiPolygon multipolygon(Json rings) {
        var paths = new ArrayList<SvgPath>();
        for (long i = 0; i < rings.len(); i++) {
            rings.getIndex(i)
                .map(Opengl::ringPath)
                .ifPresent(paths::add);
        }
        var vec = SvgPathVec.of(paths.toArray(new SvgPath[0]));
        return SvgMultiPolygon.create(vec);
    }

    private static List<SvgMultiPolygon> parseMultipolygons(
            String data) {
        var multipolygons = new ArrayList<SvgMultiPolygon>();
        Json parsed;
        try {
            parsed = Json.parse(data);
        } catch (RuntimeException err) {
            System.err.println("Error parsing JSON: " + err);
            return multipolygons;
        }
        for (long i = 0; i < parsed.len(); i++) {
            parsed.getIndex(i)
                .flatMap(item -> item.getKey("coordinates"))
                .flatMap(coordinates -> coordinates.getIndex(0))
                .map(Opengl::multipolygon)
                .ifPresent(multipolygons::add);
        }
        return multipolygons;
    }

    private static AzStyleTransform.ByValue centre() {
        return StyleTransformHelpers.translate(
            PixelValue.percent(50.0f),
            PixelValue.percent(50.0f));
    }

    private static AzStyleTransform.ByValue rotate(float deg) {
        return StyleTransformHelpers.rotate(
            AngleValue.deg(deg));
    }

    private static ImageRef nullImage(AzPhysicalSizeU32 size) {
        return ImageRef.nullImage(
            size.width,
            size.height,
            RawImageFormat.R8.value,
            new byte[0]);
    }

    private static Optional<ImageRef> draw(
            State data,
            RenderImageCallbackInfo info,
            AzPhysicalSizeU32.ByValue size) {
        var gl = info.getGlContext();
        if (gl.isEmpty()
                || data.fillBuffer == null
                || data.strokeBuffer == null) {
            return Optional.empty();
        }

        var texture = Texture.allocateRgba8(
            gl.get(), size, ColorU.fromStr("#ffffffef"));
        texture.clear();
        texture.drawTesselatedSvgGpuNode(
            data.fillBuffer.clone_(),
            size,
            ColorU.fromStr("#cc00cc"),
            StyleTransformVec.of(
                centre(), rotate(data.rotationDeg)));
        texture.drawTesselatedSvgGpuNode(
            data.strokeBuffer.clone_(),
            size,
            ColorU.fromStr("#158DE3"),
            StyleTransformVec.of(rotate(data.rotationDeg)));
        texture.applyFxaa();
        return Optional.of(ImageRef.glTexture(texture));
    }

    static ImageRef renderTexture(
            State data,
            RenderImageCallbackInfo info) {
        var size = info.getBounds().getPhysicalSize();
        return draw(data, info, size)
            .orElseGet(() -> nullImage(size));
    }

    static Update startup(State data, CallbackInfo info) {
        var fill = data.fillToUpload;
        var stroke = data.strokeToUpload;
        data.fillToUpload = null;
        data.strokeToUpload = null;
        var gl = info.getGlContext();
        if (fill == null || stroke == null || gl.isEmpty()) {
            return Update.DoNothing;
        }

        data.fillBuffer = TessellatedGPUSvgNode.create(
            fill, gl.get().clone_());
        data.strokeBuffer = TessellatedGPUSvgNode.create(
            stroke, gl.get());
        var timer = Timer.create(
            data, Opengl::animate, info.getSystemTimeFn());
        info.addTimer(AzTimerId.unique(), timer);
        return Update.DoNothing;
    }

    static AzTimerCallbackReturn animate(
            State data,
            TimerCallbackInfo info) {
        data.rotationDeg += 1.0f;
        return AzTimerCallbackReturn.continueAndRefreshDom();
    }

    static Dom layout(State data, LayoutCallbackInfo info) {
        var label = "Button drawn on top of OpenGL!";
        var button = Button.create(label)
            .dom()
            .withCss(BUTTON_CSS);
        var image = Dom.createImage(
                ImageRef.callback(Opengl::renderTexture, data))
            .withCss(IMAGE_CSS)
            .withChild(button);

        return Dom.createBody()
            .withCss(BODY_CSS)
            .withChild(image);
    }
}
