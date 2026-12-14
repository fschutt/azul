use super::{
    catalog, eval,
    images::encode_png,
    render::{Look, Rendered, Renderer, Shot, SCALE},
};
use crate::settings::ToolSettings;
use crate::docgen::test_support::{api, load};

pub(super) fn distinct_colors(shot: &Shot) -> usize {
    let mut seen = std::collections::HashSet::new();
    for px in shot.rgba.chunks_exact(4) {
        seen.insert([px[0], px[1], px[2], px[3]]);
    }
    seen.len()
}

#[test]
fn a_widget_is_drawn_in_each_look_and_the_looks_differ() {
    let api = api();
    let catalog = load(&api);
    let renderer = Renderer::new(&ToolSettings::default()).expect("renderer");
    let button = catalog
        .widgets
        .iter()
        .find(|w| w.class == "Button")
        .expect("Button");
    let module = catalog.module(button, false).expect("lowers");
    let mut shots = Vec::new();
    for look in Look::ALL {
        let Rendered::Picture(shot) = renderer
            .render(
                &module,
                button.stage,
                button.surface,
                button.backdrop.as_deref(),
                button.frame,
                look,
            )
            .expect("renders")
        else {
            panic!("{look:?} draws nothing");
        };
        assert!(
            shot.width >= 2 * SCALE && shot.height >= 2 * SCALE,
            "{look:?}: {}x{}",
            shot.width,
            shot.height
        );
        assert_eq!(shot.rgba.len() as u32, shot.width * shot.height * 4);
        assert!(distinct_colors(&shot) > 4, "{look:?} is blank");
        shots.push((look, shot));
    }
    for (i, (a, sa)) in shots.iter().enumerate() {
        for (b, sb) in &shots[i + 1..] {
            assert!(
                sa.width != sb.width || sa.height != sb.height || sa.rgba != sb.rgba,
                "{a:?} and {b:?} look the same"
            );
        }
    }
}

#[test]
fn a_dark_picture_is_darker_than_a_light_one() {
    let api = api();
    let catalog = load(&api);
    let renderer = Renderer::new(&ToolSettings::default()).expect("renderer");
    let w = catalog
        .widgets
        .iter()
        .find(|w| w.class == "CheckBox")
        .expect("CheckBox");
    let module = catalog.module(w, false).expect("lowers");
    let mean = |look| {
        let Rendered::Picture(s) = renderer
            .render(&module, w.stage, w.surface, w.backdrop.as_deref(), w.frame, look)
            .expect("renders")
        else {
            panic!("{look:?} draws nothing");
        };
        let sum: u64 = s
            .rgba
            .chunks_exact(4)
            .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
            .sum();
        sum / (s.rgba.len() as u64 / 4)
    };
    for flora in [false, true] {
        let light = mean(Look { flora, dark: false });
        let dark = mean(Look { flora, dark: true });
        assert!(
            dark + 60 < light,
            "flora={flora}: dark {dark}, light {light}"
        );
    }
}

#[test]
fn a_picture_survives_the_palette_encoder() {
    // A gradient and a few text-like strokes: more colors than the palette holds.
    let (w, h) = (96u32, 40u32);
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let g = (x * 255 / (w - 1)) as u8;
            let ink = if y % 9 == 4 && x % 3 != 0 { 20 } else { 0 };
            rgba.extend_from_slice(&[
                g.saturating_sub(ink),
                (y * 6) as u8,
                200u8.saturating_sub(ink),
                255,
            ]);
        }
    }
    let shot = Shot {
        width: w,
        height: h,
        rgba,
        ground: [0, 0, 200],
    };
    let bytes = encode_png(&shot, 64).expect("encodes");
    assert!(
        bytes.len() < (w * h * 4) as usize / 3,
        "{} bytes",
        bytes.len()
    );
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("a png");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut buf).expect("a frame");
    assert_eq!((info.width, info.height), (w, h));
    let channels = info.color_type.samples();
    let mut worst = 0i32;
    for (i, px) in shot.rgba.chunks_exact(4).enumerate() {
        for c in 0..3 {
            worst = worst.max((i32::from(px[c]) - i32::from(buf[i * channels + c])).abs());
        }
    }
    assert!(worst < 40, "the worst channel error is {worst}");
    // A picture with few colors keeps them exactly.
    let flat = Shot {
        width: 4,
        height: 2,
        rgba: [[10, 20, 30, 255], [200, 100, 50, 255]].concat().repeat(4),
        ground: [10, 20, 30],
    };
    let bytes = encode_png(&flat, 64).expect("encodes");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("a png");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut buf).expect("a frame");
    let channels = info.color_type.samples();
    assert_eq!(&buf[..3], &[10, 20, 30]);
    assert_eq!(&buf[channels..channels + 3], &[200, 100, 50]);
}

