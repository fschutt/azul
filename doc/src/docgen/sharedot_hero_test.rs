use super::*;

/// The picture as the approved generator drew it.
static FIXTURE: &str = include_str!("../../sharedot_hero_inline.svg");

/// The words of the picture, one `<text>` element each.
static WORDS: [&str; 11] =
    ["Developer", "Wordpress.sdt", "Admin", "Workspace", "Storage Mesh", "encrypted", "Sync", "Sync", "via link", "Proxy", "Users"];

fn texts(svg: &str) -> Vec<String> {
    svg.split("<text ")
        .skip(1)
        .map(|t| {
            let from = t.find('>').unwrap() + 1;
            t[from..t.find("</text>").unwrap()].to_string()
        })
        .collect()
}

fn attr_values(svg: &str, attr: &str) -> Vec<String> {
    let key = format!(" {attr}=\"");
    svg.split(&key).skip(1).map(|rest| rest[..rest.find('"').unwrap()].to_string()).collect()
}

/// The port draws the same file as the generator, byte for byte. The fixture is the output of the
/// approved generator, so a change of the drawing is a change of the fixture too.
#[test]
fn the_picture_is_the_approved_one_byte_for_byte() {
    let svg = svg();
    assert_eq!(svg.len(), FIXTURE.len(), "{} bytes against {}", svg.len(), FIXTURE.len());
    let at = svg.bytes().zip(FIXTURE.bytes()).position(|(a, b)| a != b);
    assert!(at.is_none(), "the first byte that differs is {at:?}: {}", &svg[at.unwrap_or(0).saturating_sub(40)..(at.unwrap_or(0) + 40).min(svg.len())]);
    assert_eq!(sharedot_hero_svg_of_the_page(), svg, "the page takes this picture");
}

fn sharedot_hero_svg_of_the_page() -> String {
    super::super::product_page::sharedot_hero_svg()
}

#[test]
fn two_builds_give_the_same_bytes_and_the_picture_is_small() {
    assert_eq!(svg(), svg());
    assert!(svg().len() < 12 * 1024, "{} bytes", svg().len());
    assert!(svg().ends_with("</svg>\n"));
}

#[test]
fn the_seed_is_fnv_1a_over_the_name_and_the_numbers_are_xorshift32() {
    // the published test values of FNV-1a, 32 bit
    assert_eq!(seed_of(""), 0x811C_9DC5);
    assert_eq!(seed_of("a"), 0xE40C_292C);
    assert_eq!(seed_of("foobar"), 0xBF9C_F968);
    let mut a = Rng::new("arrow:publish");
    let mut b = Rng::new("arrow:publish");
    for _ in 0..50 {
        assert_eq!(a.u(), b.u());
    }
    assert_ne!(Rng::new("arrow:publish").u(), Rng::new("arrow:serve").u(), "every element has its own numbers");
    let mut r = Rng::new("person:developer");
    for _ in 0..1000 {
        let f = r.f();
        assert!((0.0..1.0).contains(&f), "{f}");
        let v = r.r(-0.55, 0.55);
        assert!((-0.55..0.55).contains(&v), "{v}");
    }
    let knots = Rng::new("ring:store").knots(6);
    assert_eq!(knots.len(), 6);
    assert!(knots.iter().all(|k| (-1.0..1.0).contains(k)), "{knots:?}");
    // smooth noise is the knot at a knot, and stays between the knots
    let k = [-1.0, 0.5, 1.0];
    assert_eq!(vnoise(&k, 0.0), -1.0);
    assert_eq!(vnoise(&k, 0.5), 0.5);
    assert_eq!(vnoise(&k, 1.0), 1.0);
    let between = vnoise(&k, 0.25);
    assert!(between > -1.0 && between < 0.5, "{between}");
}

#[test]
fn numbers_are_written_as_whole_tenths_in_the_shortest_form() {
    assert_eq!(tenths(0.05), 1, "half away from zero");
    assert_eq!(tenths(-0.05), -1);
    assert_eq!(tenths(12.34), 123);
    assert_eq!(tenths(-12.36), -124);
    assert_eq!(tenths(0.0), 0);
    assert_eq!([num(15), num(-4), num(30), num(0), num(-10), num(7), num(105), num(-123)], ["1.5", "-.4", "3", "0", "-1", ".7", "10.5", "-12.3"]);
    assert_eq!([n(58.0), n(208.9), n(-0.04), n(12.34), n(0.0)], ["58", "208.9", "0", "12.3", "0"]);
}

