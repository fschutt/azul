//! Drawings made to be painted for ever: each one is done after a bounded amount of painting,
//! and what stands before the hostile part is there.

use azul_core::xml::XmlNode;

use super::*;

const RED: [u8; 4] = [255, 0, 0, 255];

/// Small limits, so that a test paints little.
fn small() -> ContentLimits {
    ContentLimits {
        svg_repeated: 1_000,
        svg_pixels: 100_000,
        svg_overpaint: 1,
        svg_layers: 3,
        ..ContentLimits::standard()
    }
}

/// What was painted of a drawing, 20 x 20 on transparent.
struct Drawn {
    pixmap: AzulPixmap,
    pixels_left: u64,
    repeated_left: usize,
}

impl Drawn {
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * 20 + x) * 4;
        self.pixmap.data()[i..i + 4].try_into().expect("four bytes")
    }
}

fn draw(body: &str, limits: ContentLimits) -> Drawn {
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>");
    with_svg_root(svg.as_bytes(), |root: &XmlNode| {
        let mut pixmap = AzulPixmap::new_transparent(20, 20).expect("a picture");
        let doc = SvgDoc::of(root, SvgBudget::new(limits, pixel_count(&pixmap)));
        render_svg_group_inner(
            root,
            &mut pixmap,
            &TransAffine::new(),
            &SvgInheritedStyle::default(),
            None,
            &SvgPaintContext::default(),
            &mut SvgText::for_document(root),
            &doc,
        );
        Drawn {
            pixmap,
            pixels_left: doc.budget.pixels_left(),
            repeated_left: doc.budget.repeated_left(),
        }
    })
    .expect("the drawing is read")
}

/// Ten `<use>` in each of 16 levels: 10^16 rectangles from two kilobytes.
#[test]
fn parts_that_name_each_other_level_by_level_come_to_an_end() {
    let mut body = String::from(
        "<rect width=\"5\" height=\"5\" fill=\"red\"/>\
         <defs><rect id=\"l0\" x=\"10\" width=\"5\" height=\"5\" fill=\"red\"/>",
    );
    for level in 1..=15 {
        let below = format!("<use href=\"#l{}\"/>", level - 1).repeat(10);
        body.push_str(&format!("<g id=\"l{level}\">{below}</g>"));
    }
    body.push_str("</defs><use href=\"#l15\"/>");

    let drawn = draw(&body, small());
    assert_eq!(drawn.pixel(2, 2), RED, "what stands before it is painted");
    assert_eq!(drawn.pixel(12, 2), RED, "and the first of its parts too");
    assert!(
        drawn.repeated_left < 20,
        "it went on until the budget was spent: {} left",
        drawn.repeated_left
    );
}

/// A part with a long path weighs more than a part with a short one.
#[test]
fn a_part_costs_what_its_attributes_are_long() {
    let path = "M0 0 L5 0 ".repeat(1_000);
    let body = format!("<defs><path id=\"p\" d=\"{path}\"/></defs><use href=\"#p\"/>");
    let drawn = draw(&body, small());
    let taken = 1_000 - drawn.repeated_left;
    assert!(taken > 150, "10,000 bytes weigh {taken}");
}

/// Each pattern is filled with a shape that is filled with the next pattern, many times over.
#[test]
fn patterns_inside_patterns_come_to_an_end() {
    let mut body = String::from("<rect width=\"5\" height=\"5\" fill=\"red\"/><defs>");
    for level in 0..15 {
        let inner = format!(
            "<rect width=\"20\" height=\"20\" fill=\"url(#p{})\"/>",
            level + 1
        )
        .repeat(10);
        body.push_str(&format!(
            "<pattern id=\"p{level}\" patternUnits=\"userSpaceOnUse\" width=\"20\" \
             height=\"20\">{inner}</pattern>"
        ));
    }
    body.push_str("</defs><rect x=\"10\" width=\"10\" height=\"20\" fill=\"url(#p0)\"/>");

    let drawn = draw(&body, small());
    assert_eq!(drawn.pixel(2, 2), RED);
    assert!(
        drawn.pixels_left == 0 || drawn.repeated_left < 20,
        "{} pixels and {} parts left",
        drawn.pixels_left,
        drawn.repeated_left
    );
}

/// Only so many layers are open at once; the group further inside is painted without its own.
#[test]
fn a_group_too_deep_for_its_own_layer_is_painted_below() {
    let body = format!(
        "{}<rect width=\"5\" height=\"5\" fill=\"red\"/>{}",
        "<g opacity=\"0.5\">".repeat(60),
        "</g>".repeat(60)
    );
    let drawn = draw(&body, small());
    // Three halves, not sixty.
    let alpha = drawn.pixel(2, 2)[3];
    assert!((28..=36).contains(&alpha), "255 / 8, not {alpha}");
    // Three layers cleared and put down, and the square: no sixty layers.
    assert!(drawn.pixels_left >= 100_000 - 3 * 2 * 400 - 100);
}

