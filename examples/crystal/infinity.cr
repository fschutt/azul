require "azul"

alias Info = Azul::CallbackInfo

TOTAL_ROWS   = 1_000_000
ROW_HEIGHT   =        22
VISIBLE_ROWS =        60
PAGE_ROWS    =        25
COL_WIDTH    =        92
HEAD_WIDTH   =        52

COL_LABELS = %w(A B C D E F G H I J K L)
COL_TITLES = %w(
  Order Product Region Qty Unit Net Tax Total Q1 Q2 Q3 Q4
)
PRODUCTS = %w(
  Widget Gasket Flange Bearing Bracket Spindle Coupler Sleeve
)
REGIONS = %w(North South East West Central)

CORNER_CSS =
  "width:#{HEAD_WIDTH}px;min-width:#{HEAD_WIDTH}px;" +
    "height:24px;line-height:24px;" +
    "border-right:1px solid #9aa2ae;background:#d3d8e0;"

TITLE_CSS =
  "width:#{COL_WIDTH}px;min-width:#{COL_WIDTH}px;" +
    "height:24px;line-height:24px;padding-left:6px;" +
    "font-size:11px;font-weight:bold;color:#33404f;" +
    "overflow:hidden;border-right:1px solid #9aa2ae;"

NUMBER_CSS =
  "width:#{HEAD_WIDTH}px;min-width:#{HEAD_WIDTH}px;" +
    "height:#{ROW_HEIGHT}px;line-height:#{ROW_HEIGHT}px;" +
    "text-align:center;font-size:11px;color:#444444;" +
    "background:#eceff4;border-right:1px solid #b6bcc6;" +
    "border-bottom:1px solid #d7dbe2;"

class Sheet
  property first_row = 0
end

def click
  Azul::EventFilter::Hover.new(Azul::HoverEventFilter::MouseUp)
end

def scroll
  Azul::EventFilter::Hover.new(Azul::HoverEventFilter::Scroll)
end

def hash2(row, col)
  mixed = row.to_u64 * 2654435761_u64 ^ col.to_u64 * 40503_u64
  h = mixed.to_u32!
  h ^= h >> 13
  h &*= 1274126177_u32
  h ^ (h >> 16)
end

def cell_text(row, col)
  h = hash2(row, col)
  case col
  when 0 then "SO-%06d" % (100_000 + row)
  when 1 then PRODUCTS[h % PRODUCTS.size]
  when 2 then REGIONS[h % REGIONS.size]
  when 3 then (h % 90 + 10).to_s
  else        "%d.%02d" % {h % 900 + 10, h % 100}
  end
end

def row_css(band)
  "display:flex;flex-direction:row;" +
    "height:#{ROW_HEIGHT}px;background:#{band};"
end

def cell_css(align)
  "width:#{COL_WIDTH}px;min-width:#{COL_WIDTH}px;" +
    "height:#{ROW_HEIGHT}px;line-height:#{ROW_HEIGHT}px;" +
    "padding-left:6px;padding-right:6px;font-size:12px;" +
    "color:#1f2933;text-align:#{align};overflow:hidden;" +
    "border-right:1px solid #d7dbe2;" +
    "border-bottom:1px solid #d7dbe2;"
end

def cell(text, css)
  Azul::Dom.div
    .with_css(css)
    .with_child(Azul::Dom.p_with_text(text))
end

def column_header
  header = Azul::Dom.div
    .with_css(
      "display:flex;flex-direction:row;background:#dfe3ea;" +
      "border-bottom:1px solid #9aa2ae;"
    )
    .with_child(cell("", CORNER_CSS))
  COL_LABELS.zip(COL_TITLES) do |label, title|
    header.add_child(cell("#{label}   #{title}", TITLE_CSS))
  end
  header
end

def sheet_rows(data)
  grid = Azul::Dom.div
  last = Math.min(data.first_row + VISIBLE_ROWS, TOTAL_ROWS)
  (data.first_row...last).each do |row|
    band = row.even? ? "#ffffff" : "#f6f8fb"
    line = Azul::Dom.div
      .with_css(row_css(band))
      .with_child(cell((row + 1).to_s, NUMBER_CSS))
    COL_LABELS.size.times do |col|
      align = col >= 3 ? "right" : "left"
      line.add_child(cell(cell_text(row, col), cell_css(align)))
    end
    grid.add_child(line)
  end
  grid
end

def scroll_by(data, rows)
  last_first = TOTAL_ROWS - VISIBLE_ROWS
  first = (data.first_row + rows).clamp(0, last_first)
  return Azul::Update::DoNothing if first == data.first_row
  data.first_row = first
  Azul::Update::RefreshDom
end

def on_scroll(data, info)
  delta = info.get_scroll_delta(
    Azul::DomId.new,
    Azul::NodeId.new(0)
  )
  return Azul::Update::DoNothing unless delta
  scroll_by(data, delta.y > 0 ? -PAGE_ROWS : PAGE_ROWS)
end

def on_page_down(data, info)
  scroll_by(data, PAGE_ROWS)
end

def on_page_up(data, info)
  scroll_by(data, -PAGE_ROWS)
end

def pager_button(text, data, callback)
  cell(
    text,
    "padding:2px 10px;margin-right:6px;" +
    "background:#ffffff;color:#33404f;" +
    "border:1px solid #b6bcc6;font-size:11px;" +
    "cursor:pointer;"
  ).with_callback(click, data, callback)
end

def layout(data, info)
  columns = COL_LABELS.size
  title = cell(
    "Sheet1  -  #{TOTAL_ROWS} rows x #{columns} columns",
    "padding:8px 12px;background:#217346;color:white;" +
    "font-size:13px;font-weight:bold;"
  )

  viewport = Azul::Dom.div
    .with_css(
      "flex-grow:1;overflow-y:auto;overflow-x:hidden;" +
      "background:#ffffff;"
    )
    .with_callback(scroll, data, ->on_scroll(Sheet, Info))
    .with_child(sheet_rows(data))

  range = "rows #{data.first_row + 1} - " +
          "#{data.first_row + VISIBLE_ROWS} of #{TOTAL_ROWS}"
  status = Azul::Dom.div
    .with_css(
      "display:flex;flex-direction:row;align-items:center;" +
      "padding:4px 12px;background:#f1f3f6;" +
      "border-top:1px solid #c9ced6;color:#55606e;" +
      "font-size:11px;"
    )
    .with_child(
      pager_button("Prev", data, ->on_page_up(Sheet, Info))
    )
    .with_child(
      pager_button("Next", data, ->on_page_down(Sheet, Info))
    )
    .with_child(Azul::Dom.p_with_text(range))

  Azul::Dom.body
    .with_css(
      "display:flex;flex-direction:column;height:100%;" +
      "margin:0;padding:0;font-family:sans-serif;" +
      "background:#ffffff;"
    )
    .with_child(title)
    .with_child(column_header)
    .with_child(viewport)
    .with_child(status)
end

window = Azul::WindowCreateOptions.new(
  ->layout(Sheet, Azul::LayoutCallbackInfo)
)
app = Azul::App.new(Sheet.new, Azul::AppConfig.new)
app.run(window)
