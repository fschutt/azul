use super::*;

fn channels(hex: &str) -> [i32; 3] {
    let byte = |i: usize| i32::from_str_radix(&hex[i..i + 2], 16).unwrap();
    [byte(1), byte(3), byte(5)]
}

fn swapped(accent: &str) -> String {
    orb_svg(LOGO, &tones(FLORA, accent).unwrap()).unwrap()
}

/// Only the two stops of the disc change. Put them back, and the file is the logo again.
#[test]
fn only_the_two_stops_of_the_disc_change() {
    for accent in ACCENTS {
        let tones = tones(FLORA, accent).unwrap();
        let svg = orb_svg(LOGO, &tones).unwrap();
        let back = svg
            .replace(&stop(&tones.hi, "0"), &stop(DISC_HI, "0"))
            .replace(&stop(&tones.lo, "1"), &stop(DISC_LO, "1"));
        assert_eq!(back, LOGO, "{accent}");
    }
}

/// The gold edge, the shadow and the white arrow stay byte for byte, for every product.
#[test]
fn the_gold_edge_the_shadow_and_the_arrow_are_not_touched() {
    let gold = [
        "<stop stop-color=\"#bf953f\" offset=\"0\"/>",
        "<stop stop-color=\"#fcf6ba\" stop-opacity=\".89671\" offset=\".2598\"/>",
        "<stop stop-color=\"#b38728\" offset=\".49454\"/>",
        "<stop stop-color=\"#fbf5b7\" offset=\".75112\"/>",
        "<stop stop-color=\"#aa771c\" offset=\"1\"/>",
    ];
    let shadow = "<feGaussianBlur stdDeviation=\"1.0502595\"/>";
    for accent in ACCENTS {
        let svg = swapped(accent);
        for stop in gold {
            assert_eq!(svg.matches(stop).count(), 1, "{accent}: {stop}");
        }
        assert!(svg.contains(shadow), "{accent}");
        assert!(svg.contains("fill=\"#fff\""), "{accent}: the arrow");
        assert_eq!(svg.matches("<stop").count(), 7, "{accent}");
        assert_eq!(svg.matches("<circle").count(), 1, "{accent}");
    }
}

/// The blue accent is the logo as it is. The others have no trace of its blue.
#[test]
fn blue_is_the_logo_and_the_others_have_none_of_its_blue() {
    assert_eq!(swapped("blue"), LOGO);
    for accent in ACCENTS.iter().filter(|a| **a != "blue") {
        let svg = swapped(accent);
        assert!(!svg.contains(DISC_HI) && !svg.contains(DISC_LO), "{accent}");
    }
}

#[test]
fn the_tones_have_the_hue_of_the_color_of_the_product() {
    for accent in ACCENTS.iter().filter(|a| **a != "blue") {
        let (h, s, _) = rgb_to_hsl(token(FLORA, accent).unwrap());
        if s < 0.12 {
            continue;
        }
        let t = tones(FLORA, accent).unwrap();
        for tone in [&t.hi, &t.lo] {
            let rgb = channels(tone);
            let (th, ts, _) = rgb_to_hsl([rgb[0] as u8, rgb[1] as u8, rgb[2] as u8]);
            let d = (th - h).abs();
            assert!(d.min(360.0 - d) < 6.0, "{accent}: hue {th} of {tone}, wanted {h}");
            assert!(ts > 0.4, "{accent}: {tone} is saturated");
        }
        let hi = channels(&t.hi);
        let lo = channels(&t.lo);
        assert!(hi.iter().sum::<i32>() > lo.iter().sum::<i32>() * 2, "{accent}: bright over dark");
    }
}

#[test]
fn every_accent_of_the_site_map_has_its_colors_in_the_stylesheet() {
    for accent in ACCENTS {
        assert!(token(FLORA, accent).is_some(), "{accent}");
    }
    assert_eq!(tones(FLORA, "nowhere"), None);
}

