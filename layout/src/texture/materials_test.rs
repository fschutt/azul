//! What a window's material renderer owns, and that nothing of it is shared:
//! the render count, the render cache, the grain tiles, the worker thread and
//! the wallpapers belong to one renderer, so a window - or a test - sees only
//! what it drew itself.

use azul_core::{
    dom::Dom, geom::LogicalSize, resources::RendererResources, styled_dom::StyledDom,
};
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

/// A window holding one leather box, its first frame prepared.
fn window_with_leather() -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body().with_css("margin: 0px;").with_child(
        Dom::create_div().with_css("width: 200px; height: 60px; background: builtin(leather);"),
    );
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the box lays out");
    lw.prepare_frame_content();
    lw
}

/// A wallpaper of one grey over the screen a window is taken to be on.
fn a_wallpaper() -> crate::texture::environment::Wallpaper {
    crate::texture::environment::Wallpaper::from_rgba8(1, 1, &[90, 90, 90, 255], [0.0, 0.0, 1920.0, 1080.0])
        .expect("a wallpaper")
}

#[test]
fn a_renderer_counts_the_surfaces_it_draws_and_no_other_renderer_does() {
    let (mine, yours) = (MaterialRenderer::new(), MaterialRenderer::new());
    let params = MaterialParams::of(Material::Leather);
    let scene = SurfaceScene::default();
    assert_eq!((mine.renders(), yours.renders()), (0, 0));

    let first = mine.render_material(Material::Leather, 64, 24, 1.0, &params, &scene);
    assert_eq!((mine.renders(), yours.renders()), (1, 0), "the renderer that drew it counts it");
    let again = mine.render_material(Material::Leather, 64, 24, 1.0, &params, &scene);
    assert_eq!(mine.renders(), 1, "the same surface again is found in the render cache, not drawn");
    assert_eq!(first.get_hash(), again.get_hash(), "and is the same frame");

    let other = yours.render_material(Material::Leather, 64, 24, 1.0, &params, &scene);
    assert_eq!(
        (mine.renders(), yours.renders()),
        (1, 1),
        "another renderer does not find what this one drew: it draws its own"
    );
    assert_ne!(first.get_hash(), other.get_hash(), "so the two frames are two");
}

#[test]
fn a_renderer_draws_the_pixels_a_render_of_its_own_draws() {
    let params = MaterialParams::of(Material::Aluminium);
    let scene = SurfaceScene::default();
    let renderer = MaterialRenderer::new();
    // The second render finds its grain in the renderer's tiles.
    let first = renderer.render_pixels(Material::Aluminium, 80, 40, 2.0, &params, &scene).expect("a render");
    let kept = renderer.render_pixels(Material::Aluminium, 80, 40, 2.0, &params, &scene).expect("a render");
    let alone = render_material_pixels(Material::Aluminium, 80, 40, 2.0, &params, &scene).expect("a render");
    assert!(first == alone, "keeping the grain is a saving, not a different picture");
    assert!(kept == alone, "and the grain found again is the grain computed");
}

#[test]
fn the_grain_tiles_are_kept_by_the_cache_that_computed_them() {
    let (mine, yours) = (shade::GrainCache::default(), shade::GrainCache::default());
    let spec = shade::SurfaceSpec {
        material: Material::Leather,
        source: MaterialSource::Procedural,
        tile: None,
        grain: 1.7,
        scale: 1.0,
        relief: 1.0,
        dpr: 1.0,
    };
    let first = shade::grain_tiles(&mine, &spec, (0, 2), (0, 2));
    let again = shade::grain_tiles(&mine, &spec, (0, 2), (0, 2));
    assert!(
        first.iter().zip(&again).all(|(a, b)| Arc::ptr_eq(a, b)),
        "the tiles a cache holds are found again, not computed again"
    );
    let other = shade::grain_tiles(&yours, &spec, (0, 2), (0, 2));
    assert!(
        first.iter().zip(&other).all(|(a, b)| !Arc::ptr_eq(a, b) && a == b),
        "another cache computes its own tiles, and they are the same grain"
    );
}

#[test]
fn a_metal_reflects_the_wallpapers_of_the_desktop_it_is_asked_of() {
    let desktop = DesktopWallpapers::new();
    desktop.set_wallpapers(vec![a_wallpaper()]);
    let extras = RenderImageCallbackExtras::new(MaterialLight::DEFAULT);
    let scene_of = |desktop: &DesktopWallpapers, material: Material| {
        let params = MaterialParams::of(material);
        scene_from_extras(desktop, material, Some(&extras), &params, [100.0, 40.0], 1.0)
    };
    assert!(
        matches!(scene_of(&desktop, Material::Aluminium).environment, Environment::Wallpapers(_)),
        "a metal reflects the wallpaper its desktop knows"
    );
    assert!(
        matches!(scene_of(&desktop, Material::Leather).environment, Environment::Highlight(_)),
        "what is no metal reflects the highlight colour only"
    );
    assert!(
        matches!(scene_of(&DesktopWallpapers::new(), Material::Aluminium).environment, Environment::Highlight(_)),
        "another desktop has no wallpaper of this one's"
    );
}

