//! `<svg>` in a DOM has to PAINT, through the ordinary CSS pipeline.
//!
//! The XML parser already maps `<path>`, `<circle>`, `<use>`,
//! `<linearGradient>` and `<stop>` onto real DOM nodes, and an `<svg>` now
//! carries its viewBox and its intrinsic size - so an icon, a chart or a logo
//! can be a subtree like any other. What was missing is the last step: the
//! display list consumed `SvgNodeData::Path` ONLY as a clip mask, and nothing
//! read it to draw anything. An SVG injected as a DOM therefore laid out
//! correctly and rendered zero pixels.
//!
//! The fix is deliberately not a second rasteriser: the shape is a CLIP over
//! an ordinary CSS background, so `fill` is a colour the cascade resolves and
//! every existing background feature - a gradient, an image, a hover state -
//! comes along for free.
//!
//! These tests render through `render_dom_to_rgba`, the same entry the icon
//! pack uses, and COUNT PIXELS: "it laid out" is exactly the evidence that
//! was misleading before.

use azul_css::{css::Css, props::basic::color::ColorU};
use azul_layout::cpurender::render_dom_to_rgba;

const TRANSPARENT: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};

/// Render markup at `size`x`size` logical px on a transparent backdrop.
///
/// A BARE FRAGMENT is passed through deliberately - no `<html>` wrapper - so
/// these also pin that an `<svg>` root parses on its own, the way a browser
/// takes one.
///
/// The `<svg>` is laid out as a BLOCK, as large as its box. Inline (its UA
/// display), it sits on a line box that holds the strut of the body's font
/// (CSS 2.2 s10.8, user ruling 2026-10-03: Chrome is the reference), so the
/// line is taller than the SVG by the font's descent and half-leading: the
/// 8 and 16 px frames below overflowed, the viewport scrolled, and its
/// scrollbar thumb (#c1c1c1) covered the frame - a grey centre where the
/// fill was. An icon that wants its box's height alone says `display: block`
/// (or `line-height: 0`), as on the web; these tests are about the paint.
fn render(markup: &str, size: f32) -> azul_layout::cpurender::ComponentPreviewResult {
    let markup = format!(
        "<style>body {{ margin: 0; padding: 0; }} svg {{ display: block; }}</style>{markup}"
    );
    let parsed = azul_layout::xml::parse_xml(&markup).expect("the fixture parses");
    let dom = azul_layout::xml::dom_from_parsed_xml(parsed);
    render_dom_to_rgba(dom, Css::empty(), size, size, 1.0, TRANSPARENT).expect("renders")
}

/// (opaque pixel count, total pixel count)
fn coverage(r: &azul_layout::cpurender::ComponentPreviewResult) -> (usize, usize) {
    let total = (r.pixel_width * r.pixel_height) as usize;
    let painted = r.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    (painted, total)
}

/// The colour at the centre of the frame.
fn centre(r: &azul_layout::cpurender::ComponentPreviewResult) -> [u8; 4] {
    let x = r.pixel_width / 2;
    let y = r.pixel_height / 2;
    let i = ((y * r.pixel_width + x) * 4) as usize;
    [r.rgba[i], r.rgba[i + 1], r.rgba[i + 2], r.rgba[i + 3]]
}

/// How many pixels are exactly `want`.
///
/// COUNTED, not sampled at a fixed offset: an `<svg>` is inline-level and
/// sits on a text baseline, so its box lands at a fractional y that shifts
/// with the font. A test that samples one pixel breaks for reasons that have
/// nothing to do with what it checks.
fn count_of(r: &azul_layout::cpurender::ComponentPreviewResult, want: [u8; 4]) -> usize {
    r.rgba.as_chunks::<4>().0.iter().filter(|p| **p == want).count()
}

