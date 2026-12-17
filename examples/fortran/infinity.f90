module sheet
  use azul, only: dom_t, layout_callback_info_t, c_int64_t, &
    virtual_view_callback_info_t, virtual_view_return_t, &
    virtual_view_return_with_dom, &
    virtual_view_return_createDefault, logical_position_t, &
    logical_rect_t, logical_rect_create, &
    logical_position_create, logical_size_create, &
    dom_create_body, dom_create_div, dom_create_p_with_text, &
    dom_create_virtual_view, AppLogLevel_Error
  implicit none

  integer, parameter :: row_count = 1000000
  integer, parameter :: row_height = 22
  integer, parameter :: visible_rows = 48
  integer, parameter :: col_width = 92
  integer, parameter :: row_head_width = 52

  character(len=1), parameter :: col_labels(12) = &
    ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L']
  character(len=7), parameter :: col_titles(12) = &
    [character(len=7) :: 'Order', 'Product', 'Region', 'Qty', &
    'Unit', 'Net', 'Tax', 'Total', 'Q1', 'Q2', 'Q3', 'Q4']
  character(len=7), parameter :: products(8) = &
    [character(len=7) :: 'Widget', 'Gasket', 'Flange', &
    'Bearing', 'Bracket', 'Spindle', 'Coupler', 'Sleeve']
  character(len=7), parameter :: regions(5) = &
    [character(len=7) :: 'North', 'South', 'East', 'West', &
    'Central']

  character(len=*), parameter :: header_css = &
    'display:flex;flex-direction:row;background:#dfe3ea;' // &
    'border-bottom:1px solid #9aa2ae;'
  character(len=*), parameter :: corner_css = &
    'border-right:1px solid #9aa2ae;background:#d3d8e0;'
  character(len=*), parameter :: head_cell_css = &
    'padding-left:6px;font-size:11px;font-weight:bold;' // &
    'color:#33404f;overflow:hidden;' // &
    'border-right:1px solid #9aa2ae;'
  character(len=*), parameter :: row_head_css = &
    'text-align:center;font-size:11px;color:#444444;' // &
    'background:#eceff4;border-right:1px solid #b6bcc6;' // &
    'border-bottom:1px solid #d7dbe2;'
  character(len=*), parameter :: title_css = &
    'padding:8px 12px;background:#217346;color:white;' // &
    'font-size:13px;font-weight:bold;'
  character(len=*), parameter :: viewport_css = &
    'display:flex;flex-grow:1;overflow-y:auto;' // &
    'overflow-x:hidden;background:#ffffff;'
  character(len=*), parameter :: status_css = &
    'padding:4px 12px;background:#f1f3f6;' // &
    'border-top:1px solid #c9ced6;color:#55606e;' // &
    'font-size:11px;'
  character(len=*), parameter :: status_text = &
    'Ready   -   only the visible band of cells ' // &
    'exists in the DOM'
  character(len=*), parameter :: body_css = &
    'display:flex;flex-direction:column;height:100%;' // &
    'margin:0;padding:0;font-family:sans-serif;' // &
    'background:#ffffff;'

  integer, parameter :: sheet_width = &
    row_head_width + size(col_labels) * col_width

  type :: sheet_t
    integer :: total_rows = row_count
  end type sheet_t

