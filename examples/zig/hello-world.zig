const std = @import("std");
const azul = @import("azul.zig");

const Counter = struct {
    count: u32,
};

const Ref = azul.ReflectModel(Counter).Ref;

fn onClick(model: Ref, _: azul.CallbackInfo) azul.Update {
    model.get().count += 1;
    return .RefreshDom;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) !azul.Dom {
    var buf: [16]u8 = undefined;
    const count = model.get().count;
    const text = try std.fmt.bufPrint(&buf, "{d}", .{count});

    var label = azul.Dom.createPWithText(text);
    label.setCss("font-size: 32px; margin: 0;");

    var button = azul.Button.create("Increase counter");
    button.setOnClick(model.clone(), onClick);
    var button_dom = button.dom();
    button_dom.setCss("flex-grow: 1;");

    var body = azul.Dom.createBody();
    body.addChild(label);
    body.addChild(button_dom);
    return body;
}

pub fn main() void {
    const window = azul.WindowCreateOptions.create(layout);
    const config = azul.AppConfig.create();
    var app = azul.App.create(Counter{ .count = 5 }, config);
    app.run(window);
}
