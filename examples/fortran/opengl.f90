module scene
  use azul, only: dom_t, layout_callback_info_t, &
    callback_info_t, callback_iface, dom_create_body, &
    dom_create_div, dom_create_p_with_text, &
    az_event_filter_hover, HoverEventFilter_MouseUp, &
    Update_DoNothing, Update_RefreshDom, AppLogLevel_Error
  implicit none

  character(len=*), parameter :: button_css = &
    'padding:6px 14px;margin-right:8px;background:#2d3f5e;' // &
    'color:white;border:1px solid #4a6a9e;font-size:12px;' // &
    'cursor:pointer;'
  character(len=*), parameter :: title_css = &
    'color:white;font-size:22px;margin-bottom:16px;'
  character(len=*), parameter :: stage_css = &
    'flex-grow:1;min-height:280px;border-radius:10px;' // &
    'background:#222222;display:flex;align-items:center;' // &
    'justify-content:center;margin-bottom:16px;'
  character(len=*), parameter :: controls_css = &
    'display:flex;flex-direction:row;align-items:center;'
  character(len=*), parameter :: status_css = &
    'color:#9fb0c4;font-size:12px;'
  character(len=*), parameter :: body_css = &
    'display:flex;flex-direction:column;height:100%;' // &
    'padding:20px;background:#16213e;font-family:sans-serif;'

  type :: gl_state_t
    real :: rotation_deg = 0.0
    real :: step_deg = 15.0
  end type gl_state_t

contains

  function whole(value) result(text)
    real, intent(in) :: value
    character(len=:), allocatable :: text
    character(len=16) :: buffer

    write (buffer, '(I0)') nint(value)
    text = trim(buffer)
  end function whole

  function button(caption, state, callback) result(node)
    character(len=*), intent(in) :: caption
    type(gl_state_t), intent(in) :: state
    procedure(callback_iface) :: callback
    type(dom_t) :: node

    node = dom_create_div()
    call node%with_css(button_css)
    call node%with_child(dom_create_p_with_text(caption))
    call node%with_callback( &
      az_event_filter_hover(HoverEventFilter_MouseUp), &
      state, callback)
  end function button

  function page(state) result(body)
    type(gl_state_t), intent(in) :: state
    type(dom_t) :: body, title, quad, stage, controls, status

    title = dom_create_div()
    call title%with_css(title_css)
    call title%with_child( &
      dom_create_p_with_text('OpenGL Integration Demo'))

    quad = dom_create_div()
    call quad%with_css( &
      'width:160px;height:160px;background:#39c0ed;' // &
      'border-radius:12px;' // &
      'box-shadow:0px 0px 24px rgba(0,0,0,0.6);' // &
      'transform:rotate(' // &
      whole(state%rotation_deg) // 'deg);')

    stage = dom_create_div()
    call stage%with_css(stage_css)
    call stage%with_child(quad)

    status = dom_create_div()
    call status%with_css(status_css)
    call status%with_child(dom_create_p_with_text( &
      whole(state%rotation_deg) // ' deg   step ' // &
      whole(state%step_deg) // ' deg'))

    controls = dom_create_div()
    call controls%with_css(controls_css)
    call controls%with_child(button('Rotate', state, on_rotate))
    call controls%with_child(button('Faster', state, on_faster))
    call controls%with_child(button('Slower', state, on_slower))
    call controls%with_child(status)

    body = dom_create_body()
    call body%with_css(body_css)
    call body%with_child(title)
    call body%with_child(stage)
    call body%with_child(controls)
  end function page

  function layout(model, info) result(body)
    class(*), intent(inout) :: model
    type(layout_callback_info_t), intent(inout) :: info
    type(dom_t) :: body

    select type (model)
    type is (gl_state_t)
      body = page(model)
    class default
      body = dom_create_body()
      call info%log(AppLogLevel_Error, &
        'layout: the model is not a gl_state_t')
    end select
  end function layout

  function on_rotate(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (gl_state_t)
      model%rotation_deg = &
        mod(model%rotation_deg + model%step_deg, 360.0)
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_rotate: the model is not a gl_state_t')
    end select
  end function on_rotate

  function on_faster(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (gl_state_t)
      model%step_deg = min(90.0, model%step_deg + 5.0)
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_faster: the model is not a gl_state_t')
    end select
  end function on_faster

  function on_slower(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update

    update = Update_DoNothing
    select type (model)
    type is (gl_state_t)
      model%step_deg = max(5.0, model%step_deg - 5.0)
      update = Update_RefreshDom
    class default
      call info%log(AppLogLevel_Error, &
        'on_slower: the model is not a gl_state_t')
    end select
  end function on_slower

end module scene

program opengl
  use azul, only: app_t, app_create, app_config_create, &
    window_create_options_create
  use scene, only: gl_state_t, layout
  implicit none

  type(app_t) :: app

  app = app_create(gl_state_t(), app_config_create())
  call app%run(window_create_options_create(layout))
end program opengl
