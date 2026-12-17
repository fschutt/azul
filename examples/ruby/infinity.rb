require 'azul'
include Azul

TOTAL_ROWS = 1000000
ROW_HEIGHT = 22
VISIBLE_ROWS = 48

COL_LABELS = %w[A B C D E F G H I J K L]
COL_TITLES = %w[
  Order Product Region Qty Unit Net
  Tax Total Q1 Q2 Q3 Q4
]
PRODUCTS = %w[
  Widget Gasket Flange Bearing
  Bracket Spindle Coupler Sleeve
]
REGIONS = %w[North South East West Central]

COL_WIDTH = 92
ROW_HEAD_WIDTH = 52

BODY_STYLE = 'display:flex;flex-direction:column;height:100%;' +
  'margin:0;padding:0;font-family:sans-serif;' +
  'background:#ffffff;'
TITLE_STYLE = 'padding:8px 12px;background:#217346;' +
  'color:white;font-size:13px;font-weight:bold;'
HEADER_STYLE = 'display:flex;flex-direction:row;' +
  'background:#dfe3ea;border-bottom:1px solid #9aa2ae;'
CORNER_STYLE = 'box-sizing:border-box;' +
  'width:%dpx;min-width:%dpx;height:24px;' +
  'line-height:24px;border-right:1px solid #9aa2ae;' +
  'background:#d3d8e0;'
HEAD_STYLE = 'box-sizing:border-box;' +
  'width:%dpx;min-width:%dpx;height:24px;' +
  'line-height:24px;padding-left:6px;font-size:11px;' +
  'font-weight:bold;color:#33404f;overflow:hidden;' +
  'border-right:1px solid #9aa2ae;'
ROW_STYLE = 'display:flex;flex-direction:row;height:%dpx;' +
  'background:%s;'
ROW_HEAD_STYLE = 'box-sizing:border-box;' +
  'width:%dpx;min-width:%dpx;height:%dpx;' +
  'line-height:%dpx;text-align:center;font-size:11px;' +
  'color:#444444;background:#eceff4;' +
  'border-right:1px solid #b6bcc6;' +
  'border-bottom:1px solid #d7dbe2;'
CELL_STYLE = 'box-sizing:border-box;' +
  'width:%dpx;min-width:%dpx;height:%dpx;' +
  'line-height:%dpx;padding-left:6px;padding-right:6px;' +
  'font-size:12px;color:#1f2933;text-align:%s;' +
  'overflow:hidden;border-right:1px solid #d7dbe2;' +
  'border-bottom:1px solid #d7dbe2;'
VIEWPORT_STYLE = 'display:flex;flex-grow:1;' +
  'overflow-y:auto;overflow-x:hidden;background:#ffffff;'
STATUS_STYLE = 'padding:4px 12px;background:#f1f3f6;' +
  'border-top:1px solid #c9ced6;color:#55606e;' +
  'font-size:11px;'
TITLE_TEXT = 'Sheet1  -  %d rows x %d columns'
STATUS_TEXT = 'Ready   -   only the visible band of ' +
  'cells exists in the DOM'

SHEET_WIDTH = ROW_HEAD_WIDTH + COL_LABELS.length * COL_WIDTH

SheetState = Struct.new(:total_rows)

def hash2(row, col)
  h = ((row * 2654435761) ^ (col * 40503)) & 0xFFFFFFFF
  h ^= h >> 13
  h = (h * 1274126177) & 0xFFFFFFFF
  h ^ (h >> 16)
end

def cell_text(row, col)
  h = hash2(row, col)
  case col
  when 0 then format('SO-%06d', 100000 + row)
  when 1 then PRODUCTS[h % PRODUCTS.length]
  when 2 then REGIONS[h % REGIONS.length]
  when 3 then (h % 90 + 10).to_s
  else format('%d.%02d', h % 900 + 10, h % 100)
  end
end

def cell(text, css)
  Dom.create_div
    .with_css(css)
    .with_child(Dom.create_p_with_text(text))
end

def corner_cell
  css = format(CORNER_STYLE, ROW_HEAD_WIDTH, ROW_HEAD_WIDTH)
  cell('', css)
end

def title_cell(label, title)
  css = format(HEAD_STYLE, COL_WIDTH, COL_WIDTH)
  cell(format('%s   %s', label, title), css)
end

def column_header
  header = Dom.create_div
    .with_css(HEADER_STYLE)
    .with_child(corner_cell)
  pairs = COL_LABELS.zip(COL_TITLES)
  pairs.reduce(header) do |dom, (label, title)|
    dom.with_child(title_cell(label, title))
  end
end

def number_cell(row_idx)
  css = format(
    ROW_HEAD_STYLE,
    ROW_HEAD_WIDTH, ROW_HEAD_WIDTH, ROW_HEIGHT, ROW_HEIGHT
  )
  cell((row_idx + 1).to_s, css)
end

def data_cell(row_idx, col)
  align = col >= 3 ? 'right' : 'left'
  css = format(
    CELL_STYLE,
    COL_WIDTH, COL_WIDTH, ROW_HEIGHT, ROW_HEIGHT, align
  )
  cell(cell_text(row_idx, col), css)
end

def sheet_row(row_idx)
  band = row_idx.even? ? '#ffffff' : '#f6f8fb'
  row = Dom.create_div
    .with_css(format(ROW_STYLE, ROW_HEIGHT, band))
    .with_child(number_cell(row_idx))
  COL_LABELS.each_index.reduce(row) do |dom, col|
    dom.with_child(data_cell(row_idx, col))
  end
end

def sheet_rows(first_row, count)
  rows = first_row...(first_row + count)
  rows.reduce(Dom.create_div) do |grid, row_idx|
    grid.with_child(sheet_row(row_idx))
  end
end

def sheet_rect(top, height)
  LogicalRect.create(
    LogicalPosition.create(0.0, top),
    LogicalSize.create(SHEET_WIDTH, height)
  )
end

def render_rows(model, info)
  return VirtualViewReturn.create_default if model.nil?

  total = model.total_rows
  scroll_y = [0.0, info.scroll_offset.y].max
  first_row = [(scroll_y / ROW_HEIGHT).floor, total - 1].min
  count = [VISIBLE_ROWS, total - first_row].min
  VirtualViewReturn.with_dom(
    sheet_rows(first_row, count),
    sheet_rect(first_row * ROW_HEIGHT, count * ROW_HEIGHT),
    sheet_rect(0, total * ROW_HEIGHT)
  )
end

def layout(model, _info)
  return Dom.create_body if model.nil?

  title = cell(
    format(TITLE_TEXT, model.total_rows, COL_LABELS.length),
    TITLE_STYLE
  )

  viewport = Dom
    .create_virtual_view(model, method(:render_rows))
    .with_css(VIEWPORT_STYLE)

  status = cell(STATUS_TEXT, STATUS_STYLE)

  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(title)
    .with_child(column_header)
    .with_child(viewport)
    .with_child(status)
end

WINDOW_STATE = {
  title: 'Infinity - 1M row spreadsheet',
  size: {
    dimensions: { width: SHEET_WIDTH + 18, height: 620 },
  },
}

model = SheetState.new(TOTAL_ROWS)
data = RefAny.wrap(model)
window = WindowCreateOptions
  .create_with_layout(method(:layout))
  .with(window_state: WINDOW_STATE)
app = App.create(data, AppConfig.create)
app.run(window)
