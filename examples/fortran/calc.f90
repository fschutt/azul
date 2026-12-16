module keypad
  use, intrinsic :: iso_fortran_env, only: real64, int64
  use azul, only: dom_t, ref_any_t, layout_callback_info_t, &
    callback_info_t, dom_create_div, dom_create_p_with_text, &
    ref_any_create, az_event_filter_hover, Update_DoNothing, &
    Update_RefreshDom, HoverEventFilter_MouseUp, &
    AppLogLevel_Error
  implicit none

  character(len=*), parameter :: calc_css = &
    'height:100%;display:flex;flex-direction:column;' // &
    'font-family:sans-serif;'
  character(len=*), parameter :: display_css = &
    'background-color:#2d2d2d;color:white;font-size:48px;' // &
    'text-align:right;padding:20px;display:flex;' // &
    'align-items:center;justify-content:flex-end;' // &
    'min-height:80px;'
  character(len=*), parameter :: buttons_css = &
    'flex-grow:1;display:grid;' // &
    'grid-template-columns:1fr 1fr 1fr 1fr;' // &
    'grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;' // &
    'background-color:#666666;'
  character(len=*), parameter :: button_css = &
    'background-color:#d1d1d6;color:#1d1d1f;' // &
    'font-size:24px;display:flex;align-items:center;' // &
    'justify-content:center;'
  character(len=*), parameter :: operator_css = &
    'background-color:#ff9f0a;color:white;font-size:24px;' // &
    'display:flex;align-items:center;justify-content:center;'
  character(len=*), parameter :: wide_css = &
    'background-color:#d1d1d6;color:#1d1d1f;' // &
    'font-size:24px;display:flex;align-items:center;' // &
    'justify-content:flex-start;padding-left:28px;' // &
    'grid-column:span 2;'

  integer, parameter :: act_none = 0, act_digit = 1, &
    act_add = 2, act_subtract = 3, act_multiply = 4, &
    act_divide = 5, act_equals = 6, act_clear = 7, &
    act_invert = 8, act_percent = 9
  integer, parameter :: style_plain = 1, style_operator = 2, &
    style_wide = 3

  type :: key_spec_t
    character(len=3) :: caption
    integer :: action
    integer :: style
  end type key_spec_t

  type(key_spec_t), parameter :: keys(19) = [ &
    key_spec_t('C', act_clear, style_plain), &
    key_spec_t('+/-', act_invert, style_plain), &
    key_spec_t('%', act_percent, style_plain), &
    key_spec_t('÷', act_divide, style_operator), &
    key_spec_t('7', act_digit, style_plain), &
    key_spec_t('8', act_digit, style_plain), &
    key_spec_t('9', act_digit, style_plain), &
    key_spec_t('×', act_multiply, style_operator), &
    key_spec_t('4', act_digit, style_plain), &
    key_spec_t('5', act_digit, style_plain), &
    key_spec_t('6', act_digit, style_plain), &
    key_spec_t('-', act_subtract, style_operator), &
    key_spec_t('1', act_digit, style_plain), &
    key_spec_t('2', act_digit, style_plain), &
    key_spec_t('3', act_digit, style_plain), &
    key_spec_t('+', act_add, style_operator), &
    key_spec_t('0', act_digit, style_wide), &
    key_spec_t('.', act_digit, style_plain), &
    key_spec_t('=', act_equals, style_operator)]

  type :: calculator_t
    character(len=:), allocatable :: display
    real(real64) :: current_value = 0.0_real64
    integer :: pending_operation = act_none
    real(real64) :: pending_value = 0.0_real64
    logical :: clear_on_next_input = .false.
  contains
    procedure :: input_digit
    procedure :: set_operation
    procedure :: calculate
    procedure :: clear
    procedure :: invert_sign
    procedure :: percent
  end type calculator_t

  type :: key_t
    type(ref_any_t) :: calc
    integer :: action
    character(len=1) :: digit
  end type key_t

