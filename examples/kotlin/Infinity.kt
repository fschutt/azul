package com.azul.infinity

import com.azul.*
import com.azul.AzulHostInvoker.CallbackWithData

const val TOTAL_ROWS = 1000000
const val ROW_HEIGHT = 22
const val VISIBLE_ROWS = 60
const val PAGE = 25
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

const val CORNER_CSS =
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;border-right:1px solid #9aa2ae;" +
    "background:#d3d8e0;"
const val HEADER_CSS =
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;padding-left:6px;font-size:11px;" +
    "font-weight:bold;color:#33404f;overflow:hidden;" +
    "border-right:1px solid #9aa2ae;"
const val ROW_HEAD_CSS =
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;text-align:center;font-size:11px;" +
    "color:#444444;background:#eceff4;" +
    "border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;"
const val CELL_CSS =
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;padding-left:6px;" +
    "padding-right:6px;font-size:12px;color:#1f2933;" +
    "text-align:%s;overflow:hidden;" +
    "border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;"

class State {
    val totalRows = TOTAL_ROWS
    var firstRow = 0
}

fun scroll() = EventFilterHelpers.hover(
    HoverEventFilter.Scroll.value)

fun click() = EventFilterHelpers.hover(
    HoverEventFilter.MouseUp.value)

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

fun sheetRows(data: State): Dom {
    val grid = Dom.createDiv()
    val first = data.firstRow
    val last = minOf(first + VISIBLE_ROWS, data.totalRows)
    for (row in first until last) {
        grid.addChild(sheetRow(row))
    }
    return grid
}

fun scrollBy(data: State, rows: Int): Update {
    val last = data.totalRows - VISIBLE_ROWS
    val first = (data.firstRow + rows).coerceIn(0, last)
    if (first == data.firstRow) {
        return Update.DoNothing
    }
    data.firstRow = first
    return Update.RefreshDom
}

fun onScroll(data: State, info: CallbackInfo): Update {
    val delta = info.getScrollDelta(
        AzDomId.default(), NodeId.create(0))
        ?: return Update.DoNothing
    val rows = if (delta.y > 0) -PAGE else PAGE
    return scrollBy(data, rows)
}

fun onNext(data: State, info: CallbackInfo) =
    scrollBy(data, PAGE)

fun onPrev(data: State, info: CallbackInfo) =
    scrollBy(data, -PAGE)

fun pager(
    label: String,
    data: State,
    callback: CallbackWithData<State>
) = div("padding:2px 10px;margin-right:6px;" +
        "background:#ffffff;color:#33404f;" +
        "border:1px solid #b6bcc6;font-size:11px;" +
        "cursor:pointer;")
    .withChild(text(label))
    .withCallback(click(), data, callback)

fun layout(data: State, info: LayoutCallbackInfo): Dom {
    val title = div("padding:8px 12px;background:#217346;" +
            "color:white;font-size:13px;" +
            "font-weight:bold;")
        .withChild(text(
            "Sheet1  -  %d rows x %d columns".format(
                data.totalRows,
                COL_LABELS.size)))

    val viewport = div("flex-grow:1;overflow-y:auto;" +
            "overflow-x:hidden;background:#ffffff;")
        .withCallback(scroll(), data, ::onScroll)
        .withChild(sheetRows(data))

    val status = div("display:flex;flex-direction:row;" +
            "align-items:center;padding:4px 12px;" +
            "background:#f1f3f6;" +
            "border-top:1px solid #c9ced6;" +
            "color:#55606e;font-size:11px;")
        .withChild(pager("Prev", data, ::onPrev))
        .withChild(pager("Next", data, ::onNext))
        .withChild(text(
            "rows %d - %d of %d".format(
                data.firstRow + 1,
                data.firstRow + VISIBLE_ROWS,
                data.totalRows)))

    return Dom.createBody()
        .withCss("display:flex;flex-direction:column;" +
                "height:100%;margin:0;padding:0;" +
                "font-family:sans-serif;background:#ffffff;")
        .withChild(title)
        .withChild(columnHeader())
        .withChild(viewport)
        .withChild(status)
}

fun main() {
    App.create(State(), ::layout).use { app ->
        app.run(WindowCreateOptions.create())
    }
}