/// THE regression: a filled path must produce pixels.
#[test]
fn a_filled_path_paints() {
    let r = render(
        r##"<svg viewBox="0 0 16 16" width="16" height="16">
             <path fill="#ff0000" d="M 2,2 L 14,2 L 14,14 L 2,14 Z"/>
           </svg>"##,
        16.0,
    );
    let (painted, total) = coverage(&r);
    assert!(
        painted * 4 > total,
        "the 12x12 square covers over half of a 16x16 frame; got {painted}/{total}"
    );
    assert_eq!(
        centre(&r),
        [255, 0, 0, 255],
        "and it is painted in the colour `fill` asked for"
    );
}

/// `fill` is a COLOUR THE CASCADE RESOLVES, not an attribute read by a
/// bespoke parser - that is what makes a stylesheet, a hover state or a
/// gradient work on an SVG shape without any further plumbing.
#[test]
fn fill_comes_through_css_in_every_spelling() {
    const GREEN: [u8; 4] = [0, 255, 0, 255];

    // Presentation attribute.
    let attr = render(
        r##"<svg viewBox="0 0 8 8" width="8" height="8">
             <rect fill="#00ff00" x="0" y="0" width="8" height="8"/>
           </svg>"##,
        24.0,
    );
    assert_eq!(count_of(&attr, GREEN), 64, "fill=\"...\"");

    // The `style` attribute, which is how every Breeze icon is authored.
    let inline = render(
        r##"<svg viewBox="0 0 8 8" width="8" height="8">
             <rect style="fill:#00ff00" x="0" y="0" width="8" height="8"/>
           </svg>"##,
        24.0,
    );
    assert_eq!(count_of(&inline, GREEN), 64, "style=\"fill:...\"");

    // A stylesheet rule, which is what `class="ColorScheme-Text"` resolves
    // through.
    let styled = render(
        r##"<html><head><style>body { margin: 0; padding: 0; } .ink { fill: #00ff00; }</style></head>
           <body><svg viewBox="0 0 8 8" width="8" height="8">
             <rect class="ink" x="0" y="0" width="8" height="8"/>
           </svg></body></html>"##,
        24.0,
    );
    assert_eq!(count_of(&styled, GREEN), 64, "a stylesheet rule");
}

/// The viewBox is a COORDINATE SYSTEM: geometry drawn in it has to scale into
/// whatever box the element ends up with, or an icon designed at 16 units
/// paints a sixteenth of a 256px slot.
#[test]
fn geometry_scales_from_the_view_box_into_the_painted_box() {
    let r = render(
        r##"<svg viewBox="0 0 16 16" width="64" height="64">
             <path fill="#0000ff" d="M 0,0 L 16,0 L 16,16 L 0,16 Z"/>
           </svg>"##,
        64.0,
    );
    let (painted, total) = coverage(&r);
    assert!(
        painted * 10 > total * 9,
        "a full-viewBox square must fill the whole 64x64 box, not a 16x16 corner of it; got \
         {painted}/{total}"
    );
    assert_eq!(centre(&r), [0, 0, 255, 255]);
}

