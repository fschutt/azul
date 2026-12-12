use super::*;
use crate::docgen::{product_page, site_map::SiteMap};

fn map() -> SiteMap {
    apps::site_map()
}

fn tones_of(product: &str) -> Tones {
    orb::accent_tones(&map().product(product).unwrap_or_else(|| panic!("{product}")).accent)
}

/// The icon links of a page, as written in its head.
fn icon_hrefs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in html.split("<link ").skip(1) {
        let tag = &tag[..tag.find('>').unwrap()];
        if tag.contains("rel=\"icon\"") || tag.contains("rel=\"apple-touch-icon\"") || tag.contains("rel='icon'") {
            let at = tag.find("href=").unwrap() + 6;
            let quote = tag.as_bytes()[at - 1] as char;
            out.push(tag[at..at + tag[at..].find(quote).unwrap()].to_string());
        }
    }
    out
}

/// The product pages as the build writes them, by the path of the page.
fn page(path: &str) -> String {
    product_page::pages(&SiteMap::embedded())
        .into_iter()
        .find(|(p, _)| p == path)
        .unwrap_or_else(|| panic!("{path}"))
        .1
}

// ---- reading the pixels ------------------------------------------------------------------------------

/// The RGBA bytes of a PNG file that is `size` by `size`.
fn decode(bytes: &[u8], size: u32) -> Vec<u8> {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (size, size));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    buf
}

/// The pixel in column `x` and row `y` of an image that is `size` by `size`.
fn rgba(buf: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * size + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// The pixel at `angle` degrees (12 o'clock is 0, clockwise) and `fraction` of the radius of the disc, its gold
/// edge included. The center is the center of the disc: the middle of the image, moved up by the group.
fn at(buf: &[u8], size: u32, angle: f64, fraction: f64) -> [u8; 4] {
    let scale = f64::from(size) / LOGO_SIZE;
    let (cx, cy) = apply(&GROUP, (LOGO_C, LOGO_C));
    let radius = OUTER * GROUP[0] * fraction;
    let (s, c) = angle.to_radians().sin_cos();
    let x = ((cx + radius * s) * scale).floor();
    let y = ((cy - radius * c) * scale).floor();
    rgba(buf, size, x as u32, y as u32)
}

fn luma(p: [u8; 4]) -> f64 {
    0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2])
}

/// The distance of two colors in the cube of red, green and blue.
fn distance(a: [u8; 4], b: [u8; 4]) -> f64 {
    (0..3_usize).map(|i| (f64::from(a[i]) - f64::from(b[i])).powi(2)).sum::<f64>().sqrt()
}

/// What every SVG of an icon holds and none holds: the layers of the gloss inside the file, and nothing a
/// page could abuse.
fn assert_glossy_and_clean(svg: &str, what: &str) {
    for layer in [
        "id=\"shadow\"",
        "id=\"rim\"",
        "id=\"gloss\"",
        "fill=\"url(#shadow)\"",
        "fill=\"url(#rim)\"",
        "fill=\"url(#gloss)\"",
        "stroke=\"url(#b)\"",
    ] {
        assert!(svg.contains(layer), "{what}: no `{layer}`");
    }
    for absent in ["filter", "feGaussianBlur", "<text", "<script", "<image", "style=", "xlink:href"] {
        assert!(!svg.contains(absent), "{what}: `{absent}`");
    }
}

/// The top left (315 degrees) against the mirrored point at the bottom right (135 degrees).
fn lit_from_the_top_left(buf: &[u8], size: u32, fraction: f64) -> (f64, f64) {
    (luma(at(buf, size, 315.0, fraction)), luma(at(buf, size, 135.0, fraction)))
}

/// The shadow: soft and black just outside the disc at the bottom right, none above, clear corners.
fn assert_shadow_and_corners(buf: &[u8], size: u32, what: &str) {
    let shade = at(buf, size, 160.0, 1.12);
    assert!(shade[3] > 0 && shade[3] < 255, "{what} {size}: the shadow has the alpha {}", shade[3]);
    assert!(shade[..3].iter().all(|v| *v < 10), "{what} {size}: the shadow is black: {shade:?}");
    assert_eq!(rgba(buf, size, size / 2, 0)[3], 0, "{what} {size}: no shadow above the disc");
    for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
        assert_eq!(rgba(buf, size, x, y)[3], 0, "{what} {size}: the corner ({x}, {y}) is clear");
    }
}

// ---- the drawing of a product -----------------------------------------------------------------------

#[test]
fn the_svg_is_the_logo_with_its_gloss_in_the_tones_of_the_product() {
    for product in &map().products {
        let tones = orb::accent_tones(&product.accent);
        let svg = svg(&tones);
        assert!(svg.contains(&format!("stop-color=\"{}\"", tones.hi)), "{}", product.id);
        assert!(svg.contains(&format!("stop-color=\"{}\"", tones.lo)), "{}", product.id);
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 26.458 26.458\">"), "{svg}");
        assert_glossy_and_clean(&svg, &product.id);
        assert!(svg.len() < 3000, "{}: {} bytes", product.id, svg.len());
        // the shapes: the shadow, the disc, the rim and the gold edge are circles; the arrow and the cap of light are paths
        assert_eq!(svg.matches("<circle").count(), 4, "{}", product.id);
        assert_eq!(svg.matches("<path").count(), 2, "{}", product.id);
        assert!(svg.contains(ARROW_PATH), "{}", product.id);
        // the gold edge is the last shape: it covers the ends of the layers below it
        assert!(svg.rfind("stroke=\"url(#b)\"").unwrap() > svg.rfind("fill=\"url(#gloss)\"").unwrap(), "{}", product.id);
    }
}

#[test]
fn the_numbers_are_the_ones_of_the_logo() {
    let logo = include_str!("../../templates/logo.svg");
    for needle in [
        "viewBox=\"0 0 26.458 26.458\"",
        "cx=\"13.229\" cy=\"13.229\" r=\"12.434\"",
        "stroke-width=\"1.1815\"",
        "cx=\"7.0852\" cy=\"6.1995\" r=\"10.268\"",
        "matrix(1.9882 1.4077 -1.6338 2.3076 3.6338 -19.845)",
        "x1=\"3.8576\" x2=\"21.816\" y1=\"7.9598\" y2=\"18.835\"",
        "matrix(1.2604 0 0 1.2604 -3.4443 -3.4443)",
        "matrix(1.2604 0 0 1.2604 -3.5158 -344.46)",
        "matrix(1.3553,0,0,1.3553,147.44,126.88)",
        ARROW_PATH,
        "stop-color=\"#bf953f\" offset=\"0\"",
        "stop-color=\"#b38728\" offset=\".49454\"",
        "stop-color=\"#aa771c\" offset=\"1\"",
    ] {
        assert!(logo.contains(needle), "the logo has no `{needle}`");
    }
    let drawn = svg(&tones_of("ci"));
    for needle in [
        "cx=\"13.229\" cy=\"13.229\" r=\"12.434\"",
        "stroke-width=\"1.1815\"",
        "matrix(1.9882 1.4077 -1.6338 2.3076 3.6338 -19.845)",
        "matrix(1.2604 0 0 1.2604 -3.4443 -3.4443)",
        ARROW_PATH,
    ] {
        assert!(drawn.contains(needle), "the icon has no `{needle}`");
    }
}

