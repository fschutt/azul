module viewer
  use azul, only: dom_t, xml_t, layout_callback_info_t, &
    AzResultXmlXmlError, AzXmlError, c_loc, azul_try_get_ok, &
    azul_try_get_err, azul_string_take, xml_from_str, &
    az_xml_error_to_dbg_string, &
    az_result_xml_xml_error_delete, dom_create_body, &
    dom_create_div, dom_create_p_with_text, &
    dom_create_from_parsed_xml
  implicit none

  character(len=*), parameter :: heading_css = &
    'font-size:20px;font-weight:bold;color:#a61b1b;' // &
    'margin-bottom:8px;'
  character(len=*), parameter :: detail_css = &
    'font-size:13px;color:#5f2120;'
  character(len=*), parameter :: error_css = &
    'display:flex;flex-direction:column;padding:24px;' // &
    'background:#fdf2f2;'

  type :: viewer_t
  end type viewer_t

contains

  function error_dom(message) result(body)
    character(len=*), intent(in) :: message
    type(dom_t) :: body, heading, detail

    heading = dom_create_div()
    call heading%with_css(heading_css)
    call heading%with_child( &
      dom_create_p_with_text('XHTML load failed'))

    detail = dom_create_div()
    call detail%with_css(detail_css)
    call detail%with_child(dom_create_p_with_text(message))

    body = dom_create_body()
    call body%with_css(error_css)
    call body%with_child(heading)
    call body%with_child(detail)
  end function error_dom

  function document_path() result(path)
    character(len=:), allocatable :: path
    character(len=4096) :: program_path
    integer :: length

    call get_command_argument(0, program_path, length)
    path = program_path(1:scan(program_path(1:length), '/\', &
      back=.true.)) // '../assets/spreadsheet.xhtml'
  end function document_path

  function read_document(path, text) result(found)
    character(len=*), intent(in) :: path
    character(len=:), allocatable, intent(out) :: text
    logical :: found
    integer :: unit, status, length

    found = .false.
    open (newunit=unit, file=path, access='stream', &
      form='unformatted', status='old', action='read', &
      iostat=status)
    if (status /= 0) return

    inquire (unit=unit, size=length)
    allocate (character(len=length) :: text)
    read (unit, iostat=status) text
    close (unit)
    found = status == 0
  end function read_document

  function layout(model, info) result(body)
    class(*), intent(inout) :: model
    type(layout_callback_info_t), intent(inout) :: info
    type(dom_t) :: body
    type(xml_t) :: xml
    type(AzResultXmlXmlError), target :: parsed
    type(AzXmlError), target :: failure
    character(len=:), allocatable :: path, source

    path = document_path()
    if (.not. read_document(path, source)) then
      body = error_dom('cannot read ' // path)
      return
    end if

    parsed = xml_from_str(source)
    if (azul_try_get_ok(parsed, xml%raw)) then
      xml%owned = .true.
      body = dom_create_from_parsed_xml(xml)
      return
    end if

    if (azul_try_get_err(parsed, failure)) then
      body = error_dom(azul_string_take( &
        az_xml_error_to_dbg_string(c_loc(failure))))
    end if
    call az_result_xml_xml_error_delete(c_loc(parsed))
  end function layout

end module viewer

program xhtml
  use azul, only: app_t, app_create, app_config_create, &
    window_create_options_create
  use viewer, only: viewer_t, layout
  implicit none

  type(app_t) :: app

  app = app_create(viewer_t(), app_config_create())
  call app%run(window_create_options_create(layout))
end program xhtml