#[test]
fn black_gives_a_neutral_dark_disc() {
    let t = tones(FLORA, "black").unwrap();
    for tone in [&t.hi, &t.lo] {
        let c = channels(tone);
        assert!((c[0] - c[2]).abs() <= 8, "{tone} is neutral");
        assert!(c.iter().all(|v| *v < 90), "{tone} is dark");
    }
    assert!(!swapped("black").contains(DISC_HI));
}

#[test]
fn a_logo_that_changed_is_refused() {
    let tones = tones(FLORA, "green").unwrap();
    assert!(orb_svg("<svg></svg>", &tones).is_err());
    let twice = format!("{LOGO}{}", stop(DISC_HI, "0"));
    assert!(orb_svg(&twice, &tones).is_err());
    assert!(inline_svg("<svg></svg>", "x-").is_err());
    assert!(inline_svg("no tag", "x-").is_err());
}

// ---- inline ------------------------------------------------------------------------------------

/// Every id the inline mark defines is prefixed, and every reference finds its id.
#[test]
fn the_inline_mark_has_its_own_ids_and_every_reference_finds_one() {
    let svg = orb_mark(Some("green"), "orb-h-");
    assert!(svg.starts_with("<svg class=\"nav-brand-logo\" viewBox=\"0 0 26.458 26.458\" role=\"img\" aria-label=\"Azul\""));
    assert!(svg.trim_end().ends_with("</svg>"));
    for id in IDS {
        assert_eq!(svg.matches(&format!("id=\"orb-h-{id}\"")).count(), 1, "{id}");
        assert!(svg.contains(&format!("url(#orb-h-{id})")), "{id}");
        assert!(!svg.contains(&format!("id=\"{id}\"")), "the plain id {id} is left");
        assert!(!svg.contains(&format!("url(#{id})")), "the plain reference {id} is left");
    }
    assert!(!svg.contains("xmlns") && !svg.contains("width=\"100\""), "no size of its own");
}

/// With the root tag and the ids put back, the inline mark is the swapped logo again.
#[test]
fn the_inline_mark_is_the_swapped_logo_with_other_ids() {
    for accent in ACCENTS {
        let inline = orb_mark(Some(accent), "orb-m-");
        let mut back = inline.clone();
        for id in IDS {
            back = back
                .replace(&format!("id=\"orb-m-{id}\""), &format!("id=\"{id}\""))
                .replace(&format!("url(#orb-m-{id})"), &format!("url(#{id})"));
        }
        let body = |s: &str| s[s.find('>').unwrap() + 1..].trim_end().to_string();
        assert_eq!(body(&back), body(&swapped(accent)), "{accent}");
    }
}

#[test]
fn a_page_of_no_product_has_the_blue_of_the_logo() {
    let svg = orb_mark(None, "orb-h-");
    assert!(svg.contains(DISC_HI) && svg.contains(DISC_LO));
}

#[test]
fn two_marks_with_different_prefixes_share_no_id() {
    let a = orb_mark(Some("red"), "orb-h-");
    let b = orb_mark(Some("red"), "orb-m-");
    for id in IDS {
        assert!(a.contains(&format!("id=\"orb-h-{id}\"")) && !b.contains(&format!("id=\"orb-h-{id}\"")));
    }
}

// ---- the orb of the blog -----------------------------------------------------------------------

/// The position of the first `needle` in `svg`.
fn place(svg: &str, needle: &str) -> usize {
    svg.find(needle).unwrap_or_else(|| panic!("no `{needle}` in {svg}"))
}

