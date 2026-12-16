local azul = require('azul')
local bit = require('bit')

local hover = azul.HoverEventFilter

local TOTAL_ROWS = 1000000
local ROW_HEIGHT = 22
local VISIBLE_ROWS = 60
local PAGE = 25

local COL_LABELS = {
  'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L',
}
local COL_TITLES = {
  'Order', 'Product', 'Region', 'Qty', 'Unit', 'Net',
  'Tax', 'Total', 'Q1', 'Q2', 'Q3', 'Q4',
}
local PRODUCTS = {
  'Widget', 'Gasket', 'Flange', 'Bearing',
  'Bracket', 'Spindle', 'Coupler', 'Sleeve',
}
local REGIONS = { 'North', 'South', 'East', 'West', 'Central' }

local COL_WIDTH = 92
local ROW_HEAD_WIDTH = 52

local SCROLL = azul.EventFilter.hover(hover.Scroll)
local CLICK = azul.EventFilter.hover(hover.MouseUp)

local BODY_STYLE = 'display:flex;flex-direction:column;'
  .. 'height:100%;margin:0;padding:0;font-family:sans-serif;'
  .. 'background:#ffffff;'
local TITLE_STYLE = 'padding:8px 12px;background:#217346;'
  .. 'color:white;font-size:13px;font-weight:bold;'
local HEADER_STYLE = 'display:flex;flex-direction:row;'
  .. 'background:#dfe3ea;border-bottom:1px solid #9aa2ae;'
local CORNER_STYLE = 'width:%dpx;min-width:%dpx;height:24px;'
  .. 'line-height:24px;border-right:1px solid #9aa2ae;'
  .. 'background:#d3d8e0;'
local HEAD_STYLE = 'width:%dpx;min-width:%dpx;height:24px;'
  .. 'line-height:24px;padding-left:6px;font-size:11px;'
  .. 'font-weight:bold;color:#33404f;overflow:hidden;'
  .. 'border-right:1px solid #9aa2ae;'
local ROW_STYLE = 'display:flex;flex-direction:row;height:%dpx;'
  .. 'background:%s;'
local ROW_HEAD_STYLE = 'width:%dpx;min-width:%dpx;height:%dpx;'
  .. 'line-height:%dpx;text-align:center;font-size:11px;'
  .. 'color:#444444;background:#eceff4;'
  .. 'border-right:1px solid #b6bcc6;'
  .. 'border-bottom:1px solid #d7dbe2;'
local CELL_STYLE = 'width:%dpx;min-width:%dpx;height:%dpx;'
  .. 'line-height:%dpx;padding-left:6px;padding-right:6px;'
  .. 'font-size:12px;color:#1f2933;text-align:%s;'
  .. 'overflow:hidden;border-right:1px solid #d7dbe2;'
  .. 'border-bottom:1px solid #d7dbe2;'
local VIEWPORT_STYLE = 'flex-grow:1;overflow-y:auto;'
  .. 'overflow-x:hidden;background:#ffffff;'
local STATUS_STYLE = 'display:flex;flex-direction:row;'
  .. 'align-items:center;padding:4px 12px;background:#f1f3f6;'
  .. 'border-top:1px solid #c9ced6;color:#55606e;'
  .. 'font-size:11px;'
local TITLE_TEXT = 'Sheet1  -  %d rows x %d columns'
local RANGE_TEXT = 'rows %d - %d of %d'
local PAGER_STYLE = 'padding:2px 10px;margin-right:6px;'
  .. 'background:#ffffff;color:#33404f;'
  .. 'border:1px solid #b6bcc6;font-size:11px;cursor:pointer;'

local state = { total_rows = TOTAL_ROWS, first_row = 0 }

local function mul32(a, b)
  local high = (math.floor(a / 65536) * b) % 65536
  return (high * 65536 + (a % 65536) * b) % 4294967296
end

local function xor32(a, b)
  return bit.bxor(a, b) % 4294967296
end

local function hash2(row, col)
  local h = xor32(mul32(row, 2654435761), col * 40503)
  h = xor32(h, bit.rshift(h, 13))
  h = mul32(h, 1274126177)
  return xor32(h, bit.rshift(h, 16))
end

