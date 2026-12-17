require "azul"
require "json"

DATA_PATH =
  File.join(__DIR__, "..", "assets", "testdata.json")

BODY_CSS =
  "background:linear-gradient(blue,black);padding:10px;"

IMAGE_CSS =
  "flex-grow:1;border-radius:50px;box-sizing:border-box;" +
    "box-shadow:0px 0px 10px black;"

BUTTON_CSS = "margin-top:50px;margin-left:50px;"

struct Dataset
  include JSON::Serializable

  getter coordinates : Array(Array(Array(Array(Float32))))
end

class State
  property rotation_deg = 0.0_f32
  property fill_to_upload : Azul::TessellatedSvgNode?
  property stroke_to_upload : Azul::TessellatedSvgNode?
  property fill_gpu : Azul::TessellatedGPUSvgNode?
  property stroke_gpu : Azul::TessellatedGPUSvgNode?

  def initialize(@fill_to_upload, @stroke_to_upload)
  end
end

def project(point)
  x = ((point[0] - 13.804483_f32) * 50000 + 700) * 2
  y = ((point[1] - 51.05274_f32) * 50000 + 700) * 2
  Azul::SvgPoint.new(x, y)
end

def ring_path(ring)
  items = ring.each_cons(2).map do |(from, to)|
    line = Azul::SvgLine.new(project(from), project(to))
    element = Azul::SvgPathElement::Line.new(line)
    element.as(Azul::SvgPathElement)
  end
  Azul::SvgPath.new(items.to_a)
end

def parse_multipolygons(text)
  Array(Dataset).from_json(text).map do |dataset|
    rings = dataset.coordinates[0].map do |ring|
      ring_path(ring)
    end
    Azul::SvgMultiPolygon.new(rings)
  end
rescue error : JSON::ParseException
  STDERR.puts "Error parsing JSON: #{error.message}"
  [] of Azul::SvgMultiPolygon
end

def fill_nodes(multipolygons)
  style = Azul::SvgFillStyle.new
  multipolygons.map do |polygon|
    polygon.tessellate_fill(style)
  end
end

def stroke_nodes(multipolygons)
  style = Azul::SvgStrokeStyle.new
  style.line_width = 4.0
  multipolygons.map do |polygon|
    polygon.tessellate_stroke(style)
  end
end

def null_image(size)
  Azul::ImageRef.null_image(
    size.width,
    size.height,
    Azul::RawImageFormat::R8,
    Bytes.empty
  )
end

def fill_transforms(rotation_deg)
  translate = Azul::StyleTransformTranslate2D.new(
    Azul::PixelValue.percent(50.0),
    Azul::PixelValue.percent(50.0)
  )
  [
    Azul::StyleTransform::Translate.new(translate),
    Azul::StyleTransform::Rotate.new(
      Azul::AngleValue.deg(rotation_deg)
    ),
  ] of Azul::StyleTransform
end

def stroke_transforms(rotation_deg)
  [
    Azul::StyleTransform::Rotate.new(
      Azul::AngleValue.deg(rotation_deg)
    ),
  ] of Azul::StyleTransform
end

def draw_texture(data, info, size)
  gl_context = info.gl_context || return
  fill = data.fill_gpu || return
  stroke = data.stroke_gpu || return
  rotation_deg = data.rotation_deg

  texture = Azul::Texture.allocate_rgba8(
    gl_context,
    size,
    Azul::ColorU.from_str("#ffffffef")
  )
  texture.clear
  texture.draw_tesselated_svg_gpu_node(
    fill.clone,
    size,
    Azul::ColorU.from_str("#cc00cc"),
    fill_transforms(rotation_deg)
  )
  texture.draw_tesselated_svg_gpu_node(
    stroke.clone,
    size,
    Azul::ColorU.from_str("#158DE3"),
    stroke_transforms(rotation_deg)
  )
  texture.apply_fxaa
  Azul::ImageRef.gl_texture(texture)
end

def render_texture(data, info)
  size = info.bounds.physical_size
  draw_texture(data, info, size) || null_image(size)
end

def upload_buffers(data, info)
  fill = data.fill_to_upload || return
  stroke = data.stroke_to_upload || return
  data.fill_to_upload = nil
  data.stroke_to_upload = nil
  gl_context = info.gl_context || return
  data.fill_gpu =
    Azul::TessellatedGPUSvgNode.new(fill, gl_context.clone)
  data.stroke_gpu =
    Azul::TessellatedGPUSvgNode.new(stroke, gl_context)
end

def animate(data, info)
  data.rotation_deg += 1.0
  Azul::TimerCallbackReturn.new(
    Azul::Update::RefreshDom,
    Azul::TerminateTimer::Continue
  )
end

def startup_window(data, info)
  upload_buffers(data, info)
  timer = Azul::Timer.new(
    data,
    ->animate(State, Azul::TimerCallbackInfo),
    info.system_time_fn
  )
  info.add_timer(Azul::TimerId.unique, timer)
  Azul::Update::DoNothing
end

def layout(data, info)
  callback = Azul::RenderImageCallback.new(
    ->render_texture(State, Azul::RenderImageCallbackInfo)
  )
  button = Azul::Button.new("Button drawn on top of OpenGL!")
    .dom
    .with_css(BUTTON_CSS)
  source = Azul::ImageRef.callback(callback.to_core, data)
  image = Azul::Dom.image(source)
    .with_css(IMAGE_CSS)
    .with_child(button)

  Azul::Dom.body
    .with_css(BODY_CSS)
    .with_child(image)
end

multipolygons = parse_multipolygons(File.read(DATA_PATH))
fill = fill_nodes(multipolygons)
stroke = stroke_nodes(multipolygons)
state = State.new(
  Azul::TessellatedSvgNode.from_nodes(fill),
  Azul::TessellatedSvgNode.from_nodes(stroke)
)

window = Azul::WindowCreateOptions.new(
  ->layout(State, Azul::LayoutCallbackInfo)
)
window.window_state.flags.frame = Azul::WindowFrame::Maximized
window.create_callback = Azul::Callback.new(
  ->startup_window(State, Azul::CallbackInfo)
)
app = Azul::App.new(state, Azul::AppConfig.new)
app.run(window)
