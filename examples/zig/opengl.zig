const std = @import("std");
const azul = @import("azul.zig");

const C = azul.C;
const Node = azul.TessellatedSvgNode;
const GpuNode = azul.TessellatedGPUSvgNode;
const Allocator = std.mem.Allocator;

const data_path = "../assets/testdata.json";
const max_bytes = 16 * 1024 * 1024;

const body_css =
    "background: linear-gradient(blue, black); padding: 10px;";

const image_css =
    "flex-grow: 1; border-radius: 50px; " ++
    "box-sizing: border-box; box-shadow: 0px 0px 10px black;";

const button_css = "margin-top: 50px; margin-left: 50px;";

const no_bytes = [1]u8{0};

const Dataset = struct {
    coordinates: [][][][2]f32,
};

const State = struct {
    rotation_deg: f32 = 0.0,
    fill_to_upload: ?Node = null,
    stroke_to_upload: ?Node = null,
    fill_buffer: ?GpuNode = null,
    stroke_buffer: ?GpuNode = null,
};

const Ref = azul.ReflectModel(State).Ref;

fn layout(model: Ref, _: azul.LayoutCallbackInfo) azul.Dom {
    var callback =
        azul.RenderImageCallback.create(renderTexture);
    const source = azul.ImageRef.callback(
        callback.toCore(),
        model.clone(),
    );
    var image = azul.Dom.createImage(source);
    image.setCss(image_css);

    var button = azul.Button.create(
        "Button drawn on top of OpenGL!",
    );
    var button_dom = button.dom();
    button_dom.setCss(button_css);
    image.addChild(button_dom);

    var body = azul.Dom.createBody();
    body.setCss(body_css);
    body.addChild(image);
    return body;
}

fn nullImage(size: C.AzPhysicalSizeU32) azul.ImageRef {
    return azul.ImageRef.nullImage(
        size.width,
        size.height,
        C.AzRawImageFormat_R8,
        C.AzU8VecRef{ .ptr = &no_bytes, .len = 0 },
    );
}

fn fillTransforms(rotation_deg: f32) [2]C.AzStyleTransform {
    const origin = C.AzStyleTransformTranslate2D{
        .x = azul.PixelValue.percent(50.0).inner,
        .y = azul.PixelValue.percent(50.0).inner,
    };
    return .{
        azul.StyleTransform.translate(origin),
        azul.StyleTransform.rotate(
            azul.AngleValue.deg(rotation_deg),
        ),
    };
}

fn strokeTransforms(rotation_deg: f32) [1]C.AzStyleTransform {
    return .{azul.StyleTransform.rotate(
        azul.AngleValue.deg(rotation_deg),
    )};
}

fn drawScene(
    state: *State,
    info: *azul.RenderImageCallbackInfo,
    size: C.AzPhysicalSizeU32,
) ?azul.ImageRef {
    const gl = info.getGlContext() orelse return null;
    var fill = state.fill_buffer orelse return null;
    var stroke = state.stroke_buffer orelse return null;
    const rotation_deg = state.rotation_deg;

    var texture = azul.Texture.allocateRgba8(
        &gl,
        size,
        azul.ColorU.fromStr("#ffffffef"),
    );
    texture.clear();

    _ = fill.draw(
        &texture,
        size,
        azul.ColorU.fromStr("#cc00cc"),
        fillTransforms(rotation_deg),
    );
    _ = stroke.draw(
        &texture,
        size,
        azul.ColorU.fromStr("#158DE3"),
        strokeTransforms(rotation_deg),
    );
    _ = texture.applyFxaa();

    return azul.ImageRef.glTexture(texture);
}

fn renderTexture(
    model: Ref,
    info: azul.RenderImageCallbackInfo,
) azul.ImageRef {
    var request = info;
    var bounds = request.getBounds();
    const size = bounds.getPhysicalSize();
    return drawScene(model.get(), &request, size) orelse
        nullImage(size);
}

fn take(slot: *?Node) ?Node {
    const node = slot.*;
    slot.* = null;
    return node;
}

