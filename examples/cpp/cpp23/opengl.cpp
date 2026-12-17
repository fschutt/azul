#include "azul23.hpp"
#include <expected>
#include <filesystem>
#include <format>
#include <fstream>
#include <iostream>
#include <optional>
#include <ranges>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>

using namespace azul;
using namespace std::string_view_literals;

struct OpenGlState {
    float rotation_deg = 0.0f;
    std::optional<TessellatedSvgNode> fill_upload;
    std::optional<TessellatedSvgNode> stroke_upload;
    std::optional<TessellatedGPUSvgNode> fill_buffer;
    std::optional<TessellatedGPUSvgNode> stroke_buffer;
};

static constexpr auto BODY_CSS =
    "background:linear-gradient(blue, black);padding:10px;"sv;
static constexpr auto IMAGE_CSS =
    "flex-grow:1;border-radius:50px;box-sizing:border-box;"
    "box-shadow:0px 0px 10px black;"sv;
static constexpr auto BUTTON_CSS =
    "margin-top:50px;margin-left:50px;"sv;

static std::filesystem::path dataset_path() {
    return std::filesystem::absolute(__FILE__).parent_path()
        / ".." / ".." / "assets" / "testdata.json";
}

static std::string read_text(
    const std::filesystem::path& path) {
    std::ifstream file(path, std::ios::binary);
    std::ostringstream text;
    text << file.rdbuf();
    return text.str();
}

static std::vector<Json> elements(const Json& json) {
    std::vector<Json> items;
    std::optional<JsonVec> array = json.to_array();
    if (!array) return items;
    for (size_t i : std::views::iota(size_t{0}, array->len()))
        items.push_back(array->get(i).value());
    return items;
}

static float scaled(const Json& number, float origin) {
    float value =
        static_cast<float>(number.as_float().unwrapOr(0.0));
    return ((value - origin) * 50000.0f + 700.0f) * 2.0f;
}

static ffi::SvgPoint project(const Json& point) {
    std::vector<Json> xy = elements(point);
    if (xy.size() < 2) return {.x = 0.0f, .y = 0.0f};
    return {
        .x = scaled(xy[0], 13.804483f),
        .y = scaled(xy[1], 51.05274f),
    };
}

static SvgPath ring_path(const Json& ring) {
    std::vector<ffi::SvgPoint> points;
    for (const Json& point : elements(ring))
        points.push_back(project(point));

    std::vector<ffi::SvgPathElement> lines;
    auto segments = std::views::zip(
        points,
        points | std::views::drop(1));
    for (auto [start, end] : segments)
        lines.push_back(SvgPathElement::line(
            ffi::SvgLine{.start = start, .end = end}));
    return SvgPath::create(
        SvgPathElementVec::from_std_vector(lines));
}

static SvgMultiPolygon multipolygon(const Json& dataset) {
    Json polygon = dataset.jq("/coordinates/0");
    std::vector<SvgPath> rings;
    for (const Json& ring : elements(polygon))
        rings.push_back(ring_path(ring));
    return SvgMultiPolygon::create(
        SvgPathVec::from_std_vector(rings));
}

static std::vector<SvgMultiPolygon> parse_multipolygons(
    const std::string& text) {
    std::expected<Json, JsonParseError> parsed =
        Json::parse(text);
    if (!parsed) {
        std::cerr << std::format(
            "Error parsing JSON: {}\n",
            parsed.error().toDbgString().toStdString());
        return {};
    }

    std::vector<SvgMultiPolygon> polygons;
    for (const Json& dataset : elements(*parsed))
        polygons.push_back(multipolygon(dataset));
    return polygons;
}

template <class Tessellate>
static TessellatedSvgNode tessellate_all(
    const std::vector<SvgMultiPolygon>& polygons,
    Tessellate tessellate) {
    std::vector<TessellatedSvgNode> nodes;
    for (const SvgMultiPolygon& polygon : polygons)
        nodes.push_back(tessellate(polygon));

    std::vector<ffi::TessellatedSvgNode> raw;
    for (const TessellatedSvgNode& node : nodes)
        raw.push_back(node.inner());
    return TessellatedSvgNode::from_nodes(
        TessellatedSvgNodeVecRef(
            ffi::TessellatedSvgNodeVecRef{
                .ptr = raw.data(),
                .len = raw.size()}));
}

static TessellatedSvgNode tessellate_fill(
    const std::vector<SvgMultiPolygon>& polygons) {
    return tessellate_all(
        polygons,
        [](const SvgMultiPolygon& polygon) {
            return polygon.tessellate_fill(
                SvgFillStyle::createDefault());
        });
}