#[test]
fn the_derived_numbers_agree_with_the_ones_they_come_from() {
    assert!((INNER - (LOGO_R - LOGO_RIM / 2.0)).abs() < 1e-9, "{INNER}");
    assert!((OUTER - (LOGO_R + LOGO_RIM / 2.0)).abs() < 1e-9, "{OUTER}");
    assert_eq!(RIM[2], INNER, "the rim ends where the gold edge starts");
    // the group is a scale about the center of the logo and a move up by 0.5 units
    assert!(GROUP[0] == GROUP[3] && GROUP[1] == 0.0 && GROUP[2] == 0.0, "{GROUP:?}");
    let (x, y) = apply(&GROUP, (LOGO_C, LOGO_C));
    assert!((x - LOGO_C).abs() < 1e-9 && (y - (LOGO_C - 0.5)).abs() < 1e-9, "({x}, {y})");
    // the edge stays inside the icon, and there is room below it for the shadow
    let (_, top) = apply(&GROUP, (LOGO_C, LOGO_C - OUTER));
    let (_, bottom) = apply(&GROUP, (LOGO_C, LOGO_C + OUTER));
    assert!(top > 0.5 && LOGO_SIZE - bottom > 1.5, "top {top}, bottom {bottom}");
    // the shadow circle lies inside the icon and lower than the disc
    let [sx, sy, sr] = SHADOW;
    assert!(sx - sr >= 0.0 && sx + sr <= LOGO_SIZE && sy - sr >= 0.0 && sy + sr <= LOGO_SIZE, "{SHADOW:?}");
    assert!(sy > y, "the shadow lies lower than the disc");
    // the page's numbers: the gloss is white at 0.62 at the top, 0.22 at the middle and 0.03 at the foot
    assert_eq!(ramp(&GLOSS_STOPS, 0.0), 0.62);
    assert!((ramp(&GLOSS_STOPS, 0.52) - 0.22).abs() < 1e-12);
    assert!((ramp(&GLOSS_STOPS, 1.0) - 0.03).abs() < 1e-12);
}

#[test]
fn the_gloss_is_the_cap_of_the_page_turned_to_the_top_left() {
    // the box of the page: the sides 11 % in, the top 4 % down, the height 46 % of the diameter
    let (w, top, h) = gloss_box();
    assert!((w - 2.0 * INNER * 0.78).abs() < 1e-9, "{w}");
    assert!((h - 2.0 * INNER * 0.46).abs() < 1e-9, "{h}");
    assert!((top - (LOGO_C - INNER + 2.0 * INNER * 0.04)).abs() < 1e-9, "{top}");
    // a grid over the logo: the cap stays inside the gold edge, never exceeds its top opacity, covers a good
    // part of the disc and lies at the top left
    let (mut lit, mut sum_x, mut sum_y) = (0, 0.0, 0.0);
    for iy in 0..120 {
        for ix in 0..120 {
            let q = (f64::from(ix) * 0.22, f64::from(iy) * 0.22);
            let a = gloss_alpha(q);
            assert!((0.0..=0.62).contains(&a), "{q:?}: {a}");
            if a > 0.0 {
                let d = ((q.0 - LOGO_C).powi(2) + (q.1 - LOGO_C).powi(2)).sqrt();
                assert!(d < INNER, "{q:?} is {d} from the center, outside the gold edge");
                lit += 1;
                sum_x += q.0 - LOGO_C;
                sum_y += q.1 - LOGO_C;
            }
        }
    }
    assert!(lit > 1500, "{lit} cells of the grid are lit");
    assert!(sum_x < 0.0 && sum_y < 0.0, "the cap is at the top left: {sum_x}, {sum_y}");
    let on = |angle: f64, fraction: f64| {
        let (s, c) = angle.to_radians().sin_cos();
        gloss_alpha((LOGO_C + fraction * LOGO_R * s, LOGO_C - fraction * LOGO_R * c))
    };
    assert!(on(315.0, 0.75) > 0.3, "{}", on(315.0, 0.75));
    assert_eq!(on(135.0, 0.75), 0.0);
    assert_eq!(on(180.0, 0.9), 0.0);
}

#[test]
fn the_corners_of_the_arrow_are_the_ones_of_its_path() {
    // `m` then `l`-style relative pairs, as the logo writes the path
    let path = ARROW_PATH.trim_end_matches('z');
    let mut numbers: Vec<f64> = Vec::new();
    let mut token = String::new();
    for c in path.trim_start_matches('m').chars() {
        if c == ' ' || (c == '-' && !token.is_empty()) {
            if !token.is_empty() {
                numbers.push(token.parse().unwrap());
                token.clear();
            }
        }
        if c != ' ' {
            token.push(c);
        }
    }
    numbers.push(token.parse().unwrap());
    assert_eq!(numbers.len(), 12);
    let mut at = (numbers[0], numbers[1]);
    let mut corners = vec![at];
    for pair in numbers[2..].chunks(2) {
        at = (at.0 + pair[0], at.1 + pair[1]);
        corners.push(at);
    }
    assert_eq!(corners.len(), ARROW_CORNERS.len());
    for (a, b) in corners.iter().zip(ARROW_CORNERS.iter()) {
        assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "{a:?} against {b:?}");
    }
}

#[test]
fn the_png_is_a_png_of_the_size_with_a_clear_corner_a_disc_and_a_white_arrow() {
    for size in SIZES {
        let buf = decode(&png(&tones_of("storage"), size).unwrap(), size);
        assert_eq!(rgba(&buf, size, 0, 0)[3], 0, "{size}: the corner is clear");
        assert_eq!(rgba(&buf, size, size - 1, size - 1)[3], 0, "{size}: the other corner is clear");
        let side = rgba(&buf, size, size / 8 + 1, size / 2);
        assert_eq!(side[3], 255, "{size}: the disc is solid");
        assert!(side[0] > side[2], "{size}: the Storage Server is pink, not blue: {side:?}");
        let white = buf.chunks(4).filter(|p| p[0] > 245 && p[1] > 245 && p[2] > 245 && p[3] == 255).count();
        assert!(white > (size * size / 40) as usize, "{size}: the arrow is white, {white} pixels");
    }
}

