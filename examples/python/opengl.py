import json
import os
import sys

from azul import *

DATA_PATH = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "..",
    "assets",
    "testdata.json",
)

BODY_STYLE = (
    "background: linear-gradient(blue, black); "
    "padding: 10px;"
)
IMAGE_STYLE = (
    "flex-grow: 1; border-radius: 50px; "
    "box-sizing: border-box; "
    "box-shadow: 0px 0px 10px black;"
)
BUTTON_STYLE = "margin-top: 50px; margin-left: 50px;"
BUTTON_TEXT = "Button drawn on top of OpenGL!"

BACKGROUND = "#ffffffef"
FILL_COLOR = "#cc00cc"
STROKE_COLOR = "#158DE3"
STROKE_WIDTH = 4.0

ORIGIN_X = 13.804483
ORIGIN_Y = 51.05274
SCALE = 50000.0
OFFSET = 700.0

class OpenGlState:
    def __init__(self, fill, stroke):
        self.rotation_deg = 0.0
        self.fill_vertices_to_upload = fill
        self.stroke_vertices_to_upload = stroke
        self.fill_vertex_buffer = None
        self.stroke_vertex_buffer = None

def project(point):
    x, y = point
    return SvgPoint.create(
        ((x - ORIGIN_X) * SCALE + OFFSET) * 2.0,
        ((y - ORIGIN_Y) * SCALE + OFFSET) * 2.0,
    )

def ring_path(ring):
    elements = []
    last = None
    for point in ring:
        current = project(point)
        if last is not None:
            line = SvgLine.create(last, current)
            elements.append(SvgPathElement.line(line))
        last = current
    return SvgPath.create(elements)

def multipolygon(dataset):
    rings = dataset["coordinates"][0]
    return SvgMultiPolygon.create(
        [ring_path(ring) for ring in rings]
    )

def read_datasets():
    try:
        with open(DATA_PATH, "r") as source:
            return json.load(source)
    except (OSError, ValueError) as err:
        print("Error parsing JSON: %s" % err, file=sys.stderr)
        return []

def fill_style():
    return SvgFillStyle.createDefault()

def stroke_style():
    style = SvgStrokeStyle.createDefault()
    style.line_width = STROKE_WIDTH
    return style

def tessellate_fill(multipolygons):
    nodes = [
        mp.tessellate_fill(fill_style())
        for mp in multipolygons
    ]
    return TessellatedSvgNode.from_nodes(nodes)

def tessellate_stroke(multipolygons):
    nodes = [
        mp.tessellate_stroke(stroke_style())
        for mp in multipolygons
    ]
    return TessellatedSvgNode.from_nodes(nodes)

def take(data, key):
    value = getattr(data, key)
    setattr(data, key, None)
    return value

def upload(data, info):
    fill = take(data, "fill_vertices_to_upload")
    stroke = take(data, "stroke_vertices_to_upload")
    gl = info.get_gl_context()
    if fill is None or stroke is None or gl is None:
        return False
    data.fill_vertex_buffer = TessellatedGPUSvgNode.create(
        fill, gl
    )
    data.stroke_vertex_buffer = TessellatedGPUSvgNode.create(
        stroke, gl
    )
    return True

def animate(data, info):
    data.rotation_deg += 1.0
    return TimerCallbackReturn.continue_and_refresh_dom()

def start_timer(data, info):
    timer = Timer.create(
        data, animate, info.get_system_time_fn()
    )
    info.add_timer(TimerId.unique(), timer)

def startup_window(data, info):
    if upload(data, info):
        start_timer(data, info)
    return Update.DoNothing

def translation():
    half = PixelValue.percent(50.0)
    return StyleTransform.Translate(
        StyleTransformTranslate2D.create(half, half)
    )

def rotation(data):
    return StyleTransform.Rotate(
        AngleValue.deg(data.rotation_deg)
    )

def draw(texture, buffer, size, color, transforms):
    texture.draw_tesselated_svg_gpu_node(
        buffer,
        size,
        ColorU.from_str(color),
        transforms,
    )

def render_texture(data, info, size):
    gl = info.get_gl_context()
    fill = data.fill_vertex_buffer
    stroke = data.stroke_vertex_buffer
    if gl is None or fill is None or stroke is None:
        return None
    texture = Texture.allocate_rgba8(
        gl, size, ColorU.from_str(BACKGROUND)
    )
    texture.clear()
    draw(texture, fill, size, FILL_COLOR,
         [translation(), rotation(data)])
    draw(texture, stroke, size, STROKE_COLOR, [rotation(data)])
    texture.apply_fxaa()
    return ImageRef.gl_texture(texture)

def null_image(size):
    return ImageRef.null_image(
        size.width, size.height, RawImageFormat.R8, b""
    )

def render_image(data, info):
    size = info.get_bounds().get_physical_size()
    image = render_texture(data, info, size)
    return image if image is not None else null_image(size)

def layout(data, info):
    button = (
        Button.create(BUTTON_TEXT)
        .dom()
        .with_css(BUTTON_STYLE)
    )
    image = (
        Dom.create_image(ImageRef.callback(render_image, data))
        .with_css(IMAGE_STYLE)
        .with_child(button)
    )
    return (
        Dom.create_body()
        .with_css(BODY_STYLE)
        .with_child(image)
    )

def window_options():
    window = WindowCreateOptions.create(layout)
    state = window.window_state
    flags = state.flags
    flags.frame = WindowFrame.Maximized
    state.flags = flags
    window.window_state = state
    window.create_callback = startup_window
    return window

multipolygons = [multipolygon(d) for d in read_datasets()]
print("parsed %d multipolygons!" % len(multipolygons))

state = OpenGlState(
    tessellate_fill(multipolygons),
    tessellate_stroke(multipolygons),
)
app = App.create(state, AppConfig.create())
app.run(window_options())
