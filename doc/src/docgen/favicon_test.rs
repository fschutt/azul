use super::*;
use crate::docgen::{product_page, site_map::SiteMap};

fn map() -> SiteMap {
    apps::site_map()
}

fn accent_of(product: &str) -> String {
    map().product(product).unwrap_or_else(|| panic!("{product}")).accent.clone()
}

fn tones_of(product: &str) -> Tones {
    orb::accent_tones(&accent_of(product))
}

fn glow_for(product: &str) -> Rgb {
    glow_of(&accent_of(product))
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

/// The pixel under the point `p` of the icon (the units of the icon).
fn pixel(buf: &[u8], size: u32, p: (f64, f64)) -> [u8; 4] {
    let scale = f64::from(size) / LOGO_SIZE;
    rgba(buf, size, (p.0 * scale).floor() as u32, (p.1 * scale).floor() as u32)
}

/// The point of the icon where the point `s` of the logo in the stone lies.
fn on_stone(s: (f64, f64)) -> (f64, f64) {
    apply(&GROUP, apply(&stone_matrix(), s))
}

/// The pixel at `angle` degrees (12 o'clock is 0, clockwise) and `fraction` of the radius of the disc of the logo in the
/// stone, its gold edge included.
fn at(buf: &[u8], size: u32, angle: f64, fraction: f64) -> [u8; 4] {
    pixel(buf, size, on_stone(polar_at(angle, OUTER * fraction)))
}

/// The pixel of the socket at `angle` degrees and `radius` pixels of the page from its center.
fn in_socket(buf: &[u8], size: u32, angle: f64, radius: f64) -> [u8; 4] {
    pixel(buf, size, apply(&GROUP, polar_at(angle, px(radius))))
}

fn luma(p: [u8; 4]) -> f64 {
    0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2])
}

fn luma_of(c: Rgb) -> f64 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// The distance of two colors in the cube of red, green and blue.
fn gap(a: Rgb, b: Rgb) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// What no SVG of an icon holds: nothing a page could abuse, and no address but the namespace.
fn assert_clean(svg: &str, what: &str) {
    for absent in ["<text", "<script", "<image", "<style", "<foreignObject", "style=", "xlink:href", "@import", "data:"] {
        assert!(!svg.contains(absent), "{what}: `{absent}`");
    }
    assert_eq!(svg.matches("http").count(), 1, "{what}: only the namespace");
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 26.458 26.458\">"), "{what}");
    assert!(svg.trim_end().ends_with("</svg>"), "{what}");
    // every id once, and every reference finds one
    let mut defined: Vec<&str> = svg.split(" id=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    defined.sort_unstable();
    let count = defined.len();
    defined.dedup();
    assert_eq!(defined.len(), count, "{what}: an id twice");
    for reference in svg.split("url(").skip(1) {
        let id = reference.strip_prefix('#').unwrap_or_else(|| panic!("{what}: a reference that is no id: {reference}"));
        let id = &id[..id.find(')').unwrap()];
        assert!(defined.contains(&id), "{what}: `{id}` is not defined in {defined:?}");
    }
}

/// The positions of `needles` in `svg`, each one after the one before.
fn assert_in_order(svg: &str, needles: &[&str], what: &str) {
    let mut last = 0;
    for needle in needles {
        let found = svg[last..].find(needle).unwrap_or_else(|| panic!("{what}: no `{needle}` after the one before"));
        last += found + needle.len();
    }
}

/// The layers of the socket, from the shadow below it to the shadow of the stone, as each SVG writes them.
fn socket_layers() -> Vec<String> {
    vec![
        "fill=\"url(#shadow)\"".to_string(),
        "fill=\"url(#well)\"".to_string(),
        "fill=\"url(#recess)\"".to_string(),
        "fill=\"url(#bounce)\"".to_string(),
        format!("stroke=\"{WELL_BORDER}\""),
        "fill=\"url(#collar-cast)\"".to_string(),
        format!("fill=\"{}\"", hex_text(collar_wedge_color(0.0))),
        "fill=\"url(#stone-cast)\"".to_string(),
        format!("<g transform=\"{}\">", matrix_short(&stone_matrix())),
    ]
}

/// The layers in the stone over the face of the logo: the gold edge, the drop of the arrow, the arrow, the cap of light
/// and the glow.
fn stone_layers() -> Vec<&'static str> {
    vec![
        "stroke=\"url(#b)\"",
        "fill=\"#000\" fill-opacity=\"0.28\"",
        "fill=\"#fff\"/>",
        "fill=\"url(#gloss)\"",
        "fill=\"url(#glow)\"",
    ]
}

/// The shadow below the socket, the clear corners and nothing above it.
fn assert_shadow_and_corners(buf: &[u8], size: u32, what: &str) {
    let foot = apply(&GROUP, (LOGO_C, LOGO_SIZE)).1;
    let shade = pixel(buf, size, (LOGO_C, foot + 0.7));
    assert!(shade[3] > 0 && shade[3] < 255, "{what} {size}: the shadow has the alpha {}", shade[3]);
    assert!(shade[..3].iter().all(|v| *v < 70), "{what} {size}: the shadow is dark: {shade:?}");
    assert_eq!(rgba(buf, size, size / 2, 0)[3], 0, "{what} {size}: no shadow above the socket");
    for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
        assert_eq!(rgba(buf, size, x, y)[3], 0, "{what} {size}: the corner ({x}, {y}) is clear");
    }
}