#[test]
fn the_worker_of_a_renderer_ends_with_its_last_handle() {
    let renderer = MaterialRenderer::new();
    let handle = renderer.clone();
    let shared = Arc::clone(&renderer.inner.shared);
    let params = MaterialParams::of(Material::Leather);
    let scene = SurfaceScene::default();

    let queued = shared.render_deferred(7, Material::Leather, [16, 16], 1.0, &params, &scene);
    assert!(queued.is_none(), "the surface is queued for the worker, not drawn here");
    renderer.wait_for_deferred_renders();
    assert!(
        shared.render_deferred(7, Material::Leather, [16, 16], 1.0, &params, &scene).is_some(),
        "the worker's frame is in the render cache"
    );
    assert_eq!(renderer.renders(), 1, "the surface was drawn once");
    let worker = shared
        .deferred
        .lock()
        .expect("the queue's lock")
        .worker
        .take()
        .expect("the first surface started the worker");

    drop(renderer);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!worker.is_finished(), "a handle is left: the worker waits for the next surface");

    drop(handle);
    let started = std::time::Instant::now();
    while !worker.is_finished() && started.elapsed() < std::time::Duration::from_secs(20) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(worker.is_finished(), "the last handle is dropped: the worker ends");
    worker.join().expect("the worker ends without a panic");
}

#[test]
fn a_window_draws_and_counts_its_own_materials() {
    let (a, b) = (window_with_leather(), window_with_leather());
    assert_eq!(a.material_renderer.renders(), 1, "the first window drew its leather");
    assert_eq!(
        b.material_renderer.renders(),
        1,
        "the second window drew its own, it did not find the first's"
    );
}

#[test]
fn a_window_reflects_the_wallpapers_it_knows_and_no_other_window_does() {
    let (a, b) = (window_with_leather(), window_with_leather());
    assert_eq!(a.material_renderer.desktop_generation(), 0, "no wallpaper is known yet");
    a.material_renderer.desktop().set_wallpapers(vec![a_wallpaper()]);
    assert_eq!(a.material_renderer.desktop_generation(), 1);
    assert!(
        a.materials_follow_window_position(),
        "a window that knows a wallpaper relights its metals as it moves"
    );
    assert_eq!(b.material_renderer.desktop_generation(), 0, "the other window knows none");
}

// ── The noise's floor ──────────────────────────────────────────────────────────────────────────

/// The floor the noise uses gives the bits `f32::floor` gives, for every float: the materials of a frame are the
/// same pictures as before, drawn without a library call per `floor` (a software `floorf` was a fifth of the CPU
/// time of a Linux start).
#[test]
fn the_noise_floor_is_the_floor_of_every_float() {
    use super::surface::floor;
    let same = |x: f32| {
        let (ours, std) = (floor(x), x.floor());
        (ours.is_nan() && std.is_nan()) || ours.to_bits() == std.to_bits()
    };
    for x in [
        0.0,
        -0.0,
        0.5,
        -0.5,
        1.0,
        -1.0,
        1.5,
        -1.5,
        2.999_999_8,
        -2.999_999_8,
        8_388_607.5,
        -8_388_607.5,
        8_388_608.0,
        -8_388_608.0,
        16_777_216.0,
        1e30,
        -1e30,
        f32::MAX,
        f32::MIN,
        f32::MIN_POSITIVE,
        -f32::MIN_POSITIVE,
        1e-45,
        -1e-45,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ] {
        assert!(same(x), "floor({x:e}) is not the bits of f32::floor");
    }
    // Every exponent, both signs: the bit patterns at a stride that does not divide 2^32.
    let mut bits = 0u32;
    loop {
        assert!(same(f32::from_bits(bits)), "bits {bits:#010x}");
        match bits.checked_add(4099) {
            Some(next) => bits = next,
            None => break,
        }
    }
    // The values the noise meets: a lattice of hundredths around zero.
    for hundredths in -200_000..=200_000 {
        let x = hundredths as f32 / 100.0;
        assert!(same(x), "{x}");
    }
}

/// The mean of the three channels of pixel (`x`, `y`) of a premultiplied frame.
fn grey_at(image: &azul_core::resources::RawImage, x: usize, y: usize) -> f32 {
    let azul_core::resources::RawImageData::U8(bytes) = &image.pixels else {
        panic!("an 8-bit frame");
    };
    let i = (y * image.width + x) * 4;
    let bytes = bytes.as_ref();
    (f32::from(bytes[i]) + f32::from(bytes[i + 1]) + f32::from(bytes[i + 2])) / 3.0
}