static TessellatedSvgNode tessellate_stroke(
    const std::vector<SvgMultiPolygon>& polygons) {
    SvgStrokeStyle style = SvgStrokeStyle::createDefault();
    style.set_line_width(4.0f);
    return tessellate_all(
        polygons,
        [&](const SvgMultiPolygon& polygon) {
            return polygon.tessellate_stroke(style);
        });
}

static StyleTransformVec fill_transforms(float rotation_deg) {
    ffi::StyleTransformTranslate2D center = {
        .x = PixelValue::percent(50.0f).release(),
        .y = PixelValue::percent(50.0f).release(),
    };
    std::vector<ffi::StyleTransform> transforms = {
        StyleTransform::translate(center),
        StyleTransform::rotate(AngleValue::deg(rotation_deg)),
    };
    return StyleTransformVec::from_std_vector(transforms);
}

static StyleTransformVec stroke_transforms(float rotation_deg) {
    std::vector<ffi::StyleTransform> transforms = {
        StyleTransform::rotate(AngleValue::deg(rotation_deg)),
    };
    return StyleTransformVec::from_std_vector(transforms);
}

static ImageRef null_image(ffi::PhysicalSizeU32 size) {
    static const uint8_t none = 0;
    return ImageRef::null_image(
        size.width,
        size.height,
        RawImageFormat::R8,
        U8VecRef(ffi::U8VecRef{.ptr = &none, .len = 0}));
}

ffi::ImageRef render_image(
    ffi::RefAny data,
    ffi::RenderImageCallbackInfo info) {
    RefAny data_wrapper(data);
    RenderImageCallbackInfo info_wrapper(info);
    ffi::PhysicalSizeU32 size =
        info_wrapper.get_bounds().get_physical_size();

    auto* state = data_wrapper.downcast_ref<OpenGlState>();
    std::optional<GlContextPtr> gl =
        info_wrapper.get_gl_context();
    if (!state || !gl) return null_image(size);
    if (!state->fill_buffer || !state->stroke_buffer)
        return null_image(size);

    Texture texture = Texture::allocate_rgba8(
        std::move(*gl),
        size,
        ColorU::from_str("#ffffffef"));
    texture.clear();
    state->fill_buffer->draw(
        texture,
        size,
        ColorU::from_str("#cc00cc"),
        fill_transforms(state->rotation_deg));
    state->stroke_buffer->draw(
        texture,
        size,
        ColorU::from_str("#158DE3"),
        stroke_transforms(state->rotation_deg));
    texture.apply_fxaa();
    return ImageRef::gl_texture(std::move(texture));
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    Dom button =
        Button::create("Button drawn on top of OpenGL!"sv)
            .dom()
            .with_css(BUTTON_CSS);
    Dom image = Dom::create_image(ImageRef::callback(
        RenderImageCallback::create(render_image).to_core(),
        std::move(data_wrapper)))
        .with_css(IMAGE_CSS)
        .with_child(std::move(button));
    Dom body = Dom::create_body();
    body = body.with_css(BODY_CSS);
    body = body.with_child(std::move(image));
    return body;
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

ffi::Update startup_window(
    ffi::RefAny data,
    ffi::CallbackInfo info) {
    RefAny data_wrapper(data);
    CallbackInfo info_wrapper(info);
    auto* state = data_wrapper.downcast_mut<OpenGlState>();
    std::optional<GlContextPtr> gl =
        info_wrapper.get_gl_context();
    if (!state || !gl) return Update::DoNothing;
    if (!state->fill_upload || !state->stroke_upload)
        return Update::DoNothing;

    state->fill_buffer = TessellatedGPUSvgNode::create(
        std::move(*state->fill_upload),
        gl->clone());
    state->stroke_buffer = TessellatedGPUSvgNode::create(
        std::move(*state->stroke_upload),
        std::move(*gl));
    state->fill_upload.reset();
    state->stroke_upload.reset();

    info_wrapper.add_timer(
        TimerId::unique(),
        Timer::create(
            data_wrapper.clone(),
            animate,
            info_wrapper.get_system_time_fn()));
    return Update::DoNothing;
}

static WindowCreateOptions window_options() {
    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    auto& options = window.inner();
    options.window_state.flags.frame = WindowFrame::Maximized;
    options.create_callback =
        OptionCallback::some(Callback::create(startup_window))
            .release();
    return window;
}

int main() {
    std::vector<SvgMultiPolygon> polygons =
        parse_multipolygons(read_text(dataset_path()));
    std::cout << std::format(
        "parsed {} multipolygons!\n",
        polygons.size());

    OpenGlState state;
    state.fill_upload = tessellate_fill(polygons);
    state.stroke_upload = tessellate_stroke(polygons);

    RefAny data = RefAny::create(std::move(state));
    App app = App::create(std::move(data), AppConfig::create());
    app.run(window_options());
    return 0;
}
