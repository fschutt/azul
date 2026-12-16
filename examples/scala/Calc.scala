package com.azul

import scala.util.Using

enum Operation {
  case Add, Subtract, Multiply, Divide
}

class Calculator {
  var display = "0"
  var currentValue = 0.0
  var pendingOperation: Option[Operation] = None
  var pendingValue = 0.0
  var clearOnNextInput = false

  def inputDigit(digit: String): Unit = {
    if (clearOnNextInput) {
      display = ""
      clearOnNextInput = false
    }
    val dot = digit == "."
    if (display == "0" && !dot) {
      display = digit
    } else if (!dot || !display.contains(".")) {
      display += digit
    }
    currentValue =
      if (display.isEmpty) 0.0 else display.toDouble
  }

  def setOperation(operation: Operation): Unit = {
    calculate()
    pendingOperation = Some(operation)
    pendingValue = currentValue
    clearOnNextInput = true
  }

  def calculate(): Unit = pendingOperation.foreach { op =>
    if (op == Operation.Divide && currentValue == 0.0) {
      display = "Error"
      clearOnNextInput = true
    } else {
      currentValue = op match {
        case Operation.Add => pendingValue + currentValue
        case Operation.Subtract => pendingValue - currentValue
        case Operation.Multiply => pendingValue * currentValue
        case Operation.Divide => pendingValue / currentValue
      }
      display = show(currentValue)
      clearOnNextInput = true
    }
    pendingOperation = None
  }

  def clear(): Unit = {
    display = "0"
    currentValue = 0.0
    pendingOperation = None
    pendingValue = 0.0
    clearOnNextInput = false
  }

  def invertSign(): Unit = {
    currentValue = -currentValue
    display = show(currentValue)
  }

  def percent(): Unit = {
    currentValue /= 100.0
    display = currentValue.toString
  }

  private def show(value: Double): String =
    if (value % 1 == 0 && math.abs(value) < 1e15) {
      value.toLong.toString
    } else {
      value.toString
    }
}

object Calc {
  val CalcStyle =
    "height:100%;display:flex;flex-direction:column;" +
    "font-family:sans-serif;"
  val DisplayStyle =
    "background-color:#2d2d2d;color:white;font-size:48px;" +
    "text-align:right;padding:20px;display:flex;" +
    "align-items:center;justify-content:flex-end;" +
    "min-height:80px;"
  val ButtonsStyle =
    "flex-grow:1;display:grid;" +
    "grid-template-columns:1fr 1fr 1fr 1fr;" +
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" +
    "background-color:#666666;"
  val BtnStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:center;"
  val OpStyle =
    "background-color:#ff9f0a;color:white;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:center;"
  val ZeroStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:flex-start;padding-left:28px;" +
    "grid-column:span 2;"

  def main(args: Array[String]): Unit = {
    val calc = new Calculator
    Using.resource(App.create(calc, layout(_, _))) { app =>
      app.run(WindowCreateOptions.create())
    }
  }

  def key(
    calc: Calculator,
    label: String,
    style: String,
    action: () => Unit
  ): Dom = {
    val mouseUp = EventFilterHelpers.hover(
      HoverEventFilter.MouseUp.value)
    Dom.createDiv()
      .withCss(style)
      .withChild(Dom.createPWithText(label))
      .withCallback(mouseUp, calc, (_, _) => {
        action()
        Update.RefreshDom
      })
  }

  def plain(
    calc: Calculator,
    label: String,
    action: () => Unit
  ): Dom = key(calc, label, BtnStyle, action)

  def accent(
    calc: Calculator,
    label: String,
    action: () => Unit
  ): Dom = key(calc, label, OpStyle, action)

  def digit(calc: Calculator, digit: String): Dom =
    plain(calc, digit, () => calc.inputDigit(digit))

  def zero(calc: Calculator): Dom =
    key(calc, "0", ZeroStyle, () => calc.inputDigit("0"))

  def operation(
    calc: Calculator,
    label: String,
    op: Operation
  ): Dom = accent(calc, label, () => calc.setOperation(op))

  def layout(
    data: Calculator,
    info: LayoutCallbackInfo
  ): Dom = {
    val display = Dom.createDiv()
      .withCss(DisplayStyle)
      .withChild(Dom.createPWithText(data.display))

    val buttons = Dom.createDiv()
      .withCss(ButtonsStyle)
      .withChild(plain(data, "C", () => data.clear()))
      .withChild(plain(data, "+/-", () => data.invertSign()))
      .withChild(plain(data, "%", () => data.percent()))
      .withChild(operation(data, "÷", Operation.Divide))
      .withChild(digit(data, "7"))
      .withChild(digit(data, "8"))
      .withChild(digit(data, "9"))
      .withChild(operation(data, "×", Operation.Multiply))
      .withChild(digit(data, "4"))
      .withChild(digit(data, "5"))
      .withChild(digit(data, "6"))
      .withChild(operation(data, "-", Operation.Subtract))
      .withChild(digit(data, "1"))
      .withChild(digit(data, "2"))
      .withChild(digit(data, "3"))
      .withChild(operation(data, "+", Operation.Add))
      .withChild(zero(data))
      .withChild(digit(data, "."))
      .withChild(accent(data, "=", () => data.calculate()))

    Dom.createDiv()
      .withCss(CalcStyle)
      .withChild(display)
      .withChild(buttons)
  }
}