/// The mean grey of the box `x0..x1` x `y0..y1` of a frame (the grain averages out).
fn mean_grey(image: &azul_core::resources::RawImage, x0: usize, x1: usize, y0: usize, y1: usize) -> f32 {
    let mut sum = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += grey_at(image, x, y);
        }
    }
    sum / ((x1 - x0) * (y1 - y0)) as f32
}

#[test]
fn the_leather_is_brightest_at_the_top_middle_and_falls_off_to_the_ends_and_the_foot() {
    // A strip as wide and as tall as a window's tab band: 800 x 106 logical px at 1x.
    let params = MaterialParams::of(Material::Leather);
    assert_eq!(params.shine, Shine::TOP_MIDDLE, "the leather wears the top-middle light by default");
    let scene = SurfaceScene::default();
    let image = render_material_pixels(Material::Leather, 800, 106, 1.0, &params, &scene).expect("a render");
    let top_middle = mean_grey(&image, 360, 440, 2, 14);
    let top_left = mean_grey(&image, 4, 84, 2, 14);
    let top_right = mean_grey(&image, 716, 796, 2, 14);
    let bottom_middle = mean_grey(&image, 360, 440, 92, 104);
    assert!(top_middle > top_left + 8.0, "brighter than the left corner: {top_middle:.1} vs {top_left:.1}");
    assert!(top_middle > top_right + 8.0, "brighter than the right corner: {top_middle:.1} vs {top_right:.1}");
    assert!(top_middle > bottom_middle + 8.0, "brighter than the bottom edge: {top_middle:.1} vs {bottom_middle:.1}");
    // The same strip without the light is lit alike at the top middle and the corners: the colours
    // and the grain are the surface's own.
    let mut even = params;
    even.shine = Shine::NONE;
    let flat_image = render_material_pixels(Material::Leather, 800, 106, 1.0, &even, &scene).expect("a render");
    let flat_top = mean_grey(&flat_image, 360, 440, 2, 14);
    let flat_corner = mean_grey(&flat_image, 4, 84, 2, 14);
    assert!((flat_top - flat_corner).abs() < 6.0, "without the light the strip is even: {flat_top:.1} vs {flat_corner:.1}");
    // The far corner and the foot are as the unlit surface: only the light changes.
    let flat_bottom = mean_grey(&flat_image, 360, 440, 92, 104);
    assert!((bottom_middle - flat_bottom).abs() < 6.0, "the foot is as the unlit one: {bottom_middle:.1} vs {flat_bottom:.1}");
}

#[test]
fn the_shine_is_a_named_light_with_a_place_a_reach_and_a_strength() {
    let shine = Shine::TOP_MIDDLE;
    let (w, h) = (800.0, 106.0);
    let under = shine.light_at(400.0, 0.0, w, h);
    assert!((under - (1.0 + LEATHER_SHINE)).abs() < 1e-5, "right under the light: {under}");
    assert!(shine.light_at(0.0, 0.0, w, h) < under, "less toward the left end");
    assert!(shine.light_at(w, 0.0, w, h) < under, "and the right end");
    assert!(shine.light_at(400.0, h, w, h) < under, "and the foot");
    assert_eq!(shine.light_at(0.0, h, w, h), 1.0, "none at the far corner");
    assert_eq!(Shine::NONE.light_at(400.0, 0.0, w, h), 1.0, "no strength, no shine");
    let props = |name: &str| -> Option<String> {
        (name == "azul-material-shine").then(|| "0.5 0.25 0 0.4 0.8".to_string())
    };
    let p = MaterialParams::from_custom_properties(Material::Leather, props, [0.0; 4]);
    assert_eq!((p.shine.strength, p.shine.at, p.shine.reach), (0.5, [0.25, 0.0], [0.4, 0.8]));
    let off = |name: &str| -> Option<String> { (name == "azul-material-shine").then(|| "0".to_string()) };
    assert_eq!(MaterialParams::from_custom_properties(Material::Leather, off, [0.0; 4]).shine.strength, 0.0);
    assert_eq!(MaterialParams::of(Material::Aluminium).shine, Shine::NONE, "only the leather wears it");
}