local function cell_text(row, col)
  local h = hash2(row, col)
  if col == 0 then
    return ('SO-%06d'):format(100000 + row)
  elseif col == 1 then
    return PRODUCTS[h % #PRODUCTS + 1]
  elseif col == 2 then
    return REGIONS[h % #REGIONS + 1]
  elseif col == 3 then
    return tostring(h % 90 + 10)
  end
  return ('%d.%02d'):format(h % 900 + 10, h % 100)
end

local function cell(text, css)
  return azul.Dom.create_div()
    :with_css(css)
    :add_child(azul.Dom.create_p_with_text(text))
end

local function corner_cell()
  local css = CORNER_STYLE:format(
    ROW_HEAD_WIDTH, ROW_HEAD_WIDTH
  )
  return cell('', css)
end

local function title_cell(label, title)
  local css = HEAD_STYLE:format(COL_WIDTH, COL_WIDTH)
  return cell(('%s   %s'):format(label, title), css)
end

local function column_header()
  local header = azul.Dom.create_div()
    :with_css(HEADER_STYLE)
    :add_child(corner_cell())
  for i, label in ipairs(COL_LABELS) do
    header:add_child(title_cell(label, COL_TITLES[i]))
  end
  return header
end

local function number_cell(row_idx)
  local css = ROW_HEAD_STYLE:format(
    ROW_HEAD_WIDTH, ROW_HEAD_WIDTH, ROW_HEIGHT, ROW_HEIGHT
  )
  return cell(tostring(row_idx + 1), css)
end

local function data_cell(row_idx, col)
  local align = col >= 3 and 'right' or 'left'
  local css = CELL_STYLE:format(
    COL_WIDTH, COL_WIDTH, ROW_HEIGHT, ROW_HEIGHT, align
  )
  return cell(cell_text(row_idx, col), css)
end

local function sheet_row(row_idx)
  local band = row_idx % 2 == 0 and '#ffffff' or '#f6f8fb'
  local row = azul.Dom.create_div()
    :with_css(ROW_STYLE:format(ROW_HEIGHT, band))
    :add_child(number_cell(row_idx))
  for col = 0, #COL_LABELS - 1 do
    row:add_child(data_cell(row_idx, col))
  end
  return row
end

local function sheet_rows(data)
  local grid = azul.Dom.create_div()
  local first = data.first_row
  local last = math.min(first + VISIBLE_ROWS, data.total_rows)
  for row_idx = first, last - 1 do
    grid:add_child(sheet_row(row_idx))
  end
  return grid
end

local function scroll_by(data, rows)
  local lowest = data.total_rows - VISIBLE_ROWS
  local target = math.min(lowest, data.first_row + rows)
  local first = math.max(0, target)
  if first == data.first_row then
    return azul.Update.DoNothing
  end
  data.first_row = first
  return azul.Update.RefreshDom
end

local function on_scroll(data, info)
  local delta = info:get_scroll_delta(
    azul.DomId.createDefault(), azul.NodeId.create(0)
  )
  if delta == nil then
    return azul.Update.DoNothing
  end
  return scroll_by(data, delta.y > 0 and -PAGE or PAGE)
end

local function on_page_down(data, _info)
  return scroll_by(data, PAGE)
end

local function on_page_up(data, _info)
  return scroll_by(data, -PAGE)
end

local function pager_button(text, data, callback)
  return cell(text, PAGER_STYLE)
    :with_callback(CLICK, data, callback)
end

local function layout(data, _info)
  local title = cell(
    TITLE_TEXT:format(data.total_rows, #COL_LABELS),
    TITLE_STYLE
  )

  local viewport = azul.Dom.create_div()
    :with_css(VIEWPORT_STYLE)
    :with_callback(SCROLL, data, on_scroll)
    :add_child(sheet_rows(data))

  local first_shown = data.first_row + 1
  local last_shown = data.first_row + VISIBLE_ROWS
  local range = RANGE_TEXT:format(
    first_shown, last_shown, data.total_rows
  )
  local status = azul.Dom.create_div()
    :with_css(STATUS_STYLE)
    :add_child(pager_button('Prev', data, on_page_up))
    :add_child(pager_button('Next', data, on_page_down))
    :add_child(azul.Dom.create_p_with_text(range))

  return azul.Dom.create_body()
    :with_css(BODY_STYLE)
    :add_child(title)
    :add_child(column_header())
    :add_child(viewport)
    :add_child(status)
end

local window = azul.WindowCreateOptions.create(layout)
local app = azul.App.create(state, azul.AppConfig.create())
app:run(window)
