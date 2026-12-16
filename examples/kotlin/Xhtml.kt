package com.azul.xhtml

import com.azul.*
import java.io.File

private val DOC_PATH = File("..", "assets/spreadsheet.xhtml")

fun block(css: String, text: String) = Dom.createDiv()
    .withCss(css)
    .withChild(Dom.createPWithText(text))

fun errorDom(message: String): Dom {
    val heading = block(
        "font-size:20px;font-weight:bold;" +
        "color:#a61b1b;margin-bottom:8px;",
        "XHTML load failed")
    val detail = block(
        "font-size:13px;color:#5f2120;",
        message)
    return Dom.createBody()
        .withCss("display:flex;flex-direction:column;" +
                "padding:24px;background:#fdf2f2;")
        .withChild(heading)
        .withChild(detail)
}

fun layout(data: Any, info: LayoutCallbackInfo): Dom =
    try {
        val source = DOC_PATH.readText()
        Dom.createFromParsedXml(Xml.fromStr(source))
    } catch (err: Exception) {
        errorDom(err.toString())
    }

fun main() {
    App.create(Any(), ::layout).use { app ->
        app.run(WindowCreateOptions.create())
    }
}
