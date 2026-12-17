//! The type, the bands and the motion of the site (doc/templates/flora.css and azul-docs.css).
use super::*;
use crate::docgen::heading_scale_test::{DOCS, FLORA};


fn templates() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates")
}

#[test]
fn every_text_token_is_calmet_and_its_files_are_in_the_fonts_folder() {
    for token in ["--font-serif", "--font-display", "--font-ui", "--font-caps", "--font-sans"] {
        let line = FLORA.lines().find(|l| l.trim_start().starts_with(&format!("{token}:"))).unwrap_or_else(|| panic!("{token}"));
        assert!(line.contains("'Calmet'"), "{line}");
    }
    let fonts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    for f in ["CalmetUI-Regular.ttf", "CalmetUI-Italic.ttf", "CalmetUI-SourceSerif4-OFL.txt"] {
        assert!(fonts.join(f).exists(), "{f}");
        if f.ends_with(".ttf") {
            assert!(FLORA.contains(&format!("/ui/fonts/{f}")), "{f} has no @font-face");
        }
    }
}

#[test]
fn the_initial_has_a_font_file_and_a_family_for_every_letter_and_the_red_is_the_default() {
    for c in 'A'..='Z' {
        let file = format!("Kanzlei-Initialen-{c}.ttf");
        assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/kanzlei").join(&file).exists(), "{file}");
        let face = FLORA.lines().find(|l| l.contains(&file)).unwrap_or_else(|| panic!("no @font-face for {file}"));
        // a family of its own for every letter, so a page asks for the one file of its letter and the float sits on it
        assert!(face.contains(&format!("font-family: 'Kanzlei Initialen {c}'")), "{face}");
        assert!(!face.contains("unicode-range"), "{face}");
    }
    // the rule of the initial is on the paragraph that the generator marks, not on a guess about the first child
    assert!(DOCS.contains("p.dropcap-kanzlei span.dropcap {"));
    assert!(!DOCS.contains(".docs-content > p:first-of-type"));
    assert!(DOCS.contains("var(--fl-dropcap)"));
    // the red has a sRGB value for every screen and a P3 value for the screens that have it
    assert!(FLORA.contains("--fl-dropcap:   #A8121F"));
    assert!(FLORA.contains("color(display-p3 0.66 0.02 0.08)"));
}

#[test]
fn a_docs_page_loads_the_line_breaker_and_the_deploy_ships_it() {
    let head = get_docs_head_tags(false, None, "guide");
    assert!(head.contains("/ui/docs-justify.js"), "{head}");
    let root = templates();
    assert!(root.join("docs-justify.js").exists());
    for f in ["tex-linebreak.js", "hyphens_en-us.js"] {
        assert!(root.join("third-party").join(f).exists(), "{f}");
    }
    let js = std::fs::read_to_string(root.join("docs-justify.js")).unwrap();
    assert!(js.contains("/ui/vendor/tex-linebreak.js") && js.contains("/ui/vendor/hyphens_en-us.js"));
    // a page that has no long text does nothing
    assert!(js.contains(".docs-content"));
}

#[test]
fn the_buttons_have_no_sheen_and_the_stones_one_calm_hover() {
    assert!(!FLORA.contains("fl-sheen"));
    assert!(!FLORA.contains("THE SHEEN"));
    // one glow (the ring of the box-shadow), no second one from a drop-shadow filter on a button
    let button_hovers: Vec<&str> = FLORA
        .split('}')
        .filter(|r| {
            let sel = r.split('{').next().unwrap_or("");
            (sel.contains(".btn-primary") || sel.contains(".btn-hero-primary")) && sel.contains(":hover") && !sel.contains("::")
        })
        .collect();
    assert!(!button_hovers.is_empty());
    for rule in button_hovers {
        assert!(!rule.contains("drop-shadow"), "{rule}");
    }
}

#[test]
fn the_streak_of_a_stone_changes_its_opacity_only_and_never_its_gradient() {
    // A gradient cannot be interpolated: it switched at the half of the transition while the opacity went the
    // other way, and the light went out and came back. The hover of the streak may name the opacity and the transform.
    for rule in FLORA.split('}') {
        let sel = rule.split('{').next().unwrap_or("");
        if sel.contains(".btn-primary:hover::before") {
            let body = rule.split('{').nth(1).unwrap_or("");
            assert!(!body.contains("gradient") && !body.contains("background"), "{rule}");
        }
    }
    let base = FLORA.split("/* ---- RAISED: no shafts. A reflection instead. ---- */").nth(1).expect("the raised block");
    let transition = base.lines().find(|l| l.contains("transition: opacity")).unwrap();
    assert!(!transition.contains("background"), "{transition}");
}

#[test]
fn nothing_moves_slowly() {
    for token in ["--fl-dur-slow", "--fl-dur-ray", "--fl-dur-drift", "--fl-dur-bloom"] {
        let line = FLORA.lines().find(|l| l.trim_start().starts_with(&format!("{token}:"))).unwrap();
        let secs: f64 = line.split(':').nth(1).unwrap().trim().trim_end_matches(';').trim_end_matches('s').parse().unwrap();
        assert!(secs <= 0.6, "{line}");
    }
    // the one animation of flora.css is the turn of the streaks of the blog orb: once in 90 s, and none with reduced motion
    assert_eq!(FLORA.matches("@keyframes").count(), 1);
    assert!(FLORA.contains("@keyframes fl-orb-swirl"));
    assert!(FLORA.contains("--fl-orb-turn:  90s;"));
    let still = FLORA.split("@media (prefers-reduced-motion: reduce) {").find(|b| b.trim_start().starts_with(".fl-orb-swirl"));
    assert!(still.is_some_and(|b| b.trim_start().starts_with(".fl-orb-swirl { animation: none; }")), "the turn stops with reduced motion");
}