#[test]
fn the_orb_of_a_product_is_lit_from_the_top_left_at_both_sizes() {
    // the radius 0.75 keeps both points off the white arrow; the light point must be lighter than the
    // brightest tone of the disc, which only the white cap can do
    for product in map().products.iter().map(|p| p.id.clone()) {
        let tones = tones_of(&product);
        let hi = hex(&tones.hi);
        let hi_luma = 0.299 * hi[0] + 0.587 * hi[1] + 0.114 * hi[2];
        let sizes: &[u32] = if product == "ci" || product == "storage" { &SIZES } else { &SIZES[..1] };
        for &size in sizes {
            let buf = decode(&png(&tones, size).unwrap(), size);
            let (light, dark) = lit_from_the_top_left(&buf, size, 0.75);
            assert!(light > dark + 40.0, "{product} at {size}: top left {light}, bottom right {dark}");
            assert!(light > hi_luma + 20.0, "{product} at {size}: top left {light}, the tone of the disc {hi_luma}");
        }
    }
}

#[test]
fn the_orb_of_a_product_casts_a_soft_shadow_and_keeps_its_corners_clear() {
    for size in SIZES {
        let buf = decode(&png(&tones_of("ci"), size).unwrap(), size);
        assert_shadow_and_corners(&buf, size, "ci");
    }
    // at 180 px a point nearer to the disc is darker still, and the alpha is a real mix
    let buf = decode(&png(&tones_of("ci"), 180).unwrap(), 180);
    let near = at(&buf, 180, 160.0, 1.05);
    let far = at(&buf, 180, 160.0, 1.12);
    assert!(near[3] > far[3] && far[3] > 0 && near[3] < 255, "{near:?} against {far:?}");
}

#[test]
fn a_png_is_small() {
    let tones = tones_of("ci");
    for (what, small, big) in [
        ("ci", png(&tones, 32).unwrap(), png(&tones, 180).unwrap()),
        ("blog", blog_png(32).unwrap(), blog_png(180).unwrap()),
    ] {
        assert!(small.len() < 6_000, "{what}: {} bytes", small.len());
        assert!(big.len() < 60_000, "{what}: {} bytes", big.len());
    }
}

#[test]
fn the_products_have_different_icons_and_the_ui_keeps_the_blue_of_the_logo() {
    let all = files(&map()).unwrap();
    let get = |path: &str| all.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("{path}")).1.clone();
    let m = map();
    let mut products: Vec<&str> = m.products.iter().map(|p| p.id.as_str()).collect();
    assert!(products.len() >= 6, "{products:?}");
    assert!(!products.contains(&BLOG_ID), "the blog is no product");
    // the orb of the blog differs from the orb of every product
    products.push(BLOG_ID);
    for (i, a) in products.iter().enumerate() {
        for b in &products[i + 1..] {
            assert_ne!(get(&svg_path(a)), get(&svg_path(b)), "{a} and {b} share an svg");
            assert_ne!(get(&png_path(a, 32)), get(&png_path(b, 32)), "{a} and {b} share a png");
            assert_ne!(get(&png_path(a, 180)), get(&png_path(b, 180)), "{a} and {b} share a big png");
        }
    }
    let ui = String::from_utf8(get(&svg_path("ui"))).unwrap();
    assert!(ui.contains("#0071d3") && ui.contains("#000741"), "{ui}");
    // the three files of the blog are written, and they are what the generators give
    assert_eq!(get(&svg_path(BLOG_ID)), blog_svg().into_bytes());
    for size in SIZES {
        let bytes = get(&png_path(BLOG_ID, size));
        assert!(bytes.starts_with(b"\x89PNG"), "{size}");
        assert_eq!(bytes, blog_png(size).unwrap(), "{size}");
    }
}

#[test]
fn two_runs_write_the_same_bytes() {
    let first = files(&map()).unwrap();
    let second = files(&map()).unwrap();
    assert_eq!(first, second);
    // three files for each product, and three for the orb of the blog
    assert_eq!(first.len(), map().products.len() * (1 + SIZES.len()) + (1 + SIZES.len()));
    assert!(first.iter().all(|(path, bytes)| path.starts_with("/favicons/") && !bytes.is_empty()));
    let mut paths: Vec<&str> = first.iter().map(|(p, _)| p.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), first.len(), "no path twice");
    for path in [svg_path(BLOG_ID), png_path(BLOG_ID, 32), png_path(BLOG_ID, 180)] {
        assert!(paths.contains(&path.as_str()), "{path}");
    }
}

// ---- the orb of the blog -------------------------------------------------------------------------------

#[test]
fn the_numbers_are_formatted_short() {
    for (v, text) in [(13.229, "13.23"), (0.0, "0"), (10.0, "10"), (0.42, "0.42"), (1.0, "1"), (5.6, "5.6"), (100.0, "100")] {
        assert_eq!(num(v), text, "{v}");
    }
}

#[test]
fn the_wheel_has_the_arcs_of_the_drawing_and_closes() {
    let mut at = 0.0;
    for (from, to, color) in CYCLE {
        assert_eq!(from, at, "the arcs follow each other");
        assert!(to > from, "{from} {to}");
        assert!(color.starts_with('#') && color.len() == 7, "{color}");
        at = to;
    }
    assert_eq!(at, 360.0, "the wheel closes");
    // the drawing: Advent violet, Christmas gold, Ordinary Time green, Lent purple, the Triduum black,
    // Easter gold, Pentecost red, Ordinary Time green
    let colors: Vec<&str> = CYCLE.iter().map(|(_, _, c)| *c).collect();
    assert_eq!(colors, ["#6600b3", GOLD, "#006000", "#800080", "#000000", GOLD, "#cc0000", "#006000"]);
    let arcs: Vec<(f64, f64)> = CYCLE.iter().map(|(from, to, _)| (*from, *to)).collect();
    assert_eq!(
        arcs,
        [(0.0, 25.0), (25.0, 43.0), (43.0, 97.0), (97.0, 136.0), (136.0, 144.0), (144.0, 194.0), (194.0, 201.0), (201.0, 360.0)]
    );
}

/// The gold of the white seasons: the light gold of the buttons of the site (`--fl-gold-t` in `flora.css`).
const GOLD: &str = "#dcc17c";

#[test]
fn the_white_seasons_are_gold_and_no_wedge_is_white() {
    let colors: Vec<&str> = CYCLE.iter().map(|(_, _, c)| *c).collect();
    assert_eq!(colors.iter().filter(|c| **c == GOLD).count(), 2, "Christmas and Easter: {colors:?}");
    assert!(!colors.iter().any(|c| c.eq_ignore_ascii_case("#ffffff") || c.eq_ignore_ascii_case("#fff")), "{colors:?}");
    // the gold is the one of the site, in the family of the gold edge: warm, bright, and no more than the edge's own brightest
    assert!(include_str!("../../templates/flora.css").to_lowercase().contains(&format!("--fl-gold-t:  {GOLD}")));
    let [r, g, b] = hex(GOLD);
    assert!(r > g && g > b && r > 200.0 && b < 140.0, "{r} {g} {b}");
    // the three other colors of the cycle are those of the drawing: Advent, Lent, Pentecost, Ordinary Time, the Triduum
    for color in ["#6600b3", "#006000", "#800080", "#000000", "#cc0000"] {
        assert!(colors.contains(&color), "no wedge in {color}");
    }
}

