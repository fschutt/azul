const std = @import("std");
const azul = @import("azul.zig");

const calc_style = "height:100%;display:flex;" ++
    "flex-direction:column;font-family:sans-serif;";
const display_style = "background-color:#2d2d2d;color:white;" ++
    "font-size:48px;text-align:right;padding:20px;" ++
    "display:flex;align-items:center;" ++
    "justify-content:flex-end;min-height:80px;";
const buttons_style = "flex-grow:1;display:grid;" ++
    "grid-template-columns:1fr 1fr 1fr 1fr;" ++
    "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;" ++
    "background-color:#666666;";
const plain_style = "background-color:#d1d1d6;color:#1d1d1f;" ++
    "font-size:24px;display:flex;align-items:center;" ++
    "justify-content:center;";
const op_style = "background-color:#ff9f0a;color:white;" ++
    "font-size:24px;display:flex;align-items:center;" ++
    "justify-content:center;";
const zero_style = "background-color:#d1d1d6;color:#1d1d1f;" ++
    "font-size:24px;display:flex;align-items:center;" ++
    "justify-content:flex-start;padding-left:28px;" ++
    "grid-column:span 2;";

const Op = enum { add, subtract, multiply, divide };

const Key = union(enum) {
    digit: u8,
    operation: Op,
    equals,
    clear,
    invert,
    percent,
};

const Spec = struct {
    label: []const u8,
    key: Key,
    style: []const u8,
};

fn spec(label: []const u8, key: Key, style: []const u8) Spec {
    return .{ .label = label, .key = key, .style = style };
}

const specs = [_]Spec{
    spec("C", .clear, plain_style),
    spec("+/-", .invert, plain_style),
    spec("%", .percent, plain_style),
    spec("÷", .{ .operation = .divide }, op_style),
    spec("7", .{ .digit = '7' }, plain_style),
    spec("8", .{ .digit = '8' }, plain_style),
    spec("9", .{ .digit = '9' }, plain_style),
    spec("×", .{ .operation = .multiply }, op_style),
    spec("4", .{ .digit = '4' }, plain_style),
    spec("5", .{ .digit = '5' }, plain_style),
    spec("6", .{ .digit = '6' }, plain_style),
    spec("-", .{ .operation = .subtract }, op_style),
    spec("1", .{ .digit = '1' }, plain_style),
    spec("2", .{ .digit = '2' }, plain_style),
    spec("3", .{ .digit = '3' }, plain_style),
    spec("+", .{ .operation = .add }, op_style),
    spec("0", .{ .digit = '0' }, zero_style),
    spec(".", .{ .digit = '.' }, plain_style),
    spec("=", .equals, op_style),
};

const Display = struct {
    buffer: [64]u8 = [_]u8{'0'} ** 64,
    len: usize = 1,

    fn text(self: *const Display) []const u8 {
        return self.buffer[0..self.len];
    }

    fn clear(self: *Display) void {
        self.len = 0;
    }

    fn append(self: *Display, char: u8) void {
        if (self.len == self.buffer.len) return;
        self.buffer[self.len] = char;
        self.len += 1;
    }

    fn set(
        self: *Display,
        comptime fmt: []const u8,
        args: anytype,
    ) void {
        const buffer = &self.buffer;
        const out = std.fmt.bufPrint(buffer, fmt, args) catch {
            return self.set("Error", .{});
        };
        self.len = out.len;
    }
};

const Pending = struct {
    op: Op,
    value: f64,
};

const Calculator = struct {
    display: Display = .{},
    current_value: f64 = 0.0,
    pending: ?Pending = null,
    clear_on_next_input: bool = false,

    fn press(self: *Calculator, key: Key) void {
        switch (key) {
            .digit => |digit| self.inputDigit(digit),
            .operation => |op| self.setOperation(op),
            .equals => self.calculate(),
            .clear => self.reset(),
            .invert => self.invertSign(),
            .percent => self.percent(),
        }
    }

    fn inputDigit(self: *Calculator, digit: u8) void {
        if (self.clear_on_next_input) {
            self.display.clear();
            self.clear_on_next_input = false;
        }
        const shown = self.display.text();
        const dot = std.mem.indexOfScalar(u8, shown, '.');
        if (std.mem.eql(u8, shown, "0") and digit != '.') {
            self.display.clear();
            self.display.append(digit);
        } else if (digit != '.' or dot == null) {
            self.display.append(digit);
        }
        const now = self.display.text();
        const number = std.fmt.parseFloat(f64, now);
        self.current_value = number catch 0.0;
    }

    fn setOperation(self: *Calculator, op: Op) void {
        self.calculate();
        const value = self.current_value;
        self.pending = .{ .op = op, .value = value };
        self.clear_on_next_input = true;
    }

    fn calculate(self: *Calculator) void {
        const pending = self.pending orelse return;
        const value = self.current_value;
        if (pending.op == .divide and value == 0) {
            self.display.set("Error", .{});
            self.pending = null;
            self.clear_on_next_input = true;
            return;
        }
        const result = switch (pending.op) {
            .add => pending.value + value,
            .subtract => pending.value - value,
            .multiply => pending.value * value,
            .divide => pending.value / value,
        };
        self.current_value = result;
        self.showNumber(result);
        self.pending = null;
        self.clear_on_next_input = true;
    }

    fn reset(self: *Calculator) void {
        self.* = .{};
    }

    fn invertSign(self: *Calculator) void {
        self.current_value = -self.current_value;
        self.showNumber(self.current_value);
    }

    fn percent(self: *Calculator) void {
        self.current_value /= 100.0;
        self.display.set("{d}", .{self.current_value});
    }

    fn showNumber(self: *Calculator, value: f64) void {
        if (value == @trunc(value) and @abs(value) < 1e15) {
            const whole: i64 = @intFromFloat(value);
            self.display.set("{d}", .{whole});
        } else {
            self.display.set("{d}", .{value});
        }
    }
};

const Ref = azul.ReflectModel(Calculator).Ref;
const Callback = fn (Ref, azul.CallbackInfo) azul.Update;

fn click() azul.EventFilter.Raw {
    return azul.EventFilter.hover(
        azul.C.AzHoverEventFilter_MouseUp,
    );
}

fn onPress(comptime key: Key) Callback {
    return struct {
        fn call(model: Ref, _: azul.CallbackInfo) azul.Update {
            model.get().press(key);
            return .RefreshDom;
        }
    }.call;
}

fn text(css: []const u8, content: []const u8) azul.Dom {
    const paragraph = azul.Dom.createPWithText(content);
    var div = azul.Dom.createDiv();
    div.setCss(css);
    div.addChild(paragraph);
    return div;
}

fn button(model: Ref, comptime item: Spec) azul.Dom {
    var div = text(item.style, item.label);
    div.addCallback(click(), model.clone(), onPress(item.key));
    return div;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) azul.Dom {
    const shown = model.get().display.text();
    const display = text(display_style, shown);

    var buttons = azul.Dom.createDiv();
    buttons.setCss(buttons_style);
    inline for (specs) |item| {
        buttons.addChild(button(model, item));
    }

    var body = azul.Dom.createDiv();
    body.setCss(calc_style);
    body.addChild(display);
    body.addChild(buttons);
    return body;
}

pub fn main() void {
    const window = azul.WindowCreateOptions.create(layout);
    const config = azul.AppConfig.create();
    var app = azul.App.create(Calculator{}, config);
    app.run(window);
}
