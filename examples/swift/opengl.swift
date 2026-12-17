import Foundation
import Azul

let dataPath = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .appendingPathComponent("assets/testdata.json")
    .path

let pageStyle =
    "background:linear-gradient(blue,black);padding:10px;"
let imageStyle =
    "flex-grow:1;border-radius:50px;box-sizing:border-box;" +
    "box-shadow:0px 0px 10px black;"
let buttonStyle = "margin-top:50px;margin-left:50px;"

struct Dataset: Decodable {
    let coordinates: [[[[Float]]]]
}

final class OpenGlState {
    var rotationDeg: Float = 0
    var fillToUpload: TessellatedSvgNode?
    var strokeToUpload: TessellatedSvgNode?
    var fillGpu: TessellatedGPUSvgNode?
    var strokeGpu: TessellatedGPUSvgNode?

    init(fill: TessellatedSvgNode, stroke: TessellatedSvgNode) {
        fillToUpload = fill
        strokeToUpload = stroke
    }
}

func project(_ point: [Float]) -> SvgPoint {
    let x = ((point[0] - 13.804483) * 50000 + 700) * 2
    let y = ((point[1] - 51.05274) * 50000 + 700) * 2
    return SvgPoint(x: x, y: y)
}

func ringPath(_ ring: [[Float]]) -> SvgPath {
    let points = ring.map(project)
    let items = zip(points, points.dropFirst()).map {
        SvgPathElement.line(SvgLine(start: $0, end: $1))
    }
    return SvgPath(items)
}

func parseMultipolygons(_ path: String) -> [SvgMultiPolygon] {
    do {
        let url = URL(fileURLWithPath: path)
        let datasets = try JSONDecoder().decode(
            [Dataset].self,
            from: Data(contentsOf: url))
        return datasets.map {
            SvgMultiPolygon($0.coordinates[0].map(ringPath))
        }
    } catch {
        fputs("Error parsing JSON: \(error)\n", stderr)
        return []
    }
}

func fillNodes(
    _ polygons: [SvgMultiPolygon]
) -> [TessellatedSvgNode] {
    let style = SvgFillStyle()
    return polygons.map { $0.tessellateFill(style) }
}

func strokeNodes(
    _ polygons: [SvgMultiPolygon]
) -> [TessellatedSvgNode] {
    var style = SvgStrokeStyle()
    style.lineWidth = 4
    return polygons.map { $0.tessellateStroke(style) }
}

func nullImage(_ size: PhysicalSizeU32) -> ImageRef {
    ImageRef.nullImage(
        Int(size.width),
        height: Int(size.height),
        format: .r8,
        tag: [])
}

func fillTransforms(_ rotationDeg: Float) -> [StyleTransform] {
    let translate = StyleTransformTranslate2D(
        x: PixelValue.percent(50),
        y: PixelValue.percent(50))
    return [
        .translate(translate),
        .rotate(AngleValue.deg(rotationDeg)),
    ]
}

func strokeTransforms(
    _ rotationDeg: Float
) -> [StyleTransform] {
    [.rotate(AngleValue.deg(rotationDeg))]
}

func drawTexture(
    _ data: OpenGlState,
    _ info: RenderImageCallbackInfo,
    _ size: PhysicalSizeU32
) -> ImageRef? {
    guard let glContext = info.glContext,
        let fill = data.fillGpu,
        let stroke = data.strokeGpu
    else {
        return nil
    }

    let texture = Texture.allocateRgba8(
        glContext,
        size: size,
        background: ColorU.fromStr("#ffffffef"))
    texture.clear()
    _ = texture.drawTesselatedSvgGpuNode(
        fill.copy(),
        size: size,
        color: ColorU.fromStr("#cc00cc"),
        transforms: fillTransforms(data.rotationDeg))
    _ = texture.drawTesselatedSvgGpuNode(
        stroke.copy(),
        size: size,
        color: ColorU.fromStr("#158DE3"),
        transforms: strokeTransforms(data.rotationDeg))
    _ = texture.applyFxaa()
    return ImageRef.glTexture(texture)
}

func renderTexture(
    _ data: OpenGlState,
    _ info: RenderImageCallbackInfo
) -> ImageRef {
    let size = info.bounds.physicalSize
    return drawTexture(data, info, size) ?? nullImage(size)
}

func uploadBuffers(_ data: OpenGlState, _ info: CallbackInfo) {
    guard let fill = data.fillToUpload,
        let stroke = data.strokeToUpload
    else {
        return
    }
    data.fillToUpload = nil
    data.strokeToUpload = nil

    guard let gl = info.glContext else {
        return
    }
    data.fillGpu = TessellatedGPUSvgNode(fill, gl: gl.copy())
    data.strokeGpu = TessellatedGPUSvgNode(stroke, gl: gl)
}

func animate(
    _ data: OpenGlState,
    _ info: TimerCallbackInfo
) -> TimerCallbackReturn {
    data.rotationDeg += 1
    return TimerCallbackReturn(
        .refreshDom,
        shouldTerminate: .continue)
}

func startupWindow(
    _ data: OpenGlState,
    _ info: CallbackInfo
) -> Update {
    uploadBuffers(data, info)
    let timer = Azul.Timer(
        data,
        callback: animate,
        getSystemTimeFn: info.systemTimeFn)
    info.addTimer(TimerId.unique(), timer)
    return .doNothing
}

func layout(
    _ data: OpenGlState,
    _ info: LayoutCallbackInfo
) -> Dom {
    let callback = RenderImageCallback(renderTexture)
    let button = Button("Button drawn on top of OpenGL!")
        .dom()
        .withCss(buttonStyle)
    let core = callback.toCore()
    let source = ImageRef.callback(core, data: data)
    let image = Dom.image(source)
        .withCss(imageStyle)
        .withChild(button)

    return Dom.body()
        .withCss(pageStyle)
        .withChild(image)
}

let polygons = parseMultipolygons(dataPath)
let state = OpenGlState(
    fill: TessellatedSvgNode.fromNodes(fillNodes(polygons)),
    stroke: TessellatedSvgNode.fromNodes(strokeNodes(polygons)))

let window = WindowCreateOptions(layout)
window.windowState.flags.frame = .maximized
window.createCallback = Callback(startupWindow)

let app = App(state, AppConfig())
app.run(window)
