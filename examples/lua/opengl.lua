local azul = require('azul')

local SCRIPT_DIR = arg[0]:match('^(.*)[/\\]') or '.'
local DATA_PATH = SCRIPT_DIR .. '/../assets/testdata.json'

local BODY_STYLE = 'background: linear-gradient(blue, black); '
  .. 'padding: 10px;'
local IMAGE_STYLE = 'flex-grow: 1; border-radius: 50px; '
  .. 'box-sizing: border-box; '
  .. 'box-shadow: 0px 0px 10px black;'
local BUTTON_STYLE = 'margin-top: 50px; margin-left: 50px;'
local BUTTON_TEXT = 'Button drawn on top of OpenGL!'

local BACKGROUND = '#ffffffef'
local FILL_COLOR = '#cc00cc'
local STROKE_COLOR = '#158DE3'
local STROKE_WIDTH = 4.0

local ORIGIN_X = 13.804483
local ORIGIN_Y = 51.05274
local SCALE = 50000.0
local OFFSET = 700.0

local function count(json)
  return tonumber(json:len())
end

local function number_at(json, index)
  return json:get_index(index):as_float()
end

local function project(point)
  local x = number_at(point, 0) - ORIGIN_X
  local y = number_at(point, 1) - ORIGIN_Y
  return azul.SvgPoint.create(
    (x * SCALE + OFFSET) * 2.0,
    (y * SCALE + OFFSET) * 2.0
  )
end

local function ring_path(ring)
  local elements = {}
  local last = nil
  for i = 0, count(ring) - 1 do
    local current = project(ring:get_index(i))
    if last then
      local line = azul.SvgLine.create(last, current)
      elements[#elements + 1] = azul.SvgPathElement.line(line)
    end
    last = current
  end
  return azul.SvgPath.create(
    azul.SvgPathElementVec.from_list(elements)
  )
end

local function multipolygon(dataset)
  local rings = dataset:get_key('coordinates'):get_index(0)
  local paths = {}
  for i = 0, count(rings) - 1 do
    paths[#paths + 1] = ring_path(rings:get_index(i))
  end
  return azul.SvgMultiPolygon.create(
    azul.SvgPathVec.from_list(paths)
  )
end

local function read_file(path)
  local file, err = io.open(path, 'rb')
  if not file then
    io.stderr:write('Error reading ', path, ': ', err, '\n')
    return '[]'
  end
  local text = file:read('*a')
  file:close()
  return text
end

local function parse_multipolygons(text)
  local datasets = azul.Json.parse(text)
  local multipolygons = {}
  for i = 0, count(datasets) - 1 do
    multipolygons[#multipolygons + 1] =
      multipolygon(datasets:get_index(i))
  end
  return multipolygons
end

local function fill_style()
  return azul.SvgFillStyle.createDefault()
end

local function stroke_style()
  local style = azul.SvgStrokeStyle.createDefault()
  style.line_width = STROKE_WIDTH
  return style
end

local STYLES = { fill = fill_style, stroke = stroke_style }

local function tessellate(multipolygons, kind)
  local method = 'tessellate_' .. kind
  local nodes = {}
  for _, mp in ipairs(multipolygons) do
    nodes[#nodes + 1] = mp[method](mp, STYLES[kind]())
  end
  return azul.TessellatedSvgNode.from_nodes(nodes)
end

local function take(data, key)
  local value = data[key]
  data[key] = nil
  return value
end

local function upload(data, info)
  local fill = take(data, 'fill_vertices_to_upload')
  local stroke = take(data, 'stroke_vertices_to_upload')
  local gl = info:get_gl_context()
  if not (fill and stroke and gl) then
    return false
  end
  data.fill_vertex_buffer =
    azul.TessellatedGPUSvgNode.create(fill, gl:clone())
  data.stroke_vertex_buffer =
    azul.TessellatedGPUSvgNode.create(stroke, gl)
  return true
end

local function animate(data, _info)
  data.rotation_deg = data.rotation_deg + 1.0
  return azul.TimerCallbackReturn.continue_and_refresh_dom()
end

local function start_timer(data, info)
  local timer = azul.Timer.create(
    data, animate, info:get_system_time_fn()
  )
  info:add_timer(azul.TimerId.unique(), timer)
end

local function startup_window(data, info)
  if upload(data, info) then
    start_timer(data, info)
  end
  return azul.Update.DoNothing
end

local function translation()
  local half = azul.PixelValue.percent(50.0)
  return azul.StyleTransform.translate(
    azul.StyleTransformTranslate2D.create(half, half)
  )
end

local function rotation(data)
  return azul.StyleTransform.rotate(
    azul.AngleValue.deg(data.rotation_deg)
  )
end

local function draw(texture, buffer, size, color, transforms)
  texture:draw_tesselated_svg_gpu_node(
    buffer:clone(),
    size,
    azul.ColorU.from_str(color),
    azul.StyleTransformVec.from_list(transforms)
  )
end

local function render_texture(data, info, size)
  local gl = info:get_gl_context()
  local fill = data.fill_vertex_buffer
  local stroke = data.stroke_vertex_buffer
  if not (gl and fill and stroke) then
    return nil
  end
  local texture = azul.Texture.allocate_rgba8(
    gl:clone(), size, azul.ColorU.from_str(BACKGROUND)
  )
  texture:clear()
  draw(texture, fill, size, FILL_COLOR,
    { translation(), rotation(data) })
  draw(texture, stroke, size, STROKE_COLOR,
    { rotation(data) })
  texture:apply_fxaa()
  return azul.ImageRef.gl_texture(texture)
end

local function null_image(size)
  return azul.ImageRef.null_image(
    size.width, size.height, azul.RawImageFormat.R8, {}
  )
end

local function render_image(data, info)
  local size = info:get_bounds():get_physical_size()
  return render_texture(data, info, size) or null_image(size)
end

local function layout(data, _info)
  local callback = azul.RenderImageCallback.create(render_image)
  local button = azul.Button.create(BUTTON_TEXT)
    :dom()
    :with_css(BUTTON_STYLE)
  local image = azul.Dom.create_image(
    azul.ImageRef.callback(callback:to_core(), data)
  )
    :with_css(IMAGE_STYLE)
    :add_child(button)
  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(image)
end

local multipolygons = parse_multipolygons(read_file(DATA_PATH))
print('parsed ' .. #multipolygons .. ' multipolygons!')

local fill = tessellate(multipolygons, 'fill')
local stroke = tessellate(multipolygons, 'stroke')

local state = {
  rotation_deg = 0.0,
  fill_vertices_to_upload = fill,
  stroke_vertices_to_upload = stroke,
}

local window = azul.WindowCreateOptions.create(layout):with({
  window_state = {
    flags = { frame = azul.WindowFrame.Maximized },
  },
  create_callback = azul.OptionCallback.some(
    azul.Callback.create(startup_window)
  ),
})
local app = azul.App.create(state, azul.AppConfig.create())
app:run(window)
