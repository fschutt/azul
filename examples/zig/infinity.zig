const std = @import("std");
const azul = @import("azul.zig");

const Allocator = std.mem.Allocator;

const row_count = 1000000;
const row_height = 22;
const visible_rows = 60;
const page_rows = 25;
const col_width = 92;
const head_width = 52;

const col_labels = [_][]const u8{
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L",
};
const col_titles = [_][]const u8{
    "Order", "Product", "Region", "Qty", "Unit", "Net",
    "Tax",   "Total",   "Q1",     "Q2",  "Q3",   "Q4",
};
const products = [_][]const u8{
    "Widget",  "Gasket",  "Flange",  "Bearing",
    "Bracket", "Spindle", "Coupler", "Sleeve",
};
const regions = [_][]const u8{
    "North", "South", "East", "West", "Central",
};

const corner_css = std.fmt.comptimePrint(
    "width:{0d}px;min-width:{0d}px;height:24px;" ++
        "line-height:24px;border-right:1px solid #9aa2ae;" ++
        "background:#d3d8e0;",
    .{head_width},
);

const title_css = std.fmt.comptimePrint(
    "width:{0d}px;min-width:{0d}px;height:24px;" ++
        "line-height:24px;padding-left:6px;font-size:11px;" ++
        "font-weight:bold;color:#33404f;overflow:hidden;" ++
        "border-right:1px solid #9aa2ae;",
    .{col_width},
);

const number_css = std.fmt.comptimePrint(
    "width:{0d}px;min-width:{0d}px;height:{1d}px;" ++
        "line-height:{1d}px;text-align:center;" ++
        "font-size:11px;color:#444444;background:#eceff4;" ++
        "border-right:1px solid #b6bcc6;" ++
        "border-bottom:1px solid #d7dbe2;",
    .{ head_width, row_height },
);

fn rowCss(comptime band: []const u8) []const u8 {
    return std.fmt.comptimePrint(
        "display:flex;flex-direction:row;height:{d}px;" ++
            "background:{s};",
        .{ row_height, band },
    );
}

fn cellCss(comptime alignment: []const u8) []const u8 {
    return std.fmt.comptimePrint(
        "width:{0d}px;min-width:{0d}px;height:{1d}px;" ++
            "line-height:{1d}px;padding-left:6px;" ++
            "padding-right:6px;font-size:12px;color:#1f2933;" ++
            "text-align:{2s};overflow:hidden;" ++
            "border-right:1px solid #d7dbe2;" ++
            "border-bottom:1px solid #d7dbe2;",
        .{ col_width, row_height, alignment },
    );
}

const even_css = rowCss("#ffffff");
const odd_css = rowCss("#f6f8fb");
const left_css = cellCss("left");
const right_css = cellCss("right");

const Sheet = struct {
    first_row: u32 = 0,
};

const Ref = azul.ReflectModel(Sheet).Ref;

fn click() azul.EventFilter.Raw {
    return azul.EventFilter.hover(
        azul.C.AzHoverEventFilter_MouseUp,
    );
}

fn scroll() azul.EventFilter.Raw {
    return azul.EventFilter.hover(
        azul.C.AzHoverEventFilter_Scroll,
    );
}

fn hash2(row: u64, col: u64) u32 {
    var h: u32 = @truncate(row * 2654435761 ^ col * 40503);
    h ^= h >> 13;
    h *%= 1274126177;
    return h ^ (h >> 16);
}

fn cellText(
    allocator: Allocator,
    row: usize,
    col: usize,
) ![]const u8 {
    const h = hash2(row, col);
    return switch (col) {
        0 => std.fmt.allocPrint(
            allocator,
            "SO-{d:0>6}",
            .{100000 + row},
        ),
        1 => products[h % products.len],
        2 => regions[h % regions.len],
        3 => std.fmt.allocPrint(
            allocator,
            "{d}",
            .{h % 90 + 10},
        ),
        else => std.fmt.allocPrint(
            allocator,
            "{d}.{d:0>2}",
            .{ h % 900 + 10, h % 100 },
        ),
    };
}

fn cell(css: []const u8, content: []const u8) azul.Dom {
    const paragraph = azul.Dom.createPWithText(content);
    var div = azul.Dom.createDiv();
    div.setCss(css);
    div.addChild(paragraph);
    return div;
}

fn columnHeader(allocator: Allocator) !azul.Dom {
    var header = azul.Dom.createDiv();
    header.setCss(
        "display:flex;flex-direction:row;background:#dfe3ea;" ++
            "border-bottom:1px solid #9aa2ae;",
    );
    header.addChild(cell(corner_css, ""));
    for (col_labels, col_titles) |label, title| {
        const text = try std.fmt.allocPrint(
            allocator,
            "{s}   {s}",
            .{ label, title },
        );
        header.addChild(cell(title_css, text));
    }
    return header;
}

