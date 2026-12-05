//! An SVG icon registered by name is sized as the glyph it stands in for: the size
//! its `<icon>` states inline (the font size, as a glyph icon's), else the size of its
//! text, which a stylesheet gives it (`Dom::with_css`) after the resolver has run. It is
//! never a fixed size of its own: an icon of a user pack or of the kit (`function`, the
//! Material font's missing `fx`) would be 24 px next to the 16 px glyphs around it.

#![cfg(all(feature = "cpurender", feature = "text_layout", feature = "font_loading"))]

use azul_core::{
    dom::Dom,
    icon::{resolve_icons_in_dom, SharedIconProvider},
};
use azul_css::{
    dynamic_selector::CssPropertyWithConditions,
    props::{
        basic::{font::StyleFontSize, PixelValue},
        layout::LayoutDisplay,
        property::CssProperty,
    },
    system::SystemStyle,
};
use azul_layout::{
    cpurender::{render_dom_to_image, AzulPixmap},
    icon::{create_default_icon_provider, default_svg_icon_meta, register_svg_icon},
};

/// Green over the whole of a 24 x 24 viewBox. The document states no size of its own.
const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="#00ff00"/></svg>"##;
/// Green over the whole of a 48 x 24 viewBox: twice as wide as high.
const WIDE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 24"><rect width="48" height="24" fill="#00ff00"/></svg>"##;

/// The pixels of the green picture in `dom`, rendered 64 x 64.
fn green_pixels(dom: Dom) -> Vec<(u32, u32)> {
    let png = render_dom_to_image(dom, azul_css::css::Css::empty(), 64.0, 64.0, 1.0)
        .expect("render the icon");
    let pm = AzulPixmap::decode_png(&png).expect("decode the render");
    let data = pm.data();
    (0..pm.height)
        .flat_map(|y| (0..pm.width).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let i = ((y * pm.width + x) * 4) as usize;
            data[i + 1] > 120 && data[i] < 120 && data[i + 2] < 120
        })
        .collect()
}

/// `svg` as the icon `icon` in a div, resolved.
fn resolved(svg: &[u8], icon: Dom) -> Dom {
    let mut provider = create_default_icon_provider();
    assert!(register_svg_icon(&mut provider, "app", "picture", svg, default_svg_icon_meta(svg)));
    let shared = SharedIconProvider::from_handle(provider);
    let mut dom = Dom::create_div().with_child(icon);
    resolve_icons_in_dom(&mut dom, &shared, &SystemStyle::default());
    dom
}

/// The icon with its font size set INLINE, as a button or a ribbon sets its icon's.
fn sized_inline(px: f32) -> Dom {
    Dom::create_icon("picture").with_css_props(
        vec![
            CssPropertyWithConditions::simple(CssProperty::display(LayoutDisplay::Block)),
            CssPropertyWithConditions::simple(CssProperty::font_size(StyleFontSize {
                inner: PixelValue::px(px),
            })),
        ]
        .into(),
    )
}

/// The right and bottom edge of the pixels.
fn extent(pixels: &[(u32, u32)]) -> (u32, u32) {
    (
        pixels.iter().map(|p| p.0).max().unwrap_or(0),
        pixels.iter().map(|p| p.1).max().unwrap_or(0),
    )
}

#[test]
fn an_svg_icon_is_drawn_at_the_font_size_its_icon_states() {
    for size in [16.0_f32, 32.0] {
        let green = green_pixels(resolved(SQUARE, sized_inline(size)));
        let (right, bottom) = extent(&green);
        let edge = size as u32;
        assert!(
            (edge - 2..=edge).contains(&right) && (edge - 2..=edge).contains(&bottom),
            "{size} px: the picture fills its box, right {right}, bottom {bottom}"
        );
    }
}

/// `Dom::with_css` is a scoped stylesheet, not the node's inline style, and the resolver
/// runs before the cascade: it cannot read the size. The icon still has to be as big as
/// the text it stands in for.
#[test]
fn an_svg_icon_sized_by_a_stylesheet_takes_the_size_of_its_text() {
    let icon = Dom::create_icon("picture").with_css("display: block; font-size: 16px;");
    let green = green_pixels(resolved(SQUARE, icon));
    assert!(green.len() > 100, "the picture is drawn: {} pixels", green.len());
    let (right, bottom) = extent(&green);
    assert!((14..=16).contains(&right), "within its 16 px box: right {right}");
    assert!((14..=16).contains(&bottom), "within its 16 px box: bottom {bottom}");
}

/// The font size is the icon's height; a picture wider than high is as many times wider.
#[test]
fn an_svg_icon_wider_than_high_keeps_its_proportions() {
    let green = green_pixels(resolved(WIDE, sized_inline(16.0)));
    let (right, bottom) = extent(&green);
    assert!((30..=32).contains(&right), "twice as wide as its 16 px height: right {right}");
    assert!((14..=16).contains(&bottom), "16 px high: bottom {bottom}");
}