#[test]
fn the_spin_blur_is_the_sharp_wheel_and_copies_that_trail_clockwise() {
    let turns = spin_offsets();
    assert_eq!(turns.len(), SPIN_COPIES);
    assert_eq!(turns[0], 0.0, "the sharp wheel is the first and has no turn");
    // no copy is turned the other way: each one is further clockwise than the one before
    assert!(turns.iter().all(|t| *t >= 0.0), "{turns:?}");
    assert!(turns.windows(2).all(|w| w[1] > w[0]), "{turns:?}");
    let steps: Vec<f64> = turns.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.iter().all(|s| (*s - SPIN_STEP).abs() < 1e-9), "{steps:?}");
    // heavily: the copies reach more than 50 degrees, and a step is small enough to read as a ramp
    let widest = turns[turns.len() - 1];
    assert!((50.0..=70.0).contains(&widest), "{widest}");
    assert!(SPIN_STEP <= 3.0 && SPIN_COPIES >= 24);
    assert_eq!(num4(1.0 / 3.0), "0.3333");
    assert_eq!(num4(0.5), "0.5");
    assert_eq!(num4(1.0 / 30.0), "0.0333");
}

#[test]
fn the_weight_of_the_blue_is_one_up_to_72_percent_and_gone_between_84_and_97_percent() {
    // the table of the brief: radius 0.5, 0.72, 0.84, 0.9, 0.97, as a fraction of the radius of the disc
    let table: Vec<(f64, f64)> = [0.5, 0.6, 0.72, 0.84, 0.9, 0.95, 0.97].iter().map(|r| (*r, blue_weight(*r))).collect();
    assert_eq!(table[0].1, 1.0);
    assert_eq!(table[1].1, 1.0);
    assert_eq!(table[2].1, 1.0);
    assert!(table[3].1 > 0.3 && table[3].1 < 0.7, "{table:?}");
    assert!(table[4].1 > 0.0 && table[4].1 < 0.2, "{table:?}");
    assert_eq!(table[6].1, 0.0, "{table:?}");
    // pure blue up to 0.72, at every step of a hundredth
    for i in 0..=72 {
        assert_eq!(blue_weight(f64::from(i) / 100.0), 1.0, "radius {}", f64::from(i) / 100.0);
    }
    // it falls and never rises, and it is gone at a radius between 0.84 and 0.97
    assert!((0.84..=0.97).contains(&BLUE_REACH), "{BLUE_REACH}");
    assert_eq!(BLUE_CORE, 0.72);
    let weights: Vec<f64> = (0..=120).map(|i| blue_weight(f64::from(i) / 100.0)).collect();
    assert!(weights.windows(2).all(|w| w[1] <= w[0] + 1e-12), "the weight rises");
    assert!((0..=120).all(|i| (f64::from(i) / 100.0 >= BLUE_REACH) == (weights[i as usize] == 0.0)), "gone exactly from the reach on");
    // the gold edge lies over the end of the weight: the edge starts at the inner end of its stroke
    assert!(INNER / LOGO_R > BLUE_REACH - 0.01, "the edge starts at {}", INNER / LOGO_R);
}

#[test]
fn the_blue_covers_the_wheel_so_that_the_colors_of_the_year_are_only_at_the_edge() {
    let cycle = Cycle::new();
    let blue = hex(&orb::accent_tones("blue").hi);
    let close = |a: Rgb, b: Rgb, tolerance: f64| (0..3).all(|i| (a[i] - b[i]).abs() <= tolerance);
    // at 0.6 of the radius every color is the blue, within 2 percent, all around the wheel, at every degree
    for i in 0..360 {
        let color = cycle.color(f64::from(i), 0.6);
        assert!(close(color, blue, 0.02 * 255.0), "{i} degrees: {color:?} against {blue:?}");
    }
    for radius in [0.0, 0.25, 0.5, 0.72] {
        for i in 0..360 {
            assert!(close(cycle.color(f64::from(i), radius), blue, 1e-9), "radius {radius}, {i} degrees");
        }
    }
    // from the reach on the color is the wheel, spun, and nothing else
    for i in 0..360 {
        let angle = f64::from(i);
        assert_eq!(cycle.color(angle, BLUE_REACH), cycle.wedge_color(angle));
        assert_eq!(cycle.color(angle, 1.0), cycle.wedge_color(angle));
    }
    // between, the color goes from the blue to the wheel at the weight
    let halfway = cycle.color(250.0, 0.84);
    assert!(close(halfway, mix(cycle.wedge_color(250.0), blue, blue_weight(0.84)), 1e-9), "{halfway:?}");
    // the wheel shows in the ring: at 0.9 it is more of the wheel than of the blue, at every degree, and there are colors in it
    let ring: Vec<Rgb> = (0..360).map(|i| cycle.color(f64::from(i), 0.9)).collect();
    let far = |c: &Rgb| (0..3).map(|i| (c[i] - blue[i]).powi(2)).sum::<f64>().sqrt();
    assert!(ring.iter().filter(|c| far(*c) > 40.0).count() > 300, "the ring is not the wheel");
}

/// The distance of two colors in the cube of red, green and blue.
fn gap(a: Rgb, b: Rgb) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// The largest step of the color of the wheel between two points one degree apart, on a circle of `radius`.
fn largest_step(cycle: &Cycle, radius: f64) -> f64 {
    (0..360)
        .map(|i| gap(cycle.color(f64::from(i), radius), cycle.color(f64::from((i + 1) % 360), radius)))
        .fold(0.0, f64::max)
}

#[test]
fn the_blur_leaves_no_edge_between_two_wedges_the_largest_step_of_a_degree_is_a_fraction_of_before() {
    let cycle = Cycle::new();
    // before: seven copies turned both ways by 2.5 degrees (a2589cc69c) had a step of 63.1 at the border of the Easter
    // wedge and the wedge before it. A hard edge of the wheel would be 318 (the Triduum and the gold).
    let before = 63.1;
    let wheel = largest_step(&cycle, 1.0);
    let ring = largest_step(&cycle, 0.88);
    assert!(wheel <= before / 4.0, "the wheel steps by {wheel}");
    assert!(ring <= before / 4.0, "the ring at 0.88 steps by {ring}");
    // the sharp wheel itself has its hard edges: it steps by the whole jump
    let sharp = (0..360)
        .map(|i| gap(cycle.sharp_color(f64::from(i) + 0.5), cycle.sharp_color(f64::from(i) + 1.5)))
        .fold(0.0, f64::max);
    assert!(sharp > 300.0, "{sharp}");
}

