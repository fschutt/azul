#include "azul11.hpp"
#include <cstdio>
#include <fstream>
#include <memory>
#include <sstream>
#include <string>
#include <vector>

using namespace azul;

struct OpenGlState {
    float rotation_deg = 0.0f;
    std::unique_ptr<TessellatedSvgNode> fill_to_upload;
    std::unique_ptr<TessellatedSvgNode> stroke_to_upload;
    std::unique_ptr<TessellatedGPUSvgNode> fill_buffer;
    std::unique_ptr<TessellatedGPUSvgNode> stroke_buffer;
};

static std::string dataset_text() {
    std::string path = __FILE__;
    size_t slash = path.find_last_of("/\\");
    std::string folder = path.substr(0, slash + 1);
    std::ifstream file(
        folder + "../../assets/testdata.json",
        std::ios::binary);
    std::ostringstream source;
    source << file.rdbuf();
    return source.str();
}

static AzSvgPoint project(float x, float y) {
    float px = ((x - 13.804483f) * 50000.0f + 700.0f) * 2.0f;
    float py = ((y - 51.05274f) * 50000.0f + 700.0f) * 2.0f;
    return AzSvgPoint{px, py};
}

static float coordinate(const Json& point, size_t axis) {
    Json number = point.get_index(axis).value();
    return static_cast<float>(number.as_float().unwrap());
}

static std::vector<AzSvgPoint> ring_points(const Json& ring) {
    std::vector<AzSvgPoint> points;
    for (size_t i = 0; i < ring.len(); ++i) {
        Json point = ring.get_index(i).value();
        float x = coordinate(point, 0);
        float y = coordinate(point, 1);
        points.push_back(project(x, y));
    }
    return points;
}

static SvgPath ring_path(const Json& ring) {
    std::vector<AzSvgPoint> points = ring_points(ring);
    std::vector<AzSvgPathElement> items;
    for (size_t i = 1; i < points.size(); ++i) {
        AzSvgLine line = {points[i - 1], points[i]};
        items.push_back(SvgPathElement::line(SvgLine(line)));
    }
    SvgPathElementVec elements =
        SvgPathElementVec::from_std_vector(items);
    return SvgPath::create(std::move(elements));
}

static SvgMultiPolygon multipolygon(const Json& record) {
    Json coordinates = record.get_key("coordinates").value();
    Json polygon = coordinates.get_index(0).value();
    std::vector<SvgPath> rings;
    for (size_t i = 0; i < polygon.len(); ++i) {
        Json ring = polygon.get_index(i).value();
        rings.push_back(ring_path(ring));
    }
    SvgPathVec paths = SvgPathVec::from_std_vector(rings);
    return SvgMultiPolygon::create(std::move(paths));
}

static std::vector<SvgMultiPolygon> parse_multipolygons(
    const std::string& text) {
    std::vector<SvgMultiPolygon> polygons;
    ResultJsonJsonParseError parsed = Json::parse(text);
    if (!parsed.isOk()) {
        std::string reason = parsed.toDbgString();
        std::fprintf(
            stderr,
            "Error parsing JSON: %s\n",
            reason.c_str());
        return polygons;
    }
    Json records = std::move(parsed).unwrap();
    for (size_t i = 0; i < records.len(); ++i) {
        Json record = records.get_index(i).value();
        polygons.push_back(multipolygon(record));
    }
    return polygons;
}

static TessellatedSvgNode join(
    const std::vector<TessellatedSvgNode>& nodes) {
    if (nodes.empty()) return TessellatedSvgNode::empty();
    std::vector<AzTessellatedSvgNode> raw;
    for (const TessellatedSvgNode& node : nodes)
        raw.push_back(node.inner());
    AzTessellatedSvgNodeVecRef slice = {raw.data(), raw.size()};
    return TessellatedSvgNode::from_nodes(
        TessellatedSvgNodeVecRef(slice));
}

static TessellatedSvgNode tessellate_fill(
    const std::vector<SvgMultiPolygon>& polygons) {
    SvgFillStyle style = SvgFillStyle::createDefault();
    std::vector<TessellatedSvgNode> nodes;
    for (const SvgMultiPolygon& polygon : polygons)
        nodes.push_back(polygon.tessellate_fill(style));
    return join(nodes);
}

static TessellatedSvgNode tessellate_stroke(
    const std::vector<SvgMultiPolygon>& polygons) {
    SvgStrokeStyle style = SvgStrokeStyle::createDefault();
    style.set_line_width(4.0f);
    std::vector<TessellatedSvgNode> nodes;
    for (const SvgMultiPolygon& polygon : polygons)
        nodes.push_back(polygon.tessellate_stroke(style));
    return join(nodes);
}

static std::unique_ptr<TessellatedSvgNode> boxed(
    TessellatedSvgNode node) {
    return std::unique_ptr<TessellatedSvgNode>(
        new TessellatedSvgNode(std::move(node)));
}

static ImageRef null_image(AzPhysicalSizeU32 size) {
    return ImageRef::null_image(
        size.width,
        size.height,
        RawImageFormat::R8,
        U8VecRef(AzU8VecRef{"", 0}));
}

static StyleTransformVec fill_transforms(float degrees) {
    AzPixelValue half = PixelValue::percent(50.0f).release();
    StyleTransformTranslate2D middle(
        AzStyleTransformTranslate2D{half, half});
    return StyleTransformVec::from_std_vector({
        StyleTransform::translate(middle),
        StyleTransform::rotate(AngleValue::deg(degrees)),
    });
}

