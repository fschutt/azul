#include "azul17.hpp"
#include <charconv>
#include <cmath>
#include <cstdlib>
#include <string>
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

enum class Operation { None, Add, Subtract, Multiply, Divide };

enum class EventType {
    Digit, Op, Equals, Clear, Invert, Percent
};

static std::string shortest(double value) {
    char buffer[32];
    char* end = buffer + sizeof(buffer);
    auto result = std::to_chars(buffer, end, value);
    return std::string(buffer, result.ptr);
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
    std::string_view label;
    EventType type;
    char digit;
    Operation op;
    std::string_view style;
};

static constexpr auto CALC_STYLE =
    "height:100%;display:flex;flex-direction:column;"
    "font-family:sans-serif;"sv;
static constexpr auto DISPLAY_STYLE =
    "background-color:#2d2d2d;color:white;font-size:48px;"
    "text-align:right;padding:20px;display:flex;"
    "align-items:center;justify-content:flex-end;"
    "min-height:80px;"sv;
static constexpr auto BUTTONS_STYLE =
    "flex-grow:1;display:grid;"
    "grid-template-columns:1fr 1fr 1fr 1fr;"
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;"
    "background-color:#666666;"sv;
static constexpr auto BTN_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    "display:flex;align-items:center;justify-content:center;"sv;
static constexpr auto OP_STYLE =
    "background-color:#ff9f0a;color:white;font-size:24px;"
    "display:flex;align-items:center;justify-content:center;"sv;
static constexpr auto ZERO_STYLE =
    "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    "display:flex;align-items:center;"
    "justify-content:flex-start;"
    "padding-left:28px;grid-column:span 2;"sv;

static constexpr Key KEYS[] = {
    {"C"sv, EventType::Clear, 0, Operation::None, BTN_STYLE},
    {"+/-"sv, EventType::Invert, 0, Operation::None, BTN_STYLE},
    {"%"sv, EventType::Percent, 0, Operation::None, BTN_STYLE},
    {"÷"sv, EventType::Op, 0, Operation::Divide, OP_STYLE},
    {"7"sv, EventType::Digit, '7', Operation::None, BTN_STYLE},
    {"8"sv, EventType::Digit, '8', Operation::None, BTN_STYLE},
    {"9"sv, EventType::Digit, '9', Operation::None, BTN_STYLE},
    {"×"sv, EventType::Op, 0, Operation::Multiply, OP_STYLE},
    {"4"sv, EventType::Digit, '4', Operation::None, BTN_STYLE},
    {"5"sv, EventType::Digit, '5', Operation::None, BTN_STYLE},
    {"6"sv, EventType::Digit, '6', Operation::None, BTN_STYLE},
    {"-"sv, EventType::Op, 0, Operation::Subtract, OP_STYLE},
    {"1"sv, EventType::Digit, '1', Operation::None, BTN_STYLE},
    {"2"sv, EventType::Digit, '2', Operation::None, BTN_STYLE},
    {"3"sv, EventType::Digit, '3', Operation::None, BTN_STYLE},
    {"+"sv, EventType::Op, 0, Operation::Add, OP_STYLE},
    {"0"sv, EventType::Digit, '0', Operation::None, ZERO_STYLE},
    {"."sv, EventType::Digit, '.', Operation::None, BTN_STYLE},
    {"="sv, EventType::Equals, 0, Operation::None, OP_STYLE},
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
    RefAny press = RefAny::create(ButtonData{
        std::move(calc),
        key.type,
        key.digit,
        key.op,
    });
    return Dom::create_div()
        .with_css(key.style)
        .with_child(Dom::create_p_with_text(key.label))
        .with_callback(
            EventFilter::hover(HoverEventFilter::MouseUp),
            std::move(press),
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