#[test]
fn every_border_of_two_wedges_is_a_ramp_at_least_30_degrees_wide_and_it_trails_clockwise() {
    // a wheel of two colors, black and white, and the border at 180 degrees and at the seam, 0 degrees
    let two = Cycle { wedges: vec![(0.0, 180.0, [0.0; 3]), (180.0, 360.0, [255.0; 3])], blue: [0.0; 3] };
    let red = |angle: f64| two.wedge_color(angle)[0];
    // the ramp from 10 to 90 percent, measured every half degree after the border
    let width = |border: f64| {
        let at = |level: f64| (0..400).map(|i| border + f64::from(i) * 0.5).find(|a| (red(*a) - red(border - 1.0)).abs() >= level * 255.0);
        at(0.9).unwrap() - at(0.1).unwrap()
    };
    assert!(width(180.0) >= 30.0, "{}", width(180.0));
    assert!(width(0.0) >= 30.0, "{}", width(0.0));
    // clockwise only: the colors before the border do not move at all, and the ramp ends where the copies end
    for i in 1..=30 {
        assert_eq!(red(180.0 - f64::from(i)), 0.0, "{i} degrees before the border");
    }
    let widest = *spin_offsets().last().unwrap();
    assert_eq!(red(180.0 + widest), 255.0);
    assert!(red(180.0 + widest - 1.0) < 255.0);
    // the same on the real wheel: at each border, in the window where the blur of it lies, no ten degrees change the color by
    // more than a third of the jump between the two wedges
    let cycle = Cycle::new();
    for (from, _, _) in CYCLE {
        let jump = gap(cycle.sharp_color(from - 0.5), cycle.sharp_color(from + 0.5));
        assert!(jump > 150.0, "border at {from}: {jump}");
        let steepest = (0..=((widest + 20.0) / 0.5) as i32)
            .map(|i| from - 10.0 + f64::from(i) * 0.5)
            .map(|a| gap(cycle.wedge_color(a), cycle.wedge_color(a + 10.0)))
            .fold(0.0, f64::max);
        assert!(steepest <= jump / 3.0, "border at {from}: {steepest} in ten degrees of {jump}");
    }
}

#[test]
fn the_narrow_wedges_are_a_tint_and_few_degrees_of_the_wheel_keep_the_color_of_a_wedge() {
    let cycle = Cycle::new();
    // the Triduum (8 degrees) and Pentecost (7 degrees) are a trace in the wheel: where they are strongest they are
    // 4 of the 30 copies, never more than 15 percent
    let share = |color: Rgb, from: i32, to: i32| {
        (from..to)
            .map(|a| spin_offsets().iter().filter(|t| cycle.sharp_color(f64::from(a) - **t) == color).count() as f64 / SPIN_COPIES as f64)
            .fold(0.0, f64::max)
    };
    let (black, red) = (share(hex("#000000"), 130, 220), share(hex("#cc0000"), 190, 270));
    assert!(black > 0.1 && black <= 0.15, "{black}");
    assert!(red > 0.1 && red <= 0.15, "{red}");
    // and only the long stretch of Ordinary Time keeps its own color: the other wedges are no more than 54 degrees wide
    let near = |angle: f64| CYCLE.iter().map(|(_, _, c)| gap(cycle.wedge_color(angle), hex(c))).fold(f64::MAX, f64::min);
    let on_a_wedge = (0..360).filter(|i| near(f64::from(*i)) < 5.0).count();
    assert!(on_a_wedge < 110, "{on_a_wedge} degrees are the color of a wedge");
}

/// The tags of the shapes of an SVG in the order they stand, as (name, text) for `circle`, `path`, `use` and `g`.
fn shapes(svg: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let bytes = svg.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            for name in ["circle", "path", "use", "g"] {
                let open = format!("<{name} ");
                if svg[i..].starts_with(&open) {
                    let end = svg[i..].find('>').unwrap() + i + 1;
                    out.push((name, svg[i..end].to_string()));
                }
            }
        }
        i += 1;
    }
    out
}

/// The `<use>` of the wheel, as the file writes the copy `k`: the sharp wheel has no turn and no opacity.
fn wheel_use(k: usize) -> String {
    if k == 0 {
        return "<use href=\"#wheel\"/>".to_string();
    }
    format!(
        "<use href=\"#wheel\" opacity=\"{}\" transform=\"rotate({} 13.229 13.229)\"/>",
        num4(1.0 / (k as f64 + 1.0)),
        num(k as f64 * SPIN_STEP)
    )
}

#[test]
fn the_blog_svg_has_its_layers_in_the_order_wheel_blur_steps_blue_dome_rim_gloss_gold_edge_arrow() {
    let svg = blog_svg();
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 26.458 26.458\">"), "{svg}");
    assert_glossy_and_clean(&svg, "blog");
    for layer in ["id=\"blue\"", "id=\"dome\"", "id=\"wheel\"", "fill=\"url(#blue)\"", "fill=\"url(#dome)\""] {
        assert!(svg.contains(layer), "no `{layer}`");
    }
    let at = |needle: &str| svg.find(needle).unwrap_or_else(|| panic!("no {needle} in {svg}"));
    // the wheel is defined once, in the defs, in gold and the colors of the year
    let defs = &svg[..at("</defs>")];
    assert!(defs.contains("<g id=\"wheel\"><circle cx=\"13.229\" cy=\"13.229\" r=\"13\" fill=\"#6600b3\"/>"), "{defs}");
    assert!(defs.contains(&format!("fill=\"{GOLD}\"")) && !defs.contains("#ffffff"), "{defs}");
    // the copies: the sharp wheel first, then 29 turned clockwise, each one a step further, with the opacity 1/(k+1)
    let mut previous = at(&wheel_use(0));
    for k in 1..SPIN_COPIES {
        let copy = wheel_use(k);
        assert_eq!(svg.matches(&copy).count(), 1, "{copy}");
        assert!(at(&copy) > previous, "{copy} is not after the one before");
        previous = at(&copy);
    }
    assert_eq!(svg.matches("<use ").count(), SPIN_COPIES);
    let uses: Vec<String> = shapes(&svg).into_iter().filter(|s| s.0 == "use").map(|s| s.1).collect();
    assert_eq!(uses.len(), SPIN_COPIES);
    assert!(uses.iter().all(|u| !u.contains("rotate(-")), "a copy is turned the other way");
    let order = [
        at("<g transform=\"matrix(0.9"),
        at(&wheel_use(0)),
        previous,
        at("<circle cx=\"13.229\" cy=\"13.229\" r=\"11.81\" fill=\"url(#blue)\"/>"),
        at("fill=\"url(#dome)\""),
        at("fill=\"url(#rim)\""),
        at("fill=\"url(#gloss)\""),
        at("stroke=\"url(#b)\""),
        at("fill=\"#000\" fill-opacity=\"0.28\""),
        at("fill=\"#fff\""),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "the layers are not in the order of the brief: {order:?}");
    // the arrow is the last shape of the file, and the drop of the arrow the one before
    let all = shapes(&svg);
    let paths: Vec<&(&str, String)> = all.iter().filter(|s| s.0 == "path").collect();
    let (last, before) = (paths[paths.len() - 1], paths[paths.len() - 2]);
    assert_eq!(all[all.len() - 1].1, last.1, "the arrow is the last shape of the file");
    assert!(last.1.contains(ARROW_PATH) && last.1.contains("fill=\"#fff\""), "{last:?}");
    assert!(before.1.contains(ARROW_PATH) && before.1.contains("fill=\"#000\"") && before.1.contains("fill-opacity=\"0.28\""), "{before:?}");
    assert_eq!(svg.matches(ARROW_PATH).count(), 2, "the arrow and its drop");
    // the arrow is the only white shape: the wedges have none, so the white of the arrow is no wedge
    assert_eq!(svg.matches("#fff\"").count() - svg.matches("stop-color=\"#fff\"").count(), 1, "one white shape, the arrow");
}

