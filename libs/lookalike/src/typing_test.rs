use super::*;

#[test]
fn each_kind_of_slip_has_its_name() {
    for (typed, kind) in [
        ("papyal", Some(Slip::Swapped)),
        ("paypall", Some(Slip::Doubled)),
        ("paaypal", Some(Slip::Doubled)),
        ("paypl", Some(Slip::Missing)),
        ("paypa", Some(Slip::Missing)),
        ("paypak", Some(Slip::Near)),
        ("paypai", Some(Slip::Alike)),
        ("payoal", Some(Slip::Near)),
        ("payxal", Some(Slip::Far)),
        ("paypalx", Some(Slip::Far)),
        ("laypal", Some(Slip::First)),
        ("aypal", Some(Slip::First)),
        ("xpaypal", Some(Slip::First)),
        ("pay-pal", Some(Slip::Dash)),
        ("paypal", None),
        ("papal", Some(Slip::Missing)),
        ("payday", None),
        ("pal", None),
        ("", None),
    ] {
        assert_eq!(slip(typed, "paypal"), kind, "{typed}");
    }
    assert_eq!(slip("", ""), None);
    assert_eq!(slip("a", ""), Some(Slip::First));
    assert_eq!(slip("ab", "ba"), Some(Slip::First));
    assert_eq!(slip("lester", "elster"), Some(Slip::First), "two words");
    assert_eq!(slip("lnstagram", "instagram"), Some(Slip::FirstAlike));
}

#[test]
fn a_key_touches_the_ones_around_it_on_both_keyboards() {
    assert!(is_near('z', 't') && is_near('y', 't'), "German and English");
    assert!(is_near('q', 'a') && is_near('a', 's') && is_near('g', 'v'));
    assert!(!is_near('a', 'p') && !is_near('q', 'm'));
    assert!(!is_near('ä', 'ö'), "no place on the plan: not near");
}
