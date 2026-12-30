use azlin_contract::PriceLadder;
use azlin_proto::placement::fixture;
use azlin_proto::placement::prices::{PriceAnchor, Signers};
use azlin_proto::placement::sign::{check_signature, key_trust, MapKey, MapTrust, Purpose};
use azlin_proto::prices::{self, Capacity, Sold};

use super::*;

const T0: i64 = 1_791_255_600;

/// The operator's map key, which signs the price lists too.
fn key() -> MapKey {
    fixture::map_key(4)
}

/// The operator's root vouches for [`key`].
fn trust() -> MapTrust {
    key_trust(
        Some(&fixture::issuer()),
        &[],
        &[fixture::vouched(&key(), T0 - 1)],
    )
}

/// Every seed as a signed version, with frozen prices in another currency where it is one in euros.
fn ladders() -> Vec<Ladder> {
    let mut out = Vec::new();
    for (at, mut ladder) in prices::seeds().into_iter().enumerate() {
        ladder.version = at as u64 + 1;
        ladder.active_from = Some(T0 - 1_000);
        ladder.note = "Preise für Süd".into();
        out.push(ladder);
    }
    assert!(out.len() > 1, "more than one seed to try");
    out
}

/// The operator's bytes, written by the tool that signs them.
fn signed_bytes(ladder: &Ladder) -> Vec<u8> {
    prices::canonical(ladder)
}

fn app_reads(row: &SignedList) -> PriceLadder {
    serde_json::from_str(&row.body).expect("the app reads the body")
}

/// THE seam between the two repositories: the app computes the bytes the operator's tool signed. A field added to one side
/// alone fails here, not at a customer.
#[test]
fn the_app_checks_the_bytes_the_operator_signed() {
    let key = key();
    for ladder in ladders() {
        let row = prices::sign_ladder(&key, &ladder, T0).expect("signs");
        let (book, refused) = Book::from_rows(&trust(), &[row.clone()], &[], T0);
        assert!(refused.is_empty(), "{refused:?}");
        let signed = signed_rows(&book, &[row]);
        let wire = &signed[&ladder.version];
        assert_eq!(wire.key_gen, 4);
        let read = app_reads(wire);
        assert_eq!(read.canonical(), signed_bytes(&ladder), "{}", ladder.name);
        assert_eq!(
            check_signature(
                &trust(),
                Purpose::Prices,
                wire.key_gen,
                &read.canonical(),
                &wire.sig,
                T0
            ),
            Ok(())
        );
    }
}

/// The frozen currencies are under the signature on both sides.
#[test]
fn the_app_reads_frozen_currencies_as_they_were_signed() {
    let mut ladder = ladders().remove(0);
    ladder.rates.insert(
        "PLN".into(),
        prices::FrozenRate {
            per_eur_micro: 4_250_000,
            date: "2026-10-16".into(),
            source: "ecb".into(),
        },
    );
    for tier in &mut ladder.tiers {
        tier.prices.insert(
            "PLN".into(),
            TierPrice {
                month_cents: 899,
                year_cents: 8_990,
            },
        );
    }
    let read: PriceLadder = serde_json::from_str(&serde_json::to_string(&ladder).unwrap()).unwrap();
    assert_eq!(read.canonical(), signed_bytes(&ladder));
}

/// Every offer the server builds is the signed one in the app's eyes, open or closed, in every currency.
#[test]
fn what_is_offered_is_what_was_signed() {
    let capacity = Capacity {
        cluster: "eu1".into(),
        epoch: 1,
        stage: "one".into(),
        in_disks: 12,
        raw_bytes: 12_000_000_000_000,
        usable_bytes: 8_000_000_000_000,
    };
    for ladder in ladders() {
        let read: PriceLadder =
            serde_json::from_str(&serde_json::to_string(&ladder).unwrap()).unwrap();
        for wanted in [None, Some("PLN"), Some("USD")] {
            let gate = prices::gate(&ladder, Some(&capacity), &Sold::default());
            let mut problems = Vec::new();
            let (open, closed) = offers(&ladder, &gate, wanted, true, &mut problems);
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(open.len() + closed.len(), ladder.tiers.len());
            assert!(
                !open.is_empty() && !closed.is_empty(),
                "both kinds: {}",
                ladder.name
            );
            for offer in open.iter().chain(&closed) {
                assert_eq!(
                    read.differs(offer),
                    None,
                    "{} {}",
                    ladder.name,
                    offer.id.as_str()
                );
            }
        }
    }
}

