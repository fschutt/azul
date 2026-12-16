package com.azul.calc

import com.azul.*
import kotlin.math.abs

const val CALC_STYLE =
    "height:100%;display:flex;flex-direction:column;" +
    "font-family:sans-serif;"
const val DISPLAY_STYLE =
    "background-color:#2d2d2d;color:white;font-size:48px;" +
    "text-align:right;padding:20px;display:flex;" +
    "align-items:center;justify-content:flex-end;" +
    "min-height:80px;"
const val BUTTONS_STYLE =
    "flex-grow:1;display:grid;" +
    "grid-template-columns:1fr 1fr 1fr 1fr;" +
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" +
    "background-color:#666666;"
const val BTN_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:center;"
const val OP_STYLE =
    "background-color:#ff9f0a;color:white;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:center;"
const val ZERO_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:flex-start;padding-left:28px;" +
    "grid-column:span 2;"

enum class Operation { ADD, SUBTRACT, MULTIPLY, DIVIDE }

fun show(value: Double): String =
    if (value % 1 == 0.0 && abs(value) < 1e15) {
        value.toLong().toString()
    } else {
        value.toString()
    }

class Calculator {
    var display = "0"
    var currentValue = 0.0
    var pendingOperation: Operation? = null
    var pendingValue = 0.0
    var clearOnNextInput = false

    fun inputDigit(digit: String) {
        if (clearOnNextInput) {
            display = ""
            clearOnNextInput = false
        }
        val dot = digit == "."
        if (display == "0" && !dot) {
            display = digit
        } else if (!dot || "." !in display) {
            display += digit
        }
        currentValue =
            if (display.isEmpty()) 0.0 else display.toDouble()
    }

    fun setOperation(operation: Operation) {
        calculate()
        pendingOperation = operation
        pendingValue = currentValue
        clearOnNextInput = true
    }

    fun calculate() {
        val op = pendingOperation ?: return
        if (op == Operation.DIVIDE && currentValue == 0.0) {
            display = "Error"
            pendingOperation = null
            clearOnNextInput = true
            return
        }
        currentValue = when (op) {
            Operation.ADD -> pendingValue + currentValue
            Operation.SUBTRACT -> pendingValue - currentValue
            Operation.MULTIPLY -> pendingValue * currentValue
            Operation.DIVIDE -> pendingValue / currentValue
        }
        display = show(currentValue)
        pendingOperation = null
        clearOnNextInput = true
    }

    fun clear() {
        display = "0"
        currentValue = 0.0
        pendingOperation = null
        pendingValue = 0.0
        clearOnNextInput = false
    }

    fun invertSign() {
        currentValue = -currentValue
        display = show(currentValue)
    }

    fun percent() {
        currentValue /= 100.0
        display = currentValue.toString()
    }
}

fun key(
    calc: Calculator,
    label: String,
    style: String,
    action: () -> Unit
): Dom {
    val mouseUp = EventFilterHelpers.hover(
        HoverEventFilter.MouseUp.value)
    return Dom.createDiv()
        .withCss(style)
        .withChild(Dom.createPWithText(label))
        .withCallback(mouseUp, calc) { _, _ ->
            action()
            Update.RefreshDom
        }
}

fun plain(
    calc: Calculator,
    label: String,
    action: () -> Unit
) = key(calc, label, BTN_STYLE, action)

fun accent(
    calc: Calculator,
    label: String,
    action: () -> Unit
) = key(calc, label, OP_STYLE, action)

fun digit(calc: Calculator, digit: String) =
    plain(calc, digit) { calc.inputDigit(digit) }

fun zero(calc: Calculator) =
    key(calc, "0", ZERO_STYLE) { calc.inputDigit("0") }

fun operation(calc: Calculator, label: String, op: Operation) =
    accent(calc, label) { calc.setOperation(op) }

fun layout(data: Calculator, info: LayoutCallbackInfo): Dom {
    val display = Dom.createDiv()
        .withCss(DISPLAY_STYLE)
        .withChild(Dom.createPWithText(data.display))

    val buttons = Dom.createDiv()
        .withCss(BUTTONS_STYLE)
        .withChild(plain(data, "C", data::clear))
        .withChild(plain(data, "+/-", data::invertSign))
        .withChild(plain(data, "%", data::percent))
        .withChild(operation(data, "÷", Operation.DIVIDE))
        .withChild(digit(data, "7"))
        .withChild(digit(data, "8"))
        .withChild(digit(data, "9"))
        .withChild(operation(data, "×", Operation.MULTIPLY))
        .withChild(digit(data, "4"))
        .withChild(digit(data, "5"))
        .withChild(digit(data, "6"))
        .withChild(operation(data, "-", Operation.SUBTRACT))
        .withChild(digit(data, "1"))
        .withChild(digit(data, "2"))
        .withChild(digit(data, "3"))
        .withChild(operation(data, "+", Operation.ADD))
        .withChild(zero(data))
        .withChild(digit(data, "."))
        .withChild(accent(data, "=", data::calculate))

    return Dom.createDiv()
        .withCss(CALC_STYLE)
        .withChild(display)
        .withChild(buttons)
}

fun main() {
    App.create(Calculator(), ::layout).use { app ->
        app.run(WindowCreateOptions.create())
    }
}
