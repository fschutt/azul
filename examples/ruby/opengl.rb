require 'azul'
require 'json'
include Azul

DATA_PATH = File.expand_path(
  '../assets/testdata.json', __dir__
)

BODY_STYLE = 'background: linear-gradient(blue, black); ' +
  'padding: 10px;'
IMAGE_STYLE = 'flex-grow: 1; border-radius: 50px; ' +
  'box-sizing: border-box; ' +
  'box-shadow: 0px 0px 10px black;'
BUTTON_STYLE = 'margin-top: 50px; margin-left: 50px;'
BUTTON_TEXT = 'Button drawn on top of OpenGL!'

BACKGROUND = '#ffffffef'
FILL_COLOR = '#cc00cc'
STROKE_COLOR = '#158DE3'
STROKE_WIDTH = 4.0

ORIGIN_X = 13.804483
ORIGIN_Y = 51.05274
SCALE = 50000.0
OFFSET = 700.0

OpenGlState = Struct.new(
  :rotation_deg,
  :fill_vertices_to_upload, :stroke_vertices_to_upload,
  :fill_vertex_buffer, :stroke_vertex_buffer
)

def project(x, y)
  SvgPoint.create(
    ((x - ORIGIN_X) * SCALE + OFFSET) * 2.0,
    ((y - ORIGIN_Y) * SCALE + OFFSET) * 2.0
  )
end

def ring_path(ring)
  last = nil
  elements = ring.filter_map do |x, y|
    current = project(x, y)
    previous, last = last, current
    next unless previous
    SvgPathElement.line(SvgLine.create(previous, current))
  end
  SvgPath.create(SvgPathElementVec.from_list(elements))
end

def multipolygon(dataset)
  rings = dataset['coordinates'][0]
  SvgMultiPolygon.create(
    SvgPathVec.from_list(rings.map { |ring| ring_path(ring) })
  )
end

def read_datasets
  JSON.parse(File.read(DATA_PATH))
rescue SystemCallError, JSON::ParserError => e
  warn "Error parsing JSON: #{e.message}"
  []
end

def fill_style
  SvgFillStyle.create_default
end

def stroke_style
  SvgStrokeStyle.create_default.with(line_width: STROKE_WIDTH)
end

def tessellate_fill(multipolygons)
  nodes = multipolygons.map do |mp|
    mp.tessellate_fill(fill_style)
  end
  TessellatedSvgNode.from_nodes(nodes)
end

def tessellate_stroke(multipolygons)
  nodes = multipolygons.map do |mp|
    mp.tessellate_stroke(stroke_style)
  end
  TessellatedSvgNode.from_nodes(nodes)
end

def take(data, key)
  value = data[key]
  data[key] = nil
  value
end

def upload(data, info)
  fill = take(data, :fill_vertices_to_upload)
  stroke = take(data, :stroke_vertices_to_upload)
  gl = info.get_gl_context
  return false unless fill && stroke && gl

  data.fill_vertex_buffer =
    TessellatedGPUSvgNode.create(fill, gl.clone)
  data.stroke_vertex_buffer =
    TessellatedGPUSvgNode.create(stroke, gl)
  true
end

def animate(data, _info)
  data.rotation_deg += 1.0
  TimerCallbackReturn.continue_and_refresh_dom
end

def start_timer(data, info)
  timer = Timer.create(
    data, method(:animate), info.get_system_time_fn
  )
  info.add_timer(TimerId.unique, timer)
end

def startup_window(data, info)
  start_timer(data, info) if upload(data, info)
  Update::DoNothing
end

def translation
  half = PixelValue.percent(50.0)
  StyleTransform.translate(
    StyleTransformTranslate2D.create(half, half)
  )
end

def rotation(data)
  StyleTransform.rotate(AngleValue.deg(data.rotation_deg))
end

def draw(texture, buffer, size, color, transforms)
  texture.draw_tesselated_svg_gpu_node(
    buffer.clone,
    size,
    ColorU.from_str(color),
    StyleTransformVec.from_list(transforms)
  )
end

def render_texture(data, info, size)
  gl = info.get_gl_context
  fill = data.fill_vertex_buffer
  stroke = data.stroke_vertex_buffer
  return nil unless gl && fill && stroke

  texture = Texture.allocate_rgba8(
    gl.clone, size, ColorU.from_str(BACKGROUND)
  )
  texture.clear
  draw(texture, fill, size, FILL_COLOR,
       [translation, rotation(data)])
  draw(texture, stroke, size, STROKE_COLOR,
       [rotation(data)])
  texture.apply_fxaa
  ImageRef.gl_texture(texture)
end

def null_image(size)
  ImageRef.null_image(
    size[:width], size[:height], RawImageFormat::R8, []
  )
end

def render_image(data, info)
  bounds = HidpiAdjustedBounds.new(info.get_bounds)
  size = bounds.get_physical_size
  render_texture(data, info, size) || null_image(size)
end

def layout(data, _info)
  callback = RenderImageCallback.create(method(:render_image))
  button = Button.create(BUTTON_TEXT)
    .dom
    .with_css(BUTTON_STYLE)
  image = Dom
    .create_image(ImageRef.callback(callback.to_core, data))
    .with_css(IMAGE_STYLE)
    .with_child(button)
  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(image)
end

multipolygons = read_datasets.map { |d| multipolygon(d) }
puts "parsed #{multipolygons.size} multipolygons!"

state = OpenGlState.new(
  0.0,
  tessellate_fill(multipolygons),
  tessellate_stroke(multipolygons),
  nil,
  nil
)

window = WindowCreateOptions
  .create_with_layout(method(:layout))
  .with(
    window_state: { flags: { frame: WindowFrame::Maximized } },
    create_callback: OptionCallback.some(
      Callback.create(method(:startup_window))
    )
  )
app = App.create(RefAny.wrap(state), AppConfig.create)
app.run(window)