#[test]
fn the_blog_svg_counts_its_shapes_and_the_gradient_of_the_blue_is_flat_in_the_middle() {
    let svg = blog_svg();
    // circles: the shadow, the disc of the wheel in the defs, the blue, the dome, the rim and the gold edge
    assert_eq!(svg.matches("<circle").count(), 6);
    // paths: seven wedges in the wheel, the cap of light, the drop of the arrow and the arrow
    assert_eq!(svg.matches("<path").count(), 7 + 3);
    for color in ["#6600b3", GOLD, "#006000", "#800080", "#000000", "#cc0000"] {
        assert!(svg.contains(&format!("fill=\"{color}\"")), "no wedge in {color}");
    }
    assert_eq!(svg.matches("<g id=\"wheel\">").count(), 1, "the wheel is drawn once");
    // the gradient of the blue: the blue at full opacity in the middle up to 0.72 of the radius, then down to nothing
    let gradient = &svg[svg.find("<radialGradient id=\"blue\">").unwrap()..];
    let gradient = &gradient[..gradient.find("</radialGradient>").unwrap()];
    let blue = hex_text(hex(&orb::accent_tones("blue").hi));
    let stops: Vec<(f64, f64)> = gradient
        .split("<stop ")
        .skip(1)
        .map(|s| {
            let value = |key: &str| s[s.find(key).unwrap() + key.len()..].split('"').next().unwrap().parse::<f64>().unwrap();
            assert!(s.contains(&format!("stop-color=\"{blue}\"")), "{s}");
            (value("offset=\""), value("stop-opacity=\""))
        })
        .collect();
    assert_eq!(stops.len(), 10, "{gradient}");
    assert_eq!(stops[0], (0.0, 1.0));
    assert_eq!(stops[stops.len() - 1], (1.0, 0.0));
    assert!(stops.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 <= w[0].1), "{stops:?}");
    // the opacity is 1 at every stop up to 0.72 of the radius of the disc, which is `BLUE_CORE / BLUE_REACH` of the gradient
    let flat = stops.iter().take_while(|s| s.1 == 1.0).count();
    assert!(flat >= 2 && stops[flat - 1].0 * BLUE_REACH >= BLUE_CORE - 0.01, "{stops:?}");
    // the middle is the blue of the logo; none of the dark blue of its edge
    assert!(!svg.contains(&hex_text(hex(&orb::accent_tones("blue").lo))));
    // the size: the wheel is written once, and a copy is a line
    assert!(svg.len() > 3_000 && svg.len() < 12_000, "{} bytes", svg.len());
}

#[test]
fn the_blog_svg_has_no_address_no_image_and_only_ids_of_its_own() {
    let svg = blog_svg();
    assert_eq!(svg.matches("http").count(), 1, "only the namespace");
    for absent in ["<image", "<a ", "<style", "<foreignObject", "<script", "@import", "data:", "xlink"] {
        assert!(!svg.contains(absent), "{absent}");
    }
    let mut defined: Vec<&str> = svg.split(" id=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    defined.sort_unstable();
    let count = defined.len();
    defined.dedup();
    assert_eq!(defined.len(), count, "an id twice");
    for reference in svg.split("url(").skip(1) {
        let id = reference.strip_prefix('#').unwrap_or_else(|| panic!("a reference that is no id: {reference}"));
        let id = &id[..id.find(')').unwrap()];
        assert!(defined.contains(&id), "`{id}` is not defined in {defined:?}");
    }
    // the only `href` is the one of a `<use>` of the wheel in this file, as a fragment
    let hrefs: Vec<&str> = svg.split("href=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(hrefs.len(), SPIN_COPIES);
    assert!(hrefs.iter().all(|h| *h == "#wheel"), "{hrefs:?}");
    assert!(defined.contains(&"wheel"));
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 26.458 26.458\">"));
    assert!(svg.trim_end().ends_with("</svg>"));
}

#[test]
fn the_blog_png_is_blue_with_the_arrow_and_the_wheel_only_in_the_ring() {
    let size = 180;
    let buf = decode(&blog_png(size).unwrap(), size);
    // the middle of the disc lies in the arrow
    let middle = at(&buf, size, 0.0, 0.0);
    assert!(middle[3] == 255 && middle[..3].iter().all(|v| *v >= 250), "the arrow is white: {middle:?}");
    // the notch of the arrow, its sides and the whole disc up to 0.6 of the edge show the blue
    for (angle, fraction) in [(180.0, 0.2), (300.0, 0.4), (60.0, 0.4), (100.0, 0.6), (250.0, 0.6)] {
        let blue = at(&buf, size, angle, fraction);
        assert!(blue[2] > blue[0] + 80 && blue[2] > blue[1] + 30, "{angle} {fraction}: {blue:?}");
    }
    // the ring has the colors of the year: green of Ordinary Time, the purple of Lent and a warm gold-brown
    let green = at(&buf, size, 330.0, 0.88);
    assert!(green[1] > green[0] + 40 && green[1] > green[2] + 40, "{green:?}");
    let purple = at(&buf, size, 150.0, 0.88);
    assert!(purple[0] > purple[1] + 20 && purple[2] > purple[1] + 20, "{purple:?}");
    let gold = at(&buf, size, 210.0, 0.88);
    assert!(gold[0] > gold[2] + 25 && gold[1] > gold[2] + 15, "{gold:?}");
    // and the ring has no edge: from 3 degrees to 3 degrees, all around, no step of more than 20
    let ring: Vec<[u8; 4]> = (0..120).map(|i| at(&buf, size, f64::from(i) * 3.0, 0.88)).collect();
    for i in 0..ring.len() {
        let step = distance(ring[i], ring[(i + 1) % ring.len()]);
        assert!(step <= 20.0, "{} degrees: a step of {step}", i * 3);
    }
    // the orb is lit from the top left as the orb of a product is: in the blue, at the same distance from the middle
    let (light, dark) = (luma(at(&buf, size, 335.0, 0.75)), luma(at(&buf, size, 215.0, 0.75)));
    assert!(light > dark + 60.0, "top left {light}, bottom left {dark}");
    // the shadow and the clear corners
    assert_shadow_and_corners(&buf, size, "blog");
    let near = at(&buf, size, 160.0, 1.05);
    assert!(near[3] > at(&buf, size, 160.0, 1.12)[3] && near[3] < 255, "{near:?}");
}

