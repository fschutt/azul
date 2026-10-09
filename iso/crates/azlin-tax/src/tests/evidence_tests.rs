use super::*;

fn c(s: &str) -> Option<Country> {
    if s == "-" {
        None
    } else {
        Some(Country::parse(s).expect("a country code"))
    }
}

fn ev(declared: &str, ip: &str, instrument: &str) -> Evidence {
    Evidence {
        declared: c(declared),
        ip: c(ip),
        instrument: c(instrument),
    }
}

/// One case of TAX-PLAN §3's resolution: `declared ip instrument under|over -> country rule
/// [conflict]`, where `under` means the year is under EUR 100,000 and `-` a missing item.
fn case(line: &str) -> (Evidence, bool, Option<Country>, Rule, bool) {
    let (given, want) = line.split_once("->").expect("a case has ->");
    let given: Vec<&str> = given.split_whitespace().collect();
    let want: Vec<&str> = want.split_whitespace().collect();
    let e = ev(given[0], given[1], given[2]);
    let under = given[3] == "under";
    let rule = Rule::parse(want[1]).expect("a rule");
    (e, under, c(want[0]), rule, want.get(2) == Some(&"conflict"))
}

#[test]
fn the_evidence_resolves_as_the_plans_rules_say() {
    let cases = [
        "FR FR FR over -> FR two_items",
        "FR FR LT over -> FR two_items conflict (a neobank's IBAN)",
        "FR DE FR over -> FR two_items conflict (travelling)",
        "FR DE DE over -> DE two_items conflict (two items outvote the declared one)",
        "FR DE LT over -> FR declared_fallback conflict (all differ)",
        "FR DE LT under -> FR declared_fallback conflict (not the one-item rule)",
        "FR - LT under -> FR declared_fallback conflict (two items differ)",
        "- - LT under -> LT one_item (the instrument alone)",
        "- - LT over -> LT single_item (over EUR 100,000)",
        "FR - - under -> FR single_item (a voucher without an IP)",
        "- FR - under -> FR single_item (the IP alone)",
        "MC FR - over -> FR two_items (Monaco counts as France)",
        "CH CH DE over -> CH two_items conflict (a Swiss buyer)",
        "DE DE - over -> DE two_items (before the payment)",
        "- - - under -> - no_evidence",
    ];
    for line in cases {
        let (e, under, country, rule, conflict) = case(line);
        let got = resolve(&e, under);
        assert_eq!(got.country, country, "{line}");
        assert_eq!(got.rule, rule, "{line}");
        assert_eq!(got.conflict, conflict, "{line}");
    }
}

#[test]
fn only_the_weak_rules_need_review() {
    assert!(!Rule::TwoItems.needs_review());
    assert!(!Rule::OneItem.needs_review());
    assert!(Rule::DeclaredFallback.needs_review());
    assert!(Rule::SingleItem.needs_review());
    assert!(Rule::NoEvidence.needs_review());
    for rule in [
        Rule::TwoItems,
        Rule::OneItem,
        Rule::DeclaredFallback,
        Rule::NoEvidence,
    ] {
        assert_eq!(Rule::parse(rule.as_str()), Some(rule));
    }
    assert_eq!(Rule::DeclaredFallback.as_str(), "declared_fallback");
}

#[test]
fn the_evidence_encodes_as_three_codes() {
    for s in ["FR,FR,LT", "FR,-,-", "-,-,-", "DE,DE,DE"] {
        let e = Evidence::decode(s).expect("decodes");
        assert_eq!(e.encode(), s);
    }
    assert_eq!(ev("FR", "-", "LT").items(), 2);
    assert_eq!(Evidence::decode("FR,FR"), None);
    assert_eq!(Evidence::decode("FR,FR,LT,DE"), None);
    assert_eq!(Evidence::decode("FRA,FR,LT"), None);
}
