package com.azul

import com.azul.AzulHostInvoker.CallbackWithData
import scala.util.Using

class State {
  val totalRows = Infinity.TotalRows
  var firstRow = 0
}

object Infinity {
  val TotalRows = 1000000
  val RowHeight = 22
  val VisibleRows = 60
  val Page = 25
  val ColWidth = 92
  val RowHeadWidth = 52
  val Mask = 0xFFFFFFFFL

  val ColLabels = Seq(
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L")
  val ColTitles = Seq(
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax", "Total", "Q1", "Q2", "Q3", "Q4")
  val Products = Seq(
    "Widget", "Gasket", "Flange", "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve")
  val Regions = Seq("North", "South", "East", "West", "Central")

  val CornerCss =
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;border-right:1px solid #9aa2ae;" +
    "background:#d3d8e0;"
  val HeaderCss =
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;padding-left:6px;font-size:11px;" +
    "font-weight:bold;color:#33404f;overflow:hidden;" +
    "border-right:1px solid #9aa2ae;"
  val RowHeadCss =
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;text-align:center;font-size:11px;" +
    "color:#444444;background:#eceff4;" +
    "border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;"
  val CellCss =
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;padding-left:6px;" +
    "padding-right:6px;font-size:12px;color:#1f2933;" +
    "text-align:%s;overflow:hidden;" +
    "border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;"

  def main(args: Array[String]): Unit = {
    val model = new State
    Using.resource(App.create(model, layout(_, _))) { app =>
      app.run(WindowCreateOptions.create())
    }
  }

  def scroll(): AzEventFilter.ByValue =
    EventFilterHelpers.hover(HoverEventFilter.Scroll.value)

  def click(): AzEventFilter.ByValue =
    EventFilterHelpers.hover(HoverEventFilter.MouseUp.value)

  def hash2(row: Int, col: Int): Long = {
    var h = (row * 2654435761L ^ col * 40503L) & Mask
    h ^= h >> 13
    h = (h * 1274126177L) & Mask
    h ^ (h >> 16)
  }

  def cellText(row: Int, col: Int): String = {
    val h = hash2(row, col)
    col match {
      case 0 => "SO-%06d".format(100000 + row)
      case 1 => Products((h % Products.size).toInt)
      case 2 => Regions((h % Regions.size).toInt)
      case 3 => (h % 90 + 10).toString
      case _ => "%d.%02d".format(h % 900 + 10, h % 100)
    }
  }

  def div(css: String): Dom = Dom.createDiv().withCss(css)

  def text(text: String): Dom = Dom.createPWithText(text)

  def cell(label: String, css: String): Dom =
    div(css).withChild(text(label))

  def columnHeader(): Dom = {
    val header = div("display:flex;flex-direction:row;" +
      "background:#dfe3ea;" +
      "border-bottom:1px solid #9aa2ae;")
    header.addChild(cell("", CornerCss.format(
      RowHeadWidth,
      RowHeadWidth)))
    val css = HeaderCss.format(ColWidth, ColWidth)
    for ((label, title) <- ColLabels.zip(ColTitles)) {
      header.addChild(cell(s"$label   $title", css))
    }
    header
  }

  def sheetRow(row: Int): Dom = {
    val band = if (row % 2 == 0) "#ffffff" else "#f6f8fb"
    val line = div((
      "display:flex;flex-direction:row;" +
      "height:%dpx;background:%s;").format(RowHeight, band))
    val head = RowHeadCss.format(
      RowHeadWidth,
      RowHeadWidth,
      RowHeight,
      RowHeight)
    line.addChild(cell((row + 1).toString, head))
    for (col <- ColLabels.indices) {
      val align = if (col >= 3) "right" else "left"
      line.addChild(cell(cellText(row, col), CellCss.format(
        ColWidth,
        ColWidth,
        RowHeight,
        RowHeight,
        align)))
    }
    line
  }

  def sheetRows(data: State): Dom = {
    val grid = Dom.createDiv()
    val first = data.firstRow
    val last = math.min(first + VisibleRows, data.totalRows)
    for (row <- first until last) {
      grid.addChild(sheetRow(row))
    }
    grid
  }

  def scrollBy(data: State, rows: Int): Update = {
    val last = data.totalRows - VisibleRows
    val first = (data.firstRow + rows).min(last).max(0)
    if (first == data.firstRow) {
      Update.DoNothing
    } else {
      data.firstRow = first
      Update.RefreshDom
    }
  }

  def onScroll(data: State, info: CallbackInfo): Update = {
    val delta = info.getScrollDelta(
      AzDomId.createDefault(), NodeId.create(0))
    if (delta.isEmpty) {
      Update.DoNothing
    } else {
      val rows = if (delta.get.y > 0) -Page else Page
      scrollBy(data, rows)
    }
  }

  def onNext(data: State, info: CallbackInfo): Update =
    scrollBy(data, Page)

  def onPrev(data: State, info: CallbackInfo): Update =
    scrollBy(data, -Page)

  def pager(
    label: String,
    data: State,
    callback: CallbackWithData[State]
  ): Dom =
    div("padding:2px 10px;margin-right:6px;" +
      "background:#ffffff;color:#33404f;" +
      "border:1px solid #b6bcc6;font-size:11px;" +
      "cursor:pointer;")
      .withChild(text(label))
      .withCallback(click(), data, callback)

  def layout(data: State, info: LayoutCallbackInfo): Dom = {
    val title = div("padding:8px 12px;background:#217346;" +
      "color:white;font-size:13px;" +
      "font-weight:bold;")
      .withChild(text(
        "Sheet1  -  %d rows x %d columns".format(
          data.totalRows,
          ColLabels.size)))

    val viewport = div("flex-grow:1;overflow-y:auto;" +
      "overflow-x:hidden;background:#ffffff;")
      .withCallback(scroll(), data, onScroll(_, _))
      .withChild(sheetRows(data))

    val status = div("display:flex;flex-direction:row;" +
      "align-items:center;padding:4px 12px;" +
      "background:#f1f3f6;" +
      "border-top:1px solid #c9ced6;" +
      "color:#55606e;font-size:11px;")
      .withChild(pager("Prev", data, onPrev(_, _)))
      .withChild(pager("Next", data, onNext(_, _)))
      .withChild(text(
        "rows %d - %d of %d".format(
          data.firstRow + 1,
          data.firstRow + VisibleRows,
          data.totalRows)))

    Dom.createBody()
      .withCss("display:flex;flex-direction:column;" +
        "height:100%;margin:0;padding:0;" +
        "font-family:sans-serif;background:#ffffff;")
      .withChild(title)
      .withChild(columnHeader())
      .withChild(viewport)
      .withChild(status)
  }
}
