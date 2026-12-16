const std = @import("std");
const azul = @import("azul.zig");

const State = struct {
    rotation_deg: f32 = 0.0,
    step_deg: f32 = 15.0,
};

const Ref = azul.ReflectModel(State).Ref;

fn click() azul.EventFilter.Raw {
    return azul.EventFilter.hover(
        azul.C.AzHoverEventFilter_MouseUp,
    );
}

fn text(css: []const u8, content: []const u8) azul.Dom {
    const paragraph = azul.Dom.createPWithText(content);
    var div = azul.Dom.createDiv();
    div.setCss(css);
    div.addChild(paragraph);
    return div;
}

fn button(
    label: []const u8,
    model: Ref,
    callback: anytype,
) azul.Dom {
    var div = text(
        "padding:6px 14px;margin-right:8px;" ++
            "background:#2d3f5e;color:white;" ++
            "border:1px solid #4a6a9e;font-size:12px;" ++
            "cursor:pointer;",
        label,
    );
    div.addCallback(click(), model.clone(), callback);
    return div;
}

fn onRotate(model: Ref, _: azul.CallbackInfo) azul.Update {
    const state = model.get();
    state.rotation_deg =
        @mod(state.rotation_deg + state.step_deg, 360.0);
    return .RefreshDom;
}

fn onFaster(model: Ref, _: azul.CallbackInfo) azul.Update {
    const state = model.get();
    state.step_deg = @min(90.0, state.step_deg + 5.0);
    return .RefreshDom;
}

fn onSlower(model: Ref, _: azul.CallbackInfo) azul.Update {
    const state = model.get();
    state.step_deg = @max(5.0, state.step_deg - 5.0);
    return .RefreshDom;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) !azul.Dom {
    const state = model.get();
    const page = std.heap.page_allocator;
    var arena = std.heap.ArenaAllocator.init(page);
    defer arena.deinit();
    const allocator = arena.allocator();

    const title = text(
        "color:white;font-size:22px;margin-bottom:16px;",
        "OpenGL Integration Demo",
    );

    var quad = azul.Dom.createDiv();
    quad.setCss(try std.fmt.allocPrint(
        allocator,
        "width:160px;height:160px;background:#39c0ed;" ++
            "border-radius:12px;" ++
            "box-shadow:0px 0px 24px rgba(0,0,0,0.6);" ++
            "transform:rotate({d:.0}deg);",
        .{state.rotation_deg},
    ));

    var stage = azul.Dom.createDiv();
    stage.setCss(
        "flex-grow:1;min-height:280px;border-radius:10px;" ++
            "background:#222222;display:flex;" ++
            "align-items:center;justify-content:center;" ++
            "margin-bottom:16px;",
    );
    stage.addChild(quad);

    const readout = text(
        "color:#9fb0c4;font-size:12px;",
        try std.fmt.allocPrint(
            allocator,
            "{d:.0} deg   step {d:.0} deg",
            .{ state.rotation_deg, state.step_deg },
        ),
    );

    var controls = azul.Dom.createDiv();
    controls.setCss(
        "display:flex;flex-direction:row;align-items:center;",
    );
    controls.addChild(button("Rotate", model, onRotate));
    controls.addChild(button("Faster", model, onFaster));
    controls.addChild(button("Slower", model, onSlower));
    controls.addChild(readout);

    var body = azul.Dom.createBody();
    body.setCss(
        "display:flex;flex-direction:column;height:100%;" ++
            "padding:20px;background:#16213e;" ++
            "font-family:sans-serif;",
    );
    body.addChild(title);
    body.addChild(stage);
    body.addChild(controls);
    return body;
}

pub fn main() void {
    const window = azul.WindowCreateOptions.create(layout);
    const config = azul.AppConfig.create();
    var app = azul.App.create(State{}, config);
    app.run(window);
}
