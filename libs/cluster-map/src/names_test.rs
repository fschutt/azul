use super::*;

/// A name has one spelling: a longer or shorter text, capitals and spaces are refused, so two texts are two names.
#[test]
fn a_name_reads_only_the_way_it_is_written() {
    let name = LinkId::from_bytes(std::array::from_fn(|at| at as u8 * 5));
    let text = name.to_string();
    assert_eq!(text.len(), 96);
    assert_eq!(text.get(..8), Some("00050a0f"));
    assert_eq!(LinkId::parse(&text), Ok(name));
    for other in [
        text.to_uppercase(),
        format!(" {text}"),
        format!("{text}00"),
        text.chars().skip(2).collect(),
        text.replacen('f', "g", 1),
        text.replacen("00", "\u{e9}", 1),
        String::new(),
    ] {
        assert!(LinkId::parse(&other).is_err(), "{other}");
    }
}

/// The hash of a text, computed by another program: nobody may change the label or the hash without every map before being refused.
#[test]
fn the_hash_of_a_text_is_the_golden_one() {
    let text = include_str!("../golden/map-2.json").trim_end();
    let want = include_str!("../golden/map-2.sha384").trim_end();
    assert_eq!(MapHash::of(text).to_string(), want);
    assert_ne!(MapHash::of(""), MapHash::NONE);
}