static StyleTransformVec stroke_transforms(float degrees) {
    return StyleTransformVec::from_std_vector({
        StyleTransform::rotate(AngleValue::deg(degrees)),
    });
}

static ImageRef draw_polygons(
    const OpenGlState& state,
    GlContextPtr gl_context,
    AzPhysicalSizeU32 size) {
    Texture texture = Texture::allocate_rgba8(
        std::move(gl_context),
        size,
        ColorU::from_str("#ffffffef"));
    texture.clear();
    state.fill_buffer->draw(
        texture,
        size,
        ColorU::from_str("#cc00cc"),
        fill_transforms(state.rotation_deg));
    state.stroke_buffer->draw(
        texture,
        size,
        ColorU::from_str("#158DE3"),
        stroke_transforms(state.rotation_deg));
    texture.apply_fxaa();
    return ImageRef::gl_texture(std::move(texture));
}

ffi::ImageRef render_my_texture(
    ffi::RefAny data,
    ffi::RenderImageCallbackInfo info) {
    RefAny data_wrapper(data);
    RenderImageCallbackInfo info_wrapper(info);
    HidpiAdjustedBounds bounds = info_wrapper.get_bounds();
    AzPhysicalSizeU32 size = bounds.get_physical_size();
    auto* state = data_wrapper.downcast_ref<OpenGlState>();
    OptionGlContextPtr gl = info_wrapper.get_gl_context();
    if (!state || !gl.isSome()) return null_image(size);
    if (!state->fill_buffer || !state->stroke_buffer)
        return null_image(size);
    return draw_polygons(*state, gl.value(), size);
}

ffi::TimerCallbackReturn animate(
    ffi::RefAny data,
    ffi::TimerCallbackInfo) {
    RefAny data_wrapper(data);
    auto* state = data_wrapper.downcast_mut<OpenGlState>();
    if (!state)
        return TimerCallbackReturn::continue_unchanged();
    state->rotation_deg += 1.0f;
    return TimerCallbackReturn::continue_and_refresh_dom();
}

static std::unique_ptr<TessellatedGPUSvgNode> upload(
    std::unique_ptr<TessellatedSvgNode> node,
    const GlContextPtr& gl_context) {
    return std::unique_ptr<TessellatedGPUSvgNode>(
        new TessellatedGPUSvgNode(TessellatedGPUSvgNode::create(
            std::move(*node),
            gl_context.clone())));
}

static bool upload_buffers(
    OpenGlState& state,
    CallbackInfo& info) {
    auto fill = std::move(state.fill_to_upload);
    auto stroke = std::move(state.stroke_to_upload);
    OptionGlContextPtr gl_context = info.get_gl_context();
    if (!fill || !stroke || !gl_context.isSome()) return false;
    GlContextPtr context = gl_context.value();
    state.fill_buffer = upload(std::move(fill), context);
    state.stroke_buffer = upload(std::move(stroke), context);
    return true;
}

ffi::Update startup_window(
    ffi::RefAny data,
    ffi::CallbackInfo info) {
    RefAny data_wrapper(data);
    CallbackInfo info_wrapper(info);
    auto* state = data_wrapper.downcast_mut<OpenGlState>();
    if (!state || !upload_buffers(*state, info_wrapper))
        return Update::DoNothing;
    info_wrapper.add_timer(
        TimerId::unique(),
        Timer::create(
            data_wrapper.clone(),
            animate,
            info_wrapper.get_system_time_fn()));
    return Update::DoNothing;
}

static Dom drawn_image(RefAny data) {
    RenderImageCallback callback =
        RenderImageCallback::create(render_my_texture);
    ImageRef image =
        ImageRef::callback(callback.to_core(), std::move(data));
    return Dom::create_image(std::move(image))
        .with_css("flex-grow: 1; border-radius: 50px; "
                  "box-sizing: border-box; "
                  "box-shadow: 0px 0px 10px black;");
}

static Dom overlay_button() {
    return Button::create("Button drawn on top of OpenGL!")
        .dom()
        .with_css("margin-top: 50px; margin-left: 50px;");
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    Dom image = drawn_image(data_wrapper.clone())
        .with_child(overlay_button());
    return Dom::create_body()
        .with_css("background: linear-gradient(blue, black); "
                  "padding: 10px;")
        .with_child(std::move(image));
}

static void open_maximized(WindowCreateOptions& window) {
    FullWindowState state = window.get_window_state();
    WindowFlags flags = state.get_flags();
    flags.set_frame(WindowFrame::Maximized);
    state.set_flags(std::move(flags));
    window.set_window_state(std::move(state));
    Callback startup = Callback::create(startup_window);
    window.inner().create_callback =
        OptionCallback::some(std::move(startup)).release();
}

int main() {
    std::vector<SvgMultiPolygon> polygons =
        parse_multipolygons(dataset_text());
    std::printf("parsed %zu multipolygons!\n", polygons.size());

    OpenGlState state;
    state.fill_to_upload = boxed(tessellate_fill(polygons));
    state.stroke_to_upload = boxed(tessellate_stroke(polygons));
    RefAny data = RefAny::create(std::move(state));

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    open_maximized(window);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