/// A row that did not verify, and one without a signature, are handed to nobody.
#[test]
fn a_refused_row_is_not_handed_on() {
    let key = key();
    let trust = trust();
    let good = prices::sign_ladder(&key, &ladders()[0], T0).unwrap();
    let stranger = MapKey::generate(4, fixture::issuer()).unwrap();
    let mut second = ladders()[0].clone();
    second.version = 2;
    let forged = prices::sign_ladder(&stranger, &second, T0).unwrap();
    second.version = 3;
    let mut unsigned = prices::sign_ladder(&key, &second, T0).unwrap();
    unsigned.sig = None;
    let rows = [good, forged, unsigned];
    let (book, refused) = Book::from_rows(&trust, &rows, &[], T0);
    assert_eq!(refused.len(), 2);
    assert_eq!(
        signed_rows(&book, &rows).into_keys().collect::<Vec<_>>(),
        [1]
    );
    // the ladder of the unsigned row brings nothing, also not together with a signed one that is announced
    let signed = signed_rows(&book, &rows);
    let coming = vec![signed[&1].clone()];
    assert_eq!(signed_prices(&second, coming, &signed, trust.rows()), None);
}

/// An announced change comes with the ladder it moves to, and its prices are that ladder's.
#[test]
fn an_announced_price_comes_with_its_signature() {
    let key = key();
    let trust = trust();
    let first = ladders()[0].clone();
    let mut next = first.clone();
    next.version = 2;
    for tier in &mut next.tiers {
        for price in tier.prices.values_mut() {
            price.year_cents += 100;
        }
    }
    let rows = [&first, &next].map(|ladder| prices::sign_ladder(&key, ladder, T0).unwrap());
    let change = prices::PriceChange {
        id: 1,
        from_version: 1,
        to_version: 2,
        tiers: Vec::new(),
        announced_at: T0,
        effective_at: T0 + (prices::NOTICE_DAYS.to_i64() + 1) * 86_400,
        note: String::new(),
    };
    let change = prices::sign_change(&key, &change, T0).expect("a change with its notice");
    let (book, refused) = Book::from_rows(&trust, &rows, &[change], T0);
    assert!(refused.is_empty(), "{refused:?}");
    let mut problems = Vec::new();
    let (changes, ladders) =
        scheduled_changes(&book, &signed_rows(&book, &rows), T0 + 1, &mut problems);
    assert_eq!((changes.len(), ladders.len(), problems.len()), (1, 1, 0));
    let to = app_reads(&ladders[0]);
    assert_eq!(to.version, 2);
    assert!(changes[0]
        .prices
        .iter()
        .all(|(id, prices)| to.moves_to(id.as_str(), prices.as_ref())));
    let signed = signed_rows(&book, &rows);
    let all = signed_prices(&first, ladders, &signed, trust.rows()).expect("signed");
    let versions: Vec<u64> = all.lists.iter().map(|l| app_reads(l).version).collect();
    assert_eq!(versions, [1, 2], "the one on sale comes first");
}

/// The answer brings the word of the root key for the map key that signed, and no other row: an app that was built before that map key
/// was made shows the prices.
#[test]
fn the_signed_prices_bring_the_key_that_signed_them() {
    let old = fixture::map_key(3);
    let rows = [
        fixture::vouched(&old, T0 - 2),
        fixture::vouched(&key(), T0 - 1),
    ];
    let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
    let ladder = ladders().remove(0);
    let row = prices::sign_ladder(&key(), &ladder, T0).expect("signs");
    let (book, _) = Book::from_rows(&trust, &[row.clone()], &[], T0);
    let signed = signed_rows(&book, &[row]);
    let sent = signed_prices(&ladder, Vec::new(), &signed, trust.rows()).expect("signed");
    let got = SignedPrices::from_bytes(&sent.to_bytes().expect("fits")).expect("reads");
    assert_eq!(got.keys, rows[1..]);
    let anchor = PriceAnchor {
        issuer: fixture::issuer(),
        lowest: 3,
    };
    let mut signers = Signers::new(&anchor, None, &got.keys);
    let list = &got.lists[0];
    let message = app_reads(list).canonical();
    assert_eq!(signers.check(list.key_gen, &message, &list.sig, T0), Ok(()));
}
