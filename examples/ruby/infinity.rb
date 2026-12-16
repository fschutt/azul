require 'azul'
include Azul

TOTAL_ROWS = 1000000
ROW_HEIGHT = 22
VISIBLE_ROWS = 60
PAGE = 25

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
CORNER_STYLE = 'width:%dpx;min-width:%dpx;height:24px;' +
  'line-height:24px;border-right:1px solid #9aa2ae;' +
  'background:#d3d8e0;'
HEAD_STYLE = 'width:%dpx;min-width:%dpx;height:24px;' +
  'line-height:24px;padding-left:6px;font-size:11px;' +
  'font-weight:bold;color:#33404f;overflow:hidden;' +
  'border-right:1px solid #9aa2ae;'
ROW_STYLE = 'display:flex;flex-direction:row;height:%dpx;' +
  'background:%s;'
ROW_HEAD_STYLE = 'width:%dpx;min-width:%dpx;height:%dpx;' +
  'line-height:%dpx;text-align:center;font-size:11px;' +
  'color:#444444;background:#eceff4;' +
  'border-right:1px solid #b6bcc6;' +
  'border-bottom:1px solid #d7dbe2;'
CELL_STYLE = 'width:%dpx;min-width:%dpx;height:%dpx;' +
  'line-height:%dpx;padding-left:6px;padding-right:6px;' +
  'font-size:12px;color:#1f2933;text-align:%s;' +
  'overflow:hidden;border-right:1px solid #d7dbe2;' +
  'border-bottom:1px solid #d7dbe2;'
VIEWPORT_STYLE = 'flex-grow:1;overflow-y:auto;' +
  'overflow-x:hidden;background:#ffffff;'
STATUS_STYLE = 'display:flex;flex-direction:row;' +
  'align-items:center;padding:4px 12px;background:#f1f3f6;' +
  'border-top:1px solid #c9ced6;color:#55606e;' +
  'font-size:11px;'
PAGER_STYLE = 'padding:2px 10px;margin-right:6px;' +
  'background:#ffffff;color:#33404f;' +
  'border:1px solid #b6bcc6;font-size:11px;cursor:pointer;'
TITLE_TEXT = 'Sheet1  -  %d rows x %d columns'
RANGE_TEXT = 'rows %d - %d of %d'

SheetState = Struct.new(:total_rows, :first_row)

def scroll
  EventFilter.hover(HoverEventFilter::Scroll)
end

def click
  EventFilter.hover(HoverEventFilter::MouseUp)
end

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

def sheet_rows(model)
  first = model.first_row
  last = [first + VISIBLE_ROWS, model.total_rows].min
  (first...last).reduce(Dom.create_div) do |grid, row_idx|
    grid.with_child(sheet_row(row_idx))
  end
end

def scroll_by(model, rows)
  return Update::DoNothing if model.nil?

  lowest = model.total_rows - VISIBLE_ROWS
  first = [0, [lowest, model.first_row + rows].min].max
  return Update::DoNothing if first == model.first_row

  model.first_row = first
  Update::RefreshDom
end

def on_scroll(model, info)
  delta = info.get_scroll_delta(
    DomId.create_default, NodeId.create(0)
  )
  return Update::DoNothing if delta.nil?

  scroll_by(model, delta[:y].positive? ? -PAGE : PAGE)
end

def on_page_down(model, _info)
  scroll_by(model, PAGE)
end

def on_page_up(model, _info)
  scroll_by(model, -PAGE)
end

def pager_button(text, model, name)
  cell(text, PAGER_STYLE)
    .with_callback(click, model, method(name))
end

def layout(model, _info)
  return Dom.create_body if model.nil?

  title = cell(
    format(TITLE_TEXT, model.total_rows, COL_LABELS.length),
    TITLE_STYLE
  )

  viewport = Dom.create_div
    .with_css(VIEWPORT_STYLE)
    .with_callback(scroll, model, method(:on_scroll))
    .with_child(sheet_rows(model))

  first_shown = model.first_row + 1
  last_shown = model.first_row + VISIBLE_ROWS
  range = format(
    RANGE_TEXT, first_shown, last_shown, model.total_rows
  )
  status = Dom.create_div
    .with_css(STATUS_STYLE)
    .with_child(pager_button('Prev', model, :on_page_up))
    .with_child(pager_button('Next', model, :on_page_down))
    .with_child(Dom.create_p_with_text(range))

  Dom.create_body
    .with_css(BODY_STYLE)
    .with_child(title)
    .with_child(column_header)
    .with_child(viewport)
    .with_child(status)
end

model = SheetState.new(TOTAL_ROWS, 0)
data = RefAny.wrap(model)
window = WindowCreateOptions.create_with_layout(method(:layout))
app = App.create(data, AppConfig.create)
app.run(window)
