module tiles
  use azul, only: dom_t, layout_callback_info_t, &
    callback_info_t, callback_iface, map_viewport_t, &
    http_client_t, thread_pool_t, map_setup_t, &
    map_tile_layer_t, map_widget_t, c_int32_t, c_size_t, &
    dom_create_body, dom_create_div, &
    dom_create_span_with_text, az_event_filter_hover, &
    accessibility_info_named, map_viewport_createDefault, &
    map_tile_layer_createDefault, map_widget_create, &
    http_client_create, http_client_config_create, &
    thread_pool_create, HoverEventFilter_MouseUp, &
    AccessibilityRole_PushButton, MapTheme_System, &
    Update_DoNothing, Update_RefreshDom, AppLogLevel_Error
  implicit none

  character(len=*), parameter :: zoom_button_css = &
    'width: 30px; height: 30px; line-height: 30px; ' // &
    'text-align: center; background: white; ' // &
    'color: #333333; border: 1px solid #b0b0b0; ' // &
    'border-radius: 6px; margin-right: 6px; ' // &
    'font-size: 18px; cursor: pointer;'
  character(len=*), parameter :: map_css = &
    'width: 100%; height: 100%;'
  character(len=*), parameter :: header_css = &
    'display: flex; flex-direction: row; ' // &
    'align-items: center; padding: 10px 14px; ' // &
    'background: #2f3b4f; color: white;'
  character(len=*), parameter :: title_css = &
    'font-size: 17px; font-weight: bold; margin-right: 14px;'
  character(len=*), parameter :: subtitle_css = &
    'font-size: 12px; color: #c7d0dc;'
  character(len=*), parameter :: controls_css = &
    'position: absolute; left: 12px; top: 12px; ' // &
    'display: flex; flex-direction: row;'
  character(len=*), parameter :: frame_css = &
    'flex-grow: 1; margin: 12px; border-radius: 14px; ' // &
    'overflow: hidden; border: 1px solid #c3cad4; ' // &
    'background: #dfe5ec; position: relative;'
  character(len=*), parameter :: footer_css = &
    'padding: 6px 14px; background: #f7f9fb; ' // &
    'border-top: 1px solid #d3d9e2; color: #55606e; ' // &
    'font-size: 11px;'
  character(len=*), parameter :: body_css = &
    'display: flex; flex-direction: column; height: 100%; ' // &
    'margin: 0; padding: 0; background: #eef1f5; ' // &
    'font-family: sans-serif;'

  type :: map_state_t
    type(map_viewport_t) :: viewport
    type(http_client_t) :: tiles
    type(thread_pool_t) :: workers
  end type map_state_t