fn animate(
    model: Ref,
    _: azul.TimerCallbackInfo,
) azul.TimerCallbackReturn {
    model.get().rotation_deg += 1.0;
    return azul.TimerCallbackReturn.create(
        C.AzUpdate_RefreshDom,
        C.AzTerminateTimer_Continue,
    );
}

fn startupWindow(
    model: Ref,
    info: azul.CallbackInfo,
) azul.Update {
    var window = info;
    const state = model.get();
    const fill = take(&state.fill_to_upload) orelse
        return .DoNothing;
    const stroke = take(&state.stroke_to_upload) orelse
        return .DoNothing;
    const gl = window.getGlContext() orelse return .DoNothing;

    state.fill_buffer = GpuNode.create(fill, &gl);
    state.stroke_buffer = GpuNode.create(stroke, &gl);

    const timer = azul.Timer.create(
        model.clone(),
        animate,
        window.getSystemTimeFn(),
    );
    window.addTimer(azul.TimerId.unique(), timer);
    return .DoNothing;
}

fn project(point: [2]f32) C.AzSvgPoint {
    return .{
        .x = ((point[0] - 13.804483) * 50000.0 + 700.0) * 2.0,
        .y = ((point[1] - 51.05274) * 50000.0 + 700.0) * 2.0,
    };
}

fn ringPath(
    allocator: Allocator,
    ring: []const [2]f32,
) !C.AzSvgPath {
    const count = ring.len -| 1;
    const items = try allocator.alloc(
        C.AzSvgPathElement,
        count,
    );
    for (items, 0..) |*item, index| {
        item.* = azul.SvgPathElement.line(C.AzSvgLine{
            .start = project(ring[index]),
            .end = project(ring[index + 1]),
        });
    }
    return azul.SvgPath.create(items).inner;
}

fn multiPolygon(
    allocator: Allocator,
    dataset: Dataset,
) !azul.SvgMultiPolygon {
    const rings = dataset.coordinates[0];
    const paths = try allocator.alloc(C.AzSvgPath, rings.len);
    for (paths, rings) |*path, ring| {
        path.* = try ringPath(allocator, ring);
    }
    return azul.SvgMultiPolygon.create(paths);
}

fn joined(nodes: []C.AzTessellatedSvgNode) Node {
    return Node.fromNodes(
        C.AzTessellatedSvgNodeVecRef{
            .ptr = nodes.ptr,
            .len = nodes.len,
        },
    );
}

fn loadState(init: std.process.Init) !State {
    var arena = std.heap.ArenaAllocator.init(init.gpa);
    defer arena.deinit();
    const allocator = arena.allocator();

    const dir = std.Io.Dir.cwd();
    const limit: std.Io.Limit = .limited(max_bytes);
    const source = try dir.readFileAlloc(
        init.io,
        data_path,
        allocator,
        limit,
    );
    const datasets = try std.json.parseFromSliceLeaky(
        []Dataset,
        allocator,
        source,
        .{ .ignore_unknown_fields = true },
    );

    var stroke_style = azul.SvgStrokeStyle.createDefault();
    stroke_style.setLineWidth(4.0);

    const fills = try allocator.alloc(
        C.AzTessellatedSvgNode,
        datasets.len,
    );
    const strokes = try allocator.alloc(
        C.AzTessellatedSvgNode,
        datasets.len,
    );
    for (datasets, fills, strokes) |dataset, *fill, *stroke| {
        var polygon = try multiPolygon(allocator, dataset);
        const fill_style = azul.SvgFillStyle.createDefault();
        fill.* = polygon.tessellateFill(fill_style).inner;
        stroke.* = polygon.tessellateStroke(stroke_style).inner;
    }

    return State{
        .fill_to_upload = joined(fills),
        .stroke_to_upload = joined(strokes),
    };
}

pub fn main(init: std.process.Init) !void {
    var window = azul.WindowCreateOptions.create(layout);
    var state = window.getWindowState();
    var flags = state.getFlags();
    flags.setFrame(C.AzWindowFrame_Maximized);
    state.setFlags(flags);
    window.setWindowState(state);
    window.inner.create_callback = azul.OptionCallback.some(
        azul.Callback.create(startupWindow),
    );

    const config = azul.AppConfig.create();
    var app = azul.App.create(try loadState(init), config);
    app.run(window);
}
