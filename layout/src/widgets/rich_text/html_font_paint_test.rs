//! The classes that let a clone of a run read back its ink and its highlight, and the colour a run is drawn in.

use azul_core::dom::Dom;

use super::*;

const RED: ColorU = ColorU { r: 204, g: 0, b: 0, a: 255 };

fn classed(classes: &[String]) -> Dom {
    let mut node = Dom::create_span();
    for class in classes {
        node = node.with_class(AzString::from(class.as_str()));
    }
    node
}

#[test]
fn the_classes_of_a_font_with_an_ink_and_a_highlight_read_back() {
    let font = RichFont::create()
        .with_half_points(24)
        .with_color(OptionColorU::Some(RED))
        .with_highlight(OptionColorU::Some(ColorU { r: 255, g: 255, b: 0, a: 128 }));
    assert_eq!(class_font(&classed(&font_classes(&font))), Some(font));
}

#[test]
fn a_colour_is_named_by_eight_hex_digits_red_first_and_alpha_last() {
    let font = RichFont::create().with_color(OptionColorU::Some(RED));
    assert_eq!(font_classes(&font), vec![String::from("__azul-rte-font-color-cc0000ff")]);
    let font = RichFont::create().with_highlight(OptionColorU::Some(ColorU { r: 1, g: 2, b: 3, a: 4 }));
    assert_eq!(font_classes(&font), vec![String::from("__azul-rte-font-highlight-01020304")]);
    assert!(font_classes(&RichFont::create()).is_empty(), "the editor's own font names no class");
}

#[test]
fn a_class_with_a_malformed_colour_is_ignored() {
    for digits in ["", "cc0000", "cc0000fff", "zz0000ff", "cc0000f", "+c0000ff"] {
        let class = format!("{RUN_FONT_COLOR_CLASS_PREFIX}{digits}");
        assert_eq!(class_font(&classed(std::slice::from_ref(&class))), None, "{class}");
        let class = format!("{RUN_FONT_HIGHLIGHT_CLASS_PREFIX}{digits}");
        assert_eq!(class_font(&classed(std::slice::from_ref(&class))), None, "{class}");
    }
}

#[test]
fn a_css_colour_is_hex_when_it_is_opaque_and_rgba_when_it_is_not() {
    assert_eq!(css_color(RED), "#cc0000");
    assert_eq!(css_color(ColorU { r: 0, g: 0, b: 0, a: 255 }), "#000000");
    let glass = css_color(ColorU { r: 255, g: 255, b: 0, a: 128 });
    assert!(glass.starts_with("rgba(255, 255, 0, 0.50"), "{glass}");
    assert_eq!(css_color(ColorU { r: 1, g: 2, b: 3, a: 0 }), "rgba(1, 2, 3, 0)");
}
