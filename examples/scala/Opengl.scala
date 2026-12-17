package com.azul

import java.nio.file.{Files, Path}
import scala.jdk.OptionConverters._
import scala.util.{Failure, Success, Try, Using}

class State {
  var rotationDeg = 0.0f
  var fillToUpload: Option[TessellatedSvgNode] = None
  var strokeToUpload: Option[TessellatedSvgNode] = None
  var fillBuffer: Option[TessellatedGPUSvgNode] = None
  var strokeBuffer: Option[TessellatedGPUSvgNode] = None
}

object Opengl {
  val DataPath = Path.of("..", "assets", "testdata.json")

  val BodyCss =
    "background: linear-gradient(blue, black); " +
    "padding: 10px;"
  val ImageCss =
    "flex-grow: 1; border-radius: 50px; " +
    "box-sizing: border-box; " +
    "box-shadow: 0px 0px 10px black;"
  val ButtonCss = "margin-top: 50px; margin-left: 50px;"

  def main(args: Array[String]): Unit = {
    val multipolygons =
      parseMultipolygons(Files.readString(DataPath))

    val fillStyle = AzSvgFillStyle.createDefault()
    val strokeStyle = AzSvgStrokeStyle.createDefault()
    strokeStyle.line_width = 4.0f

    val model = new State
    model.fillToUpload = Some(TessellatedSvgNode.fromNodes(
      multipolygons
        .map(_.tessellateFill(fillStyle))
        .toArray))
    model.strokeToUpload = Some(TessellatedSvgNode.fromNodes(
      multipolygons
        .map(_.tessellateStroke(strokeStyle))
        .toArray))

    Using.resource(App.create(model, layout(_, _))) { app =>
      app.run(windowOptions())
    }
  }

  def windowOptions(): WindowCreateOptions = {
    val callback = AzulHostInvoker.registerCallback(
      classOf[State], startup(_, _))
    val options = WindowCreateOptions.create()
    options.editWindowState { window =>
      window.editFlags { flags =>
        flags.frame = WindowFrame.Maximized.value
      }
    }
    options.setCreateCallback(
      OptionCallbackHelpers.some(callback))
    options
  }

  def project(point: Json, axis: Long, origin: Float): Float = {
    val coordinate = point.getIndex(axis).get.asFloat().get
    var value = coordinate.floatValue
    value -= origin
    value *= 50000.0f
    value += 700.0f
    value *= 2.0f
    value
  }

  def projected(point: Json): AzSvgPoint = {
    val current = new AzSvgPoint
    current.x = project(point, 0, 13.804483f)
    current.y = project(point, 1, 51.05274f)
    current
  }

  def line(
    start: AzSvgPoint,
    end: AzSvgPoint
  ): AzSvgPathElement.ByValue = {
    val segment = new AzSvgLine.ByValue
    segment.start = start
    segment.end = end
    SvgPathElementHelpers.line(segment)
  }

  def ringPath(ring: Json): SvgPath = {
    val points = (0L until ring.len()).map { i =>
      projected(ring.getIndex(i).get)
    }
    val lines = points.zip(points.drop(1)).map {
      case (start, end) => line(start, end)
    }
    SvgPath.create(SvgPathElementVec.of(lines: _*))
  }

  def multipolygon(rings: Json): SvgMultiPolygon = {
    val paths = (0L until rings.len()).flatMap { i =>
      rings.getIndex(i).toScala.map(ringPath)
    }
    SvgMultiPolygon.create(SvgPathVec.of(paths: _*))
  }

  def parseMultipolygons(data: String): Seq[SvgMultiPolygon] =
    Try(Json.parse(data)) match {
      case Failure(err) =>
        System.err.println("Error parsing JSON: " + err)
        Seq.empty
      case Success(parsed) =>
        (0L until parsed.len()).flatMap { i =>
          parsed.getIndex(i).toScala
            .flatMap(_.getKey("coordinates").toScala)
            .flatMap(_.getIndex(0).toScala)
            .map(multipolygon)
        }
    }

  def centre(): AzStyleTransform.ByValue =
    StyleTransformHelpers.translate(
      PixelValue.percent(50.0f),
      PixelValue.percent(50.0f))

  def rotate(deg: Float): AzStyleTransform.ByValue =
    StyleTransformHelpers.rotate(AngleValue.deg(deg))

  def nullImage(size: AzPhysicalSizeU32): ImageRef =
    ImageRef.nullImage(
      size.width,
      size.height,
      RawImageFormat.R8.value,
      Array.empty[Byte])

  def draw(
    data: State,
    info: RenderImageCallbackInfo,
    size: AzPhysicalSizeU32.ByValue
  ): Option[ImageRef] =
    for {
      gl <- info.getGlContext().toScala
      fill <- data.fillBuffer
      stroke <- data.strokeBuffer
    } yield {
      val texture = Texture.allocateRgba8(
        gl, size, ColorU.fromStr("#ffffffef"))
      texture.clear()
      texture.drawTesselatedSvgGpuNode(
        fill.clone_(),
        size,
        ColorU.fromStr("#cc00cc"),
        StyleTransformVec.of(
          centre(), rotate(data.rotationDeg)))
      texture.drawTesselatedSvgGpuNode(
        stroke.clone_(),
        size,
        ColorU.fromStr("#158DE3"),
        StyleTransformVec.of(rotate(data.rotationDeg)))
      texture.applyFxaa()
      ImageRef.glTexture(texture)
    }

  def renderTexture(
    data: State,
    info: RenderImageCallbackInfo
  ): ImageRef = {
    val size = info.getBounds().getPhysicalSize()
    draw(data, info, size).getOrElse(nullImage(size))
  }

  def startup(data: State, info: CallbackInfo): Update = {
    val fill = data.fillToUpload
    val stroke = data.strokeToUpload
    data.fillToUpload = None
    data.strokeToUpload = None
    for {
      fill <- fill
      stroke <- stroke
      gl <- info.getGlContext().toScala
    } {
      data.fillBuffer = Some(
        TessellatedGPUSvgNode.create(fill, gl.clone_()))
      data.strokeBuffer = Some(
        TessellatedGPUSvgNode.create(stroke, gl))
      val timer = Timer.create(
        data, animate(_, _), info.getSystemTimeFn())
      info.addTimer(AzTimerId.unique(), timer)
    }
    Update.DoNothing
  }

  def animate(
    data: State,
    info: TimerCallbackInfo
  ): AzTimerCallbackReturn = {
    data.rotationDeg += 1.0f
    AzTimerCallbackReturn.continueAndRefreshDom()
  }

  def imageRef(data: State): ImageRef =
    ImageRef.callback(
      (state: State, info: RenderImageCallbackInfo) =>
        renderTexture(state, info),
      data)

  def layout(data: State, info: LayoutCallbackInfo): Dom = {
    val button = Button.create("Button drawn on top of OpenGL!")
      .dom()
      .withCss(ButtonCss)
    val image = Dom.createImage(imageRef(data))
      .withCss(ImageCss)
      .withChild(button)

    Dom.createBody()
      .withCss(BodyCss)
      .withChild(image)
  }
}
