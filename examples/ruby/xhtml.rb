require 'azul'
include Azul

DOC_PATH = File.expand_path(
  '../assets/spreadsheet.xhtml', __dir__
)

HEADING_STYLE = 'font-size:20px;font-weight:bold;' +
  'color:#a61b1b;margin-bottom:8px;'
DETAIL_STYLE = 'font-size:13px;color:#5f2120;'
BODY_STYLE = 'display:flex;flex-direction:column;' +
  'padding:24px;background:#fdf2f2;'

def text_box(css, text)
  Dom.create_div
    .with_css(css)
    .with_child(Dom.create_p_with_text(text))
end

def error_dom(message)
  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(text_box(HEADING_STYLE, 'XHTML load failed'))
    .with_child(text_box(DETAIL_STYLE, message))
end

def layout(_model, _info)
  parsed = Xml.from_str(File.read(DOC_PATH))
  Dom.create_from_parsed_xml(parsed)
rescue StandardError => e
  error_dom(e.message)
end

app = App.create(nil, AppConfig.create)
window = WindowCreateOptions.create_with_layout(method(:layout))
app.run(window)
