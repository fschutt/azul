require 'azul'
include Azul

CALC_STYLE = 'height:100%;display:flex;flex-direction:column;' +
  'font-family:sans-serif;'
DISPLAY_STYLE = 'background-color:#2d2d2d;color:white;' +
  'font-size:48px;text-align:right;padding:20px;display:flex;' +
  'align-items:center;justify-content:flex-end;' +
  'min-height:80px;'
BUTTONS_STYLE = 'flex-grow:1;display:grid;' +
  'grid-template-columns:1fr 1fr 1fr 1fr;' +
  'grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;' +
  'background-color:#666666;'
BTN_STYLE = 'background-color:#d1d1d6;color:#1d1d1f;' +
  'font-size:24px;display:flex;align-items:center;' +
  'justify-content:center;'
OP_STYLE = 'background-color:#ff9f0a;color:white;' +
  'font-size:24px;display:flex;align-items:center;' +
  'justify-content:center;'
ZERO_STYLE = 'background-color:#d1d1d6;color:#1d1d1f;' +
  'font-size:24px;display:flex;align-items:center;' +
  'justify-content:flex-start;padding-left:28px;' +
  'grid-column:span 2;'

FIXED_RANGE = 1e15...1e16

OPERATIONS = {
  add: :+,
  subtract: :-,
  multiply: :*,
  divide: :/
}

ACTIONS = {
  digit: :input_digit,
  operation: :set_operation,
  equals: :calculate,
  clear: :clear,
  invert: :invert_sign,
  percent: :percent
}

KeySpec = Struct.new(:label, :kind, :value, :style)

KEYS = [
  KeySpec.new('C', :clear, nil, BTN_STYLE),
  KeySpec.new('+/-', :invert, nil, BTN_STYLE),
  KeySpec.new('%', :percent, nil, BTN_STYLE),
  KeySpec.new('÷', :operation, :divide, OP_STYLE),
  KeySpec.new('7', :digit, '7', BTN_STYLE),
  KeySpec.new('8', :digit, '8', BTN_STYLE),
  KeySpec.new('9', :digit, '9', BTN_STYLE),
  KeySpec.new('×', :operation, :multiply, OP_STYLE),
  KeySpec.new('4', :digit, '4', BTN_STYLE),
  KeySpec.new('5', :digit, '5', BTN_STYLE),
  KeySpec.new('6', :digit, '6', BTN_STYLE),
  KeySpec.new('-', :operation, :subtract, OP_STYLE),
  KeySpec.new('1', :digit, '1', BTN_STYLE),
  KeySpec.new('2', :digit, '2', BTN_STYLE),
  KeySpec.new('3', :digit, '3', BTN_STYLE),
  KeySpec.new('+', :operation, :add, OP_STYLE),
  KeySpec.new('0', :digit, '0', ZERO_STYLE),
  KeySpec.new('.', :digit, '.', BTN_STYLE),
  KeySpec.new('=', :equals, nil, OP_STYLE)
]

def float_text(value)
  return format('%.1f', value) if FIXED_RANGE.cover?(value.abs)

  value.to_s.sub('.0e', 'e')
end

def whole?(value)
  value == value.to_i
end

class Calculator
  attr_reader :display

  def initialize
    clear
  end

  def input_digit(digit)
    if @clear_on_next_input
      @display = ''
      @clear_on_next_input = false
    end
    if @display == '0' && digit != '.'
      @display = digit
    elsif digit != '.' || !@display.include?('.')
      @display += digit
    end
    @current_value = @display.to_f
  end

  def set_operation(operation)
    calculate
    @pending_operation = operation
    @pending_value = @current_value
    @clear_on_next_input = true
  end

  def calculate
    return if @pending_operation.nil? || @pending_value.nil?

    if @pending_operation == :divide && @current_value.zero?
      @display = 'Error'
      @pending_operation = nil
      @pending_value = nil
      @clear_on_next_input = true
      return
    end
    op = OPERATIONS.fetch(@pending_operation)
    result = @pending_value.public_send(op, @current_value)
    @current_value = result
    @display = result_text(result)
    @pending_operation = nil
    @pending_value = nil
    @clear_on_next_input = true
  end

  def clear
    @display = '0'
    @current_value = 0.0
    @pending_operation = nil
    @pending_value = nil
    @clear_on_next_input = false
  end

  def invert_sign
    @current_value = -@current_value
    @display = integer_or_float_text(@current_value)
  end

  def percent
    @current_value /= 100.0
    @display = float_text(@current_value)
  end

  private

  def result_text(result)
    return float_text(result) if result.abs >= 1e15

    integer_or_float_text(result)
  end

  def integer_or_float_text(value)
    whole?(value) ? value.to_i.to_s : float_text(value)
  end
end

def make_callback(calc, spec)
  lambda do |_model, _info|
    calc.public_send(ACTIONS.fetch(spec.kind), *spec.value)
    Update::RefreshDom
  end
end

def click
  EventFilter.hover(HoverEventFilter::MouseUp)
end

def text_box(css, text)
  Dom.create_div
    .with_css(css)
    .with_child(Dom.create_p_with_text(text))
end

def button(calc, spec)
  text_box(spec.style, spec.label)
    .with_callback(click, calc, make_callback(calc, spec))
end

def layout(calc, _info)
  return Dom.create_body if calc.nil?

  grid = Dom.create_div.with_css(BUTTONS_STYLE)
  buttons = KEYS.reduce(grid) do |dom, spec|
    dom.with_child(button(calc, spec))
  end

  Dom.create_div
    .with_css(CALC_STYLE)
    .with_child(text_box(DISPLAY_STYLE, calc.display))
    .with_child(buttons)
end

calc = Calculator.new
data = RefAny.wrap(calc)
window = WindowCreateOptions.create_with_layout(method(:layout))
app = App.create(data, AppConfig.create)
app.run(window)