/// The well, shaded at its top by its lip and lit at its foot by its far wall; the gold collar round the stone.
fn assert_well_and_collar(buf: &[u8], size: u32, what: &str) {
    let (top, foot) = (in_socket(buf, size, 0.0, 28.0), in_socket(buf, size, 180.0, 28.0));
    assert!(top[3] == 255 && foot[3] == 255, "{what} {size}: the well is solid");
    assert!(luma(top) + 40.0 < luma(foot), "{what} {size}: the top of the well {top:?}, its foot {foot:?}");
    assert!(luma(foot) > 220.0, "{what} {size}: the foot of the well is light: {foot:?}");
    // the well is a warm gray, no color of the product
    for p in [top, foot] {
        let (hi, lo) = (p[..3].iter().max().unwrap(), p[..3].iter().min().unwrap());
        assert!(hi - lo < 20, "{what} {size}: the well is gray: {p:?}");
    }
    for angle in (0..12).map(|i| f64::from(i) * 30.0) {
        let collar = in_socket(buf, size, angle, 24.0);
        assert!(i32::from(collar[0]) > i32::from(collar[2]) + 10, "{what} {size}: the collar is gold at {angle}: {collar:?}");
    }
}

// ---- the socket --------------------------------------------------------------------------------------

#[test]
fn the_socket_has_the_numbers_of_its_rules_in_the_stylesheet_of_the_page() {
    let css = include_str!("../../templates/flora.css");
    let rule = |name: &str| -> &str {
        let at = css.find(&format!("\n{name} {{")).unwrap_or_else(|| panic!("no rule {name}")) + 1;
        &css[at..at + css[at..].find('}').unwrap()]
    };
    assert!(rule(".fl-orb").contains(&format!("width: {SOCKET_PX}px;")));
    let well = rule(".fl-orb-well");
    assert!(well.contains("border: 1px solid var(--fl-bd3);") && WELL_BORDER_PX == 1.0, "{well}");
    assert!(well.contains(&format!("linear-gradient(180deg, var(--fl-pT) 0%, var(--fl-rT) {}%)", (WELL_FOOT_AT * 100.0).round())), "{well}");
    assert!(well.contains("box-shadow: 0 5px 12px rgba(48, 45, 38, 0.32);"), "{well}");
    assert_eq!(hex(SHADOW_COLOR), [48.0, 45.0, 38.0]);
    assert_eq!(SHADOW_STOPS[0].1, 0.32);
    // the tokens of the light page
    for (token, color) in [("--fl-pT", WELL_TOP), ("--fl-rT", WELL_FOOT), ("--fl-bd3", WELL_BORDER)] {
        let key = format!("{token}: ");
        let at = css.find(&key).unwrap_or_else(|| panic!("{token}")) + key.len();
        let value = css[at..].trim_start();
        assert!(value[..7].eq_ignore_ascii_case(color), "{token}: {}", &value[..7]);
    }
    assert!(css.contains("--fl-recess:   rgba(28, 26, 21, 0.55);") && RECESS_COLOR == "#1c1a15" && RECESS.alpha == 0.55);
    assert!(css.contains("--fl-bounce:   rgba(255, 255, 255, 0.9);") && BOUNCE_COLOR == "#ffffff" && BOUNCE.alpha == 0.9);
    // the three radial gradients: `ellipse W% H% at X% Y%, color 0%, transparent R%`
    let percent = |v: f64| (v * 100.0).round() as i64;
    let ellipse = |e: &Ellipse| {
        format!(
            "radial-gradient(ellipse {}% {}% at {}% {}%,",
            percent(e.size.0),
            percent(e.size.1),
            percent(e.at.0),
            percent(e.at.1)
        )
    };
    let reach = |e: &Ellipse| format!("0%, transparent {}%);", percent(e.reach));
    for (name, e) in [(".fl-orb-well-shadow", &RECESS), (".fl-orb-well-bounce", &BOUNCE), (".fl-orb-edge", &GLOW)] {
        let text = rule(name).split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(text.contains(&ellipse(e)) && text.contains(&reach(e)), "{name}: {text}");
    }
    assert!(rule(".fl-orb-edge").contains(&format!("var(--fl-glow) {}%, white)", percent(1.0 - GLOW_WHITE))));
    // the collar and the stone: their insets and the shadows they cast
    let collar = rule(".fl-orb-collar");
    assert!(collar.contains(&format!("inset: {COLLAR_INSET}px;")) && collar.contains(&format!("from {COLLAR_FROM}deg")), "{collar}");
    assert!(collar.contains("box-shadow: 0 1px 2px rgba(0, 0, 0, 0.4);"), "{collar}");
    let stops = collar.split_whitespace().collect::<Vec<_>>().join(" ");
    for (offset, color) in COLLAR_STOPS {
        assert!(stops.to_lowercase().contains(&format!("{color} {}%", percent(offset))), "{color} {offset}: {stops}");
    }
    let stone = rule(".fl-orb-stone");
    assert!(stone.contains(&format!("inset: {STONE_INSET}px;")) && stone.contains("0 1px 3px rgba(0, 0, 0, 0.45);"), "{stone}");
    for (cast, drop, blur, alpha) in [(&COLLAR_CAST, 1.0, 2.0, 0.4), (&STONE_CAST, 1.0, 3.0, 0.45)] {
        assert_eq!((cast.drop, cast.blur, cast.alpha), (drop, blur, alpha));
    }
    assert_eq!(COLLAR_CAST.radius, SOCKET_PX / 2.0 - COLLAR_INSET);
    assert_eq!(STONE_CAST.radius, SOCKET_PX / 2.0 - STONE_INSET);
}

