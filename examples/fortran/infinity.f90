module sheet
  use azul, only: dom_t, layout_callback_info_t, &
    callback_info_t, callback_iface, c_int64_t, c_size_t, &
    dom_id_t, node_id_t, dom_id_createDefault, node_id_create, &
    AzLogicalPosition, azul_try_get_some, &
    dom_create_body, dom_create_div, dom_create_p_with_text, &
    az_event_filter_hover, HoverEventFilter_MouseUp, &
    HoverEventFilter_Scroll, Update_DoNothing, &
    Update_RefreshDom, AppLogLevel_Error
  implicit none

  integer, parameter :: row_count = 1000000
  integer, parameter :: row_height = 22
  integer, parameter :: visible_rows = 60
  integer, parameter :: col_width = 92
  integer, parameter :: row_head_width = 52
  integer, parameter :: page_size = 25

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
  character(len=*), parameter :: pager_css = &
    'padding:2px 10px;margin-right:6px;background:#ffffff;' // &
    'color:#33404f;border:1px solid #b6bcc6;' // &
    'font-size:11px;cursor:pointer;'
  character(len=*), parameter :: title_css = &
    'padding:8px 12px;background:#217346;color:white;' // &
    'font-size:13px;font-weight:bold;'
  character(len=*), parameter :: viewport_css = &
    'flex-grow:1;overflow-y:auto;overflow-x:hidden;' // &
    'background:#ffffff;'
  character(len=*), parameter :: status_css = &
    'display:flex;flex-direction:row;align-items:center;' // &
    'padding:4px 12px;background:#f1f3f6;' // &
    'border-top:1px solid #c9ced6;color:#55606e;' // &
    'font-size:11px;'
  character(len=*), parameter :: body_css = &
    'display:flex;flex-direction:column;height:100%;' // &
    'margin:0;padding:0;font-family:sans-serif;' // &
    'background:#ffffff;'

  type :: sheet_t
    integer :: total_rows = row_count
    integer :: first_row = 0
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

    css = 'width:' // number(width) // 'px;min-width:' // &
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

  function sheet_rows(state) result(grid)
    type(sheet_t), intent(in) :: state
    type(dom_t) :: grid
    integer :: index, last

    grid = dom_create_div()
    last = min(state%first_row + visible_rows, state%total_rows)
    do index = state%first_row, last - 1
      call grid%with_child(sheet_row(index))
    end do
  end function sheet_rows

  function pager_button(caption, state, callback) result(node)
    character(len=*), intent(in) :: caption
    type(sheet_t), intent(in) :: state
    procedure(callback_iface) :: callback
    type(dom_t) :: node

    node = dom_create_div()
    call node%with_css(pager_css)
    call node%with_child(dom_create_p_with_text(caption))
    call node%with_callback( &
      az_event_filter_hover(HoverEventFilter_MouseUp), &
      state, callback)
  end function pager_button

  function page(state) result(body)
    type(sheet_t), intent(in) :: state
    type(dom_t) :: body, title, viewport, status

    title = dom_create_div()
    call title%with_css(title_css)
    call title%with_child(dom_create_p_with_text( &
      'Sheet1  -  ' // number(state%total_rows) // &
      ' rows x ' // number(size(col_labels)) // ' columns'))

    viewport = dom_create_div()
    call viewport%with_css(viewport_css)
    call viewport%with_callback( &
      az_event_filter_hover(HoverEventFilter_Scroll), &
      state, on_scroll)
    call viewport%with_child(sheet_rows(state))

    status = dom_create_div()
    call status%with_css(status_css)
    call status%with_child( &
      pager_button('Prev', state, on_page_up))
    call status%with_child( &
      pager_button('Next', state, on_page_down))
    call status%with_child(dom_create_p_with_text('rows ' // &
      number(state%first_row + 1) // ' - ' // &
      number(state%first_row + visible_rows) // ' of ' // &
      number(state%total_rows)))

    body = dom_create_body()
    call body%with_css(body_css)
    call body%with_child(title)
    call body%with_child(column_header())
    call body%with_child(viewport)
    call body%with_child(status)
  end function page

  function scroll_by(state, rows) result(update)
    type(sheet_t), intent(inout) :: state
    integer, intent(in) :: rows
    integer :: update
    integer :: new_first

    new_first = max(0, min(state%total_rows - visible_rows, &
      state%first_row + rows))
    if (new_first == state%first_row) then
      update = Update_DoNothing
    else
      state%first_row = new_first
      update = Update_RefreshDom
    end if
  end function scroll_by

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

  function on_scroll(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update
    type(dom_id_t) :: root
    type(node_id_t) :: first
    type(AzLogicalPosition) :: delta

    update = Update_DoNothing
    select type (model)
    type is (sheet_t)
      root = dom_id_createDefault()
      first = node_id_create(0_c_size_t)
      if (azul_try_get_some( &
          info%get_scroll_delta(root, first), delta)) then
        if (delta%y > 0.0) then
          update = scroll_by(model, -page_size)
        else
          update = scroll_by(model, page_size)
        end if
      end if
    class default
      call info%log(AppLogLevel_Error, &
        'on_scroll: the model is not a sheet_t')
    end select
  end function on_scroll

  function on_page_down(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (sheet_t)
      update = scroll_by(model, page_size)
    class default
      call info%log(AppLogLevel_Error, &
        'on_page_down: the model is not a sheet_t')
    end select
  end function on_page_down

  function on_page_up(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (sheet_t)
      update = scroll_by(model, -page_size)
    class default
      call info%log(AppLogLevel_Error, &
        'on_page_up: the model is not a sheet_t')
    end select
  end function on_page_up

end module sheet

program infinity
  use azul, only: app_t, app_create, app_config_create, &
    window_create_options_create
  use sheet, only: sheet_t, layout
  implicit none

  type(app_t) :: app

  app = app_create(sheet_t(), app_config_create())
  call app%run(window_create_options_create(layout))
end program infinity
