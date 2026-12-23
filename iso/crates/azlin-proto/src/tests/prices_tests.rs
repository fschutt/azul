//! The price ladder: only ladders the operator's key signed count, a tier keeps its quota, a
//! customer keeps the price of the version they bought until a change with notice moves it, and
//! big tiers are sold only while the capacity covers their full quota.

use crate::master::Trust;
use crate::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server};
use crate::placement::sign::{key_trust, MapKey, Refusal};
use crate::prices::*;

const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
const DAY: i64 = 86_400;
const TB: u64 = 1_000_000_000_000;
const GB: u64 = 1_000_000_000;

fn anchored(key: &MapKey) -> Trust {
    key_trust(&[key.pin(0)], &[], &[key.root_row(T0)], false)
}

/// The user's ladder as version `version`, sold from `from`.
fn decided(version: u64, from: i64) -> Ladder {
    let mut l = seed("decided").expect("the decided seed");
    l.version = version;
    l.active_from = Some(from);
    l
}

fn with_price(mut l: Ladder, tier: &str, month: i64, year: i64) -> Ladder {
    let t = l.tiers.iter_mut().find(|t| t.id == tier).expect("tier");
    let p = t.prices.get_mut("EUR").expect("EUR");
    p.month_cents = month;
    p.year_cents = year;
    l
}

fn eur(l: &Ladder, tier: &str) -> TierPrice {
    l.tier(tier)
        .and_then(|t| t.price("EUR"))
        .cloned()
        .expect("price")
}

/// One server of `n` 16 TB disks in `state`.
fn one_server(n: u32, state: DiskState) -> ClusterMap {
    let mut m = ClusterMap::first("eu1", Rule::ONE_SERVER, T0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "ams1-s1".into(),
        sign_pubkey: "c2lnbg==".into(),
        state: Default::default(),
        cluster_addr: "10.0.0.1:7000".into(),
        public_url: "https://b1.example".into(),
    });
    for id in 1..=n {
        m.disks.push(Disk {
            id,
            server: 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state,
            weight_milli: 1000,
        });
    }
    m
}

fn sold(tiers: &[(&str, u64, u64)]) -> Sold {
    let mut s = Sold::default();
    for (id, drives, quota) in tiers {
        s.tiers.insert(
            id.to_string(),
            SoldTier {
                drives: *drives,
                quota_bytes: *quota,
            },
        );
    }
    s
}

#[test]
fn the_seeds_are_valid_drafts_and_the_default_one_is_the_frozen_ladder_function() {
    let seeds = seeds();
    let names: Vec<&str> = seeds.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["default", "decided", "strict", "competitive"]);
    let ids = |l: &Ladder| l.tiers.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    for l in &seeds {
        assert_eq!(l.validate(), Ok(()), "{}", l.name);
        assert_eq!(l.active_from, None, "{}: a seed is a draft", l.name);
        assert_eq!(l.sell_limit_permille, 1000, "never above physical capacity");
        for t in &l.tiers {
            assert_eq!(
                t.watch_fill,
                t.quota_bytes >= TB as i64,
                "{} {}",
                l.name,
                t.id
            );
        }
    }
    let default = &seeds[0];
    assert_eq!(
        ids(default),
        [
            "50GB", "100GB", "200GB", "500GB", "1TB", "2TB", "3TB", "5TB", "6TB", "10TB", "12TB",
            "20TB"
        ]
    );
    let frozen = crate::ladder::freeze(
        &crate::ladder::LadderParams::default(),
        &crate::ladder::competitors_2026_10_14(),
    )
    .expect("freeze");
    for f in &frozen {
        let p = eur(default, &crate::ladder::size_id(f.size_gb));
        assert_eq!((p.month_cents, p.year_cents), (f.month_cents, f.year_cents));
    }
    // what the default seed sells (a dev token server without a signed ladder, the finance
    // projection before one is signed) stays put when the competitor table grows
    // (tests/ladder_mirror.py --table-2026-10-14)
    let want = [
        ("50GB", 99, 749),
        ("100GB", 149, 1499),
        ("200GB", 249, 2949),
        ("500GB", 449, 4499),
        ("1TB", 899, 8649),
        ("2TB", 899, 8999),
        ("3TB", 1349, 13_499),
        ("5TB", 2199, 21_999),
        ("6TB", 2649, 24_199),
        ("10TB", 2999, 29_999),
        ("12TB", 3599, 35_999),
        ("20TB", 5999, 59_999),
    ];
    for (id, month, year) in want {
        let p = eur(default, id);
        assert_eq!((p.month_cents, p.year_cents), (month, year), "{id}");
    }
    for l in &seeds[1..] {
        assert_eq!(
            ids(l),
            ["100GB", "200GB", "500GB", "1TB", "2TB", "5TB", "10TB", "20TB"],
            "{}: the fixed ladders share their tier ids",
            l.name
        );
    }
    let d = &seeds[1];
    let want = [
        ("100GB", 149, 1499),
        ("200GB", 249, 2499),
        ("500GB", 549, 5999),
        ("1TB", 599, 5999),
        ("2TB", 1199, 11999),
        ("5TB", 2899, 28900),
        ("10TB", 5699, 56900),
        ("20TB", 10999, 109900),
    ];
    for (id, month, year) in want {
        let p = eur(d, id);
        assert_eq!((p.month_cents, p.year_cents), (month, year), "{id}");
        assert!(
            !d.tier(id).expect("tier").yearly_only,
            "{id}: monthly AND yearly"
        );
    }
    let strict = &seeds[2];
    assert_eq!(eur(strict, "1TB").year_cents, 10999);
    assert_eq!(eur(strict, "20TB").month_cents, 18900);
    let competitive = &seeds[3];
    assert!(competitive.tier("1TB").expect("1TB").yearly_only);
    assert!(!competitive.tier("500GB").expect("500GB").yearly_only);
}

