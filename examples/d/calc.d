import azul;
import std.algorithm : canFind;
import std.conv : to;
import std.exception : ifThrown;
import std.format : format;
import std.math : abs, floor;
import std.typecons : Nullable;

enum calcStyle =
    "height:100%;display:flex;flex-direction:column;" ~
    "font-family:sans-serif;";
enum displayStyle =
    "background-color:#2d2d2d;color:white;font-size:48px;" ~
    "text-align:right;padding:20px;display:flex;" ~
    "align-items:center;justify-content:flex-end;" ~
    "min-height:80px;";
enum buttonsStyle =
    "flex-grow:1;display:grid;" ~
    "grid-template-columns:1fr 1fr 1fr 1fr;" ~
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" ~
    "background-color:#666666;";
enum plainStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" ~
    "display:flex;align-items:center;justify-content:center;";
enum opStyle =
    "background-color:#ff9f0a;color:white;font-size:24px;" ~
    "display:flex;align-items:center;justify-content:center;";
enum zeroStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" ~
    "display:flex;align-items:center;" ~
    "justify-content:flex-start;padding-left:28px;" ~
    "grid-column:span 2;";

struct Key
{
    string label;
    string kind;
    string value;
    string style;
}

enum keys = [
    Key("C", "clear", "", plainStyle),
    Key("+/-", "invert", "", plainStyle),
    Key("%", "percent", "", plainStyle),
    Key("÷", "operation", "divide", opStyle),
    Key("7", "digit", "7", plainStyle),
    Key("8", "digit", "8", plainStyle),
    Key("9", "digit", "9", plainStyle),
    Key("×", "operation", "multiply", opStyle),
    Key("4", "digit", "4", plainStyle),
    Key("5", "digit", "5", plainStyle),
    Key("6", "digit", "6", plainStyle),
    Key("-", "operation", "subtract", opStyle),
    Key("1", "digit", "1", plainStyle),
    Key("2", "digit", "2", plainStyle),
    Key("3", "digit", "3", plainStyle),
    Key("+", "operation", "add", opStyle),
    Key("0", "digit", "0", zeroStyle),
    Key(".", "digit", ".", plainStyle),
    Key("=", "equals", "", opStyle),
];

enum Operation
{
    add,
    subtract,
    multiply,
    divide,
}

struct Pending
{
    Operation operation;
    double value;
}

double compute(Operation operation, double left, double right)
{
    final switch (operation)
    {
        case Operation.add:
            return left + right;
        case Operation.subtract:
            return left - right;
        case Operation.multiply:
            return left * right;
        case Operation.divide:
            return left / right;
    }
}

string formatNumber(double value)
{
    if (value == floor(value) && abs(value) < 1e15)
        return (cast(long) value).to!string;
    return format("%.15g", value);
}

final class Calculator
{
    string display = "0";
    double currentValue = 0.0;
    Nullable!Pending pending;
    bool clearOnNextInput;

    void press(string kind, string value)
    {
        switch (kind)
        {
            case "digit":
                inputDigit(value);
                break;
            case "operation":
                setOperation(value.to!Operation);
                break;
            case "equals":
                calculate();
                break;
            case "clear":
                clear();
                break;
            case "invert":
                invertSign();
                break;
            case "percent":
                percent();
                break;
            default:
                break;
        }
    }

    void inputDigit(string digit)
    {
        if (clearOnNextInput)
        {
            display = "";
            clearOnNextInput = false;
        }
        if (display == "0" && digit != ".")
            display = digit;
        else if (digit != "." || !display.canFind('.'))
            display ~= digit;
        currentValue = display.to!double.ifThrown(0.0);
    }

    void setOperation(Operation operation)
    {
        calculate();
        pending = Pending(operation, currentValue);
        clearOnNextInput = true;
    }

    void calculate()
    {
        if (pending.isNull)
            return;
        auto operation = pending.get.operation;
        auto left = pending.get.value;
        pending.nullify();
        if (operation == Operation.divide && currentValue == 0)
        {
            display = "Error";
            clearOnNextInput = true;
            return;
        }
        currentValue = compute(operation, left, currentValue);
        display = formatNumber(currentValue);
        clearOnNextInput = true;
    }

    void clear()
    {
        display = "0";
        currentValue = 0.0;
        pending.nullify();
        clearOnNextInput = false;
    }

    void invertSign()
    {
        currentValue = -currentValue;
        display = formatNumber(currentValue);
    }

    void percent()
    {
        currentValue /= 100.0;
        display = formatNumber(currentValue);
    }
}

alias Callback = Update function(Calculator, CallbackInfo);

Update onPress(string kind, string value)(
    Calculator calc, CallbackInfo info)
{
    calc.press(kind, value);
    return Update.refreshDom;
}

Dom button(
    Calculator calc,
    string label,
    string style,
    Callback callback)
{
    return Dom.div()
        .withCss(style)
        .withChild(Dom.pWithText(label))
        .withCallback(
            EventFilter.hover(HoverEventFilter.mouseUp),
            calc,
            callback);
}

Dom layout(Calculator calc, LayoutCallbackInfo info)
{
    auto display = Dom.div()
        .withCss(displayStyle)
        .withChild(Dom.pWithText(calc.display));

    auto buttons = Dom.div().withCss(buttonsStyle);
    static foreach (key; keys)
        buttons.addChild(button(
            calc,
            key.label,
            key.style,
            &onPress!(key.kind, key.value)));

    return Dom.div()
        .withCss(calcStyle)
        .withChild(display)
        .withChild(buttons);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    window.windowState.title = "Calculator - CSS Grid Demo";
    window.windowState.size.dimensions = LogicalSize(320, 480);
    auto app = App(new Calculator, AppConfig());
    app.run(window);
}