/// An SVG's OWN `<style>` is a stylesheet, not content, and it is scoped to
/// the SVG.
///
/// This is how every freedesktop icon carries its colours
/// (`.ColorScheme-Text { color: … }` inside `<defs>`), and in azul a
/// stylesheet is an ATTRIBUTE of a node rather than a node of its own - so it
/// has to be recognised at the input and hung on the element that contains
/// it. Left as a node, the CSS source rendered as visible text; hung on the
/// `<defs>` that holds it, it scoped to a subtree that draws nothing.
///
/// Counted rather than sampled: the shape's position depends on the baseline
/// an inline-block sits on, and a fixed pixel offset is a test that breaks for
/// reasons that have nothing to do with what it checks.
#[test]
fn an_svgs_own_style_element_styles_it_and_nothing_else() {
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let green = |r: &azul_layout::cpurender::ComponentPreviewResult| {
        r.rgba.as_chunks::<4>().0.iter().filter(|p| **p == GREEN).count()
    };

    let alone = render(
        r##"<svg viewBox="0 0 8 8" width="8" height="8">
              <defs><style>.ink { fill: #00ff00; }</style></defs>
              <rect class="ink" x="0" y="0" width="8" height="8"/>
            </svg>"##,
        48.0,
    );
    assert_eq!(
        green(&alone),
        64,
        "the SVG's own stylesheet must reach its shapes: an 8x8 rect is 64 px"
    );

    // The SAME sheet, with a div outside the SVG carrying the same class. If
    // the sheet were document-scoped the div would fill too and the count
    // would grow.
    let with_outsider = render(
        r##"<div class="ink" style="width: 8px; height: 8px;"></div>
            <svg viewBox="0 0 8 8" width="8" height="8">
              <defs><style>.ink { fill: #00ff00; }</style></defs>
              <rect class="ink" x="0" y="0" width="8" height="8"/>
            </svg>"##,
        48.0,
    );
    assert_eq!(
        green(&with_outsider),
        64,
        "an SVG's stylesheet is scoped to the SVG - the div outside it must stay unpainted"
    );
}

/// A STROKE is its own paint, and it is not a background.
///
/// A stroked outline has no interior to fill: the shape's box clipped to the
/// path leaves a hairline at best, which is what a line drawn with
/// `fill="none"` looked like before - a pale smear instead of a 4px rule.
#[test]
fn a_stroked_path_paints_its_outline() {
    let r = render(
        r##"<svg viewBox="0 0 16 16" width="16" height="16">
              <path fill="none" stroke="#ff0000" stroke-width="4" d="M 0,8 L 16,8"/>
            </svg>"##,
        16.0,
    );
    let red = r
        .rgba
        .as_chunks::<4>().0.iter()
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60 && p[3] > 200)
        .count();
    // A 16-long, 4-wide rule is 64 px; allow for the anti-aliased ends.
    assert!(
        (48..=96).contains(&red),
        "a 16x4 stroke should cover about 64 px, got {red}"
    );
}

/// A stroke takes its dash pattern and its caps (SVG 2 s13.5):
/// `stroke-dasharray="4 4"` along a 32-long rule paints four 4-long dashes,
/// and the initial cap, `butt`, ends each dash where the pattern does. The
/// display list stroked every path of a DOM `<svg>` solid, with round caps
/// and joins.
#[test]
fn a_stroke_takes_its_dash_pattern_and_its_caps() {
    let r = render(
        r##"<svg viewBox="0 0 32 8" width="32" height="8">
              <path fill="none" stroke="#ff0000" stroke-width="4" stroke-dasharray="4 4"
                    d="M 0,4 L 32,4"/>
            </svg>"##,
        32.0,
    );
    let red_at = |x: u32| {
        let i = ((4 * r.pixel_width + x) * 4) as usize;
        let p = &r.rgba[i..i + 4];
        p[0] > 200 && p[3] > 200
    };
    for x in [1, 2, 9, 10, 17, 18, 25, 26] {
        assert!(red_at(x), "a dash covers x = {x}");
    }
    // x = 5 is where a round cap would reach, x = 6 is the middle of a gap.
    for x in [5, 6, 13, 14, 21, 22, 29, 30] {
        assert!(!red_at(x), "a gap at x = {x}");
    }
}

/// `stroke-linecap="round"` and `"square"` reach half the width past each
/// end of a dash.
#[test]
fn a_round_or_square_cap_reaches_past_the_end_of_a_dash() {
    for cap in ["round", "square"] {
        let r = render(
            &format!(
                r##"<svg viewBox="0 0 32 8" width="32" height="8">
                      <path fill="none" stroke="#ff0000" stroke-width="4"
                            stroke-dasharray="4 8" stroke-linecap="{cap}" d="M 2,4 L 32,4"/>
                    </svg>"##
            ),
            32.0,
        );
        let red_at = |x: u32| {
            let i = ((4 * r.pixel_width + x) * 4) as usize;
            let p = &r.rgba[i..i + 4];
            p[0] > 200 && p[3] > 200
        };
        // The first dash runs 2..6: a cap of 2 px reaches 0..8.
        assert!(red_at(0) || cap == "round", "{cap}: the square cap reaches x = 0");
        assert!(red_at(6), "{cap}: the cap reaches past the dash's end");
        assert!(!red_at(10), "{cap}: the gap after it");
    }
}

/// Fill and stroke are INDEPENDENT paints of the same geometry - the PDF
/// model. A shape can have both, and the stroke sits on top.
#[test]
fn fill_and_stroke_are_independent_paints() {
    let r = render(
        r##"<svg viewBox="0 0 16 16" width="16" height="16">
              <rect x="4" y="4" width="8" height="8"
                    fill="#00ff00" stroke="#ff0000" stroke-width="2"/>
            </svg>"##,
        16.0,
    );
    let count = |pred: fn(&&[u8; 4]) -> bool| r.rgba.as_chunks::<4>().0.iter().filter(pred).count();
    let green = count(|p| p[1] > 200 && p[0] < 60 && p[3] > 200);
    let red = count(|p| p[0] > 200 && p[1] < 60 && p[3] > 200);
    assert!(green > 0, "the fill must paint");
    assert!(red > 0, "the stroke must paint too");
}

/// `stroke` and `stroke-width` are CSS, like `fill` - so a stylesheet rule
/// reaches them, which is how a themed icon restyles its outlines.
#[test]
fn stroke_comes_through_css_as_well_as_the_attribute() {
    let r = render(
        r##"<style>.rule { stroke: #ff0000; stroke-width: 4px; }</style>
            <svg viewBox="0 0 16 16" width="16" height="16">
              <path class="rule" fill="none" d="M 0,8 L 16,8"/>
            </svg>"##,
        16.0,
    );
    let red = r
        .rgba
        .as_chunks::<4>().0.iter()
        .filter(|p| p[0] > 200 && p[1] < 60 && p[3] > 200)
        .count();
    assert!(red > 32, "a stylesheet stroke must paint, got {red}");
}

/// `fill="currentColor"` fills the shape with its text colour, which is either inherited (here: red
/// from `<body>`) or set on the shape itself (here: green). Regression test for issue #485, where
/// such a shape was invisible, although `style="fill: currentColor"` worked.
#[test]
fn fill_current_color_paints_in_the_text_colour() {
    const RED: [u8; 4] = [176, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];

    let rect = |attributes: &str| {
        render(
            &format!(
                r##"<html><head><style>body {{ margin: 0; padding: 0; color: #b00000; }}</style></head>
                   <body><svg viewBox="0 0 8 8" width="8" height="8">
                     <rect {attributes} x="0" y="0" width="8" height="8"/>
                   </svg></body></html>"##
            ),
            24.0,
        )
    };

    for inherited in [
        r#"fill="currentColor""#,
        r#"fill=" CURRENTCOLOR ""#,
        r#"style="fill: currentColor""#,
    ] {
        assert_eq!(count_of(&rect(inherited), RED), 64, "{inherited}: the colour of the body");
    }

    let own = rect(r##"fill="currentColor" style="color: #00ff00""##);
    assert_eq!(count_of(&own, GREEN), 64, "the shape's own `color` wins");

    let ruled = rect(r##"fill="currentColor" style="fill: #00ff00""##);
    assert_eq!(count_of(&ruled, GREEN), 64, "a declared `fill` beats the attribute");
}

/// The attributes `fill`, `stroke` and `stroke-width` are parsed by the CSS parser, so
/// `fill="#00ff00"` draws the same image as `style="fill: #00ff00"`. A shape with an invalid value,
/// such as `fill="nocolour"`, looks like a shape without the attribute.
#[test]
fn a_presentation_attribute_paints_like_the_same_declaration() {
    let picture = |attributes: &str| {
        let drawn = render(
            &format!(
                r##"<html><head><style>body {{ margin: 0; padding: 0; color: #b00000; }}</style></head>
                   <body><svg viewBox="0 0 8 8" width="8" height="8">
                     <rect {attributes} x="2" y="2" width="4" height="4"/>
                   </svg></body></html>"##
            ),
            24.0,
        );
        [[176, 0, 0, 255], [0, 255, 0, 255]].map(|colour| count_of(&drawn, colour))
    };
    let without_attributes = picture("");
    for (name, value) in [
        ("fill", "currentColor"),
        ("fill", "#00ff00"),
        ("fill", "rgb(0, 255, 0)"),
        ("stroke", "currentColor"),
        ("stroke", "#00ff00"),
    ] {
        let width = if name == "stroke" { r#"stroke-width="2""# } else { "" };
        let attribute = picture(&format!(r#"{name}="{value}" {width}"#));
        assert_ne!(attribute, without_attributes, "{name}={value} paints");
        assert_eq!(attribute, picture(&format!(r#"style="{name}: {value}" {width}"#)), "{name}={value}");
    }
    for width in ["2", "2px", " 2 "] {
        assert_eq!(
            picture(&format!(r##"stroke="#00ff00" stroke-width="{width}""##)),
            picture(r##"stroke="#00ff00" style="stroke-width: 2px""##),
            "stroke-width={width}"
        );
    }
    // The last value is a whole CSS block: the attribute only accepts a single value.
    for wrong in ["none", "", "nocolour", "#00ff00; stroke: #00ff00; stroke-width: 2px"] {
        assert_eq!(picture(&format!(r#"fill="{wrong}""#)), without_attributes, "fill={wrong}");
    }
}

/// A shape with `fill="none"` is transparent. If it were black, the default fill in SVG, every
/// outline icon would get a black background.
#[test]
fn fill_none_paints_nothing() {
    let r = render(
        r##"<svg viewBox="0 0 8 8" width="8" height="8">
             <rect fill="none" x="0" y="0" width="8" height="8"/>
           </svg>"##,
        8.0,
    );
    let (painted, _) = coverage(&r);
    assert_eq!(painted, 0, "fill=\"none\" must not paint");
}

// ============================================================================
// Hit testing — a clip path clips POINTER TARGETS too
// ============================================================================

/// A shape occupies a rectangular BOX in layout, but the thing the user aims
/// at is the PATH. Hit-testing the box makes the transparent corners of a
/// shape clickable and, worse, lets them SHADOW whatever is behind them -
/// which is exactly what a clip path is asked to prevent.
#[test]
fn a_clip_path_clips_the_pointer_target_not_just_the_pixels() {
    use azul_core::{
        dom::{DomId, NodeId},
        geom::{LogicalPosition, LogicalSize},
        resources::RendererResources,
    };
    use azul_layout::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };
    use rust_fontconfig::FcFontCache;

    // A triangle filling the LOWER-LEFT half of a 16x16 box. The upper-right
    // corner is inside the box and outside the shape.
    let markup = r##"<style>html, body { margin: 0; padding: 0; }</style>
        <svg viewBox="0 0 16 16" width="16" height="16">
          <path fill="#ff0000" d="M 0,0 L 0,16 L 16,16 Z"/>
        </svg>"##;
    let parsed = azul_layout::xml::parse_xml(markup).expect("parses");
    let dom = azul_layout::xml::dom_from_parsed_xml(parsed);
    let styled_dom = azul_core::styled_dom::StyledDom::create_from_dom(dom);

    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(64.0, 64.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("lays out");

    let result = lw.get_layout_result(&DomId::ROOT_ID).expect("result");
    let shape = (0..result.styled_dom.node_data.len())
        .map(NodeId::new)
        .find(|id| {
            *result.styled_dom.node_data.as_container()[*id].get_node_type()
                == azul_core::dom::NodeType::SvgPath
        })
        .expect("the document has a <path>");

    let mut hit_tester = azul_layout::headless::CpuHitTester::new();
    hit_tester.rebuild_from_layout(&lw.layout_results);
    let hits = |x: f32, y: f32| {
        hit_tester
            .hit_test(LogicalPosition::new(x, y))
            .into_iter()
            .any(|(_, n)| n == shape)
    };

    let svg = (0..result.styled_dom.node_data.len())
        .map(NodeId::new)
        .find(|id| {
            *result.styled_dom.node_data.as_container()[*id].get_node_type()
                == azul_core::dom::NodeType::Svg
        })
        .expect("the document has an <svg>");
    let hits_svg = |x: f32, y: f32| {
        hit_tester
            .hit_test(LogicalPosition::new(x, y))
            .into_iter()
            .any(|(_, n)| n == svg)
    };

    // Deep inside the triangle.
    assert!(hits(3.0, 13.0), "a point inside the shape must hit it");
    // Inside the BOX, outside the triangle - the corner the clip removed.
    assert!(
        !hits(13.0, 3.0),
        "a point in the clipped-away corner must NOT hit the shape - the box is not the target, \
         the path is"
    );
    // THE CONTROL: that same corner is inside the `<svg>`, which has no clip
    // path, and still hits it. Without this the assertion above would pass
    // just as well if the hit tester simply never reached that point.
    assert!(
        hits_svg(13.0, 3.0),
        "the clipped-away corner is still inside the <svg> box, so the test above is about the \
         PATH and not about the point being unreachable"
    );
}

/// PSEUDO-STATES reach an SVG shape.
///
/// This is why the icon loader leaves `.ColorScheme-*` as CASCADE RULES rather
/// than baking each element's colour: an inline declaration beats a class
/// rule, so a baked fill would pin the glyph's colour and defeat every
/// `:hover` a widget puts around it - which is exactly why a desktop's close
/// button could never turn red on hover.
#[test]
fn hover_and_focus_rules_reach_an_svg_shape() {
    use azul_core::{id::NodeId, styled_dom::StyledNodeState};

    let markup = r##"<style>
            .ink { fill: #00ff00; }
            .ink:hover { fill: #ff0000; }
            .ink:focus { fill: #0000ff; }
        </style>
        <svg viewBox="0 0 8 8" width="8" height="8">
          <rect class="ink" x="0" y="0" width="8" height="8"/>
        </svg>"##;
    let parsed = azul_layout::xml::parse_xml(markup).expect("parses");
    let dom = azul_layout::xml::dom_from_parsed_xml(parsed);
    let styled_dom = azul_core::styled_dom::StyledDom::create_from_dom(dom);

    let shape = (0..styled_dom.node_data.len())
        .map(NodeId::new)
        .find(|id| {
            *styled_dom.node_data.as_container()[*id].get_node_type()
                == azul_core::dom::NodeType::SvgRect
        })
        .expect("the document has a <rect>");

    // The same call the display list makes when it paints the shape.
    let fill_in = |state: StyledNodeState| {
        azul_layout::solver3::getters::get_background_contents(&styled_dom, shape, &state)
            .into_iter()
            .find_map(|bg| match bg {
                azul_css::props::style::StyleBackgroundContent::Color(c) => Some(c),
                _ => None,
            })
    };

    let resting = StyledNodeState::default();
    let hovered = StyledNodeState {
        hover: true,
        ..Default::default()
    };
    let focused = StyledNodeState {
        focused: true,
        ..Default::default()
    };

    assert_eq!(
        fill_in(resting),
        Some(ColorU {
            r: 0,
            g: 255,
            b: 0,
            a: 255
        }),
        "the resting fill comes from the class rule"
    );
    assert_eq!(
        fill_in(hovered),
        Some(ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        }),
        "a :hover rule must reach the shape - this is what a baked inline fill made impossible"
    );
    assert_eq!(
        fill_in(focused),
        Some(ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255
        }),
        ":focus too"
    );
}

/// A curved edge must arrive ANTIALIASED.
///
/// The clip mask is rasterised in LOGICAL pixels and applied in DEVICE pixels,
/// so on any HiDPI display (or any zoom) it is scaled up. It used to be
/// resampled with nearest-neighbour from a 1x source, which threw away the
/// coverage the rasteriser had just computed and turned a circle into a
/// staircase - visibly blocky at icon sizes.
///
/// Measured as the number of PARTIAL pixels on the edge: a hard-edged circle
/// has none, an antialiased one has a ring of them.
#[test]
fn a_curved_edge_is_antialiased_not_stepped() {
    // A circle of radius 8 in a 16-unit viewBox, drawn at 32 logical px so
    // the mask is scaled on the way to the frame.
    let r = render(
        r##"<svg viewBox="0 0 16 16" width="32" height="32">
              <path fill="#000000" d="M 8,0 A 8,8 0 0 0 0,8 8,8 0 0 0 8,16 8,8 0 0 0 16,8 8,8 0 0 0 8,0 Z"/>
            </svg>"##,
        32.0,
    );
    let partial = r
        .rgba
        .as_chunks::<4>().0.iter()
        .filter(|p| p[3] > 8 && p[3] < 247)
        .count();
    let opaque = r.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] >= 247).count();

    assert!(opaque > 400, "the disc itself must paint, got {opaque} px");
    assert!(
        partial > 40,
        "a 32px circle has a ~100px circumference; an antialiased edge leaves partial coverage \
         all along it, got only {partial} partial pixels - that is a staircase, not a curve"
    );
}

/// Can a PARENT's `:hover` restyle a child?
///
/// This decides whether swapping a window control's glyph on hover needs a new
/// imperative API or is just CSS. The hover state is set on every node under
/// the pointer, so a child is only hovered when the pointer is over the CHILD -
/// over the button's padding it is not - and a swap keyed on the icon's own
/// `:hover` would flicker. A descendant selector keyed on the BUTTON is the
/// declarative answer, if the cascade supports one.
#[test]
fn a_parents_hover_can_restyle_a_child() {
    use azul_core::{id::NodeId, styled_dom::StyledNodeState};

    let markup = r##"<style>
            .ink { fill: #00ff00; }
            .btn:hover .ink { fill: #ff0000; }
        </style>
        <div class="btn">
          <svg viewBox="0 0 8 8" width="8" height="8">
            <rect class="ink" x="0" y="0" width="8" height="8"/>
          </svg>
        </div>"##;
    let parsed = azul_layout::xml::parse_xml(markup).expect("parses");
    let dom = azul_layout::xml::dom_from_parsed_xml(parsed);
    let mut styled_dom = azul_core::styled_dom::StyledDom::create_from_dom(dom);

    let node_of = |ty: azul_core::dom::NodeType, styled: &azul_core::styled_dom::StyledDom| {
        (0..styled.node_data.len())
            .map(NodeId::new)
            .find(|id| *styled.node_data.as_container()[*id].get_node_type() == ty)
            .unwrap_or_else(|| panic!("no {ty:?} in the document"))
    };
    let button = node_of(azul_core::dom::NodeType::Div, &styled_dom);
    let shape = node_of(azul_core::dom::NodeType::SvgRect, &styled_dom);

    let fill = |styled: &azul_core::styled_dom::StyledDom| {
        azul_layout::solver3::getters::get_background_contents(
            styled,
            shape,
            &styled.styled_nodes.as_container()[shape].styled_node_state,
        )
        .into_iter()
        .find_map(|bg| match bg {
            azul_css::props::style::StyleBackgroundContent::Color(c) => Some(c),
            _ => None,
        })
    };

    assert_eq!(
        fill(&styled_dom),
        Some(ColorU {
            r: 0,
            g: 255,
            b: 0,
            a: 255
        }),
        "resting"
    );

    // Hover the BUTTON only - not the shape, which is what happens when the
    // pointer sits on the button's padding.
    {
        let mut nodes = styled_dom.styled_nodes.as_container_mut();
        nodes[button].styled_node_state = StyledNodeState {
            hover: true,
            ..StyledNodeState::default()
        };
    }
    styled_dom.restyle_retained();

    assert_eq!(
        fill(&styled_dom),
        Some(ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        }),
        "a `.btn:hover .ink` rule must reach the child - if this fails, swapping a glyph on hover \
         needs an imperative API instead"
    );
}
