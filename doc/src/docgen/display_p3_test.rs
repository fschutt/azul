use super::*;

fn numbers(s: &str) -> Vec<f64> {
    let inner = s.split("display-p3 ").nth(1).unwrap().split(')').next().unwrap();
    inner.split(|c: char| c == ' ' || c == '/').filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect()
}

#[test]
fn a_grey_keeps_its_value() {
    let css = convert_css("a{color:#808080}");
    let n = numbers(&css);
    assert!(css.starts_with("a{color:color(display-p3 "), "{css}");
    for c in n {
        assert!((c - 0.5020).abs() < 0.002, "{css}");
    }
}

#[test]
fn a_saturated_colour_gets_more_chroma_and_stays_inside_the_gamut() {
    // the accent green of the site, raised by 30 percent and not raised
    let plain = p3_of(0x39 as f64 / 255.0, 0x6A as f64 / 255.0, 0x4E as f64 / 255.0, 1.0);
    let raised = p3_of(0x39 as f64 / 255.0, 0x6A as f64 / 255.0, 0x4E as f64 / 255.0, BOOST);
    let spread = |c: [f64; 3]| c.iter().cloned().fold(f64::MIN, f64::max) - c.iter().cloned().fold(f64::MAX, f64::min);
    assert!(raised.iter().all(|c| (0.0..=1.0).contains(c)), "{raised:?}");
    assert!(spread(raised) > spread(plain) + 0.01, "{plain:?} -> {raised:?}");
    // the written colour is the raised one
    let css = convert_css(":root{--c:#396A4E}");
    let n = numbers(&css);
    assert_eq!(n.len(), 3, "{css}");
    for (written, expected) in n.iter().zip(raised) {
        assert!((written - expected).abs() < 0.0006, "{css}");
    }
}

#[test]
fn every_length_of_hex_is_read_and_alpha_is_kept() {
    for (hex, parts) in [("#fff", 3), ("#ffff", 3), ("#ffffff", 3), ("#ff000080", 4), ("#f008", 4)] {
        let css = convert_css(&format!("a{{color:{hex}}}"));
        assert!(css.contains("color(display-p3 "), "{hex}: {css}");
        assert_eq!(numbers(&css).len(), parts, "{hex}: {css}");
    }
    let half = convert_css("a{color:#ff000080}");
    assert!(half.contains("/ 0.502)"), "{half}");
    // ffff is opaque: no alpha written
    assert!(!convert_css("a{color:#ffff}").contains('/'));
}

#[test]
fn what_is_not_a_colour_is_left_alone() {
    for css in [
        "a#main{color:red}",
        "a{content:\"&#38;\"}",
        "a{background:url(#fragment)}",
        "a{background:url(\"data:image/svg+xml,<svg fill='#fff'/>\")}",
        "a{background:url(data:image/svg+xml,%3Csvg fill='%23fff'/%3E)}",
        "a{color:#12}",
        "a{color:#12345}",
        "a{color:#ggg}",
    ] {
        assert_eq!(convert_css(css), css);
    }
    // the colour after an address is converted
    let both = convert_css("a{background:url(\"x.svg#f\") #ffffff}");
    assert!(both.contains("url(\"x.svg#f\") color(display-p3 "), "{both}");
}

#[test]
fn a_page_converts_its_style_blocks_and_style_attributes_only() {
    let html = "<p style=\"color:#336699\">#336699</p><style>b{color:#336699}</style><p>#336699</p>";
    let out = convert_html(html);
    assert_eq!(out.matches("color(display-p3 ").count(), 2, "{out}");
    assert!(out.contains("<p>#336699</p>"), "{out}");
    assert!(out.contains("</style><p>"), "{out}");
}

#[test]
fn the_tree_is_converted_in_place_and_prism_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("ui/prism")).unwrap();
    std::fs::write(root.join("flora.css"), ":root{--a:#396A4E}").unwrap();
    std::fs::write(root.join("index.html"), "<style>a{color:#396A4E}</style>").unwrap();
    std::fs::write(root.join("ui/prism/prism.min.css"), "a{color:#396A4E}").unwrap();
    std::fs::write(root.join("note.txt"), "#396A4E").unwrap();
    assert_eq!(convert_tree(root).unwrap(), 2);
    assert!(std::fs::read_to_string(root.join("flora.css")).unwrap().contains("display-p3"));
    assert!(std::fs::read_to_string(root.join("index.html")).unwrap().contains("display-p3"));
    assert_eq!(std::fs::read_to_string(root.join("ui/prism/prism.min.css")).unwrap(), "a{color:#396A4E}");
    assert_eq!(std::fs::read_to_string(root.join("note.txt")).unwrap(), "#396A4E");
    // a second run changes nothing
    assert_eq!(convert_tree(root).unwrap(), 0);
}

#[test]
fn an_identifier_selector_made_of_hex_digits_is_not_a_colour() {
    let css = "#bad .x, #face{color:#bad}\n@media (min-width:1px){ #fade{color:#fade} #cafe > p{color:#cafe} }";
    let out = convert_css(css);
    assert!(out.starts_with("#bad .x, #face{color:color(display-p3 "), "{out}");
    assert!(out.contains("#fade{color:color(display-p3 "), "{out}");
    assert!(out.contains("#cafe > p{color:color(display-p3 "), "{out}");
    assert_eq!(out.matches("color(display-p3 ").count(), 3, "{out}");
}

#[test]
fn strings_and_comments_are_text() {
    let css = "/* #ffffff */ a{content:\"#ffffff\"; color:#ffffff} b::after{content:'#fff'}";
    let out = convert_css(css);
    assert_eq!(out.matches("color(display-p3 ").count(), 1, "{out}");
    assert!(out.contains("/* #ffffff */"), "{out}");
    assert!(out.contains("content:\"#ffffff\""), "{out}");
    assert!(out.contains("content:'#fff'"), "{out}");
}

#[test]
fn a_block_after_an_at_rule_of_declarations_is_read_as_declarations() {
    let out = convert_css("@font-face{src:url(x.ttf);color:#abc}@keyframes k{from{color:#abc}to{color:#def}}");
    assert_eq!(out.matches("color(display-p3 ").count(), 3, "{out}");
}
