use azul_core::{
    dom::{Dom, DomId},
    resources::{ImageRef, RawImageFormat, RendererResources},
    styled_dom::StyledDom,
};
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem, window::LayoutWindow, window_state::FullWindowState,
};

const BOX: LogicalRect = LogicalRect {
    origin: LogicalPosition { x: 10.0, y: 20.0 },
    size: LogicalSize { width: 200.0, height: 100.0 },
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
}

fn fitted(w: f32, h: f32, fit: StyleObjectFit) -> LogicalRect {
    object_fit_rect(BOX, LogicalSize::new(w, h), fit, StyleObjectPosition::default())
}

#[test]
fn each_word_gives_the_picture_its_box() {
    // a square picture of 50 px in a box of 200 x 100
    assert_eq!(fitted(50.0, 50.0, StyleObjectFit::Fill), BOX);
    assert_eq!(fitted(50.0, 50.0, StyleObjectFit::Contain), rect(60.0, 20.0, 100.0, 100.0));
    assert_eq!(fitted(50.0, 50.0, StyleObjectFit::Cover), rect(10.0, -30.0, 200.0, 200.0));
    assert_eq!(fitted(50.0, 50.0, StyleObjectFit::None), rect(85.0, 45.0, 50.0, 50.0));
    assert_eq!(fitted(50.0, 50.0, StyleObjectFit::ScaleDown), rect(85.0, 45.0, 50.0, 50.0), "it fits: as it is");
    assert_eq!(fitted(400.0, 400.0, StyleObjectFit::ScaleDown), rect(60.0, 20.0, 100.0, 100.0), "it does not: contained");
}

#[test]
fn the_position_shares_out_the_room_beside_the_picture() {
    let at = |horizontal, vertical| {
        object_fit_rect(BOX, LogicalSize::new(50.0, 50.0), StyleObjectFit::Cover, StyleObjectPosition { horizontal, vertical })
    };
    let top = at(BackgroundPositionHorizontal::Left, BackgroundPositionVertical::Top);
    assert_eq!(top, rect(10.0, 20.0, 200.0, 200.0));
    let bottom = at(BackgroundPositionHorizontal::Right, BackgroundPositionVertical::Bottom);
    assert_eq!(bottom, rect(10.0, -80.0, 200.0, 200.0));
    let quarter = BackgroundPositionVertical::Exact(PixelValue::percent(25.0));
    assert_eq!(at(BackgroundPositionHorizontal::Center, quarter), rect(10.0, -5.0, 200.0, 200.0));
    let px = BackgroundPositionVertical::Exact(PixelValue::px(7.0));
    assert_eq!(at(BackgroundPositionHorizontal::Center, px), rect(10.0, 27.0, 200.0, 200.0));
}

#[test]
fn a_picture_or_a_box_without_a_size_takes_the_box() {
    for (w, h) in [(0.0, 0.0), (0.0, 5.0), (f32::NAN, 5.0), (f32::INFINITY, 5.0)] {
        assert_eq!(fitted(w, h, StyleObjectFit::Cover), BOX, "{w} x {h}");
    }
    let flat = rect(0.0, 0.0, 0.0, 40.0);
    assert_eq!(object_fit_rect(flat, LogicalSize::new(5.0, 5.0), StyleObjectFit::Contain, StyleObjectPosition::default()), flat);
}

/// The boxes of the clips and of the picture the page paints for an image of 40 x 40 in a node of 200 x 100 with `css`.
fn painted(css: &str) -> (Vec<LogicalRect>, Vec<LogicalRect>) {
    let (clips, images) = painted_in(css, |image| image);
    (clips, images.into_iter().map(|(bounds, _)| bounds).collect())
}

/// [`painted`] for the image inside what `around` puts around it, each picture with the radius of its top left corner.
fn painted_in(css: &str, around: impl FnOnce(Dom) -> Dom) -> (Vec<LogicalRect>, Vec<(LogicalRect, f32)>) {
    let image = around(
        Dom::create_image(ImageRef::null_image(40, 40, RawImageFormat::RGBA8, Vec::new()))
            .with_css(&format!("width: 200px; height: 100px; {css}")),
    );
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(640.0, 480.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0px;").with_child(image)),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    let list = &lw.layout_results.get(&DomId::ROOT_ID).expect("the page").display_list;
    let (mut clips, mut images) = (Vec::new(), Vec::new());
    for item in &list.items {
        match item {
            DisplayListItem::PushClip { bounds, .. } => clips.push(*bounds.inner()),
            DisplayListItem::Image { bounds, border_radius, .. } => images.push((*bounds.inner(), border_radius.top_left)),
            _ => {}
        }
    }
    (clips, images)
}

#[test]
fn a_page_paints_the_picture_in_its_box_and_clips_it_to_the_node() {
    let node = rect(0.0, 0.0, 200.0, 100.0);
    assert_eq!(painted("display: block;").1, [node], "without the property it is stretched to the node");
    let (clips, images) = painted("display: block; object-fit: cover;");
    assert_eq!(images, [rect(0.0, -50.0, 200.0, 200.0)]);
    assert!(clips.contains(&node), "{clips:?}");
    assert_eq!(painted("display: block; object-fit: contain; object-position: left top;").1, [rect(0.0, 0.0, 100.0, 100.0)]);
}

#[test]
fn an_image_in_a_line_of_text_is_fitted_too() {
    let (_, whole) = painted("display: inline;");
    let [node] = whole[..] else { panic!("painted once: {whole:?}") };
    assert_eq!(node.size, LogicalSize::new(200.0, 100.0));
    let (clips, images) = painted("display: inline; object-fit: cover;");
    assert_eq!(images, [rect(node.origin.x, node.origin.y - 50.0, 200.0, 200.0)]);
    assert!(clips.contains(&node), "{clips:?}");
}

/// Its line and the box of its own both painted it: a see-through picture was twice as dense, one with round corners had
/// its square ones below, one that is hidden was there all the same.
#[test]
fn an_image_in_a_line_is_painted_once_with_what_its_box_says() {
    let before = || Dom::create_div().with_css("display: inline-block; width: 30px; height: 10px;");
    let arounds: [(&str, fn(Dom, Dom) -> Dom); 3] = [
        ("a paragraph", |before, image| Dom::create_div().with_child(before).with_child(image)),
        ("a span", |before, image| {
            Dom::create_div().with_child(Dom::create_span().with_child(before).with_child(image))
        }),
        ("a span in a span", |before, image| {
            Dom::create_div()
                .with_child(before)
                .with_child(Dom::create_span().with_child(Dom::create_span().with_child(image)))
        }),
    ];
    for (name, around) in arounds {
        let of = |css: &str| painted_in(css, |image| around(before(), image)).1;
        for (css, radius) in [
            ("", 0.0),
            ("border-radius: 12px;", 12.0),
            ("opacity: 0.5;", 0.0),
            ("position: relative; left: 0px;", 0.0),
        ] {
            let images = of(&format!("display: inline; {css}"));
            let [(bounds, corner)] = images[..] else { panic!("{name}, {css}: painted once: {images:?}") };
            assert_eq!((bounds.origin.x, bounds.size), (30.0, LogicalSize::new(200.0, 100.0)), "{name}, {css}");
            assert_eq!(corner, radius, "{name}, {css}");
        }
        let hidden = of("display: inline; visibility: hidden;");
        assert!(hidden.is_empty(), "{name}: {hidden:?}");
    }
}