fn sheetRows(allocator: Allocator, first: u32) !azul.Dom {
    var grid = azul.Dom.createDiv();
    const end = @min(first + visible_rows, row_count);
    for (first..end) |index| {
        const even = index % 2 == 0;
        var line = azul.Dom.createDiv();
        line.setCss(if (even) even_css else odd_css);
        const number = try std.fmt.allocPrint(
            allocator,
            "{d}",
            .{index + 1},
        );
        line.addChild(cell(number_css, number));
        for (0..col_labels.len) |col| {
            const css = if (col >= 3) right_css else left_css;
            const text = try cellText(allocator, index, col);
            line.addChild(cell(css, text));
        }
        grid.addChild(line);
    }
    return grid;
}

fn scrollBy(model: Ref, rows: i32) azul.Update {
    const sheet = model.get();
    const target = @as(i64, sheet.first_row) + rows;
    const last = row_count - visible_rows;
    const clamped = std.math.clamp(target, 0, last);
    const first: u32 = @intCast(clamped);
    if (first == sheet.first_row) return .DoNothing;
    sheet.first_row = first;
    return .RefreshDom;
}

fn onScroll(model: Ref, info: azul.CallbackInfo) azul.Update {
    var wheel = info;
    const root = azul.DomId.createDefault();
    const first = azul.NodeId.create(0);
    const delta = wheel.getScrollDelta(root, first) orelse
        return .DoNothing;
    if (delta.getY() > 0) return scrollBy(model, -page_rows);
    return scrollBy(model, page_rows);
}

fn onPageDown(model: Ref, _: azul.CallbackInfo) azul.Update {
    return scrollBy(model, page_rows);
}

fn onPageUp(model: Ref, _: azul.CallbackInfo) azul.Update {
    return scrollBy(model, -page_rows);
}

fn pagerButton(
    label: []const u8,
    model: Ref,
    callback: anytype,
) azul.Dom {
    var div = cell(
        "padding:2px 10px;margin-right:6px;" ++
            "background:#ffffff;color:#33404f;" ++
            "border:1px solid #b6bcc6;font-size:11px;" ++
            "cursor:pointer;",
        label,
    );
    div.addCallback(click(), model.clone(), callback);
    return div;
}

fn layout(model: Ref, _: azul.LayoutCallbackInfo) !azul.Dom {
    const first = model.get().first_row;
    const page = std.heap.page_allocator;
    var arena = std.heap.ArenaAllocator.init(page);
    defer arena.deinit();
    const allocator = arena.allocator();

    const title = cell(
        "padding:8px 12px;background:#217346;color:white;" ++
            "font-size:13px;font-weight:bold;",
        try std.fmt.allocPrint(
            allocator,
            "Sheet1  -  {d} rows x {d} columns",
            .{ row_count, col_labels.len },
        ),
    );

    var viewport = azul.Dom.createDiv();
    viewport.setCss(
        "flex-grow:1;overflow-y:auto;overflow-x:hidden;" ++
            "background:#ffffff;",
    );
    viewport.addCallback(scroll(), model.clone(), onScroll);
    viewport.addChild(try sheetRows(allocator, first));

    const range = try std.fmt.allocPrint(
        allocator,
        "rows {d} - {d} of {d}",
        .{ first + 1, first + visible_rows, row_count },
    );
    var status = azul.Dom.createDiv();
    status.setCss(
        "display:flex;flex-direction:row;align-items:center;" ++
            "padding:4px 12px;background:#f1f3f6;" ++
            "border-top:1px solid #c9ced6;color:#55606e;" ++
            "font-size:11px;",
    );
    status.addChild(pagerButton("Prev", model, onPageUp));
    status.addChild(pagerButton("Next", model, onPageDown));
    status.addChild(azul.Dom.createPWithText(range));

    var body = azul.Dom.createBody();
    body.setCss(
        "display:flex;flex-direction:column;height:100%;" ++
            "margin:0;padding:0;font-family:sans-serif;" ++
            "background:#ffffff;",
    );
    body.addChild(title);
    body.addChild(try columnHeader(allocator));
    body.addChild(viewport);
    body.addChild(status);
    return body;
}

pub fn main() void {
    const window = azul.WindowCreateOptions.create(layout);
    const config = azul.AppConfig.create();
    var app = azul.App.create(Sheet{}, config);
    app.run(window);
}
