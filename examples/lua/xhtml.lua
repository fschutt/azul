local azul = require('azul')

local SCRIPT_DIR = arg[0]:match('^(.*)[/\\]') or '.'
local DOC_PATH = SCRIPT_DIR .. '/../assets/spreadsheet.xhtml'

local HEADING_STYLE = 'font-size:20px;font-weight:bold;'
  .. 'color:#a61b1b;margin-bottom:8px;'
local DETAIL_STYLE = 'font-size:13px;color:#5f2120;'
local BODY_STYLE = 'display:flex;flex-direction:column;'
  .. 'padding:24px;background:#fdf2f2;'

local function text_box(css, text)
  return azul.Dom.create_div()
    :with_css(css)
    :add_child(azul.Dom.create_p_with_text(text))
end

local function error_dom(message)
  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(text_box(HEADING_STYLE, 'XHTML load failed'))
    :add_child(text_box(DETAIL_STYLE, message))
end

local function layout(_data, _info)
  local file, err = io.open(DOC_PATH, 'rb')
  if not file then
    return error_dom(err)
  end
  local src = file:read('*a')
  file:close()

  local ok, parsed = pcall(azul.Xml.from_str, src)
  if not ok then
    return error_dom(parsed)
  end
  return azul.Dom.create_from_parsed_xml(parsed)
end

local app = azul.App.create(nil, azul.AppConfig.create())
local window = azul.WindowCreateOptions.create(layout)
app:run(window)
