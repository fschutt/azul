#include "azul.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>

typedef enum {
    OP_NONE,
    OP_ADD,
    OP_SUBTRACT,
    OP_MULTIPLY,
    OP_DIVIDE
} Operation;

typedef struct {
    char display[64];
    double current_value;
    Operation pending_operation;
    double pending_value;
    int clear_on_next_input;
} Calculator;

void Calculator_destructor(void* c) { }
AZ_REFLECT(Calculator, Calculator_destructor);

typedef enum {
    EVT_DIGIT,
    EVT_OPERATION,
    EVT_EQUALS,
    EVT_CLEAR,
    EVT_INVERT,
    EVT_PERCENT
} EventType;

typedef struct {
    AzRefAny calc;
    EventType event_type;
    char digit;
    Operation operation;
} ButtonData;

void ButtonData_destructor(void* b_ptr) {
    ButtonData* b = (ButtonData*)b_ptr;
    AzRefAny_delete(&b->calc);
}
AZ_REFLECT(ButtonData, ButtonData_destructor);

typedef struct {
    const char* label;
    EventType event;
    char digit;
    Operation operation;
    const char* style;
} Key;

static const char CALC_STYLE[] =
    "height:100%;"
    "display:flex;"
    "flex-direction:column;"
    "font-family:sans-serif;"
    "background:linear-gradient(to bottom, #3a3a3c, #1c1c1e);"
    "padding:14px;"
    "user-select:none;";

static const char DISPLAY_STYLE[] =
    "background:linear-gradient(to bottom, #1a1a1c, #2a2a2e);"
    "color:white;"
    "font-size:48px;"
    "text-align:right;"
    "padding:20px;"
    "display:flex;"
    "align-items:center;"
    "justify-content:flex-end;"
    "min-height:80px;"
    "border-radius:10px;"
    "box-shadow:inset 0px 2px 4px rgba(0,0,0,0.6);"
    "margin-bottom:12px;"
    "user-select:none;";

static const char BUTTONS_STYLE[] =
    "flex-grow:1;"
    "display:grid;"
    "grid-template-columns:1fr 1fr 1fr 1fr;"
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;"
    "gap:8px;";

static const char BTN_STYLE[] =
    "background:linear-gradient(to bottom, #fdfdff, #b8b8bf);"
    "color:#1d1d1f;"
    "font-size:28px;"
    "font-weight:500;"
    "display:flex;"
    "align-items:center;"
    "justify-content:center;"
    "border-radius:14px;"
    "border:1px solid #8a8a90;"
    "box-shadow:0px 2px 3px rgba(0,0,0,0.45);"
    "cursor:pointer;"
    "user-select:none;";

static const char FN_STYLE[] =
    "background:linear-gradient(to bottom, #c8c8ce, #8a8a90);"
    "color:#1d1d1f;"
    "font-size:28px;"
    "font-weight:500;"
    "display:flex;"
    "align-items:center;"
    "justify-content:center;"
    "border-radius:14px;"
    "border:1px solid #5a5a60;"
    "box-shadow:0px 2px 3px rgba(0,0,0,0.45);"
    "cursor:pointer;"
    "user-select:none;";

static const char OP_STYLE[] =
    "background:linear-gradient(to bottom, #ffc050, #ff6a00);"
    "color:white;"
    "font-size:32px;"
    "font-weight:bold;"
    "display:flex;"
    "align-items:center;"
    "justify-content:center;"
    "border-radius:14px;"
    "border:1px solid #d06600;"
    "box-shadow:0px 2px 3px rgba(0,0,0,0.45);"
    "cursor:pointer;"
    "user-select:none;";

static const char EQ_STYLE[] =
    "background:linear-gradient(to bottom, "
    "system:accent, system:accent);"
    "color:system:accent-text;"
    "font-size:32px;"
    "font-weight:bold;"
    "display:flex;"
    "align-items:center;"
    "justify-content:center;"
    "border-radius:14px;"
    "border:1px solid rgba(0,0,0,0.3);"
    "box-shadow:0px 2px 3px rgba(0,0,0,0.45);"
    "cursor:pointer;"
    "user-select:none;";

