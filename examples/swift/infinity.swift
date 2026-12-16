import Foundation
import Azul

typealias Handler = (SheetState, CallbackInfo) -> Update

let visibleRows = 60
let rowHeight = 22
let colWidth = 92
let rowHeadWidth = 52
let pageRows = 25

let colLabels = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L",
]
let colTitles = [
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax", "Total", "Q1", "Q2", "Q3", "Q4",
]
let products = [
    "Widget", "Gasket", "Flange", "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve",
]
let regions = ["North", "South", "East", "West", "Central"]

let headerStyle =
    "display:flex;flex-direction:row;" +
    "background:#dfe3ea;" +
    "border-bottom:1px solid #9aa2ae;"
let pagerStyle =
    "padding:2px 10px;margin-right:6px;" +
    "background:#ffffff;color:#33404f;" +
    "border:1px solid #b6bcc6;font-size:11px;" +
    "cursor:pointer;"
let titleStyle =
    "padding:8px 12px;background:#217346;color:white;" +
    "font-size:13px;font-weight:bold;"
let viewportStyle =
    "flex-grow:1;overflow-y:auto;overflow-x:hidden;" +
    "background:#ffffff;"
let statusStyle =
    "display:flex;flex-direction:row;" +
    "align-items:center;padding:4px 12px;" +
    "background:#f1f3f6;border-top:1px solid #c9ced6;" +
    "color:#55606e;font-size:11px;"
let pageStyle =
    "display:flex;flex-direction:column;height:100%;" +
    "margin:0;padding:0;font-family:sans-serif;" +
    "background:#ffffff;"

final class SheetState {
    let totalRows = 1000000
    var firstRow = 0
}

func cornerStyle(_ width: Int) -> String {
    "width:\(width)px;min-width:\(width)px;height:24px;" +
    "line-height:24px;border-right:1px solid #9aa2ae;" +
    "background:#d3d8e0;"
}

func titleCellStyle(_ width: Int) -> String {
    "width:\(width)px;min-width:\(width)px;height:24px;" +
    "line-height:24px;padding-left:6px;font-size:11px;" +
    "font-weight:bold;color:#33404f;overflow:hidden;" +
    "border-right:1px solid #9aa2ae;"
}

func rowStyle(_ height: Int, _ band: String) -> String {
    "display:flex;flex-direction:row;height:\(height)px;" +
    "background:\(band);"
}

func rowHeadStyle(_ width: Int, _ height: Int) -> String {
    "width:\(width)px;min-width:\(width)px;" +
    "height:\(height)px;line-height:\(height)px;" +
    "text-align:center;font-size:11px;color:#444444;" +
    "background:#eceff4;border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;"
}

func dataCellStyle(
    _ width: Int,
    _ height: Int,
    _ align: String
) -> String {
    "width:\(width)px;min-width:\(width)px;" +
    "height:\(height)px;line-height:\(height)px;" +
    "padding-left:6px;padding-right:6px;" +
    "font-size:12px;color:#1f2933;text-align:\(align);" +
    "overflow:hidden;border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;"
}

func hash2(_ row: Int, _ col: Int) -> UInt32 {
    let mixed = UInt64(row) &* 2654435761 ^ UInt64(col) &* 40503
    var h = UInt32(truncatingIfNeeded: mixed)
    h ^= h >> 13
    h = h &* 1274126177
    return h ^ (h >> 16)
}

func cellText(_ row: Int, _ col: Int) -> String {
    let h = Int(hash2(row, col))
    switch col {
    case 0: return String(format: "SO-%06d", 100000 + row)
    case 1: return products[h % products.count]
    case 2: return regions[h % regions.count]
    case 3: return String(h % 90 + 10)
    default:
        return String(format: "%d.%02d", h % 900 + 10, h % 100)
    }
}

func cell(_ text: String, _ css: String) -> Dom {
    Dom.div()
        .withCss(css)
        .withChild(Dom.pWithText(text))
}

func titleCell(_ label: String, _ title: String) -> Dom {
    cell("\(label)   \(title)", titleCellStyle(colWidth))
}

func columnHeader() -> Dom {
    let titles = zip(colLabels, colTitles).map(titleCell)
    return Dom.div()
        .withCss(headerStyle)
        .withChild(cell("", cornerStyle(rowHeadWidth)))
        .withChildren(titles)
}

func dataCell(_ index: Int, _ col: Int) -> Dom {
    let align = col >= 3 ? "right" : "left"
    return cell(
        cellText(index, col),
        dataCellStyle(colWidth, rowHeight, align))
}

func sheetRow(_ index: Int) -> Dom {
    let band = index % 2 == 0 ? "#ffffff" : "#f6f8fb"
    let head = cell(
        String(index + 1),
        rowHeadStyle(rowHeadWidth, rowHeight))
    let cells = colLabels.indices.map { dataCell(index, $0) }
    return Dom.div()
        .withCss(rowStyle(rowHeight, band))
        .withChild(head)
        .withChildren(cells)
}

func sheetRows(_ data: SheetState) -> Dom {
    let end = min(data.firstRow + visibleRows, data.totalRows)
    return Dom.div()
        .withChildren((data.firstRow..<end).map(sheetRow))
}

func scrollBy(_ data: SheetState, _ rows: Int) -> Update {
    let last = data.totalRows - visibleRows
    let first = max(0, min(last, data.firstRow + rows))
    if first == data.firstRow {
        return .doNothing
    }
    data.firstRow = first
    return .refreshDom
}

func onScroll(
    _ data: SheetState,
    _ info: CallbackInfo
) -> Update {
    guard let delta = info.getScrollDelta(
        DomId(inner: 0),
        NodeId(inner: 0)
    ) else {
        return .doNothing
    }
    return scrollBy(data, delta.y > 0 ? -pageRows : pageRows)
}

func onPageDown(
    _ data: SheetState,
    _ info: CallbackInfo
) -> Update {
    scrollBy(data, pageRows)
}

func onPageUp(
    _ data: SheetState,
    _ info: CallbackInfo
) -> Update {
    scrollBy(data, -pageRows)
}

func pagerButton(
    _ text: String,
    _ data: SheetState,
    _ callback: @escaping Handler
) -> Dom {
    Dom.div()
        .withCss(pagerStyle)
        .withChild(Dom.pWithText(text))
        .withCallback(
            .hover(.mouseUp),
            data: data,
            callback: callback)
}

func layout(
    _ data: SheetState,
    _ info: LayoutCallbackInfo
) -> Dom {
    let caption = "Sheet1  -  \(data.totalRows) rows x " +
        "\(colLabels.count) columns"
    let title = Dom.div()
        .withCss(titleStyle)
        .withChild(Dom.pWithText(caption))

    let viewport = Dom.div()
        .withCss(viewportStyle)
        .withCallback(
            .hover(.scroll),
            data: data,
            callback: onScroll)
        .withChild(sheetRows(data))

    let firstShown = data.firstRow + 1
    let lastShown = data.firstRow + visibleRows
    let range = "rows \(firstShown) - \(lastShown) " +
        "of \(data.totalRows)"
    let status = Dom.div()
        .withCss(statusStyle)
        .withChild(pagerButton("Prev", data, onPageUp))
        .withChild(pagerButton("Next", data, onPageDown))
        .withChild(Dom.pWithText(range))

    return Dom.body()
        .withCss(pageStyle)
        .withChild(title)
        .withChild(columnHeader())
        .withChild(viewport)
        .withChild(status)
}

let window = WindowCreateOptions(layout)
let app = App(SheetState(), AppConfig())
app.run(window)