#[test]
fn the_socket_fills_the_view_box_of_the_logo_and_the_stone_holds_the_logo() {
    assert!((px(SOCKET_PX) - LOGO_SIZE).abs() < 1e-9);
    assert!((collar_r() - px(25.0)).abs() < 1e-9 && (stone_r() - px(23.0)).abs() < 1e-9);
    // the stone matrix keeps the middle where it is and scales the view box of the logo into the stone
    let m = stone_matrix();
    let (x, y) = apply(&m, (LOGO_C, LOGO_C));
    assert!((x - LOGO_C).abs() < 1e-9 && (y - LOGO_C).abs() < 1e-9, "({x}, {y})");
    let (right, _) = apply(&m, (LOGO_SIZE, LOGO_C));
    assert!((right - LOGO_C - stone_r()).abs() < 1e-9, "{right}");
    // the collar of the page is a conic gradient; the wedges have the color of their middle
    assert_eq!(hex_text(collar_color(COLLAR_FROM)), COLLAR_STOPS[0].1);
    assert_eq!(hex_text(collar_color(COLLAR_FROM + 0.15 * 360.0)), COLLAR_STOPS[1].1);
    assert_eq!(collar_wedge_color(0.1), collar_wedge_color(4.9));
    assert_eq!(collar_wedge_color(2.5), collar_color(2.5));
    // the casts: full under the disc, half at its edge, nothing where the blur ends
    let (cx, cy, r) = COLLAR_CAST.circle();
    assert!((cy - cx - px(1.0)).abs() < 1e-9 && (r - px(27.0)).abs() < 1e-9);
    assert_eq!(COLLAR_CAST.alpha_at((cx, cy)), 0.4);
    assert!((COLLAR_CAST.alpha_at((cx + px(25.0), cy)) - 0.2).abs() < 1e-9);
    assert_eq!(COLLAR_CAST.alpha_at((cx + r, cy)), 0.0);
    // the ellipses of the page: the shade of the lip is strongest above the well, the light of the wall below it
    assert!(RECESS.alpha((LOGO_C, 0.0), LOGO_SIZE) > RECESS.alpha((LOGO_C, LOGO_C), LOGO_SIZE));
    assert_eq!(RECESS.alpha((LOGO_C, LOGO_SIZE), LOGO_SIZE), 0.0);
    assert!(BOUNCE.alpha((LOGO_C, LOGO_SIZE), LOGO_SIZE) > 0.3);
    assert_eq!(BOUNCE.alpha((LOGO_C, 0.0), LOGO_SIZE), 0.0);
    assert!(GLOW.alpha((LOGO_C, LOGO_SIZE * 0.97), LOGO_SIZE) > 0.5);
    assert_eq!(GLOW.alpha((LOGO_C, LOGO_C), LOGO_SIZE), 0.0);
}

#[test]
fn the_svg_gradient_of_an_ellipse_is_the_circle_of_its_width_squeezed_about_its_center() {
    let text = RECESS.gradient("recess", RECESS_COLOR, LOGO_SIZE);
    let (cx, cy, rx, ry) = RECESS.geometry(LOGO_SIZE);
    assert!(text.contains(&format!("cx=\"{}\" cy=\"{}\" r=\"{}\"", num4(cx), num4(cy), num4(rx))), "{text}");
    let k = ry / rx;
    assert!(text.contains(&format!("matrix(1 0 0 {} 0 {})", num4(k), num4(cy * (1.0 - k)))), "{text}");
    // the matrix keeps the center and takes the top of the circle to the top of the ellipse
    let m: Matrix = [1.0, 0.0, 0.0, k, 0.0, cy * (1.0 - k)];
    let (_, y) = apply(&m, (cx, cy));
    assert!((y - cy).abs() < 1e-9);
    let (_, top) = apply(&m, (cx, cy - rx));
    assert!((top - (cy - ry)).abs() < 1e-9);
    assert!(text.contains("stop-opacity=\"0.55\"") && text.contains("offset=\"0.62\""), "{text}");
}

#[test]
fn the_glow_is_the_glow_of_the_accent_with_white_in_it() {
    assert_eq!(hex_text(glow_of("blue")), hex_text(mix(hex("#7a93c6"), WHITE, 0.3)));
    for product in &map().products {
        let [r, g, b] = orb::token(orb::FLORA, &format!("{}-glow", product.accent)).unwrap();
        let glow = glow_of(&product.accent);
        assert_eq!(glow, mix([f64::from(r), f64::from(g), f64::from(b)], WHITE, GLOW_WHITE), "{}", product.id);
        let svg = svg(&orb::accent_tones(&product.accent), glow);
        assert!(svg.contains(&format!("<radialGradient id=\"glow\"")) && svg.contains(&hex_text(glow)), "{}", product.id);
    }
}

// ---- the drawing of a product -----------------------------------------------------------------------

