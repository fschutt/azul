package com.azul

import java.nio.file.{Files, Path}
import scala.util.Using

object Xhtml {
  val DocPath = Path.of("..", "assets", "spreadsheet.xhtml")

  def main(args: Array[String]): Unit = {
    val model = new AnyRef
    Using.resource(App.create(model, layout(_, _))) { app =>
      app.run(WindowCreateOptions.create())
    }
  }

  def block(css: String, text: String): Dom =
    Dom.createDiv()
      .withCss(css)
      .withChild(Dom.createPWithText(text))

  def errorDom(message: String): Dom = {
    val heading = block(
      "font-size:20px;font-weight:bold;" +
      "color:#a61b1b;margin-bottom:8px;",
      "XHTML load failed")
    val detail = block(
      "font-size:13px;color:#5f2120;",
      message)
    Dom.createBody()
      .withCss("display:flex;flex-direction:column;" +
        "padding:24px;background:#fdf2f2;")
      .withChild(heading)
      .withChild(detail)
  }

  def layout(data: AnyRef, info: LayoutCallbackInfo): Dom =
    try {
      val source = Files.readString(DocPath)
      Dom.createFromParsedXml(Xml.fromStr(source))
    } catch {
      case err: Exception => errorDom(err.toString)
    }
}
