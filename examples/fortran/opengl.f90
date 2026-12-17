module scene
  use azul, only: dom_t, button_t, json_t, svg_path_t, &
    svg_path_vec_t, svg_path_element_vec_t, &
    svg_multi_polygon_t, svg_fill_style_t, svg_stroke_style_t, &
    tessellated_svg_node_t, tessellated_g_p_u_svg_node_t, &
    image_ref_t, core_render_image_callback_t, texture_t, &
    gl_context_ptr_t, hidpi_adjusted_bounds_t, &
    style_transform_vec_t, pixel_value_t, angle_value_t, &
    timer_t, timer_callback_return_t, layout_callback_info_t, &
    callback_info_t, render_image_callback_info_t, &
    timer_callback_info_t, AzSvgPoint, AzSvgLine, &
    AzSvgPathElement, AzSvgPath, AzTessellatedSvgNode, &
    AzTessellatedSvgNodeVecRef, AzU8VecRef, &
    AzPhysicalSizeU32, AzStyleTransform, &
    AzStyleTransformTranslate2D, AzResultJsonJsonParseError, &
    c_loc, c_size_t, c_int8_t, c_int64_t, c_double, &
    dom_create_body, dom_create_image, button_create, &
    image_ref_callback, image_ref_gl_texture, &
    image_ref_null_image, texture_allocate_rgba8, &
    color_u_from_str, tessellated_g_p_u_svg_node_create, &
    tessellated_svg_node_from_nodes, svg_path_create, &
    svg_path_element_vec_copy_from_ptr, &
    style_transform_vec_copy_from_ptr, &
    svg_multi_polygon_create, svg_fill_style_createDefault, &
    svg_stroke_style_createDefault, json_parse, timer_create, &
    timer_id_unique, pixel_value_percent, angle_value_deg, &
    timer_callback_return_continue_and_refresh_dom, &
    timer_callback_return_continue_unchanged, &
    azul_try_get_some, azul_try_get_ok, &
    azul_register_render_image_callback, &
    az_render_image_callback_to_core, &
    az_svg_path_element_line, az_svg_path_vec_copy_from_ptr, &
    az_style_transform_translate, az_style_transform_rotate, &
    Update_DoNothing, AppLogLevel_Error, RawImageFormat_R8
  implicit none

  character(len=*), parameter :: body_css = &
    'background: linear-gradient(blue, black); ' // &
    'padding: 10px;'
  character(len=*), parameter :: image_css = &
    'flex-grow: 1; border-radius: 50px; ' // &
    'box-sizing: border-box; ' // &
    'box-shadow: 0px 0px 10px black;'
  character(len=*), parameter :: button_css = &
    'margin-top: 50px; margin-left: 50px;'

  type :: gl_state_t
    real :: rotation_deg = 0.0
    logical :: ready = .false.
    type(tessellated_svg_node_t) :: fill_pending
    type(tessellated_svg_node_t) :: stroke_pending
    type(tessellated_g_p_u_svg_node_t) :: fill_buffer
    type(tessellated_g_p_u_svg_node_t) :: stroke_buffer
  end type gl_state_t

