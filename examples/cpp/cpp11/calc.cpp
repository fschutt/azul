#include "azul11.hpp"
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <string>

using namespace azul;

enum class Operation { None, Add, Subtract, Multiply, Divide };

enum class EventType {
    Digit, Op, Equals, Clear, Invert, Percent
};

static std::string shortest(double value) {
    char out[32];
    for (int digits = 15; digits <= 17; ++digits) {
        std::snprintf(out, sizeof(out), "%.*g", digits, value);
        if (std::strtod(out, nullptr) == value) break;
    }
    return std::string(out);
}

static std::string number_text(double value) {
    if (std::fabs(value) < 1e15 && value == std::trunc(value))
        return std::to_string(static_cast<long long>(value));
    return shortest(value);
}

struct Calculator {
    std::string display = "0";
    double current_value = 0.0;
    Operation pending_op = Operation::None;
    double pending_value = 0.0;
    bool clear_next = false;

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
        current_value = std::strtod(display.c_str(), nullptr);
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
            case Operation::None:
                return;
            case Operation::Add:
                result = pending_value + current_value;
                break;
            case Operation::Subtract:
                result = pending_value - current_value;
                break;
            case Operation::Multiply:
                result = pending_value * current_value;
                break;
            case Operation::Divide:
                if (current_value == 0.0) {
                    display = "Error";
                    pending_op = Operation::None;
                    clear_next = true;
                    return;
                }
                result = pending_value / current_value;
                break;
        }
        current_value = result;
        display = number_text(result);
        pending_op = Operation::None;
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

struct ButtonData {
    RefAny calc;
    EventType type;
    char digit;
    Operation op;
};

struct Key {
    const char* label;
    EventType type;
    char digit;
    Operation op;
    const char* style;
};

static constexpr const char* CALC_STYLE =
    "height:100%;display:flex;flex-direction:column;"
    "font-family:sans-serif;";
static constexpr const char* DISPLAY_STYLE =
    "background-color:#2d2d2d;color:white;font-size:48px;"
    "text-align:right;padding:20px;display:flex;"
    "align-items:center;justify-content:flex-end;"
    "min-height:80px;";
static constexpr const char* BUTTONS_STYLE =
    "flex-grow:1;display:grid;"
    "grid-template-columns:1fr 1fr 1fr 1fr;"
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;"
    "background-color:#666666;";
static constexpr const char* BTN_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    "display:flex;align-items:center;justify-content:center;";
static constexpr const char* OP_STYLE =
    "background-color:#ff9f0a;color:white;font-size:24px;"
    "display:flex;align-items:center;justify-content:center;";
static constexpr const char* ZERO_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    "display:flex;align-items:center;"
    "justify-content:flex-start;"
    "padding-left:28px;grid-column:span 2;";

static const Key KEYS[] = {
    {"C", EventType::Clear, 0, Operation::None, BTN_STYLE},
    {"+/-", EventType::Invert, 0, Operation::None, BTN_STYLE},
    {"%", EventType::Percent, 0, Operation::None, BTN_STYLE},
    {"÷", EventType::Op, 0, Operation::Divide, OP_STYLE},
    {"7", EventType::Digit, '7', Operation::None, BTN_STYLE},
    {"8", EventType::Digit, '8', Operation::None, BTN_STYLE},
    {"9", EventType::Digit, '9', Operation::None, BTN_STYLE},
    {"×", EventType::Op, 0, Operation::Multiply, OP_STYLE},
    {"4", EventType::Digit, '4', Operation::None, BTN_STYLE},
    {"5", EventType::Digit, '5', Operation::None, BTN_STYLE},
    {"6", EventType::Digit, '6', Operation::None, BTN_STYLE},
    {"-", EventType::Op, 0, Operation::Subtract, OP_STYLE},
    {"1", EventType::Digit, '1', Operation::None, BTN_STYLE},
    {"2", EventType::Digit, '2', Operation::None, BTN_STYLE},
    {"3", EventType::Digit, '3', Operation::None, BTN_STYLE},
    {"+", EventType::Op, 0, Operation::Add, OP_STYLE},
    {"0", EventType::Digit, '0', Operation::None, ZERO_STYLE},
    {".", EventType::Digit, '.', Operation::None, BTN_STYLE},
    {"=", EventType::Equals, 0, Operation::None, OP_STYLE},
};

ffi::Update on_click(ffi::RefAny data, ffi::CallbackInfo) {
    RefAny data_wrapper(data);
    auto* press = data_wrapper.downcast_ref<ButtonData>();
    if (!press) return Update::DoNothing;

    RefAny calc_wrapper = press->calc.clone();
    auto* calc = calc_wrapper.downcast_mut<Calculator>();
    if (!calc) return Update::DoNothing;

    switch (press->type) {
        case EventType::Digit:
            calc->input_digit(press->digit);
            break;
        case EventType::Op:
            calc->set_operation(press->op);
            break;
        case EventType::Equals:
            calc->calculate();
            break;
        case EventType::Clear:
            calc->clear();
            break;
        case EventType::Invert:
            calc->invert_sign();
            break;
        case EventType::Percent:
            calc->percent();
            break;
    }
    return Update::RefreshDom;
}

static Dom button(RefAny calc, const Key& key) {
    ButtonData press = {
        std::move(calc),
        key.type,
        key.digit,
        key.op,
    };
    return Dom::create_div()
        .with_css(key.style)
        .with_child(Dom::create_p_with_text(key.label))
        .with_callback(
            EventFilter::hover(HoverEventFilter::MouseUp),
            RefAny::create(std::move(press)),
            on_click);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    auto* calc = data_wrapper.downcast_ref<Calculator>();
    if (!calc) return Dom::create_body();

    Dom display = Dom::create_div()
        .with_css(DISPLAY_STYLE)
        .with_child(Dom::create_p_with_text(calc->display));

    Dom buttons = Dom::create_div().with_css(BUTTONS_STYLE);
    for (const Key& key : KEYS)
        buttons.add_child(button(data_wrapper.clone(), key));

    return Dom::create_div()
        .with_css(CALC_STYLE)
        .with_child(std::move(display))
        .with_child(std::move(buttons));
}

int main() {
    RefAny data = RefAny::create(Calculator());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
