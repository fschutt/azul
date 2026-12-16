#include "azul03.hpp"
#include <cmath>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <string>

using namespace azul;

enum Operation {
    OP_NONE,
    OP_ADD,
    OP_SUBTRACT,
    OP_MULTIPLY,
    OP_DIVIDE
};

enum EventType {
    EVENT_DIGIT,
    EVENT_OP,
    EVENT_EQUALS,
    EVENT_CLEAR,
    EVENT_INVERT,
    EVENT_PERCENT
};

static std::string format(const char* pattern, ...) {
    char text[64];
    va_list args;
    va_start(args, pattern);
    std::vsnprintf(text, sizeof(text), pattern, args);
    va_end(args);
    return text;
}

static std::string shortest(double value) {
    std::string text;
    for (int digits = 15; digits <= 17; ++digits) {
        text = format("%.*g", digits, value);
        if (std::strtod(text.c_str(), 0) == value) break;
    }
    return text;
}

static std::string number_text(double value) {
    if (value == 0.0) return "0";
    if (std::fabs(value) < 1e15 && value == std::floor(value))
        return format("%.0f", value);
    return shortest(value);
}

struct Calculator {
    std::string display;
    double current_value;
    Operation pending_op;
    double pending_value;
    bool clear_next;

    Calculator()
        : display("0"),
          current_value(0.0),
          pending_op(OP_NONE),
          pending_value(0.0),
          clear_next(false) {}

    void input_digit(char digit) {
        if (clear_next) {
            display.clear();
            clear_next = false;
        }
        bool has_point = display.find('.') != std::string::npos;
        if (display == "0" && digit != '.')
            display.assign(1, digit);
        else if (digit != '.' || !has_point)
            display += digit;
        current_value = std::strtod(display.c_str(), 0);
    }

    void set_operation(Operation op) {
        calculate();
        pending_op = op;
        pending_value = current_value;
        clear_next = true;
    }

    void calculate() {
        double result = 0.0;
        switch (pending_op) {
            case OP_NONE:
                return;
            case OP_ADD:
                result = pending_value + current_value;
                break;
            case OP_SUBTRACT:
                result = pending_value - current_value;
                break;
            case OP_MULTIPLY:
                result = pending_value * current_value;
                break;
            case OP_DIVIDE:
                if (current_value == 0.0) {
                    display = "Error";
                    pending_op = OP_NONE;
                    clear_next = true;
                    return;
                }
                result = pending_value / current_value;
                break;
        }
        current_value = result;
        display = number_text(result);
        pending_op = OP_NONE;
        clear_next = true;
    }

    void clear() {
        *this = Calculator();
    }

    void invert_sign() {
        current_value = -current_value;
        display = number_text(current_value);
    }

    void percent() {
        current_value /= 100.0;
        display = shortest(current_value);
    }
};

AZ_REFLECT(Calculator)

struct ButtonData {
    RefAny calc;
    EventType type;
    char digit;
    Operation op;
};

AZ_REFLECT(ButtonData)

struct Key {
    const char* label;
    EventType type;
    char digit;
    Operation op;
    const char* style;
};

template <class T, size_t N>
static size_t count(const T (&)[N]) {
    return N;
}

static const char* const CALC_STYLE =
    "height:100%;display:flex;flex-direction:column;"
    "font-family:sans-serif;";
static const char* const DISPLAY_STYLE =
    "background-color:#2d2d2d;color:white;font-size:48px;"
    "text-align:right;padding:20px;display:flex;"
    "align-items:center;justify-content:flex-end;"
    "min-height:80px;";
static const char* const BUTTONS_STYLE =
    "flex-grow:1;display:grid;"
    "grid-template-columns:1fr 1fr 1fr 1fr;"
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;"
    "background-color:#666666;";
static const char* const BTN_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    "display:flex;align-items:center;justify-content:center;";
static const char* const OP_STYLE =
    "background-color:#ff9f0a;color:white;font-size:24px;"
    "display:flex;align-items:center;justify-content:center;";