static const char ZERO_STYLE[] =
    "background:linear-gradient(to bottom, #fdfdff, #b8b8bf);"
    "color:#1d1d1f;"
    "font-size:28px;"
    "font-weight:500;"
    "display:flex;"
    "align-items:center;"
    "justify-content:flex-start;"
    "padding-left:28px;"
    "grid-column:span 2;"
    "border-radius:14px;"
    "border:1px solid #8a8a90;"
    "box-shadow:0px 2px 3px rgba(0,0,0,0.45);"
    "cursor:pointer;"
    "user-select:none;";

static const Key KEYS[] = {
    { "C", EVT_CLEAR, 0, OP_NONE, FN_STYLE },
    { "+/-", EVT_INVERT, 0, OP_NONE, FN_STYLE },
    { "%", EVT_PERCENT, 0, OP_NONE, FN_STYLE },
    { "\xc3\xb7", EVT_OPERATION, 0, OP_DIVIDE, OP_STYLE },

    { "7", EVT_DIGIT, '7', OP_NONE, BTN_STYLE },
    { "8", EVT_DIGIT, '8', OP_NONE, BTN_STYLE },
    { "9", EVT_DIGIT, '9', OP_NONE, BTN_STYLE },
    { "\xc3\x97", EVT_OPERATION, 0, OP_MULTIPLY, OP_STYLE },

    { "4", EVT_DIGIT, '4', OP_NONE, BTN_STYLE },
    { "5", EVT_DIGIT, '5', OP_NONE, BTN_STYLE },
    { "6", EVT_DIGIT, '6', OP_NONE, BTN_STYLE },
    { "-", EVT_OPERATION, 0, OP_SUBTRACT, OP_STYLE },

    { "1", EVT_DIGIT, '1', OP_NONE, BTN_STYLE },
    { "2", EVT_DIGIT, '2', OP_NONE, BTN_STYLE },
    { "3", EVT_DIGIT, '3', OP_NONE, BTN_STYLE },
    { "+", EVT_OPERATION, 0, OP_ADD, OP_STYLE },

    { "0", EVT_DIGIT, '0', OP_NONE, ZERO_STYLE },
    { ".", EVT_DIGIT, '.', OP_NONE, BTN_STYLE },
    { "=", EVT_EQUALS, 0, OP_NONE, EQ_STYLE },
};

static AzString str(const char* s) {
    return AzString_copyFromBytes(
        (const uint8_t*)s,
        0,
        strlen(s));
}

void Calculator_init(Calculator* c) {
    strcpy(c->display, "0");
    c->current_value = 0.0;
    c->pending_operation = OP_NONE;
    c->pending_value = 0.0;
    c->clear_on_next_input = 0;
}

static void show_whole(Calculator* c, long long value) {
    snprintf(c->display, sizeof(c->display), "%lld", value);
}

static void show_number(Calculator* c, double value) {
    snprintf(c->display, sizeof(c->display), "%g", value);
}

void Calculator_calculate(Calculator* c) {
    if (c->pending_operation == OP_NONE) {
        return;
    }

    double left = c->pending_value;
    double right = c->current_value;
    double result = 0.0;
    switch (c->pending_operation) {
        case OP_ADD:
            result = left + right;
            break;
        case OP_SUBTRACT:
            result = left - right;
            break;
        case OP_MULTIPLY:
            result = left * right;
            break;
        case OP_DIVIDE:
            if (right == 0.0) {
                strcpy(c->display, "Error");
                c->pending_operation = OP_NONE;
                c->clear_on_next_input = 1;
                return;
            }
            result = left / right;
            break;
        default:
            break;
    }

    c->current_value = result;
    bool whole = fabs(result - floor(result)) < 0.0000001;
    if (whole && fabs(result) < 1e15) {
        show_whole(c, (long long)result);
    } else {
        show_number(c, result);
    }
    c->pending_operation = OP_NONE;
    c->clear_on_next_input = 1;
}

static void input_digit(Calculator* c, char digit) {
    if (c->clear_on_next_input) {
        c->display[0] = '\0';
        c->clear_on_next_input = 0;
    }
    bool is_zero = strcmp(c->display, "0") == 0;
    bool has_dot = strchr(c->display, '.') != NULL;
    if (is_zero && digit != '.') {
        c->display[0] = digit;
        c->display[1] = '\0';
    } else if (digit != '.' || !has_dot) {
        size_t len = strlen(c->display);
        if (len < 63) {
            c->display[len] = digit;
            c->display[len + 1] = '\0';
        }
    }
    c->current_value = atof(c->display);
}