/// Parts that name each other are inside each other while they are painted: 15 of them, each
/// 20 groups deep, are more than 300 calls inside each other.
#[test]
fn parts_inside_parts_are_only_so_deep() {
    let roomy = ContentLimits {
        svg_repeated: 1_000_000,
        ..small()
    };
    let nested = |inner: &str| format!("{}{inner}{}", "<g>".repeat(20), "</g>".repeat(20));
    let mut body = String::from("<defs><rect id=\"l0\" width=\"5\" height=\"5\" fill=\"red\"/>");
    for level in 1..=15 {
        let below = nested(&format!("<use href=\"#l{}\"/>", level - 1));
        body.push_str(&format!("<g id=\"l{level}\">{below}</g>"));
    }
    body.push_str("</defs>");

    let deep = draw(&format!("{body}<use href=\"#l15\"/>"), roomy);
    assert_eq!(deep.pixel(2, 2), [0; 4], "too deep to be painted");
    let after = "<rect x=\"10\" width=\"5\" height=\"5\" fill=\"red\"/>";
    let deep = draw(&format!("{body}<use href=\"#l15\"/>{after}"), roomy);
    assert_eq!(deep.pixel(12, 2), RED, "the next element is there");
    let flat = draw(&format!("{body}<use href=\"#l2\"/>"), roomy);
    assert_eq!(flat.pixel(2, 2), RED, "two of them are painted");
}

/// One layer after the other: each is closed again, so all of them are painted.
#[test]
fn layers_beside_each_other_do_not_add_up() {
    let body = "<g opacity=\"0.5\"><rect width=\"1\" height=\"1\"/></g>".repeat(10)
        + "<g opacity=\"0.5\"><rect x=\"8\" width=\"5\" height=\"5\" fill=\"red\"/></g>";
    let alpha = draw(&body, small()).pixel(10, 2)[3];
    assert!((126..=129).contains(&alpha), "{alpha}");
}

/// A dash of a hundredth on a line of two million is two hundred million dashes.
#[test]
fn a_line_of_too_many_dashes_is_drawn_solid() {
    let body = "<line x1=\"-1000000\" y1=\"10\" x2=\"1000000\" y2=\"10\" stroke=\"red\" \
                stroke-width=\"4\" stroke-dasharray=\"0.005\"/>";
    let drawn = draw(body, ContentLimits::standard());
    assert_eq!(drawn.pixel(10, 10), RED, "solid, no half coverage");
}

/// A round end is outlined the finer the wider the line is: at 1e15 with more points than the
/// memory holds.
#[test]
fn a_line_of_any_width_has_an_end() {
    for width in ["1e15", "1e300", "-1e300"] {
        let body = format!(
            "<line x1=\"5\" y1=\"10\" x2=\"15\" y2=\"10\" stroke=\"red\" \
             stroke-width=\"{width}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        );
        let drawn = draw(&body, ContentLimits::standard());
        assert!(drawn.pixels_left > 0, "one line does not use up a drawing");
    }
}

/// After the last pixel nothing more is painted, and the painting ends.
#[test]
fn a_drawing_over_its_pixels_ends_there() {
    let body = "<rect width=\"20\" height=\"20\" fill=\"red\"/>".repeat(1_000)
        + "<rect width=\"20\" height=\"20\" fill=\"blue\"/>";
    let drawn = draw(&body, small());
    assert_eq!(drawn.pixels_left, 0);
    assert_eq!(drawn.pixel(10, 10), RED, "the blue one came too late");
    let all = draw(&body, ContentLimits::standard());
    assert_eq!(
        all.pixel(10, 10),
        [0, 0, 255, 255],
        "and is there otherwise"
    );
}

/// A picture inside a drawing that says it is a million pixels wide and high.
#[test]
fn a_picture_with_a_false_size_in_a_drawing_is_left_out() {
    use base64::Engine as _;

    let png = png_that_claims(1_000_000, 1_000_000);
    let uri = base64::engine::general_purpose::STANDARD.encode(png);
    let body = format!(
        "<rect width=\"5\" height=\"5\" fill=\"red\"/>\
         <image width=\"20\" height=\"20\" href=\"data:image/png;base64,{uri}\"/>"
    );
    assert_eq!(draw(&body, small()).pixel(2, 2), RED);
}

/// The header of an RGBA picture of `width` x `height`, and almost no data.
fn png_that_claims(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_chunk(png::chunk::IDAT, &[0x78, 0x9c]))
        .expect("a header and the beginning of the rows");
    bytes
}

#[test]
fn a_png_with_a_false_size_is_refused_before_it_is_unpacked() {
    let error = AzulPixmap::decode_png(&png_that_claims(1_000_000, 1_000_000))
        .err()
        .expect("refused");
    assert!(error.contains("too large"), "{error}");
}

/// One bit for each pixel: 9 pixels are two bytes, and nine pixels when drawn.
#[test]
fn a_png_of_single_bits_has_all_its_pixels() {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 9, 2);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        let mut writer = encoder.write_header().expect("the header");
        writer
            .write_image_data(&[0b1000_0000, 0b1000_0000, 0, 0])
            .expect("the rows");
    }
    let picture = AzulPixmap::decode_png(&bytes).expect("a picture");
    assert_eq!(picture.data().len(), 9 * 2 * 4);
    assert_eq!(picture.data()[0..8], [255, 255, 255, 255, 0, 0, 0, 255]);
    assert_eq!(picture.data()[32..36], [255; 4], "the ninth of the row");
}
