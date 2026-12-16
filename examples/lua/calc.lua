local azul = require('azul')

local hover = azul.HoverEventFilter

local CLICK = azul.EventFilter.hover(hover.MouseUp)

local CALC_STYLE = 'height:100%;display:flex;'
  .. 'flex-direction:column;font-family:sans-serif;'
local DISPLAY_STYLE = 'background-color:#2d2d2d;color:white;'
  .. 'font-size:48px;text-align:right;padding:20px;'
  .. 'display:flex;align-items:center;justify-content:flex-end;'
  .. 'min-height:80px;'
local BUTTONS_STYLE = 'flex-grow:1;display:grid;'
  .. 'grid-template-columns:1fr 1fr 1fr 1fr;'
  .. 'grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;'
  .. 'background-color:#666666;'
local BTN_STYLE = 'background-color:#d1d1d6;color:#1d1d1f;'
  .. 'font-size:24px;display:flex;align-items:center;'
  .. 'justify-content:center;'
local OP_STYLE = 'background-color:#ff9f0a;color:white;'
  .. 'font-size:24px;display:flex;align-items:center;'
  .. 'justify-content:center;'
local ZERO_STYLE = 'background-color:#d1d1d6;color:#1d1d1f;'
  .. 'font-size:24px;display:flex;align-items:center;'
  .. 'justify-content:flex-start;padding-left:28px;'
  .. 'grid-column:span 2;'

local function key(label, kind, value, style)
  return {
    label = label,
    kind = kind,
    value = value,
    style = style,
  }
end

local KEYS = {
  key('C', 'clear', nil, BTN_STYLE),
  key('+/-', 'invert', nil, BTN_STYLE),
  key('%', 'percent', nil, BTN_STYLE),
  key('÷', 'operation', 'divide', OP_STYLE),
  key('7', 'digit', '7', BTN_STYLE),
  key('8', 'digit', '8', BTN_STYLE),
  key('9', 'digit', '9', BTN_STYLE),
  key('×', 'operation', 'multiply', OP_STYLE),
  key('4', 'digit', '4', BTN_STYLE),
  key('5', 'digit', '5', BTN_STYLE),
  key('6', 'digit', '6', BTN_STYLE),
  key('-', 'operation', 'subtract', OP_STYLE),
  key('1', 'digit', '1', BTN_STYLE),
  key('2', 'digit', '2', BTN_STYLE),
  key('3', 'digit', '3', BTN_STYLE),
  key('+', 'operation', 'add', OP_STYLE),
  key('0', 'digit', '0', ZERO_STYLE),
  key('.', 'digit', '.', BTN_STYLE),
  key('=', 'equals', nil, OP_STYLE),
}

local OPERATIONS = {
  add = function(a, b) return a + b end,
  subtract = function(a, b) return a - b end,
  multiply = function(a, b) return a * b end,
  divide = function(a, b) return a / b end,
}

local function float_text(value)
  local magnitude = math.abs(value)
  if magnitude >= 1e15 and magnitude < 1e16 then
    return ('%.1f'):format(value)
  end
  local text
  for _, digits in ipairs({ 15, 16, 17 }) do
    text = ('%.' .. digits .. 'g'):format(value)
    if tonumber(text) == value then
      break
    end
  end
  return text:find('[.en]') and text or text .. '.0'
end

local function number_text(value)
  if value == math.floor(value) and math.abs(value) < 1e15 then
    return ('%d'):format(value)
  end
  return float_text(value)
end

local Calculator = {}
Calculator.__index = Calculator

function Calculator.new()
  return setmetatable({
    display = '0',
    current_value = 0.0,
    clear_on_next_input = false,
  }, Calculator)
end

function Calculator:input_digit(digit)
  if self.clear_on_next_input then
    self.display = ''
    self.clear_on_next_input = false
  end
  local has_point = self.display:find('.', 1, true)
  if self.display == '0' and digit ~= '.' then
    self.display = digit
  elseif digit ~= '.' or not has_point then
    self.display = self.display .. digit
  end
  self.current_value = tonumber(self.display) or 0.0
end

function Calculator:calculate()
  local operation = self.pending_operation
  if operation == nil or self.pending_value == nil then
    return
  end
  if operation == 'divide' and self.current_value == 0 then
    self.display = 'Error'
    self.pending_operation = nil
    self.pending_value = nil
    self.clear_on_next_input = true
    return
  end
  local result = OPERATIONS[operation](
    self.pending_value, self.current_value
  )
  self.current_value = result
  self.display = number_text(result)
  self.pending_operation = nil
  self.pending_value = nil
  self.clear_on_next_input = true
end

function Calculator:set_operation(operation)
  self:calculate()
  self.pending_operation = operation
  self.pending_value = self.current_value
  self.clear_on_next_input = true
end

function Calculator:clear()
  self.display = '0'
  self.current_value = 0.0
  self.pending_operation = nil
  self.pending_value = nil
  self.clear_on_next_input = false
end

function Calculator:invert_sign()
  self.current_value = -self.current_value
  self.display = number_text(self.current_value)
end

function Calculator:percent()
  self.current_value = self.current_value / 100.0
  self.display = float_text(self.current_value)
end

local ACTIONS = {
  digit = Calculator.input_digit,
  operation = Calculator.set_operation,
  equals = Calculator.calculate,
  clear = Calculator.clear,
  invert = Calculator.invert_sign,
  percent = Calculator.percent,
}

local function make_callback(calc, kind, value)
  return function(_data, _info)
    ACTIONS[kind](calc, value)
    return azul.Update.RefreshDom
  end
end

local function text_box(css, text)
  return azul.Dom.create_div()
    :with_css(css)
    :add_child(azul.Dom.create_p_with_text(text))
end

local function button(calc, spec)
  local callback = make_callback(calc, spec.kind, spec.value)
  return text_box(spec.style, spec.label)
    :with_callback(CLICK, calc, callback)
end

local function layout(calc, _info)
  local buttons = azul.Dom.create_div():with_css(BUTTONS_STYLE)
  for _, spec in ipairs(KEYS) do
    buttons:add_child(button(calc, spec))
  end

  return azul.Dom.create_div()
    :with_css(CALC_STYLE)
    :add_child(text_box(DISPLAY_STYLE, calc.display))
    :add_child(buttons)
end

local calc = Calculator.new()
local app = azul.App.create(calc, azul.AppConfig.create())
local window = azul.WindowCreateOptions.create(layout)
app:run(window)
