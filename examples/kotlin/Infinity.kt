package com.azul.infinity

import com.azul.*

const val TOTAL_ROWS = 1000000
const val ROW_HEIGHT = 22
const val VISIBLE_ROWS = 48
const val COL_WIDTH = 92
const val ROW_HEAD_WIDTH = 52
const val MASK = 0xFFFFFFFFL

val COL_LABELS = listOf(
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L")
val COL_TITLES = listOf(
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax", "Total", "Q1", "Q2", "Q3", "Q4")
val PRODUCTS = listOf(
    "Widget", "Gasket", "Flange", "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve")
val REGIONS = listOf(
    "North", "South", "East", "West", "Central")

val SHEET_WIDTH =
    (ROW_HEAD_WIDTH + COL_LABELS.size * COL_WIDTH).toFloat()

const val CORNER_CSS =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;border-right:1px solid #9aa2ae;" +
    "background:#d3d8e0;"
const val HEADER_CSS =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;padding-left:6px;font-size:11px;" +
    "font-weight:bold;color:#33404f;overflow:hidden;" +
    "border-right:1px solid #9aa2ae;"
const val ROW_HEAD_CSS =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;text-align:center;font-size:11px;" +
    "color:#444444;background:#eceff4;" +
    "border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;"
const val CELL_CSS =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;padding-left:6px;" +
    "padding-right:6px;font-size:12px;color:#1f2933;" +
    "text-align:%s;overflow:hidden;" +
    "border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;"
const val VIEW_CSS =
    "display:flex;flex-grow:1;overflow-y:auto;" +
    "overflow-x:hidden;background:#ffffff;"
const val STATUS_CSS =
    "padding:4px 12px;background:#f1f3f6;" +
    "border-top:1px solid #c9ced6;" +
    "color:#55606e;font-size:11px;"

class State {
    val totalRows = TOTAL_ROWS
}

fun windowOptions(): WindowCreateOptions {
    val options = WindowCreateOptions.create()
    options.editWindowState {
        title = "Infinity - 1M row spreadsheet"
        editSize {
            dimensions.width = SHEET_WIDTH + 18.0f
            dimensions.height = 620.0f
        }
    }
    return options
}

fun hash2(row: Int, col: Int): Long {
    var h = (row * 2654435761L xor col * 40503L) and MASK
    h = h xor (h shr 13)
    h = (h * 1274126177L) and MASK
    return h xor (h shr 16)
}

fun cellText(row: Int, col: Int): String {
    val h = hash2(row, col)
    return when (col) {
        0 -> "SO-%06d".format(100000 + row)
        1 -> PRODUCTS[(h % PRODUCTS.size).toInt()]
        2 -> REGIONS[(h % REGIONS.size).toInt()]
        3 -> (h % 90 + 10).toString()
        else -> "%d.%02d".format(h % 900 + 10, h % 100)
    }
}

fun div(css: String) = Dom.createDiv().withCss(css)

fun text(text: String) = Dom.createPWithText(text)

fun cell(label: String, css: String) =
    div(css).withChild(text(label))

fun columnHeader(): Dom {
    val header = div("display:flex;flex-direction:row;" +
        "background:#dfe3ea;" +
        "border-bottom:1px solid #9aa2ae;")
    header.addChild(cell("", CORNER_CSS.format(
        ROW_HEAD_WIDTH,
        ROW_HEAD_WIDTH)))
    val css = HEADER_CSS.format(COL_WIDTH, COL_WIDTH)
    for ((label, title) in COL_LABELS.zip(COL_TITLES)) {
        header.addChild(cell("$label   $title", css))
    }
    return header
}

fun sheetRow(row: Int): Dom {
    val band = if (row % 2 == 0) "#ffffff" else "#f6f8fb"
    val line = div((
        "display:flex;flex-direction:row;" +
        "height:%dpx;background:%s;").format(ROW_HEIGHT, band))
    val head = ROW_HEAD_CSS.format(
        ROW_HEAD_WIDTH,
        ROW_HEAD_WIDTH,
        ROW_HEIGHT,
        ROW_HEIGHT)
    line.addChild(cell((row + 1).toString(), head))
    for (col in COL_LABELS.indices) {
        val align = if (col >= 3) "right" else "left"
        line.addChild(cell(cellText(row, col), CELL_CSS.format(
            COL_WIDTH,
            COL_WIDTH,
            ROW_HEIGHT,
            ROW_HEIGHT,
            align)))
    }
    return line
}

fun rect(x: Float, y: Float, width: Float, height: Float) =
    LogicalRect.create(
        AzLogicalPosition.create(x, y),
        AzLogicalSize.create(width, height))

fun renderRows(
    data: State,
    info: VirtualViewCallbackInfo
): VirtualViewReturn {
    val total = data.totalRows
    val scrollY = maxOf(0.0f, info.scrollOffset.y)
    val first = minOf((scrollY / ROW_HEIGHT).toInt(), total - 1)
    val count = minOf(VISIBLE_ROWS, total - first)

    val container = Dom.createDiv()
    for (i in 0 until count) {
        container.addChild(sheetRow(first + i))
    }

    return VirtualViewReturn.withDom(
        container,
        rect(
            0.0f,
            (first * ROW_HEIGHT).toFloat(),
            SHEET_WIDTH,
            (count * ROW_HEIGHT).toFloat()),
        rect(
            0.0f,
            0.0f,
            SHEET_WIDTH,
            (total * ROW_HEIGHT).toFloat()))
}

fun layout(data: State, info: LayoutCallbackInfo): Dom {
    val title = div("padding:8px 12px;background:#217346;" +
            "color:white;font-size:13px;" +
            "font-weight:bold;")
        .withChild(text(
            "Sheet1  -  %d rows x %d columns".format(
                data.totalRows,
                COL_LABELS.size)))

    val view = Dom.createVirtualView(data, ::renderRows)
        .withCss(VIEW_CSS)

    val status = div(STATUS_CSS)
        .withChild(text("Ready   -   only the visible band " +
                "of cells exists in the DOM"))

    return Dom.createBody()
        .withCss("display:flex;flex-direction:column;" +
                "height:100%;margin:0;padding:0;" +
                "font-family:sans-serif;background:#ffffff;")
        .withChild(title)
        .withChild(columnHeader())
        .withChild(view)
        .withChild(status)
}

fun main() {
    App.create(State(), ::layout).use { app ->
        app.run(windowOptions())
    }
}
