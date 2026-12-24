//! A window draws its materials, its light-following shadows and the cursor's
//! sheen from the ONE app light: the app sets it once (`AppConfig::with_light`)
//! or moves it (`CallbackInfo::set_app_light`), and every window adopts it at
//! its next frame. The cursor's sheen on a material is a layer of its own over
//! the material, in a window WebRender draws: it eases in over 140 ms and out
//! over 320 ms, follows the cursor through GPU values (no new frame of the
//! material, no new display list), and asks for frames only while it moves.
//! It is where the surface is on the screen, scrolled or not, also when the
//! surface is the canvas. A window the CPU draws has no sheen.

use azul_core::{
    dom::{Dom, DomId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    gl::OptionGlContextPtr,
    id::NodeId,
    light::Light,
    resources::{
        AppConfig, ImageRef, OpacityKey, RendererResources, TransformKey,
    },
    styled_dom::StyledDom,
    transform::ComputedTransform3D,
    window::CursorPosition,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
    texture::MaterialLight, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// `dom` in a 400 x 300 window, laid out.
fn lay_out_dom(dom: Dom) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    lw
}

/// A body with one div with `css` at its top-left.
fn one_div(css: &str) -> Dom {
    Dom::create_body()
        .with_css("margin: 0px;")
        .with_child(Dom::create_div().with_css(css))
}

/// [`one_div`] laid out and with its first frame prepared.
fn lay_out(css: &str) -> LayoutWindow {
    let mut lw = lay_out_dom(one_div(css));
    lw.prepare_frame_content();
    lw
}

/// [`lay_out`], the first frame prepared the way the GL frame path prepares
/// it: a window WebRender draws (no GL context here, so the material itself
/// is drawn on the CPU - the sheen is the same either way).
fn lay_out_drawn_by_webrender(css: &str) -> LayoutWindow {
    let mut lw = lay_out(css);
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    lw
}

/// The sheen layer the display list draws over its material: the keys its
/// opacity and its transform are bound to, and the highlight's own rect (the
/// radial gradient, before the transform moves it).
fn sheen_layer(lw: &LayoutWindow) -> Option<(OpacityKey, TransformKey, LogicalRect)> {
    let items = items(lw);
    let material = items
        .iter()
        .position(|item| matches!(item, DisplayListItem::Image { .. }))?;
    let mut opacity = None;
    let mut transform = None;
    for item in &items[material + 1..] {
        match item {
            DisplayListItem::PushOpacity {
                opacity_key: Some(key),
                ..
            } if opacity.is_none() => opacity = Some(*key),
            DisplayListItem::PushReferenceFrame { transform_key, .. }
                if opacity.is_some() && transform.is_none() =>
            {
                transform = Some(*transform_key);
            }
            DisplayListItem::RadialGradient { bounds, .. } if transform.is_some() => {
                return Some((opacity?, transform?, *bounds.inner()));
            }
            _ => {}
        }
    }
    None
}

/// What the GPU binds now under the sheen's keys: its opacity and its
/// translation (x, y).
fn sheen_values(lw: &LayoutWindow, opacity: OpacityKey, transform: TransformKey) -> (Option<f32>, Option<[f32; 2]>) {
    let cache = lw
        .gpu_state_manager
        .get_cache(DomId::ROOT_ID)
        .expect("the window's GPU values");
    let mut bound_opacity = None;
    let mut bound_translation = None;
    cache.for_each_bound_value(
        DomId::ROOT_ID,
        |id, value: &ComputedTransform3D| {
            if id == transform.id {
                bound_translation = Some([value.m[3][0], value.m[3][1]]);
            }
        },
        |id, value| {
            if id == opacity.id {
                bound_opacity = Some(value);
            }
        },
    );
    (bound_opacity, bound_translation)
}

fn items(lw: &LayoutWindow) -> Vec<DisplayListItem> {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("laid out")
        .display_list
        .items
        .clone()
}

/// The rendered frame of the window's one material background.
fn frame(lw: &LayoutWindow) -> (LogicalRect, ImageRef) {
    items(lw)
        .into_iter()
        .find_map(|item| match item {
            DisplayListItem::Image { bounds, image, .. } => Some((*bounds.inner(), image)),
            _ => None,
        })
        .expect("the material is drawn")
}

#[test]
fn the_app_config_carries_the_light_every_window_starts_with() {
    assert_eq!(AppConfig::create().light, Light::DEFAULT, "the sun at the top right, low");
    let moved = Light::point(1200.0, 40.0, 700.0);
    assert_eq!(AppConfig::create().with_light(moved).light, moved);
}

// Moving the app light itself (`a_new_app_light_relights_the_materials_of_a_window`)
// is tested in a process of its own: the app light is the process's, and every
// window here that draws a material would adopt it at its next frame.

#[test]
fn a_window_s_own_material_light_outranks_the_app_light() {
    let mut lw = lay_out("width: 200px; height: 60px; background: builtin(leather);");
    assert!(lw.set_material_light(MaterialLight::from_direction(180.0, 40.0)));
    assert_eq!(lw.effective_light(), Light::sun(180.0, 40.0));
}

#[test]
fn a_box_shadow_that_follows_the_light_falls_away_from_it() {
    // The shadow is written as falling 16 px down (a light straight above).
    let mut lw = lay_out(
        "width: 100px; height: 40px; margin: 40px; box-shadow: 0px 16px 30px black; \
         --azul-follow-light: box-shadow;",
    );
    // A window light from the top right, 36 degrees high.
    let light = Light::sun(45.0, 36.0);
    lw.set_material_light(MaterialLight::from_direction(45.0, 36.0));
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    let shadow = items(&lw)
        .into_iter()
        .find_map(|item| match item {
            DisplayListItem::BoxShadow { shadow, .. } => Some(shadow),
            _ => None,
        })
        .expect("the shadow is drawn");
    let expected = light.follow_offset([0.0, 16.0], [90.0, 60.0], true);
    let got = [
        shadow.offset_x.to_pixels_internal(16.0, 16.0),
        shadow.offset_y.to_pixels_internal(16.0, 16.0),
    ];
    assert!(got[0] < -4.0 && got[1] > 4.0, "it falls to the bottom left: {got:?}");
    assert!(
        (got[0] - expected[0]).abs() < 0.5 && (got[1] - expected[1]).abs() < 0.5,
        "{got:?} vs {expected:?}"
    );

    // Without the opt-in a shadow stays as written.
    let mut lw = lay_out("width: 100px; height: 40px; box-shadow: 0px 16px 30px black;");
    lw.set_material_light(MaterialLight::from_direction(45.0, 36.0));
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    let shadow = items(&lw)
        .into_iter()
        .find_map(|item| match item {
            DisplayListItem::BoxShadow { shadow, .. } => Some(shadow),
            _ => None,
        })
        .expect("the shadow is drawn");
    assert_eq!(shadow.offset_x.to_pixels_internal(16.0, 16.0), 0.0);
}

#[test]
fn the_cursor_sheen_eases_in_quickly_and_out_slowly() {
    let mut lw = lay_out_drawn_by_webrender("width: 200px; height: 60px; background: builtin(leather);");
    let node = NodeId::new(1);
    assert_eq!(lw.material_sheen_of(DomId::ROOT_ID, node), Some(0.0), "at rest no sheen");
    assert!(!lw.needs_animation_frame(), "a material at rest asks for no frames");
    let (_, unlit) = frame(&lw);

    // The cursor comes over the surface: the sheen eases in, 1 - e^-1 of the
    // way after 140 ms.
    lw.current_window_state.mouse_state.cursor_position =
        CursorPosition::InWindow(LogicalPosition::new(100.0, 30.0));
    assert!(lw.needs_animation_frame(), "the sheen starts to move");
    assert!(lw.step_material_sheen(0.14));
    let amount = lw.material_sheen_of(DomId::ROOT_ID, node).expect("a surface");
    assert!((amount - 0.632).abs() < 0.03, "eased in: {amount}");
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    let (_, lit) = frame(&lw);
    assert_eq!(
        unlit.get_hash(),
        lit.get_hash(),
        "the sheen is a layer over the material: the material is not drawn again"
    );

    // The cursor leaves: it fades out more slowly, e^-1 of the rest after
    // 320 ms.
    lw.current_window_state.mouse_state.cursor_position =
        CursorPosition::OutOfWindow(LogicalPosition::new(500.0, 30.0));
    assert!(lw.step_material_sheen(0.32));
    let fading = lw.material_sheen_of(DomId::ROOT_ID, node).expect("a surface");
    assert!((fading - amount * 0.368).abs() < 0.03, "eased out: {fading}");
    for _ in 0..200 {
        lw.step_material_sheen(0.016);
    }
    assert_eq!(lw.material_sheen_of(DomId::ROOT_ID, node), Some(0.0), "settled");
    assert!(!lw.needs_animation_frame(), "a settled sheen asks for no frames");
}

#[test]
fn the_sheen_is_a_layer_over_the_material_that_follows_the_cursor() {
    let mut lw = lay_out_drawn_by_webrender(
        "width: 200px; height: 60px; background: builtin(leather); --azul-pillow: 76px .16;",
    );
    let (material_rect, material) = frame(&lw);
    let (opacity, transform, highlight) =
        sheen_layer(&lw).expect("a sheen layer over the leather: an opacity, a reference frame and a radial gradient");
    assert!(
        highlight.size.width > 100.0 && highlight.size.height > 100.0,
        "the highlight reaches well past the cursor (its light hangs 240 px over it): {highlight:?}"
    );
    assert_eq!(sheen_values(&lw, opacity, transform).0, Some(0.0), "at rest the sheen is off");

    let renders = lw.material_renderer.renders();
    let list = lw
        .get_layout_result(&DomId::ROOT_ID)
        .expect("laid out")
        .display_list
        .clone();
    for (x, y) in [(100.0, 30.0), (150.0, 20.0)] {
        lw.current_window_state.mouse_state.cursor_position =
            CursorPosition::InWindow(LogicalPosition::new(x, y));
        assert!(lw.step_material_sheen(0.14));
        lw.prepare_frame_gl(&OptionGlContextPtr::None);
        let (bound_opacity, translation) = sheen_values(&lw, opacity, transform);
        assert!(bound_opacity.is_some_and(|o| o > 0.3), "the sheen eases in: {bound_opacity:?}");
        let [tx, ty] = translation.expect("the highlight is moved by a GPU value");
        assert!(
            (tx - (x - material_rect.origin.x)).abs() < 0.01
                && (ty - (y - material_rect.origin.y)).abs() < 0.01,
            "the highlight sits under the cursor: moved by ({tx}, {ty}) for a cursor at ({x}, {y})"
        );
    }
    assert_eq!(
        lw.material_renderer.renders() - renders,
        0,
        "the cursor drew the material again"
    );
    assert_eq!(frame(&lw).1.get_hash(), material.get_hash(), "the material keeps its frame");
    assert!(
        std::sync::Arc::ptr_eq(
            &list,
            &lw.get_layout_result(&DomId::ROOT_ID).expect("laid out").display_list
        ),
        "a cursor move changes GPU values only: the display list is the one it was"
    );
}

/// The cursor at (`x`, `y`) of the window, and the sheen after 140 ms of it.
fn sheen_under(lw: &mut LayoutWindow, node: NodeId, x: f32, y: f32) -> f32 {
    lw.current_window_state.mouse_state.cursor_position =
        CursorPosition::InWindow(LogicalPosition::new(x, y));
    let _ = lw.step_material_sheen(0.14);
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    lw.material_sheen_of(DomId::ROOT_ID, node)
        .expect("a surface that shines")
}

#[test]
fn a_material_in_a_scrolled_box_shines_where_it_is_on_the_screen() {
    let mut lw = lay_out_dom(
        Dom::create_body().with_css("margin: 0px;").with_child(
            Dom::create_div()
                .with_css("width: 300px; height: 100px; overflow: auto;")
                .with_child(Dom::create_div().with_css("height: 200px;"))
                .with_child(
                    Dom::create_div()
                        .with_css("width: 200px; height: 60px; background: builtin(leather);"),
                ),
        ),
    );
    let (scroller, leather) = (NodeId::new(1), NodeId::new(3));
    lw.scroll_manager.set_scroll_position(
        DomId::ROOT_ID,
        scroller,
        LogicalPosition::new(0.0, 160.0),
        std::time::Instant::now().into(),
    );
    let scrolled = lw
        .scroll_manager
        .get_current_offset(DomId::ROOT_ID, scroller)
        .unwrap_or_default();
    assert!((scrolled.y - 160.0).abs() < 0.5, "scrolled to its end: {scrolled:?}");
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    let (opacity, transform, _) = sheen_layer(&lw).expect("a sheen layer over the leather");

    // Laid out at y = 200, on the screen from 40 to 100.
    assert_eq!(
        sheen_under(&mut lw, leather, 100.0, 230.0),
        0.0,
        "nothing is there on the screen: it is where the leather lies in the box's content"
    );
    let lit = sheen_under(&mut lw, leather, 100.0, 70.0);
    assert!(lit > 0.5, "the cursor is over the leather: {lit}");
    let (bound_opacity, translation) = sheen_values(&lw, opacity, transform);
    assert!(bound_opacity.is_some_and(|o| o > 0.3), "{bound_opacity:?}");
    let [tx, ty] = translation.expect("the highlight is moved by a GPU value");
    assert!(
        (tx - 100.0).abs() < 0.5 && (ty - 30.0).abs() < 0.5,
        "the highlight sits under the cursor: ({tx}, {ty}) in the leather"
    );
}

#[test]
fn a_material_that_is_the_canvas_shines_under_the_cursor() {
    let mut lw =
        lay_out_dom(Dom::create_body().with_css("margin: 0px; background: builtin(leather);"));
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    let (opacity, transform, _) = sheen_layer(&lw).expect("a sheen layer over the canvas");
    let body = NodeId::new(0);
    assert_eq!(lw.material_sheen_of(DomId::ROOT_ID, body), Some(0.0), "at rest");
    let lit = sheen_under(&mut lw, body, 310.0, 250.0);
    assert!(lit > 0.5, "the cursor is over the canvas: {lit}");
    let (bound_opacity, translation) = sheen_values(&lw, opacity, transform);
    assert!(bound_opacity.is_some_and(|o| o > 0.3), "{bound_opacity:?}");
    let [tx, ty] = translation.expect("the highlight is moved by a GPU value");
    assert!(
        (tx - 310.0).abs() < 0.5 && (ty - 250.0).abs() < 0.5,
        "the highlight sits under the cursor: ({tx}, {ty})"
    );
}

/// Every picture of the window's list is `picture` from now on.
fn draw_in_the_list(lw: &mut LayoutWindow, picture: &ImageRef) {
    let layout = lw
        .get_layout_result_mut(&DomId::ROOT_ID)
        .expect("laid out");
    for item in &mut std::sync::Arc::make_mut(&mut layout.display_list).items {
        if let DisplayListItem::Image { image, .. } = item {
            *image = picture.clone();
        }
    }
}

#[test]
fn a_list_with_an_older_picture_of_a_material_is_shown_the_newest_and_keeps_its_light() {
    let leather = NodeId::new(1);
    let mut lw = lay_out_dom(one_div(
        "width: 200px; height: 60px; background: builtin(leather);",
    ));
    // Before the first frame the list draws the callback: nothing.
    let (_, declared) = frame(&lw);
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    let (_, first) = frame(&lw);
    assert!(lw.set_material_light(MaterialLight::from_direction(180.0, 40.0)));
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    let (_, newest) = frame(&lw);
    assert_ne!(declared.get_hash(), first.get_hash());
    assert_ne!(first.get_hash(), newest.get_hash(), "another light, another frame");

    for older in [&first, &declared] {
        draw_in_the_list(&mut lw, older);
        let renders = lw.material_renderer.renders();
        lw.prepare_frame_gl(&OptionGlContextPtr::None);
        assert_eq!(frame(&lw).1.get_hash(), newest.get_hash());
        assert_eq!(lw.material_renderer.renders(), renders, "it was drawn already");
        assert!(sheen_layer(&lw).is_some(), "its light is there still");
        let lit = sheen_under(&mut lw, leather, 100.0, 30.0);
        assert!(lit > 0.5, "and shines: {lit}");
    }
}

/// The colour of the sheen's highlight: its gradient's first stop.
fn sheen_colour(lw: &LayoutWindow) -> azul_css::props::basic::ColorU {
    let items = items(lw);
    let material = items
        .iter()
        .position(|item| matches!(item, DisplayListItem::Image { .. }))
        .expect("the material");
    items[material + 1..]
        .iter()
        .find_map(|item| match item {
            DisplayListItem::RadialGradient { gradient, .. } => {
                match gradient.stops.as_ref().first().map(|stop| stop.color) {
                    Some(azul_css::props::basic::ColorOrSystem::Color(c)) => Some(c),
                    _ => None,
                }
            }
            _ => None,
        })
        .expect("a sheen layer over the leather")
}

#[test]
fn the_sheen_shines_in_the_colour_of_the_windows_own_light() {
    // The material is lit by the window's own light (`set_material_light`), colour included;
    // its sheen is that light's highlight, so it takes the light's colour too.
    let mut lw = lay_out_drawn_by_webrender(
        "width: 200px; height: 60px; background: builtin(leather);",
    );
    let warm = sheen_colour(&lw);
    let red = azul_css::props::basic::ColorU {
        r: 255,
        g: 40,
        b: 40,
        a: 255,
    };
    assert!(lw.set_material_light(MaterialLight {
        color: red,
        ..MaterialLight::DEFAULT
    }));
    lw.prepare_frame_gl(&OptionGlContextPtr::None);
    let lit = sheen_colour(&lw);
    assert_ne!(lit, warm, "the sheen kept the default light's colour");
    assert!(
        lit.r > lit.g.saturating_add(60) && lit.r > lit.b.saturating_add(60),
        "a red light's sheen is red: {lit:?} (the default light's: {warm:?})"
    );
}

#[test]
fn a_window_the_cpu_draws_has_no_sheen_and_asks_no_frames_for_one() {
    let mut lw = lay_out("width: 200px; height: 60px; background: builtin(leather);");
    assert!(sheen_layer(&lw).is_none(), "no sheen layer in a CPU window's display list");
    lw.current_window_state.mouse_state.cursor_position =
        CursorPosition::InWindow(LogicalPosition::new(100.0, 30.0));
    assert!(
        !lw.needs_animation_frame(),
        "the cursor over a material in a CPU window asks for no frames: the sheen would repaint \
         the whole surface per cursor move"
    );
    assert_eq!(lw.material_sheen_of(DomId::ROOT_ID, NodeId::new(1)), None);
}