contains

  function new_map_state() result(state)
    type(map_state_t) :: state

    state%viewport = map_viewport_createDefault()
    call state%viewport%set_centre_lat_deg(48.2082d0)
    call state%viewport%set_centre_lon_deg(16.3738d0)
    call state%viewport%set_zoom(6.0)
    call state%viewport%set_bearing_deg(0.0)
    call state%viewport%set_pitch_deg(0.0)
    state%tiles = http_client_create( &
      http_client_config_create())
    state%workers = thread_pool_create(4_c_size_t)
  end function new_map_state

  function caption(text, css) result(node)
    character(len=*), intent(in) :: text, css
    type(dom_t) :: node

    node = dom_create_span_with_text(text)
    call node%with_css(css)
  end function caption

  function zoom_button(glyph, name, state, callback) &
      result(node)
    character(len=*), intent(in) :: glyph, name
    type(map_state_t), intent(in), target :: state
    procedure(callback_iface) :: callback
    type(dom_t) :: node

    node = caption(glyph, zoom_button_css)
    call node%with_callback( &
      az_event_filter_hover(HoverEventFilter_MouseUp), &
      state, callback)
    call node%with_accessibility_info( &
      accessibility_info_named(name, &
        AccessibilityRole_PushButton))
  end function zoom_button

  function page(state) result(body)
    type(map_state_t), intent(inout), target :: state
    type(dom_t) :: body, map_dom, header, controls
    type(dom_t) :: frame, footer
    type(map_tile_layer_t) :: layer
    type(map_widget_t) :: widget
    character(len=:), allocatable :: credit
    character(len=16) :: zoom

    layer = map_tile_layer_createDefault()
    credit = layer%get_attribution()

    widget = map_widget_create(layer)
    call widget%with_theme(MapTheme_System)
    call widget%with_viewport(state%viewport)
    call widget%with_on_mount(state, on_map_mount)
    map_dom = widget%dom()
    call map_dom%with_css(map_css)

    write (zoom, '(I0)') nint(state%viewport%get_zoom())
    header = dom_create_div()
    call header%with_css(header_css)
    call header%with_child(caption('Azul Maps', title_css))
    call header%with_child(caption( &
      'vector tiles over HTTPS   -   zoom ' // trim(zoom), &
      subtitle_css))

    controls = dom_create_div()
    call controls%with_css(controls_css)
    call controls%with_child( &
      zoom_button('+', 'Zoom in', state, on_zoom_in))
    call controls%with_child( &
      zoom_button('-', 'Zoom out', state, on_zoom_out))

    frame = dom_create_div()
    call frame%with_css(frame_css)
    call frame%with_child(map_dom)
    call frame%with_child(controls)

    footer = caption(credit, footer_css)

    body = dom_create_body()
    call body%with_css(body_css)
    call body%with_child(header)
    call body%with_child(frame)
    call body%with_child(footer)
  end function page

  function layout(model, info) result(body)
    class(*), intent(inout) :: model
    type(layout_callback_info_t), intent(inout) :: info
    type(dom_t) :: body

    select type (model)
    type is (map_state_t)
      body = page(model)
    class default
      body = dom_create_body()
      call info%log(AppLogLevel_Error, &
        'layout: the model is not a map_state_t')
    end select
  end function layout

  function change_zoom(state, delta) result(update)
    type(map_state_t), intent(inout) :: state
    real, intent(in) :: delta
    integer :: update

    call state%viewport%set_zoom( &
      max(1.0, min(14.0, state%viewport%get_zoom() + delta)))
    update = Update_RefreshDom
  end function change_zoom

  function on_zoom_in(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (map_state_t)
      update = change_zoom(model, 1.0)
    class default
      call info%log(AppLogLevel_Error, &
        'on_zoom_in: the model is not a map_state_t')
    end select
  end function on_zoom_in

  function on_zoom_out(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (map_state_t)
      update = change_zoom(model, -1.0)
    class default
      call info%log(AppLogLevel_Error, &
        'on_zoom_out: the model is not a map_state_t')
    end select
  end function on_zoom_out

  function on_map_mount(model, info, map_setup) result(setup)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    type(map_setup_t), intent(inout) :: map_setup
    type(map_setup_t) :: setup

    setup = map_setup
    select type (model)
    type is (map_state_t)
      call setup%with_http_client(model%tiles%clone())
      call setup%with_thread_pool(model%workers%clone())
      call setup%with_max_in_flight(8_c_int32_t)
    class default
      call info%log(AppLogLevel_Error, &
        'on_map_mount: the model is not a map_state_t')
    end select
  end function on_map_mount

end module tiles

program async
  use azul, only: app_t, window_create_options_t, app_create, &
    app_config_create, window_create_options_create, azul_string
  use tiles, only: new_map_state, layout
  implicit none

  type(app_t) :: app
  type(window_create_options_t) :: window

  app = app_create(new_map_state(), app_config_create())
  window = window_create_options_create(layout)
  window%raw%window_state%title = azul_string('Azul Maps')
  window%raw%window_state%size_%dimensions%width = 900.0
  window%raw%window_state%size_%dimensions%height = 620.0
  call app%run(window)
end program async
