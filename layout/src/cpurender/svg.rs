use agg_rust::{
    basics::{FillingRule, PATH_FLAGS_NONE},
    color::Rgba8,
    conv_stroke::ConvStroke,
    conv_transform::ConvTransform,
    path_storage::PathStorage,
    trans_affine::TransAffine,
};
use azul_core::resources::ImageRef;
use azul_css::{
    limits::ContentLimits,
    props::{basic::color::ColorU, style::effects::StyleMixBlendMode},
};

#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use super::*;
#[cfg(all(feature = "std", feature = "xml"))]
use super::{
    pixmap::{agg_fill_path_counted, polygon_length, MAX_STROKE_WIDTH_PX},
    svg_budget::{element_weight, Dashes, GroupSurface, Room, SvgBudget},
};

/// Render raw SVG bytes to a PNG image ON AN OPAQUE WHITE BACKGROUND.
///
/// Parses the SVG XML, walks the element tree, extracts path geometry +
/// fill/stroke attributes, and rasterizes via agg-rust directly (no CSS
/// layout involved).
///
/// An SVG has no background of its own, so "white" is this function's
/// CHOICE - fine for a document preview, wrong for an icon, which has to
/// composite over whatever is behind it. Use
/// [`render_svg_to_png_over`] to say what the backdrop is.
#[cfg(all(feature = "std", feature = "xml"))]
/// # Errors
///
/// Returns an error string if the SVG cannot be parsed or rendered.
pub fn render_svg_to_png(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
) -> Result<Vec<u8>, String> {
    render_svg_to_png_over(
        svg_data,
        target_width,
        target_height,
        Some((255, 255, 255, 255)),
    )
}

/// [`render_svg_to_png`] over an explicit backdrop.
///
/// `background = None` renders onto TRANSPARENT pixels, which is what an SVG
/// actually has and what any icon needs: filled white, a themed window-control
/// icon arrives as a white tile sitting in the titlebar instead of a glyph on
/// it. `Some((r, g, b, a))` fills first, for the callers that want a page.
#[cfg(all(feature = "std", feature = "xml"))]
/// # Errors
///
/// Returns an error string if the SVG cannot be parsed or rendered.
pub fn render_svg_to_png_over(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
    background: Option<(u8, u8, u8, u8)>,
) -> Result<Vec<u8>, String> {
    let pixmap = rasterize_svg(
        svg_data,
        target_width,
        target_height,
        background.unwrap_or((0, 0, 0, 0)),
        &SvgPaintContext::default(),
    )?;
    pixmap
        .encode_png()
        .map_err(|e| format!("PNG encode error: {e}"))
}

/// Like [`render_svg_to_png`] but returns the rendered pixmap as an [`ImageRef`]
/// (RGBA8) directly — no PNG round-trip.
///
/// The `MapWidget` uses this to render each
/// decoded tile SVG to a colour image node: `SvgNodeData::Path` in the DOM only
/// produces a clip mask (not a filled shape), so reuse the same `render_svg_group`
/// rasteriser the tiger uses (which reads SVG fill/stroke attrs) and embed the
/// result as an image.
/// # Errors
///
/// Returns an error string if the SVG cannot be parsed or rendered.
pub fn render_svg_to_imageref(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
) -> Result<ImageRef, String> {
    render_svg_to_imageref_painted(
        svg_data,
        target_width,
        target_height,
        &SvgPaintContext::default(),
    )
}

/// [`render_svg_to_imageref`] with the paints the host decides: what
/// `currentColor` is, and which literal paints are swapped (an icon's
/// palette remap). Transparent background.
/// # Errors
///
/// Returns an error string if the SVG cannot be parsed or rendered.
pub fn render_svg_to_imageref_painted(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
    paint: &SvgPaintContext,
) -> Result<ImageRef, String> {
    // Transparent background so whatever is behind shows through any gaps.
    let pixmap = rasterize_svg(svg_data, target_width, target_height, (0, 0, 0, 0), paint)?;
    ImageRef::new_rawimage(premultiplied_raw_image(&pixmap))
        .ok_or_else(|| "Failed to build ImageRef from pixmap".to_string())
}

/// The rasterised document as an RGBA8 `RawImage` over an explicit backdrop
/// (`None` = transparent, as [`render_svg_to_png_over`]): the pixels AGG
/// drew, PREMULTIPLIED and labelled so, with no PNG encode / decode between
/// the rasteriser and the caller.
/// # Errors
///
/// Returns an error string if the SVG cannot be parsed or rendered.
pub fn render_svg_to_raw_image_over(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
    background: Option<(u8, u8, u8, u8)>,
) -> Result<azul_core::resources::RawImage, String> {
    let pixmap = rasterize_svg(
        svg_data,
        target_width,
        target_height,
        background.unwrap_or((0, 0, 0, 0)),
        &SvgPaintContext::default(),
    )?;
    Ok(premultiplied_raw_image(&pixmap))
}

/// [`render_svg_to_raw_image_over`] with the document's text in the fonts
/// of `fonts` where it embeds none of its own, rather than in the installed
/// fonts: what a test that knows its fonts draws with.
/// # Errors
///
/// Returns an error string if the SVG cannot be parsed or rendered.
#[cfg(all(
    feature = "std",
    feature = "xml",
    feature = "text_layout",
    feature = "font_loading"
))]
pub fn render_svg_to_raw_image_with(
    fonts: &rust_fontconfig::FcFontCache,
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
    background: Option<(u8, u8, u8, u8)>,
) -> Result<azul_core::resources::RawImage, String> {
    let pixmap = rasterize_svg_with(
        svg_data,
        target_width,
        target_height,
        background.unwrap_or((0, 0, 0, 0)),
        &SvgPaintContext::default(),
        |root| SvgText::for_document_in(root, fonts.clone()),
    )?;
    Ok(premultiplied_raw_image(&pixmap))
}

/// A rasterised pixmap as an RGBA8 `RawImage`. The pixmap is AGG's
/// PREMULTIPLIED output, and the image says so: labelled straight, the
/// image load premultiplied it a second time and a translucent paint
/// (`system:text` at 85%) came out darker than itself.
fn premultiplied_raw_image(pixmap: &AzulPixmap) -> azul_core::resources::RawImage {
    azul_core::resources::RawImage {
        pixels: azul_core::resources::RawImageData::U8(pixmap.data().to_vec().into()),
        width: pixmap.width as usize,
        height: pixmap.height as usize,
        premultiplied_alpha: true,
        data_format: azul_core::resources::RawImageFormat::RGBA8,
        tag: Vec::new().into(),
    }
}

/// Parse `svg_data`, find its `<svg>` root and hand it to `f`: the one
/// place every entry point here reads a document.
fn with_svg_root<R>(
    svg_data: &[u8],
    f: impl FnOnce(&azul_core::xml::XmlNode) -> R,
) -> Result<R, String> {
    let svg_str =
        core::str::from_utf8(svg_data).map_err(|e| format!("SVG is not valid UTF-8: {e}"))?;
    let nodes =
        crate::xml::parse_xml_string(svg_str).map_err(|e| format!("XML parse error: {e}"))?;
    let node_slice: &[azul_core::xml::XmlNodeChild] = nodes.as_ref();
    let svg_node = node_slice
        .iter()
        .find_map(|n| match n {
            azul_core::xml::XmlNodeChild::Element(e)
                if e.node_type.as_str().eq_ignore_ascii_case("svg") =>
            {
                Some(e)
            }
            _ => None,
        })
        .ok_or_else(|| "No <svg> root element found".to_string())?;
    Ok(f(svg_node))
}

/// Rasterise a document into a fresh `target_width` x `target_height` pixmap
/// filled with `background` first, the viewBox scaled to fit.
fn rasterize_svg(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
    background: (u8, u8, u8, u8),
    paint: &SvgPaintContext,
) -> Result<AzulPixmap, String> {
    rasterize_svg_with(
        svg_data,
        target_width,
        target_height,
        background,
        paint,
        SvgText::for_document,
    )
}

/// [`rasterize_svg`] with the document's text drawn by the painter `text`
/// makes for its `<svg>` root.
fn rasterize_svg_with(
    svg_data: &[u8],
    target_width: u32,
    target_height: u32,
    background: (u8, u8, u8, u8),
    paint: &SvgPaintContext,
    text: impl FnOnce(&azul_core::xml::XmlNode) -> SvgText,
) -> Result<AzulPixmap, String> {
    with_svg_root(svg_data, |svg_node| -> Result<AzulPixmap, String> {
        // Parse viewBox for coordinate mapping. An ABSENT viewBox is
        // `0 0 <width> <height>` (SVG's own sizing rule), not "the target's
        // pixels": an icon written `width="16" height="16"` rasterised at 2x
        // would otherwise draw its 16 units into a quarter of the image.
        let vb = parse_viewbox(svg_node).or_else(|| {
            match (svg_length(svg_node, "width"), svg_length(svg_node, "height")) {
                (Some(w), Some(h)) => Some((0.0, 0.0, f64::from(w), f64::from(h))),
                _ => None,
            }
        });
        let (vb_x, vb_y, vb_w, vb_h) =
            vb.unwrap_or_else(|| (0.0, 0.0, f64::from(target_width), f64::from(target_height)));
        let scale = (f64::from(target_width) / vb_w).min(f64::from(target_height) / vb_h);
        let root_transform =
            TransAffine::new_custom(scale, 0.0, 0.0, scale, -vb_x * scale, -vb_y * scale);

        // `AzulPixmap::new` starts OPAQUE WHITE, so the backdrop is always
        // painted explicitly - transparent included.
        let mut pixmap = AzulPixmap::new(target_width, target_height)
            .ok_or_else(|| "Failed to create pixmap".to_string())?;
        let (r, g, b, a) = background;
        pixmap.fill(r, g, b, a);
        let budget = SvgBudget::new(ContentLimits::standard(), pixel_count(&pixmap));
        render_svg_group_inner(
            svg_node,
            &mut pixmap,
            &root_transform,
            &SvgInheritedStyle::default(),
            None,
            paint,
            &mut text(svg_node),
            &SvgDoc::of(svg_node, budget),
        );
        Ok(pixmap)
    })?
}

/// The size an SVG document asks to be drawn at, in user units: its
/// `width` / `height` (a bare number or `px`), else its viewBox's. `None`
/// when it states neither or does not parse.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // user units are f32 everywhere else
pub fn svg_natural_size(svg_data: &[u8]) -> Option<(f32, f32)> {
    with_svg_root(svg_data, |svg| {
        match (svg_length(svg, "width"), svg_length(svg, "height")) {
            (Some(w), Some(h)) => Some((w, h)),
            _ => parse_viewbox(svg)
                .map(|(_, _, w, h)| (w as f32, h as f32))
                .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0),
        }
    })
    .ok()
    .flatten()
}

/// A positive, finite `width` / `height` of the `<svg>` element, as a bare
/// number or in `px` (a percentage or another unit states no size).
fn svg_length(svg: &azul_core::xml::XmlNode, key: &str) -> Option<f32> {
    let value = svg.attributes.get_key(key)?;
    let value = value.as_str().trim();
    let value = value.strip_suffix("px").unwrap_or(value).trim();
    value
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite() && *n > 0.0)
}

/// Is every paint of the document `currentColor` (or `none`), with at least
/// one `currentColor`? Then it is one colour on alpha - an icon that follows
/// its host's `color` exactly when flooded through its alpha. A shape
/// without a `fill` is black (SVG's default), a literal colour, so it does
/// not count.
#[must_use]
pub fn svg_uses_only_current_color(svg_data: &[u8]) -> bool {
    /// `Some(saw_current_color)` while every paint so far qualifies.
    fn walk(
        node: &azul_core::xml::XmlNode,
        fill: Option<&str>,
        stroke: Option<&str>,
    ) -> Option<bool> {
        use azul_core::xml::XmlNodeChild;

        let own_fill = presentation_property(node, "fill");
        let own_stroke = presentation_property(node, "stroke");
        let fill = own_fill.as_deref().or(fill);
        let stroke = own_stroke.as_deref().or(stroke);
        let is_current = |v: &str| v.trim().eq_ignore_ascii_case("currentcolor");
        let is_none = |v: &str| v.trim().eq_ignore_ascii_case("none");

        let tag = node.node_type.as_str().to_lowercase();
        let mut saw = false;
        if matches!(
            tag.as_str(),
            "path" | "circle" | "rect" | "ellipse" | "line" | "polygon" | "polyline"
        ) {
            match fill {
                Some(f) if is_current(f) => saw = true,
                Some(f) if is_none(f) => {}
                _ => return None, // a literal colour, or SVG's default black
            }
            match stroke {
                Some(s) if is_current(s) => saw = true,
                Some(s) if is_none(s) => {}
                None => {}
                Some(_) => return None,
            }
        }
        for child in node.children.as_ref() {
            if let XmlNodeChild::Element(e) = child {
                saw |= walk(e, fill, stroke)?;
            }
        }
        Some(saw)
    }
    with_svg_root(svg_data, |svg| walk(svg, None, None))
        .ok()
        .flatten()
        .unwrap_or(false)
}

#[cfg(all(feature = "std", feature = "xml"))]
fn parse_viewbox(node: &azul_core::xml::XmlNode) -> Option<(f64, f64, f64, f64)> {
    let vb = node
        .attributes
        .get_key("viewbox")
        .or_else(|| node.attributes.get_key("viewBox"))?;
    let nums: Vec<f64> = vb
        .as_str()
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    if nums.len() == 4 {
        Some((nums[0], nums[1], nums[2], nums[3]))
    } else {
        None
    }
}

/// How the rasteriser paints what is not a literal colour - and the literal
/// colours the caller wants swapped. The default paints every document as
/// written, with `currentColor` black.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SvgPaintContext {
    /// What `currentColor` paints: the `color` the HOST gives the document
    /// (an icon's cascaded CSS colour). `None` is black, the initial
    /// `color`. A `color` attribute inside the document still wins below the
    /// element that sets it.
    pub current_color: Option<ColorU>,
    /// Literal paints drawn as others, `(from, to)` matched on RGB - an
    /// icon's palette remap. Applies to SVG's implicit black fill too (a
    /// literal paint the author left out), never to `currentColor`.
    pub palette: Vec<(ColorU, ColorU)>,
}

/// SVG's initial paint: opaque black.
static SVG_BLACK: Rgba8 = Rgba8 {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};

impl SvgPaintContext {
    /// A literal paint after the palette: the replacement's colour, at the
    /// literal's alpha times the replacement's.
    #[allow(clippy::cast_possible_truncation)] // (a * b) / 255 <= 255
    fn remap(&self, c: Rgba8) -> Rgba8 {
        self.palette
            .iter()
            .find(|(from, _)| from.r == c.r && from.g == c.g && from.b == c.b)
            .map_or(c, |(_, to)| Rgba8 {
                r: to.r,
                g: to.g,
                b: to.b,
                a: ((u16::from(to.a) * u16::from(c.a)) / 255) as u8,
            })
    }

    /// A `fill` / `stroke` value as a colour. `currentColor` is the inherited
    /// `color` property - the document's own (`color`, a literal, so it goes
    /// through the palette) first, then the host's - and a literal colour
    /// goes through the palette.
    fn resolve(&self, value: &str, color: Option<&str>) -> Option<Rgba8> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("currentcolor") {
            let own = color
                .filter(|c| !c.trim().eq_ignore_ascii_case("currentcolor"))
                .and_then(parse_svg_color)
                .map(|c| self.remap(c));
            return Some(own.unwrap_or_else(|| {
                self.current_color.map_or(SVG_BLACK, |c| Rgba8 {
                    r: c.r,
                    g: c.g,
                    b: c.b,
                    a: c.a,
                })
            }));
        }
        parse_svg_color(value).map(|c| self.remap(c))
    }
}

/// Inherited SVG style (fill, stroke and the stroke's properties) that
/// cascades from parent groups.
#[cfg(all(feature = "std", feature = "xml"))]
#[derive(Clone, Default)]
struct SvgInheritedStyle {
    fill: Option<String>,   // None = not set (inherit default black)
    stroke: Option<String>, // None = not set (inherit default none)
    stroke_width: Option<f64>,
    stroke_linecap: Option<String>,   // None = `butt`
    stroke_linejoin: Option<String>,  // None = `miter`
    stroke_miterlimit: Option<f64>,   // None = 4
    stroke_dasharray: Option<String>, // None = `none` (a solid stroke)
    stroke_dashoffset: Option<f64>,   // None = 0
}

/// How an SVG shape's outline is stroked (SVG 2 s13.5): the width, the
/// caps, the joins and the dash pattern, each from the element or the
/// groups it inherits from.
#[cfg(all(feature = "std", feature = "xml"))]
struct SvgStrokeStyle {
    width: f64,
    cap: agg_rust::math_stroke::LineCap,
    join: agg_rust::math_stroke::LineJoin,
    miter_limit: f64,
    /// `(dash, gap)` pairs; empty = a solid stroke.
    dashes: Vec<(f64, f64)>,
    dash_offset: f64,
}

#[cfg(all(feature = "std", feature = "xml"))]
impl SvgStrokeStyle {
    /// The stroke of `node` under the inherited `style`.
    fn of(node: &azul_core::xml::XmlNode, style: &SvgInheritedStyle) -> Self {
        use agg_rust::math_stroke::{LineCap, LineJoin};
        let number = |name: &str| {
            presentation_property(node, name)
                .and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let cap = match presentation_property(node, "stroke-linecap")
            .or_else(|| style.stroke_linecap.clone())
            .as_deref()
            .map(str::trim)
        {
            Some("round") => LineCap::Round,
            Some("square") => LineCap::Square,
            _ => LineCap::Butt,
        };
        let join = match presentation_property(node, "stroke-linejoin")
            .or_else(|| style.stroke_linejoin.clone())
            .as_deref()
            .map(str::trim)
        {
            Some("round") => LineJoin::Round,
            Some("bevel") => LineJoin::Bevel,
            // SVG 2's `miter-clip`: the miter cut off at the limit.
            Some("miter-clip") => LineJoin::Miter,
            // `miter` (and `arcs`, which falls back to it): a bevel once the
            // miter exceeds the limit - AGG's "revert", made for SVG / PDF.
            _ => LineJoin::MiterRevert,
        };
        let miter_limit = number("stroke-miterlimit")
            .or(style.stroke_miterlimit)
            .filter(|m| *m >= 1.0)
            .unwrap_or(4.0);
        let dashes = parse_svg_dash_array(
            presentation_property(node, "stroke-dasharray")
                .or_else(|| style.stroke_dasharray.clone())
                .as_deref(),
        );
        Self {
            // As wide as the strokes of `svg_stroke_outline` at most: a round cap is stepped the
            // finer the wider it is, two thousand million points at a width of 1e15.
            width: number("stroke-width")
                .or(style.stroke_width)
                .unwrap_or(1.0)
                .clamp(-MAX_STROKE_WIDTH_PX, MAX_STROKE_WIDTH_PX),
            cap,
            join,
            miter_limit,
            dashes,
            dash_offset: number("stroke-dashoffset")
                .or(style.stroke_dashoffset)
                .unwrap_or(0.0),
        }
    }

    /// Set the width, caps and joins on an AGG stroker.
    fn configure<VS: agg_rust::basics::VertexSource>(&self, stroke: &mut ConvStroke<VS>) {
        stroke.set_width(self.width);
        stroke.set_line_cap(self.cap);
        stroke.set_line_join(self.join);
        stroke.set_miter_limit(self.miter_limit);
    }

    /// The dash pattern on an AGG dasher, its offset folded into one period
    /// (the dasher walks the offset dash by dash).
    fn dash<VS: agg_rust::basics::VertexSource>(
        &self,
        dasher: &mut agg_rust::conv_dash::ConvDash<VS>,
    ) {
        for &(dash, gap) in &self.dashes {
            dasher.add_dash(dash, gap);
        }
        dasher.dash_start(self.dash_offset.rem_euclid(self.dash_period()));
    }

    /// How long the pattern is before it begins again.
    fn dash_period(&self) -> f64 {
        self.dashes.iter().map(|(d, g)| d + g).sum()
    }
}

/// `stroke-dasharray` as `(dash, gap)` pairs (SVG 2 s13.5.6): lengths
/// separated by commas and / or spaces, an odd list repeated to make it even.
/// EMPTY - a solid stroke - for `none`, a negative or unreadable entry, a
/// pattern whose lengths sum to (almost) zero (the dasher would emit a vertex
/// per period of nothing), or more pairs than AGG's dasher holds (16).
#[cfg(all(feature = "std", feature = "xml"))]
fn parse_svg_dash_array(value: Option<&str>) -> Vec<(f64, f64)> {
    let Some(value) = value.map(str::trim) else {
        return Vec::new();
    };
    if value.is_empty() || value == "none" {
        return Vec::new();
    }
    let mut lengths = Vec::new();
    for part in value.split(|c: char| c == ',' || c.is_whitespace()) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.trim_end_matches("px").parse::<f64>() {
            Ok(v) if v.is_finite() && v >= 0.0 => lengths.push(v),
            _ => return Vec::new(),
        }
    }
    if lengths.len() % 2 == 1 {
        lengths.extend_from_within(..);
    }
    let period: f64 = lengths.iter().sum();
    if period < 1e-3 || lengths.len() > 32 {
        return Vec::new();
    }
    lengths.as_chunks::<2>().0.iter().map(|p| (*p).into()).collect()
}

