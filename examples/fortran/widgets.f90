module showcase
  use azul, only: dom_t, button_t, check_box_t, &
    progress_bar_t, text_input_t, color_input_t, &
    number_input_t, color_u_t, ribbon_t, ribbon_tab_t, &
    ribbon_group_t, ribbon_button_t, ribbon_column_t, &
    ribbon_row_t, string_vec_t, ribbon_tab_vec_t, &
    list_view_t, list_view_row_t, list_view_row_vec_t, &
    tree_view_t, tree_view_node_t, &
    AzRibbonItem, AzRibbonTab, AzString, AzDom, AzDomVec, &
    AzListViewRow, layout_callback_info_t, callback_info_t, &
    check_box_state_t, list_view_state_t, c_size_t, c_loc, &
    dom_create_body, dom_create_div, &
    dom_create_span_with_text, button_create, &
    check_box_create, progress_bar_create, text_input_create, &
    color_input_create, color_u_from_str, number_input_create, &
    ribbon_create, ribbon_tab_create, list_view_create, &
    tree_view_create, tree_view_node_create, &
    ribbon_group_create, ribbon_button_create, &
    ribbon_column_create, ribbon_row_create, &
    ribbon_app_button_create, azul_string, &
    az_ribbon_tab_vec_copy_from_ptr, &
    az_string_vec_copy_from_ptr, az_dom_vec_copy_from_ptr, &
    az_list_view_row_vec_copy_from_ptr, az_option_usize_some, &
    az_option_pixel_value_no_percent_none, &
    az_string_delete, az_dom_delete, az_list_view_row_delete, &
    az_ribbon_item_small_button, az_ribbon_item_large_button, &
    az_ribbon_item_column, az_ribbon_item_row, &
    az_ribbon_item_separator, Update_DoNothing, &
    Update_RefreshDom, UiTheme_Flat, UiTheme_Flora, &
    RibbonArrow_None, RibbonArrow_Menu, RibbonArrow_Split, &
    AppLogLevel_Error
  implicit none

  integer, parameter :: file_count = 8

  character(len=*), parameter :: spaced = 'margin-bottom:10px;'
  character(len=*), parameter :: content_css = &
    'flex-grow:1;overflow:auto;padding:20px;' // &
    'background:white;'
  character(len=*), parameter :: page_css = &
    'display:flex;flex-direction:column;height:100%;' // &
    'margin:0;padding:0;font-family:sans-serif;'
  character(len=*), parameter :: browser_css = &
    'display: flex; flex-direction: row; height: 150px; ' // &
    'margin-bottom: 10px;'
  character(len=*), parameter :: tree_css = &
    'width: 200px; margin-right: 10px;'
  character(len=*), parameter :: list_css = &
    'flex-grow: 1; overflow-y: auto;'

  character(len=14), parameter :: files(3, file_count) = &
    reshape([character(len=14) :: &
      'report.pdf', '120 KB', 'PDF', &
      'photo.png', '2.4 MB', 'Image', &
      'notes.txt', '4 KB', 'Text', &
      'archive.zip', '88 MB', 'Archive', &
      'slides.key', '12 MB', 'Slides', &
      'budget.numbers', '340 KB', 'Sheet', &
      'logo.svg', '18 KB', 'Vector', &
      'readme.md', '2 KB', 'Text'], [3, file_count])
  character(len=4), parameter :: column_titles(3) = &
    [character(len=4) :: 'Name', 'Size', 'Type']
  character(len=17), parameter :: tree_labels(7) = &
    [character(len=17) :: 'Home', 'Documents', 'report.pdf', &
      'photo.png', 'notes.txt', 'Downloads', &
      'azul-0.2.0.tar.gz']

  type :: showcase_t
    integer(c_size_t) :: active_tab = 0
    real :: progress_value = 25.0
    logical :: checkbox_checked = .false.
    integer(c_size_t) :: selected_row = 0
    integer :: expanded_nodes = 3
    integer(c_size_t) :: selected_node = 2
    integer(c_size_t) :: sort_column = 0
  end type showcase_t

