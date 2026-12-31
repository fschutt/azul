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

fn box_key(suite: u16, byte: u8) -> KemPublic {
    KemPublic {
        suite: azul_crypto::ids::SuiteId(suite),
        bytes: vec![byte; 1_665],
    }
}

/// The name of a box key, computed by another program: SHA-384 over `azlin-box-id-v1`, a zero byte, the suite as two bytes and the key.
#[test]
fn the_name_of_a_box_key_is_the_golden_one() {
    let want = "8149b19661ae58a7e7a64715c9484c0f73e40a8744e88520f89e504ab9c796d2\
                947ae5f52c41ddfa6ebe243bff87cc88";
    assert_eq!(BoxId::of(&box_key(3, 7)).to_string(), want);
    assert_ne!(BoxId::of(&box_key(3, 8)).to_string(), want);
    // the suite is part of the name: the same bytes of another suite are another key
    assert_ne!(BoxId::of(&box_key(5, 7)).to_string(), want);
}

/// The DNS has names of 253 characters at most, and 63 between two dots. RED when a longer one counts, or when the longest does not.
#[test]
fn the_name_of_a_host_is_as_long_as_the_dns_has_it() {
    let label = "a".repeat(63);
    let of_253 = format!("{label}.{label}.{label}.{}", &label[2..]);
    assert_eq!(of_253.len(), 253);
    let good = HostName::parse(&of_253).expect("the longest name");
    assert_eq!(good.as_str(), of_253);
    let of_254 = format!("{label}.{label}.{label}.{}", &label[1..]);
    let label_of_64 = format!("{label}a.example");
    for other in [of_254, label_of_64] {
        assert_eq!(HostName::parse(&other), Err(NotAHostName), "{other}");
    }
}
