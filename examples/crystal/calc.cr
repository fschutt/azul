require "azul"

CALC_STYLE =
  "height:100%;display:flex;flex-direction:column;" +
    "font-family:sans-serif;"

DISPLAY_STYLE =
  "background-color:#2d2d2d;color:white;font-size:48px;" +
    "text-align:right;padding:20px;display:flex;" +
    "align-items:center;justify-content:flex-end;" +
    "min-height:80px;"

BUTTONS_STYLE =
  "flex-grow:1;display:grid;" +
    "grid-template-columns:1fr 1fr 1fr 1fr;" +
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" +
    "background-color:#666666;"

BTN_STYLE =
  "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;justify-content:center;"

OP_STYLE =
  "background-color:#ff9f0a;color:white;font-size:24px;" +
    "display:flex;align-items:center;justify-content:center;"

ZERO_STYLE =
  "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:flex-start;padding-left:28px;" +
    "grid-column:span 2;"

KEYS = [
  {"C", "clear", "", BTN_STYLE},
  {"+/-", "invert", "", BTN_STYLE},
  {"%", "percent", "", BTN_STYLE},
  {"÷", "operation", "divide", OP_STYLE},
  {"7", "digit", "7", BTN_STYLE},
  {"8", "digit", "8", BTN_STYLE},
  {"9", "digit", "9", BTN_STYLE},
  {"×", "operation", "multiply", OP_STYLE},
  {"4", "digit", "4", BTN_STYLE},
  {"5", "digit", "5", BTN_STYLE},
  {"6", "digit", "6", BTN_STYLE},
  {"-", "operation", "subtract", OP_STYLE},
  {"1", "digit", "1", BTN_STYLE},
  {"2", "digit", "2", BTN_STYLE},
  {"3", "digit", "3", BTN_STYLE},
  {"+", "operation", "add", OP_STYLE},
  {"0", "digit", "0", ZERO_STYLE},
  {".", "digit", ".", BTN_STYLE},
  {"=", "equals", "", OP_STYLE},
]

enum Operation
  Add
  Subtract
  Multiply
  Divide
end

class Calculator
  getter display = "0"
  @current_value = 0.0
  @pending : {Operation, Float64}? = nil
  @clear_on_next_input = false

  def press(event, value)
    case event
    when "digit"     then input_digit(value)
    when "operation" then set_operation(Operation.parse(value))
    when "equals"    then calculate
    when "clear"     then clear
    when "invert"    then invert_sign
    when "percent"   then percent
    end
  end

  def input_digit(digit)
    if @clear_on_next_input
      @display = ""
      @clear_on_next_input = false
    end
    if @display == "0" && digit != "."
      @display = digit
    elsif digit != "." || !@display.includes?('.')
      @display += digit
    end
    @current_value = @display.to_f? || 0.0
  end

  def set_operation(operation)
    calculate
    @pending = {operation, @current_value}
    @clear_on_next_input = true
  end

  def calculate
    pending = @pending
    return unless pending
    operation, left = pending
    right = @current_value
    @pending = nil
    if operation.divide? && right == 0
      @display = "Error"
      @clear_on_next_input = true
      return
    end
    @current_value =
      case operation
      in .add?      then left + right
      in .subtract? then left - right
      in .multiply? then left * right
      in .divide?   then left / right
      end
    @display = number_text(@current_value)
    @clear_on_next_input = true
  end

  def clear
    @display = "0"
    @current_value = 0.0
    @pending = nil
    @clear_on_next_input = false
  end

  def invert_sign
    @current_value = -@current_value
    @display = number_text(@current_value)
  end

  def percent
    @current_value /= 100.0
    @display = number_text(@current_value)
  end

  private def number_text(value)
    if value == value.floor && value.abs < 1e15
      value.to_i64.to_s
    else
      value.to_s
    end
  end
end

def click
  Azul::EventFilter::Hover.new(Azul::HoverEventFilter::MouseUp)
end

def button(calc, label, event, value, style)
  Azul::Dom.div
    .with_css(style)
    .with_child(Azul::Dom.p_with_text(label))
    .with_callback(click, calc) do |model, _info|
      model.press(event, value)
      Azul::Update::RefreshDom
    end
end

def layout(calc, info)
  display = Azul::Dom.div
    .with_css(DISPLAY_STYLE)
    .with_child(Azul::Dom.p_with_text(calc.display))

  buttons = Azul::Dom.div.with_css(BUTTONS_STYLE)
  KEYS.each do |label, event, value, style|
    buttons.add_child(button(calc, label, event, value, style))
  end

  Azul::Dom.div
    .with_css(CALC_STYLE)
    .with_child(display)
    .with_child(buttons)
end

window = Azul::WindowCreateOptions.new(
  ->layout(Calculator, Azul::LayoutCallbackInfo)
)
app = Azul::App.new(Calculator.new, Azul::AppConfig.new)
app.run(window)