static const char* const ZERO_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    "display:flex;align-items:center;"
    "justify-content:flex-start;"
    "padding-left:28px;grid-column:span 2;";

static const Key KEYS[] = {
    {"C", EVENT_CLEAR, 0, OP_NONE, BTN_STYLE},
    {"+/-", EVENT_INVERT, 0, OP_NONE, BTN_STYLE},
    {"%", EVENT_PERCENT, 0, OP_NONE, BTN_STYLE},
    {"÷", EVENT_OP, 0, OP_DIVIDE, OP_STYLE},
    {"7", EVENT_DIGIT, '7', OP_NONE, BTN_STYLE},
    {"8", EVENT_DIGIT, '8', OP_NONE, BTN_STYLE},
    {"9", EVENT_DIGIT, '9', OP_NONE, BTN_STYLE},
    {"×", EVENT_OP, 0, OP_MULTIPLY, OP_STYLE},
    {"4", EVENT_DIGIT, '4', OP_NONE, BTN_STYLE},
    {"5", EVENT_DIGIT, '5', OP_NONE, BTN_STYLE},
    {"6", EVENT_DIGIT, '6', OP_NONE, BTN_STYLE},
    {"-", EVENT_OP, 0, OP_SUBTRACT, OP_STYLE},
    {"1", EVENT_DIGIT, '1', OP_NONE, BTN_STYLE},
    {"2", EVENT_DIGIT, '2', OP_NONE, BTN_STYLE},
    {"3", EVENT_DIGIT, '3', OP_NONE, BTN_STYLE},
    {"+", EVENT_OP, 0, OP_ADD, OP_STYLE},
    {"0", EVENT_DIGIT, '0', OP_NONE, ZERO_STYLE},
    {".", EVENT_DIGIT, '.', OP_NONE, BTN_STYLE},
    {"=", EVENT_EQUALS, 0, OP_NONE, OP_STYLE},
};

ffi::Update on_click(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    const ButtonData* press =
        ButtonData_downcast_ref(data_wrapper);
    if (!press) return Update::DoNothing;

    RefAny calc_wrapper = press->calc.clone();
    Calculator* calc = Calculator_downcast_mut(calc_wrapper);
    if (!calc) return Update::DoNothing;

    switch (press->type) {
        case EVENT_DIGIT:
            calc->input_digit(press->digit);
            break;
        case EVENT_OP:
            calc->set_operation(press->op);
            break;
        case EVENT_EQUALS:
            calc->calculate();
            break;
        case EVENT_CLEAR:
            calc->clear();
            break;
        case EVENT_INVERT:
            calc->invert_sign();
            break;
        case EVENT_PERCENT:
            calc->percent();
            break;
    }
    return Update::RefreshDom;
}

static Dom button(RefAny calc, const Key& key) {
    ButtonData press = {calc, key.type, key.digit, key.op};
    return Dom::create_div()
        .with_css(String(key.style))
        .with_child(Dom::create_p_with_text(String(key.label)))
        .with_callback(
            EventFilter::hover(HoverEventFilter::MouseUp),
            ButtonData_upcast(press),
            on_click);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    const Calculator* calc =
        Calculator_downcast_ref(data_wrapper);
    if (!calc) return Dom::create_body().release();

    Dom display = Dom::create_div()
        .with_css(String(DISPLAY_STYLE))
        .with_child(Dom::create_p_with_text(
            String(calc->display.c_str())));

    Dom buttons = Dom::create_div()
        .with_css(String(BUTTONS_STYLE));
    for (size_t i = 0; i < count(KEYS); ++i) {
        RefAny calc_ref = data_wrapper.clone();
        buttons.add_child(button(calc_ref, KEYS[i]));
    }

    return Dom::create_div()
        .with_css(String(CALC_STYLE))
        .with_child(display)
        .with_child(buttons)
        .release();
}

int main() {
    RefAny data = Calculator_upcast(Calculator());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
