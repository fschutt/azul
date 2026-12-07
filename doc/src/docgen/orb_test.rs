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
