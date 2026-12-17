#include "azul03.hpp"
#include <cstdio>
#include <fstream>
#include <memory>
#include <sstream>
#include <string>
#include <vector>

using namespace azul;

typedef std::auto_ptr<TessellatedSvgNode> NodePtr;
typedef std::auto_ptr<TessellatedGPUSvgNode> BufferPtr;

struct OpenGlState {
    float rotation_deg;
    mutable NodePtr fill_to_upload;
    mutable NodePtr stroke_to_upload;
    mutable BufferPtr fill_buffer;
    mutable BufferPtr stroke_buffer;

    OpenGlState() : rotation_deg(0.0f) {}

    OpenGlState(const OpenGlState& other)
        : rotation_deg(other.rotation_deg),
          fill_to_upload(other.fill_to_upload),
          stroke_to_upload(other.stroke_to_upload),
          fill_buffer(other.fill_buffer),
          stroke_buffer(other.stroke_buffer) {}
};

AZ_REFLECT(OpenGlState)

template <class T>
static const T* first(const std::vector<T>& items) {
    return items.empty() ? 0 : &items[0];
}

static std::string dataset_text() {
    std::string path = __FILE__;
    size_t slash = path.find_last_of("/\\");
    std::string folder = path.substr(0, slash + 1);
    std::string name = folder + "../../assets/testdata.json";
    std::ifstream file(name.c_str(), std::ios::binary);
    std::ostringstream source;
    source << file.rdbuf();
    return source.str();
}

static AzSvgPoint project(float x, float y) {
    AzSvgPoint point;
    point.x = ((x - 13.804483f) * 50000.0f + 700.0f) * 2.0f;
    point.y = ((y - 51.05274f) * 50000.0f + 700.0f) * 2.0f;
    return point;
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
    return SvgPath::create(SvgPathElementVec::copy_from_ptr(
        first(items),
        items.size()));
}

static SvgMultiPolygon multipolygon(const Json& record) {
    Json coordinates =
        record.get_key(String("coordinates")).value();
    Json polygon = coordinates.get_index(0).value();
    std::vector<AzSvgPath> rings;
    for (size_t i = 0; i < polygon.len(); ++i) {
        Json ring = polygon.get_index(i).value();
        rings.push_back(ring_path(ring).release());
    }
    SvgPathVec paths =
        SvgPathVec::copy_from_ptr(first(rings), rings.size());
    for (size_t i = 0; i < rings.size(); ++i)
        AzSvgPath_delete(&rings[i]);
    return SvgMultiPolygon::create(paths);
}

static SvgStrokeStyle stroke_style() {
    SvgStrokeStyle style = SvgStrokeStyle::createDefault();
    style.set_line_width(4.0f);
    return style;
}

static size_t tessellate_dataset(
    const std::string& text,
    std::vector<AzTessellatedSvgNode>& fill,
    std::vector<AzTessellatedSvgNode>& stroke) {
    ResultJsonJsonParseError parsed =
        Json::parse(String(text.c_str()));
    if (!parsed.isOk()) {
        String reason = parsed.toDbgString();
        std::fprintf(
            stderr,
            "Error parsing JSON: %s\n",
            reason.c_str());
        return 0;
    }
    Json records = parsed.unwrap();
    SvgFillStyle fill_style = SvgFillStyle::createDefault();
    SvgStrokeStyle line_style = stroke_style();
    for (size_t i = 0; i < records.len(); ++i) {
        Json record = records.get_index(i).value();
        SvgMultiPolygon polygon = multipolygon(record);
        fill.push_back(
            polygon.tessellate_fill(fill_style).release());
        stroke.push_back(
            polygon.tessellate_stroke(line_style).release());
    }
    return records.len();
}

static TessellatedSvgNode join(
    std::vector<AzTessellatedSvgNode>& nodes) {
    if (nodes.empty()) return TessellatedSvgNode::empty();
    AzTessellatedSvgNodeVecRef view = {&nodes[0], nodes.size()};
    TessellatedSvgNode joined = TessellatedSvgNode::from_nodes(
        TessellatedSvgNodeVecRef(view));
    for (size_t i = 0; i < nodes.size(); ++i)
        AzTessellatedSvgNode_delete(&nodes[i]);
    return joined;
}

static NodePtr boxed(std::vector<AzTessellatedSvgNode>& nodes) {
    return NodePtr(new TessellatedSvgNode(join(nodes)));
}

static ImageRef null_image(AzPhysicalSizeU32 size) {
    AzU8VecRef nothing = {"", 0};
    return ImageRef::null_image(
        size.width,
        size.height,
        RawImageFormat::R8,
        U8VecRef(nothing));
}

static StyleTransformVec fill_transforms(float degrees) {
    AzPixelValue half = PixelValue::percent(50.0f).release();
    AzStyleTransformTranslate2D middle = {half, half};
    AzStyleTransform steps[2] = {
        StyleTransform::translate(
            StyleTransformTranslate2D(middle)),
        StyleTransform::rotate(AngleValue::deg(degrees))
    };
    return StyleTransformVec::copy_from_ptr(steps, 2);
}