#[test]
fn the_logo_of_the_blog_has_the_wheel_at_the_edge_of_a_blue_disc_and_the_arrow_last() {
    let svg = blog_logo(LOGO).unwrap();
    // the blue disc of the logo is gone, its stops with it
    assert!(!svg.contains("id=\"a\"") && !svg.contains("url(#a)") && !svg.contains(DISC_LO), "{svg}");
    // the wheel is defined once in the defs, in gold and the colors of the year
    let defs = &svg[..place(&svg, "</defs>")];
    assert!(defs.contains("<g id=\"wheel\"><circle cx=\"13.229\" cy=\"13.229\" r=\"13\" fill=\"#7a1fd6\"/>"), "{defs}");
    assert!(defs.contains("fill=\"#dcc17c\"") && !svg.contains("#ffffff"), "gold, no white wedge");
    // the wheel, then its blur steps, then the blue through the swirl, then the gold edge, then the arrow with its shadow
    let sharp = place(&svg, "<use href=\"#wheel\"/>");
    let first = place(&svg, "<use href=\"#wheel\" opacity=\"0.5\" transform=\"rotate(2 13.229 13.229)\"/>");
    let last = place(&svg, "<use href=\"#wheel\" opacity=\"0.0333\" transform=\"rotate(58 13.229 13.229)\"/>");
    let blue = place(&svg, "<circle cx=\"13.229\" cy=\"13.229\" r=\"12.434\" fill=\"url(#blue)\" mask=\"url(#swirl)\"/>");
    let edge = place(&svg, "<circle cx=\"13.229\" cy=\"13.229\" r=\"12.73\" fill=\"none\" stroke=\"url(#b)\" stroke-width=\"0.59\"/>");
    let shadow = place(&svg, "filter=\"url(#c)\"");
    // the white arrow is the last white fill: the white disc of the mask of the blue is in the defs
    let arrow = svg.rfind("fill=\"#fff\"").unwrap();
    let order = [sharp, first, last, blue, edge, shadow, arrow];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "wheel, blur steps, blue, gold edge, shadow, arrow: {order:?}");
    // 30 copies, all turned clockwise
    assert_eq!(svg.matches("<use ").count(), 30);
    assert!(!svg.contains("rotate(-"), "a copy is turned the other way");
    // the arrow is the last shape of the file
    let tail = &svg[svg.rfind("<path").unwrap()..];
    assert!(tail.contains("fill=\"#fff\"") && tail.matches("<path").count() == 1 && !tail.contains("<circle"), "{tail}");
    // one disc and seven wedges of the wheel, the white disc of the swirl and its streaks, the blue and the gold edge;
    // the two arrows
    assert_eq!(svg.matches("<circle").count(), 4);
    assert_eq!(svg.matches("<path").count(), favicon::wheel_defs().matches("<path").count() + 2);
    assert_eq!(favicon::wheel_defs().matches("<path").count(), 7 + 6 * 12);
    // the streaks turn in the nav strip
    assert_eq!(svg.matches("<g class=\"fl-orb-swirl\">").count(), 1);
    // the gold edge is the outer half of the stroke the logo had, so it is as thick as on the other pages
    assert!(svg.contains("stroke-width=\"0.59\"") && !svg.contains("stroke-width=\"1.1815\""));
    // the wheel is the one of the favicon, byte for byte
    assert!(svg.contains(&favicon::wheel_disc()));
    assert!(svg.contains(&favicon::wheel_defs()));
}

