'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const hover = azul.HoverEventFilter;

const CLICK = azul.EventFilter.hover(hover.MouseUp);

const CALC_STYLE = 'height:100%;display:flex;' +
  'flex-direction:column;font-family:sans-serif;';
const DISPLAY_STYLE = 'background-color:#2d2d2d;color:white;' +
  'font-size:48px;text-align:right;padding:20px;' +
  'display:flex;align-items:center;justify-content:flex-end;' +
  'min-height:80px;';
const BUTTONS_STYLE = 'flex-grow:1;display:grid;' +
  'grid-template-columns:1fr 1fr 1fr 1fr;' +
  'grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;' +
  'background-color:#666666;';
const BTN_STYLE = 'background-color:#d1d1d6;color:#1d1d1f;' +
  'font-size:24px;display:flex;align-items:center;' +
  'justify-content:center;';
const OP_STYLE = 'background-color:#ff9f0a;color:white;' +
  'font-size:24px;display:flex;align-items:center;' +
  'justify-content:center;';
const ZERO_STYLE = 'background-color:#d1d1d6;color:#1d1d1f;' +
  'font-size:24px;display:flex;align-items:center;' +
  'justify-content:flex-start;padding-left:28px;' +
  'grid-column:span 2;';

const OPERATIONS = {
  add: (a, b) => a + b,
  subtract: (a, b) => a - b,
  multiply: (a, b) => a * b,
  divide: (a, b) => a / b,
};

const ACTIONS = {
  digit: 'inputDigit',
  operation: 'setOperation',
  equals: 'calculate',
  clear: 'clear',
  invert: 'invertSign',
  percent: 'percent',
};

function key(label, kind, value, style) {
  return { label, kind, value, style };
}

const KEYS = [
  key('C', 'clear', null, BTN_STYLE),
  key('+/-', 'invert', null, BTN_STYLE),
  key('%', 'percent', null, BTN_STYLE),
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
  key('=', 'equals', null, OP_STYLE),
];

function floatText(value) {
  if (Object.is(value, -0)) {
    return '-0.0';
  }
  const [mantissa, exponent] = value.toExponential().split('e');
  const power = Number(exponent);
  if (power < -4 || power >= 16) {
    const sign = power < 0 ? '-' : '+';
    const digits = String(Math.abs(power)).padStart(2, '0');
    return `${mantissa}e${sign}${digits}`;
  }
  const text = String(value);
  return text.includes('.') ? text : `${text}.0`;
}

function numberText(value) {
  return Number.isInteger(value)
    ? BigInt(value).toString()
    : floatText(value);
}

function resultText(value) {
  const small = Math.abs(value) < 1e15;
  return small ? numberText(value) : floatText(value);
}

class Calculator {
  constructor() {
    this.clear();
  }

  inputDigit(digit) {
    if (this.clearOnNextInput) {
      this.display = '';
      this.clearOnNextInput = false;
    }
    const hasPoint = this.display.includes('.');
    if (this.display === '0' && digit !== '.') {
      this.display = digit;
    } else if (digit !== '.' || !hasPoint) {
      this.display += digit;
    }
    this.currentValue = parseFloat(this.display) || 0.0;
  }

  setOperation(operation) {
    this.calculate();
    this.pendingOperation = operation;
    this.pendingValue = this.currentValue;
    this.clearOnNextInput = true;
  }

  calculate() {
    const operation = this.pendingOperation;
    if (operation === null || this.pendingValue === null) {
      return;
    }
    if (operation === 'divide' && this.currentValue === 0) {
      this.display = 'Error';
      this.pendingOperation = null;
      this.pendingValue = null;
      this.clearOnNextInput = true;
      return;
    }
    const apply = OPERATIONS[operation];
    const result = apply(this.pendingValue, this.currentValue);
    this.currentValue = result;
    this.display = resultText(result);
    this.pendingOperation = null;
    this.pendingValue = null;
    this.clearOnNextInput = true;
  }

  clear() {
    this.display = '0';
    this.currentValue = 0.0;
    this.pendingOperation = null;
    this.pendingValue = null;
    this.clearOnNextInput = false;
  }

  invertSign() {
    this.currentValue = -this.currentValue;
    this.display = numberText(this.currentValue);
  }

  percent() {
    this.currentValue /= 100.0;
    this.display = floatText(this.currentValue);
  }
}

function makeCallback(calc, spec) {
  return (_data, _info) => {
    calc[ACTIONS[spec.kind]](spec.value);
    return azul.Update.RefreshDom;
  };
}

function textBox(css, text) {
  return azul.Dom.createDiv()
    .withCss(css)
    .addChild(azul.Dom.createPWithText(text));
}

function button(calc, spec) {
  const callback = makeCallback(calc, spec);
  return textBox(spec.style, spec.label)
    .withCallback(CLICK, calc, callback);
}

function layout(calc, _info) {
  const buttons = azul.Dom.createDiv().withCss(BUTTONS_STYLE);
  for (const spec of KEYS) {
    buttons.addChild(button(calc, spec));
  }

  return azul.Dom.createDiv()
    .withCss(CALC_STYLE)
    .addChild(textBox(DISPLAY_STYLE, calc.display))
    .addChild(buttons);
}

const calc = new Calculator();
const app = azul.App.create(calc, azul.AppConfig.create());
const window = azul.WindowCreateOptions.create(layout);
app.run(window);