#[cfg(all(feature = "std", feature = "xml"))]
#[cfg_attr(not(test), allow(dead_code))] // the unpainted entry point the tests drive
fn render_svg_group(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    parent_transform: &TransAffine,
) {
    render_svg_group_painted(node, pixmap, parent_transform, &SvgPaintContext::default());
}

/// [`render_svg_group`] with the host's paints ([`SvgPaintContext`]).
#[cfg(all(feature = "std", feature = "xml"))]
fn render_svg_group_painted(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    parent_transform: &TransAffine,
    paint: &SvgPaintContext,
) {
    let budget = SvgBudget::new(ContentLimits::standard(), pixel_count(pixmap));
    render_svg_group_inner(
        node,
        pixmap,
        parent_transform,
        &SvgInheritedStyle::default(),
        None,
        paint,
        &mut SvgText::for_document(node),
        &SvgDoc::of(node, budget),
    );
}

/// One presentation property of an element, `style="..."` first.
///
/// SVG lets the same property be written two ways - as an XML attribute
/// (`fill="#fff"`) or as a declaration inside `style` (`style="fill:#fff"`) -
/// and CSS says the `style` one wins. Reading only the attribute is not a
/// partial implementation, it is a WRONG one: an element that states its paint
/// only in `style` reads as unstated and falls through to the SVG default
/// (opaque black). Every Breeze icon is authored that way
/// (`style="fill:currentColor;fill-opacity:1;stroke:none"`), so every themed
/// icon came out black regardless of the palette it was tinted with.
///
/// A hand-written scan rather than the CSS parser: this is a semicolon list of
/// `name:value` with no selectors, nesting or at-rules, and the rasteriser
/// runs before any cascade exists.
#[cfg(all(feature = "std", feature = "xml"))]
fn style_property(node: &azul_core::xml::XmlNode, name: &str) -> Option<String> {
    let style = node.attributes.get_key("style")?;
    for decl in style.as_str().split(';') {
        let (key, value) = decl.split_once(':')?;
        if key.trim() == name {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// [`style_property`], falling back to the plain XML attribute.
#[cfg(all(feature = "std", feature = "xml"))]
fn presentation_property(node: &azul_core::xml::XmlNode, name: &str) -> Option<String> {
    style_property(node, name).or_else(|| {
        node.attributes
            .get_key(name)
            .map(|s| s.as_str().to_string())
    })
}

/// [`render_svg_group_painted`] with an explicit inherited style and no
/// host paints.
#[cfg(all(feature = "std", feature = "xml"))]
#[cfg_attr(not(test), allow(dead_code))] // the tests drive an explicit parent style
fn render_svg_group_with_style(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    parent_transform: &TransAffine,
    parent_style: &SvgInheritedStyle,
) {
    let budget = SvgBudget::new(ContentLimits::standard(), pixel_count(pixmap));
    render_svg_group_inner(
        node,
        pixmap,
        parent_transform,
        parent_style,
        None,
        &SvgPaintContext::default(),
        &mut SvgText::for_document(node),
        &SvgDoc::of(node, budget),
    );
}

#[cfg(all(feature = "std", feature = "xml"))]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
// (one branch per case)
#[allow(clippy::too_many_arguments)]
fn render_svg_group_inner(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    parent_transform: &TransAffine,
    parent_style: &SvgInheritedStyle,
    parent_color: Option<&str>,
    paint: &SvgPaintContext,
    text: &mut SvgText,
    doc: &SvgDoc<'_>,
) {
    use azul_core::xml::XmlNodeChild;

    // A node's own transform maps its user space into its parent's: it
    // applies FIRST, the parent's after (`multiply`). `premultiply` ran the
    // parent's first - an element moved inside a page scaled 2x moved by
    // half as much as it should.
    let group_transform = node
        .attributes
        .get_key("transform")
        .map_or(*parent_transform, |t| {
            let mut tf = parse_svg_transform(t.as_str());
            tf.multiply(parent_transform);
            tf
        });

    // Inherit style from this group's attributes
    let inherit = |name: &str, parent: &Option<String>| {
        presentation_property(node, name).or_else(|| parent.clone())
    };
    let inherit_number = |name: &str, parent: Option<f64>| {
        presentation_property(node, name)
            .and_then(|s| s.trim().trim_end_matches("px").trim().parse().ok())
            .or(parent)
    };
    let group_style = SvgInheritedStyle {
        fill: inherit("fill", &parent_style.fill),
        stroke: inherit("stroke", &parent_style.stroke),
        stroke_width: inherit_number("stroke-width", parent_style.stroke_width),
        stroke_linecap: inherit("stroke-linecap", &parent_style.stroke_linecap),
        stroke_linejoin: inherit("stroke-linejoin", &parent_style.stroke_linejoin),
        stroke_miterlimit: inherit_number("stroke-miterlimit", parent_style.stroke_miterlimit),
        stroke_dasharray: inherit("stroke-dasharray", &parent_style.stroke_dasharray),
        stroke_dashoffset: inherit_number("stroke-dashoffset", parent_style.stroke_dashoffset),
    };
    // `color`, the property `currentColor` reads, inherits like the paints.
    let group_color =
        presentation_property(node, "color").or_else(|| parent_color.map(str::to_string));

    for child in node.children.as_ref() {
        let XmlNodeChild::Element(child_node) = child else {
            continue;
        };
        if doc.budget.room() == Room::Spent {
            return;
        }

        let tag = child_node.node_type.as_str().to_lowercase();

        // A group or an element that blends (`mix-blend-mode`), or a group
        // at an `opacity` below 1, is drawn on its own - onto transparent
        // pixels - and then put onto what is below it as one picture
        // (Compositing and Blending s3.2: such an element is a group that
        // composites as a whole).
        let blend = svg_mix_blend_mode(child_node);
        let group_opacity = match tag.as_str() {
            "g" | "svg" | "use" => svg_opacity(child_node),
            // A shape's `opacity` multiplies its fill and stroke (below).
            _ => 1.0,
        };
        if blend != StyleMixBlendMode::Normal || group_opacity < 1.0 {
            if group_opacity <= 0.0 {
                continue;
            }
            match doc.budget.open_layer(pixel_count(pixmap)) {
                GroupSurface::OwnLayer => {
                    if let Some(mut layer) =
                        AzulPixmap::new_transparent(pixmap.width, pixmap.height)
                    {
                        render_svg_child(
                            child_node,
                            &tag,
                            &mut layer,
                            &group_transform,
                            &group_style,
                            group_color.as_deref(),
                            paint,
                            text,
                            doc,
                        );
                        blend_premultiplied(
                            pixmap.data_mut(),
                            layer.data(),
                            group_opacity as f32,
                            blend,
                        );
                    }
                    doc.budget.close_layer();
                    continue;
                }
                GroupSurface::Below => {}
            }
        }
        render_svg_child(
            child_node,
            &tag,
            pixmap,
            &group_transform,
            &group_style,
            group_color.as_deref(),
            paint,
            text,
            doc,
        );
    }
}

/// `opacity` of an element, 0..1 (1 when absent or unreadable).
#[cfg(all(feature = "std", feature = "xml"))]
fn svg_opacity(node: &azul_core::xml::XmlNode) -> f64 {
    presentation_property(node, "opacity")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|o| o.is_finite())
        .map_or(1.0, |o| o.clamp(0.0, 1.0))
}

/// `mix-blend-mode` of an element (a property, so `style="..."` or the
/// attribute); `normal` when absent or unknown.
#[cfg(all(feature = "std", feature = "xml"))]
fn svg_mix_blend_mode(node: &azul_core::xml::XmlNode) -> StyleMixBlendMode {
    presentation_property(node, "mix-blend-mode")
        .and_then(|v| azul_css::props::style::effects::parsers::parse_style_mix_blend_mode(&v).ok())
        .unwrap_or_default()
}

/// One child element of a group, drawn into `pixmap` under the group's
/// transform, style and colour.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(clippy::too_many_arguments)]
fn render_svg_child(
    child_node: &azul_core::xml::XmlNode,
    tag: &str,
    pixmap: &mut AzulPixmap,
    group_transform: &TransAffine,
    group_style: &SvgInheritedStyle,
    group_color: Option<&str>,
    paint: &SvgPaintContext,
    text: &mut SvgText,
    doc: &SvgDoc<'_>,
) {
    if doc.budget.enter() == Room::Spent {
        return;
    }
    match tag {
        "g" | "svg" | "a" | "switch" => {
            render_svg_group_inner(
                child_node,
                pixmap,
                group_transform,
                group_style,
                group_color,
                paint,
                text,
                doc,
            );
        }
        "text" => {
            draw_text_element(
                child_node,
                pixmap,
                group_transform,
                group_style,
                group_color,
                paint,
                text,
                doc,
            );
        }
        "path" | "circle" | "rect" | "ellipse" | "line" | "polygon" | "polyline" => {
            draw_svg_shape(
                child_node,
                pixmap,
                group_transform,
                group_style,
                group_color,
                paint,
                text,
                doc,
            );
        }
        "use" => draw_svg_use(
            child_node,
            pixmap,
            group_transform,
            group_style,
            group_color,
            paint,
            text,
            doc,
        ),
        "image" => draw_svg_image(child_node, pixmap, group_transform, doc),
        // Never drawn where they stand (SVG 2 s5.6 ff.): definitions, drawn
        // only where a `<use>` (or a paint) references them, and what is
        // not a picture at all - a stylesheet (its `@font-face`s were read
        // when the document's text painter was made), metadata, scripts.
        // A `<symbol>` is drawn through a `<use>` only.
        "defs" | "symbol" | "style" | "title" | "desc" | "metadata" | "script" | "clippath"
        | "mask" | "marker" | "pattern" | "lineargradient" | "radialgradient" | "filter"
        | "foreignobject" | "view" | "cursor" => {}
        _ => {
            // Recurse into unknown containers
            render_svg_group_inner(
                child_node,
                pixmap,
                group_transform,
                group_style,
                group_color,
                paint,
                text,
                doc,
            );
        }
    }
    doc.budget.leave();
}

/// An element that others can name, and what drawing it costs: the [`element_weight`]s of it
/// and of all elements inside it.
#[cfg(all(feature = "std", feature = "xml"))]
#[derive(Clone, Copy)]
struct SvgPart<'a> {
    node: &'a azul_core::xml::XmlNode,
    weight: usize,
}

/// The pixels of a picture.
#[cfg(all(feature = "std", feature = "xml"))]
fn pixel_count(pixmap: &AzulPixmap) -> u64 {
    u64::from(pixmap.width) * u64::from(pixmap.height)
}

/// What a document's elements can reference: its elements by `id`.
#[cfg(all(feature = "std", feature = "xml"))]
struct SvgDoc<'a> {
    ids: alloc::collections::BTreeMap<&'a str, SvgPart<'a>>,
    /// What is still painted of this document.
    budget: SvgBudget,
    /// `<use>`s being drawn inside each other: a reference cycle (an element
    /// using itself or its ancestor) stops at [`SvgDoc::MAX_USE_DEPTH`].
    use_depth: core::cell::Cell<u32>,
}

#[cfg(all(feature = "std", feature = "xml"))]
impl<'a> SvgDoc<'a> {
    const MAX_USE_DEPTH: u32 = 16;

    /// The elements under `root` (itself included) by their `id`; the first
    /// one wins where two share an id.
    fn of(root: &'a azul_core::xml::XmlNode, budget: SvgBudget) -> Self {
        /// Returns the weight of `node` with everything inside it.
        fn walk<'a>(
            node: &'a azul_core::xml::XmlNode,
            ids: &mut alloc::collections::BTreeMap<&'a str, SvgPart<'a>>,
        ) -> usize {
            use alloc::collections::btree_map::Entry;

            let id = node.attributes.get_key("id").map(|id| id.as_str());
            // Its place is taken before the children are walked: the outer one is the first.
            let own = id.and_then(|id| match ids.entry(id) {
                Entry::Vacant(place) => {
                    place.insert(SvgPart { node, weight: 0 });
                    Some(id)
                }
                Entry::Occupied(_) => None,
            });
            let mut weight = element_weight(node);
            for child in node.children.as_ref() {
                if let azul_core::xml::XmlNodeChild::Element(e) = child {
                    weight = weight.saturating_add(walk(e, ids));
                }
            }
            if let Some(part) = own.and_then(|id| ids.get_mut(id)) {
                part.weight = weight;
            }
            weight
        }
        let mut ids = alloc::collections::BTreeMap::new();
        walk(root, &mut ids);
        Self {
            ids,
            budget,
            use_depth: core::cell::Cell::new(0),
        }
    }

    /// The paint server a `fill` / `stroke` value names: `url(#id)`, with or
    /// without quotes and a fallback after it.
    fn paint_server(&self, value: &str) -> Option<SvgPart<'a>> {
        let inner = value.trim().strip_prefix("url(")?;
        let id = inner[..inner.find(')')?]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        self.ids.get(id.strip_prefix('#')?).copied()
    }

    /// The element an `href` / `xlink:href` of `node` names (`#id`).
    fn referenced(&self, node: &azul_core::xml::XmlNode) -> Option<SvgPart<'a>> {
        let href = node
            .attributes
            .get_key("href")
            .or_else(|| node.attributes.get_key("xlink:href"))?;
        self.ids
            .get(href.as_str().trim().strip_prefix('#')?)
            .copied()
    }
}

/// `<use>` (SVG 2 s5.6): the referenced element drawn as if it stood in a
/// `<g>` in the `<use>`'s place, with the `<use>`'s attributes (it inherits
/// from the `<use>`, not from where it is defined) and its transform
/// followed by `translate(x, y)`. A `<symbol>` is drawn as a nested `<svg>`:
/// its `viewBox` fitted into the `<use>`'s `width` x `height`.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(clippy::too_many_arguments)]
fn draw_svg_use(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    group_transform: &TransAffine,
    group_style: &SvgInheritedStyle,
    group_color: Option<&str>,
    paint: &SvgPaintContext,
    text: &mut SvgText,
    doc: &SvgDoc<'_>,
) {
    use azul_core::{
        window::AzStringPair,
        xml::{XmlAttributeMap, XmlNode, XmlNodeChild},
    };
    let Some(SvgPart {
        node: target,
        weight,
    }) = doc.referenced(node)
    else {
        return;
    };
    if doc.use_depth.get() >= SvgDoc::MAX_USE_DEPTH || doc.budget.repeat(weight) == Room::Spent {
        return;
    }
    let (x, y) = (attr_f64(node, "x"), attr_f64(node, "y"));
    // The `<use>` as a `<g>`: its attributes but `x`, `y`, `width`,
    // `height` and the reference, its transform followed by the move.
    let mut transform = node
        .attributes
        .get_key("transform")
        .map_or_default(|t| t.as_str().to_string());
    if x != 0.0 || y != 0.0 {
        use core::fmt::Write as _;
        let _ = write!(transform, " translate({x} {y})");
    }
    let mut attributes: Vec<AzStringPair> = node
        .attributes
        .inner
        .as_ref()
        .iter()
        .filter(|a| {
            !matches!(
                a.key.as_str(),
                "x" | "y" | "width" | "height" | "href" | "xlink:href" | "transform"
            )
        })
        .cloned()
        .collect();
    if !transform.trim().is_empty() {
        attributes.push(AzStringPair {
            key: "transform".into(),
            value: transform.into(),
        });
    }
    let content = if target.node_type.as_str().eq_ignore_ascii_case("symbol") {
        // The symbol's children inside a `<g>` that fits its viewBox into
        // the use's box (no viewBox: user units as they are).
        let mut inner: Vec<AzStringPair> = target
            .attributes
            .inner
            .as_ref()
            .iter()
            .filter(|a| {
                !matches!(
                    a.key.as_str(),
                    "id" | "viewBox" | "x" | "y" | "width" | "height"
                )
            })
            .cloned()
            .collect();
        if let Some((vx, vy, vw, vh)) = parse_viewbox(target) {
            let w = node
                .attributes
                .get_key("width")
                .and_then(|v| v.as_str().trim().parse::<f64>().ok())
                .unwrap_or(vw);
            let h = node
                .attributes
                .get_key("height")
                .and_then(|v| v.as_str().trim().parse::<f64>().ok())
                .unwrap_or(vh);
            if vw > 0.0 && vh > 0.0 {
                // xMidYMid meet, the default `preserveAspectRatio`
                let scale = (w / vw).min(h / vh);
                let (dx, dy) = ((w - vw * scale) / 2.0, (h - vh * scale) / 2.0);
                inner.push(AzStringPair {
                    key: "transform".into(),
                    value: format!(
                        "translate({} {}) scale({scale}) translate({} {})",
                        dx, dy, -vx, -vy
                    )
                    .into(),
                });
            }
        }
        XmlNode {
            node_type: "g".into(),
            attributes: XmlAttributeMap {
                inner: inner.into(),
            },
            children: target.children.clone(),
        }
    } else {
        target.clone()
    };
    let group = XmlNode {
        node_type: "g".into(),
        attributes: XmlAttributeMap {
            inner: attributes.into(),
        },
        children: vec![XmlNodeChild::Element(content)].into(),
    };
    doc.use_depth.set(doc.use_depth.get() + 1);
    render_svg_child(
        &group,
        "g",
        pixmap,
        group_transform,
        group_style,
        group_color,
        paint,
        text,
        doc,
    );
    doc.use_depth.set(doc.use_depth.get() - 1);
}