#[test]
fn the_blog_png_at_the_size_of_a_tab_has_the_same_look() {
    let size = 32;
    let buf = decode(&blog_png(size).unwrap(), size);
    let middle = at(&buf, size, 0.0, 0.0);
    assert!(middle[3] == 255 && middle[..3].iter().all(|v| *v >= 250), "{middle:?}");
    for (angle, fraction) in [(180.0, 0.2), (300.0, 0.4), (60.0, 0.4), (100.0, 0.6), (250.0, 0.6)] {
        let blue = at(&buf, size, angle, fraction);
        assert!(blue[2] > blue[0] + 80 && blue[2] > blue[1] + 30, "{angle} {fraction}: {blue:?}");
    }
    let green = at(&buf, size, 330.0, 0.88);
    assert!(green[1] > green[0] + 40 && green[1] > green[2] + 40, "{green:?}");
    let (light, dark) = (luma(at(&buf, size, 335.0, 0.75)), luma(at(&buf, size, 215.0, 0.75)));
    assert!(light > dark + 60.0, "top left {light}, bottom left {dark}");
    assert_shadow_and_corners(&buf, size, "blog");
}

#[test]
fn the_arrow_of_the_blog_png_is_white_and_its_drop_is_the_arrow_moved_down_in_black() {
    let scene = Scene::blog();
    let color = |q: (f64, f64)| scene.sample(apply(&GROUP, q)).0;
    // in the arrow: white. Left of its apex and above it: the disc
    let polygon = arrow_polygon(&ARROW_OUTER);
    let inside_arrow = (12.8, 12.0);
    assert!(inside(&polygon, inside_arrow));
    assert_eq!(color(inside_arrow), WHITE);
    // under the left leg, the drop lies on the disc: the same point of the scene without the drop is 28 percent lighter
    let under_leg = (7.5, 19.7);
    assert!(!inside(&polygon, under_leg) && inside(&arrow_polygon(&arrow_drop_matrix()), under_leg));
    let far_away = vec![(0.0, 0.0), (0.1, 0.0), (0.0, 0.1)];
    let without = Scene::new(Face::Cycle { cycle: Cycle::new(), arrow: polygon.clone(), dropped: far_away });
    let (with, plain) = (color(under_leg), without.sample(apply(&GROUP, under_leg)).0);
    for i in 0..3 {
        assert!((with[i] - plain[i] * (1.0 - ARROW_DROP_ALPHA)).abs() < 1e-9, "{with:?} against {plain:?}");
    }
    // the drop is the arrow moved down by ARROW_DROP, nothing else
    let dropped = arrow_polygon(&arrow_drop_matrix());
    for (a, b) in polygon.iter().zip(&dropped) {
        assert!((a.0 - b.0).abs() < 1e-9 && ((b.1 - a.1) - ARROW_DROP).abs() < 1e-9, "{a:?} {b:?}");
    }
}

#[test]
fn the_png_has_the_same_wheel_as_the_svg() {
    // the SVG draws the copies with the opacity 1/(k+1), one over the other. Composed that way, the colors of a point are
    // the mean the PNG takes.
    let cycle = Cycle::new();
    for angle in [3.0, 40.0, 96.0, 140.0, 197.0, 230.0, 359.0] {
        let mut shown = cycle.sharp_color(angle - spin_offsets()[0]);
        for (k, turn) in spin_offsets().iter().enumerate().skip(1) {
            let copy = cycle.sharp_color(angle - turn);
            shown = mix(shown, copy, 1.0 / (k as f64 + 1.0));
        }
        let mean = cycle.wedge_color(angle);
        assert!((0..3).all(|i| (shown[i] - mean[i]).abs() < 1e-9), "{angle}: {shown:?} against {mean:?}");
    }
}

#[test]
fn the_links_of_the_blog_are_the_ones_of_a_product_with_its_id() {
    let links = links_for_product(BLOG_ID);
    assert!(links.contains("<link rel=\"icon\" type=\"image/svg+xml\" sizes=\"any\" href=\"/favicons/blog.svg\">"), "{links}");
    assert!(links.contains("<link rel=\"icon\" type=\"image/png\" sizes=\"32x32\" href=\"/favicons/blog-32.png\">"), "{links}");
    assert!(links.contains("<link rel=\"apple-touch-icon\" sizes=\"180x180\" href=\"/favicons/blog-180.png\">"), "{links}");
}

#[test]
fn the_pages_of_the_blog_have_the_orb_of_the_blog_and_no_product_icon() {
    let blog = [svg_path(BLOG_ID), png_path(BLOG_ID, 32), png_path(BLOG_ID, 180)];
    assert_eq!(blog, ["/favicons/blog.svg", "/favicons/blog-32.png", "/favicons/blog-180.png"]);
    let mut pages = vec![("the index".to_string(), crate::docgen::blog::generate_blog_index())];
    for post in crate::docgen::blog::get_blog_list() {
        pages.push((post.file_name.clone(), crate::docgen::blog::generate_blog_post_html(&post)));
    }
    for (what, html) in pages {
        assert_eq!(icon_hrefs(&html), blog, "{what}");
        assert!(!html.contains("favicon.ico") && !html.contains("/favicons/ui."), "{what}");
    }
    // the three files are written with the others, and a page of no product keeps the one icon
    let written: Vec<String> = files(&map()).unwrap().into_iter().map(|(path, _)| path).collect();
    for path in &blog {
        assert!(written.contains(path), "{path}");
    }
    assert_eq!(product_of(&map(), "blog"), None);
    assert_eq!(links_or("blog", "x"), links_for_product(BLOG_ID));
    assert_eq!(links_or("no-such-page", "x"), "x");
}

// ---- the links ------------------------------------------------------------------------------------