#[test]
fn a_shine_with_a_part_that_is_no_number_is_no_shine_and_the_others_stay_in_their_places() {
    let shine = |value: &'static str| {
        let props = move |name: &str| -> Option<String> { (name == "azul-material-shine").then(|| value.to_string()) };
        MaterialParams::from_custom_properties(Material::Leather, props, [0.0; 4]).shine
    };
    let before = MaterialParams::of(Material::Leather).shine;
    for bad in ["nan", "1 nan 0.3", "1 0.5 inf", "1 nan 0.3 0.5 0.5", "1 0.5 0.5 0.4 word", "inf"] {
        let got = shine(bad);
        assert_eq!(got, before, "{bad:?}: the leather keeps its own light");
        assert!(got.strength.is_finite() && got.at.iter().chain(got.reach.iter()).all(|v| v.is_finite()), "{bad:?}");
    }
    // two or four numbers are none of the three forms of the grammar
    assert_eq!(shine("0.5 0.5"), before);
    assert_eq!(shine("0.5 0.5 0.5 0.5"), before);
    let five = shine("0.5 0.25 0 0.4 0.8");
    assert_eq!((five.strength, five.at, five.reach), (0.5, [0.25, 0.0], [0.4, 0.8]));
    assert_eq!(shine("0.5 0.25 0.75").at, [0.25, 0.75]);
}

/// The number that follows `prefix` in the text of the shader (`1e-3`, `0.0`, `-2.5`).
fn glsl_number_after(text: &str, prefix: &str) -> f32 {
    let at = text.find(prefix).unwrap_or_else(|| panic!("the shader has no {prefix:?} in {text:?}")) + prefix.len();
    let word: String = text[at..].chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '-' | '+')).collect();
    word.parse().unwrap_or_else(|_| panic!("{prefix:?} is followed by {word:?}, no number"))
}

/// What the lines of `shineFactor` in the shader work out at `p`. Every number of the formula is read from the
/// text of the shader: the value without a light, the floor of the reach, the two edges of the falloff and the
/// two numbers around the strength. A number changed on one side only shows as a different value here.
fn shader_shine(body: &str, p: [f32; 2], size: [f32; 2], light: [f32; 4], k: f32) -> f32 {
    let off = glsl_number_after(body, "uShineK <= 0.0) return ");
    if k <= 0.0 {
        return off;
    }
    let (floor_x, floor_y) = (glsl_number_after(body, "max(uShine.z, "), glsl_number_after(body, "max(uShine.w, "));
    let from = body.find("smoothstep(").expect("a smoothstep") + "smoothstep(".len();
    let args: Vec<f32> = body[from..]
        .split(", length")
        .next()
        .unwrap_or("")
        .split(", ")
        .map(|part| part.trim().parse().unwrap_or_else(|_| panic!("a smoothstep edge {part:?}")))
        .collect();
    assert_eq!(args.len(), 2, "the two edges of the smoothstep: {args:?}");
    let last = &body[body.rfind("return ").expect("the last return")..];
    let (one, inner) = (glsl_number_after(last, "return "), glsl_number_after(last, "uShineK * ("));
    let dx = (p[0] / size[0] - light[0]) / light[2].max(floor_x);
    let dy = (p[1] / size[1] - light[1]) / light[3].max(floor_y);
    let t = ((dx.hypot(dy) - args[0]) / (args[1] - args[0])).clamp(0.0, 1.0);
    one + k * (inner - t * t * (3.0 - 2.0 * t))
}

#[test]
fn the_gpu_shader_works_out_the_same_light_as_the_cpu_from_the_numbers_in_its_text() {
    let glsl = include_str!("materials/shader.glsl");
    assert!(glsl.contains("uniform vec4 uShine;") && glsl.contains("uniform float uShineK;"), "the light's uniforms");
    assert!(glsl.contains("vec3 lightCol = uLightColor * shineFactor(p);"), "the lit part takes it, the room does not");
    let at = glsl.find("float shineFactor(vec2 p) {").expect("the shader has shineFactor");
    let body = &glsl[at..at + glsl[at..].find("\n}").expect("the end of shineFactor")];
    let size = [800.0, 106.0];
    let places = [[400.0, 0.0], [400.4, 0.0], [400.0, 0.05], [0.0, 0.0], [120.0, 40.0], [800.0, 106.0], [250.0, 12.0]];
    // the third light has no reach: only the floor of the reach keeps the division finite, so a different floor shows at the places next to it
    let lights = [[0.5, 0.0, 0.4, 0.8], [0.25, 0.1, 0.3, 0.2], [0.5, 0.0, 0.0, 0.0]];
    for light in lights {
        for k in [0.0, 0.3, 1.0] {
            for p in places {
                let (cpu, gpu) = (shade::shine_factor(p, size, light, k), shader_shine(body, p, size, light, k));
                assert!((cpu - gpu).abs() < 1e-4, "at {p:?} with light {light:?} and strength {k}: the CPU gets {cpu}, the shader's text gets {gpu}");
            }
        }
    }
    let gpu = include_str!("materials/gpu.rs");
    assert!(gpu.contains("f4(\"uShine\", u.shine)") && gpu.contains("f1(\"uShineK\", u.shine_k)"), "and the packer sends it");
}
