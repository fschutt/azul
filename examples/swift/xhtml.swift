import Foundation
import Azul

let headingStyle =
    "font-size:20px;font-weight:bold;color:#a61b1b;" +
    "margin-bottom:8px;"
let detailStyle = "font-size:13px;color:#5f2120;"
let pageStyle =
    "display:flex;flex-direction:column;padding:24px;" +
    "background:#fdf2f2;"

let docPath = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .appendingPathComponent("assets/spreadsheet.xhtml")
    .path

final class Viewer {}

func errorDom(_ message: String) -> Dom {
    let heading = Dom.div()
        .withCss(headingStyle)
        .withChild(Dom.pWithText("XHTML load failed"))
    let detail = Dom.div()
        .withCss(detailStyle)
        .withChild(Dom.pWithText(message))
    return Dom.body()
        .withCss(pageStyle)
        .withChild(heading)
        .withChild(detail)
}

func layout(
    _ data: Viewer,
    _ info: LayoutCallbackInfo
) -> Dom {
    let src: String
    do {
        src = try String(
            contentsOfFile: docPath,
            encoding: .utf8)
    } catch {
        return errorDom(error.localizedDescription)
    }

    do {
        return Dom.fromParsedXml(try Xml.fromStr(src))
    } catch {
        return errorDom("\(error)")
    }
}

let app = App(Viewer(), AppConfig())
let window = WindowCreateOptions(layout)
app.run(window)
