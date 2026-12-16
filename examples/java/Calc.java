package com.azul;

public class Calc {
    private static final String CALC_STYLE =
        "height:100%;display:flex;flex-direction:column;"
        + "font-family:sans-serif;";
    private static final String DISPLAY_STYLE =
        "background-color:#2d2d2d;color:white;font-size:48px;"
        + "text-align:right;padding:20px;display:flex;"
        + "align-items:center;justify-content:flex-end;"
        + "min-height:80px;";
    private static final String BUTTONS_STYLE =
        "flex-grow:1;display:grid;"
        + "grid-template-columns:1fr 1fr 1fr 1fr;"
        + "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;"
        + "background-color:#666666;";
    private static final String BTN_STYLE =
        "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
        + "display:flex;align-items:center;"
        + "justify-content:center;";
    private static final String OP_STYLE =
        "background-color:#ff9f0a;color:white;font-size:24px;"
        + "display:flex;align-items:center;"
        + "justify-content:center;";
    private static final String ZERO_STYLE =
        "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
        + "display:flex;align-items:center;"
        + "justify-content:flex-start;padding-left:28px;"
        + "grid-column:span 2;";

    enum Operation { ADD, SUBTRACT, MULTIPLY, DIVIDE }

    static class Calculator {
        String display = "0";
        double currentValue = 0.0;
        Operation pendingOperation = null;
        double pendingValue = 0.0;
        boolean clearOnNextInput = false;

        void inputDigit(String digit) {
            if (clearOnNextInput) {
                display = "";
                clearOnNextInput = false;
            }
            boolean dot = digit.equals(".");
            if (display.equals("0") && !dot) {
                display = digit;
            } else if (!dot || !display.contains(".")) {
                display += digit;
            }
            currentValue = display.isEmpty()
                ? 0.0
                : Double.parseDouble(display);
        }

        void setOperation(Operation operation) {
            calculate();
            pendingOperation = operation;
            pendingValue = currentValue;
            clearOnNextInput = true;
        }

        void calculate() {
            if (pendingOperation == null) {
                return;
            }
            if (pendingOperation == Operation.DIVIDE
                    && currentValue == 0) {
                display = "Error";
                pendingOperation = null;
                clearOnNextInput = true;
                return;
            }
            currentValue = apply(pendingOperation);
            display = show(currentValue);
            pendingOperation = null;
            clearOnNextInput = true;
        }

        private double apply(Operation operation) {
            switch (operation) {
                case ADD:
                    return pendingValue + currentValue;
                case SUBTRACT:
                    return pendingValue - currentValue;
                case MULTIPLY:
                    return pendingValue * currentValue;
                default:
                    return pendingValue / currentValue;
            }
        }

        void clear() {
            display = "0";
            currentValue = 0.0;
            pendingOperation = null;
            pendingValue = 0.0;
            clearOnNextInput = false;
        }

        void invertSign() {
            currentValue = -currentValue;
            display = show(currentValue);
        }

        void percent() {
            currentValue /= 100.0;
            display = String.valueOf(currentValue);
        }

        private static String show(double value) {
            boolean whole = value % 1 == 0;
            if (whole && Math.abs(value) < 1e15) {
                return String.valueOf((long) value);
            }
            return String.valueOf(value);
        }
    }

    public static void main(String[] args) {
        var calc = new Calculator();
        var app = App.create(calc, Calc::layout);
        try (app) {
            app.run(WindowCreateOptions.create());
        }
    }

    private static Dom key(
            Calculator calc,
            String label,
            String style,
            Runnable action) {
        var mouseUp = EventFilterHelpers.hover(
            HoverEventFilter.MouseUp.value);
        return Dom.createDiv()
            .withCss(style)
            .withChild(Dom.createPWithText(label))
            .withCallback(mouseUp, calc, (data, info) -> {
                action.run();
                return Update.RefreshDom;
            });
    }

    private static Dom plain(
            Calculator calc,
            String label,
            Runnable action) {
        return key(calc, label, BTN_STYLE, action);
    }

    private static Dom accent(
            Calculator calc,
            String label,
            Runnable action) {
        return key(calc, label, OP_STYLE, action);
    }

    private static Dom digit(Calculator calc, String digit) {
        return plain(calc, digit, () -> calc.inputDigit(digit));
    }

    private static Dom zero(Calculator calc) {
        return key(
            calc, "0", ZERO_STYLE, () -> calc.inputDigit("0"));
    }

    private static Dom operation(
            Calculator calc,
            String label,
            Operation op) {
        return accent(calc, label, () -> calc.setOperation(op));
    }

    static Dom layout(
            Calculator data,
            LayoutCallbackInfo info) {
        var display = Dom.createDiv()
            .withCss(DISPLAY_STYLE)
            .withChild(Dom.createPWithText(data.display));

        var buttons = Dom.createDiv()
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
            .withChild(accent(data, "=", data::calculate));

        return Dom.createDiv()
            .withCss(CALC_STYLE)
            .withChild(display)
            .withChild(buttons);
    }
}