#[test]
fn a_path_is_relative_and_leaves_out_what_the_reader_can_see() {
    let mut p = Path::new();
    p.move_to((10.0, 20.0));
    p.line_to((11.5, 20.0));
    p.line_to((11.5, 18.0));
    p.quad((12.0, 17.0), (13.0, 17.0));
    p.quad((14.0, 17.0), (15.0, 18.0));
    p.close();
    assert_eq!(p.text(), "M10 20l1.5 0 0-2q.5-1 1.5-1 1 0 2 1z");
    // a number that starts with a point after a number that has one needs no space: ".5.5" is two numbers
    let mut q = Path::new();
    q.move_to((0.0, 0.0));
    q.line_to((0.5, 0.5));
    assert_eq!(q.text(), "M0 0l.5.5");
}

/// Real text, in the words of the picture and no others: the alt text is the title of the picture.
#[test]
fn the_text_is_real_text_in_the_words_of_the_picture_and_the_title_says_the_story() {
    let svg = svg();
    let mut found = texts(&svg);
    found.sort();
    let mut want: Vec<String> = WORDS.iter().map(|w| w.to_string()).collect();
    want.sort();
    assert_eq!(found, want);
    let alt = crate::l10n::plain_html(ALT_KEY, &[], &[]);
    assert!(svg.contains(&format!("viewBox=\"0 0 {VIEW_W} {VIEW_H}\" role=\"img\" aria-label=\"{alt}\"><title>{alt}</title>")), "{svg}");
    assert!(alt.split_whitespace().count() <= 45);
    assert!(svg.starts_with("<svg class=\"pages-hero-svg\" xmlns=\"http://www.w3.org/2000/svg\""));
}

#[test]
fn the_picture_names_no_product_and_no_provider() {
    let svg = svg().to_lowercase();
    for banned in [
        "azcode", "azpageproxy", "azworkspace", "azdrive", "storage server", "public link", "sync sdk", "e2ee", "ciphertext", "page.sdt", "https",
        "cloudflare", "dns", "internet", "monospace", "pg-mono",
    ] {
        assert!(!svg.contains(banned), "`{banned}` is in the picture");
    }
}

#[test]
fn the_file_has_no_picture_script_style_or_address_and_every_id_and_reference_is_inside() {
    let svg = svg();
    for gone in ["<image", "<script", "<style", "<polygon", "marker-end", "data:", "base64", "http://www.w3.org/1999/xlink"] {
        assert!(!svg.contains(gone), "{gone}");
    }
    assert!(!svg.replace("http://www.w3.org/2000/svg", "").contains("http"), "no outside address");
    assert!(!svg.contains(" onclick=") && !svg.contains(" onload="));
    let ids = attr_values(&svg, "id");
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "every id once: {ids:?}");
    for href in attr_values(&svg, "href") {
        assert!(ids.contains(&href[1..].to_string()), "href {href} has its target");
    }
    for reference in svg.split("url(#").skip(1) {
        let id = &reference[..reference.find(')').unwrap()];
        assert!(ids.iter().any(|i| i == id), "url(#{id}) has its target");
    }
}

#[test]
fn twelve_orbs_have_the_gloss_and_the_bounce_of_the_nav_well() {
    let svg = svg();
    assert_eq!(svg.matches("<use href=\"#o").count(), 12, "9 orbs of the groups, Workspace and two Sync orbs");
    assert_eq!(svg.matches("<use href=\"#tp\"/>").count(), ACCENTS.len(), "the top layers are drawn once and shared");
    for letter in ["g", "p", "r", "k"] {
        assert!(svg.contains(&format!("<g id=\"o{letter}\">")), "{letter}");
    }
    // `.fl-orb-gloss`: white .62, .22 at 52 %, .03; `.fl-orb-edge`: the ellipse 76 % x 44 % at 50 % 106 %
    assert!(svg.contains("stop-opacity=\".62\"") && svg.contains("offset=\".52\"") && svg.contains("stop-opacity=\".22\"") && svg.contains("stop-opacity=\".03\""));
    assert!(svg.contains("translate(13.2 28.1) scale(20.1 11.6)"));
    // the stops of the discs come from flora.css, the same colors as the nav orb
    for (accent, hi, lo, edge) in [
        ("green", "#2e9e5e", "#0e2f1c", "#aac8b7"),
        ("pink", "#9e2e63", "#2f0e1e", "#dbb8c8"),
        ("red", "#9e2e3c", "#2f0e12", "#d6a1a8"),
        ("black", "#36363b", "#0a0a0b", "#c0c0c6"),
    ] {
        let tones = orb::tones(orb::FLORA, accent).unwrap();
        assert_eq!((tones.hi.as_str(), tones.lo.as_str()), (hi, lo), "{accent}");
        assert_eq!(edge_color(accent), edge, "{accent}");
        assert!(svg.contains(&format!("stop-color=\"{hi}\"")) && svg.contains(&format!("stop-color=\"{lo}\"")), "{accent}");
    }
}