#[test]
fn a_tier_is_found_by_its_id_as_people_type_it_and_priced_by_months() {
    assert_eq!(normalize_id(" 1 tb "), "1TB");
    let l = decided(1, T0);
    let t = l.tier("1TB").expect("1TB");
    assert_eq!(t.amount_cents("EUR", 1), Some(599));
    assert_eq!(t.amount_cents("EUR", 3), Some(3 * 599));
    assert_eq!(t.amount_cents("EUR", 12), Some(5999));
    assert_eq!(t.amount_cents("EUR", 24), Some(2 * 5999));
    assert_eq!(t.amount_cents("USD", 12), None, "no USD price");
    let c = seed("competitive").expect("seed");
    let yearly = c.tier("1TB").expect("1TB");
    assert_eq!(yearly.amount_cents("EUR", 3), None, "yearly only");
    assert_eq!(yearly.amount_cents("EUR", 12), Some(5999));
}

#[test]
fn a_ladder_signed_by_the_operator_key_verifies() {
    let key = MapKey::generate(0);
    let l = decided(1, T0);
    let row = sign_ladder(&key, &l, T0).expect("signs");
    assert_eq!(row.version, 1);
    assert_eq!(row.key_gen, Some(0));
    let got = verify_ladder(&anchored(&key), &row, T0);
    assert_eq!(got, Ok(l));
}

#[test]
fn an_unsigned_ladder_row_is_refused() {
    let key = MapKey::generate(0);
    let mut row = sign_ladder(&key, &decided(1, T0), T0).expect("signs");
    row.sig = None;
    row.key_gen = None;
    assert_eq!(
        verify_ladder(&anchored(&key), &row, T0),
        Err(Refusal::Unsigned)
    );
    // without a trusted operator key nothing counts, signed or not
    let row = sign_ladder(&key, &decided(1, T0), T0).expect("signs");
    let nobody = key_trust(&[], &[], &[], false);
    assert_eq!(verify_ladder(&nobody, &row, T0), Err(Refusal::NoTrustedKey));
}

