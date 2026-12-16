const std = @import("std");
const azul = @import("azul.zig");

const doc_path = "../assets/spreadsheet.xhtml";
const max_bytes = 16 * 1024 * 1024;

const Viewer = struct {
    io: std.Io,
    gpa: std.mem.Allocator,
};

const Ref = azul.ReflectModel(Viewer).Ref;

fn text(css: []const u8, content: []const u8) azul.Dom {
    const paragraph = azul.Dom.createPWithText(content);
    var div = azul.Dom.createDiv();
    div.setCss(css);
    div.addChild(paragraph);
    return div;
}

fn errorDom(message: []const u8) azul.Dom {
    const heading = text(
        "font-size:20px;font-weight:bold;color:#a61b1b;" ++
            "margin-bottom:8px;",
        "XHTML load failed",
    );
    const detail = text(
        "font-size:13px;color:#5f2120;",
        message,
    );
    var body = azul.Dom.createBody();
    body.setCss(
        "display:flex;flex-direction:column;padding:24px;" ++
            "background:#fdf2f2;",
    );
    body.addChild(heading);
    body.addChild(detail);
    return body;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) azul.Dom {
    const viewer = model.get();
    const dir = std.Io.Dir.cwd();
    const limit: std.Io.Limit = .limited(max_bytes);
    const source = dir.readFileAlloc(
        viewer.io,
        doc_path,
        viewer.gpa,
        limit,
    ) catch |err| return errorDom(@errorName(err));
    defer viewer.gpa.free(source);

    const parsed = azul.Xml.fromStr(source) catch |err| {
        return errorDom(@errorName(err));
    };
    return azul.Dom.createFromParsedXml(parsed);
}

pub fn main(init: std.process.Init) void {
    const window = azul.WindowCreateOptions.create(layout);
    const config = azul.AppConfig.create();
    const viewer = Viewer{ .io = init.io, .gpa = init.gpa };
    var app = azul.App.create(viewer, config);
    app.run(window);
}