#[test]
fn the_logo_of_the_blog_has_no_address_but_its_namespace_and_keeps_what_the_logo_has() {
    let svg = blog_logo(LOGO).unwrap();
    assert_eq!(svg.matches("http").count(), 1, "only the namespace");
    for absent in ["<image", "<script", "@import", "data:", "xlink"] {
        assert!(!svg.contains(absent), "{absent}");
    }
    // the only links are those of the copies to the wheel in the file
    let hrefs: Vec<&str> = svg.split("href=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(hrefs.len(), 30);
    assert!(hrefs.iter().all(|h| *h == "#wheel"), "{hrefs:?}");
    // the gold gradient and the blurred shadow of the arrow are the ones of the logo
    for kept in ["<linearGradient id=\"b\"", "<filter id=\"c\"", "<feGaussianBlur stdDeviation=\"1.0502595\"/>", "filter=\"url(#c)\""] {
        assert!(svg.contains(kept), "{kept}");
    }
    assert!(svg.contains("viewBox=\"0 0 26.458 26.458\""));
    assert!(svg.len() > 5_000 && svg.len() < 20_000, "{} bytes", svg.len());
    // the white arrow is still the arrow of the logo
    assert_eq!(svg.matches("d=\"m-99.242 110.58-4.4863 8.7261 3.1723 0.01379 1.4449-2.7965 1.6185 2.798 3.2565-0.00718z\"").count(), 2);
}

#[test]
fn a_logo_that_is_not_the_one_the_blog_orb_expects_is_refused() {
    assert!(blog_logo("<svg></svg>").is_err());
    let twice = LOGO.replace("</svg>", "<circle cx=\"1\" cy=\"1\" r=\"1\"/></svg>");
    assert!(blog_logo(&twice).is_err());
    let other = LOGO.replace("fill=\"url(#a)\"", "fill=\"#000\"");
    assert!(blog_logo(&other).is_err());
}

#[test]
fn the_inline_mark_of_the_blog_has_its_own_ids_and_every_reference_finds_one() {
    for prefix in ["orb-h-", "orb-m-"] {
        let svg = blog_mark(prefix);
        assert!(svg.starts_with("<svg class=\"nav-brand-logo\" viewBox=\"0 0 26.458 26.458\" role=\"img\" aria-label=\"Azul\""));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert!(!svg.contains("xmlns"), "no namespace in an inline svg");
        for id in BLOG_IDS {
            assert_eq!(svg.matches(&format!("id=\"{prefix}{id}\"")).count(), 1, "{prefix}{id}");
            assert!(svg.contains(&format!("url(#{prefix}{id})")) || svg.contains(&format!("href=\"#{prefix}{id}\"")), "{prefix}{id}");
            assert!(!svg.contains(&format!("id=\"{id}\"")), "the plain id {id} is left");
            assert!(!svg.contains(&format!("url(#{id})")) && !svg.contains(&format!("href=\"#{id}\"")), "the plain reference {id} is left");
        }
        let defined: Vec<&str> = svg.split(" id=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
        assert_eq!(defined.len(), BLOG_IDS.len(), "{defined:?}");
        let references = svg.split("url(").skip(1).chain(svg.split("href=\"").skip(1));
        for reference in references {
            let id = reference.strip_prefix('#').expect("a reference to an id");
            let id = &id[..id.find(|c| c == ')' || c == '"').unwrap()];
            assert!(defined.contains(&id), "`{id}` is not defined in {defined:?}");
        }
        // thirty copies of the wheel, each linked to the wheel of this mark
        assert_eq!(svg.matches(&format!("<use href=\"#{prefix}wheel\"")).count(), 30, "{prefix}");
    }
}

#[test]
fn two_marks_of_the_blog_share_no_id_and_a_product_mark_has_none_of_the_wheel() {
    let (a, b) = (blog_mark("orb-h-"), blog_mark("orb-m-"));
    for id in BLOG_IDS {
        assert!(a.contains(&format!("id=\"orb-h-{id}\"")) && !b.contains(&format!("id=\"orb-h-{id}\"")), "{id}");
        assert!(b.contains(&format!("id=\"orb-m-{id}\"")) && !a.contains(&format!("id=\"orb-m-{id}\"")), "{id}");
    }
    // the mark of a product is the logo with its two stops swapped, as before
    for accent in ACCENTS {
        let mark = orb_mark(Some(accent), "orb-h-");
        assert!(!mark.contains("wheel") && !mark.contains("#7a1fd6") && !mark.contains("#dcc17c") && !mark.contains("url(#orb-h-blue)"), "{accent}");
        assert!(!mark.contains("fl-orb-swirl") && !mark.contains("mask"), "{accent}");
        assert_eq!(mark.matches("<circle").count(), 1, "{accent}");
        assert!(mark.contains("id=\"orb-h-a\""), "{accent}");
    }
}
