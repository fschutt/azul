package main

import (
	"fmt"

	azul "azul.rs/ui/go"
)

const (
	totalRows    = 1000000
	rowHeight    = 22
	visibleRows  = 48
	colWidth     = 92
	rowHeadWidth = 52
	sheetWidth   = rowHeadWidth + 12*colWidth
)

var colLabels = []string{
	"A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L",
}

var colTitles = []string{
	"Order", "Product", "Region", "Qty", "Unit", "Net",
	"Tax", "Total", "Q1", "Q2", "Q3", "Q4",
}

var products = []string{
	"Widget", "Gasket", "Flange", "Bearing",
	"Bracket", "Spindle", "Coupler", "Sleeve",
}

var regions = []string{
	"North", "South", "East", "West", "Central",
}

const headerStyle = "display:flex;flex-direction:row;" +
	"background:#dfe3ea;border-bottom:1px solid #9aa2ae;"

const cornerStyle = "box-sizing:border-box;" +
	"width:%[1]dpx;min-width:%[1]dpx;" +
	"height:24px;line-height:24px;" +
	"border-right:1px solid #9aa2ae;background:#d3d8e0;"

const titleCellStyle = "box-sizing:border-box;" +
	"width:%[1]dpx;min-width:%[1]dpx;" +
	"height:24px;line-height:24px;padding-left:6px;" +
	"font-size:11px;font-weight:bold;color:#33404f;" +
	"overflow:hidden;border-right:1px solid #9aa2ae;"

const rowStyle = "display:flex;flex-direction:row;" +
	"height:%dpx;background:%s;"

const rowHeadStyle = "box-sizing:border-box;" +
	"width:%[1]dpx;min-width:%[1]dpx;" +
	"height:%[2]dpx;line-height:%[2]dpx;text-align:center;" +
	"font-size:11px;color:#444444;background:#eceff4;" +
	"border-right:1px solid #b6bcc6;" +
	"border-bottom:1px solid #d7dbe2;"

const dataCellStyle = "box-sizing:border-box;" +
	"width:%[1]dpx;min-width:%[1]dpx;" +
	"height:%[2]dpx;line-height:%[2]dpx;" +
	"padding-left:6px;padding-right:6px;" +
	"font-size:12px;color:#1f2933;text-align:%[3]s;" +
	"overflow:hidden;border-right:1px solid #d7dbe2;" +
	"border-bottom:1px solid #d7dbe2;"

const titleStyle = "padding:8px 12px;background:#217346;" +
	"color:white;font-size:13px;font-weight:bold;"

const viewStyle = "display:flex;flex-grow:1;overflow-y:auto;" +
	"overflow-x:hidden;background:#ffffff;"

const statusStyle = "padding:4px 12px;background:#f1f3f6;" +
	"border-top:1px solid #c9ced6;color:#55606e;" +
	"font-size:11px;"

const pageStyle = "display:flex;flex-direction:column;" +
	"height:100%;margin:0;padding:0;" +
	"font-family:sans-serif;background:#ffffff;"

type sheetState struct {
	totalRows int
}

func hash2(row, col int) uint32 {
	h := uint32(uint64(row)*2654435761 ^ uint64(col)*40503)
	h ^= h >> 13
	h *= 1274126177
	return h ^ h>>16
}

func cellText(row, col int) string {
	h := int(hash2(row, col))
	switch col {
	case 0:
		return fmt.Sprintf("SO-%06d", 100000+row)
	case 1:
		return products[h%len(products)]
	case 2:
		return regions[h%len(regions)]
	case 3:
		return fmt.Sprint(h%90 + 10)
	}
	return fmt.Sprintf("%d.%02d", h%900+10, h%100)
}

func cell(text, css string) *azul.Dom {
	return azul.DomCreateDiv().
		WithCss(azul.Str(css)).
		WithChild(azul.DomCreatePWithText(azul.Str(text)))
}

func columnHeader() *azul.Dom {
	header := azul.DomCreateDiv().
		WithCss(azul.Str(headerStyle))
	corner := fmt.Sprintf(cornerStyle, rowHeadWidth)
	header = header.WithChild(cell("", corner))
	for i, label := range colLabels {
		title := fmt.Sprintf("%s   %s", label, colTitles[i])
		style := fmt.Sprintf(titleCellStyle, colWidth)
		header = header.WithChild(cell(title, style))
	}
	return header
}

func dataCellCss(col int) string {
	align := "left"
	if col >= 3 {
		align = "right"
	}
	return fmt.Sprintf(
		dataCellStyle,
		colWidth,
		rowHeight,
		align,
	)
}

func sheetRow(index int) *azul.Dom {
	band := "#ffffff"
	if index%2 != 0 {
		band = "#f6f8fb"
	}
	css := fmt.Sprintf(rowStyle, rowHeight, band)
	head := fmt.Sprintf(rowHeadStyle, rowHeadWidth, rowHeight)
	row := azul.DomCreateDiv().WithCss(azul.Str(css))
	row = row.WithChild(cell(fmt.Sprint(index+1), head))
	for col := range colLabels {
		text := cellText(index, col)
		row = row.WithChild(cell(text, dataCellCss(col)))
	}
	return row
}

func rect(x, y, width, height float32) *azul.LogicalRect {
	return azul.LogicalRectCreate(
		azul.LogicalPositionCreate(x, y),
		azul.LogicalSizeCreate(width, height),
	)
}

func renderRows(
	state *sheetState,
	info *azul.VirtualViewCallbackInfo,
) *azul.VirtualViewReturn {
	total := state.totalRows
	scrollY := max(info.ScrollOffset().Y, 0)
	first := min(int(scrollY/rowHeight), total-1)
	count := min(visibleRows, total-first)

	container := azul.DomCreateDiv()
	for i := 0; i < count; i++ {
		container = container.WithChild(sheetRow(first + i))
	}

	return azul.VirtualViewReturnWithDom(
		container,
		rect(0, float32(first*rowHeight), sheetWidth,
			float32(count*rowHeight)),
		rect(0, 0, sheetWidth, float32(total*rowHeight)),
	)
}

func layout(
	state *sheetState,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	caption := fmt.Sprintf(
		"Sheet1  -  %d rows x %d columns",
		totalRows,
		len(colLabels),
	)
	title := cell(caption, titleStyle)

	view := azul.DomCreateVirtualView(
		state,
		azul.Bind(renderRows),
	).WithCss(azul.Str(viewStyle))

	status := cell(
		"Ready   -   only the visible band of cells "+
			"exists in the DOM",
		statusStyle,
	)

	return azul.DomCreateBody().
		WithCss(azul.Str(pageStyle)).
		WithChild(title).
		WithChild(columnHeader()).
		WithChild(view).
		WithChild(status)
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	state := &sheetState{totalRows: totalRows}
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	windowState := window.WindowState()
	windowState.SetTitle("Infinity - 1M row spreadsheet")
	size := windowState.Size()
	size.Dimensions.Width = sheetWidth + 18
	size.Dimensions.Height = 620
	windowState.SetSize(size)

	app := azul.AppCreate(state, azul.AppConfigCreate())
	app.Run(window)
}