/// `<image>` with a `data:` URI (a PNG, or with `image_decoding` any image
/// the image crate reads): the picture fitted into `x`, `y`, `width`,
/// `height` (`xMidYMid meet`; `width` / `height` default to the picture's
/// size), under the element's transform. Images by URL are not fetched.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::many_single_char_names
)] // image sizes, opacity; x, y, w, h as SVG names them
fn draw_svg_image(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    group_transform: &TransAffine,
    doc: &SvgDoc<'_>,
) {
    let Some(href) = node
        .attributes
        .get_key("href")
        .or_else(|| node.attributes.get_key("xlink:href"))
    else {
        return;
    };
    let Some(image) = decode_data_uri_image(href.as_str()) else {
        return;
    };
    // Unpacked, and at most the whole picture below painted with it.
    doc.budget.painted(pixel_count(&image));
    doc.budget.painted(pixel_count(pixmap));
    let (iw, ih) = (f64::from(image.width), f64::from(image.height));
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let length = |key: &str, default: f64| {
        node.attributes
            .get_key(key)
            .and_then(|v| v.as_str().trim().trim_end_matches("px").parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(default)
    };
    let (x, y) = (attr_f64(node, "x"), attr_f64(node, "y"));
    let (w, h) = (length("width", iw), length("height", ih));
    let preserve = node
        .attributes
        .get_key("preserveAspectRatio")
        .map_or_default(|v| v.as_str().trim().to_string());
    let (sx, sy, dx, dy) = if preserve.starts_with("none") {
        (w / iw, h / ih, 0.0, 0.0)
    } else {
        let scale = (w / iw).min(h / ih);
        (scale, scale, (w - iw * scale) / 2.0, (h - ih * scale) / 2.0)
    };
    // Image pixels to the element's user space, then to the target.
    let mut m = TransAffine::new_custom(sx, 0.0, 0.0, sy, x + dx, y + dy);
    let element = node
        .attributes
        .get_key("transform")
        .map_or(*group_transform, |t| {
            let mut tf = parse_svg_transform(t.as_str());
            tf.multiply(group_transform);
            tf
        });
    m.multiply(&element);
    let opacity = svg_opacity(node) as f32;
    blit_pixmap_affine(&image, pixmap, &m, opacity);
}

/// A `data:` URI's image as a premultiplied pixmap.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(clippy::cast_possible_truncation)] // (c * a + 127) / 255 <= 255
fn decode_data_uri_image(uri: &str) -> Option<AzulPixmap> {
    let bytes = crate::data_uri::base64_payload(uri.trim())?;
    let premultiply = |p: &mut AzulPixmap| {
        for px in p.data_mut().as_chunks_mut::<4>().0 {
            let a = u32::from(px[3]);
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    };
    if bytes.starts_with(b"\x89PNG") {
        if let Ok(mut p) = AzulPixmap::decode_png(&bytes) {
            premultiply(&mut p);
            return Some(p);
        }
    }
    #[cfg(feature = "image_decoding")]
    {
        let format = image::guess_format(&bytes).ok()?;
        let rgba = crate::image::decode::load_upright(&bytes, format).ok()?.to_rgba8();
        let (w, h) = rgba.dimensions();
        let mut p = AzulPixmap::new(w, h)?;
        p.data_mut().copy_from_slice(rgba.as_raw());
        premultiply(&mut p);
        return Some(p);
    }
    #[allow(unreachable_code)]
    None
}

/// A basic shape (`path`, `circle`, `rect`, `ellipse`, `line`, `polygon`,
/// `polyline`): its fill, then its stroke.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_arguments,
    clippy::too_many_lines
)] // alpha clamped to 0..=255
fn draw_svg_shape(
    child_node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    group_transform: &TransAffine,
    group_style: &SvgInheritedStyle,
    group_color: Option<&str>,
    paint: &SvgPaintContext,
    text: &mut SvgText,
    doc: &SvgDoc<'_>,
) {
    let group_transform = *group_transform;
    let group_color = group_color.map(str::to_string);
    let Some(path_storage) = build_agg_path(child_node) else {
        return;
    };
    let bbox = path_bounds(&path_storage);
    let length = polygon_length(&path_storage);
    let points = path_storage.total_vertices() as u64;

    // Flatten bezier curves into line segments for the rasterizer
    let mut curved = agg_rust::conv_curve::ConvCurve::new(path_storage);

    // Per-element transform
    let elem_transform = child_node
        .attributes
        .get_key("transform")
        .map_or(group_transform, |t| {
            let mut tf = parse_svg_transform(t.as_str());
            tf.multiply(&group_transform);
            tf
        });

    let elem_color = presentation_property(child_node, "color").or_else(|| group_color.clone());

    // Fill: element overrides group
    let fill_attr = presentation_property(child_node, "fill").or_else(|| group_style.fill.clone());
    let fill_color = match fill_attr.as_deref() {
        Some("none") => None,
        Some(c) => paint.resolve(c, elem_color.as_deref()),
        None => Some(paint.remap(SVG_BLACK)), // SVG default
    };

    let fill_opacity = presentation_property(child_node, "fill-opacity")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1.0);

    let opacity = presentation_property(child_node, "opacity")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1.0);

    let rule = match presentation_property(child_node, "fill-rule").as_deref() {
        Some("evenodd") => FillingRule::EvenOdd,
        _ => FillingRule::NonZero,
    };
    if let Some(mut color) = fill_color {
        color.a = (f64::from(color.a) * fill_opacity * opacity).min(255.0) as u8;
        let mut transformed = ConvTransform::new(&mut curved, elem_transform);
        doc.budget.painted(agg_fill_path_counted(
            pixmap,
            &mut transformed,
            &color,
            rule,
        ));
    } else if let Some(pattern) = fill_attr
        .as_deref()
        .and_then(|f| doc.paint_server(f))
        .filter(|part| part.node.node_type.as_str().eq_ignore_ascii_case("pattern"))
    {
        let mut transformed = ConvTransform::new(&mut curved, elem_transform);
        fill_svg_pattern(
            pattern,
            bbox,
            &mut transformed,
            &elem_transform,
            rule,
            fill_opacity * opacity,
            pixmap,
            paint,
            text,
            doc,
        );
    }

    // Stroke: element overrides group
    let stroke_attr =
        presentation_property(child_node, "stroke").or_else(|| group_style.stroke.clone());
    let stroke_color = match stroke_attr.as_deref() {
        Some("none") | None => None,
        Some(c) => paint.resolve(c, elem_color.as_deref()),
    };

    if let Some(mut color) = stroke_color {
        let stroke_opacity = presentation_property(child_node, "stroke-opacity")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(1.0);
        color.a = (f64::from(color.a) * stroke_opacity * opacity).min(255.0) as u8;

        // The stroke in user space (dashed, then outlined),
        // then the element's transform.
        let stroke = SvgStrokeStyle::of(child_node, group_style);
        let dashes = if stroke.dashes.is_empty() {
            Dashes::DrawnSolid
        } else {
            doc.budget
                .dashes(length, stroke.dash_period(), stroke.dashes.len())
        };
        // Every point of the path is a corner, every dash has two ends.
        let corners = match dashes {
            Dashes::DrawnSolid => points,
            Dashes::Walked(count) => points.saturating_add(count.saturating_mul(2)),
        };
        if doc.budget.outline(corners, stroke.width) == Room::Spent {
            return;
        }
        let nonzero = FillingRule::NonZero;
        let painted = match dashes {
            Dashes::DrawnSolid => {
                let mut conv_stroke = ConvStroke::new(&mut curved);
                stroke.configure(&mut conv_stroke);
                let mut transformed = ConvTransform::new(&mut conv_stroke, elem_transform);
                agg_fill_path_counted(pixmap, &mut transformed, &color, nonzero)
            }
            Dashes::Walked(_) => {
                let mut dashed = agg_rust::conv_dash::ConvDash::new(&mut curved);
                stroke.dash(&mut dashed);
                let mut conv_stroke = ConvStroke::new(&mut dashed);
                stroke.configure(&mut conv_stroke);
                let mut transformed = ConvTransform::new(&mut conv_stroke, elem_transform);
                agg_fill_path_counted(pixmap, &mut transformed, &color, nonzero)
            }
        };
        doc.budget.painted(painted);
    }
}

/// The bounding box `(x, y, width, height)` of a path's points, in its own
/// user space (curve control points included).
#[cfg(all(feature = "std", feature = "xml"))]
fn path_bounds(path: &PathStorage) -> (f64, f64, f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let (mut x, mut y) = (0.0, 0.0);
    for i in 0..path.total_vertices() {
        if agg_rust::basics::is_vertex(path.vertex_idx(i, &mut x, &mut y)) {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x1 < x0 || y1 < y0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (x0, y0, x1 - x0, y1 - y0)
}

/// Fills `shape` (already in device space) with the tiles of a `<pattern>`
/// (SVG 2 s14.3): the tile `x`, `y`, `width`, `height` in the shape's user
/// space (`patternUnits="userSpaceOnUse"`) or as fractions of its bounding
/// box `bbox` (the default, `objectBoundingBox`), under `patternTransform`;
/// the tile's content in user units, fitted by a `viewBox`, or in fractions
/// of the bounding box (`patternContentUnits="objectBoundingBox"`). The tile
/// is drawn once at the device's resolution and repeated, each device pixel
/// of the shape taking the tile pixel it maps to.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::too_many_arguments,
    clippy::too_many_lines
)] // device pixel indices and a tile size clamped to 1..=2048; x, y, w, h as SVG names them
fn fill_svg_pattern(
    part: SvgPart<'_>,
    bbox: (f64, f64, f64, f64),
    shape: &mut dyn agg_rust::basics::VertexSource,
    transform: &TransAffine,
    rule: FillingRule,
    opacity: f64,
    pixmap: &mut AzulPixmap,
    paint: &SvgPaintContext,
    text: &mut SvgText,
    doc: &SvgDoc<'_>,
) {
    if doc.use_depth.get() >= SvgDoc::MAX_USE_DEPTH || opacity.is_nan() || opacity <= 0.0 {
        return;
    }
    let pattern = part.node;
    let attr = |key: &str| {
        pattern
            .attributes
            .get_key(key)
            .map(|v| v.as_str().trim().to_string())
    };
    let number = |key: &str| {
        attr(key)
            .and_then(|v| v.trim_end_matches("px").parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    let (bx, by, bw, bh) = bbox;
    let (mut x, mut y) = (number("x").unwrap_or(0.0), number("y").unwrap_or(0.0));
    let (mut w, mut h) = (
        number("width").unwrap_or(0.0),
        number("height").unwrap_or(0.0),
    );
    if attr("patternUnits").as_deref() != Some("userSpaceOnUse") {
        x = bx + x * bw;
        y = by + y * bh;
        w *= bw;
        h *= bh;
    }
    if w.is_nan() || h.is_nan() || w <= 0.0 || h <= 0.0 {
        return;
    }
    // Tile space (0..w x 0..h) to device space.
    let mut tile_to_device = TransAffine::new_translation(x, y);
    if let Some(t) = attr("patternTransform") {
        tile_to_device.multiply(&parse_svg_transform(&t));
    }
    tile_to_device.multiply(transform);
    if tile_to_device.determinant().abs() < 1e-12 {
        return;
    }
    // The tile in device pixels, at the device's scale.
    let scale = tile_to_device.get_scale().max(1e-6);
    let tw = ((w * scale).ceil() as u32).clamp(1, 2048);
    let th = ((h * scale).ceil() as u32).clamp(1, 2048);
    // The tile, and the shape's mask that is painted and then gone over once.
    doc.budget.painted(u64::from(tw) * u64::from(th));
    doc.budget.painted(pixel_count(pixmap).saturating_mul(2));
    if doc.budget.repeat(part.weight) == Room::Spent {
        return;
    }
    let Some(mut tile) = AzulPixmap::new(tw, th) else {
        return;
    };
    tile.fill(0, 0, 0, 0);
    // The content's units to tile pixels.
    let mut content = if let Some((vx, vy, vw, vh)) = parse_viewbox(pattern) {
        if vw > 0.0 && vh > 0.0 {
            let s = (w / vw).min(h / vh);
            let mut m = TransAffine::new_translation(-vx, -vy);
            m.multiply(&TransAffine::new_scaling_uniform(s));
            m.multiply(&TransAffine::new_translation(
                (w - vw * s) / 2.0,
                (h - vh * s) / 2.0,
            ));
            m
        } else {
            TransAffine::new()
        }
    } else if attr("patternContentUnits").as_deref() == Some("objectBoundingBox") {
        TransAffine::new_scaling(bw, bh)
    } else {
        TransAffine::new()
    };
    content.multiply(&TransAffine::new_scaling(
        f64::from(tw) / w,
        f64::from(th) / h,
    ));
    doc.use_depth.set(doc.use_depth.get() + 1);
    render_svg_group_inner(
        pattern,
        &mut tile,
        &content,
        &SvgInheritedStyle::default(),
        None,
        paint,
        text,
        doc,
    );
    doc.use_depth.set(doc.use_depth.get() - 1);

    // The shape's coverage, then each covered pixel takes its tile pixel.
    let Some(mut mask) = AzulPixmap::new(pixmap.width, pixmap.height) else {
        return;
    };
    mask.fill(0, 0, 0, 0);
    agg_fill_path(&mut mask, shape, &Rgba8::new(255, 255, 255, 255), rule);
    let op = (opacity.min(1.0) * 255.0).round() as u32;
    let (pw, ph) = (pixmap.width as usize, pixmap.height as usize);
    let (twu, thu) = (tw as usize, th as usize);
    let mask = mask.data();
    let tile = tile.data();
    let out = pixmap.data_mut();
    for py in 0..ph {
        for px in 0..pw {
            let i = (py * pw + px) * 4;
            let coverage = u32::from(mask[i + 3]);
            if coverage == 0 {
                continue;
            }
            let (mut u, mut v) = (px as f64 + 0.5, py as f64 + 0.5);
            tile_to_device.inverse_transform(&mut u, &mut v);
            let tu = ((u.rem_euclid(w) / w * f64::from(tw)) as usize).min(twu - 1);
            let tv = ((v.rem_euclid(h) / h * f64::from(th)) as usize).min(thu - 1);
            let t = (tv * twu + tu) * 4;
            let src = [tile[t], tile[t + 1], tile[t + 2], tile[t + 3]];
            blend_over(&mut out[i..i + 4], src, (op * coverage + 127) / 255);
        }
    }
}

/// What draws a document's `<text>`: the faces its `@font-face`s embed and a
/// glyph cache, made once per document.
#[cfg(all(
    feature = "std",
    feature = "xml",
    feature = "text_layout",
    feature = "font_loading"
))]
struct SvgText(SvgTextPainter);

#[cfg(all(
    feature = "std",
    feature = "xml",
    feature = "text_layout",
    feature = "font_loading"
))]
impl SvgText {
    /// The painter for the document under `root`: the fonts of every
    /// `@font-face` in its `<style>` elements (a PDF page's SVG embeds its
    /// fonts as `data:` URIs), by the family each declares, and the
    /// installed fonts for the families it does not embed.
    fn for_document(root: &azul_core::xml::XmlNode) -> Self {
        Self(SvgTextPainter::with_installed_fonts(embedded_faces(root)))
    }

    /// [`Self::for_document`] with the families the document does not embed
    /// drawn in `installed`.
    fn for_document_in(
        root: &azul_core::xml::XmlNode,
        installed: rust_fontconfig::FcFontCache,
    ) -> Self {
        Self(SvgTextPainter::new(embedded_faces(root), installed))
    }

    #[allow(clippy::too_many_arguments)] // one text run's whole description
    fn draw(
        &mut self,
        pixmap: &mut AzulPixmap,
        content: &str,
        families: &str,
        bold: bool,
        italic: bool,
        size_px: f32,
        color: ColorU,
        x: f32,
        y: f32,
    ) {
        self.0.draw(
            pixmap, content, families, bold, italic, size_px, color, x, y,
        );
    }
}

/// The fonts of every `@font-face` in the `<style>` elements under `root`,
/// by the family each declares.
#[cfg(all(
    feature = "std",
    feature = "xml",
    feature = "text_layout",
    feature = "font_loading"
))]
fn embedded_faces(
    root: &azul_core::xml::XmlNode,
) -> Vec<(String, azul_css::props::basic::FontRef)> {
    let mut css = String::new();
    collect_style_text(root, &mut css);
    azul_core::xml::element::font_face_rules(&css)
        .into_iter()
        .filter_map(|(family, src)| Some((family, crate::font_from_url(&src)?)))
        .collect()
}

/// Without the text engine an SVG's text is not drawn.
#[cfg(all(
    feature = "std",
    feature = "xml",
    not(all(feature = "text_layout", feature = "font_loading"))
))]
struct SvgText;

#[cfg(all(
    feature = "std",
    feature = "xml",
    not(all(feature = "text_layout", feature = "font_loading"))
))]
impl SvgText {
    const fn for_document(_root: &azul_core::xml::XmlNode) -> Self {
        Self
    }

    #[allow(clippy::too_many_arguments, clippy::unused_self)]
    fn draw(
        &mut self,
        _pixmap: &mut AzulPixmap,
        _content: &str,
        _families: &str,
        _bold: bool,
        _italic: bool,
        _size_px: f32,
        _color: ColorU,
        _x: f32,
        _y: f32,
    ) {
    }
}

/// The text of every `<style>` element under `node`, appended to `out`.
#[cfg(all(feature = "std", feature = "xml"))]
#[cfg_attr(
    not(all(feature = "text_layout", feature = "font_loading")),
    allow(dead_code)
)]
fn collect_style_text(node: &azul_core::xml::XmlNode, out: &mut String) {
    use azul_core::xml::XmlNodeChild;
    for child in node.children.as_ref() {
        let XmlNodeChild::Element(el) = child else {
            continue;
        };
        if el.node_type.as_str().eq_ignore_ascii_case("style") {
            out.push_str(&element_text(el));
            out.push('\n');
        } else {
            collect_style_text(el, out);
        }
    }
}

/// The character data of `node` and of every element under it, in order.
#[cfg(all(feature = "std", feature = "xml"))]
fn element_text(node: &azul_core::xml::XmlNode) -> String {
    use azul_core::xml::XmlNodeChild;
    let mut out = String::new();
    for child in node.children.as_ref() {
        match child {
            XmlNodeChild::Text(t) => out.push_str(t.as_str()),
            XmlNodeChild::Element(el) => out.push_str(&element_text(el)),
        }
    }
    out
}

/// The first number of a coordinate attribute (`x="10"`, or a list
/// `x="10 20 30"`, whose first entry places the run); `0` when absent.
#[cfg(all(feature = "std", feature = "xml"))]
fn first_coordinate(node: &azul_core::xml::XmlNode, key: &str) -> f64 {
    node.attributes
        .get_key(key)
        .and_then(|v| {
            v.as_str()
                .split(|c: char| c == ',' || c.is_whitespace())
                .find(|t| !t.is_empty())
                .and_then(|t| t.trim_end_matches("px").parse::<f64>().ok())
        })
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(-1.0e6, 1.0e6))
}

