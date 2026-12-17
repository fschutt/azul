package com.azul

import scala.util.Using

class State {
  val totalRows = Infinity.TotalRows
}

object Infinity {
  val TotalRows = 1000000
  val RowHeight = 22
  val VisibleRows = 48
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

  val SheetWidth =
    (RowHeadWidth + ColLabels.size * ColWidth).toFloat

  val CornerCss =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;border-right:1px solid #9aa2ae;" +
    "background:#d3d8e0;"
  val HeaderCss =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:24px;" +
    "line-height:24px;padding-left:6px;font-size:11px;" +
    "font-weight:bold;color:#33404f;overflow:hidden;" +
    "border-right:1px solid #9aa2ae;"
  val RowHeadCss =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;text-align:center;font-size:11px;" +
    "color:#444444;background:#eceff4;" +
    "border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;"
  val CellCss =
    "box-sizing:border-box;" +
    "width:%dpx;min-width:%dpx;height:%dpx;" +
    "line-height:%dpx;padding-left:6px;" +
    "padding-right:6px;font-size:12px;color:#1f2933;" +
    "text-align:%s;overflow:hidden;" +
    "border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;"
  val ViewCss =
    "display:flex;flex-grow:1;overflow-y:auto;" +
    "overflow-x:hidden;background:#ffffff;"
  val StatusCss =
    "padding:4px 12px;background:#f1f3f6;" +
    "border-top:1px solid #c9ced6;" +
    "color:#55606e;font-size:11px;"

  def main(args: Array[String]): Unit = {
    val model = new State
    Using.resource(App.create(model, layout(_, _))) { app =>
      app.run(windowOptions())
    }
  }

  def windowOptions(): WindowCreateOptions = {
    val options = WindowCreateOptions.create()
    options.editWindowState { window =>
      window.setTitle("Infinity - 1M row spreadsheet")
      window.editSize { size =>
        size.dimensions.width = SheetWidth + 18.0f
        size.dimensions.height = 620.0f
      }
    }
    options
  }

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

  def rect(
    x: Float,
    y: Float,
    width: Float,
    height: Float
  ): LogicalRect =
    LogicalRect.create(
      AzLogicalPosition.create(x, y),
      AzLogicalSize.create(width, height))

  def renderRows(
    data: State,
    info: VirtualViewCallbackInfo
  ): VirtualViewReturn = {
    val total = data.totalRows
    val scrollY = math.max(0.0f, info.getScrollOffset.y)
    val first = math.min((scrollY / RowHeight).toInt, total - 1)
    val count = math.min(VisibleRows, total - first)

    val container = Dom.createDiv()
    for (i <- 0 until count) {
      container.addChild(sheetRow(first + i))
    }

    VirtualViewReturn.withDom(
      container,
      rect(
        0.0f,
        (first * RowHeight).toFloat,
        SheetWidth,
        (count * RowHeight).toFloat),
      rect(
        0.0f,
        0.0f,
        SheetWidth,
        (total * RowHeight).toFloat))
  }

  def layout(data: State, info: LayoutCallbackInfo): Dom = {
    val title = div("padding:8px 12px;background:#217346;" +
      "color:white;font-size:13px;" +
      "font-weight:bold;")
      .withChild(text(
        "Sheet1  -  %d rows x %d columns".format(
          data.totalRows,
          ColLabels.size)))

    val view = Dom.createVirtualView(data, renderRows(_, _))
      .withCss(ViewCss)

    val status = div(StatusCss)
      .withChild(text("Ready   -   only the visible band " +
        "of cells exists in the DOM"))

    Dom.createBody()
      .withCss("display:flex;flex-direction:column;" +
        "height:100%;margin:0;padding:0;" +
        "font-family:sans-serif;background:#ffffff;")
      .withChild(title)
      .withChild(columnHeader())
      .withChild(view)
      .withChild(status)
  }
}
