use super::*;
use crate::TierOffer;

/// The bytes of [`ladder`], written out by hand from the rules of the operator's tool
/// (azlin-proto `prices::canonical` and `rowsig::Msg`), not by the code under test.
const CANONICAL: &str = "\
    617a6c696e2d726f772d76310000000d70726963655f6c61646465727369000000000000000373000000076465666175\
    6c74730000000345555269000000006553f1006e6900000000000003e86900000000000002bc69000000000000032073\
    000000074dc3bc6c6c65726900000000000000027300000005313030474269000000174876e800690000000000000000\
    690000000000000000690000000000000002730000000473657061730000000463617264690000000000000002730000\
    00034555526900000000000000c76900000000000007c67300000003504c4e6900000000000003836900000000000023\
    1e73000000043130544269000009184e72a0006900000000000000016900000000000000016900000000000000006900\
    00000000000001730000000345555269000000000000000069000000000000e9fc690000000000000001730000000350\
    4c4e69000000000040d990730000000a323032362d31302d31367300000003656362";

fn price(month_cents: i64, year_cents: i64) -> LadderPrice {
    LadderPrice {
        month_cents,
        year_cents,
    }
}

fn ladder() -> PriceLadder {
    let small = LadderTier {
        id: "100GB".into(),
        quota_bytes: 100_000_000_000,
        prices: BTreeMap::from([
            ("EUR".into(), price(199, 1990)),
            ("PLN".into(), price(899, 8990)),
        ]),
        methods: vec!["sepa".into(), "card".into()],
        yearly_only: false,
        watch_fill: false,
    };
    let big = LadderTier {
        id: "10TB".into(),
        quota_bytes: 10_000_000_000_000,
        prices: BTreeMap::from([("EUR".into(), price(0, 59_900))]),
        methods: Vec::new(),
        yearly_only: true,
        watch_fill: true,
    };
    let rate = LadderRate {
        per_eur_micro: 4_250_000,
        date: "2026-10-16".into(),
        source: "ecb".into(),
    };
    PriceLadder {
        version: 3,
        name: "default".into(),
        currency: "EUR".into(),
        active_from: Some(1_700_000_000),
        active_until: None,
        tiers: vec![small, big],
        sell_limit_permille: 1000,
        growth_alert_permille: 700,
        fill_alert_permille: 800,
        note: "Müller".into(),
        rates: BTreeMap::from([("PLN".into(), rate)]),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn offer(
    id: &str,
    quota: u64,
    month: Option<u64>,
    year: Option<u64>,
    yearly_only: bool,
) -> TierOffer {
    let months = if yearly_only { "[12,24]" } else { "[1,12]" };
    let text = format!(
        r#"{{"id":"{id}","quota_bytes":{quota},"price_cents_month":{},"price_cents_year":{},"currency":"EUR",
           "yearly_only":{yearly_only},"prepay_months":{months}}}"#,
        month.map_or("null".into(), |m| m.to_string()),
        year.map_or("null".into(), |y| y.to_string()),
    );
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_signed_bytes_are_the_ones_of_the_operators_tool() {
    let mut ladder = ladder();
    assert_eq!(hex(&ladder.canonical()), CANONICAL);
    // Without rates the bytes end before their count.
    ladder.rates.clear();
    let without = ladder.canonical();
    assert_eq!(without.len(), 321);
    assert!(CANONICAL.starts_with(&hex(&without)));
}

/// Every field a buyer reads is under the signature: a change of any of them changes the bytes.
#[test]
fn no_field_can_change_without_the_signature() {
    let signed = ladder().canonical();
    let changes: Vec<(&str, Box<dyn Fn(&mut PriceLadder)>)> = vec![
        ("version", Box::new(|l| l.version = 4)),
        ("currency", Box::new(|l| l.currency = "USD".into())),
        ("start", Box::new(|l| l.active_from = Some(0))),
        ("end", Box::new(|l| l.active_until = Some(1))),
        ("size", Box::new(|l| l.tiers[0].quota_bytes += 1)),
        (
            "month",
            Box::new(|l| l.tiers[0].prices.get_mut("EUR").unwrap().month_cents = 1),
        ),
        (
            "year",
            Box::new(|l| l.tiers[0].prices.get_mut("PLN").unwrap().year_cents = 1),
        ),
        ("yearly", Box::new(|l| l.tiers[1].yearly_only = false)),
        (
            "methods",
            Box::new(|l| l.tiers[0].methods = vec!["sepac".into(), "ard".into()]),
        ),
        (
            "rate",
            Box::new(|l| l.rates.get_mut("PLN").unwrap().per_eur_micro = 1),
        ),
        ("a tier less", Box::new(|l| l.tiers.truncate(1))),
    ];
    for (what, change) in changes {
        let mut other = ladder();
        change(&mut other);
        assert_ne!(other.canonical(), signed, "{what}");
    }
}

#[test]
fn an_offer_is_the_signed_one_or_it_differs() {
    let ladder = ladder();
    assert_eq!(
        ladder.differs(&offer(
            "100GB",
            100_000_000_000,
            Some(199),
            Some(1990),
            false
        )),
        None
    );
    assert_eq!(
        ladder.differs(&offer("10TB", 10_000_000_000_000, None, Some(59_900), true)),
        None
    );
    for (what, offered) in [
        (
            "cheaper month",
            offer("100GB", 100_000_000_000, Some(99), Some(1990), false),
        ),
        (
            "dearer year",
            offer("100GB", 100_000_000_000, Some(199), Some(1991), false),
        ),
        (
            "smaller",
            offer("100GB", 99_000_000_000, Some(199), Some(1990), false),
        ),
        (
            "by the month",
            offer("10TB", 10_000_000_000_000, None, Some(59_900), false),
        ),
        (
            "unknown",
            offer("5TB", 5_000_000_000_000, Some(199), Some(1990), false),
        ),
    ] {
        assert!(ladder.differs(&offered).is_some(), "{what}");
    }
    let mut listed = offer("100GB", 100_000_000_000, Some(199), Some(1990), false);
    let pln = crate::Currency::parse("PLN").unwrap();
    listed.prices.insert(
        pln,
        crate::TierPriceWire {
            month_cents: 899,
            year_cents: 8_990,
        },
    );
    assert_eq!(ladder.differs(&listed), None);
    listed
        .prices
        .values_mut()
        .for_each(|price| price.month_cents = 900);
    assert!(ladder.differs(&listed).is_some());
}

#[test]
fn a_ladder_is_active_from_its_start_to_its_end_with_a_day_for_the_clock() {
    let mut ladder = ladder();
    let start = 1_700_000_000;
    assert!(
        ladder.is_active(start)
            && ladder.is_active(start - 80_000)
            && !ladder.is_active(start - 90_000)
    );
    ladder.active_until = Some(start + 1_000);
    assert!(ladder.is_active(start + 80_000) && !ladder.is_active(start + 90_000));
    ladder.active_from = None;
    assert!(!ladder.is_active(start), "a draft is nobody's price");
}

#[test]
fn an_announced_price_is_the_one_of_the_ladder_it_moves_to() {
    let ladder = ladder();
    let eur = crate::Currency::parse("EUR").unwrap();
    let to = |month_cents, year_cents| {
        BTreeMap::from([(
            eur.clone(),
            crate::TierPriceWire {
                month_cents,
                year_cents,
            },
        )])
    };
    assert!(ladder.moves_to("100GB", Some(&to(199, 1990))));
    assert!(!ladder.moves_to("100GB", Some(&to(199, 1989))));
    assert!(!ladder.moves_to("100GB", None), "the tier does not end");
    assert!(ladder.moves_to("5TB", None) && !ladder.moves_to("5TB", Some(&to(199, 1990))));
}