contains

  function number(value) result(text)
    integer, intent(in) :: value
    character(len=:), allocatable :: text
    character(len=16) :: buffer

    write (buffer, '(I0)') value
    text = trim(buffer)
  end function number

  function hash2(row, col) result(h)
    integer, intent(in) :: row, col
    integer(c_int64_t) :: h
    integer(c_int64_t), parameter :: mask = 4294967295_c_int64_t

    h = iand(ieor(row * 2654435761_c_int64_t, &
      col * 40503_c_int64_t), mask)
    h = ieor(h, ishft(h, -13))
    h = iand(h * 1274126177_c_int64_t, mask)
    h = ieor(h, ishft(h, -16))
  end function hash2

  function cell_text(row, col) result(text)
    integer, intent(in) :: row, col
    character(len=:), allocatable :: text
    character(len=16) :: buffer
    integer(c_int64_t) :: h

    h = hash2(row, col)
    select case (col)
    case (0)
      write (buffer, '(A,I0.6)') 'SO-', 100000 + row
    case (1)
      buffer = products(mod(h, 8_c_int64_t) + 1)
    case (2)
      buffer = regions(mod(h, 5_c_int64_t) + 1)
    case (3)
      write (buffer, '(I0)') mod(h, 90_c_int64_t) + 10
    case default
      write (buffer, '(I0,A,I2.2)') &
        mod(h, 900_c_int64_t) + 10, '.', mod(h, 100_c_int64_t)
    end select
    text = trim(buffer)
  end function cell_text

  function box_css(width, height) result(css)
    integer, intent(in) :: width, height
    character(len=:), allocatable :: css

    css = 'box-sizing:border-box;' // &
      'width:' // number(width) // 'px;min-width:' // &
      number(width) // 'px;height:' // number(height) // &
      'px;line-height:' // number(height) // 'px;'
  end function box_css

  function cell(text, css) result(node)
    character(len=*), intent(in) :: text, css
    type(dom_t) :: node

    node = dom_create_div()
    call node%with_css(css)
    call node%with_child(dom_create_p_with_text(text))
  end function cell

  function column_header() result(header)
    type(dom_t) :: header
    integer :: col

    header = dom_create_div()
    call header%with_css(header_css)
    call header%with_child(cell('', &
      box_css(row_head_width, 24) // corner_css))
    do col = 1, size(col_labels)
      call header%with_child(cell( &
        col_labels(col) // '   ' // trim(col_titles(col)), &
        box_css(col_width, 24) // head_cell_css))
    end do
  end function column_header

  function sheet_row(index) result(node)
    integer, intent(in) :: index
    type(dom_t) :: node
    character(len=:), allocatable :: band, align
    integer :: col

    if (mod(index, 2) == 0) then
      band = '#ffffff'
    else
      band = '#f6f8fb'
    end if
    node = dom_create_div()
    call node%with_css( &
      'display:flex;flex-direction:row;height:' // &
      number(row_height) // 'px;background:' // band // ';')
    call node%with_child(cell(number(index + 1), &
      box_css(row_head_width, row_height) // row_head_css))
    do col = 0, size(col_labels) - 1
      if (col >= 3) then
        align = 'right'
      else
        align = 'left'
      end if
      call node%with_child(cell(cell_text(index, col), &
        box_css(col_width, row_height) // &
        'padding-left:6px;padding-right:6px;' // &
        'font-size:12px;color:#1f2933;text-align:' // align // &
        ';overflow:hidden;border-right:1px solid #d7dbe2;' // &
        'border-bottom:1px solid #d7dbe2;'))
    end do
  end function sheet_row

  function sheet_rows(first, count) result(grid)
    integer, intent(in) :: first, count
    type(dom_t) :: grid
    integer :: index

    grid = dom_create_div()
    do index = first, first + count - 1
      call grid%with_child(sheet_row(index))
    end do
  end function sheet_rows

  function area(top, height) result(rect)
    real, intent(in) :: top, height
    type(logical_rect_t) :: rect

    rect = logical_rect_create( &
      logical_position_create(0.0, top), &
      logical_size_create(real(sheet_width), height))
  end function area

  function first_visible(offset, total) result(first)
    type(logical_position_t), intent(in) :: offset
    integer, intent(in) :: total
    integer :: first
    real :: scroll_y

    scroll_y = max(offset%get_y(), 0.0)
    first = min(int(scroll_y / row_height), total - 1)
  end function first_visible

  function render_rows(model, info) result(rows)
    class(*), intent(inout) :: model
    type(virtual_view_callback_info_t), intent(inout) :: info
    type(virtual_view_return_t) :: rows
    type(logical_position_t) :: offset
    integer :: first, count
    real :: top, height, total

    select type (model)
    type is (sheet_t)
      offset = info%get_scroll_offset()
      first = first_visible(offset, model%total_rows)
      count = min(visible_rows, model%total_rows - first)
      top = real(first * row_height)
      height = real(count * row_height)
      total = real(model%total_rows * row_height)
      rows = virtual_view_return_with_dom( &
        sheet_rows(first, count), area(top, height), &
        area(0.0, total))
    class default
      rows = virtual_view_return_createDefault()
      call info%log(AppLogLevel_Error, &
        'render_rows: the model is not a sheet_t')
    end select
  end function render_rows

  function page(state) result(body)
    type(sheet_t), intent(in) :: state
    type(dom_t) :: body, viewport

    viewport = dom_create_virtual_view(state, render_rows)
    call viewport%with_css(viewport_css)

    body = dom_create_body()
    call body%with_css(body_css)
    call body%with_child(cell( &
      'Sheet1  -  ' // number(state%total_rows) // &
      ' rows x ' // number(size(col_labels)) // ' columns', &
      title_css))
    call body%with_child(column_header())
    call body%with_child(viewport)
    call body%with_child(cell(status_text, status_css))
  end function page

  function layout(model, info) result(body)
    class(*), intent(inout) :: model
    type(layout_callback_info_t), intent(inout) :: info
    type(dom_t) :: body

    select type (model)
    type is (sheet_t)
      body = page(model)
    class default
      body = dom_create_body()
      call info%log(AppLogLevel_Error, &
        'layout: the model is not a sheet_t')
    end select
  end function layout

end module sheet

program infinity
  use azul, only: app_t, window_create_options_t, app_create, &
    app_config_create, window_create_options_create, azul_string
  use sheet, only: sheet_t, sheet_width, layout
  implicit none

  type(app_t) :: app
  type(window_create_options_t) :: window

  app = app_create(sheet_t(), app_config_create())
  window = window_create_options_create(layout)
  window%raw%window_state%title = &
    azul_string('Infinity - 1M row spreadsheet')
  window%raw%window_state%size_%dimensions%width = &
    real(sheet_width + 18)
  window%raw%window_state%size_%dimensions%height = 620.0
  call app%run(window)
end program infinity
