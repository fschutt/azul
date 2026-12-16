module showcase
  use azul, only: dom_t, button_t, check_box_t, &
    progress_bar_t, text_input_t, color_input_t, &
    number_input_t, color_u_t, ribbon_t, ribbon_tab_t, &
    ribbon_group_t, ribbon_button_t, ribbon_column_t, &
    ribbon_row_t, AzRibbonItem, layout_callback_info_t, &
    callback_info_t, check_box_state_t, c_int8_t, c_size_t, &
    dom_create_body, dom_create_div, button_create, &
    check_box_create, progress_bar_create, text_input_create, &
    color_input_create, color_u_create, number_input_create, &
    ribbon_create, ribbon_tab_create, &
    ribbon_tab_vec_from_item, ribbon_group_create, &
    ribbon_button_create, ribbon_column_create, &
    ribbon_row_create, ribbon_app_button_create, &
    az_ribbon_item_small_button, az_ribbon_item_large_button, &
    az_ribbon_item_column, az_ribbon_item_row, &
    az_ribbon_item_separator, Update_DoNothing, &
    Update_RefreshDom, UiTheme_Flat, UiTheme_Flora, &
    RibbonArrow_None, RibbonArrow_Menu, RibbonArrow_Split, &
    AppLogLevel_Error
  implicit none

  character(len=*), parameter :: spaced = 'margin-bottom:10px;'
  character(len=*), parameter :: content_css = &
    'flex-grow:1;overflow:auto;padding:20px;' // &
    'background:white;'
  character(len=*), parameter :: page_css = &
    'display:flex;flex-direction:column;height:100%;' // &
    'margin:0;padding:0;font-family:sans-serif;'

  type :: showcase_t
    integer(c_size_t) :: active_tab = 0
    real :: progress_value = 25.0
    logical :: checkbox_checked = .false.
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

  function ribbon_dom(state) result(dom)
    type(showcase_t), intent(in) :: state
    type(dom_t) :: dom
    type(ribbon_t) :: ribbon

    ribbon = ribbon_create(ribbon_tab_vec_from_item(home_tab()))
    call ribbon%with_app_button( &
      ribbon_app_button_create('FILE'))
    call ribbon%with_active_tab(state%active_tab)
    dom = ribbon%dom()
  end function ribbon_dom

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

    color = color_u_create(int(z'64', c_int8_t), &
      int(z'96', c_int8_t), int(z'C8', c_int8_t), &
      int(z'FF', c_int8_t))
    color_input = color_input_create(color)
    widget = color_input%dom()
    call add_spaced(content, widget)

    number_input = number_input_create(42.0)
    widget = number_input%dom()
    call add_spaced(content, widget)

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
  use azul, only: app_t, app_create, app_config_create, &
    window_create_options_create
  use showcase, only: showcase_t, layout
  implicit none

  type(app_t) :: app

  app = app_create(showcase_t(), app_config_create())
  call app%run(window_create_options_create(layout))
end program widgets
