use super::*;

/// The entry of the golden hash below: a French consumer's yearly 1 TB plan through the OSS.
fn golden() -> Entry {
    Entry {
        seq: 1,
        day: Day::parse("2026-10-10").expect("a day"),
        kind: Kind::Sale,
        checkout_id: "ck_test".into(),
        event_id: Some(7),
        provider: None,
        method: Some("sepa".into()),
        provider_ref: Some("PM1".into()),
        country: Country::parse("FR").expect("FR"),
        scheme: Scheme::Oss,
        rate_permille: 200,
        gross: 4990,
        net: 4158,
        vat: 832,
        month: Month::new(2026, 10),
        quarter: Quarter::new(2026, 4),
        corrects_period: None,
        evidence: Evidence::decode("FR,FR,LT").expect("evidence"),
        rule: Rule::TwoItems,
        conflict: true,
        service: "Azlin Storage 1TB, 12 months".into(),
        vat_id: None,
        charged: None,
        prev_hash: GENESIS.into(),
        hash: String::new(),
    }
}

/// Three sealed entries in a row.
fn chain() -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for seq in 1..=3 {
        let mut e = golden();
        e.gross = 4990 * seq;
        let prev = out.last().map(|p| p.hash.clone());
        out.push(seal(e, seq, prev.as_deref().unwrap_or(GENESIS)));
    }
    out
}

#[test]
fn the_canonical_form_and_its_hash_never_change() {
    // computed once, independently, from the documented layout; a change here breaks every
    // journal already booked
    let e = seal(golden(), 1, GENESIS);
    let want = "fbda536663a6aeccab894d8380c289b43697abe82ab9b7dd585bbd8724295115";
    assert_eq!(e.hash, want);
    assert_eq!(e.compute_hash(), want);
    let canonical = e.canonical();
    let fields: Vec<&str> = canonical.split('\u{1f}').collect();
    assert_eq!(fields.len(), 23);
    assert_eq!(fields[0], "azlin-tax-journal-v1");
    assert_eq!(fields[18], "FR,FR,LT");
}

#[test]
fn a_sealed_chain_verifies() {
    let entries = chain();
    assert_eq!(entries[0].prev_hash, GENESIS);
    assert_eq!(entries[1].prev_hash, entries[0].hash);
    assert_eq!(verify(&entries), Ok(3));
    assert_eq!(verify(&[]), Ok(0));
    assert_eq!(verify_from(&entries[1..], 2, &entries[0].hash), Ok(2));
    for e in &entries {
        assert_eq!(e.hash.len(), 64);
        let lower_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        assert!(e.hash.bytes().all(lower_hex));
    }
}

#[test]
fn changing_any_booked_field_breaks_that_entrys_hash() {
    let changes: [fn(&mut Entry); 8] = [
        |e| e.gross += 1,
        |e| e.vat -= 1,
        |e| e.country = Country::DE,
        |e| e.day = e.day.plus(1),
        |e| e.scheme = Scheme::Domestic,
        |e| e.evidence.instrument = None,
        |e| e.service.push('!'),
        |e| e.conflict = !e.conflict,
    ];
    for change in changes {
        let mut entries = chain();
        change(&mut entries[1]);
        assert_eq!(verify(&entries), Err(ChainError::BadHash { seq: 2 }));
    }
}

#[test]
fn a_removed_moved_or_forged_entry_is_found() {
    let entries = chain();
    let removed = vec![entries[0].clone(), entries[2].clone()];
    let gap = ChainError::Gap {
        expected: 2,
        found: 3,
    };
    assert_eq!(verify(&removed), Err(gap.clone()));
    let moved = vec![entries[0].clone(), entries[2].clone(), entries[1].clone()];
    assert_eq!(verify(&moved), Err(gap));
    // a forger re-seals entry 2 with another amount: entry 3 no longer follows it
    let mut forged = entries.clone();
    let mut e = forged[1].clone();
    e.gross = 1;
    forged[1] = seal(e, 2, &entries[0].hash);
    assert_eq!(verify(&forged), Err(ChainError::BadLink { seq: 3 }));
}

/// X-DELTA-MONEY-APPS-10 (T2-15): what `verify` cannot find, which the docs of the two journals
/// said it proves ("no entry was changed, removed, inserted or reordered"): a tail that was cut off,
/// and a rewrite whose hashes from the edited entry on were recomputed (the algorithm is public, the
/// chain has no key). Both verify. The anchor that would find them is outside this crate.
#[test]
fn x_delta_money_apps_10_a_cut_tail_and_a_rehashed_rewrite_verify() {
    let entries = chain();
    // the last entry cut off: what is left is a chain
    assert_eq!(verify(&entries[..2]), Ok(2));
    assert_eq!(verify(&entries[..1]), Ok(1));
    // entry 2 rewritten and the hashes from it on recomputed
    let mut rewritten = entries.clone();
    let mut e = rewritten[1].clone();
    e.gross = 1;
    rewritten[1] = seal(e, 2, &entries[0].hash);
    let third = rewritten[2].clone();
    rewritten[2] = seal(third, 3, &rewritten[1].hash);
    assert_ne!(rewritten[1], entries[1]);
    assert_eq!(verify(&rewritten), Ok(3));
}

/// The first block of `//!` lines of a source file, as one line of text.
fn module_docs(source: &str) -> String {
    source
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .map(|l| l.trim_start_matches("//!").trim())
        .collect::<Vec<_>>()
        .join(" ")
}

/// X-DELTA-MONEY-APPS-10: the docs of the sales journal and of the books journal did not claim less
/// than the test above shows (T2-15 reworded the plan only). Fails on the text they had: "proves no
/// entry was changed, removed, inserted or reordered" and "no field can change unseen".
#[test]
fn x_delta_money_apps_10_the_docs_of_the_two_chains_do_not_claim_what_verify_cannot_prove() {
    let sources = [
        ("journal.rs", include_str!("../journal.rs")),
        ("books.rs", include_str!("../books.rs")),
    ];
    for (file, source) in sources {
        let docs = module_docs(source);
        for claim in ["proves no entry was changed", "can change unseen"] {
            assert!(!docs.contains(claim), "{file} claims {claim:?}: {docs}");
        }
        for said in ["tail", "T2-15"] {
            assert!(
                docs.contains(said),
                "{file} says nothing of {said:?}, the limit of the chain: {docs}"
            );
        }
    }
}

#[test]
fn kinds_and_schemes_round_trip_through_their_names() {
    for k in [Kind::Sale, Kind::Reversal, Kind::VoucherSale] {
        assert_eq!(Kind::parse(k.as_str()), Some(k));
    }
    for s in [
        Scheme::Domestic,
        Scheme::Oss,
        Scheme::NonEu,
        Scheme::ReverseCharge,
    ] {
        assert_eq!(Scheme::parse(s.as_str()), Some(s));
    }
    assert_eq!(Scheme::NonEu.as_str(), "non_eu");
    assert_eq!(Kind::VoucherSale.as_str(), "voucher_sale");
}
