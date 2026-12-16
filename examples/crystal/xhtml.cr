require "azul"

DOC_PATH =
  File.join(__DIR__, "..", "assets", "spreadsheet.xhtml")

class Viewer
end

def error_dom(message)
  heading = Azul::Dom.div
    .with_css(
      "font-size:20px;font-weight:bold;color:#a61b1b;" +
      "margin-bottom:8px;"
    )
    .with_child(Azul::Dom.p_with_text("XHTML load failed"))

  detail = Azul::Dom.div
    .with_css("font-size:13px;color:#5f2120;")
    .with_child(Azul::Dom.p_with_text(message))

  Azul::Dom.body
    .with_css(
      "display:flex;flex-direction:column;padding:24px;" +
      "background:#fdf2f2;"
    )
    .with_child(heading)
    .with_child(detail)
end

def layout(data, info)
  xml = Azul::Xml.from_str(File.read(DOC_PATH))
  Azul::Dom.from_parsed_xml(xml)
rescue error
  error_dom(error.message.to_s)
end

window = Azul::WindowCreateOptions.new(
  ->layout(Viewer, Azul::LayoutCallbackInfo)
)
app = Azul::App.new(Viewer.new, Azul::AppConfig.new)
app.run(window)
