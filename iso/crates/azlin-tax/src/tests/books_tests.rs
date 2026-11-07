use super::*;
use crate::purchases::{Category, Treatment};

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn chain(bodies: &[&str]) -> Vec<Record> {
    let mut out: Vec<Record> = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let prev = out.last().map_or(GENESIS.to_string(), |r| r.hash.clone());
        let r = Record {
            seq: 0,
            day: d("2026-10-01"),
            kind: kind::MANUAL.into(),
            body: (*body).into(),
            prev_hash: String::new(),
            hash: String::new(),
        };
        out.push(seal(r, i as i64 + 1, &prev));
    }
    out
}

#[test]
fn a_sealed_books_journal_verifies() {
    let c = chain(&[r#"{"a":1}"#, r#"{"b":2}"#, r#"{"c":3}"#]);
    assert_eq!(verify(&c), Ok(3));
    assert_eq!(c[1].prev_hash, c[0].hash);
}

#[test]
fn a_changed_body_breaks_the_chain_at_that_record() {
    let mut c = chain(&[r#"{"a":1}"#, r#"{"b":2}"#]);
    // one byte of the stored JSON
    c[1].body = r#"{"b":3}"#.into();
    assert_eq!(verify(&c), Err(ChainError::BadHash { seq: 2 }));
}

#[test]
fn a_removed_or_reordered_record_breaks_the_chain() {
    let c = chain(&[r#"{"a":1}"#, r#"{"b":2}"#, r#"{"c":3}"#]);
    let removed = vec![c[0].clone(), c[2].clone()];
    assert_eq!(
        verify(&removed),
        Err(ChainError::Gap {
            expected: 2,
            found: 3
        })
    );
    let mut swapped = c.clone();
    swapped.swap(1, 2);
    assert!(verify(&swapped).is_err());
}

/// X-DELTA-MONEY-APPS-10 (T2-15): the books journal shares the sales journal's limit, which its docs
/// called "no field can change unseen": a tail cut off, and a record rewritten with the hashes from
/// it on recomputed, both verify.
#[test]
fn x_delta_money_apps_10_a_cut_tail_and_a_rehashed_rewrite_verify() {
    let c = chain(&[r#"{"a":1}"#, r#"{"b":2}"#, r#"{"c":3}"#]);
    assert_eq!(verify(&c[..2]), Ok(2));
    let mut rewritten = c.clone();
    let mut r = rewritten[1].clone();
    r.body = r#"{"b":9}"#.into();
    rewritten[1] = seal(r, 2, &c[0].hash);
    let third = rewritten[2].clone();
    rewritten[2] = seal(third, 3, &rewritten[1].hash);
    assert_ne!(rewritten[1], c[1]);
    assert_eq!(verify(&rewritten), Ok(3));
}

#[test]
fn the_hash_covers_the_kind_and_the_day_too() {
    let mut c = chain(&[r#"{"a":1}"#]);
    c[0].kind = kind::INVOICE.into();
    assert_eq!(verify(&c), Err(ChainError::BadHash { seq: 1 }));
    let mut c = chain(&[r#"{"a":1}"#]);
    c[0].day = d("2026-10-02");
    assert_eq!(verify(&c), Err(ChainError::BadHash { seq: 1 }));
}

fn rent() -> Invoice {
    Invoice {
        id: "7".into(),
        supplier: "Rack Rental B.V.".into(),
        number: "WS-1001".into(),
        day: d("2026-10-01"),
        service_from: Some(d("2026-10-01")),
        service_to: Some(d("2026-10-31")),
        net: 51_400,
        vat: 0,
        treatment: Treatment::ReverseChargeEu,
        category: Category::Hosting,
        asset_id: None,
        paid: None,
        note: "rent October".into(),
    }
}

#[test]
fn a_payment_record_marks_its_invoice_paid() {
    let paid = invoices(
        &[(7, rent())],
        &[],
        &[Payment {
            invoice: 7,
            day: d("2026-10-05"),
        }],
    );
    assert_eq!(paid[0].paid, Some(d("2026-10-05")));
}

#[test]
fn a_storno_mirrors_the_invoice_on_its_own_day_and_keeps_the_original() {
    let out = invoices(
        &[(7, rent())],
        &[(
            d("2026-11-03"),
            Storno {
                cancels: 7,
                reason: "recorded twice".into(),
            },
        )],
        &[],
    );
    assert_eq!(out.len(), 2);
    assert_eq!(out[0], rent());
    let m = &out[1];
    assert_eq!(
        (m.net, m.day, m.number.as_str()),
        (-51_400, d("2026-11-03"), "STORNO WS-1001")
    );
    assert_eq!(m.id, "storno-7");
    assert_eq!(m.service_to, None, "it corrects in its own month");
}

#[test]
fn a_storno_of_an_unknown_record_is_ignored() {
    let out = invoices(
        &[(7, rent())],
        &[(
            d("2026-11-03"),
            Storno {
                cancels: 99,
                reason: "?".into(),
            },
        )],
        &[],
    );
    assert_eq!(out.len(), 1);
}

/// REVIEW28 C6-19: two stornos of one invoice (two writers at once) mirrored it twice, both with
/// the id `storno-7`: the expense and the input VAT went negative twice. An invoice is cancelled
/// once, by the first storno record.
#[test]
fn c6_19_two_stornos_of_one_invoice_mirror_it_once() {
    let storno = |day: &str, reason: &str| {
        (
            d(day),
            Storno {
                cancels: 7,
                reason: reason.into(),
            },
        )
    };
    let out = invoices(
        &[(7, rent())],
        &[
            storno("2026-11-03", "recorded twice"),
            storno("2026-11-03", "the same, from the other window"),
        ],
        &[],
    );
    assert_eq!(out.len(), 2, "the invoice and one mirror: {out:?}");
    assert_eq!(out[1].net, -51_400);
    assert_eq!(
        out[1].note, "recorded twice",
        "the first storno record stands"
    );
    let total: i64 = out.iter().map(|i| i.net).sum();
    assert_eq!(total, 0, "the invoice and its cancellation net to nothing");
    // two different invoices cancelled by one storno each are both mirrored
    let mut other = rent();
    other.number = "WS-1002".into();
    let out = invoices(
        &[(7, rent()), (8, other)],
        &[
            storno("2026-11-03", "a"),
            (
                d("2026-11-04"),
                Storno {
                    cancels: 8,
                    reason: "b".into(),
                },
            ),
        ],
        &[],
    );
    assert_eq!(out.len(), 4);
}