#[test]
fn the_svg_is_the_orb_in_its_socket_in_the_tones_of_the_product() {
    for product in &map().products {
        let tones = orb::accent_tones(&product.accent);
        let svg = svg(&tones, glow_of(&product.accent));
        assert!(svg.contains(&format!("stop-color=\"{}\"", tones.hi)), "{}", product.id);
        assert!(svg.contains(&format!("stop-color=\"{}\"", tones.lo)), "{}", product.id);
        assert_clean(&svg, &product.id);
        assert!(!svg.contains("filter") && !svg.contains("mask"), "{}: no filter and no mask", product.id);
        let mut order = socket_layers();
        order.push("fill=\"url(#a)\"".to_string());
        order.extend(stone_layers().iter().map(|s| s.to_string()));
        let order: Vec<&str> = order.iter().map(String::as_str).collect();
        assert_in_order(&svg, &order, &product.id);
        // the circles: the shadow, the well, its shade, its light, its border, the two casts, the disc, the gold edge
        // and the glow. The paths: the wedges of the collar, the drop of the arrow, the arrow and the cap of light.
        assert_eq!(svg.matches("<circle").count(), 10, "{}", product.id);
        assert_eq!(svg.matches("<path").count(), COLLAR_WEDGES as usize + 3, "{}", product.id);
        assert_eq!(svg.matches(ARROW_PATH).count(), 2, "{}", product.id);
        assert!(svg.len() < 16_000, "{}: {} bytes", product.id, svg.len());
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
    let drawn = svg(&tones_of("ci"), glow_for("ci"));
    for needle in [
        "cx=\"13.229\" cy=\"13.229\" r=\"12.434\"",
        "matrix(1.9882 1.4077 -1.6338 2.3076 3.6338 -19.845)",
        "matrix(1.2604 0 0 1.2604 -3.4443 -3.4443)",
        ARROW_PATH,
    ] {
        assert!(drawn.contains(needle), "the icon has no `{needle}`");
    }
    // the gold edge is the outer half of the stroke of the logo
    assert!(drawn.contains(&format!("r=\"{}\" fill=\"none\" stroke=\"url(#b)\" stroke-width=\"0.59\"", num(LOGO_R + LOGO_RIM / 4.0))));
}

#[test]
fn the_derived_numbers_agree_with_the_ones_they_come_from() {
    assert!((OUTER - (LOGO_R + LOGO_RIM / 2.0)).abs() < 1e-9, "{OUTER}");
    // the group is a scale about the center of the logo and a move up by 0.5 units
    assert!(GROUP[0] == GROUP[3] && GROUP[1] == 0.0 && GROUP[2] == 0.0, "{GROUP:?}");
    let (x, y) = apply(&GROUP, (LOGO_C, LOGO_C));
    assert!((x - LOGO_C).abs() < 1e-9 && (y - (LOGO_C - 0.5)).abs() < 1e-9, "({x}, {y})");
    // the socket stays inside the icon, and there is room below it for the shadow
    let (_, top) = apply(&GROUP, (LOGO_C, 0.0));
    let (_, bottom) = apply(&GROUP, (LOGO_C, LOGO_SIZE));
    assert!(top > 0.5 && LOGO_SIZE - bottom > 1.5, "top {top}, bottom {bottom}");
    // the shadow circle lies inside the icon and lower than the socket
    let [sx, sy, sr] = SHADOW;
    assert!(sx - sr >= 0.0 && sx + sr <= LOGO_SIZE && sy - sr >= 0.0 && sy + sr <= LOGO_SIZE, "{SHADOW:?}");
    assert!(sy > y, "the shadow lies lower than the socket");
    // the page's numbers: the gloss is white at 0.62 at the top, 0.22 at the middle and 0.03 at the foot
    assert_eq!(ramp(&GLOSS_STOPS, 0.0), 0.62);
    assert!((ramp(&GLOSS_STOPS, 0.52) - 0.22).abs() < 1e-12);
    assert!((ramp(&GLOSS_STOPS, 1.0) - 0.03).abs() < 1e-12);
}

#[test]
fn the_gloss_is_the_cap_of_the_page_on_the_stone() {
    // the box of the page: the sides 11 % in, the top 4 % down, the height 46 % of the stone
    let (w, top, h) = gloss_box();
    assert!((w - LOGO_SIZE * 0.78).abs() < 1e-9, "{w}");
    assert!((h - LOGO_SIZE * 0.46).abs() < 1e-9, "{h}");
    assert!((top - LOGO_SIZE * 0.04).abs() < 1e-9, "{top}");
    // a grid over the stone: the cap stays inside it, never exceeds its top opacity, covers a good part of it and lies
    // at the top, in the middle
    let (mut lit, mut sum_x, mut sum_y) = (0, 0.0, 0.0);
    for iy in 0..120 {
        for ix in 0..120 {
            let q = (f64::from(ix) * 0.22, f64::from(iy) * 0.22);
            let a = gloss_alpha(q);
            assert!((0.0..=0.62).contains(&a), "{q:?}: {a}");
            if a > 0.0 {
                assert!(dist(q, (LOGO_C, LOGO_C)) < LOGO_C, "{q:?} is outside the stone");
                lit += 1;
                sum_x += q.0 - LOGO_C;
                sum_y += q.1 - LOGO_C;
            }
        }
    }
    assert!(lit > 3000, "{lit} cells of the grid are lit");
    assert!(sum_y < 0.0 && sum_x.abs() < f64::from(lit) * 0.1, "the cap is at the top, in the middle: {sum_x}, {sum_y}");
    assert!(gloss_alpha(polar_at(0.0, 9.0)) > 0.3);
    assert_eq!(gloss_alpha(polar_at(180.0, 3.0)), 0.0);
    assert_eq!(gloss_alpha(polar_at(90.0, 12.0)), 0.0);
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
fn the_png_of_a_product_is_its_orb_in_the_socket() {
    for size in SIZES {
        let buf = decode(&png(&tones_of("storage"), glow_for("storage"), size).unwrap(), size);
        let side = at(&buf, size, 270.0, 0.6);
        assert_eq!(side[3], 255, "{size}: the disc is solid");
        assert!(side[0] > side[2], "{size}: the Storage Server is pink, not blue: {side:?}");
        let white = buf.chunks(4).filter(|p| p[0] > 245 && p[1] > 245 && p[2] > 245 && p[3] == 255).count();
        assert!(white > (size * size / 60) as usize, "{size}: the arrow is white, {white} pixels");
        assert_shadow_and_corners(&buf, size, "storage");
    }
    let buf = decode(&png(&tones_of("ci"), glow_for("ci"), 180).unwrap(), 180);
    assert_well_and_collar(&buf, 180, "ci");
}

#[test]
fn the_orb_of_a_product_has_the_cap_of_light_at_its_top_and_the_glow_at_its_foot() {
    for product in map().products.iter().map(|p| p.id.clone()) {
        let tones = tones_of(&product);
        let hi_luma = luma_of(hex(&tones.hi));
        let buf = decode(&png(&tones, glow_for(&product), 180).unwrap(), 180);
        let (top, foot) = (luma(at(&buf, 180, 0.0, 0.75)), luma(at(&buf, 180, 180.0, 0.75)));
        assert!(top > foot + 30.0, "{product}: top {top}, foot {foot}");
        assert!(top > hi_luma + 20.0, "{product}: top {top}, the tone of the disc {hi_luma}");
        // the glow: the foot of the stone with it is lighter than the same point with a black glow
        let (lit, dark) = (Scene::product(&tones, glow_for(&product)), Scene::product(&tones, BLACK));
        let foot = on_stone(polar_at(180.0, OUTER * 0.85));
        let (with, without) = (lit.sample(foot).0, dark.sample(foot).0);
        assert!(luma_of(with) > luma_of(without) + 30.0, "{product}: {with:?} against {without:?}");
        // and it is gone at the top
        let head = on_stone(polar_at(0.0, OUTER * 0.85));
        assert_eq!(lit.sample(head).0, dark.sample(head).0, "{product}");
    }
}

#[test]
fn a_png_is_small() {
    for (what, small, big) in [
        ("ci", png(&tones_of("ci"), glow_for("ci"), 32).unwrap(), png(&tones_of("ci"), glow_for("ci"), 180).unwrap()),
        ("blog", blog_png(32).unwrap(), blog_png(180).unwrap()),
    ] {
        assert!(small.len() < 8_000, "{what}: {} bytes", small.len());
        assert!(big.len() < 90_000, "{what}: {} bytes", big.len());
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
    assert_eq!(ico().unwrap(), ico().unwrap());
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

#[test]
fn favicon_ico_holds_the_orb_of_the_logo_in_its_socket_at_16_32_and_48_pixels() {
    let ico = ico().unwrap();
    let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let long = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    assert_eq!((word(0), word(2), word(4)), (0, 1, ICO_SIZES.len() as u16), "the header of an icon");
    let mut end = 6 + 16 * ICO_SIZES.len();
    for (i, size) in ICO_SIZES.iter().enumerate() {
        let entry = 6 + 16 * i;
        assert_eq!((u32::from(ico[entry]), u32::from(ico[entry + 1])), (*size, *size), "{size}");
        assert_eq!((ico[entry + 2], ico[entry + 3], word(entry + 4), word(entry + 6)), (0, 0, 1, 32), "{size}");
        let (length, offset) = (long(entry + 8), long(entry + 12));
        assert_eq!(offset, end, "{size}: the images follow each other");
        end += length;
        let buf = decode(&ico[offset..offset + length], *size);
        assert_eq!(rgba(&buf, *size, 0, 0)[3], 0, "{size}: the corner is clear");
        let middle = at(&buf, *size, 0.0, 0.0);
        assert!(middle[3] == 255 && middle[..3].iter().all(|v| *v >= 230), "{size}: the arrow is white: {middle:?}");
        let side = at(&buf, *size, 270.0, 0.6);
        assert!(side[2] > side[0] + 60, "{size}: the disc is the blue of the logo: {side:?}");
    }
    assert_eq!(end, ico.len());
    let buf = decode(&ico[long(6 + 16 * 2 + 12)..], 48);
    assert_shadow_and_corners(&buf, 48, "favicon.ico");
}

// ---- the orb of the blog -------------------------------------------------------------------------------

#[test]
fn the_numbers_are_formatted_short() {
    for (v, text) in [(13.229, "13.23"), (0.0, "0"), (10.0, "10"), (0.42, "0.42"), (1.0, "1"), (5.6, "5.6"), (100.0, "100")] {
        assert_eq!(num(v), text, "{v}");
    }
}

/// The colors of the year, strong: Advent violet, Ordinary Time green, Lent purple, the Triduum black, Pentecost red.
static YEAR: [&str; 5] = ["#7a1fd6", "#0b8a2b", "#9b1b9b", "#000000", "#e01010"];

/// The gold of the white seasons: the light gold of the buttons of the site (`--fl-gold-t` in `flora.css`).
static GOLD: &str = "#dcc17c";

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
    let colors: Vec<&str> = CYCLE.iter().map(|(_, _, c)| *c).collect();
    let [advent, green, lent, triduum, pentecost] = YEAR;
    assert_eq!(colors, [advent, GOLD, green, lent, triduum, GOLD, pentecost, green]);
    let arcs: Vec<(f64, f64)> = CYCLE.iter().map(|(from, to, _)| (*from, *to)).collect();
    assert_eq!(
        arcs,
        [(0.0, 25.0), (25.0, 43.0), (43.0, 97.0), (97.0, 136.0), (136.0, 144.0), (144.0, 194.0), (194.0, 201.0), (201.0, 360.0)]
    );
}

#[test]
fn the_white_seasons_are_gold_and_no_wedge_is_white() {
    let colors: Vec<&str> = CYCLE.iter().map(|(_, _, c)| *c).collect();
    assert_eq!(colors.iter().filter(|c| **c == GOLD).count(), 2, "Christmas and Easter: {colors:?}");
    assert!(!colors.iter().any(|c| c.eq_ignore_ascii_case("#ffffff") || c.eq_ignore_ascii_case("#fff")), "{colors:?}");
    assert!(include_str!("../../templates/flora.css").to_lowercase().contains(&format!("--fl-gold-t:  {GOLD}")));
    let [r, g, b] = hex(GOLD);
    assert!(r > g && g > b && r > 200.0 && b < 140.0, "{r} {g} {b}");
    for color in YEAR {
        assert!(colors.contains(&color), "no wedge in {color}");
    }
}

#[test]
fn the_icon_lifts_the_colors_of_the_year_and_keeps_black() {
    let (nav, icon) = (Cycle::new(NAV.lift), Cycle::new(ICON.lift));
    for ((_, _, strong), (_, _, light)) in nav.wedges.iter().zip(&icon.wedges) {
        if *strong == BLACK {
            assert_eq!(*light, BLACK, "the Triduum stays black");
        } else {
            assert_eq!(*light, mix(*strong, WHITE, 0.3));
            assert!(luma_of(*light) > luma_of(*strong));
        }
    }
    assert_eq!(nav.wedges.iter().map(|w| w.2).collect::<Vec<_>>(), CYCLE.iter().map(|c| hex(c.2)).collect::<Vec<_>>());
}

#[test]
fn the_spin_blur_is_the_sharp_wheel_and_copies_that_trail_clockwise() {
    let turns = spin_offsets();
    assert_eq!(turns.len(), SPIN_COPIES);
    assert_eq!(turns[0], 0.0, "the sharp wheel is the first and has no turn");
    assert!(turns.iter().all(|t| *t >= 0.0), "{turns:?}");
    assert!(turns.windows(2).all(|w| w[1] > w[0]), "{turns:?}");
    let steps: Vec<f64> = turns.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.iter().all(|s| (*s - SPIN_STEP).abs() < 1e-9), "{steps:?}");
    let widest = turns[turns.len() - 1];
    assert!((50.0..=70.0).contains(&widest), "{widest}");
    assert!(SPIN_STEP <= 3.0 && SPIN_COPIES >= 24);
    assert_eq!(num4(1.0 / 3.0), "0.3333");
    assert_eq!(num4(0.5), "0.5");
    assert_eq!(num4(1.0 / 30.0), "0.0333");
}

/// The largest step of the color of the spun wheel between two directions one degree apart.
fn largest_step(cycle: &Cycle) -> f64 {
    (0..360)
        .map(|i| gap(cycle.wedge_color(f64::from(i)), cycle.wedge_color(f64::from((i + 1) % 360))))
        .fold(0.0, f64::max)
}

#[test]
fn the_blur_leaves_no_edge_between_two_wedges() {
    let cycle = Cycle::new(0.0);
    // a hard edge of the wheel is the whole jump between two wedges; the spun wheel steps by a fraction of it
    let sharp = (0..360)
        .map(|i| gap(cycle.sharp_color(f64::from(i) + 0.5), cycle.sharp_color(f64::from(i) + 1.5)))
        .fold(0.0, f64::max);
    assert!(sharp > 300.0, "{sharp}");
    let spun = largest_step(&cycle);
    assert!(spun <= sharp / 12.0, "the wheel steps by {spun}");
}

#[test]
fn every_border_of_two_wedges_is_a_ramp_at_least_30_degrees_wide_and_it_trails_clockwise() {
    let two = Cycle { wedges: vec![(0.0, 180.0, [0.0; 3]), (180.0, 360.0, [255.0; 3])] };
    let red = |angle: f64| two.wedge_color(angle)[0];
    let width = |border: f64| {
        let at = |level: f64| (0..400).map(|i| border + f64::from(i) * 0.5).find(|a| (red(*a) - red(border - 1.0)).abs() >= level * 255.0);
        at(0.9).unwrap() - at(0.1).unwrap()
    };
    assert!(width(180.0) >= 30.0, "{}", width(180.0));
    assert!(width(0.0) >= 30.0, "{}", width(0.0));
    for i in 1..=30 {
        assert_eq!(red(180.0 - f64::from(i)), 0.0, "{i} degrees before the border");
    }
    let widest = *spin_offsets().last().unwrap();
    assert_eq!(red(180.0 + widest), 255.0);
    assert!(red(180.0 + widest - 1.0) < 255.0);
    let cycle = Cycle::new(0.0);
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
fn the_narrow_wedges_are_a_tint() {
    let cycle = Cycle::new(0.0);
    // the Triduum (8 degrees) and Pentecost (7 degrees) are a trace in the wheel: where they are strongest they are
    // 4 of the 30 copies, never more than 15 percent
    let share = |color: Rgb, from: i32, to: i32| {
        (from..to)
            .map(|a| spin_offsets().iter().filter(|t| cycle.sharp_color(f64::from(a) - **t) == color).count() as f64 / SPIN_COPIES as f64)
            .fold(0.0, f64::max)
    };
    let (black, red) = (share(hex("#000000"), 130, 220), share(hex("#e01010"), 190, 270));
    assert!(black > 0.1 && black <= 0.15, "{black}");
    assert!(red > 0.1 && red <= 0.15, "{red}");
}

#[test]
fn the_png_has_the_same_wheel_as_the_svg() {
    // the SVG draws the copies with the opacity 1/(k+1), one over the other. Composed that way, the colors of a point are
    // the mean the PNG takes.
    let cycle = Cycle::new(ICON.lift);
    for angle in [3.0, 40.0, 96.0, 140.0, 197.0, 230.0, 359.0] {
        let mut shown = cycle.sharp_color(angle - spin_offsets()[0]);
        for (k, turn) in spin_offsets().iter().enumerate().skip(1) {
            shown = mix(shown, cycle.sharp_color(angle - turn), 1.0 / (k as f64 + 1.0));
        }
        let mean = cycle.wedge_color(angle);
        assert!((0..3).all(|i| (shown[i] - mean[i]).abs() < 1e-9), "{angle}: {shown:?} against {mean:?}");
    }
}

// ---- the swirl -----------------------------------------------------------------------------------------

#[test]
fn six_streaks_curl_clockwise_from_the_band_of_the_year_into_the_blue() {
    let pieces = streak_pieces();
    assert_eq!(pieces.len(), STREAKS.len() * 3 * STREAK_STEPS);
    let radius = |p: (f64, f64)| dist(p, (LOGO_C, LOGO_C));
    for (n, streak) in pieces.chunks(STREAK_STEPS).enumerate() {
        let kind = &STREAKS[n / 3];
        // it starts out in the band, past the edge of the blue, and ends at its inner radius
        assert!((radius(streak[0].0) - STREAK_START).abs() < 1e-9 && STREAK_START > SWIRL_EDGE, "{n}");
        assert!((radius(streak[STREAK_STEPS - 1].1) - kind.inner).abs() < 1e-9, "{n}");
        // the pieces join, go inwards, turn clockwise and get thinner
        for pair in streak.windows(2) {
            assert_eq!(pair[0].1, pair[1].0, "{n}: the pieces join");
            assert!(radius(pair[1].1) < radius(pair[1].0), "{n}: inwards");
            assert!(pair[1].2 < pair[0].2, "{n}: thinner");
        }
        let turn = (angle_of(streak[STREAK_STEPS - 1].1) - angle_of(streak[0].0)).rem_euclid(360.0);
        assert!((turn - kind.bend).abs() < 1e-6, "{n}: it turns {turn} degrees clockwise");
        assert_eq!(streak[0].2, kind.wide);
    }
    // three of each kind, 120 degrees apart; the short ones lie between the long ones
    let starts: Vec<f64> = pieces.chunks(STREAK_STEPS).map(|s| angle_of(s[0].0).round()).collect();
    assert_eq!(starts, [0.0, 120.0, 240.0, 60.0, 180.0, 300.0]);
    assert!(STREAKS[0].inner < STREAKS[1].inner && STREAKS[0].bend > STREAKS[1].bend && STREAKS[0].wide > STREAKS[1].wide);
}

#[test]
fn the_blue_covers_the_middle_fades_at_its_edge_and_opens_along_the_streaks() {
    let pieces = streak_pieces();
    let weight = |p: (f64, f64)| swirl_weight(&pieces, p);
    assert!(weight((LOGO_C, LOGO_C)) > 0.99, "the middle is blue: {}", weight((LOGO_C, LOGO_C)));
    // the edge of the blue is blurred: half way at the edge of the disc of the blue, little in the band of the year
    for angle in [30.0, 90.0, 150.0, 210.0, 270.0, 330.0] {
        let band = weight(polar_at(angle, SWIRL_EDGE + SWIRL_BLUR));
        assert!(band < 0.2, "{angle}: {band}");
        assert_eq!(weight(polar_at(angle, SWIRL_EDGE + 6.5 * SWIRL_BLUR)), 0.0);
    }
    // on a streak, a quarter of its way in, the wheel shows
    for streak in pieces.chunks(STREAK_STEPS) {
        let on = streak[STREAK_STEPS / 4].0;
        assert!(weight(on) < 0.15, "{on:?}: {}", weight(on));
    }
    // the curve of the weight is the normal curve of the blur within a hundredth
    for d in [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0] {
        let normal = 0.5 * (1.0 - erf(d / (SWIRL_BLUR * std::f64::consts::SQRT_2)));
        let logistic = 1.0 / (1.0 + (1.702 * d / SWIRL_BLUR).exp());
        assert!((normal - logistic).abs() < 0.01, "{d}: {normal} against {logistic}");
    }
}

/// The error function, by the series of Abramowitz and Stegun 7.1.26 (within 1.5e-7).
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    y.copysign(x)
}

#[test]
fn the_nav_strip_turns_the_streaks_and_the_icon_is_a_still_of_it() {
    let nav = wheel_defs();
    let icon = blog_svg();
    assert!(nav.contains("<g class=\"fl-orb-swirl\">"), "the streaks of the nav strip turn");
    assert!(!icon.contains("fl-orb-swirl") && !icon.contains("class="), "the icon is still");
    for id in ["id=\"blue\"", "id=\"wheel\"", "id=\"swirl\"", "id=\"soft\""] {
        assert!(nav.contains(id) && icon.contains(id), "{id}");
    }
    assert!(nav.contains(&format!("<feGaussianBlur stdDeviation=\"{SWIRL_BLUR}\"/>")));
    // the blue of the nav strip is lit like the logo; the icon has the two stops of the logo
    for (_, color) in NAV_BLUE {
        assert!(nav.contains(color) && !icon.contains(color), "{color}");
    }
    for (_, color) in ICON_BLUE {
        assert!(icon.contains(color), "{color}");
    }
    // the colors of the year: as they are in the nav strip, lifted in the icon, the gold of the site in both
    for color in YEAR.iter().filter(|c| **c != "#000000") {
        assert!(nav.contains(&format!("fill=\"{color}\"")), "{color}");
        assert!(!icon.contains(&format!("fill=\"{color}\"")), "{color}");
        assert!(icon.contains(&format!("fill=\"{}\"", hex_text(lighter(hex(color), ICON.lift)))), "{color}");
    }
    assert!(icon.contains("fill=\"#000000\""), "the Triduum");
    assert!(nav.contains(&format!("fill=\"{GOLD}\"")));
    // the disc: the wheel and its copies, the blue through the swirl, then the gold edge
    let disc = wheel_disc();
    assert_in_order(
        &disc,
        &["<use href=\"#wheel\"/>", "rotate(58 13.229 13.229)", "fill=\"url(#blue)\" mask=\"url(#swirl)\"", "stroke=\"url(#b)\""],
        "the disc",
    );
    assert_eq!(disc.matches("<use ").count(), SPIN_COPIES);
}

#[test]
fn the_stylesheet_turns_the_streaks_once_in_a_long_while_and_not_for_reduced_motion() {
    let css = include_str!("../../templates/flora.css");
    assert!(css.contains("    --fl-orb-turn:  90s;"));
    let at = css.find("\n.fl-orb-swirl {").expect("the rule of the swirl") + 1;
    let rule = &css[at..at + css[at..].find('}').unwrap()];
    for line in ["transform-box: view-box;", "transform-origin: 50% 50%;", "animation: fl-orb-swirl var(--fl-orb-turn) linear infinite;"] {
        assert!(rule.contains(line), "{line}: {rule}");
    }
    assert!(css.contains("@keyframes fl-orb-swirl {\n    to { transform: rotate(360deg); }\n}"));
    let reduced = &css[at..];
    let block = &reduced[reduced.find("@media (prefers-reduced-motion: reduce) {").unwrap()..];
    assert!(block[..block.find("\n}").unwrap()].contains(".fl-orb-swirl { animation: none; }"));
}

#[test]
fn the_blog_svg_is_the_socket_with_the_wheel_the_blue_through_the_swirl_and_the_arrow() {
    let svg = blog_svg();
    assert_clean(&svg, "blog");
    let mut order = socket_layers();
    order.push("<use href=\"#wheel\"/>".to_string());
    order.push("fill=\"url(#blue)\" mask=\"url(#swirl)\"".to_string());
    order.extend(stone_layers().iter().map(|s| s.to_string()));
    let order: Vec<&str> = order.iter().map(String::as_str).collect();
    assert_in_order(&svg, &order, "blog");
    // the only `href` is the one of a `<use>` of the wheel in this file, as a fragment
    let hrefs: Vec<&str> = svg.split("href=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(hrefs.len(), SPIN_COPIES);
    assert!(hrefs.iter().all(|h| *h == "#wheel"), "{hrefs:?}");
    assert!(!svg.contains("rotate(-"), "a copy is turned the other way");
    // the circles: those of a product without the disc of the logo, the disc of the wheel, the white of the swirl and
    // the blue. The paths: the collar, the wedges of the wheel after its disc, the pieces of the streaks, the drop of
    // the arrow, the arrow and the cap of light.
    assert_eq!(svg.matches("<circle").count(), 12);
    assert_eq!(svg.matches("<path").count(), COLLAR_WEDGES as usize + CYCLE.len() - 1 + streak_pieces().len() + 3);
    assert_eq!(svg.matches("<g id=\"wheel\">").count(), 1, "the wheel is drawn once");
    assert!(svg.len() < 28_000, "{} bytes", svg.len());
}

#[test]
fn the_blog_png_is_blue_in_the_middle_with_the_year_in_the_band_and_the_streaks() {
    let size = 180;
    let buf = decode(&blog_png(size).unwrap(), size);
    let middle = at(&buf, size, 0.0, 0.0);
    assert!(middle[3] == 255 && middle[..3].iter().all(|v| *v >= 245), "the arrow is white: {middle:?}");
    for (angle, fraction) in [(180.0, 0.2), (300.0, 0.4), (60.0, 0.4)] {
        let blue = at(&buf, size, angle, fraction);
        assert!(blue[2] > blue[0] + 60 && blue[2] > blue[1] + 30, "{angle} {fraction}: {blue:?}");
    }
    // the band has the green of Ordinary Time
    let green = at(&buf, size, 290.0, 0.93);
    assert!(green[1] > green[0] + 40 && green[1] > green[2] + 20, "{green:?}");
    // on a streak the face of the logo is the wheel, far from the blue under it
    let scene = Scene::blog();
    for streak in streak_pieces().chunks(STREAK_STEPS) {
        let s = streak[STREAK_STEPS / 4].0;
        let face = scene.face_color(s).unwrap();
        let blue = color_ramp(ICON.blue, scene.disc_t(s));
        assert!(gap(face, blue) > 60.0, "{s:?}: {face:?} against the blue {blue:?}");
    }
    // the cap of light at the top, the glow at the foot
    let (top, foot) = (luma(at(&buf, size, 0.0, 0.75)), luma(at(&buf, size, 180.0, 0.75)));
    assert!(top > foot + 40.0, "top {top}, foot {foot}");
    assert_shadow_and_corners(&buf, size, "blog");
    assert_well_and_collar(&buf, size, "blog");
}

#[test]
fn the_blog_png_at_the_size_of_a_tab_has_the_same_look() {
    let size = 32;
    let buf = decode(&blog_png(size).unwrap(), size);
    let middle = at(&buf, size, 0.0, 0.0);
    assert!(middle[3] == 255 && middle[..3].iter().all(|v| *v >= 230), "{middle:?}");
    let blue = at(&buf, size, 180.0, 0.25);
    assert!(blue[2] > blue[0] + 60, "{blue:?}");
    assert_shadow_and_corners(&buf, size, "blog");
}

#[test]
fn the_arrow_of_the_blog_png_is_white_and_its_drop_is_the_arrow_moved_down_in_black() {
    let scene = Scene::blog();
    let polygon = arrow_polygon(&ARROW_OUTER);
    let inside_arrow = (12.8, 12.0);
    assert!(inside(&polygon, inside_arrow));
    assert_eq!(scene.face_color(inside_arrow), Some(WHITE));
    // under the left leg, the drop lies on the disc: the same point without the drop is 28 percent lighter
    let under_leg = (7.5, 19.7);
    let dropped = arrow_polygon(&arrow_drop_matrix());
    assert!(!inside(&polygon, under_leg) && inside(&dropped, under_leg));
    let mut plain = Scene::blog();
    plain.dropped = vec![(0.0, 0.0), (0.1, 0.0), (0.0, 0.1)];
    let (with, without) = (scene.face_color(under_leg).unwrap(), plain.face_color(under_leg).unwrap());
    for i in 0..3 {
        assert!((with[i] - without[i] * (1.0 - ARROW_DROP_ALPHA)).abs() < 1e-9, "{with:?} against {without:?}");
    }
    for (a, b) in polygon.iter().zip(&dropped) {
        assert!((a.0 - b.0).abs() < 1e-9 && ((b.1 - a.1) - ARROW_DROP).abs() < 1e-9, "{a:?} {b:?}");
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