/// A `<text>` element: its characters (its `<tspan>`s' included, white space
/// collapsed as SVG does) on one line, from its first `x` / `y`, in its
/// `font-family`, `font-size`, `font-weight`, `font-style` and fill. The
/// element's transform places and scales the run; a rotated or skewed run is
/// drawn upright at its scale.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_arguments
)] // device px and colour channels
fn draw_text_element(
    node: &azul_core::xml::XmlNode,
    pixmap: &mut AzulPixmap,
    group_transform: &TransAffine,
    group_style: &SvgInheritedStyle,
    group_color: Option<&str>,
    paint: &SvgPaintContext,
    text: &mut SvgText,
    doc: &SvgDoc<'_>,
) {
    let content = element_text(node)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if content.is_empty() {
        return;
    }
    let transform = node
        .attributes
        .get_key("transform")
        .map_or(*group_transform, |t| {
            let mut tf = parse_svg_transform(t.as_str());
            tf.multiply(group_transform);
            tf
        });
    let elem_color =
        presentation_property(node, "color").or_else(|| group_color.map(str::to_string));
    let fill_attr = presentation_property(node, "fill").or_else(|| group_style.fill.clone());
    let fill = match fill_attr.as_deref() {
        Some("none") => None,
        Some(c) => paint.resolve(c, elem_color.as_deref()),
        None => Some(paint.remap(SVG_BLACK)),
    };
    let Some(mut fill) = fill else {
        return;
    };
    let number = |name: &str| {
        presentation_property(node, name)
            .and_then(|s| s.trim().trim_end_matches("px").trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    let alpha = number("fill-opacity").unwrap_or(1.0) * number("opacity").unwrap_or(1.0);
    fill.a = (f64::from(fill.a) * alpha.clamp(0.0, 1.0)).min(255.0) as u8;
    let font_size = number("font-size").unwrap_or(16.0);
    let families =
        presentation_property(node, "font-family").unwrap_or_else(|| String::from("sans-serif"));
    let weight = presentation_property(node, "font-weight").unwrap_or_default();
    let bold = matches!(weight.trim(), "bold" | "bolder")
        || weight.trim().parse::<u32>().is_ok_and(|w| w >= 600);
    let slant = presentation_property(node, "font-style").unwrap_or_default();
    let italic = matches!(slant.trim(), "italic" | "oblique");

    let (mut x, mut y) = (first_coordinate(node, "x"), first_coordinate(node, "y"));
    transform.transform(&mut x, &mut y);
    // The run's em in device pixels: the transform's area scale, so a page
    // drawn at a fifth of its size sets its text at a fifth too.
    let scale = transform.determinant().abs().sqrt();
    let size_px = font_size * scale;
    if !size_px.is_finite() || size_px < 0.5 {
        return;
    }
    // A letter covers its em at most, and no more than the picture.
    let letter = ((size_px * size_px) as u64).min(pixel_count(pixmap));
    let letters = content.chars().count() as u64;
    doc.budget.painted(letters.saturating_mul(letter.max(1)));
    text.draw(
        pixmap,
        &content,
        &families,
        bold,
        italic,
        size_px as f32,
        ColorU {
            r: fill.r,
            g: fill.g,
            b: fill.b,
            a: fill.a,
        },
        x as f32,
        y as f32,
    );
}

/// Build an agg `PathStorage` from an SVG shape element's attributes.
#[cfg(all(feature = "std", feature = "xml"))]
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker
                                           // cast
fn build_agg_path(node: &azul_core::xml::XmlNode) -> Option<PathStorage> {
    const KAPPA: f64 = 0.552_284_749_8;
    let tag = node.node_type.as_str().to_lowercase();
    match tag.as_str() {
        "path" => {
            // A subpath without a closepath stays open: its stroke has caps
            // at both ends and no segment back to its start (a road, a
            // contour line). The fill closes it anyway.
            let d = node.attributes.get_key("d")?;
            let (mp, closed) =
                azul_core::path_parser::parse_svg_path_d_subpaths(d.as_str()).ok()?;
            Some(svg_subpaths_to_path_storage(&mp, &closed))
        }
        "circle" => {
            let cx = attr_f64(node, "cx");
            let cy = attr_f64(node, "cy");
            let r = attr_f64(node, "r");
            if r <= 0.0 {
                return None;
            }
            let mp = azul_core::path_parser::svg_circle_to_paths(cx as f32, cy as f32, r as f32);
            let multi = azul_core::svg::SvgMultiPolygon {
                rings: azul_core::svg::SvgPathVec::from_vec(vec![mp]),
            };
            Some(svg_multi_polygon_to_path_storage(&multi))
        }
        "rect" => {
            let x = attr_f64(node, "x");
            let y = attr_f64(node, "y");
            let w = attr_f64(node, "width");
            let h = attr_f64(node, "height");
            let rx = attr_f64(node, "rx");
            let ry = node
                .attributes
                .get_key("ry")
                .map_or(rx, |v| v.as_str().parse().unwrap_or(rx));
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let mp = azul_core::path_parser::svg_rect_to_path(
                x as f32, y as f32, w as f32, h as f32, rx as f32, ry as f32,
            );
            let multi = azul_core::svg::SvgMultiPolygon {
                rings: azul_core::svg::SvgPathVec::from_vec(vec![mp]),
            };
            Some(svg_multi_polygon_to_path_storage(&multi))
        }
        "ellipse" => {
            let cx = attr_f64(node, "cx");
            let cy = attr_f64(node, "cy");
            let rx = attr_f64(node, "rx");
            let ry = attr_f64(node, "ry");
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            // Use circle path with scaling
            let mp = azul_core::path_parser::svg_circle_to_paths(cx as f32, cy as f32, 1.0);
            let multi = azul_core::svg::SvgMultiPolygon {
                rings: azul_core::svg::SvgPathVec::from_vec(vec![mp]),
            };
            let mut ps = svg_multi_polygon_to_path_storage(&multi);
            // Scale ellipse: we'll just build it directly instead
            let mut path = PathStorage::new();
            let kx = rx * KAPPA;
            let ky = ry * KAPPA;
            path.move_to(cx, cy - ry);
            path.curve4(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
            path.curve4(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
            path.curve4(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
            path.curve4(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
            path.close_polygon(PATH_FLAGS_NONE);
            Some(path)
        }
        "line" => {
            let x1 = attr_f64(node, "x1");
            let y1 = attr_f64(node, "y1");
            let x2 = attr_f64(node, "x2");
            let y2 = attr_f64(node, "y2");
            let mut path = PathStorage::new();
            path.move_to(x1, y1);
            path.line_to(x2, y2);
            Some(path)
        }
        "polygon" | "polyline" => {
            let pts_str = node.attributes.get_key("points")?;
            let nums: Vec<f64> = pts_str
                .as_str()
                .split(|c: char| c == ',' || c.is_ascii_whitespace())
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() < 4 {
                return None;
            }
            let mut path = PathStorage::new();
            path.move_to(nums[0], nums[1]);
            for chunk in nums[2..].as_chunks::<2>().0 {
                path.line_to(chunk[0], chunk[1]);
            }
            if tag == "polygon" {
                path.close_polygon(PATH_FLAGS_NONE);
            }
            Some(path)
        }
        _ => None,
    }
}

#[cfg(all(feature = "std", feature = "xml"))]
fn attr_f64(node: &azul_core::xml::XmlNode, key: &str) -> f64 {
    let v: f64 = node
        .attributes
        .get_key(key)
        .and_then(|s| s.as_str().parse().ok())
        .unwrap_or(0.0);
    // Clamp to a finite range far beyond any real SVG coordinate. A pathological
    // attribute (r="1e308", width="1e400", NaN) otherwise flows into geometry as ±inf
    // and hangs AGG's adaptive Bézier/arc flattening, which subdivides forever trying to
    // meet a flatness tolerance it can never reach. Real coordinates are untouched.
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-1.0e6, 1.0e6)
    }
}

/// Convert `SvgMultiPolygon` to agg `PathStorage`, each ring closed.
///
/// Flattened in user space (the element's transform applies after), so the
/// geometry is clamped to `COORD_LIMIT` user units: a ring with a non-finite
/// point is left out, and a curve reaching past the box is split there, which
/// keeps the flattener's work bounded (`geometry_guard`).
#[cfg(all(feature = "std", feature = "xml"))]
fn svg_multi_polygon_to_path_storage(mp: &azul_core::svg::SvgMultiPolygon) -> PathStorage {
    use crate::geometry_guard::{add_svg_rings, BoundedPath, ClampBox, RingEnd, COORD_LIMIT};

    let mut path = BoundedPath::new(ClampBox::around_origin(COORD_LIMIT));
    add_svg_rings(
        &mut path,
        mp,
        &|p| (f64::from(p.x), f64::from(p.y)),
        RingEnd::ClosePolygon,
    );
    path.finish()
}

/// [`svg_multi_polygon_to_path_storage`] for a `<path>`'s subpaths: ring
/// `i` closed when `closed[i]` (it ended in a closepath), left open
/// otherwise.
#[cfg(all(feature = "std", feature = "xml"))]
fn svg_subpaths_to_path_storage(
    mp: &azul_core::svg::SvgMultiPolygon,
    closed: &[bool],
) -> PathStorage {
    use crate::geometry_guard::{add_svg_rings_each, BoundedPath, ClampBox, RingEnd, COORD_LIMIT};

    let mut path = BoundedPath::new(ClampBox::around_origin(COORD_LIMIT));
    add_svg_rings_each(&mut path, mp, &|p| (f64::from(p.x), f64::from(p.y)), &|i| {
        if closed.get(i).copied().unwrap_or(false) {
            RingEnd::ClosePolygon
        } else {
            RingEnd::Open
        }
    });
    path.finish()
}

/// An SVG `transform` attribute as the rasteriser's matrix: azul's one
/// parser ([`azul_core::svg::parse_svg_transform`]: the list applies right to
/// left, junk is identity). Compose it with the parent's as
/// `own.multiply(&parent)` (own first, then the parent's).
#[cfg(all(feature = "std", feature = "xml"))]
fn parse_svg_transform(s: &str) -> TransAffine {
    let m = azul_core::svg::parse_svg_transform(s);
    TransAffine::new_custom(m.a, m.b, m.c, m.d, m.e, m.f)
}

/// Parse an SVG paint colour: any CSS colour - `#rgb`, `#rgba`, `#rrggbb`,
/// `#rrggbbaa`, `rgb()`, `rgba()`, `hsl()`, `hsla()` and every CSS colour
/// keyword (SVG paints ARE CSS colours). One colour parser: the CSS one
/// ([`ColorU::parse_css`]); `currentColor` and paint servers (`url(#..)`)
/// are the callers'. A PDF page's SVG (printpdf) writes every paint as
/// `rgb(r, g, b)`: with the old `#hex` + 8 names table it drew nothing.
#[cfg(all(feature = "std", feature = "xml"))]
fn parse_svg_color(s: &str) -> Option<Rgba8> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    ColorU::parse_css(s).map(|c| Rgba8 {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    })
}

#[cfg(all(test, feature = "std", feature = "xml"))]
#[path = "svg_budget_test.rs"]
mod budget_tests;

#[cfg(all(test, feature = "std", feature = "xml"))]
#[allow(clippy::float_cmp)] // exact f64 compares are the point here: they assert parse fidelity, not arithmetic
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // pixel-index math in assertions
mod autotest_generated {
    use azul_core::{
        window::{AzStringPair, StringPairVec},
        xml::{XmlAttributeMap, XmlNode, XmlNodeChild, XmlNodeChildVec},
    };

    use super::*;
    use crate::cpurender::AzulPixmap;

    // ------------------------------------------------------------------
    // helpers
    // ------------------------------------------------------------------

    /// Build an `XmlNode` with the given tag + attributes and no children.
    fn el(tag: &str, pairs: &[(&str, &str)]) -> XmlNode {
        el_with(tag, pairs, Vec::new())
    }

    /// Build an `XmlNode` with the given tag, attributes and element children.
    fn el_with(tag: &str, pairs: &[(&str, &str)], children: Vec<XmlNode>) -> XmlNode {
        XmlNode {
            node_type: tag.into(),
            attributes: XmlAttributeMap {
                inner: StringPairVec::from_vec(
                    pairs
                        .iter()
                        .map(|(k, v)| AzStringPair {
                            key: (*k).into(),
                            value: (*v).into(),
                        })
                        .collect::<Vec<_>>(),
                ),
            },
            children: XmlNodeChildVec::from_vec(
                children.into_iter().map(XmlNodeChild::Element).collect(),
            ),
        }
    }

    fn pixmap(w: u32, h: u32) -> AzulPixmap {
        AzulPixmap::new(w, h).expect("pixmap alloc")
    }

    /// RGBA of pixel (x, y).
    fn px(p: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * p.width() + x) * 4) as usize;
        let d = p.data();
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }

    fn is_all_white(p: &AzulPixmap) -> bool {
        p.data().iter().all(|&b| b == 255)
    }

    const RED: Rgba8 = Rgba8 {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    const BLACK: Rgba8 = Rgba8 {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };

    /// 16x16 red square — the positive control for the two public entry points.
    const MINIMAL_SVG: &[u8] =
        br#"<svg viewBox="0 0 16 16"><rect x="0" y="0" width="16" height="16" fill="red"/></svg>"#;

    // ==================================================================
    // parse_svg_color  (parser)
    // ==================================================================

    #[test]
    fn parse_svg_color_empty_and_whitespace_are_none() {
        assert_eq!(parse_svg_color(""), None);
        assert_eq!(parse_svg_color("   "), None);
        assert_eq!(parse_svg_color("\t\n\r "), None);
        assert_eq!(parse_svg_color("#"), None);
    }

    #[test]
    fn parse_svg_color_valid_minimal_six_digit_hex() {
        assert_eq!(
            parse_svg_color("#ff0000"),
            Some(RED),
            "#ff0000 is the positive control"
        );
        assert_eq!(parse_svg_color("#000000"), Some(BLACK));
    }

    #[test]
    fn parse_svg_color_six_digit_hex_is_case_insensitive() {
        assert_eq!(parse_svg_color("#FF0000"), parse_svg_color("#ff0000"));
        assert_eq!(parse_svg_color("#AbCdEf"), parse_svg_color("#abcdef"));
    }

    #[test]
    fn parse_svg_color_three_digit_hex_expands_by_seventeen() {
        // #abc -> a*17=170, b*17=187, c*17=204 (and must not overflow: f*17 == 255)
        assert_eq!(
            parse_svg_color("#abc"),
            Some(Rgba8 {
                r: 170,
                g: 187,
                b: 204,
                a: 255
            })
        );
        assert_eq!(
            parse_svg_color("#fff"),
            Some(Rgba8 {
                r: 255,
                g: 255,
                b: 255,
                a: 255
            }),
            "the *17 expansion must land on exactly 255, not wrap"
        );
        assert_eq!(parse_svg_color("#000"), Some(BLACK));
        assert_eq!(parse_svg_color("#f00"), Some(RED));
    }

    #[test]
    fn parse_svg_color_wrong_hex_lengths_are_none() {
        // 3, 4, 6 and 8 digits are CSS hex colours; every other length is not.
        for s in ["#f", "#ff", "#fffff", "#fffffff", "#fffffffff"] {
            assert_eq!(parse_svg_color(s), None, "{s} must be rejected");
        }
        assert_eq!(
            parse_svg_color("#ff000080"),
            Some(Rgba8 {
                r: 255,
                g: 0,
                b: 0,
                a: 128
            }),
            "#rrggbbaa carries its alpha"
        );
        assert_eq!(
            parse_svg_color("#f008"),
            Some(Rgba8 {
                r: 255,
                g: 0,
                b: 0,
                a: 136
            }),
            "#rgba carries its alpha"
        );
    }

    #[test]
    fn parse_svg_color_non_hex_digits_are_none() {
        assert_eq!(parse_svg_color("#gggggg"), None);
        assert_eq!(parse_svg_color("#00ff0g"), None);
        assert_eq!(parse_svg_color("#zzz"), None);
        assert_eq!(parse_svg_color("#0x0000"), None);
        assert_eq!(parse_svg_color("#-10000"), None); // 7 bytes -> rejected on length
        assert_eq!(parse_svg_color("#-1-1-1"), None, "negative hex components");
    }

    #[test]
    fn parse_svg_color_leading_trailing_whitespace_is_trimmed() {
        assert_eq!(parse_svg_color("  #ff0000  "), Some(RED));
        assert_eq!(parse_svg_color("\n\tred\r\n"), Some(RED));
    }

    #[test]
    fn parse_svg_color_named_colors_are_case_insensitive() {
        assert_eq!(parse_svg_color("RED"), Some(RED));
        assert_eq!(parse_svg_color("Red"), Some(RED));
        assert_eq!(parse_svg_color("black"), Some(BLACK));
        assert_eq!(
            parse_svg_color("green"),
            Some(Rgba8 {
                r: 0,
                g: 128,
                b: 0,
                a: 255
            }),
            "SVG `green` is 008000, not 00ff00"
        );
        assert_eq!(
            parse_svg_color("gold"),
            Some(Rgba8 {
                r: 255,
                g: 215,
                b: 0,
                a: 255
            })
        );
    }

    #[test]
    fn parse_svg_color_every_css_keyword_is_a_paint() {
        // SVG paints are CSS colours: the whole keyword table, not 8 names.
        let grey = Some(Rgba8 {
            r: 128,
            g: 128,
            b: 128,
            a: 255,
        });
        assert_eq!(parse_svg_color("gray"), grey);
        assert_eq!(parse_svg_color("grey"), grey);
        assert_eq!(
            parse_svg_color("cyan"),
            Some(Rgba8 {
                r: 0,
                g: 255,
                b: 255,
                a: 255
            })
        );
        assert_eq!(parse_svg_color("transparent").map(|c| c.a), Some(0));
        // `currentColor` is the caller's (SvgPaintContext::resolve).
        assert_eq!(parse_svg_color("currentColor"), None);
    }

    #[test]
    fn parse_svg_color_functional_notations_are_paints() {
        assert_eq!(parse_svg_color("rgb(255,0,0)"), Some(RED));
        assert_eq!(
            parse_svg_color("rgb(255, 0, 0)"),
            Some(RED),
            "printpdf's form"
        );
        assert_eq!(
            parse_svg_color("rgba(255, 0, 0, 0.5)").map(|c| (c.r, c.a)),
            Some((255, 128))
        );
        assert_eq!(parse_svg_color("hsl(0, 100%, 50%)"), Some(RED));
    }

    #[test]
    fn parse_svg_color_leading_trailing_junk_is_rejected() {
        assert_eq!(parse_svg_color("red;garbage"), None);
        assert_eq!(parse_svg_color("#ff0000;"), None);
        assert_eq!(parse_svg_color("rgb(255,0)"), None, "a channel missing");
        assert_eq!(parse_svg_color("url(#grad)"), None, "paint servers -> None");
    }

    #[test]
    fn parse_svg_color_garbage_bytes_never_panic() {
        for s in [
            "!!!",
            "\u{0}\u{1}\u{2}",
            "########",
            "#\u{0}\u{0}\u{0}",
            "%%%",
        ] {
            let _ = parse_svg_color(s);
        }
    }

    #[test]
    fn parse_svg_color_extremely_long_input_is_none_and_does_not_hang() {
        let long_hex = format!("#{}", "f".repeat(1_000_000));
        assert_eq!(parse_svg_color(&long_hex), None);

        let long_name = "a".repeat(1_000_000);
        assert_eq!(parse_svg_color(&long_name), None);
    }

    #[test]
    fn parse_svg_color_unicode_is_none_not_panic() {
        // Emoji (4-byte) and CJK (3-byte) chars land on byte lengths that never
        // reach the 3/6-byte hex arms, so they are safely rejected.
        assert_eq!(parse_svg_color("\u{1F600}"), None);
        assert_eq!(parse_svg_color("#\u{1F600}"), None); // hex byte-len 4
        assert_eq!(parse_svg_color("\u{4F60}\u{597D}"), None);
        assert_eq!(parse_svg_color("e\u{301}"), None); // combining acute
        assert_eq!(
            parse_svg_color("#\u{e9}\u{e9}12"),
            None,
            "2-byte chars keep bytes 2/4 on char boundaries -> Err -> None"
        );
    }

    #[test]
    fn parse_svg_color_plus_prefixed_hex_components_do_not_panic() {
        // `u8::from_str_radix` accepts a leading '+', so "#+1+2+3" is 6 bytes of
        // "valid" hex and parses as rgb(1, 2, 3) even though it is not legal
        // SVG. Not a safety bug — only assert it is deterministic and total.
        let quirk = parse_svg_color("#+1+2+3");
        assert!(
            quirk.is_none()
                || quirk
                    == Some(Rgba8 {
                        r: 1,
                        g: 2,
                        b: 3,
                        a: 255
                    }),
            "lenient '+' hex must be rejected or rgb(1,2,3), got {quirk:?}"
        );
    }

    #[test]
    fn red_parse_svg_color_multibyte_hex_must_not_panic() {
        // BUG: the 3/6 arms slice `hex` by *byte* index (`&hex[0..2]`,
        // `&hex[0..1]`) after only checking `hex.len()`, which is a byte length.
        //
        // U+20AC EURO SIGN is 3 UTF-8 bytes, so:
        //   "#\u{20AC}123" -> hex = "\u{20AC}123", byte len 6 -> `&hex[0..2]`
        //   "#\u{20AC}"    -> hex = "\u{20AC}",    byte len 3 -> `&hex[0..1]`
        // Both slice *inside* the euro sign -> "byte index N is not a char
        // boundary" panic. An attacker-supplied `fill="#<3-byte char>123"`
        // crashes the renderer instead of falling back to no-paint.
        //
        // Correct behaviour: None. Fix = index `hex.as_bytes()` / reject
        // non-ASCII before slicing.
        assert_eq!(parse_svg_color("#\u{20AC}123"), None);
        assert_eq!(parse_svg_color("#\u{20AC}"), None);
    }

    // ==================================================================
    // parse_svg_transform  (parser)
    // ==================================================================

    fn assert_identity(t: &TransAffine) {
        assert_eq!(
            (t.sx, t.shy, t.shx, t.sy, t.tx, t.ty),
            (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn parse_svg_transform_empty_and_whitespace_are_identity() {
        assert_identity(&parse_svg_transform(""));
        assert_identity(&parse_svg_transform("   "));
        assert_identity(&parse_svg_transform("\t\n\r "));
    }

    #[test]
    fn parse_svg_transform_valid_minimal_matrix() {
        let t = parse_svg_transform("matrix(1,2,3,4,5,6)");
        assert_eq!(
            (t.sx, t.shy, t.shx, t.sy, t.tx, t.ty),
            (1.0, 2.0, 3.0, 4.0, 5.0, 6.0)
        );
    }

    #[test]
    fn parse_svg_transform_matrix_accepts_space_separated_numbers() {
        let t = parse_svg_transform("matrix( 1 0 0 1 10 20 )");
        assert_eq!(
            (t.sx, t.shy, t.shx, t.sy, t.tx, t.ty),
            (1.0, 0.0, 0.0, 1.0, 10.0, 20.0)
        );
    }

    #[test]
    fn parse_svg_transform_matrix_with_wrong_arity_is_identity() {
        assert_identity(&parse_svg_transform("matrix(1,2,3)"));
        assert_identity(&parse_svg_transform("matrix(1,2,3,4,5,6,7)"));
        assert_identity(&parse_svg_transform("matrix()"));
    }

    #[test]
    fn parse_svg_transform_translate_defaults_missing_ty_to_zero() {
        let t = parse_svg_transform("translate(10)");
        assert_eq!((t.tx, t.ty), (10.0, 0.0));
        let t = parse_svg_transform("translate(10, 20)");
        assert_eq!((t.tx, t.ty), (10.0, 20.0));
        assert_identity(&parse_svg_transform("translate()"));
    }

    #[test]
    fn parse_svg_transform_scale_defaults_sy_to_sx() {
        let t = parse_svg_transform("scale(2)");
        assert_eq!((t.sx, t.sy), (2.0, 2.0), "uniform scale when sy is omitted");
        let t = parse_svg_transform("scale(2,3)");
        assert_eq!((t.sx, t.sy), (2.0, 3.0));
        assert_identity(&parse_svg_transform("scale()"));
    }

    #[test]
    fn parse_svg_transform_scale_zero_is_degenerate_but_not_a_panic() {
        let t = parse_svg_transform("scale(0)");
        assert_eq!((t.sx, t.sy), (0.0, 0.0));
    }

    #[test]
    fn parse_svg_transform_rotate_90_degrees() {
        let t = parse_svg_transform("rotate(90)");
        assert!((t.sx - 0.0).abs() < 1e-9, "cos(90deg) ~ 0, got {}", t.sx);
        assert!((t.shy - 1.0).abs() < 1e-9, "sin(90deg) == 1, got {}", t.shy);
        assert!(
            (t.shx + 1.0).abs() < 1e-9,
            "-sin(90deg) == -1, got {}",
            t.shx
        );
        assert!((t.sy - 0.0).abs() < 1e-9);
        assert_eq!((t.tx, t.ty), (0.0, 0.0));
        assert_identity(&parse_svg_transform("rotate(0)"));
    }

    #[test]
    fn parse_svg_transform_rotate_turns_about_its_centre() {
        // rotate(90 50 50) = translate(50 50) rotate(90) translate(-50 -50):
        // the centre stays put, so the translation is c - R c = (100, 0).
        let with_center = parse_svg_transform("rotate(90 50 50)");
        let without = parse_svg_transform("rotate(90)");
        assert!((with_center.tx - 100.0).abs() < 1e-9, "{}", with_center.tx);
        assert!(with_center.ty.abs() < 1e-9, "{}", with_center.ty);
        assert!((with_center.sx - without.sx).abs() < 1e-12);
        assert!((with_center.shy - without.shy).abs() < 1e-12);
    }

    #[test]
    fn parse_svg_transform_unclosed_paren_is_identity() {
        assert_identity(&parse_svg_transform("translate(10"));
        assert_identity(&parse_svg_transform("matrix(1,2,3,4,5,6"));
        assert_identity(&parse_svg_transform("scale(2"));
    }

    #[test]
    fn parse_svg_transform_is_case_sensitive() {
        // Uppercase function names are not SVG-legal, so identity is acceptable —
        // pinned so that adding a lowercasing pass is a deliberate change.
        assert_identity(&parse_svg_transform("TRANSLATE(10,20)"));
        assert_identity(&parse_svg_transform("Scale(2)"));
    }

    #[test]
    fn parse_svg_transform_leading_trailing_junk() {
        // Leading/trailing *whitespace* is trimmed...
        let t = parse_svg_transform("  translate(10,20)  ");
        assert_eq!((t.tx, t.ty), (10.0, 20.0));
        // ...but trailing junk breaks the `)` suffix match -> identity.
        assert_identity(&parse_svg_transform("translate(10,20);garbage"));
        assert_identity(&parse_svg_transform("junk translate(10,20)"));
    }

    #[test]
    fn parse_svg_transform_a_list_applies_right_to_left() {
        // SVG 1.1 7.6: "translate(10,20) scale(2)" scales first, then moves:
        // p' = 2 p + (10, 20).
        let t = parse_svg_transform("translate(10,20) scale(2)");
        assert_eq!((t.sx, t.sy), (2.0, 2.0));
        assert_eq!((t.tx, t.ty), (10.0, 20.0));
        // The other order moves first, then scales: p' = 2 (p + (10, 20)).
        let t = parse_svg_transform("scale(2), translate(10 20)");
        assert_eq!((t.sx, t.sy), (2.0, 2.0));
        assert_eq!((t.tx, t.ty), (20.0, 40.0));
        // An unknown function puts the whole list in error.
        assert_identity(&parse_svg_transform("translate(10,20) wobble(2)"));
    }

    #[test]
    fn parse_svg_transform_skews_by_the_tangent() {
        let t = parse_svg_transform("skewX(45)");
        assert!((t.shx - 1.0).abs() < 1e-9 && t.shy == 0.0);
        let t = parse_svg_transform("skewY(45)");
        assert!((t.shy - 1.0).abs() < 1e-9 && t.shx == 0.0);
    }

    #[test]
    fn parse_svg_transform_garbage_is_identity_never_panics() {
        for s in [
            "!!!",
            "()",
            "(((",
            ")))",
            "matrix",
            "translate",
            "\u{0}\u{1}",
            "matrix(,,,,,)",
            "scale(,)",
        ] {
            let t = parse_svg_transform(s);
            assert!(t.sx.is_finite(), "{s} produced a non-finite sx");
        }
    }

    #[test]
    fn parse_svg_transform_boundary_numbers_saturate_not_panic() {
        // NaN, infinity and numbers past the f64 range are not SVG numbers:
        // dropped like other junk (as Chrome ignores such a transform), so no
        // transform can map the shape to NaN.
        let t = parse_svg_transform("translate(1e400, -1e400)");
        assert_eq!((t.tx, t.ty), (0.0, 0.0), "1e400 is no number");

        let t = parse_svg_transform("scale(NaN)");
        assert!(t.is_identity(1e-12), "NaN is no number");

        let t = parse_svg_transform("rotate(NaN)");
        assert!(t.is_identity(1e-12));

        let t = parse_svg_transform("scale(inf)");
        assert!(t.is_identity(1e-12));

        let t = parse_svg_transform("translate(-0, 9223372036854775807)");
        assert!(t.tx.is_sign_negative() && t.tx == 0.0, "-0 stays -0.0");
        assert!(t.ty.is_finite(), "i64::MAX fits in f64");

        let t = parse_svg_transform("matrix(1e308,1e308,1e308,1e308,1e308,1e308)");
        assert!(t.sx.is_finite());
    }

    #[test]
    fn parse_svg_transform_unicode_args_are_dropped_not_panic() {
        let t = parse_svg_transform("translate(\u{1F600},\u{1F600})");
        assert_eq!((t.tx, t.ty), (0.0, 0.0));
        assert_identity(&parse_svg_transform("\u{1F600}"));
        // rotate() with an unparseable angle defaults to 0 -> cos 1 / sin 0.
        assert_identity(&parse_svg_transform("rotate(\u{4F60}\u{597D})"));
    }

    #[test]
    fn parse_svg_transform_deeply_nested_input_does_not_stack_overflow() {
        // 10_000 nested "translate(" — the parser is flat (strip_prefix + split),
        // so this must stay linear, never recursive.
        const DEPTH: usize = 10_000;
        let s = format!("{}1{}", "translate(".repeat(DEPTH), ")".repeat(DEPTH));
        let t = parse_svg_transform(&s);
        // The inner text has no separators, so it is one unparseable token.
        assert_eq!((t.tx, t.ty), (0.0, 0.0));
        assert_eq!((t.sx, t.sy), (1.0, 1.0));
    }

    #[test]
    fn parse_svg_transform_extremely_long_arg_list_does_not_hang() {
        let inner = "1,".repeat(200_000);
        let s = format!("translate({inner}1)");
        let t = parse_svg_transform(&s);
        assert_eq!((t.tx, t.ty), (1.0, 1.0), "only the first two args are used");
    }

    // ==================================================================
    // parse_viewbox  (parser)
    // ==================================================================

    #[test]
    fn parse_viewbox_missing_attribute_is_none() {
        assert_eq!(parse_viewbox(&el("svg", &[])), None);
        assert_eq!(parse_viewbox(&el("svg", &[("width", "10")])), None);
    }

    #[test]
    fn parse_viewbox_valid_minimal_both_spellings() {
        // Real SVG uses camelCase `viewBox`; the lowercase key is the fallback
        // for lowercasing XML parsers. Both must work.
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", "0 0 100 50")])),
            Some((0.0, 0.0, 100.0, 50.0))
        );
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewbox", "0 0 100 50")])),
            Some((0.0, 0.0, 100.0, 50.0))
        );
    }

    #[test]
    fn parse_viewbox_accepts_comma_and_mixed_separators() {
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", "0,0,100,50")])),
            Some((0.0, 0.0, 100.0, 50.0))
        );
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", " -1 , -2\t3.5\n4.5 ")])),
            Some((-1.0, -2.0, 3.5, 4.5))
        );
    }

    #[test]
    fn parse_viewbox_wrong_arity_is_none() {
        for v in ["", "   ", "0", "0 0", "0 0 100", "0 0 100 50 25"] {
            assert_eq!(
                parse_viewbox(&el("svg", &[("viewBox", v)])),
                None,
                "viewBox={v:?} must require exactly 4 numbers"
            );
        }
    }

    #[test]
    fn parse_viewbox_garbage_tokens_are_silently_dropped() {
        // filter_map(parse) drops unparseable tokens *before* the len == 4 check,
        // so junk in the middle of an otherwise-valid viewBox is ignored rather
        // than rejected. Characterization: lenient, not unsafe.
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", "0 0 junk 100 50")])),
            Some((0.0, 0.0, 100.0, 50.0))
        );
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", "0 0 100 50 trailing")])),
            Some((0.0, 0.0, 100.0, 50.0))
        );
        // ...but if nothing parses at all it is correctly None.
        assert_eq!(parse_viewbox(&el("svg", &[("viewBox", "a b c d")])), None);
        assert_eq!(parse_viewbox(&el("svg", &[("viewBox", "###")])), None);
    }

    #[test]
    fn parse_viewbox_unit_suffixes_are_rejected() {
        // "0 0 100px 50px" -> the px tokens do not parse -> only 2 numbers -> None.
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", "0 0 100px 50px")])),
            None
        );
    }

    #[test]
    fn parse_viewbox_boundary_numbers() {
        let vb = parse_viewbox(&el("svg", &[("viewBox", "NaN 0 100 50")])).expect("4 numbers");
        assert!(vb.0.is_nan(), "NaN parses and propagates, no panic");

        let vb = parse_viewbox(&el("svg", &[("viewBox", "0 0 1e400 -1e400")])).expect("4 numbers");
        assert!(vb.2.is_infinite() && vb.2 > 0.0);
        assert!(vb.3.is_infinite() && vb.3 < 0.0);

        let vb = parse_viewbox(&el("svg", &[("viewBox", "-0 0 0 0")])).expect("4 numbers");
        assert!(vb.0.is_sign_negative() && vb.0 == 0.0, "-0 stays -0.0");
        assert_eq!((vb.2, vb.3), (0.0, 0.0), "a zero-area viewBox is accepted");

        let vb = parse_viewbox(&el(
            "svg",
            &[("viewBox", "9223372036854775807 -9223372036854775808 1 1")],
        ))
        .expect("4 numbers");
        assert!(
            vb.0.is_finite() && vb.1.is_finite(),
            "i64 bounds fit in f64"
        );

        let vb = parse_viewbox(&el("svg", &[("viewBox", "0 0 inf inf")])).expect("4 numbers");
        assert!(vb.2.is_infinite());
    }

    #[test]
    fn parse_viewbox_unicode_is_none_not_panic() {
        assert_eq!(
            parse_viewbox(&el(
                "svg",
                &[("viewBox", "\u{1F600} \u{1F600} \u{1F600} \u{1F600}")]
            )),
            None
        );
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", "\u{4F60}\u{597D}")])),
            None
        );
    }

    #[test]
    fn parse_viewbox_extremely_long_value_does_not_hang() {
        let huge = "1 ".repeat(200_000);
        assert_eq!(
            parse_viewbox(&el("svg", &[("viewBox", huge.as_str())])),
            None,
            "200k numbers != 4 -> None, and it must not hang getting there"
        );
    }

    // ==================================================================
    // attr_f64
    // ==================================================================

    #[test]
    fn attr_f64_missing_key_is_zero() {
        assert_eq!(attr_f64(&el("rect", &[]), "width"), 0.0);
        assert_eq!(attr_f64(&el("rect", &[("height", "5")]), "width"), 0.0);
    }

    #[test]
    fn attr_f64_valid_minimal() {
        assert_eq!(attr_f64(&el("rect", &[("width", "42.5")]), "width"), 42.5);
        assert_eq!(attr_f64(&el("rect", &[("x", "-3")]), "x"), -3.0);
        assert_eq!(attr_f64(&el("rect", &[("x", "1e3")]), "x"), 1000.0);
    }

    #[test]
    fn attr_f64_key_lookup_is_case_sensitive() {
        assert_eq!(attr_f64(&el("rect", &[("Width", "10")]), "width"), 0.0);
    }

    #[test]
    fn attr_f64_unparseable_values_fall_back_to_zero() {
        // NOTE: `f64::from_str` neither trims whitespace nor accepts CSS units,
        // so both of these collapse to 0.0 — which downstream means "no width"
        // and the shape is skipped entirely. See the report.
        assert_eq!(attr_f64(&el("rect", &[("width", "100px")]), "width"), 0.0);
        assert_eq!(attr_f64(&el("rect", &[("width", " 100 ")]), "width"), 0.0);
        assert_eq!(attr_f64(&el("rect", &[("width", "50%")]), "width"), 0.0);
        assert_eq!(attr_f64(&el("rect", &[("width", "")]), "width"), 0.0);
        assert_eq!(attr_f64(&el("rect", &[("width", "abc")]), "width"), 0.0);
        assert_eq!(
            attr_f64(&el("rect", &[("width", "\u{1F600}")]), "width"),
            0.0
        );
    }

    #[test]
    fn attr_f64_boundary_numbers_are_sanitized_to_finite() {
        // attr_f64 now clamps to a finite range (NaN -> 0, ±inf/huge -> ±1e6) so
        // pathological attributes cannot flow into geometry and hang the flattener.
        assert_eq!(attr_f64(&el("rect", &[("width", "NaN")]), "width"), 0.0);
        assert_eq!(attr_f64(&el("rect", &[("width", "inf")]), "width"), 1.0e6);
        assert_eq!(attr_f64(&el("rect", &[("width", "1e400")]), "width"), 1.0e6);
        assert_eq!(attr_f64(&el("rect", &[("width", "1e-400")]), "width"), 0.0);

        let neg_zero = attr_f64(&el("rect", &[("x", "-0")]), "x");
        assert!(neg_zero.is_sign_negative() && neg_zero == 0.0);

        let big = attr_f64(&el("rect", &[("x", "9223372036854775807")]), "x");
        assert!(big.is_finite() && big == 1.0e6);
    }

    #[test]
    fn attr_f64_extremely_long_value_does_not_hang() {
        let long = "9".repeat(1_000_000);
        let v = attr_f64(&el("rect", &[("width", long.as_str())]), "width");
        // Parses (saturating to +inf) then clamps to the finite ceiling.
        assert_eq!(
            v, 1.0e6,
            "a 1e999999-ish literal is sanitized to the finite ceiling"
        );
    }

    // ==================================================================
    // build_agg_path
    // ==================================================================

    #[test]
    fn build_agg_path_unknown_tag_is_none() {
        assert!(build_agg_path(&el("g", &[])).is_none());
        assert!(build_agg_path(&el("text", &[])).is_none());
        assert!(build_agg_path(&el("", &[])).is_none());
        assert!(build_agg_path(&el("\u{1F600}", &[])).is_none());
    }

    #[test]
    fn build_agg_path_tag_matching_is_case_insensitive() {
        let p = build_agg_path(&el("LINE", &[("x2", "10"), ("y2", "10")]))
            .expect("uppercase <LINE> must be recognised");
        assert_eq!(p.total_vertices(), 2);
    }

    #[test]
    fn build_agg_path_path_valid_minimal() {
        let p = build_agg_path(&el("path", &[("d", "M 0 0 L 10 10")])).expect("valid d");
        assert!(p.total_vertices() >= 2, "move_to + line_to at minimum");
        assert!(
            !agg_rust::basics::is_end_poly(p.last_command()),
            "a subpath without Z is left open"
        );
        let p = build_agg_path(&el("path", &[("d", "M 0 0 L 10 10 L 0 10 Z")])).expect("valid d");
        assert!(
            agg_rust::basics::is_end_poly(p.last_command()),
            "a subpath with Z is terminated by close_polygon()"
        );
    }

    #[test]
    fn build_agg_path_path_missing_or_empty_d_is_none() {
        assert!(build_agg_path(&el("path", &[])).is_none(), "no d attribute");
        assert!(build_agg_path(&el("path", &[("d", "")])).is_none());
        assert!(build_agg_path(&el("path", &[("d", "   ")])).is_none());
        assert!(build_agg_path(&el("path", &[("d", "\t\n")])).is_none());
    }

    #[test]
    fn build_agg_path_path_moveto_only_is_an_empty_path_not_a_panic() {
        // "M 0 0" produces zero path *elements*, so the multipolygon has no rings
        // and the PathStorage comes back empty — Some, but with 0 vertices.
        let p = build_agg_path(&el("path", &[("d", "M 0 0")])).expect("parses");
        assert_eq!(p.total_vertices(), 0);
    }

    #[test]
    fn build_agg_path_path_garbage_d_is_handled_never_panics() {
        for d in [
            "garbage",
            "@@@@@",
            "M",
            "L 1",
            "M 0 0 Z 5", // stray arg after closepath (was a 100%-CPU infinite loop)
            "M0 0Z5",    // same, without separators
            "\u{1F600}",
            "M NaN NaN L inf inf",
        ] {
            // Must terminate without panicking; Some/None are both acceptable.
            let _ = build_agg_path(&el("path", &[("d", d)]));
        }
    }

    #[test]
    fn build_agg_path_path_extremely_long_d_does_not_hang() {
        let mut d = String::from("M 0 0");
        for i in 0..50_000 {
            d.push_str(&format!(" L {i} {i}"));
        }
        let p = build_agg_path(&el("path", &[("d", d.as_str())])).expect("parses");
        assert!(p.total_vertices() > 50_000);
    }

    #[test]
    fn build_agg_path_circle_non_positive_radius_is_none() {
        assert!(
            build_agg_path(&el("circle", &[])).is_none(),
            "r defaults to 0"
        );
        assert!(build_agg_path(&el("circle", &[("r", "0")])).is_none());
        assert!(build_agg_path(&el("circle", &[("r", "-5")])).is_none());
        assert!(
            build_agg_path(&el("circle", &[("r", "5px")])).is_none(),
            "a unit suffix makes attr_f64 return 0.0 -> rejected"
        );
    }

    #[test]
    fn build_agg_path_circle_valid_minimal() {
        let p = build_agg_path(&el("circle", &[("cx", "5"), ("cy", "5"), ("r", "5")]))
            .expect("valid circle");
        // 4 cubic segments: move_to(1) + 4*curve4(3) = 13, + close_polygon = 14
        assert_eq!(p.total_vertices(), 14);
    }

    #[test]
    fn build_agg_path_circle_nan_radius_is_rejected() {
        // attr_f64 now sanitizes NaN -> 0, so a NaN radius becomes r == 0 and is caught
        // by the `if r <= 0.0` guard — rejected up front instead of building a path full
        // of NaN coordinates that could hang the flattener.
        assert!(build_agg_path(&el("circle", &[("r", "NaN")])).is_none());
    }

    #[test]
    fn build_agg_path_circle_infinite_radius_does_not_panic() {
        let p = build_agg_path(&el("circle", &[("r", "1e400")])).expect("inf passes the guard");
        assert_eq!(p.total_vertices(), 14);
    }

    #[test]
    fn build_agg_path_rect_non_positive_size_is_none() {
        assert!(build_agg_path(&el("rect", &[])).is_none());
        assert!(
            build_agg_path(&el("rect", &[("width", "10")])).is_none(),
            "height defaults to 0"
        );
        assert!(
            build_agg_path(&el("rect", &[("height", "10")])).is_none(),
            "width defaults to 0"
        );
        assert!(build_agg_path(&el("rect", &[("width", "-1"), ("height", "10")])).is_none());
        assert!(build_agg_path(&el("rect", &[("width", "10"), ("height", "-1")])).is_none());
    }

    #[test]
    fn build_agg_path_rect_valid_minimal_is_four_lines() {
        let p = build_agg_path(&el(
            "rect",
            &[("x", "1"), ("y", "2"), ("width", "10"), ("height", "20")],
        ))
        .expect("valid rect");
        // 4 line elements: move_to(1) + 4*line_to(4) = 5, + close_polygon = 6
        assert_eq!(p.total_vertices(), 6);
        let mut x = 0.0;
        let mut y = 0.0;
        p.vertex_idx(0, &mut x, &mut y);
        assert_eq!((x, y), (1.0, 2.0), "the path starts at (x, y)");
    }

    #[test]
    fn build_agg_path_rect_unparseable_ry_falls_back_to_rx() {
        // `ry` uses `parse().unwrap_or(rx)`, so an unparseable ry inherits rx
        // rather than collapsing to 0. Both variants must build a rounded rect.
        let with_junk_ry = build_agg_path(&el(
            "rect",
            &[
                ("width", "10"),
                ("height", "10"),
                ("rx", "3"),
                ("ry", "junk"),
            ],
        ))
        .expect("rounded rect");
        let rx_only = build_agg_path(&el(
            "rect",
            &[("width", "10"), ("height", "10"), ("rx", "3")],
        ))
        .expect("rounded rect");
        assert_eq!(with_junk_ry.total_vertices(), rx_only.total_vertices());
        assert!(
            with_junk_ry.total_vertices() > 6,
            "rounded corners add curve vertices"
        );
    }

    #[test]
    fn build_agg_path_rect_nan_and_huge_sizes_do_not_panic() {
        // attr_f64 sanitizes NaN -> 0, so a NaN size is caught by `w <= 0.0` -> None.
        assert!(build_agg_path(&el("rect", &[("width", "NaN"), ("height", "NaN")])).is_none());

        // Huge sizes clamp to the finite ceiling and build a valid (bounded) path.
        let p = build_agg_path(&el("rect", &[("width", "1e400"), ("height", "1e400")]))
            .expect("huge size clamps to a finite, buildable rect");
        assert!(p.total_vertices() > 0);

        let p = build_agg_path(&el("rect", &[("width", "1e300"), ("height", "1e300")]))
            .expect("huge size clamps to a finite, buildable rect");
        assert!(p.total_vertices() > 0);
    }

    #[test]
    fn build_agg_path_ellipse_non_positive_radii_are_none() {
        assert!(build_agg_path(&el("ellipse", &[])).is_none());
        assert!(
            build_agg_path(&el("ellipse", &[("rx", "5")])).is_none(),
            "ry defaults to 0"
        );
        assert!(
            build_agg_path(&el("ellipse", &[("ry", "5")])).is_none(),
            "rx defaults to 0"
        );
        assert!(build_agg_path(&el("ellipse", &[("rx", "-1"), ("ry", "5")])).is_none());
    }

    #[test]
    fn build_agg_path_ellipse_valid_minimal() {
        let p = build_agg_path(&el(
            "ellipse",
            &[("cx", "10"), ("cy", "20"), ("rx", "10"), ("ry", "5")],
        ))
        .expect("valid ellipse");
        // move_to(1) + 4*curve4(3) = 13, + close_polygon = 14
        assert_eq!(p.total_vertices(), 14);
        let mut x = 0.0;
        let mut y = 0.0;
        p.vertex_idx(0, &mut x, &mut y);
        assert_eq!((x, y), (10.0, 15.0), "starts at (cx, cy - ry)");
    }

    #[test]
    fn build_agg_path_line_always_builds_two_vertices() {
        // <line> has no validity guard at all: an attribute-less line still
        // produces a 2-vertex path (which the rasterizer then fills to nothing).
        let p = build_agg_path(&el("line", &[])).expect("line with no attrs");
        assert_eq!(p.total_vertices(), 2);
        assert_eq!((p.last_x(), p.last_y()), (0.0, 0.0));

        let p = build_agg_path(&el(
            "line",
            &[("x1", "1"), ("y1", "2"), ("x2", "3"), ("y2", "4")],
        ))
        .expect("valid line");
        assert_eq!(p.total_vertices(), 2);
        assert_eq!((p.last_x(), p.last_y()), (3.0, 4.0));
    }

    #[test]
    fn build_agg_path_polygon_needs_at_least_two_points() {
        assert!(
            build_agg_path(&el("polygon", &[])).is_none(),
            "no points attribute"
        );
        assert!(build_agg_path(&el("polygon", &[("points", "")])).is_none());
        assert!(
            build_agg_path(&el("polygon", &[("points", "0,0")])).is_none(),
            "2 numbers < 4"
        );
        assert!(
            build_agg_path(&el("polygon", &[("points", "0 0 1")])).is_none(),
            "3 numbers < 4"
        );
        assert!(build_agg_path(&el("polygon", &[("points", "a b c d")])).is_none());
    }

    #[test]
    fn build_agg_path_polygon_closes_but_polyline_does_not() {
        let pts = [("points", "0,0 10,0 10,10")];
        let poly = build_agg_path(&el("polygon", &pts)).expect("polygon");
        let line = build_agg_path(&el("polyline", &pts)).expect("polyline");
        // move_to + 2 line_to = 3; polygon adds a close_polygon vertex.
        assert_eq!(line.total_vertices(), 3);
        assert_eq!(poly.total_vertices(), 4);
        assert!(
            agg_rust::basics::is_end_poly(poly.last_command())
                && agg_rust::basics::is_closed(poly.last_command()),
            "<polygon> must be closed"
        );
        assert_eq!(
            line.last_command(),
            agg_rust::basics::PATH_CMD_LINE_TO,
            "<polyline> must stay open"
        );
    }

    #[test]
    fn build_agg_path_polygon_odd_coordinate_count_drops_the_tail() {
        // chunks_exact(2) silently discards the unpaired trailing number.
        let p = build_agg_path(&el("polygon", &[("points", "0 0 10 10 20")])).expect("5 numbers");
        assert_eq!(p.total_vertices(), 3, "move_to + 1 line_to + close");
    }

    #[test]
    fn build_agg_path_polygon_nan_points_do_not_panic() {
        let p = build_agg_path(&el("polygon", &[("points", "NaN NaN inf inf")]))
            .expect("4 numbers parse");
        assert_eq!(p.total_vertices(), 3);
    }

    #[test]
    fn build_agg_path_polygon_extremely_long_points_does_not_hang() {
        let pts = "1 2 ".repeat(100_000);
        let p = build_agg_path(&el("polygon", &[("points", pts.as_str())])).expect("200k numbers");
        assert_eq!(
            p.total_vertices(),
            100_001,
            "move_to + 99_999 line_to + close"
        );
    }

    // ==================================================================
    // svg_multi_polygon_to_path_storage
    // ==================================================================

    fn point(x: f32, y: f32) -> azul_css::props::basic::SvgPoint {
        azul_css::props::basic::SvgPoint { x, y }
    }

    fn ring(items: Vec<azul_core::svg::SvgPathElement>) -> azul_core::svg::SvgPath {
        azul_core::svg::SvgPath {
            items: azul_core::svg::SvgPathElementVec::from_vec(items),
        }
    }

    fn multi(rings: Vec<azul_core::svg::SvgPath>) -> azul_core::svg::SvgMultiPolygon {
        azul_core::svg::SvgMultiPolygon {
            rings: azul_core::svg::SvgPathVec::from_vec(rings),
        }
    }

    fn line_el(x1: f32, y1: f32, x2: f32, y2: f32) -> azul_core::svg::SvgPathElement {
        azul_core::svg::SvgPathElement::Line(azul_core::svg::SvgLine {
            start: point(x1, y1),
            end: point(x2, y2),
        })
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_empty_is_empty() {
        let p = svg_multi_polygon_to_path_storage(&multi(Vec::new()));
        assert_eq!(p.total_vertices(), 0);
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_empty_ring_emits_no_stray_close() {
        // close_polygon() on an empty path is a no-op (last_command is STOP), so
        // an item-less ring must not push a dangling END_POLY vertex.
        let p = svg_multi_polygon_to_path_storage(&multi(vec![ring(Vec::new())]));
        assert_eq!(p.total_vertices(), 0);
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_line_ring() {
        let p = svg_multi_polygon_to_path_storage(&multi(vec![ring(vec![line_el(
            0.0, 0.0, 10.0, 10.0,
        )])]));
        // move_to(start) + line_to(end) + close_polygon
        assert_eq!(p.total_vertices(), 3);
        let mut x = 0.0;
        let mut y = 0.0;
        assert_eq!(
            p.vertex_idx(0, &mut x, &mut y),
            agg_rust::basics::PATH_CMD_MOVE_TO
        );
        assert_eq!((x, y), (0.0, 0.0), "the first vertex is the line start");
        p.vertex_idx(1, &mut x, &mut y);
        assert_eq!((x, y), (10.0, 10.0));
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_quadratic_and_cubic_arity() {
        let quad = azul_core::svg::SvgPathElement::QuadraticCurve(
            azul_css::props::basic::SvgQuadraticCurve {
                start: point(0.0, 0.0),
                ctrl: point(5.0, 5.0),
                end: point(10.0, 0.0),
            },
        );
        let cubic =
            azul_core::svg::SvgPathElement::CubicCurve(azul_css::props::basic::SvgCubicCurve {
                start: point(0.0, 0.0),
                ctrl_1: point(3.0, 3.0),
                ctrl_2: point(7.0, 3.0),
                end: point(10.0, 0.0),
            });

        // move_to + curve3 (2 vertices) + close
        let p = svg_multi_polygon_to_path_storage(&multi(vec![ring(vec![quad])]));
        assert_eq!(p.total_vertices(), 4);

        // move_to + curve4 (3 vertices) + close
        let p = svg_multi_polygon_to_path_storage(&multi(vec![ring(vec![cubic])]));
        assert_eq!(p.total_vertices(), 5);
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_only_the_first_element_emits_a_move_to() {
        let p = svg_multi_polygon_to_path_storage(&multi(vec![ring(vec![
            line_el(0.0, 0.0, 1.0, 0.0),
            line_el(1.0, 0.0, 1.0, 1.0),
            line_el(1.0, 1.0, 0.0, 0.0),
        ])]));
        // 1 move_to + 3 line_to + 1 close
        assert_eq!(p.total_vertices(), 5);
        let mut x = 0.0;
        let mut y = 0.0;
        assert_eq!(
            p.vertex_idx(1, &mut x, &mut y),
            agg_rust::basics::PATH_CMD_LINE_TO,
            "the 2nd element must not restart the subpath"
        );
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_multiple_rings_each_get_a_move_to() {
        let p = svg_multi_polygon_to_path_storage(&multi(vec![
            ring(vec![line_el(0.0, 0.0, 1.0, 1.0)]),
            ring(vec![line_el(5.0, 5.0, 6.0, 6.0)]),
        ]));
        assert_eq!(p.total_vertices(), 6, "3 vertices per ring");
        let mut x = 0.0;
        let mut y = 0.0;
        assert_eq!(
            p.vertex_idx(3, &mut x, &mut y),
            agg_rust::basics::PATH_CMD_MOVE_TO,
            "ring 2 restarts with a move_to"
        );
        assert_eq!((x, y), (5.0, 5.0));
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_nan_and_infinite_coords_do_not_panic() {
        let p = svg_multi_polygon_to_path_storage(&multi(vec![ring(vec![line_el(
            f32::NAN,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        )])]));
        // A ring with a non-finite point is left out whole: AGG never sees a NaN
        // or an infinite coordinate to rasterize.
        assert_eq!(p.total_vertices(), 0);
    }

    #[test]
    fn svg_multi_polygon_to_path_storage_many_rings_does_not_hang() {
        let rings: Vec<_> = (0..20_000)
            .map(|i| {
                let f = i as f32;
                ring(vec![line_el(f, f, f + 1.0, f + 1.0)])
            })
            .collect();
        let p = svg_multi_polygon_to_path_storage(&multi(rings));
        assert_eq!(p.total_vertices(), 60_000);
    }

    // ==================================================================
    // render_svg_group / render_svg_group_with_style
    // ==================================================================

    #[test]
    fn render_svg_group_empty_node_paints_nothing() {
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&el("svg", &[]), &mut p, &TransAffine::new());
        assert!(is_all_white(&p), "no children -> untouched pixmap");
    }

    #[test]
    fn render_svg_group_text_children_are_skipped() {
        let mut node = el("svg", &[]);
        node.children = XmlNodeChildVec::from_vec(vec![XmlNodeChild::Text("hello".into())]);
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&node, &mut p, &TransAffine::new());
        assert!(is_all_white(&p));
    }

    #[test]
    fn render_svg_group_default_fill_is_black() {
        // A shape with no fill attribute anywhere inherits the SVG default: black.
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[("x", "0"), ("y", "0"), ("width", "8"), ("height", "8")],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 4, 4), [0, 0, 0, 255]);
    }

    #[test]
    fn render_svg_group_fill_none_paints_nothing() {
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[
                    ("x", "0"),
                    ("y", "0"),
                    ("width", "8"),
                    ("height", "8"),
                    ("fill", "none"),
                ],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert!(is_all_white(&p), "fill=none must not paint");
    }

    #[test]
    fn render_svg_group_unparseable_fill_paints_nothing() {
        // parse_svg_color returns None for an unknown paint (e.g. url(#grad)),
        // which is treated exactly like fill="none" — silently no fill.
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[("width", "8"), ("height", "8"), ("fill", "url(#gradient)")],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert!(is_all_white(&p));
    }

    #[test]
    fn render_svg_group_fill_is_inherited_from_the_parent_group() {
        let svg = el_with(
            "svg",
            &[],
            vec![el_with(
                "g",
                &[("fill", "red")],
                vec![el("rect", &[("width", "8"), ("height", "8")])],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(
            px(&p, 4, 4),
            [255, 0, 0, 255],
            "<g fill> must cascade to <rect>"
        );
    }

    #[test]
    fn render_svg_group_element_fill_overrides_the_group_fill() {
        let svg = el_with(
            "svg",
            &[],
            vec![el_with(
                "g",
                &[("fill", "red")],
                vec![el(
                    "rect",
                    &[("width", "8"), ("height", "8"), ("fill", "blue")],
                )],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 4, 4), [0, 0, 255, 255]);
    }

    #[test]
    fn render_svg_group_group_transform_composes_with_the_element_transform() {
        // <g translate(4,0)> <rect translate(0,4) w=4 h=4> lands at (4, 4).
        let svg = el_with(
            "svg",
            &[],
            vec![el_with(
                "g",
                &[("transform", "translate(4,0)")],
                vec![el(
                    "rect",
                    &[
                        ("width", "4"),
                        ("height", "4"),
                        ("fill", "red"),
                        ("transform", "translate(0,4)"),
                    ],
                )],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(
            px(&p, 6, 6),
            [255, 0, 0, 255],
            "the bottom-right quadrant is filled"
        );
        assert_eq!(
            px(&p, 1, 1),
            [255, 255, 255, 255],
            "the top-left stays untouched"
        );
    }

    /// What `<defs>` and `<symbol>` hold is drawn only where a `<use>`
    /// references it (SVG 2 s5.6), not where it stands.
    #[test]
    fn render_svg_group_defs_and_symbol_children_are_not_painted() {
        for container in ["defs", "symbol", "clipPath", "pattern", "linearGradient"] {
            let svg = el_with(
                "svg",
                &[],
                vec![el_with(
                    container,
                    &[],
                    vec![el(
                        "rect",
                        &[("width", "8"), ("height", "8"), ("fill", "red")],
                    )],
                )],
            );
            let mut p = pixmap(8, 8);
            p.fill(255, 255, 255, 255);
            render_svg_group(&svg, &mut p, &TransAffine::new());
            assert!(
                is_all_white(&p),
                "<{container}> content is not painted where it stands"
            );
        }
    }

    /// `<use>` draws the element it references where it stands, moved by
    /// `x` / `y` after its own transform, inheriting the `<use>`'s paints; a
    /// `<symbol>` is fitted into the `<use>`'s width and height.
    #[test]
    fn render_svg_group_use_draws_the_referenced_element() {
        let rect = || el("rect", &[("id", "r"), ("width", "4"), ("height", "4")]);
        let svg = el_with(
            "svg",
            &[],
            vec![
                el_with("defs", &[], vec![rect()]),
                el(
                    "use",
                    &[("href", "#r"), ("x", "2"), ("y", "2"), ("fill", "red")],
                ),
                el(
                    "use",
                    &[
                        ("xlink:href", "#r"),
                        ("transform", "translate(8 0)"),
                        ("y", "8"),
                        ("fill", "#0000ff"),
                    ],
                ),
            ],
        );
        let mut p = pixmap(16, 16);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(
            px(&p, 0, 0),
            [255, 255, 255, 255],
            "the definition itself is not drawn"
        );
        assert_eq!(
            px(&p, 3, 3),
            [255, 0, 0, 255],
            "the first use, at 2,2, in its own red"
        );
        assert_eq!(
            px(&p, 9, 9),
            [0, 0, 255, 255],
            "the second at 8,8: transform, then y"
        );
        assert_eq!(px(&p, 13, 13), [255, 255, 255, 255]);

        // A symbol with a viewBox, fitted into the use's 8 x 8.
        let svg = el_with(
            "svg",
            &[],
            vec![
                el_with(
                    "symbol",
                    &[("id", "s"), ("viewBox", "0 0 2 2")],
                    vec![el(
                        "rect",
                        &[("width", "1"), ("height", "1"), ("fill", "black")],
                    )],
                ),
                el(
                    "use",
                    &[
                        ("href", "#s"),
                        ("x", "4"),
                        ("y", "4"),
                        ("width", "8"),
                        ("height", "8"),
                    ],
                ),
            ],
        );
        let mut p = pixmap(16, 16);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(
            px(&p, 5, 5),
            [0, 0, 0, 255],
            "the symbol's unit square is 4 px at 4,4"
        );
        assert_eq!(px(&p, 7, 7), [0, 0, 0, 255]);
        assert_eq!(px(&p, 9, 9), [255, 255, 255, 255]);

        // A use that references itself (or an unknown id) draws nothing and
        // ends.
        let svg = el_with(
            "svg",
            &[],
            vec![
                el_with(
                    "g",
                    &[("id", "loop")],
                    vec![el("use", &[("href", "#loop")])],
                ),
                el("use", &[("href", "#nothing")]),
            ],
        );
        let mut p = pixmap(4, 4);
        render_svg_group(&svg, &mut p, &TransAffine::new());
    }

    /// A `fill="url(#p)"` with a `<pattern>` repeats the pattern's tile:
    /// in user units (`userSpaceOnUse`) or as a fraction of the shape's box
    /// (the default).
    #[test]
    fn render_svg_group_pattern_fill_repeats_its_tile() {
        // A 4 x 4 tile with a 2 x 2 black square in its top-left corner.
        let pattern = |id: &str, attrs: &[(&str, &str)]| {
            let mut all = vec![("id", id)];
            all.extend_from_slice(attrs);
            el_with(
                "pattern",
                &all,
                vec![el(
                    "rect",
                    &[("width", "2"), ("height", "2"), ("fill", "black")],
                )],
            )
        };
        let svg = el_with(
            "svg",
            &[],
            vec![
                el_with(
                    "defs",
                    &[],
                    vec![pattern(
                        "p",
                        &[
                            ("width", "4"),
                            ("height", "4"),
                            ("patternUnits", "userSpaceOnUse"),
                        ],
                    )],
                ),
                el(
                    "rect",
                    &[("width", "16"), ("height", "16"), ("fill", "url(#p)")],
                ),
            ],
        );
        let mut p = pixmap(16, 16);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        for (x, y, black) in [
            (0, 0, true),
            (1, 1, true),
            (2, 2, false),
            (3, 3, false),
            (5, 4, true),
            (9, 13, true),
            (10, 14, false),
            (14, 1, false),
        ] {
            let expected = if black {
                [0, 0, 0, 255]
            } else {
                [255, 255, 255, 255]
            };
            assert_eq!(px(&p, x, y), expected, "pixel {x},{y}");
        }

        // objectBoundingBox: a quarter of the 8..24 box is an 8px tile.
        let svg = el_with(
            "svg",
            &[],
            vec![
                pattern(
                    "q",
                    &[("width", "0.5"), ("height", "0.5"), ("viewBox", "0 0 4 4")],
                ),
                el(
                    "rect",
                    &[
                        ("x", "8"),
                        ("y", "8"),
                        ("width", "16"),
                        ("height", "16"),
                        ("fill", "url(#q)"),
                    ],
                ),
            ],
        );
        let mut p = pixmap(32, 32);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 4, 4), [255, 255, 255, 255], "outside the rect");
        assert_eq!(
            px(&p, 9, 9),
            [0, 0, 0, 255],
            "the first tile's square (8..12)"
        );
        assert_eq!(px(&p, 13, 13), [255, 255, 255, 255]);
        assert_eq!(px(&p, 17, 9), [0, 0, 0, 255], "the next tile (16..20)");
        assert!(is_all_white_at(&p, 20, 20, 4), "the rest of the last tile");
    }

    fn is_all_white_at(p: &AzulPixmap, x: u32, y: u32, n: u32) -> bool {
        (y..y + n).all(|yy| (x..x + n).all(|xx| px(p, xx, yy) == [255, 255, 255, 255]))
    }

    /// `<image>` with a PNG `data:` URI is drawn into its box.
    #[test]
    fn render_svg_group_image_draws_a_data_uri_png() {
        // A 2 x 2 PNG: opaque red, made with the encoder here.
        let mut red = pixmap(2, 2);
        red.fill(255, 0, 0, 255);
        let png = red.encode_png().expect("encode");
        let uri = {
            use base64::Engine as _;
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(png)
            )
        };
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "image",
                &[
                    ("href", &uri),
                    ("x", "4"),
                    ("y", "4"),
                    ("width", "8"),
                    ("height", "8"),
                ],
            )],
        );
        let mut p = pixmap(16, 16);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 8, 8), [255, 0, 0, 255], "inside the image's box");
        assert_eq!(px(&p, 2, 2), [255, 255, 255, 255], "outside it");
        assert_eq!(px(&p, 14, 14), [255, 255, 255, 255]);
    }

    #[test]
    fn render_svg_group_opacity_greater_than_one_saturates_to_opaque() {
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[
                    ("width", "8"),
                    ("height", "8"),
                    ("fill", "red"),
                    ("fill-opacity", "1000"),
                ],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(
            px(&p, 4, 4),
            [255, 0, 0, 255],
            "alpha clamps at 255, it must not wrap"
        );
    }

    #[test]
    fn render_svg_group_negative_opacity_becomes_transparent_not_wrapped() {
        // 255 * -1 = -255; `.min(255.0) as u8` is a *saturating* cast in Rust, so
        // it lands on 0 (fully transparent) rather than wrapping to 1.
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[
                    ("width", "8"),
                    ("height", "8"),
                    ("fill", "red"),
                    ("fill-opacity", "-1"),
                ],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert!(is_all_white(&p), "negative opacity must not paint");
    }

    #[test]
    fn render_svg_group_nan_and_garbage_opacity_do_not_panic() {
        for op in ["NaN", "inf", "-inf", "junk", "", "1e400"] {
            let svg = el_with(
                "svg",
                &[],
                vec![el(
                    "rect",
                    &[
                        ("width", "8"),
                        ("height", "8"),
                        ("fill", "red"),
                        ("fill-opacity", op),
                        ("opacity", op),
                    ],
                )],
            );
            let mut p = pixmap(8, 8);
            p.fill(255, 255, 255, 255);
            render_svg_group(&svg, &mut p, &TransAffine::new());
        }
    }

    #[test]
    fn render_svg_group_missing_stroke_paints_nothing() {
        // Unlike fill, a missing stroke means "no stroke" (not black), so a bare
        // <line> paints nothing at all.
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "line",
                &[("x1", "0"), ("y1", "4"), ("x2", "8"), ("y2", "4")],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert!(is_all_white(&p), "no stroke attribute -> nothing painted");
    }

    #[test]
    fn render_svg_group_stroke_paints_a_line() {
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "line",
                &[
                    ("x1", "0"),
                    ("y1", "4"),
                    ("x2", "8"),
                    ("y2", "4"),
                    ("stroke", "red"),
                    ("stroke-width", "2"),
                ],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert!(
            !is_all_white(&p),
            "a stroked line across the middle must paint something"
        );
    }

    /// `mix-blend-mode` on a group (attribute or `style`) puts the group
    /// onto what the document drew below it with that blend: yellow over cyan
    /// multiplies to green. `opacity` on a group fades the group as one
    /// picture: two overlapping squares at 50 % do not darken where they
    /// overlap.
    #[test]
    fn render_svg_group_mix_blend_mode_and_group_opacity() {
        let square = |x: &str, fill: &str| {
            el(
                "rect",
                &[
                    ("x", x),
                    ("y", "0"),
                    ("width", "16"),
                    ("height", "32"),
                    ("fill", fill),
                ],
            )
        };
        for blend in [
            vec![("mix-blend-mode", "multiply")],
            vec![("style", "mix-blend-mode: multiply")],
        ] {
            let svg = el_with(
                "svg",
                &[],
                vec![
                    square("0", "#00ffff"),
                    el_with("g", &blend, vec![square("8", "#ffff00")]),
                ],
            );
            let mut p = pixmap(32, 32);
            p.fill(255, 255, 255, 255);
            render_svg_group(&svg, &mut p, &TransAffine::new());
            assert_eq!(px(&p, 4, 16), [0, 255, 255, 255], "{blend:?}: cyan alone");
            assert_eq!(px(&p, 12, 16), [0, 255, 0, 255], "{blend:?}: cyan x yellow");
            assert_eq!(
                px(&p, 20, 16),
                [255, 255, 0, 255],
                "{blend:?}: yellow x white"
            );
            assert_eq!(px(&p, 28, 16), [255, 255, 255, 255], "{blend:?}: nothing");
        }
        // Without the blend the yellow covers the cyan.
        let svg = el_with(
            "svg",
            &[],
            vec![
                square("0", "#00ffff"),
                el_with("g", &[], vec![square("8", "#ffff00")]),
            ],
        );
        let mut p = pixmap(32, 32);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 12, 16), [255, 255, 0, 255]);

        // Group opacity: black squares at 0..16 and 8..24 in a group at 0.5
        // are one grey where they overlap and where they do not.
        let svg = el_with(
            "svg",
            &[],
            vec![el_with(
                "g",
                &[("opacity", "0.5")],
                vec![square("0", "black"), square("8", "black")],
            )],
        );
        let mut p = pixmap(32, 32);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        let alone = px(&p, 4, 16);
        assert!((126..=129).contains(&alone[0]), "{alone:?}");
        assert_eq!(px(&p, 12, 16), alone, "the overlap is no darker");
        assert_eq!(px(&p, 28, 16), [255, 255, 255, 255]);
    }

    /// A `<path>` subpath without `Z` is stroked open: nothing joins its
    /// last point to its first (a road drawn as `M..L..L` got a straight line
    /// back across the map). With `Z` the closing segment is there, and the
    /// fill closes both.
    #[test]
    fn render_svg_group_open_path_stroke_has_no_closing_segment() {
        // Two sides of a square, 4..28; the closing segment would be the
        // diagonal from (28, 28) back to (4, 4), through (16, 16).
        let stroked = |d: &str| {
            let svg = el_with(
                "svg",
                &[],
                vec![el(
                    "path",
                    &[
                        ("d", d),
                        ("fill", "none"),
                        ("stroke", "black"),
                        ("stroke-width", "3"),
                    ],
                )],
            );
            let mut p = pixmap(32, 32);
            p.fill(255, 255, 255, 255);
            render_svg_group(&svg, &mut p, &TransAffine::new());
            p
        };
        let open = stroked("M4 4 L28 4 L28 28");
        assert_eq!(
            px(&open, 16, 4),
            [0, 0, 0, 255],
            "the first side is stroked"
        );
        assert_eq!(
            px(&open, 28, 16),
            [0, 0, 0, 255],
            "the second side is stroked"
        );
        assert_eq!(
            px(&open, 16, 16),
            [255, 255, 255, 255],
            "no closing diagonal"
        );
        let closed = stroked("M4 4 L28 4 L28 28 Z");
        assert_eq!(
            px(&closed, 16, 16),
            [0, 0, 0, 255],
            "Z strokes the diagonal"
        );
        // An open subpath followed by a closed one: each keeps its own end.
        let both = stroked("M4 4 L28 4 L28 28 M4 20 L12 20 L4 28 Z");
        assert_eq!(
            px(&both, 16, 16),
            [255, 255, 255, 255],
            "the first stays open"
        );
        // (4, 24) lies on the second one's closing segment only.
        assert_eq!(px(&both, 4, 24), [0, 0, 0, 255], "the second is closed");
        assert_eq!(px(&open, 4, 24), [255, 255, 255, 255]);

        // The fill closes an open subpath all the same.
        let svg = el_with(
            "svg",
            &[],
            vec![el("path", &[("d", "M4 4 L28 4 L28 28"), ("fill", "black")])],
        );
        let mut p = pixmap(32, 32);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 24, 8), [0, 0, 0, 255], "inside the implied triangle");
        assert_eq!(px(&p, 8, 24), [255, 255, 255, 255], "outside it");
    }

    #[test]
    fn render_svg_group_degenerate_stroke_widths_do_not_panic_or_hang() {
        for w in ["0", "-5", "NaN", "inf", "1e400", "junk"] {
            let svg = el_with(
                "svg",
                &[],
                vec![el(
                    "line",
                    &[
                        ("x1", "0"),
                        ("y1", "4"),
                        ("x2", "8"),
                        ("y2", "4"),
                        ("stroke", "black"),
                        ("stroke-width", w),
                    ],
                )],
            );
            let mut p = pixmap(8, 8);
            p.fill(255, 255, 255, 255);
            render_svg_group(&svg, &mut p, &TransAffine::new());
        }
    }

    #[test]
    fn render_svg_group_nan_transform_does_not_panic() {
        // A NaN transform maps every vertex to NaN. The contract asserted here is
        // only that the rasterizer survives it (whatever it chooses to paint) —
        // `f64 as i32` saturates rather than trapping, so this must not panic.
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[
                    ("width", "8"),
                    ("height", "8"),
                    ("fill", "red"),
                    ("transform", "scale(NaN)"),
                ],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(p.data().len(), 8 * 8 * 4, "the pixmap must stay intact");
    }

    #[test]
    fn render_svg_group_infinite_transform_does_not_panic() {
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "circle",
                &[
                    ("cx", "4"),
                    ("cy", "4"),
                    ("r", "2"),
                    ("fill", "red"),
                    ("transform", "scale(1e400)"),
                ],
            )],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
    }

    #[test]
    fn render_svg_group_with_style_explicit_parent_style_is_used() {
        let style = SvgInheritedStyle {
            fill: Some("red".to_string()),
            ..SvgInheritedStyle::default()
        };
        let svg = el_with(
            "svg",
            &[],
            vec![el("rect", &[("width", "8"), ("height", "8")])],
        );
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group_with_style(&svg, &mut p, &TransAffine::new(), &style);
        assert_eq!(px(&p, 4, 4), [255, 0, 0, 255], "the passed-in fill wins");
    }

    #[test]
    fn render_svg_group_with_style_on_a_1x1_pixmap_does_not_panic() {
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[("width", "1000"), ("height", "1000"), ("fill", "red")],
            )],
        );
        let mut p = pixmap(1, 1);
        render_svg_group_with_style(
            &svg,
            &mut p,
            &TransAffine::new(),
            &SvgInheritedStyle::default(),
        );
        assert_eq!(px(&p, 0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn render_svg_group_deep_nesting_does_not_stack_overflow() {
        // render_svg_group_with_style recurses once per nesting level, down to
        // `ContentLimits::svg_depth`: what lies deeper is left out. The tree itself is
        // made and dropped level by level, so this runs on a 128 MiB stack.
        let child = std::thread::Builder::new()
            .stack_size(128 * 1024 * 1024)
            .spawn(|| {
                const DEPTH: usize = 4_000;
                let mut node = el("rect", &[("width", "8"), ("height", "8"), ("fill", "red")]);
                for _ in 0..DEPTH {
                    node = el_with("g", &[], vec![node]);
                }
                let svg = el_with("svg", &[], vec![node]);
                let mut p = pixmap(8, 8);
                p.fill(255, 255, 255, 255);
                render_svg_group(&svg, &mut p, &TransAffine::new());
                px(&p, 4, 4)
            })
            .expect("spawn");
        assert_eq!(
            child
                .join()
                .expect("4000-deep <g> nesting must not overflow"),
            [255, 255, 255, 255]
        );
    }

    #[test]
    fn render_svg_group_many_siblings_does_not_hang() {
        let children: Vec<_> = (0..5_000)
            .map(|i| {
                el(
                    "rect",
                    &[
                        ("x", "0"),
                        ("y", "0"),
                        ("width", "8"),
                        ("height", "8"),
                        ("fill", if i % 2 == 0 { "red" } else { "blue" }),
                    ],
                )
            })
            .collect();
        let svg = el_with("svg", &[], children);
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group(&svg, &mut p, &TransAffine::new());
        assert_eq!(px(&p, 4, 4), [0, 0, 255, 255], "the last sibling wins");
    }

    // ==================================================================
    // render_svg_to_png  (parser, public)
    // ==================================================================

    const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G'];

    #[test]
    fn render_svg_to_png_valid_minimal() {
        let png = render_svg_to_png(MINIMAL_SVG, 16, 16).expect("positive control must render");
        assert!(png.starts_with(PNG_MAGIC), "the output must be a real PNG");
    }

    #[test]
    fn render_svg_to_png_round_trips_through_decode_png() {
        let png = render_svg_to_png(MINIMAL_SVG, 16, 16).expect("render");
        let decoded = AzulPixmap::decode_png(&png).expect("our own PNG must decode");
        assert_eq!((decoded.width(), decoded.height()), (16, 16));
        let [r, g, b, a] = px(&decoded, 8, 8);
        assert!(
            r > 200 && g < 60 && b < 60 && a == 255,
            "the red rect must survive the encode/decode round-trip, got {:?}",
            [r, g, b, a]
        );
    }

    #[test]
    fn render_svg_to_png_empty_and_whitespace_input_is_err() {
        assert!(render_svg_to_png(b"", 16, 16).is_err());
        assert!(render_svg_to_png(b"   ", 16, 16).is_err());
        assert!(render_svg_to_png(b"\t\n\r ", 16, 16).is_err());
    }

    #[test]
    fn render_svg_to_png_invalid_utf8_is_err_not_panic() {
        let err = render_svg_to_png(&[0xFF, 0xFE, 0x00], 16, 16).expect_err("invalid UTF-8");
        assert!(err.contains("UTF-8"), "expected a UTF-8 error, got: {err}");

        assert!(
            render_svg_to_png(&[0x80], 16, 16).is_err(),
            "lone continuation byte"
        );
        assert!(
            render_svg_to_png(&[0xED, 0xA0, 0x80], 16, 16).is_err(),
            "encoded surrogate"
        );
    }

    #[test]
    fn render_svg_to_png_garbage_is_err_never_panics() {
        for data in [
            &b"garbage"[..],
            &b"<<<<<<"[..],
            &b"<svg"[..],
            &b"</svg>"[..],
            &b"\x00\x01\x02\x03"[..],
            &b"{\"json\": true}"[..],
        ] {
            assert!(
                render_svg_to_png(data, 16, 16).is_err(),
                "{data:?} must not render"
            );
        }
    }

    #[test]
    fn render_svg_to_png_without_an_svg_root_is_err() {
        let err = render_svg_to_png(b"<html><body></body></html>", 16, 16).expect_err("no <svg>");
        assert!(err.contains("No <svg> root"), "got: {err}");
    }

    #[test]
    fn render_svg_to_png_root_tag_is_case_insensitive() {
        let png = render_svg_to_png(br#"<SVG viewBox="0 0 8 8"></SVG>"#, 8, 8)
            .expect("<SVG> must be recognised");
        assert!(png.starts_with(PNG_MAGIC));
    }

    #[test]
    fn render_svg_to_png_zero_target_dimensions_are_err_not_panic() {
        let err = render_svg_to_png(MINIMAL_SVG, 0, 16).expect_err("0 width");
        assert!(err.contains("pixmap"), "got: {err}");
        assert!(render_svg_to_png(MINIMAL_SVG, 16, 0).is_err());
        assert!(render_svg_to_png(MINIMAL_SVG, 0, 0).is_err());
    }

    #[test]
    fn render_svg_to_png_one_by_one_target() {
        let png = render_svg_to_png(MINIMAL_SVG, 1, 1).expect("1x1 must render");
        let decoded = AzulPixmap::decode_png(&png).expect("decode");
        assert_eq!((decoded.width(), decoded.height()), (1, 1));
    }

    #[test]
    fn render_svg_to_png_missing_viewbox_falls_back_to_the_target_size() {
        // Without a viewBox the scale is target/target == 1, so the rect maps 1:1.
        let png = render_svg_to_png(
            br#"<svg><rect x="0" y="0" width="16" height="16" fill="red"/></svg>"#,
            16,
            16,
        )
        .expect("render");
        let decoded = AzulPixmap::decode_png(&png).expect("decode");
        let [r, g, b, _] = px(&decoded, 8, 8);
        assert!(r > 200 && g < 60 && b < 60, "got {:?}", [r, g, b]);
    }

    #[test]
    fn render_svg_to_png_zero_area_viewbox_divides_by_zero_without_panicking() {
        // vb_w == 0 -> sx == inf -> scale == inf. Must degrade, not crash.
        let png = render_svg_to_png(
            br#"<svg viewBox="0 0 0 0"><rect width="8" height="8" fill="red"/></svg>"#,
            8,
            8,
        )
        .expect("must still produce a PNG");
        assert!(png.starts_with(PNG_MAGIC));
    }

    #[test]
    fn render_svg_to_png_nan_viewbox_does_not_panic() {
        let png = render_svg_to_png(
            br#"<svg viewBox="NaN NaN NaN NaN"><rect width="8" height="8" fill="red"/></svg>"#,
            8,
            8,
        )
        .expect("must still produce a PNG");
        assert!(png.starts_with(PNG_MAGIC));
    }

    #[test]
    fn render_svg_to_png_boundary_numeric_attributes_do_not_panic() {
        for svg in [
            &br#"<svg viewBox="0 0 8 8"><rect width="1e400" height="1e400" fill="red"/></svg>"#[..],
            &br#"<svg viewBox="0 0 8 8"><rect width="NaN" height="NaN" fill="red"/></svg>"#[..],
            &br#"<svg viewBox="0 0 8 8"><circle cx="0" cy="0" r="1e308" fill="red"/></svg>"#[..],
            &br#"<svg viewBox="0 0 8 8"><rect x="-0" y="-0" width="8" height="8" fill="red"/></svg>"#[..],
            &br#"<svg viewBox="1e-400 0 8 8"><rect width="8" height="8" fill="red"/></svg>"#[..],
            &br#"<svg viewBox="0 0 8 8"><line x1="-1e300" y1="-1e300" x2="1e300" y2="1e300" stroke="red"/></svg>"#[..],
        ] {
            let out = render_svg_to_png(svg, 8, 8);
            assert!(out.is_ok(), "{}", String::from_utf8_lossy(svg));
        }
    }

    #[test]
    fn render_svg_to_png_unicode_content_does_not_panic() {
        let svg = "<svg viewBox=\"0 0 8 8\"><title>\u{1F600} \u{4F60}\u{597D} \
                   e\u{301}</title><rect width=\"8\" height=\"8\" fill=\"red\"/></svg>";
        let png = render_svg_to_png(svg.as_bytes(), 8, 8).expect("unicode text must not break");
        assert!(png.starts_with(PNG_MAGIC));
    }

    #[test]
    fn render_svg_to_png_extremely_long_input_does_not_hang() {
        // ~1 MB of text content inside an element the renderer never draws.
        let svg = format!(
            "<svg viewBox=\"0 0 8 8\"><desc>{}</desc><rect width=\"8\" height=\"8\" \
             fill=\"red\"/></svg>",
            "a".repeat(1_000_000)
        );
        let png = render_svg_to_png(svg.as_bytes(), 8, 8).expect("render");
        assert!(png.starts_with(PNG_MAGIC));
    }

    #[test]
    fn render_svg_to_png_deeply_nested_groups_do_not_stack_overflow() {
        // The XML tokenizer is iterative, but render_svg_group_with_style is not.
        // Give it a 128 MiB stack so a real 4000-deep document is a clean test.
        let out = std::thread::Builder::new()
            .stack_size(128 * 1024 * 1024)
            .spawn(|| {
                const DEPTH: usize = 4_000;
                let svg = format!(
                    "<svg viewBox=\"0 0 8 8\">{}<rect width=\"8\" height=\"8\" \
                     fill=\"red\"/>{}</svg>",
                    "<g>".repeat(DEPTH),
                    "</g>".repeat(DEPTH)
                );
                render_svg_to_png(svg.as_bytes(), 8, 8).is_ok()
            })
            .expect("spawn")
            .join()
            .expect("4000-deep nesting must not overflow the stack");
        assert!(out);
    }

    // ==================================================================
    // render_svg_to_imageref  (parser, public)
    // ==================================================================

    #[test]
    fn render_svg_to_imageref_valid_minimal() {
        let img = render_svg_to_imageref(MINIMAL_SVG, 16, 16).expect("positive control");
        let size = img.get_size();
        assert_eq!((size.width as u32, size.height as u32), (16, 16));
    }

    #[test]
    fn render_svg_to_imageref_empty_and_garbage_input_is_err() {
        assert!(render_svg_to_imageref(b"", 16, 16).is_err());
        assert!(render_svg_to_imageref(b"   ", 16, 16).is_err());
        assert!(render_svg_to_imageref(b"garbage", 16, 16).is_err());
        assert!(render_svg_to_imageref(b"<html></html>", 16, 16).is_err());
    }

    #[test]
    fn render_svg_to_imageref_invalid_utf8_is_err_not_panic() {
        let err = render_svg_to_imageref(&[0xFF, 0xFE, 0x00], 16, 16).expect_err("invalid UTF-8");
        assert!(err.contains("UTF-8"), "got: {err}");
    }

    #[test]
    fn render_svg_to_imageref_zero_target_dimensions_are_err_not_panic() {
        assert!(render_svg_to_imageref(MINIMAL_SVG, 0, 16).is_err());
        assert!(render_svg_to_imageref(MINIMAL_SVG, 16, 0).is_err());
        assert!(render_svg_to_imageref(MINIMAL_SVG, 0, 0).is_err());
    }

    #[test]
    fn render_svg_to_imageref_non_square_target_keeps_the_requested_size() {
        // The scale is min(sx, sy) — an aspect-mismatched target must still
        // produce a pixmap of exactly the requested dimensions.
        let img = render_svg_to_imageref(MINIMAL_SVG, 32, 8).expect("render");
        let size = img.get_size();
        assert_eq!((size.width as u32, size.height as u32), (32, 8));
    }

    #[test]
    fn render_svg_to_imageref_degenerate_viewbox_does_not_panic() {
        let img = render_svg_to_imageref(
            br#"<svg viewBox="0 0 0 0"><rect width="8" height="8" fill="red"/></svg>"#,
            8,
            8,
        )
        .expect("a zero-area viewBox must still build an ImageRef");
        let size = img.get_size();
        assert_eq!((size.width as u32, size.height as u32), (8, 8));
    }

    // ==================================================================
    // paint context: currentColor and the palette remap (icon recolouring)
    // ==================================================================

    const HOST_RED: ColorU = ColorU {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    const REMAP_BLUE: ColorU = ColorU {
        r: 0,
        g: 0,
        b: 255,
        a: 255,
    };

    fn painted(svg: &XmlNode, paint: &SvgPaintContext) -> AzulPixmap {
        let mut p = pixmap(8, 8);
        p.fill(255, 255, 255, 255);
        render_svg_group_painted(svg, &mut p, &TransAffine::new(), paint);
        p
    }

    fn host(color: ColorU) -> SvgPaintContext {
        SvgPaintContext {
            current_color: Some(color),
            palette: Vec::new(),
        }
    }

    fn full_rect(pairs: &[(&str, &str)]) -> XmlNode {
        let mut attrs = vec![("width", "8"), ("height", "8")];
        attrs.extend_from_slice(pairs);
        el_with("svg", &[], vec![el("rect", &attrs)])
    }

    #[test]
    fn current_color_paints_the_colour_the_host_gives_it() {
        let p = painted(&full_rect(&[("fill", "currentColor")]), &host(HOST_RED));
        assert_eq!(px(&p, 4, 4), [255, 0, 0, 255]);
    }

    #[test]
    fn current_color_is_case_insensitive_and_read_from_style_too() {
        let p = painted(&full_rect(&[("style", "fill:currentcolor")]), &host(HOST_RED));
        assert_eq!(px(&p, 4, 4), [255, 0, 0, 255]);
    }

    #[test]
    fn current_color_without_a_host_colour_is_black() {
        let p = painted(
            &full_rect(&[("fill", "currentColor")]),
            &SvgPaintContext::default(),
        );
        assert_eq!(px(&p, 4, 4), [0, 0, 0, 255], "black is the initial `color`");
    }

    #[test]
    fn a_stroke_in_current_color_takes_the_host_colour() {
        let svg = el_with(
            "svg",
            &[],
            vec![el(
                "rect",
                &[
                    ("x", "2"),
                    ("y", "2"),
                    ("width", "4"),
                    ("height", "4"),
                    ("fill", "none"),
                    ("stroke", "currentColor"),
                    ("stroke-width", "2"),
                ],
            )],
        );
        let p = painted(&svg, &host(HOST_RED));
        assert_eq!(px(&p, 2, 4), [255, 0, 0, 255], "on the stroke");
        assert_eq!(px(&p, 4, 4), [255, 255, 255, 255], "inside: fill none");
    }

    #[test]
    fn the_documents_own_color_beats_the_hosts() {
        let svg = el_with(
            "svg",
            &[],
            vec![el_with(
                "g",
                &[("color", "#00ff00")],
                vec![el(
                    "rect",
                    &[("width", "8"), ("height", "8"), ("fill", "currentColor")],
                )],
            )],
        );
        let p = painted(&svg, &host(HOST_RED));
        assert_eq!(px(&p, 4, 4), [0, 255, 0, 255]);
    }

    #[test]
    fn a_palette_swaps_the_listed_paint_and_nothing_else() {
        let svg = el_with(
            "svg",
            &[],
            vec![
                el(
                    "rect",
                    &[("width", "4"), ("height", "8"), ("fill", "#000000")],
                ),
                el(
                    "rect",
                    &[("x", "4"), ("width", "4"), ("height", "8"), ("fill", "#00ff00")],
                ),
            ],
        );
        let paint = SvgPaintContext {
            current_color: None,
            palette: vec![(
                ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                REMAP_BLUE,
            )],
        };
        let p = painted(&svg, &paint);
        assert_eq!(px(&p, 1, 4), [0, 0, 255, 255], "the listed paint is swapped");
        assert_eq!(px(&p, 6, 4), [0, 255, 0, 255], "an unlisted paint is kept");
    }

    #[test]
    fn a_palette_remaps_the_implicit_black_fill() {
        // No `fill` at all is SVG's black: a literal paint the author left out.
        let paint = SvgPaintContext {
            current_color: None,
            palette: vec![(
                ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                REMAP_BLUE,
            )],
        };
        let p = painted(&full_rect(&[]), &paint);
        assert_eq!(px(&p, 4, 4), [0, 0, 255, 255]);
    }

    #[test]
    fn a_palette_does_not_touch_current_color() {
        let paint = SvgPaintContext {
            current_color: Some(HOST_RED),
            palette: vec![(HOST_RED, REMAP_BLUE)],
        };
        let p = painted(&full_rect(&[("fill", "currentColor")]), &paint);
        assert_eq!(px(&p, 4, 4), [255, 0, 0, 255], "currentColor is the host's colour");
    }

    #[test]
    fn only_current_color_paint_makes_a_monochrome_document() {
        assert!(svg_uses_only_current_color(
            br#"<svg><path d="M0 0h4v4z" fill="currentColor"/><rect fill="none" stroke="currentColor"/></svg>"#
        ));
        assert!(svg_uses_only_current_color(
            br#"<svg><g style="fill:currentColor"><path d="M0 0h4v4z"/></g></svg>"#
        ));
        assert!(
            !svg_uses_only_current_color(
                br#"<svg><path d="M0 0h4v4z" fill="currentColor"/><path d="M0 0h4v4z"/></svg>"#
            ),
            "a shape with no fill is black, a literal colour"
        );
        assert!(!svg_uses_only_current_color(
            br##"<svg><path d="M0 0h4v4z" fill="#ff0000"/></svg>"##
        ));
        assert!(
            !svg_uses_only_current_color(br#"<svg><path d="M0 0h4v4z" fill="none"/></svg>"#),
            "nothing painted in currentColor is not a currentColor icon"
        );
        assert!(!svg_uses_only_current_color(b"not xml at all"));
    }

    #[test]
    fn the_natural_size_is_width_and_height_then_the_view_box() {
        assert_eq!(
            svg_natural_size(br#"<svg width="24" height="16px"></svg>"#),
            Some((24.0, 16.0))
        );
        assert_eq!(
            svg_natural_size(br#"<svg viewBox="0 0 32 20"></svg>"#),
            Some((32.0, 20.0))
        );
        assert_eq!(svg_natural_size(br#"<svg></svg>"#), None);
        assert_eq!(svg_natural_size(b"garbage"), None);
    }

    #[test]
    fn a_painted_imageref_takes_the_host_colour() {
        let img = render_svg_to_imageref_painted(
            br#"<svg viewBox="0 0 4 4"><rect width="4" height="4" fill="currentColor"/></svg>"#,
            4,
            4,
            &host(HOST_RED),
        )
        .expect("render");
        let size = img.get_size();
        assert_eq!((size.width as u32, size.height as u32), (4, 4));
    }

    /// The stroke properties of an SVG shape (SVG 2 s13.5): `stroke-linecap`
    /// (default `butt`), `stroke-linejoin` (default `miter`, limit 4) and
    /// `stroke-dasharray`. The CPU renderer drew every stroke with round caps,
    /// round joins and no dashes (PDF9: a dashed line came out solid, a
    /// square-ended one rounded).
    #[test]
    fn an_svg_stroke_takes_its_linecap_linejoin_and_dasharray() {
        const WHITE: [u8; 4] = [255, 255, 255, 255];
        const RED_PX: [u8; 4] = [255, 0, 0, 255];
        let render = |child: XmlNode| {
            let svg = el_with("svg", &[], vec![child]);
            let mut p = pixmap(40, 40);
            p.fill(255, 255, 255, 255);
            render_svg_group(&svg, &mut p, &TransAffine::new());
            p
        };

        // A 6px line from (10, 10) to (30, 10).
        let line = |extra: &[(&'static str, &'static str)]| {
            let mut a = vec![
                ("x1", "10"),
                ("y1", "10"),
                ("x2", "30"),
                ("y2", "10"),
                ("stroke", "red"),
                ("stroke-width", "6"),
            ];
            a.extend_from_slice(extra);
            el("line", &a)
        };
        let p = render(line(&[]));
        assert_eq!(
            px(&p, 8, 10),
            WHITE,
            "a butt cap (the default) ends the stroke at its end point"
        );
        assert_eq!(px(&p, 12, 10), RED_PX, "the line itself");
        let p = render(line(&[("stroke-linecap", "square")]));
        assert_eq!(
            px(&p, 7, 7),
            RED_PX,
            "a square cap extends the stroke by half its width, corners included"
        );
        let p = render(line(&[("stroke-linecap", "round")]));
        assert_eq!(px(&p, 8, 10), RED_PX, "a round cap reaches past the end");
        assert_ne!(px(&p, 7, 7), RED_PX, "but not into the corner");

        // A 6px right angle with its corner at (5, 5): a miter fills the
        // outer corner square [2, 5] x [2, 5]; a round or bevel join does not
        // reach its corner pixel (2, 2).
        let corner = |join: Option<&'static str>| {
            let mut a = vec![
                ("d", "M5 30 L5 5 L30 5"),
                ("fill", "none"),
                ("stroke", "red"),
                ("stroke-width", "6"),
            ];
            if let Some(j) = join {
                a.push(("stroke-linejoin", j));
            }
            el("path", &a)
        };
        assert_eq!(
            px(&render(corner(None)), 2, 2),
            RED_PX,
            "a miter join (the default) fills the outer corner"
        );
        assert_ne!(
            px(&render(corner(Some("round"))), 2, 2),
            RED_PX,
            "a round join cuts it"
        );
        assert_ne!(
            px(&render(corner(Some("bevel"))), 2, 2),
            RED_PX,
            "a bevel join cuts it"
        );

        // A 4px dashed line, 5 on / 5 off from x = 0.
        let dashed = |extra: &[(&'static str, &'static str)]| {
            let mut a = vec![
                ("x1", "0"),
                ("y1", "10"),
                ("x2", "40"),
                ("y2", "10"),
                ("stroke", "red"),
                ("stroke-width", "4"),
                ("stroke-dasharray", "5 5"),
            ];
            a.extend_from_slice(extra);
            el("line", &a)
        };
        let p = render(dashed(&[]));
        assert_eq!(px(&p, 2, 10), RED_PX, "the first dash");
        assert_eq!(px(&p, 7, 10), WHITE, "the first gap");
        assert_eq!(px(&p, 12, 10), RED_PX, "the second dash");
        let p = render(dashed(&[("stroke-dashoffset", "5")]));
        assert_eq!(px(&p, 2, 10), WHITE, "an offset of 5 starts with the gap");
        assert_eq!(px(&p, 7, 10), RED_PX, "and the dash follows");
    }
}

/// `<text>`: an SVG's text is drawn like its shapes, in the font its
/// `@font-face` embeds (the SVG of a PDF page carries its fonts that way),
/// else in the installed family it names.
#[cfg(all(
    test,
    feature = "std",
    feature = "xml",
    feature = "text_layout",
    feature = "font_loading"
))]
mod svg_text_tests {
    use base64::Engine as _;

    /// A page as printpdf writes it: the font embedded by a `data:` URI, one
    /// `<text>` at the origin, placed by its transform (baseline at y 60).
    fn page_with_text(text: &str) -> String {
        let font = base64::engine::general_purpose::STANDARD
            .encode(crate::text3::mock_fonts::MOCK_MONO_TTF);
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200px\" height=\"100px\" \
             viewBox=\"0 0 200 100\">\n<style>\n@font-face {{ font-family: \"F1\"; src: \
             url(\"data:font/otf;charset=utf-8;base64,{font}\"); }}</style>\n<text x=\"0\" \
             y=\"0\" font-family=\"F1\" font-size=\"40\" font-weight=\"normal\" \
             font-style=\"normal\" fill=\"rgb(0, 0, 0)\" stroke=\"none\" stroke-width=\"1\" \
             transform=\"matrix(1 -0 -0 1 10 60)\">{text}</text></svg>"
        )
    }

    /// The box around the dark pixels of `svg` drawn `w` x `h` on white:
    /// `(min_x, min_y, max_x, max_y)`, `None` when nothing dark was drawn.
    fn ink(svg: &str, w: u32, h: u32) -> Option<(usize, usize, usize, usize)> {
        let image =
            super::render_svg_to_raw_image_over(svg.as_bytes(), w, h, Some((255, 255, 255, 255)))
                .expect("the page renders");
        let azul_core::resources::RawImageData::U8(pixels) = &image.pixels else {
            panic!("RGBA8 pixels");
        };
        let pixels = pixels.as_ref();
        let mut found: Option<(usize, usize, usize, usize)> = None;
        for y in 0..image.height {
            for x in 0..image.width {
                let i = (y * image.width + x) * 4;
                if pixels[i] < 128 && pixels[i + 1] < 128 && pixels[i + 2] < 128 {
                    found = Some(match found {
                        None => (x, y, x, y),
                        Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                    });
                }
            }
        }
        found
    }

    #[test]
    fn an_svg_text_is_drawn_in_the_font_its_font_face_embeds() {
        let (x0, y0, x1, y1) = ink(&page_with_text("MMMM"), 200, 100).expect("the text draws ink");
        // Four glyphs of half an em at 40 px from x 10: 80 px wide, on the
        // baseline at y 60 and at most an em above it.
        assert!(
            x0 >= 9 && x1 <= 92,
            "the text spans x {x0}..{x1}, not 10..90"
        );
        assert!(
            y0 >= 18 && y1 <= 70,
            "the text spans y {y0}..{y1}, not about 20..60"
        );
        assert!(x1 > 60, "four glyphs, not one: the ink ends at x {x1}");
    }

    #[test]
    fn an_svg_text_is_scaled_with_the_page() {
        // The page drawn at half its size: the text at half its size too, as
        // a thumbnail draws it.
        let (x0, _, x1, y1) =
            ink(&page_with_text("MMMM"), 100, 50).expect("the small page draws its text");
        assert!(
            x0 >= 4 && x1 <= 47,
            "the text spans x {x0}..{x1}, not 5..45"
        );
        assert!(y1 <= 35, "the text ends at y {y1}, above 35");
    }

    #[test]
    fn the_style_block_of_an_svg_draws_nothing() {
        assert_eq!(ink(&page_with_text(""), 200, 100), None);
    }
}