#[test]
fn the_site_has_a_picture_per_widget_and_look_and_a_code_file_per_widget() {
    let api = api();
    let catalog = load(&api);
    let site = super::build(&api, &ToolSettings::default()).unwrap_or_else(|e| panic!("{e}"));
    let shown: Vec<_> = catalog
        .widgets
        .iter()
        .filter(|w| w.gap.is_none() && w.blank.is_none())
        .collect();
    assert_eq!(site.images.len(), shown.len() * Look::ALL.len());
    for w in &shown {
        for look in Look::ALL {
            let name = format!(
                "widgets/img/{}.{}.png",
                catalog::file_stem(&w.class),
                look.name()
            );
            assert!(
                site.images.iter().any(|(p, b)| p == &name && b.len() > 100),
                "no picture {name}"
            );
        }
    }
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let json = site
            .docs
            .get(&format!("widgets/snippets/{}.json", w.class))
            .unwrap_or_else(|| panic!("no code file of {}", w.class));
        let code: serde_json::Value = serde_json::from_str(json).expect("json");
        assert!(
            code["rust"].as_str().is_some_and(|c| c.contains(&w.class)),
            "{}",
            w.class
        );
    }
    let html = &site.docs["widgets.html"];
    // every widget is one card with one id and one control that copies the link to it
    for w in &catalog.widgets {
        assert_eq!(
            html.matches(&format!(" id=\"{}\"", super::page::card_id(&w.class))).count(),
            1,
            "no card, or two, for {}",
            w.class
        );
        assert_eq!(
            html.matches(&super::page::link_html(&w.class)).count(),
            1,
            "no control, or two, for {}",
            w.class
        );
    }
    assert_eq!(html.matches("class=\"wg-link\"").count(), catalog.widgets.len());
    assert_eq!(html.matches("<article ").count(), catalog.widgets.len());
    // no id is in the main part of the page twice, so no link can point to two places
    let main = &html[html.find("<main").expect("a main element")..html.find("</main>").expect("the main element ends")];
    let mut ids = std::collections::BTreeSet::new();
    for id in main.split(" id=\"").skip(1).map(|r| &r[..r.find('"').unwrap()]) {
        assert!(ids.insert(id), "the id `{id}` is on the page twice");
    }
    let _ = eval::CLASSES.len();
}

#[test]
fn no_code_file_of_a_widget_starts_or_ends_with_an_empty_line() {
    let api = api();
    let site = super::build(&api, &ToolSettings::default()).unwrap_or_else(|e| panic!("{e}"));
    let mut bad = Vec::new();
    for (path, json) in site.docs.iter().filter(|(p, _)| p.ends_with(".json")) {
        let code: serde_json::Value = serde_json::from_str(json).expect("json");
        for (lang, text) in code.as_object().expect("an object") {
            if let Some(text) = text.as_str() {
                if let Some(problem) = crate::docgen::example_block::blank_edge(text) {
                    bad.push(format!("{path} {lang}: {problem}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} code texts\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn a_picture_is_cut_to_what_is_not_ground_and_all_ground_is_blank() {
    let (w, h) = (40u32, 30u32);
    let ground = [240u8, 240, 235, 255];
    let mut rgba: Vec<u8> = ground.repeat((w * h) as usize);
    assert!(
        Shot::cut_to_content(w, h, &rgba, 4).is_none(),
        "all ground is blank"
    );
    // A 6 by 4 block of ink at x 20..26, y 10..14.
    for y in 10..14u32 {
        for x in 20..26u32 {
            let at = ((y * w + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[10, 10, 10, 255]);
        }
    }
    let cut = Shot::cut_to_content(w, h, &rgba, 4).expect("a picture");
    assert_eq!(cut.ground, [240, 240, 235]);
    // The block and 4 pixels around it, rounded out to whole CSS pixels.
    assert_eq!((cut.width, cut.height), (14, 12));
    assert_eq!(cut.rgba.len() as u32, cut.width * cut.height * 4);
    // The ink is in the cut, at its place: 4 pixels from the left and from the top.
    let at = ((4 * cut.width + 4) * 4) as usize;
    assert_eq!(&cut.rgba[at..at + 3], &[10, 10, 10]);
}

/// The share of the pixels of `shot` that are not its ground, in percent.
pub(super) fn coverage(shot: &Shot) -> f32 {
    let g = shot.ground;
    let differs = |px: &[u8]| {
        px[0].abs_diff(g[0]) > 6 || px[1].abs_diff(g[1]) > 6 || px[2].abs_diff(g[2]) > 6
    };
    let total = shot.rgba.len() / 4;
    let drawn = shot.rgba.chunks_exact(4).filter(|px| differs(px)).count();
    drawn as f32 * 100.0 / total.max(1) as f32
}

#[test]
fn every_picture_is_big_enough_and_has_something_in_it() {
    // The size and the share of drawn pixels of the picture of every widget, in the look the
    // page opens with. A picture that is tiny or nearly all ground wants a better stage or a
    // state with something in it: give the definition a stage, or set a field.
    let api = api();
    let catalog = load(&api);
    let renderer = Renderer::new(&ToolSettings::default()).expect("renderer");
    let look = Look {
        flora: true,
        dark: false,
    };
    let mut weak = Vec::new();
    for w in catalog
        .widgets
        .iter()
        .filter(|w| w.gap.is_none() && w.blank.is_none())
    {
        let module = catalog.module(w, false).expect("lowers");
        let Rendered::Picture(shot) = renderer
            .render(&module, w.stage, w.surface, w.backdrop.as_deref(), w.frame, look)
            .expect("renders")
        else {
            continue;
        };
        let (width, height) = (shot.css_width(), shot.css_height());
        let share = coverage(&shot);
        println!(
            "[picture] {:<26} {width:>4}x{height:<4} {share:>5.1}% drawn",
            w.class
        );
        if width < MIN_WIDTH || height < MIN_HEIGHT || (share < MIN_DRAWN && w.sparse.is_none()) {
            weak.push(format!("{} ({width}x{height}, {share:.1}% drawn)", w.class));
        }
    }
    assert!(
        weak.is_empty(),
        "pictures that are tiny or nearly empty: {}",
        weak.join(", ")
    );
}

/// The least width, height (CSS px) and share of drawn pixels (percent) of a picture.
const MIN_WIDTH: u32 = 24;
const MIN_HEIGHT: u32 = 16;
const MIN_DRAWN: f32 = 4.0;
