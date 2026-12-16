import Foundation
import Azul

typealias Action = (Calculator) -> Void

let calcStyle =
    "height:100%;display:flex;flex-direction:column;" +
    "font-family:sans-serif;"
let displayStyle =
    "background-color:#2d2d2d;color:white;font-size:48px;" +
    "text-align:right;padding:20px;display:flex;" +
    "align-items:center;justify-content:flex-end;" +
    "min-height:80px;"
let buttonsStyle =
    "flex-grow:1;display:grid;" +
    "grid-template-columns:1fr 1fr 1fr 1fr;" +
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" +
    "background-color:#666666;"
let keyStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;justify-content:center;"
let operatorStyle =
    "background-color:#ff9f0a;color:white;font-size:24px;" +
    "display:flex;align-items:center;justify-content:center;"
let zeroStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:flex-start;" +
    "padding-left:28px;grid-column:span 2;"

enum Operation {
    case add, subtract, multiply, divide
}

func format(_ value: Double) -> String {
    let whole = value == value.rounded(.towardZero)
    if whole && abs(value) < 1e15 {
        return String(Int64(value))
    }
    return String(format: "%.10g", value)
}

final class Calculator {
    var display = "0"
    var currentValue = 0.0
    var pendingOperation: Operation?
    var pendingValue = 0.0
    var clearOnNextInput = false

    func inputDigit(_ digit: String) {
        if clearOnNextInput {
            display = ""
            clearOnNextInput = false
        }
        if display == "0" && digit != "." {
            display = digit
        } else if digit != "." || !display.contains(".") {
            display += digit
        }
        currentValue = Double(display) ?? 0
    }

    func setOperation(_ operation: Operation) {
        calculate()
        pendingOperation = operation
        pendingValue = currentValue
        clearOnNextInput = true
    }

    func calculate() {
        guard let operation = pendingOperation else {
            return
        }
        var result = pendingValue
        switch operation {
        case .add:
            result += currentValue
        case .subtract:
            result -= currentValue
        case .multiply:
            result *= currentValue
        case .divide:
            if currentValue == 0 {
                display = "Error"
                pendingOperation = nil
                clearOnNextInput = true
                return
            }
            result /= currentValue
        }
        currentValue = result
        display = format(result)
        pendingOperation = nil
        clearOnNextInput = true
    }

    func clear() {
        display = "0"
        currentValue = 0
        pendingOperation = nil
        pendingValue = 0
        clearOnNextInput = false
    }

    func invertSign() {
        currentValue = -currentValue
        display = format(currentValue)
    }

    func percent() {
        currentValue /= 100
        display = format(currentValue)
    }
}

struct Key {
    let label: String
    let style: String
    let action: Action
}

func digit(_ value: String, _ style: String = keyStyle) -> Key {
    Key(label: value, style: style) { $0.inputDigit(value) }
}

func operatorKey(_ label: String, _ next: Operation) -> Key {
    Key(label: label, style: operatorStyle) {
        $0.setOperation(next)
    }
}

let keys: [Key] = [
    Key(label: "C", style: keyStyle) { $0.clear() },
    Key(label: "+/-", style: keyStyle) { $0.invertSign() },
    Key(label: "%", style: keyStyle) { $0.percent() },
    operatorKey("÷", .divide),
    digit("7"),
    digit("8"),
    digit("9"),
    operatorKey("×", .multiply),
    digit("4"),
    digit("5"),
    digit("6"),
    operatorKey("-", .subtract),
    digit("1"),
    digit("2"),
    digit("3"),
    operatorKey("+", .add),
    digit("0", zeroStyle),
    digit("."),
    Key(label: "=", style: operatorStyle) { $0.calculate() },
]

func button(_ calc: Calculator, _ key: Key) -> Dom {
    Dom.div()
        .withCss(key.style)
        .withChild(Dom.pWithText(key.label))
        .withCallback(
            .hover(.mouseUp),
            data: calc,
            callback: { data, _ in
                key.action(data)
                return .refreshDom
            })
}

func layout(
    _ data: Calculator,
    _ info: LayoutCallbackInfo
) -> Dom {
    let display = Dom.div()
        .withCss(displayStyle)
        .withChild(Dom.pWithText(data.display))

    let buttons = Dom.div()
        .withCss(buttonsStyle)
        .withChildren(keys.map { button(data, $0) })

    return Dom.div()
        .withCss(calcStyle)
        .withChild(display)
        .withChild(buttons)
}

let app = App(Calculator(), AppConfig())
let window = WindowCreateOptions(layout)
app.run(window)