AzUpdate on_button_click(AzRefAny data, AzCallbackInfo info) {
    ButtonDataRef bd = ButtonDataRef_create(&data);
    if (!ButtonData_downcastRef(&data, &bd)) {
        return AzUpdate_DoNothing;
    }

    AzRefAny calc_ref = AzRefAny_clone(&bd.ptr->calc);
    EventType evt = bd.ptr->event_type;
    char digit = bd.ptr->digit;
    Operation op = bd.ptr->operation;
    ButtonDataRef_delete(&bd);

    CalculatorRefMut c = CalculatorRefMut_create(&calc_ref);
    if (!Calculator_downcastMut(&calc_ref, &c)) {
        AzRefAny_delete(&calc_ref);
        return AzUpdate_DoNothing;
    }

    switch (evt) {
        case EVT_DIGIT:
            input_digit(c.ptr, digit);
            break;

        case EVT_OPERATION:
            Calculator_calculate(c.ptr);
            c.ptr->pending_operation = op;
            c.ptr->pending_value = c.ptr->current_value;
            c.ptr->clear_on_next_input = 1;
            break;

        case EVT_EQUALS:
            Calculator_calculate(c.ptr);
            break;

        case EVT_CLEAR:
            Calculator_init(c.ptr);
            break;

        case EVT_INVERT:
            c.ptr->current_value = -c.ptr->current_value;
            show_number(c.ptr, c.ptr->current_value);
            break;

        case EVT_PERCENT:
            c.ptr->current_value /= 100.0;
            show_number(c.ptr, c.ptr->current_value);
            break;
    }

    CalculatorRefMut_delete(&c);
    AzRefAny_delete(&calc_ref);

    return AzUpdate_RefreshDom;
}

AzDom create_button(AzRefAny* calc, const Key* key) {
    ButtonData bd;
    bd.calc = AzRefAny_clone(calc);
    bd.event_type = key->event;
    bd.digit = key->digit;
    bd.operation = key->operation;

    AzDom button = AzDom_createDiv();
    AzDom_setCss(&button, str(key->style));
    AzDom label = AzDom_createSpanWithText(str(key->label));
    AzDom_addChild(&button, label);
    AzEventFilter event =
        AzEventFilter_hover(AzHoverEventFilter_mouseUp());
    AzDom_addCallback(
        &button,
        event,
        ButtonData_upcast(bd),
        on_button_click);

    return button;
}

AzDom layout(AzRefAny data, AzLayoutCallbackInfo info) {
    CalculatorRef c = CalculatorRef_create(&data);
    if (!Calculator_downcastRef(&data, &c)) {
        return AzDom_createBody();
    }

    char display_text[64];
    strcpy(display_text, c.ptr->display);
    CalculatorRef_delete(&c);

    AzDom display = AzDom_createDiv();
    AzDom_setCss(&display, str(DISPLAY_STYLE));
    AzDom text = AzDom_createSpanWithText(str(display_text));
    AzDom_addChild(&display, text);

    AzDom buttons = AzDom_createDiv();
    AzDom_setCss(&buttons, str(BUTTONS_STYLE));
    size_t key_count = sizeof(KEYS) / sizeof(KEYS[0]);
    for (size_t i = 0; i < key_count; i++) {
        AzDom key = create_button(&data, &KEYS[i]);
        AzDom_addChild(&buttons, key);
    }

    AzDom body = AzDom_createDiv();
    AzDom_setCss(&body, str(CALC_STYLE));
    AzDom_addChild(&body, display);
    AzDom_addChild(&body, buttons);

    return body;
}

int main() {
    Calculator model;
    Calculator_init(&model);
    AzRefAny data = Calculator_upcast(model);

    AzWindowCreateOptions window =
        AzWindowCreateOptions_create(layout);
    window.window_state.title =
        str("Calculator - CSS Grid Demo");
    window.window_state.size.dimensions.width = 320.0;
    window.window_state.size.dimensions.height = 480.0;

    AzAppConfig config = AzAppConfig_create();
    AzApp app = AzApp_create(data, config);
    AzApp_run(&app, window);
    AzApp_delete(&app);
    return 0;
}