contains

  function ribbon_item(icon, caption, arrow, large) result(item)
    character(len=*), intent(in) :: icon, caption
    integer, intent(in) :: arrow
    logical, intent(in) :: large
    type(AzRibbonItem) :: item
    type(ribbon_button_t) :: button

    button = ribbon_button_create(icon, caption)
    call button%with_arrow(arrow)
    if (large) then
      item = az_ribbon_item_large_button(button%raw)
    else
      item = az_ribbon_item_small_button(button%raw)
    end if
  end function ribbon_item

  function small(icon, caption) result(item)
    character(len=*), intent(in) :: icon, caption
    type(AzRibbonItem) :: item

    item = ribbon_item(icon, caption, RibbonArrow_None, .false.)
  end function small

  function menu(icon, caption) result(item)
    character(len=*), intent(in) :: icon, caption
    type(AzRibbonItem) :: item

    item = ribbon_item(icon, caption, RibbonArrow_Menu, .false.)
  end function menu

  function large(icon, caption, arrow) result(item)
    character(len=*), intent(in) :: icon, caption
    integer, intent(in) :: arrow
    type(AzRibbonItem) :: item

    item = ribbon_item(icon, caption, arrow, .true.)
  end function large

  function column(items) result(item)
    type(AzRibbonItem), intent(in) :: items(:)
    type(AzRibbonItem) :: item
    type(ribbon_column_t) :: stack
    integer :: i

    stack = ribbon_column_create()
    do i = 1, size(items)
      call stack%with_item(items(i))
    end do
    item = az_ribbon_item_column(stack%raw)
  end function column

  function row(items) result(item)
    type(AzRibbonItem), intent(in) :: items(:)
    type(AzRibbonItem) :: item
    type(ribbon_row_t) :: stack
    integer :: i

    stack = ribbon_row_create()
    do i = 1, size(items)
      call stack%with_item(items(i))
    end do
    item = az_ribbon_item_row(stack%raw)
  end function row

  function clipboard_group() result(group)
    type(ribbon_group_t) :: group

    group = ribbon_group_create('Clipboard')
    call group%with_item( &
      large('content_paste', 'Paste', RibbonArrow_Split))
    call group%with_item(column([ &
      small('content_cut', 'Cut'), &
      small('content_copy', 'Copy'), &
      small('format_paint', 'Format Painter')]))
  end function clipboard_group

  function font_group() result(group)
    type(ribbon_group_t) :: group
    type(AzRibbonItem) :: top, bottom

    top = row([ &
      small('text_increase', ''), &
      small('text_decrease', ''), &
      menu('text_fields', ''), &
      small('format_clear', '')])
    bottom = row([ &
      small('format_bold', ''), &
      small('format_italic', ''), &
      small('format_underlined', ''), &
      small('strikethrough_s', ''), &
      az_ribbon_item_separator(), &
      menu('format_color_text', '')])
    group = ribbon_group_create('Font')
    call group%with_item(column([top, bottom]))
  end function font_group

  function paragraph_group() result(group)
    type(ribbon_group_t) :: group
    type(AzRibbonItem) :: top, bottom

    top = row([ &
      menu('format_list_bulleted', ''), &
      menu('format_list_numbered', ''), &
      az_ribbon_item_separator(), &
      small('format_indent_decrease', ''), &
      small('format_indent_increase', '')])
    bottom = row([ &
      small('format_align_left', ''), &
      small('format_align_center', ''), &
      small('format_align_right', ''), &
      az_ribbon_item_separator(), &
      menu('format_line_spacing', '')])
    group = ribbon_group_create('Paragraph')
    call group%with_item(column([top, bottom]))
  end function paragraph_group

  function editing_group() result(group)
    type(ribbon_group_t) :: group

    group = ribbon_group_create('Editing')
    call group%with_item(column([ &
      menu('search', 'Find'), &
      small('find_replace', 'Replace'), &
      menu('highlight_alt', 'Select')]))
  end function editing_group

  function home_tab() result(tab)
    type(ribbon_tab_t) :: tab

    tab = ribbon_tab_create('HOME')
    call tab%with_group(clipboard_group())
    call tab%with_group(font_group())
    call tab%with_group(paragraph_group())
    call tab%with_group(editing_group())
  end function home_tab

  function big(icon, caption) result(item)
    character(len=*), intent(in) :: icon, caption
    type(AzRibbonItem) :: item

    item = large(icon, caption, RibbonArrow_None)
  end function big

  function insert_tab() result(tab)
    type(ribbon_tab_t) :: tab
    type(ribbon_group_t) :: tables, illustrations

    tables = ribbon_group_create('Tables')
    call tables%with_item( &
      large('grid_on', 'Table', RibbonArrow_Menu))
    illustrations = ribbon_group_create('Illustrations')
    call illustrations%with_item(big('image', 'Pictures'))
    call illustrations%with_item(big('insert_chart', 'Chart'))
    call illustrations%with_item( &
      large('category', 'Shapes', RibbonArrow_Menu))
    tab = ribbon_tab_create('INSERT')
    call tab%with_group(tables)
    call tab%with_group(illustrations)
  end function insert_tab

  function view_tab() result(tab)
    type(ribbon_tab_t) :: tab
    type(ribbon_group_t) :: views, zoom

    views = ribbon_group_create('Views')
    call views%with_item(big('article', 'Read Mode'))
    call views%with_item(big('description', 'Print Layout'))
    call views%with_item(big('public', 'Web Layout'))
    zoom = ribbon_group_create('Zoom')
    call zoom%with_item(big('zoom_in', 'Zoom'))
    call zoom%with_item(big('fit_screen', 'One Page'))
    tab = ribbon_tab_create('VIEW')
    call tab%with_group(views)
    call tab%with_group(zoom)
  end function view_tab

  function ribbon_tabs() result(tabs)
    type(ribbon_tab_vec_t) :: tabs
    type(ribbon_tab_t) :: home, insert, view
    type(AzRibbonTab), target :: raw(3)

    home = home_tab()
    insert = insert_tab()
    view = view_tab()
    raw(1) = home%raw
    raw(2) = insert%raw
    raw(3) = view%raw
    tabs%raw = az_ribbon_tab_vec_copy_from_ptr( &
      c_loc(raw(1)), 3_c_size_t)
    tabs%owned = .true.
  end function ribbon_tabs

  function ribbon_dom(state) result(dom)
    type(showcase_t), intent(in) :: state
    type(dom_t) :: dom
    type(ribbon_t) :: ribbon

    ribbon = ribbon_create(ribbon_tabs())
    call ribbon%with_app_button( &
      ribbon_app_button_create('FILE'))
    call ribbon%with_active_tab(state%active_tab)
    call ribbon%with_on_tab_click(state, on_tab_click)
    dom = ribbon%dom()
  end function ribbon_dom

  function in_order(by, first, second) result(ordered)
    integer(c_size_t), intent(in) :: by
    integer, intent(in) :: first, second
    logical :: ordered

    ordered = lle(files(by + 1, first), files(by + 1, second))
  end function in_order

  function sorted_order(by) result(order)
    integer(c_size_t), intent(in) :: by
    integer :: order(file_count)
    integer :: i, j, key

    order = [(i, i = 1, file_count)]
    do i = 2, file_count
      key = order(i)
      j = i
      do while (j > 1)
        if (in_order(by, order(j - 1), key)) exit
        order(j) = order(j - 1)
        j = j - 1
      end do
      order(j) = key
    end do
  end function sorted_order

  function list_columns() result(names)
    type(string_vec_t) :: names
    type(AzString), target :: raw(3)
    integer :: i

    do i = 1, 3
      raw(i) = azul_string(trim(column_titles(i)))
    end do
    names%raw = az_string_vec_copy_from_ptr( &
      c_loc(raw(1)), 3_c_size_t)
    names%owned = .true.
    do i = 1, 3
      call az_string_delete(c_loc(raw(i)))
    end do
  end function list_columns

  function cells_of(file) result(cells)
    integer, intent(in) :: file
    type(AzDomVec) :: cells
    type(dom_t) :: span
    type(AzDom), target :: raw(3)
    integer :: i

    do i = 1, 3
      span = dom_create_span_with_text(trim(files(i, file)))
      raw(i) = span%raw
    end do
    cells = az_dom_vec_copy_from_ptr(c_loc(raw(1)), 3_c_size_t)
    do i = 1, 3
      call az_dom_delete(c_loc(raw(i)))
    end do
  end function cells_of

  function file_row(file) result(item)
    integer, intent(in) :: file
    type(list_view_row_t) :: item

    item%raw%cells = cells_of(file)
    item%raw%height = az_option_pixel_value_no_percent_none()
    item%owned = .true.
  end function file_row

  function file_rows(by) result(rows)
    integer(c_size_t), intent(in) :: by
    type(list_view_row_vec_t) :: rows
    type(AzListViewRow), target :: raw(file_count)
    type(list_view_row_t) :: item
    integer :: order(file_count)
    integer :: i

    order = sorted_order(by)
    do i = 1, file_count
      item = file_row(order(i))
      raw(i) = item%raw
    end do
    rows%raw = az_list_view_row_vec_copy_from_ptr( &
      c_loc(raw(1)), int(file_count, c_size_t))
    rows%owned = .true.
    do i = 1, file_count
      call az_list_view_row_delete(c_loc(raw(i)))
    end do
  end function file_rows

  function file_list(state) result(dom)
    type(showcase_t), intent(in) :: state
    type(dom_t) :: dom
    type(list_view_t) :: list

    list = list_view_create(list_columns())
    call list%with_rows(file_rows(state%sort_column))
    call list%with_sorted_by( &
      az_option_usize_some(state%sort_column))
    call list%with_on_row_click(state, on_row_click)
    call list%with_on_column_click(state, on_column_click)
    dom = list%dom()
    call dom%with_css(list_css)
  end function file_list

  function tree_node(position, state) result(node)
    integer, intent(in) :: position
    type(showcase_t), intent(in) :: state
    type(tree_view_node_t) :: node
    logical :: expanded, selected

    node = tree_view_node_create( &
      trim(tree_labels(position + 1)))
    expanded = btest(state%expanded_nodes, position)
    selected = state%selected_node == int(position, c_size_t)
    call node%with_expanded(expanded)
    call node%with_selected(selected)
  end function tree_node

  function file_tree(state) result(dom)
    type(showcase_t), intent(in) :: state
    type(dom_t) :: dom
    type(tree_view_node_t) :: nodes(0:6)
    type(tree_view_t) :: tree
    integer :: i

    do i = 0, 6
      nodes(i) = tree_node(i, state)
    end do
    do i = 2, 4
      call nodes(1)%add_child(nodes(i))
    end do
    call nodes(5)%add_child(nodes(6))
    call nodes(0)%add_child(nodes(1))
    call nodes(0)%add_child(nodes(5))
    tree = tree_view_create(nodes(0))
    call tree%with_on_node_click(state, on_node_click)
    call tree%with_on_node_toggle(state, on_node_toggle)
    dom = tree%dom()
    call dom%with_css(tree_css)
  end function file_tree

  function browser(state) result(dom)
    type(showcase_t), intent(in) :: state
    type(dom_t) :: dom

    dom = dom_create_div()
    call dom%with_css(browser_css)
    call dom%with_child(file_tree(state))
    call dom%with_child(file_list(state))
  end function browser

  subroutine add_spaced(parent, widget)
    type(dom_t), intent(inout) :: parent, widget

    call widget%with_css(spaced)
    call parent%with_child(widget)
  end subroutine add_spaced

  function page(state) result(body)
    type(showcase_t), intent(in) :: state
    type(dom_t) :: body, content, widget
    type(button_t) :: button
    type(check_box_t) :: check_box
    type(progress_bar_t) :: progress
    type(text_input_t) :: text_input
    type(color_input_t) :: color_input
    type(number_input_t) :: number_input
    type(color_u_t) :: color
    integer :: theme

    if (state%checkbox_checked) then
      theme = UiTheme_Flora
    else
      theme = UiTheme_Flat
    end if

    content = dom_create_div()
    call content%with_css(content_css)

    button = button_create('Click me!')
    call button%with_theme(theme)
    call button%with_on_click(state, on_button_click)
    widget = button%dom()
    call add_spaced(content, widget)

    check_box = check_box_create(state%checkbox_checked)
    call check_box%with_theme(theme)
    call check_box%with_on_toggle(state, on_toggle)
    widget = check_box%dom()
    call add_spaced(content, widget)

    progress = progress_bar_create(state%progress_value)
    call progress%with_theme(theme)
    widget = progress%dom()
    call add_spaced(content, widget)

    text_input = text_input_create()
    call text_input%with_placeholder('Enter text here...')
    call text_input%with_theme(theme)
    widget = text_input%dom()
    call add_spaced(content, widget)

    color = color_u_from_str('#6496c8ff')
    color_input = color_input_create(color)
    widget = color_input%dom()
    call add_spaced(content, widget)

    number_input = number_input_create(42.0)
    widget = number_input%dom()
    call add_spaced(content, widget)

    call content%with_child(browser(state))

    body = dom_create_body()
    call body%with_css(page_css)
    call body%with_child(ribbon_dom(state))
    call body%with_child(content)
  end function page

  function layout(model, info) result(body)
    class(*), intent(inout) :: model
    type(layout_callback_info_t), intent(inout) :: info
    type(dom_t) :: body

    select type (model)
    type is (showcase_t)
      body = page(model)
    class default
      body = dom_create_body()
      call info%log(AppLogLevel_Error, &
        'layout: the model is not a showcase_t')
    end select
  end function layout

  function on_tab_click(model, info, index_) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer(c_size_t), intent(in) :: index_
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (showcase_t)
      model%active_tab = index_
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_tab_click: the model is not a showcase_t')
    end select
  end function on_tab_click

  function on_row_click(model, info, state, row_index) &
      result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    type(list_view_state_t), intent(inout) :: state
    integer(c_size_t), intent(in) :: row_index
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (showcase_t)
      model%selected_row = row_index
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_row_click: the model is not a showcase_t')
    end select
  end function on_row_click

  function on_column_click(model, info, state, column_index) &
      result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    type(list_view_state_t), intent(inout) :: state
    integer(c_size_t), intent(in) :: column_index
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (showcase_t)
      model%sort_column = column_index
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_column_click: the model is not a showcase_t')
    end select
  end function on_column_click

  function on_node_click(model, info, node) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer(c_size_t), intent(in) :: node
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (showcase_t)
      model%selected_node = node
      model%expanded_nodes = &
        ieor(model%expanded_nodes, ishft(1, int(node)))
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_node_click: the model is not a showcase_t')
    end select
  end function on_node_click

  function on_node_toggle(model, info, node, expand) &
      result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer(c_size_t), intent(in) :: node
    logical, intent(in) :: expand
    integer :: update

    update = Update_DoNothing
    if (node >= 32) return
    select type (model)
    type is (showcase_t)
      if (expand) then
        model%expanded_nodes = &
          ibset(model%expanded_nodes, int(node))
      else
        model%expanded_nodes = &
          ibclr(model%expanded_nodes, int(node))
      end if
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_node_toggle: the model is not a showcase_t')
    end select
  end function on_node_toggle

  function on_button_click(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (showcase_t)
      model%progress_value = model%progress_value + 10.0
      if (model%progress_value > 100.0) then
        model%progress_value = 0.0
      end if
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_button_click: the model is not a showcase_t')
    end select
  end function on_button_click

  function on_toggle(model, info, state) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    type(check_box_state_t), intent(inout) :: state
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (showcase_t)
      model%checkbox_checked = state%get_checked()
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_toggle: the model is not a showcase_t')
    end select
  end function on_toggle

end module showcase

program widgets
  use azul, only: app_t, window_create_options_t, app_create, &
    app_config_create, window_create_options_create, azul_string
  use showcase, only: showcase_t, layout
  implicit none

  type(app_t) :: app
  type(window_create_options_t) :: window

  app = app_create(showcase_t(), app_config_create())
  window = window_create_options_create(layout)
  window%raw%window_state%title = azul_string('Azul Widgets')
  window%raw%window_state%size_%dimensions%width = 900.0
  window%raw%window_state%size_%dimensions%height = 620.0
  call app%run(window)
end program widgets