contains

  function null_image(extent) result(image)
    type(AzPhysicalSizeU32), intent(in) :: extent
    type(image_ref_t) :: image
    integer(c_int8_t), target :: spare
    type(AzU8VecRef) :: empty

    spare = 0
    empty%opaque_(1) = transfer(c_loc(spare), 0_c_int64_t)
    empty%opaque_(2) = 0_c_int64_t
    image = image_ref_null_image(int(extent%width, c_size_t), &
      int(extent%height, c_size_t), RawImageFormat_R8, empty)
  end function null_image

  function centered() result(transform)
    type(AzStyleTransform) :: transform
    type(AzStyleTransformTranslate2D) :: shift
    type(pixel_value_t) :: half

    half = pixel_value_percent(50.0)
    shift%x = half%raw
    shift%y = half%raw
    transform = az_style_transform_translate(shift)
  end function centered

  function rotation(degrees) result(transform)
    real, intent(in) :: degrees
    type(AzStyleTransform) :: transform
    type(angle_value_t) :: angle

    angle = angle_value_deg(degrees)
    transform = az_style_transform_rotate(angle%raw)
  end function rotation

  function fill_transforms(degrees) result(transforms)
    real, intent(in) :: degrees
    type(style_transform_vec_t) :: transforms
    type(AzStyleTransform), target :: items(2)

    items(1) = centered()
    items(2) = rotation(degrees)
    transforms = style_transform_vec_copy_from_ptr( &
      c_loc(items(1)), 2_c_size_t)
  end function fill_transforms

  function stroke_transforms(degrees) result(transforms)
    real, intent(in) :: degrees
    type(style_transform_vec_t) :: transforms
    type(AzStyleTransform), target :: items(1)

    items(1) = rotation(degrees)
    transforms = style_transform_vec_copy_from_ptr( &
      c_loc(items(1)), 1_c_size_t)
  end function stroke_transforms

  function draw_scene(state, gl, extent) result(image)
    type(gl_state_t), intent(inout) :: state
    type(gl_context_ptr_t), intent(inout) :: gl
    type(AzPhysicalSizeU32), intent(in) :: extent
    type(image_ref_t) :: image
    type(texture_t) :: texture
    logical :: drawn(3)

    texture = texture_allocate_rgba8(gl, extent, &
      color_u_from_str('#ffffffef'))
    call texture%clear()
    drawn(1) = state%fill_buffer%draw(texture, extent, &
      color_u_from_str('#cc00cc'), &
      fill_transforms(state%rotation_deg))
    drawn(2) = state%stroke_buffer%draw(texture, extent, &
      color_u_from_str('#158DE3'), &
      stroke_transforms(state%rotation_deg))
    drawn(3) = texture%apply_fxaa()
    if (all(drawn)) then
      image = image_ref_gl_texture(texture)
    else
      image = null_image(extent)
    end if
  end function draw_scene

  function render_texture(model, info) result(image)
    class(*), intent(inout) :: model
    type(render_image_callback_info_t), intent(inout) :: info
    type(image_ref_t) :: image
    type(hidpi_adjusted_bounds_t) :: bounds
    type(AzPhysicalSizeU32) :: extent
    type(gl_context_ptr_t) :: gl

    bounds = info%get_bounds()
    extent = bounds%get_physical_size()
    image = null_image(extent)
    select type (model)
    type is (gl_state_t)
      if (.not. model%ready) return
      if (.not. azul_try_get_some( &
          info%get_gl_context(), gl%raw)) return
      gl%owned = .true.
      image = draw_scene(model, gl, extent)
    class default
      call info%log(AppLogLevel_Error, &
        'render_texture: the model is not a gl_state_t')
    end select
  end function render_texture

  function animate(model, info) result(update)
    class(*), intent(inout) :: model
    type(timer_callback_info_t), intent(inout) :: info
    type(timer_callback_return_t) :: update

    select type (model)
    type is (gl_state_t)
      model%rotation_deg = model%rotation_deg + 1.0
      update = timer_callback_return_continue_and_refresh_dom()
    class default
      update = timer_callback_return_continue_unchanged()
      call info%log(AppLogLevel_Error, &
        'animate: the model is not a gl_state_t')
    end select
  end function animate

  function upload(info, pending, buffer) result(done)
    type(callback_info_t), intent(inout) :: info
    type(tessellated_svg_node_t), intent(inout) :: pending
    type(tessellated_g_p_u_svg_node_t), intent(out) :: buffer
    logical :: done
    type(gl_context_ptr_t) :: gl

    done = azul_try_get_some(info%get_gl_context(), gl%raw)
    if (.not. done) return
    gl%owned = .true.
    buffer = tessellated_g_p_u_svg_node_create(pending, gl)
  end function upload

  function startup_window(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update
    type(timer_t) :: timer

    update = Update_DoNothing
    select type (model)
    type is (gl_state_t)
      if (.not. upload(info, model%fill_pending, &
          model%fill_buffer)) return
      if (.not. upload(info, model%stroke_pending, &
          model%stroke_buffer)) return
      model%ready = .true.
      timer = timer_create(model, animate, &
        info%get_system_time_fn())
      call info%add_timer(timer_id_unique(), timer)
    class default
      call info%log(AppLogLevel_Error, &
        'startup_window: the model is not a gl_state_t')
    end select
  end function startup_window

  function page(state) result(body)
    type(gl_state_t), intent(in) :: state
    type(dom_t) :: body, image, button
    type(button_t) :: widget
    type(core_render_image_callback_t) :: core

    widget = button_create('Button drawn on top of OpenGL!')
    button = widget%dom()
    call button%with_css(button_css)

    core%raw = az_render_image_callback_to_core( &
      azul_register_render_image_callback(render_texture))
    core%owned = .true.
    image = dom_create_image(image_ref_callback(core, state))
    call image%with_css(image_css)
    call image%with_child(button)

    body = dom_create_body()
    call body%with_css(body_css)
    call body%with_child(image)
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

  function document_path() result(path)
    character(len=:), allocatable :: path
    character(len=4096) :: program_path
    integer :: length

    call get_command_argument(0, program_path, length)
    path = program_path(1:scan(program_path(1:length), '/\', &
      back=.true.)) // '../assets/testdata.json'
  end function document_path

  function read_document() result(text)
    character(len=:), allocatable :: text
    character(len=:), allocatable :: path
    integer :: unit, status, length

    path = document_path()
    open (newunit=unit, file=path, access='stream', &
      form='unformatted', status='old', action='read', &
      iostat=status)
    if (status /= 0) error stop 'testdata.json cannot be opened'

    inquire (unit=unit, size=length)
    allocate (character(len=length) :: text)
    read (unit, iostat=status) text
    close (unit)
    if (status /= 0) error stop 'testdata.json cannot be read'
  end function read_document

  function dataset() result(doc)
    type(json_t) :: doc
    type(AzResultJsonJsonParseError), target :: parsed

    parsed = json_parse(read_document())
    if (.not. azul_try_get_ok(parsed, doc%raw)) then
      error stop 'testdata.json is not valid JSON'
    end if
    doc%owned = .true.
  end function dataset

  function child(parent, index) result(item)
    type(json_t), intent(in) :: parent
    integer, intent(in) :: index
    type(json_t) :: item

    if (.not. azul_try_get_some( &
        parent%get_index(int(index, c_size_t)), item%raw)) then
      error stop 'testdata.json: a list is too short'
    end if
    item%owned = .true.
  end function child

  function member(parent, key) result(item)
    type(json_t), intent(in) :: parent
    character(len=*), intent(in) :: key
    type(json_t) :: item

    if (.not. azul_try_get_some( &
        parent%get_key(key), item%raw)) then
      error stop 'testdata.json: a key is missing'
    end if
    item%owned = .true.
  end function member

  function coordinate(pair, index) result(value)
    type(json_t), intent(in) :: pair
    integer, intent(in) :: index
    real :: value
    type(json_t) :: item
    real(c_double) :: number

    item = child(pair, index)
    if (.not. azul_try_get_some(item%as_float(), number)) then
      error stop 'testdata.json: a number is expected'
    end if
    value = real(number)
    call item%delete()
  end function coordinate

  function project(x, y) result(point)
    real, intent(in) :: x, y
    type(AzSvgPoint) :: point

    point%x = ((x - 13.804483) * 50000.0 + 700.0) * 2.0
    point%y = ((y - 51.05274) * 50000.0 + 700.0) * 2.0
  end function project

  function projected_point(ring, index) result(point)
    type(json_t), intent(in) :: ring
    integer, intent(in) :: index
    type(AzSvgPoint) :: point
    type(json_t) :: pair

    pair = child(ring, index)
    point = project(coordinate(pair, 0), coordinate(pair, 1))
    call pair%delete()
  end function projected_point

  function ring_path(ring) result(path)
    type(json_t), intent(in) :: ring
    type(svg_path_t) :: path
    type(svg_path_element_vec_t) :: items
    type(AzSvgPathElement), allocatable, target :: lines(:)
    type(AzSvgLine) :: line
    integer :: count, i

    count = int(ring%len_())
    allocate (lines(max(count - 1, 1)))
    if (count > 0) line%end_ = projected_point(ring, 0)
    do i = 1, count - 1
      line%start = line%end_
      line%end_ = projected_point(ring, i)
      lines(i) = az_svg_path_element_line(line)
    end do
    items = svg_path_element_vec_copy_from_ptr( &
      c_loc(lines(1)), int(max(count - 1, 0), c_size_t))
    path = svg_path_create(items)
  end function ring_path

  function multi_polygon(source) result(shape)
    type(json_t), intent(in) :: source
    type(svg_multi_polygon_t) :: shape
    type(json_t) :: coordinates, rings, ring
    type(svg_path_t) :: path
    type(svg_path_vec_t) :: paths
    type(AzSvgPath), allocatable, target :: list(:)
    integer :: count, i

    coordinates = member(source, 'coordinates')
    rings = child(coordinates, 0)
    count = int(rings%len_())
    allocate (list(max(count, 1)))
    do i = 1, count
      ring = child(rings, i - 1)
      path = ring_path(ring)
      list(i) = path%raw
      call ring%delete()
    end do
    paths%raw = az_svg_path_vec_copy_from_ptr( &
      c_loc(list(1)), int(count, c_size_t))
    paths%owned = .true.
    shape = svg_multi_polygon_create(paths)
    call rings%delete()
    call coordinates%delete()
  end function multi_polygon

  function joined(count, nodes) result(node)
    integer, intent(in) :: count
    type(AzTessellatedSvgNode), intent(in), target :: &
      nodes(count)
    type(tessellated_svg_node_t) :: node
    type(AzTessellatedSvgNodeVecRef) :: parts

    parts%opaque_(1) = transfer(c_loc(nodes(1)), 0_c_int64_t)
    parts%opaque_(2) = int(count, c_int64_t)
    node = tessellated_svg_node_from_nodes(parts)
  end function joined

  function build_state() result(state)
    type(gl_state_t) :: state
    type(json_t) :: doc, source
    type(svg_multi_polygon_t) :: shape
    type(svg_fill_style_t) :: fill_style
    type(svg_stroke_style_t) :: stroke_style
    type(tessellated_svg_node_t) :: node
    type(AzTessellatedSvgNode), allocatable :: fills(:)
    type(AzTessellatedSvgNode), allocatable :: strokes(:)
    integer :: count, i

    doc = dataset()
    count = int(doc%len_())
    allocate (fills(count), strokes(count))
    fill_style = svg_fill_style_createDefault()
    stroke_style = svg_stroke_style_createDefault()
    call stroke_style%set_line_width(4.0)
    do i = 1, count
      source = child(doc, i - 1)
      shape = multi_polygon(source)
      call source%delete()
      node = shape%tessellate_fill(fill_style)
      fills(i) = node%raw
      node = shape%tessellate_stroke(stroke_style)
      strokes(i) = node%raw
      call shape%delete()
    end do
    call doc%delete()
    state%fill_pending = joined(count, fills)
    state%stroke_pending = joined(count, strokes)
  end function build_state

end module scene

program opengl
  use azul, only: app_t, window_create_options_t, app_create, &
    app_config_create, window_create_options_create, &
    az_option_callback_some, azul_register_callback, &
    WindowFrame_Maximized
  use scene, only: build_state, layout, startup_window
  implicit none

  type(app_t) :: app
  type(window_create_options_t) :: window

  app = app_create(build_state(), app_config_create())
  window = window_create_options_create(layout)
  window%raw%window_state%flags%frame = WindowFrame_Maximized
  call window%set_create_callback(az_option_callback_some( &
    azul_register_callback(startup_window)))
  call app%run(window)
end program opengl