contains

  function decimal(value) result(text)
    real(real64), intent(in) :: value
    character(len=:), allocatable :: text
    character(len=40) :: buffer

    write (buffer, '(F40.12)') value
    text = trim(adjustl(buffer))
    text = text(1:verify(text, '0', back=.true.))
    if (text(len(text):len(text)) == '.') then
      text = text(1:len(text) - 1)
    end if
    if (text == '-0') text = '0'
  end function decimal

  function shown(value) result(text)
    real(real64), intent(in) :: value
    character(len=:), allocatable :: text
    character(len=64) :: buffer

    if (abs(value) >= 1.0e15_real64) then
      write (buffer, '(G0)') value
      text = trim(buffer)
    else if (value == aint(value)) then
      write (buffer, '(I0)') nint(value, int64)
      text = trim(buffer)
    else
      text = decimal(value)
    end if
  end function shown

  function to_number(text) result(value)
    character(len=*), intent(in) :: text
    real(real64) :: value
    integer :: status

    read (text, *, iostat=status) value
    if (status /= 0) value = 0.0_real64
  end function to_number

  subroutine input_digit(self, digit)
    class(calculator_t), intent(inout) :: self
    character(len=1), intent(in) :: digit
    logical :: second_point

    if (self%clear_on_next_input) then
      self%display = ''
      self%clear_on_next_input = .false.
    end if
    second_point = digit == '.' .and. &
      index(self%display, '.') > 0
    if (self%display == '0' .and. digit /= '.') then
      self%display = digit
    else if (.not. second_point) then
      self%display = self%display // digit
    end if
    self%current_value = to_number(self%display)
  end subroutine input_digit

  subroutine set_operation(self, operation)
    class(calculator_t), intent(inout) :: self
    integer, intent(in) :: operation

    call self%calculate()
    self%pending_operation = operation
    self%pending_value = self%current_value
    self%clear_on_next_input = .true.
  end subroutine set_operation

  subroutine calculate(self)
    class(calculator_t), intent(inout) :: self
    real(real64) :: value

    select case (self%pending_operation)
    case (act_add)
      value = self%pending_value + self%current_value
    case (act_subtract)
      value = self%pending_value - self%current_value
    case (act_multiply)
      value = self%pending_value * self%current_value
    case (act_divide)
      if (self%current_value == 0.0_real64) then
        self%display = 'Error'
        self%pending_operation = act_none
        self%clear_on_next_input = .true.
        return
      end if
      value = self%pending_value / self%current_value
    case default
      return
    end select
    self%current_value = value
    self%display = shown(value)
    self%pending_operation = act_none
    self%clear_on_next_input = .true.
  end subroutine calculate

  subroutine clear(self)
    class(calculator_t), intent(inout) :: self

    self%display = '0'
    self%current_value = 0.0_real64
    self%pending_operation = act_none
    self%clear_on_next_input = .false.
  end subroutine clear

  subroutine invert_sign(self)
    class(calculator_t), intent(inout) :: self

    self%current_value = -self%current_value
    self%display = shown(self%current_value)
  end subroutine invert_sign

  subroutine percent(self)
    class(calculator_t), intent(inout) :: self

    self%current_value = self%current_value / 100.0_real64
    self%display = shown(self%current_value)
  end subroutine percent

  subroutine press(calc, key)
    type(calculator_t), intent(inout) :: calc
    type(key_t), intent(in) :: key

    select case (key%action)
    case (act_digit)
      call calc%input_digit(key%digit)
    case (act_add, act_subtract, act_multiply, act_divide)
      call calc%set_operation(key%action)
    case (act_equals)
      call calc%calculate()
    case (act_clear)
      call calc%clear()
    case (act_invert)
      call calc%invert_sign()
    case (act_percent)
      call calc%percent()
    end select
  end subroutine press

  function on_key(model, info) result(update)
    class(*), intent(inout) :: model
    type(callback_info_t), intent(inout) :: info
    integer :: update
    class(*), pointer :: state

    update = Update_DoNothing
    select type (model)
    type is (key_t)
      state => model%calc%get()
      select type (state)
      type is (calculator_t)
        call press(state, model)
        update = Update_RefreshDom
      class default
        call info%log(AppLogLevel_Error, &
          'on_key: the calculator is not a calculator_t')
      end select
    class default
      call info%log(AppLogLevel_Error, &
        'on_key: the model is not a key_t')
    end select
  end function on_key

  function key_css(style) result(css)
    integer, intent(in) :: style
    character(len=:), allocatable :: css

    select case (style)
    case (style_operator)
      css = operator_css
    case (style_wide)
      css = wide_css
    case default
      css = button_css
    end select
  end function key_css

  function key_button(calc, spec) result(node)
    type(calculator_t), intent(inout), target :: calc
    type(key_spec_t), intent(in) :: spec
    type(dom_t) :: node
    type(key_t) :: key

    key%calc = ref_any_create(calc)
    key%action = spec%action
    key%digit = spec%caption(1:1)

    node = dom_create_div()
    call node%with_css(key_css(spec%style))
    call node%with_child( &
      dom_create_p_with_text(trim(spec%caption)))
    call node%with_callback( &
      az_event_filter_hover(HoverEventFilter_MouseUp), &
      key, on_key)
  end function key_button

  function page(calc) result(body)
    type(calculator_t), intent(inout), target :: calc
    type(dom_t) :: body, screen, buttons
    integer :: i

    screen = dom_create_div()
    call screen%with_css(display_css)
    call screen%with_child(dom_create_p_with_text(calc%display))

    buttons = dom_create_div()
    call buttons%with_css(buttons_css)
    do i = 1, size(keys)
      call buttons%with_child(key_button(calc, keys(i)))
    end do

    body = dom_create_div()
    call body%with_css(calc_css)
    call body%with_child(screen)
    call body%with_child(buttons)
  end function page

  function layout(model, info) result(body)
    class(*), intent(inout) :: model
    type(layout_callback_info_t), intent(inout) :: info
    type(dom_t) :: body

    select type (model)
    type is (calculator_t)
      body = page(model)
    class default
      body = dom_create_div()
      call info%log(AppLogLevel_Error, &
        'layout: the model is not a calculator_t')
    end select
  end function layout

end module keypad

program calc
  use azul, only: app_t, app_create, app_config_create, &
    window_create_options_create
  use keypad, only: calculator_t, layout
  implicit none

  type(app_t) :: app

  app = app_create(calculator_t(display='0'), &
    app_config_create())
  call app%run(window_create_options_create(layout))
end program calc
