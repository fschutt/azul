package com.azul.opengl

import com.azul.*
import java.io.File

val DATA_FILE = File("..", "assets/testdata.json")

const val BODY_CSS =
    "background: linear-gradient(blue, black); " +
    "padding: 10px;"
const val IMAGE_CSS =
    "flex-grow: 1; border-radius: 50px; " +
    "box-sizing: border-box; " +
    "box-shadow: 0px 0px 10px black;"
const val BUTTON_CSS =
    "margin-top: 50px; margin-left: 50px;"

class State {
    var rotationDeg = 0.0f
    var fillToUpload: TessellatedSvgNode? = null
    var strokeToUpload: TessellatedSvgNode? = null
    var fillBuffer: TessellatedGPUSvgNode? = null
    var strokeBuffer: TessellatedGPUSvgNode? = null
}

fun project(point: Json, axis: Long, origin: Float): Float {
    var value = point.getIndex(axis)!!.asFloat()!!.toFloat()
    value -= origin
    value *= 50000.0f
    value += 700.0f
    value *= 2.0f
    return value
}

fun projected(point: Json) = AzSvgPoint().apply {
    x = project(point, 0, 13.804483f)
    y = project(point, 1, 51.05274f)
}

fun line(start: AzSvgPoint, end: AzSvgPoint) =
    SvgPathElementHelpers.line(AzSvgLine.ByValue().apply {
        this.start = start
        this.end = end
    })

fun ringPath(ring: Json): SvgPath {
    val points = (0L until ring.len()).map {
        projected(ring.getIndex(it)!!)
    }
    val lines = points.zipWithNext(::line)
    return SvgPath.create(
        SvgPathElementVec.of(*lines.toTypedArray()))
}

fun multipolygon(rings: Json): SvgMultiPolygon {
    val paths = (0L until rings.len()).mapNotNull {
        rings.getIndex(it)?.let(::ringPath)
    }
    return SvgMultiPolygon.create(
        SvgPathVec.of(*paths.toTypedArray()))
}

fun parseMultipolygons(data: String): List<SvgMultiPolygon> {
    val parsed = try {
        Json.parse(data)
    } catch (err: RuntimeException) {
        System.err.println("Error parsing JSON: $err")
        return emptyList()
    }
    return (0L until parsed.len()).mapNotNull {
        parsed.getIndex(it)
            ?.getKey("coordinates")
            ?.getIndex(0)
            ?.let(::multipolygon)
    }
}

fun centre() = StyleTransformHelpers.translate(
    PixelValue.percent(50.0f),
    PixelValue.percent(50.0f))

fun rotate(deg: Float) = StyleTransformHelpers.rotate(
    AngleValue.deg(deg))

fun nullImage(size: AzPhysicalSizeU32) = ImageRef.nullImage(
    size.width.toLong(),
    size.height.toLong(),
    RawImageFormat.R8.value,
    ByteArray(0))

fun draw(
    data: State,
    info: RenderImageCallbackInfo,
    size: AzPhysicalSizeU32.ByValue
): ImageRef? {
    val gl = info.getGlContext() ?: return null
    val fill = data.fillBuffer ?: return null
    val stroke = data.strokeBuffer ?: return null

    val texture = Texture.allocateRgba8(
        gl, size, ColorU.fromStr("#ffffffef"))
    texture.clear()
    texture.drawTesselatedSvgGpuNode(
        fill.clone(),
        size,
        ColorU.fromStr("#cc00cc"),
        StyleTransformVec.of(
            centre(), rotate(data.rotationDeg)))
    texture.drawTesselatedSvgGpuNode(
        stroke.clone(),
        size,
        ColorU.fromStr("#158DE3"),
        StyleTransformVec.of(rotate(data.rotationDeg)))
    texture.applyFxaa()
    return ImageRef.glTexture(texture)
}

fun renderTexture(
    data: State,
    info: RenderImageCallbackInfo
): ImageRef {
    val size = info.getBounds().getPhysicalSize()
    return draw(data, info, size) ?: nullImage(size)
}

fun startup(data: State, info: CallbackInfo): Update {
    val fill = data.fillToUpload
    val stroke = data.strokeToUpload
    data.fillToUpload = null
    data.strokeToUpload = null
    val gl = info.getGlContext()
    if (fill == null || stroke == null || gl == null) {
        return Update.DoNothing
    }

    data.fillBuffer = TessellatedGPUSvgNode.create(
        fill, gl.clone())
    data.strokeBuffer = TessellatedGPUSvgNode.create(
        stroke, gl)
    val timer = Timer.create(
        data, ::animate, info.getSystemTimeFn())
    info.addTimer(AzTimerId.unique(), timer)
    return Update.DoNothing
}

fun animate(
    data: State,
    info: TimerCallbackInfo
): AzTimerCallbackReturn {
    data.rotationDeg += 1.0f
    return AzTimerCallbackReturn.continueAndRefreshDom()
}

fun layout(data: State, info: LayoutCallbackInfo): Dom {
    val button = Button.create("Button drawn on top of OpenGL!")
        .dom()
        .withCss(BUTTON_CSS)
    val image = Dom.createImage(
        ImageRef.callback(::renderTexture, data))
        .withCss(IMAGE_CSS)
        .withChild(button)

    return Dom.createBody()
        .withCss(BODY_CSS)
        .withChild(image)
}

fun windowOptions(): WindowCreateOptions {
    val callback = AzulHostInvoker.registerCallback(
        State::class.java, ::startup)
    val options = WindowCreateOptions.create()
    options.editWindowState {
        editFlags { frame = WindowFrame.Maximized.value }
    }
    options.createCallback =
        OptionCallbackHelpers.some(callback)
    return options
}

fun main() {
    val multipolygons = parseMultipolygons(DATA_FILE.readText())

    val fillStyle = AzSvgFillStyle.default()
    val strokeStyle = AzSvgStrokeStyle.default()
    strokeStyle.line_width = 4.0f

    val model = State()
    model.fillToUpload = TessellatedSvgNode.fromNodes(
        multipolygons.map {
            it.tessellateFill(fillStyle)
        }.toTypedArray())
    model.strokeToUpload = TessellatedSvgNode.fromNodes(
        multipolygons.map {
            it.tessellateStroke(strokeStyle)
        }.toTypedArray())

    App.create(model, ::layout).use { app ->
        app.run(windowOptions())
    }
}