#[test]
fn the_links_of_a_product_name_its_three_files() {
    let links = links_for_product("ci");
    assert!(links.contains("<link rel=\"icon\" type=\"image/svg+xml\" sizes=\"any\" href=\"/favicons/ci.svg\">"), "{links}");
    assert!(links.contains("<link rel=\"icon\" type=\"image/png\" sizes=\"32x32\" href=\"/favicons/ci-32.png\">"), "{links}");
    assert!(links.contains("<link rel=\"apple-touch-icon\" sizes=\"180x180\" href=\"/favicons/ci-180.png\">"), "{links}");
    assert!(!links.contains("favicon.ico"), "no generic icon next to the one of the product");
}

#[test]
fn the_page_of_a_product_has_the_icon_of_that_product_and_two_products_differ() {
    let storage = {
        let content = crate::docgen::storage_pages::server::Content::parse(&crate::docgen::storage_pages::server::content_text()).unwrap();
        crate::docgen::storage_pages::server_page(SiteMap::embedded().product("storage").unwrap(), &content, "/storage/releases")
    };
    let mut seen: Vec<Vec<String>> = Vec::new();
    for (html, product) in [(page("ci"), "ci"), (page("pages"), "pages"), (storage, "storage")] {
        let hrefs = icon_hrefs(&html);
        assert_eq!(hrefs, [svg_path(product), png_path(product, 32), png_path(product, 180)], "{product}");
        assert!(!html.contains("favicon.ico"), "{product}");
        seen.push(hrefs);
    }
    assert_ne!(seen[0], seen[1]);
    assert_ne!(seen[1], seen[2]);
    assert_ne!(seen[0], seen[2]);
}

#[test]
fn the_pages_of_the_ui_the_apps_and_the_tools_have_their_products() {
    let m = map();
    for (page_id, product) in [
        ("overview", "ui"),
        ("guide", "ui"),
        ("api", "ui"),
        ("widgets", "ui"),
        ("donate", "ui"),
        ("workspace", "workspace"),
        ("workspace-apps", "workspace"),
        ("app-drive", "workspace"),
        ("storage-docs", "storage"),
        ("sdk-docs", "sdk"),
        ("ci-docs", "ci"),
        ("pages-proxy-docs", "pages"),
        ("ci", "ci"),
        ("pages", "pages"),
    ] {
        assert_eq!(product_of(&m, page_id).as_deref(), Some(product), "{page_id}");
    }
    let head = crate::docgen::get_docs_head_tags(false, None, "guide");
    assert_eq!(icon_hrefs(&head), [svg_path("ui"), png_path("ui", 32), png_path("ui", 180)]);
    assert!(!head.contains("favicon.ico"), "{head}");
    let landing = crate::docgen::get_landing_head_tags(false);
    assert_eq!(icon_hrefs(&landing), [svg_path("ui"), png_path("ui", 32), png_path("ui", 180)]);
    let tool = crate::docgen::tool_pages::pages(&m).unwrap();
    for (path, product) in [("ci/ctl", "ci"), ("pages/proxy", "pages"), ("storage/ctl", "storage"), ("apps/drive/server", "workspace")] {
        let html = &tool.iter().find(|(p, _)| p == path).unwrap().1;
        assert_eq!(icon_hrefs(html), [svg_path(product), png_path(product, 32), png_path(product, 180)], "{path}");
    }
    let list = apps::index_html(&m, &crate::dllgen::demo_apps::Manifest::embedded());
    assert_eq!(icon_hrefs(&list)[0], svg_path("workspace"), "the list of the apps");
}

#[test]
fn a_page_of_no_product_keeps_the_one_icon_of_the_site() {
    assert_eq!(product_of(&map(), "no-such-page"), None);
    let shell = product_page::shell("T", "green", "no-such-page", "");
    assert!(shell.contains("href=\"/favicon.ico\""), "{shell}");
    assert_eq!(shell.matches("favicon.ico").count(), 2, "both lines of the default");
    assert!(!shell.contains("/favicons/"), "{shell}");
    let head = crate::docgen::get_docs_head_tags(false, None, "no-such-page");
    assert_eq!(head.matches("href='/ui/favicon.ico'").count(), 2, "{head}");
    assert!(!head.contains("/favicons/"), "{head}");
}

#[test]
fn no_template_keeps_the_old_generic_lines_or_a_marker() {
    for (name, text) in [
        ("product.template.html", include_str!("../../templates/product.template.html")),
        ("azlin-index.template.html", include_str!("../../templates/azlin-index.template.html")),
    ] {
        assert!(!text.contains("favicon.ico"), "{name} still names the one icon");
    }
    assert!(include_str!("../../templates/product.template.html").contains("@FAVICON@"));
    assert!(include_str!("../../templates/azlin-index.template.html").contains("<!-- FAVICON -->"));
    let reftest = include_str!("../reftest/report_template.html");
    assert!(reftest.contains("href=\"/favicons/ui.svg\"") && !reftest.contains("favicon.ico"));
}

#[test]
fn the_numbers_of_the_logo_are_the_ones_of_the_file_of_the_logo() {
    let logo = include_str!("../../templates/logo.svg");
    assert!(logo.contains(&format!("viewBox=\"0 0 {LOGO_SIZE} {LOGO_SIZE}\"")), "the view box");
    assert!(logo.contains(&format!("cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{LOGO_R}\"")), "the disc");
    assert!(logo.contains(&format!("stroke-width=\"{LOGO_RIM}\"")), "the gold edge");
}

#[test]
fn the_cap_of_light_has_the_numbers_of_its_rule_in_the_stylesheet_of_the_page() {
    let css = include_str!("../../templates/flora.css");
    let at = css.find("\n.fl-orb-gloss {").expect("the rule of the cap of light") + 1;
    let rule = &css[at..at + css[at..].find('}').unwrap()];
    let percent = |name: &str| -> i64 {
        let key = format!("    {name}: ");
        let from = rule.find(&key).unwrap_or_else(|| panic!("the rule has no `{name}`: {rule}")) + key.len();
        let value = &rule[from..from + rule[from..].find("%;").unwrap_or_else(|| panic!("`{name}` is no percent"))];
        value.parse().unwrap_or_else(|_| panic!("`{name}`: {value}"))
    };
    let of = |fraction: f64| (fraction * 100.0).round() as i64;
    let [side, top, height] = GLOSS_BOX;
    assert_eq!(percent("left"), of(side));
    assert_eq!(percent("right"), of(side));
    assert_eq!(percent("top"), of(top));
    assert_eq!(percent("height"), of(height));
    let [top_x, top_y, bottom_x, bottom_y] = GLOSS_ROUND;
    let radius = format!(
        "border-radius: {0}% {0}% {1}% {1}% / {2}% {2}% {3}% {3}%;",
        of(top_x),
        of(bottom_x),
        of(top_y),
        of(bottom_y)
    );
    assert!(rule.contains(&radius), "{radius} is not in {rule}");
}