/// The people and the groups keep the sizes of the drawing: the Developer is the biggest person, the
/// users the smallest, and a group has its product orb first, in front, and the biggest.
#[test]
fn the_people_and_the_groups_keep_their_order_of_size() {
    let radii: Vec<f64> = PEOPLE.iter().map(|p| p.3).collect();
    assert!(radii.windows(2).all(|w| w[0] > w[1]), "{radii:?}");
    let orbs = cluster_orbs();
    assert_eq!(orbs.len(), 9);
    for group in ["code", "store", "proxy"] {
        let members: Vec<&Orb> = orbs.iter().filter(|o| o.name.starts_with(&format!("{group}-"))).collect();
        assert_eq!(members.len(), 3, "{group}");
        assert_eq!(members[0].name, format!("{group}-1"));
        assert!(members[0].d > members[1].d && members[1].d > members[2].d, "{group}");
    }
    // the seed moves a group a little: the product orb is within 1.5 units of its place in the layout
    for o in orbs.iter().filter(|o| o.name.ends_with("-1")) {
        let base = BASE_ORBS.iter().find(|b| b.0 == o.name).unwrap();
        assert!((o.cx - base.2).abs() <= 1.5 && (o.cy - base.3).abs() <= 1.5, "{}", o.name);
    }
}

/// Nothing sits outside the picture, in the markup or in the drawing: every orb and every person.
#[test]
fn every_orb_and_every_person_is_inside_the_picture() {
    let (w, h) = (f64::from(VIEW_W), f64::from(VIEW_H));
    for o in cluster_orbs() {
        assert!(o.cx - o.d / 2.0 >= 3.0 && o.cy - o.d / 2.0 >= 3.0 && o.cx + o.d / 2.0 <= w - 3.0 && o.cy + o.d / 2.0 <= h - 3.0, "{}", o.name);
    }
    for (name, cx, cy, hr) in PEOPLE {
        assert!(cx - hr * 2.55 >= 3.0 && cx + hr * 2.55 <= w - 3.0 && cy - hr >= 3.0 && cy + hr * 3.8 <= h - 3.0, "{name}");
    }
}

/// The ring hugs the three rose orbs and does not touch the others.
#[test]
fn the_ring_of_the_storage_mesh_hugs_its_three_orbs() {
    let orbs = cluster_orbs();
    let inside: Vec<(f64, f64, f64)> = orbs.iter().filter(|o| o.name.starts_with("store-")).map(|o| (o.cx, o.cy, o.d / 2.0)).collect();
    let (cx, cy, rad) = enclose(&inside);
    for (x, y, r) in &inside {
        let reach = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() + r;
        assert!(reach <= rad + 1e-9, "the circle holds the orb");
    }
    assert!(inside.iter().any(|(x, y, r)| ((((x - cx).powi(2) + (y - cy).powi(2)).sqrt() + r) - rad).abs() < 0.5), "and touches one of them");
    for o in orbs.iter().filter(|o| !o.name.starts_with("store-")) {
        let d = ((o.cx - cx).powi(2) + (o.cy - cy).powi(2)).sqrt();
        assert!(d - o.d / 2.0 > rad + 5.0, "{} stands clear of the ring", o.name);
    }
}

#[test]
fn the_glow_of_an_accent_is_read_from_the_same_stylesheet_as_its_color() {
    for accent in ["green", "pink", "red", "black"] {
        let glow = glow(accent);
        assert_eq!(Some(glow), orb::token(orb::FLORA, &format!("{accent}-glow")), "{accent}");
        assert_ne!(Some(glow), orb::token(orb::FLORA, accent), "{accent}: the glow is not the color");
    }
}

#[test]
#[should_panic(expected = "flora.css has no glow for the accent `nowhere`")]
fn an_accent_without_a_glow_stops_the_build() {
    glow("nowhere");
}
