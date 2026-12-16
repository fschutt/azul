using System;
using System.Globalization;
using Azul;

const string CalcStyle =
    "height:100%;display:flex;flex-direction:column;" +
    "font-family:sans-serif;";
const string DisplayStyle =
    "background-color:#2d2d2d;color:white;font-size:48px;" +
    "text-align:right;padding:20px;display:flex;" +
    "align-items:center;justify-content:flex-end;" +
    "min-height:80px;";
const string ButtonsStyle =
    "flex-grow:1;display:grid;" +
    "grid-template-columns:1fr 1fr 1fr 1fr;" +
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" +
    "background-color:#666666;";
const string KeyStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;justify-content:center;";
const string OperatorStyle =
    "background-color:#ff9f0a;color:white;font-size:24px;" +
    "display:flex;align-items:center;justify-content:center;";
const string ZeroStyle =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;" +
    "display:flex;align-items:center;" +
    "justify-content:flex-start;" +
    "padding-left:28px;grid-column:span 2;";

var calc = new Calculator();
using var app = App.Create(calc, AppConfig.Create());
app.Run(WindowCreateOptions.Create<Calculator>(Layout));

static Key Digit(string digit, string style = KeyStyle) =>
    new(digit, style, c => c.InputDigit(digit));

static Key Operator(string label, Operation operation) =>
    new(label, OperatorStyle, c => c.SetOperation(operation));

static Dom KeyButton(Calculator data, Key key) =>
    Dom.CreateDiv()
        .WithCss(key.Style)
        .WithChild(Dom.CreatePWithText(key.Label))
        .WithCallback(
            EventFilterHelpers.Hover(HoverEventFilter.MouseUp),
            data,
            (calc, info) =>
            {
                key.Action(calc);
                return Update.RefreshDom;
            });

static Dom Layout(Calculator data, LayoutCallbackInfo info)
{
    var display = Dom.CreateDiv()
        .WithCss(DisplayStyle)
        .WithChild(Dom.CreatePWithText(data.Display));

    Key[] keys =
    [
        new("C", KeyStyle, c => c.Clear()),
        new("+/-", KeyStyle, c => c.InvertSign()),
        new("%", KeyStyle, c => c.Percent()),
        Operator("÷", Operation.Divide),
        Digit("7"),
        Digit("8"),
        Digit("9"),
        Operator("×", Operation.Multiply),
        Digit("4"),
        Digit("5"),
        Digit("6"),
        Operator("-", Operation.Subtract),
        Digit("1"),
        Digit("2"),
        Digit("3"),
        Operator("+", Operation.Add),
        Digit("0", ZeroStyle),
        Digit("."),
        new("=", OperatorStyle, c => c.Calculate()),
    ];

    var buttons = Dom.CreateDiv().WithCss(ButtonsStyle);
    foreach (var key in keys)
    {
        buttons.AddChild(KeyButton(data, key));
    }

    return Dom.CreateDiv()
        .WithCss(CalcStyle)
        .WithChild(display)
        .WithChild(buttons);
}

record Key(
    string Label,
    string Style,
    Action<Calculator> Action);

enum Operation
{
    None,
    Add,
    Subtract,
    Multiply,
    Divide,
}

class Calculator
{
    double _currentValue;
    double _pendingValue;
    Operation _pending;
    bool _clearOnNextInput;

    public string Display { get; private set; } = "0";

    public void InputDigit(string digit)
    {
        if (_clearOnNextInput)
        {
            Display = "";
            _clearOnNextInput = false;
        }
        if (Display == "0" && digit != ".")
        {
            Display = digit;
        }
        else if (digit != "." || !Display.Contains('.'))
        {
            Display += digit;
        }
        double.TryParse(
            Display,
            CultureInfo.InvariantCulture,
            out _currentValue);
    }

    public void SetOperation(Operation operation)
    {
        Calculate();
        _pending = operation;
        _pendingValue = _currentValue;
        _clearOnNextInput = true;
    }

    public void Calculate()
    {
        if (_pending == Operation.None)
        {
            return;
        }
        if (_pending == Operation.Divide && _currentValue == 0)
        {
            Display = "Error";
            _pending = Operation.None;
            _clearOnNextInput = true;
            return;
        }
        _currentValue = _pending switch
        {
            Operation.Add => _pendingValue + _currentValue,
            Operation.Subtract => _pendingValue - _currentValue,
            Operation.Multiply => _pendingValue * _currentValue,
            _ => _pendingValue / _currentValue,
        };
        Display = Format(_currentValue);
        _pending = Operation.None;
        _clearOnNextInput = true;
    }

    public void Clear()
    {
        Display = "0";
        _currentValue = 0;
        _pending = Operation.None;
        _clearOnNextInput = false;
    }

    public void InvertSign()
    {
        _currentValue = -_currentValue;
        Display = Format(_currentValue);
    }

    public void Percent()
    {
        _currentValue /= 100;
        Display = Format(_currentValue);
    }

    static string Format(double value)
    {
        var culture = CultureInfo.InvariantCulture;
        var whole = Math.Truncate(value) == value;
        if (whole && Math.Abs(value) < 1e15)
        {
            return ((long)value).ToString(culture);
        }
        return value.ToString(culture);
    }
}
