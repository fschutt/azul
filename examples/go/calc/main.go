package main

import (
	"math"
	"strconv"
	"strings"

	azul "azul.rs/ui/go"
)

const calcStyle = "height:100%;display:flex;" +
	"flex-direction:column;font-family:sans-serif;"

const displayStyle = "background-color:#2d2d2d;color:white;" +
	"font-size:48px;text-align:right;padding:20px;" +
	"display:flex;align-items:center;" +
	"justify-content:flex-end;min-height:80px;"

const buttonsStyle = "flex-grow:1;display:grid;" +
	"grid-template-columns:1fr 1fr 1fr 1fr;" +
	"grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" +
	"background-color:#666666;"

const keyStyle = "background-color:#d1d1d6;color:#1d1d1f;" +
	"font-size:24px;display:flex;align-items:center;" +
	"justify-content:center;"

const operatorStyle = "background-color:#ff9f0a;color:white;" +
	"font-size:24px;display:flex;align-items:center;" +
	"justify-content:center;"

const zeroStyle = "background-color:#d1d1d6;color:#1d1d1f;" +
	"font-size:24px;display:flex;align-items:center;" +
	"justify-content:flex-start;" +
	"padding-left:28px;grid-column:span 2;"

var click = azul.AzEventFilter_Hover(
	azul.HoverEventFilter_MouseUp,
)

type operation int

const (
	noOperation operation = iota
	add
	subtract
	multiply
	divide
)

type calculator struct {
	display          string
	currentValue     float64
	pendingOperation operation
	pendingValue     float64
	clearOnNextInput bool
}

func newCalculator() *calculator {
	return &calculator{display: "0"}
}

func format(value float64) string {
	if value == math.Trunc(value) && math.Abs(value) < 1e15 {
		return strconv.FormatInt(int64(value), 10)
	}
	return strconv.FormatFloat(value, 'f', -1, 64)
}

func (c *calculator) inputDigit(digit string) {
	if c.clearOnNextInput {
		c.display = ""
		c.clearOnNextInput = false
	}
	switch {
	case c.display == "0" && digit != ".":
		c.display = digit
	case digit != "." || !strings.Contains(c.display, "."):
		c.display += digit
	}
	c.currentValue, _ = strconv.ParseFloat(c.display, 64)
}

func (c *calculator) setOperation(pending operation) {
	c.calculate()
	c.pendingOperation = pending
	c.pendingValue = c.currentValue
	c.clearOnNextInput = true
}

func (c *calculator) calculate() {
	if c.pendingOperation == noOperation {
		return
	}
	result := c.pendingValue
	switch c.pendingOperation {
	case add:
		result += c.currentValue
	case subtract:
		result -= c.currentValue
	case multiply:
		result *= c.currentValue
	case divide:
		if c.currentValue == 0 {
			c.display = "Error"
			c.pendingOperation = noOperation
			c.clearOnNextInput = true
			return
		}
		result /= c.currentValue
	}
	c.currentValue = result
	c.display = format(result)
	c.pendingOperation = noOperation
	c.clearOnNextInput = true
}

func (c *calculator) clear() {
	*c = *newCalculator()
}

func (c *calculator) invertSign() {
	c.currentValue = -c.currentValue
	c.display = format(c.currentValue)
}

func (c *calculator) percent() {
	c.currentValue /= 100
	c.display = format(c.currentValue)
}

type key struct {
	label  string
	style  string
	action func(*calculator)
}

func digit(value string) func(*calculator) {
	return func(c *calculator) { c.inputDigit(value) }
}

func operator(pending operation) func(*calculator) {
	return func(c *calculator) { c.setOperation(pending) }
}

var keys = []key{
	{"C", keyStyle, (*calculator).clear},
	{"+/-", keyStyle, (*calculator).invertSign},
	{"%", keyStyle, (*calculator).percent},
	{"÷", operatorStyle, operator(divide)},
	{"7", keyStyle, digit("7")},
	{"8", keyStyle, digit("8")},
	{"9", keyStyle, digit("9")},
	{"×", operatorStyle, operator(multiply)},
	{"4", keyStyle, digit("4")},
	{"5", keyStyle, digit("5")},
	{"6", keyStyle, digit("6")},
	{"-", operatorStyle, operator(subtract)},
	{"1", keyStyle, digit("1")},
	{"2", keyStyle, digit("2")},
	{"3", keyStyle, digit("3")},
	{"+", operatorStyle, operator(add)},
	{"0", zeroStyle, digit("0")},
	{".", keyStyle, digit(".")},
	{"=", operatorStyle, (*calculator).calculate},
}

type callback = func(any, *azul.CallbackInfo) any

func handler(action func(*calculator)) callback {
	return azul.Bind(
		func(c *calculator, _ *azul.CallbackInfo) azul.Update {
			action(c)
			return azul.Update_RefreshDom
		},
	)
}

func paragraph(text string) *azul.Dom {
	return azul.DomCreatePWithText(azul.Str(text))
}

func button(calc *calculator, k key) *azul.Dom {
	return azul.DomCreateDiv().
		WithCss(azul.Str(k.style)).
		WithChild(paragraph(k.label)).
		WithCallback(click, calc, handler(k.action))
}

func layout(
	calc *calculator,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	display := azul.DomCreateDiv().
		WithCss(azul.Str(displayStyle)).
		WithChild(paragraph(calc.display))

	buttons := azul.DomCreateDiv().
		WithCss(azul.Str(buttonsStyle))
	for _, k := range keys {
		buttons = buttons.WithChild(button(calc, k))
	}

	return azul.DomCreateDiv().
		WithCss(azul.Str(calcStyle)).
		WithChild(display).
		WithChild(buttons)
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	calc := newCalculator()
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	app := azul.AppCreate(calc, azul.AppConfigCreate())
	app.Run(window)
}