#[test]
fn a_ladder_whose_prices_a_turso_writer_changed_does_not_verify() {
    let key = MapKey::generate(0);
    let trust = anchored(&key);
    let row = sign_ladder(&key, &decided(1, T0), T0).expect("signs");
    // a cheaper 20 TB tier written over the signed body
    let cheap = with_price(decided(1, T0), "20TB", 99, 990);
    let mut forged = row.clone();
    forged.body = serde_json::to_string(&cheap).expect("json");
    assert_eq!(
        verify_ladder(&trust, &forged, T0),
        Err(Refusal::HashMismatch)
    );
    // the hash made to match: the signature is still the old body's
    forged.hash = ladder_hash_hex(&cheap);
    assert_eq!(
        verify_ladder(&trust, &forged, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
    // a zero price is not even a ladder
    let zero = with_price(decided(1, T0), "100GB", 0, 0);
    forged.body = serde_json::to_string(&zero).expect("json");
    assert!(matches!(
        verify_ladder(&trust, &forged, T0),
        Err(Refusal::BadBody { .. })
    ));
}

#[test]
fn a_ladder_signed_by_a_key_the_server_does_not_trust_is_refused() {
    let key = MapKey::generate(0);
    let other = MapKey::generate(0);
    let row = sign_ladder(&other, &decided(1, T0), T0).expect("signs");
    assert_eq!(
        verify_ladder(&anchored(&key), &row, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
    let later = MapKey::generate(1);
    let row = sign_ladder(&later, &decided(1, T0), T0).expect("signs");
    assert_eq!(
        verify_ladder(&anchored(&key), &row, T0),
        Err(Refusal::UntrustedKey { key_gen: 1 })
    );
}

#[test]
fn a_zero_price_a_missing_currency_or_a_duplicate_tier_is_invalid() {
    let ok = decided(1, T0);
    assert_eq!(ok.validate(), Ok(()));
    assert!(with_price(ok.clone(), "1TB", 0, 5999).validate().is_err());
    assert!(with_price(ok.clone(), "1TB", 599, 0).validate().is_err());
    assert!(with_price(ok.clone(), "1TB", 599, MAX_PRICE_CENTS + 1)
        .validate()
        .is_err());
    let mut no_eur = ok.clone();
    no_eur.tiers[0].prices.clear();
    assert!(
        no_eur.validate().is_err(),
        "the ladder's currency is required"
    );
    let mut twice = ok.clone();
    let first = twice.tiers[0].clone();
    twice.tiers.push(first);
    assert!(twice.validate().is_err());
    let mut empty = ok.clone();
    empty.tiers[1].quota_bytes = 0;
    assert!(empty.validate().is_err());
    let mut method = ok.clone();
    method.tiers[2].methods = vec!["barter".into()];
    assert!(method.validate().is_err());
    let mut over = ok.clone();
    over.sell_limit_permille = 1001;
    assert!(over.validate().is_err(), "never above physical capacity");
    let mut window = ok.clone();
    window.active_until = Some(T0 - 1);
    assert!(window.validate().is_err(), "until before from");
    let key = MapKey::generate(0);
    let bad = with_price(ok, "1TB", 0, 5999);
    assert!(
        sign_ladder(&key, &bad, T0).is_err(),
        "a key never signs a bad ladder"
    );
}

#[test]
fn a_tier_id_keeps_its_quota_across_versions() {
    let v1 = decided(1, T0);
    let mut v2 = decided(2, T0 + DAY);
    assert_eq!(check_successor(std::slice::from_ref(&v1), &v2), Ok(()));
    v2.tiers[3].quota_bytes = 2 * TB as i64;
    assert!(check_successor(std::slice::from_ref(&v1), &v2).is_err());
    // a new size is a new tier id
    let mut v3 = decided(3, T0 + DAY);
    let mut three = v3.tiers[3].clone();
    three.id = "3TB".into();
    three.quota_bytes = 3 * TB as i64;
    v3.tiers.push(three);
    assert_eq!(check_successor(std::slice::from_ref(&v1), &v3), Ok(()));
    let again = decided(1, T0 + DAY);
    assert!(
        check_successor(std::slice::from_ref(&v1), &again).is_err(),
        "versions only grow"
    );
}

fn signed_book(key: &MapKey, ladders: &[Ladder], changes: &[PriceChange]) -> Book {
    let rows: Vec<LadderRow> = ladders
        .iter()
        .map(|l| sign_ladder(key, l, T0).expect("signs"))
        .collect();
    let crows: Vec<ChangeRow> = changes
        .iter()
        .map(|c| sign_change(key, c, T0).expect("signs"))
        .collect();
    let (book, refused) = Book::from_rows(&anchored(key), &rows, &crows, T0);
    assert!(refused.is_empty(), "{refused:?}");
    book
}

#[test]
fn the_active_ladder_is_the_newest_signed_one_that_has_started() {
    let key = MapKey::generate(0);
    let mut v3 = decided(3, T0 + 20 * DAY);
    v3.active_until = Some(T0 + 25 * DAY);
    let book = signed_book(&key, &[decided(1, T0), decided(2, T0 + 10 * DAY), v3], &[]);
    let at = |t: i64| book.active(t).map(|l| l.version);
    assert_eq!(at(T0 - 1), None, "nothing before the first starts");
    assert_eq!(at(T0 + DAY), Some(1));
    assert_eq!(at(T0 + 11 * DAY), Some(2));
    assert_eq!(at(T0 + 21 * DAY), Some(3));
    assert_eq!(
        at(T0 + 26 * DAY),
        Some(2),
        "a ladder past its end gives way"
    );
}

#[test]
fn a_refused_newest_row_falls_back_to_the_last_good_version() {
    let key = MapKey::generate(0);
    let other = MapKey::generate(0);
    let good = sign_ladder(&key, &decided(1, T0), T0).expect("signs");
    let mut unsigned = sign_ladder(&key, &decided(2, T0), T0).expect("signs");
    unsigned.sig = None;
    let forged = sign_ladder(&other, &decided(3, T0), T0).expect("signs");
    let rows = [good, unsigned, forged];
    let (book, refused) = Book::from_rows(&anchored(&key), &rows, &[], T0 + DAY);
    assert_eq!(book.active(T0 + DAY).map(|l| l.version), Some(1));
    let ids: Vec<u64> = refused.iter().map(|r| r.id).collect();
    assert_eq!(ids, [2, 3]);
    assert_eq!(refused[0].refusal, Refusal::Unsigned);
}

#[test]
fn a_tier_id_is_its_size_so_no_signed_version_can_change_a_quota() {
    let key = MapKey::generate(0);
    let mut v2 = decided(2, T0 + DAY);
    v2.tiers[7].quota_bytes = 40 * TB as i64;
    assert!(v2.validate().is_err(), "20TB with 40 TB");
    assert!(sign_ladder(&key, &v2, T0).is_err(), "never signed");
    // the operator's signature over other bytes counts nowhere
    let good = sign_ladder(&key, &decided(1, T0), T0).expect("signs");
    let mut forged = sign_ladder(&key, &decided(2, T0 + DAY), T0).expect("signs");
    forged.body = serde_json::to_string(&v2).expect("json");
    let (book, refused) = Book::from_rows(&anchored(&key), &[good, forged], &[], T0 + 2 * DAY);
    assert_eq!(book.active(T0 + 2 * DAY).map(|l| l.version), Some(1));
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].id, 2);
}

fn change(from: u64, to: u64, announced: i64, effective: i64) -> PriceChange {
    PriceChange {
        id: 1,
        from_version: from,
        to_version: to,
        tiers: Vec::new(),
        announced_at: announced,
        effective_at: effective,
        note: String::new(),
    }
}

#[test]
fn a_price_increase_for_existing_customers_needs_the_notice_period() {
    let v1 = decided(1, T0);
    let v2 = with_price(decided(2, T0 + DAY), "1TB", 699, 6999);
    let short = change(1, 2, T0, T0 + 30 * DAY);
    assert!(
        check_change(&short, &v1, &v2).is_err(),
        "30 days is too short"
    );
    let ok = change(1, 2, T0, T0 + NOTICE_DAYS.to_i64() * DAY);
    assert_eq!(check_change(&ok, &v1, &v2), Ok(()));
    // cheaper for everyone: at once
    let cheaper = with_price(decided(3, T0 + DAY), "1TB", 499, 4999);
    let now = change(1, 3, T0, T0);
    assert_eq!(check_change(&now, &v1, &cheaper), Ok(()));
    // a tier the new version no longer sells ends the old price: that needs notice too
    let mut dropped = decided(4, T0 + DAY);
    dropped.tiers.retain(|t| t.id != "20TB");
    assert!(check_change(&change(1, 4, T0, T0 + DAY), &v1, &dropped).is_err());
}

#[test]
fn a_lock_keeps_its_price_until_a_scheduled_change_takes_effect() {
    let key = MapKey::generate(0);
    let v2 = with_price(decided(2, T0 + DAY), "1TB", 699, 6999);
    let effective = T0 + 5 * DAY + NOTICE_DAYS.to_i64() * DAY;
    let book = signed_book(
        &key,
        &[decided(1, T0), v2],
        &[change(1, 2, T0 + 5 * DAY, effective)],
    );
    // a new customer pays version 2, the customer of version 1 keeps 5.99
    assert_eq!(book.active(T0 + 2 * DAY).map(|l| l.version), Some(2));
    let before = book.locked(1, "1TB", "EUR", T0 + 10 * DAY).expect("held");
    assert_eq!(before.version, 1);
    assert_eq!(before.price.month_cents, 599);
    let next = before.next.expect("the scheduled change is shown");
    assert_eq!((next.version, next.effective_at), (2, effective));
    assert_eq!(next.price.month_cents, 699);
    let after = book.locked(1, "1TB", "EUR", effective + 1).expect("held");
    assert_eq!((after.version, after.price.month_cents), (2, 699));
    assert!(after.next.is_none());
    let scheduled = book.scheduled(T0 + 10 * DAY);
    assert_eq!(scheduled.len(), 1);
    assert!(book.scheduled(effective + 1).is_empty());
}

#[test]
fn a_lock_gets_the_current_price_when_that_is_lower() {
    let key = MapKey::generate(0);
    let v2 = with_price(decided(2, T0 + DAY), "1TB", 499, 4999);
    let book = signed_book(&key, &[decided(1, T0), v2], &[]);
    let l = book.locked(1, "1TB", "EUR", T0 + 2 * DAY).expect("held");
    assert_eq!((l.price.month_cents, l.price.year_cents), (499, 4999));
    assert_eq!(l.version, 2, "the version whose price it pays");
}

#[test]
fn a_lock_of_a_tier_a_later_ladder_dropped_renews_until_a_change_ends_it() {
    let key = MapKey::generate(0);
    let mut v2 = decided(2, T0 + DAY);
    v2.tiers.retain(|t| t.id != "20TB");
    let effective = T0 + NOTICE_DAYS.to_i64() * DAY;
    let book = signed_book(&key, &[decided(1, T0), v2], &[change(1, 2, T0, effective)]);
    let held = book.locked(1, "20TB", "EUR", T0 + 2 * DAY).expect("held");
    assert_eq!(held.price.year_cents, 109_900);
    assert_eq!(
        book.locked(1, "20TB", "EUR", effective),
        None,
        "the tier ended"
    );
}

#[test]
fn the_capacity_of_one_server_is_four_sixths_of_its_disks_that_take_data() {
    let c = capacity_of(&one_server(12, DiskState::In));
    assert_eq!(c.usable_bytes, 128 * TB);
    assert_eq!(c.stage, "one-server");
    assert_eq!(c.in_disks, 12);
    let mut m = one_server(12, DiskState::In);
    m.disks[11].state = DiskState::Draining;
    m.disks[10].state = DiskState::BurnIn;
    let c = capacity_of(&m);
    assert_eq!(c.in_disks, 10);
    assert_eq!(c.usable_bytes, 10 * 16_000 * GB * 4 / 6);
}

#[test]
fn the_capacity_gate_closes_a_tier_whose_full_quota_no_longer_fits() {
    let l = decided(1, T0);
    let c = capacity_of(&one_server(12, DiskState::In));
    let s = sold(&[
        ("1TB", 60, 60 * TB),
        ("20TB", 2, 40 * TB),
        ("10TB", 1, 10 * TB),
    ]);
    assert_eq!(s.total(), 110 * TB);
    let g = gate(&l, Some(&c), &s);
    assert_eq!(g.limit_bytes, 128 * TB);
    assert_eq!(g.free_bytes, 18 * TB);
    assert_eq!(g.state("20TB"), TierState::Closed(Closed::CapacityFull));
    assert_eq!(g.state("10TB"), TierState::Open);
    assert_eq!(g.state("100GB"), TierState::Open);
    // full to the last bit: nothing more is sold
    let full = sold(&[("1TB", 128, 128 * TB)]);
    let g = gate(&l, Some(&c), &full);
    assert_eq!(g.state("100GB"), TierState::Closed(Closed::CapacityFull));
    assert_eq!(g.state("NOPE"), TierState::Closed(Closed::NotSold));
}

/// TESTREVIEW27 (prices_tests.rs:491): the gate's edge. A tier whose full quota fills the limit
/// to the byte is open; one byte more sold and it is closed.
#[test]
fn a_tier_that_fits_to_the_byte_is_open_and_one_byte_more_is_not() {
    let l = decided(1, T0);
    let c = capacity_of(&one_server(12, DiskState::In));
    let limit = gate(&l, Some(&c), &Sold::default()).limit_bytes;
    let tb = l
        .tiers
        .iter()
        .find(|t| t.id == "1TB")
        .map(|t| u64::try_from(t.quota_bytes).unwrap())
        .expect("a 1TB tier");
    let exact = sold(&[("100GB", 1, limit - tb)]);
    assert_eq!(gate(&l, Some(&c), &exact).state("1TB"), TierState::Open);
    let over = sold(&[("100GB", 1, limit - tb + 1)]);
    assert_eq!(
        gate(&l, Some(&c), &over).state("1TB"),
        TierState::Closed(Closed::CapacityFull)
    );
}

#[test]
fn without_a_trusted_map_every_tier_is_closed() {
    let l = decided(1, T0);
    let g = gate(&l, None, &Sold::default());
    for t in &l.tiers {
        assert_eq!(
            g.state(&t.id),
            TierState::Closed(Closed::CapacityUnknown),
            "{}",
            t.id
        );
    }
    assert!(!g.growth_alert);
}

#[test]
fn the_growth_alert_fires_when_sold_quota_passes_seventy_percent_of_the_limit() {
    let l = decided(1, T0);
    let c = capacity_of(&one_server(12, DiskState::In));
    let below = gate(&l, Some(&c), &sold(&[("1TB", 89, 89 * TB)]));
    assert!(!below.growth_alert, "{} permille", below.used_permille);
    let above = gate(&l, Some(&c), &sold(&[("1TB", 90, 90 * TB)]));
    assert!(above.growth_alert, "{} permille", above.used_permille);
    assert_eq!(above.used_permille, 703);
}

fn samples(points: &[(i64, u64)]) -> Vec<FillSample> {
    points
        .iter()
        .map(|(day, permille)| FillSample {
            at: T0 + day * DAY,
            stored_bytes: 10 * TB * permille / 1000,
            quota_bytes: 10 * TB,
        })
        .collect()
}

#[test]
fn the_fill_alert_fires_when_a_big_tier_trends_toward_full() {
    let l = decided(1, T0);
    let now = T0 + 30 * DAY;
    let flat = fill_trend(&samples(&[(0, 300), (15, 300), (30, 300)]), now).expect("trend");
    assert_eq!(flat.permille, 300);
    assert_eq!(flat.days_to_full, None);
    assert!(!fill_alert(&l, &flat));
    let rising = fill_trend(&samples(&[(0, 400), (30, 550)]), now).expect("trend");
    assert_eq!(rising.per_30_days_permille, 150);
    assert_eq!(rising.days_to_full, Some(90));
    assert!(fill_alert(&l, &rising), "full within 90 days");
    let high = fill_trend(&samples(&[(0, 600), (30, 600)]), now).expect("trend");
    assert!(fill_alert(&l, &high), "past the ladder's fill alert");
    assert!(fill_trend(&[], now).is_none());
}

#[test]
fn a_competitor_table_counts_only_as_the_operator_signed_it() {
    let key = MapKey::generate(0);
    let table = crate::ladder::seed_competitors();
    let row = sign_competitors(&key, &table, T0).expect("signs");
    assert_eq!(
        verify_competitors(&anchored(&key), &row, T0),
        Ok(table.clone())
    );
    let mut cheaper = table.clone();
    if let Some(p) = cheaper.plans.first_mut() {
        p.month_cents = Some(1);
    }
    let mut forged = row.clone();
    forged.body = serde_json::to_string(&cheaper).expect("json");
    forged.hash = crate::hex(blake3::hash(&competitors_canonical(&cheaper)).as_bytes());
    assert_eq!(
        verify_competitors(&anchored(&key), &forged, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
}

#[test]
fn a_node_reports_its_buckets_by_quota_without_naming_one() {
    let classes = quota_classes([
        (TB as i64, 300 * GB),
        (TB as i64, 500 * GB),
        (100 * GB as i64, 0),
    ]);
    assert_eq!(
        classes,
        [
            QuotaClass {
                quota_bytes: 100 * GB as i64,
                buckets: 1,
                stored_bytes: 0
            },
            QuotaClass {
                quota_bytes: TB as i64,
                buckets: 2,
                stored_bytes: 800 * GB
            },
        ]
    );
    let many = quota_classes((1..=100).map(|i| (i * GB as i64, 0)));
    assert_eq!(many.len(), MAX_QUOTA_CLASSES);
}

// ---- prices in other currencies, frozen at signing ----

use azul_pay_methods::currency::{CurrencyConverter, ECB_DATE, ECB_SOURCE};

fn frozen(l: &Ladder, currencies: &[&str]) -> Ladder {
    let list: Vec<String> = currencies.iter().map(|c| c.to_string()).collect();
    freeze_currencies(l, &CurrencyConverter::default(), &list).expect("frozen")
}

fn in_cur(l: &Ladder, tier: &str, cur: &str) -> (i64, i64) {
    let p = l.tier(tier).and_then(|t| t.price(cur)).expect("a price");
    (p.month_cents, p.year_cents)
}

#[test]
fn a_ladder_frozen_into_other_currencies_has_their_price_points_and_names_its_rates() {
    let l = frozen(&decided(1, T0), &["PLN", "CHF", "JPY"]);
    // 1TB: 5.99 / 59.99 EUR at 4.37 zloty, 0.9272 francs, 177.82 yen per euro
    assert_eq!(in_cur(&l, "1TB", "PLN"), (2599, 26_199));
    assert_eq!(in_cur(&l, "1TB", "CHF"), (560, 5590));
    assert_eq!(in_cur(&l, "1TB", "JPY"), (1100, 11_000));
    assert_eq!(
        in_cur(&l, "1TB", "EUR"),
        (599, 5999),
        "the euro row stays as it was"
    );
    let pln = l.rates.get("PLN").expect("the zloty's rate");
    assert_eq!(
        (pln.per_eur_micro, pln.date.as_str(), pln.source.as_str()),
        (4_370_000, ECB_DATE, ECB_SOURCE)
    );
    assert!(
        !l.rates.contains_key("EUR"),
        "the euro is the unit, not a rate"
    );
    assert_eq!(l.validate(), Ok(()));
}

#[test]
fn freezing_again_starts_from_the_euro_row_and_keeps_only_the_named_currencies() {
    let once = frozen(&decided(1, T0), &["PLN", "CHF"]);
    let conv = CurrencyConverter::default()
        .with_rate("PLN", 4_500_000, "2026-11-02", "the operator")
        .expect("rate");
    let again = freeze_currencies(&once, &conv, &["PLN".to_string()]).expect("frozen");
    // 5.99 x 4.5 = 26.955 -> 26.99; from the euro price, never from the old zloty price
    assert_eq!(in_cur(&again, "1TB", "PLN"), (2699, 26_999));
    assert!(
        again.tier("1TB").and_then(|t| t.price("CHF")).is_none(),
        "CHF was not named again"
    );
    assert_eq!(again.rates.keys().collect::<Vec<_>>(), ["PLN"]);
    assert_eq!(again.rates["PLN"].date, "2026-11-02");
}

#[test]
fn a_yearly_only_tier_stays_yearly_only_in_every_currency() {
    let mut l = decided(1, T0);
    let t = l.tiers.iter_mut().find(|t| t.id == "20TB").expect("20TB");
    t.yearly_only = true;
    if let Some(p) = t.prices.get_mut("EUR") {
        p.month_cents = 0;
    }
    let l = frozen(&l, &["SEK"]);
    let (month, year) = in_cur(&l, "20TB", "SEK");
    assert_eq!(month, 0);
    assert!(year > 0);
    assert_eq!(l.validate(), Ok(()));
}

#[test]
fn a_currency_the_converter_does_not_know_or_a_ladder_not_in_euros_is_not_frozen() {
    let unknown = freeze_currencies(
        &decided(1, T0),
        &CurrencyConverter::default(),
        &["XYZ".to_string()],
    );
    assert!(matches!(unknown, Err(PriceError::Invalid(why)) if why.contains("XYZ")));
    let mut dollars = decided(1, T0);
    dollars.currency = "USD".into();
    for t in dollars.tiers.iter_mut() {
        let p = t.prices.remove("EUR").expect("EUR");
        t.prices.insert("USD".into(), p);
    }
    assert!(freeze_currencies(
        &dollars,
        &CurrencyConverter::default(),
        &["PLN".to_string()]
    )
    .is_err());
}

#[test]
fn a_frozen_row_without_its_rate_or_outside_its_converted_range_is_invalid() {
    let l = frozen(&decided(1, T0), &["PLN"]);
    let mut no_rate = l.clone();
    no_rate.rates.clear();
    assert!(
        no_rate.validate().is_err(),
        "a frozen row names the rate that made it"
    );
    // 0.50 EUR is the smallest price: 2.19 zloty at 4.37, so 1.00 zloty is a typo
    let mut tiny = l.clone();
    if let Some(p) = tiny.tiers[0].prices.get_mut("PLN") {
        p.month_cents = 100;
    }
    assert!(tiny.validate().is_err());
    // the range is the euro range converted: 399 999 forint (39 999 900 fillér) is a fine
    // yearly price although it is above the euro's largest number of cents
    let forint = frozen(&decided(1, T0), &["HUF"]);
    assert_eq!(forint.validate(), Ok(()));
    assert_eq!(in_cur(&forint, "20TB", "HUF").1, 39_999_900);
}

#[test]
fn the_rates_are_signed_with_the_prices() {
    let key = MapKey::generate(0);
    let l = frozen(&decided(1, T0), &["PLN", "CHF"]);
    let row = sign_ladder(&key, &l, T0).expect("signs");
    assert_eq!(verify_ladder(&anchored(&key), &row, T0), Ok(l.clone()));
    // a Turso writer who changes a rate changes the signed document
    let mut forged = l.clone();
    if let Some(r) = forged.rates.get_mut("PLN") {
        r.per_eur_micro = 1_000_000;
    }
    assert_ne!(ladder_hash_hex(&forged), ladder_hash_hex(&l));
    let mut row2 = row.clone();
    row2.body = serde_json::to_string(&forged).expect("json");
    assert_eq!(
        verify_ladder(&anchored(&key), &row2, T0),
        Err(Refusal::HashMismatch)
    );
    // a ladder without other currencies has no rates in its JSON at all
    let plain = serde_json::to_value(decided(1, T0)).expect("json");
    assert!(plain.get("rates").is_none(), "{plain}");
}

#[test]
fn a_renewal_in_zloty_keeps_its_zloty_price_and_gets_todays_when_lower() {
    let key = MapKey::generate(0);
    let v1 = frozen(&decided(1, T0), &["PLN"]);
    let conv = CurrencyConverter::default()
        .with_rate("PLN", 4_100_000, "2026-11-02", "the operator")
        .expect("rate");
    let mut v2 =
        freeze_currencies(&decided(2, T0 + DAY), &conv, &["PLN".to_string()]).expect("frozen");
    v2.version = 2;
    let book = signed_book(&key, &[v1.clone(), v2.clone()], &[]);
    let held = book.locked(1, "1TB", "PLN", T0 + 2 * DAY).expect("held");
    // version 2's zloty prices are lower (4.10 per euro): a lock never pays more than today
    assert_eq!(held.price.month_cents, in_cur(&v2, "1TB", "PLN").0);
    assert!(held.price.month_cents < in_cur(&v1, "1TB", "PLN").0);
    assert!(
        book.locked(1, "1TB", "SEK", T0 + 2 * DAY).is_none(),
        "no zloty-less currency invented"
    );
}