static StyleTransformVec stroke_transforms(float degrees) {
    AzStyleTransform steps[1] = {
        StyleTransform::rotate(AngleValue::deg(degrees))
    };
    return StyleTransformVec::copy_from_ptr(steps, 1);
}

static ImageRef draw_polygons(
    const OpenGlState& state,
    GlContextPtr gl_context,
    AzPhysicalSizeU32 size) {
    Texture texture = Texture::allocate_rgba8(
        gl_context,
        size,
        ColorU::from_str(String("#ffffffef")));
    texture.clear();
    state.fill_buffer->draw(
        texture,
        size,
        ColorU::from_str(String("#cc00cc")),
        fill_transforms(state.rotation_deg));
    state.stroke_buffer->draw(
        texture,
        size,
        ColorU::from_str(String("#158DE3")),
        stroke_transforms(state.rotation_deg));
    texture.apply_fxaa();
    return ImageRef::gl_texture(texture);
}

ffi::ImageRef render_my_texture(
    ffi::RefAny data,
    ffi::RenderImageCallbackInfo info) {
    RefAny data_wrapper(data);
    RenderImageCallbackInfo info_wrapper(info);
    HidpiAdjustedBounds bounds = info_wrapper.get_bounds();
    AzPhysicalSizeU32 size = bounds.get_physical_size();
    const OpenGlState* state =
        OpenGlState_downcast_ref(data_wrapper);
    OptionGlContextPtr gl = info_wrapper.get_gl_context();
    if (!state || !gl.isSome())
        return null_image(size).release();
    if (!state->fill_buffer.get() ||
        !state->stroke_buffer.get())
        return null_image(size).release();
    return draw_polygons(*state, gl.value(), size).release();
}

ffi::TimerCallbackReturn animate(
    ffi::RefAny data,
    ffi::TimerCallbackInfo) {
    RefAny data_wrapper(data);
    OpenGlState* state = OpenGlState_downcast_mut(data_wrapper);
    if (!state)
        return TimerCallbackReturn::continue_unchanged()
            .release();
    state->rotation_deg += 1.0f;
    return TimerCallbackReturn::continue_and_refresh_dom()
        .release();
}

static BufferPtr upload(
    NodePtr node,
    const GlContextPtr& gl_context) {
    return BufferPtr(new TessellatedGPUSvgNode(
        TessellatedGPUSvgNode::create(
            *node,
            gl_context.clone())));
}

static bool upload_buffers(
    OpenGlState& state,
    CallbackInfo& info) {
    NodePtr fill = state.fill_to_upload;
    NodePtr stroke = state.stroke_to_upload;
    OptionGlContextPtr gl = info.get_gl_context();
    if (!fill.get() || !stroke.get() || !gl.isSome())
        return false;
    GlContextPtr context = gl.value();
    state.fill_buffer = upload(fill, context);
    state.stroke_buffer = upload(stroke, context);
    return true;
}

ffi::Update startup_window(
    ffi::RefAny data,
    ffi::CallbackInfo info) {
    RefAny data_wrapper(data);
    CallbackInfo info_wrapper(info);
    OpenGlState* state = OpenGlState_downcast_mut(data_wrapper);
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
        ImageRef::callback(callback.to_core(), data);
    return Dom::create_image(image)
        .with_css(String("flex-grow: 1; border-radius: 50px; "
                         "box-sizing: border-box; "
                         "box-shadow: 0px 0px 10px black;"));
}

static Dom overlay_button() {
    String label("Button drawn on top of OpenGL!");
    return Button::create(label)
        .dom()
        .with_css(String("margin-top: 50px; "
                         "margin-left: 50px;"));
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    Dom image = drawn_image(data_wrapper.clone())
        .with_child(overlay_button());
    return Dom::create_body()
        .with_css(String("background: linear-gradient("
                         "blue, black); padding: 10px;"))
        .with_child(image)
        .release();
}

static void open_maximized(WindowCreateOptions& window) {
    FullWindowState state = window.get_window_state();
    WindowFlags flags = state.get_flags();
    flags.set_frame(WindowFrame::Maximized);
    state.set_flags(flags);
    window.set_window_state(state);
    Callback startup = Callback::create(startup_window);
    window.inner().create_callback =
        OptionCallback::some(startup).release();
}

int main() {
    std::vector<AzTessellatedSvgNode> fill;
    std::vector<AzTessellatedSvgNode> stroke;
    size_t polygons =
        tessellate_dataset(dataset_text(), fill, stroke);
    std::printf(
        "parsed %lu multipolygons!\n",
        static_cast<unsigned long>(polygons));

    OpenGlState state;
    state.fill_to_upload = boxed(fill);
    state.stroke_to_upload = boxed(stroke);
    RefAny data = OpenGlState_upcast(state);

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    open_maximized(window);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
