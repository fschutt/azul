//! The prices of a storage operator on a computer that knows its root key: which map key may sign them, which one ended, and what a
//! server can change in an answer before nothing is shown any more.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use azlin_cluster_map::{
    fixture,
    keys::{KeyRow, MapKey, Uses},
    prices::{PriceAnchor, SignedList, SignedPrices, SignerSeen},
};
use azlin_contract::PriceLadder;
use azul_crypto::{sig::SigSet, Policy};
use azul_storage::keyring::{KeyringStore, MemoryKeyring};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use super::{
    json as reply,
    operators::{party, Of, Party},
    Fake,
};
use crate::{
    operators::test_cluster,
    prices::{self, SeenSigners, Seller},
    token::TokenError,
    TokenServer,
};

const NOW: i64 = 1_800_000_000;
/// When the map keys of these tests begin.
const T0: i64 = 1_790_000_000;

/// Who signs for the operators of the tests: the root key of the fixtures, from map key `lowest` on.
pub(super) fn anchor(lowest: u32) -> PriceAnchor {
    PriceAnchor {
        issuer: fixture::issuer(),
        lowest,
    }
}

fn seller() -> Seller {
    Seller::operator(party("Nordlicht", "nord.example").card.trust()).unwrap()
}

fn seen(gen: u32) -> SignerSeen {
    SignerSeen {
        gen,
        key: fixture::map_key(gen).public().map_key_id(),
    }
}

fn ladder(version: u64, year_cents: i64) -> PriceLadder {
    serde_json::from_value(json!({
        "version": version, "name": "default", "currency": "EUR", "active_from": 1_700_000_000,
        "tiers": [{"id": "100GB", "quota_bytes": 100_000_000_000_i64,
            "prices": {"EUR": {"month_cents": 199, "year_cents": year_cents}}}],
        "sell_limit_permille": 1000, "growth_alert_permille": 700, "fill_alert_permille": 800,
    }))
    .unwrap()
}

fn row(key: &MapKey) -> KeyRow {
    fixture::vouched(key, T0)
}

/// `ladder` as `azctl prices` signs it with map key `gen`.
fn list(ladder: &PriceLadder, gen: u32) -> SignedList {
    SignedList {
        key_gen: gen,
        sig: fixture::map_key(gen)
            .sign_prices(&ladder.canonical())
            .unwrap(),
        body: serde_json::to_string(ladder).unwrap(),
    }
}

fn text(prices: &SignedPrices) -> Value {
    json!(STANDARD.encode(prices.to_bytes().unwrap()))
}

/// An answer with one tier, signed by map key `gen`.
fn tiers_by(year_cents: u64, gen: u32) -> Value {
    let signed = SignedPrices::of(
        vec![list(&ladder(3, 1990), gen)],
        &[row(&fixture::map_key(gen))],
    );
    json!({
        "tiers": [{"id": "100GB", "quota_bytes": 100_000_000_000_i64, "price_cents_month": 199,
            "price_cents_year": year_cents, "currency": "EUR", "prepay_months": [1, 12]}],
        "ladder": {"version": 3, "currency": "EUR", "active_from": null},
        "signed": text(&signed),
    })
}

fn tiers(year_cents: u64) -> Value {
    tiers_by(year_cents, 1)
}

/// Whether the answer is shown to somebody who has never seen a price.
fn shown(answer: &Value) -> bool {
    matches!(prices::check(answer, &seller(), None, NOW), Ok(Some(_)))
}

/// The answer with its signed prices changed.
fn with_signed(change: impl FnOnce(&mut SignedPrices)) -> Value {
    let mut answer = tiers(1990);
    let bytes = STANDARD.decode(answer["signed"].as_str().unwrap()).unwrap();
    let mut signed = SignedPrices::from_bytes(&bytes).unwrap();
    change(&mut signed);
    answer["signed"] = text(&signed);
    answer
}

#[test]
fn a_price_is_shown_only_when_the_operator_signed_it() {
    let good = prices::check(&tiers(1990), &seller(), None, NOW)
        .unwrap()
        .expect("something is on sale");
    assert_eq!((good.ladder, good.signer), (ladder(3, 1990), seen(1)));
    let with = |change: &dyn Fn(&mut Value)| {
        let mut answer = tiers(1990);
        change(&mut answer);
        answer
    };
    let coming = json!([{"id": 1, "from_version": 3, "to_version": 4,
        "announced_at": "2026-10-01T00:00:00Z", "effective_at": "2026-12-01T00:00:00Z",
        "prices": {"100GB": {"EUR": {"month_cents": 299, "year_cents": 2990}}}}]);
    let bad = [
        (
            "a changed price",
            with(&|a| a["tiers"][0]["price_cents_year"] = json!(1989)),
        ),
        (
            "a changed size",
            with(&|a| a["tiers"][0]["quota_bytes"] = json!(1)),
        ),
        (
            "a tier nobody signed",
            with(&|a| a["tiers"][0]["id"] = json!("1TB")),
        ),
        (
            "no signature",
            with(&|a| {
                a.as_object_mut().unwrap().remove("signed");
            }),
        ),
        (
            "no ladder",
            with(&|a| {
                a.as_object_mut().unwrap().remove("ladder");
            }),
        ),
        (
            "another version than it says",
            with(&|a| a["ladder"]["version"] = json!(4)),
        ),
        (
            "a coming price nobody signed",
            with(&|a| a["scheduled_changes"] = coming.clone()),
        ),
        (
            "signed prices that are none",
            with(&|a| a["signed"] = json!("AAAA")),
        ),
        (
            "a changed ladder",
            with_signed(|s| s.lists[0].body = serde_json::to_string(&ladder(3, 1)).unwrap()),
        ),
        ("no list", with_signed(|s| s.lists.clear())),
        ("no key", with_signed(|s| s.keys.clear())),
        (
            "a key it does not bring",
            with_signed(|s| s.lists[0].key_gen = 5),
        ),
        (
            "a key that another root key vouches for",
            with_signed(|s| {
                s.keys[0] = fixture::vouched_by(&fixture::root_of(2), &fixture::map_key(1), T0);
            }),
        ),
        (
            "a key for the map alone",
            with_signed(|s| {
                let map_only = Uses::parse("map,seeds").unwrap();
                s.keys[0] = fixture::root()
                    .vouch(&fixture::map_key(1), map_only, 1, T0)
                    .unwrap();
            }),
        ),
    ];
    for (what, answer) in bad {
        assert!(
            matches!(
                prices::check(&answer, &seller(), None, NOW),
                Err(TokenError::Protocol(_))
            ),
            "{what}"
        );
    }
    assert!(
        prices::check(&tiers(1990), &seller(), None, 1_600_000_000).is_err(),
        "before its start"
    );
    // A server that sells nothing shows no price: there is nothing to sign.
    assert_eq!(
        prices::check(&json!({"tiers": []}), &seller(), None, NOW),
        Ok(None)
    );
}

/// A price list is signed twice, Ed25519 and ML-DSA-87. Whoever can forge one of the two (a quantum computer the first) shows no
/// price with it, and neither does a signature that the operator made for something else, such as the record of a restore.
#[test]
fn a_price_list_with_one_signature_of_two_shows_no_price() {
    let key = fixture::map_key(1);
    let message = ladder(3, 1990).canonical();
    let whole = STANDARD.decode(key.sign_prices(&message).unwrap()).unwrap();
    let limits = Policy::strongest().limits;
    let holding = |keep: &dyn Fn(usize) -> bool| {
        let mut set = SigSet::from_bytes(&whole, &limits).unwrap();
        assert_eq!(set.records.len(), 2);
        let mut at = 0;
        set.records.retain(|_| {
            at += 1;
            keep(at)
        });
        let sig = STANDARD.encode(set.to_bytes());
        shown(&with_signed(|s| s.lists[0].sig = sig))
    };
    assert!(holding(&|_| true));
    assert!(!holding(&|at| at == 1), "Ed25519 alone");
    assert!(!holding(&|at| at == 2), "ML-DSA-87 alone");
    assert!(!holding(&|_| false), "no signature in the set");
    let restore = STANDARD.encode(key.sign_restore(&message).unwrap());
    let other_use = with_signed(|s| s.lists[0].sig = restore);
    assert!(!shown(&other_use), "signed as a restore");
}

#[test]
fn a_coming_price_is_shown_with_the_ladder_it_moves_to() {
    let mut answer = with_signed(|s| s.lists.push(list(&ladder(4, 2190), 1)));
    answer["scheduled_changes"] = json!([{"id": 1, "from_version": 3, "to_version": 4,
        "announced_at": "2026-10-01T00:00:00Z", "effective_at": "2026-12-01T00:00:00Z",
        "prices": {"100GB": {"EUR": {"month_cents": 199, "year_cents": 2190}}}}]);
    assert!(shown(&answer));
    let mut dearer = answer.clone();
    dearer["scheduled_changes"][0]["prices"]["100GB"]["EUR"]["year_cents"] = json!(2191);
    assert!(!shown(&dearer), "another price than the announced ladder's");
    let forged = with_signed(|s| {
        s.lists.push(SignedList {
            sig: list(&ladder(3, 1990), 1).sig,
            ..list(&ladder(4, 2190), 1)
        });
    });
    answer["signed"] = forged["signed"].clone();
    assert!(!shown(&answer), "the announced ladder is not signed");
}

/// The server of [`party`]'s operator, which answers the price list as map key `gen` signed it.
fn sells(party: &Party, gen: &Arc<AtomicU64>) -> Of {
    let gen = Arc::clone(gen);
    let fake = Fake::new(move |_, _| {
        let gen = u32::try_from(gen.load(Ordering::SeqCst)).unwrap();
        Ok(reply(200, &tiers_by(1990, gen).to_string()))
    });
    Of(fake, party.card.trust().clone())
}

/// S0950: the customer added the card when the operator had map key 1. The operator replaced it, and the same card shows the prices by
/// key 2. Then the server is told to answer as it did before (a backup, or somebody with the old key): nothing is shown, also not after
/// the program was started again.
#[test]
fn an_old_card_shows_prices_after_the_map_key_changed() {
    let nord = party("Nordlicht", "nord.example");
    let gen = Arc::new(AtomicU64::new(1));
    let transport = sells(&nord, &gen);
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::default());
    let tiers = || {
        TokenServer::new(nord.url(), &transport)
            .unwrap()
            .with_signers(SeenSigners::new(Arc::clone(&keyring)))
            .tiers()
    };
    assert!(tiers().is_ok() && tiers().is_ok());
    gen.store(2, Ordering::SeqCst);
    assert!(tiers().is_ok());
    gen.store(1, Ordering::SeqCst);
    for _ in 0..2 {
        assert!(matches!(tiers(), Err(TokenError::Protocol(why)) if why.contains("map key 1")));
    }
    gen.store(2, Ordering::SeqCst);
    assert!(tiers().is_ok());
}

/// S0951: the same for Azlin, whose root key is in the build.
#[test]
fn a_new_map_key_with_the_word_of_the_root_key_is_taken_without_an_update() {
    let line = anchor(1).to_string();
    let azlin = Seller::azlin_with(Some(&line), false).unwrap().unwrap();
    for (gen, last) in [(1, None), (2, Some(seen(1)))] {
        let shown = prices::check(&tiers_by(1990, gen), &azlin, last, NOW).unwrap();
        assert_eq!(shown.expect("something is on sale").signer, seen(gen));
    }
    // a build made after map key 1 was stolen
    let line = anchor(2).to_string();
    let azlin = Seller::azlin_with(Some(&line), false).unwrap().unwrap();
    assert!(prices::check(&tiers_by(1990, 1), &azlin, None, NOW).is_err());
    assert!(prices::check(&tiers_by(1990, 2), &azlin, None, NOW).is_ok());
}

/// Azlin's own prices are checked as soon as the build says who signs them, and never before.
#[test]
fn azlins_prices_are_checked_once_the_build_says_who_signs() {
    let line = anchor(1).to_string();
    assert_eq!(Seller::azlin_with(None, false), Ok(None));
    assert_eq!(
        Seller::azlin_with(Some(&line), true),
        Ok(None),
        "a test build signs with its own"
    );
    assert!(matches!(
        Seller::azlin_with(Some(&line), false),
        Ok(Some(_))
    ));
    for broken in ["", "no key", &line[1..]] {
        assert!(
            Seller::azlin_with(Some(broken), false).is_err(),
            "nothing is shown on a broken anchor"
        );
    }
}

/// An answer that is wrong in one place teaches this computer no key: otherwise a server could end the operator's key with a list by a
/// later one that it does not even show.
#[test]
fn only_an_answer_that_is_right_as_a_whole_is_remembered() {
    let nord = party("Nordlicht", "nord.example");
    let issuer = *seller().issuer();
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::default());
    let signers = SeenSigners::new(Arc::clone(&keyring));
    let ask = |answer: Value| {
        let fake = Fake::new(move |_, _| Ok(reply(200, &answer.to_string())));
        let transport = Of(fake, nord.card.trust().clone());
        TokenServer::new(nord.url(), &transport)
            .unwrap()
            .with_signers(signers.clone())
            .tiers()
    };
    assert!(ask(tiers_by(1990, 1)).is_ok());
    assert_eq!(signers.last(&issuer), Ok(Some(seen(1))));
    assert!(ask(tiers_by(1989, 2)).is_err());
    assert_eq!(signers.last(&issuer), Ok(Some(seen(1))));
    assert!(ask(tiers_by(1990, 2)).is_ok());
    assert_eq!(signers.last(&issuer), Ok(Some(seen(2))));
}

/// Two programs show prices at the same time, and one of them has the older answer: the number does not go back. And an entry that does
/// not read is not "never seen one".
#[test]
fn the_kept_key_only_rises() {
    let issuer = *seller().issuer();
    let keyring = Arc::new(MemoryKeyring::default());
    let signers = SeenSigners::new(keyring.clone());
    signers.keep(&issuer, seen(2)).unwrap();
    signers.keep(&issuer, seen(2)).unwrap();
    assert!(signers.keep(&issuer, seen(1)).is_err());
    let other = SignerSeen {
        gen: 2,
        key: seen(7).key,
    };
    assert!(signers.keep(&issuer, other).is_err());
    assert_eq!(signers.last(&issuer), Ok(Some(seen(2))));
    // another cluster of the same root key has an entry of its own
    let elsewhere = fixture::issuer_for(&fixture::root(), "us1");
    assert_eq!(signers.last(&elsewhere), Ok(None));
    let entry = format!("azcloud/price-signer/{}/{}", issuer.root, issuer.cluster);
    assert_eq!(
        keyring.get(&entry).unwrap(),
        Some(seen(2).to_string()),
        "the entry"
    );
    keyring.set(&entry, "g2").unwrap();
    assert!(matches!(signers.last(&issuer), Err(TokenError::Config(_))));
    assert!(signers.keep(&issuer, seen(3)).is_err());
}

/// The check is in the one place every tier list is read, so no screen can forget it.
#[test]
fn the_token_client_hands_out_no_unsigned_price_of_an_operator() {
    let nord = party("Nordlicht", "nord.example");
    let signers = SeenSigners::new(Arc::new(MemoryKeyring::default()));
    for (year, shown) in [(1990, true), (1980, false)] {
        let fake = Fake::new(move |_, _| Ok(reply(200, &tiers(year).to_string())));
        let transport = Of(fake, nord.card.trust().clone());
        let server = TokenServer::new(nord.url(), &transport).unwrap();
        assert!(
            matches!(server.tiers(), Err(TokenError::Config(_))),
            "a program that keeps no key shows none"
        );
        let server = server.with_signers(signers.clone());
        assert_eq!(server.tiers().is_ok(), shown);
        assert_eq!(server.tiers_in("DE").is_ok(), shown);
        assert_eq!(server.tier_news().is_ok(), shown);
    }
    // The test cluster signs nothing and sells nothing for money.
    let test = test_cluster("http://127.0.0.1:8081").unwrap();
    let mut plain = tiers(1);
    plain.as_object_mut().unwrap().remove("ladder");
    let transport = Of(
        Fake::new(move |_, _| Ok(reply(200, &plain.to_string()))),
        test.trust().clone(),
    );
    assert!(TokenServer::new(test.token_server(), &transport)
        .unwrap()
        .tiers()
        .is_ok());
}

/// The button that pays shows an amount of the payment options, which carry no signature of their own: each is held to
/// the signed ladder.
#[test]
fn payment_options_with_another_price_than_the_signed_one_are_not_shown() {
    let list = tiers(1990);
    let ladder = prices::check(&list, &seller(), None, NOW)
        .unwrap()
        .expect("something is on sale")
        .ladder;
    let tier = list["tiers"][0]["id"].as_str().unwrap().to_string();
    let currency = list["tiers"][0]["currency"].as_str().unwrap().to_string();
    let year = ladder.charge(&tier, 12, &currency).expect("a year is sold");
    assert_eq!(year, 1990);
    let options = |price: Value, method: Value| json!({"price": price, "offers": [{"provider": "stripe", "methods": [method]}]});
    let cents = |amount: u64| json!({"amount_cents": amount, "currency": currency});
    let shown = |options: &Value| prices::check_options(options, &ladder, &tier, 12).is_ok();
    assert!(shown(&options(cents(year), cents(year))));
    assert!(
        shown(&options(cents(year), json!({"method": "card"}))),
        "a method without its own price takes the offer's"
    );
    assert!(
        shown(&json!({"offers": []})),
        "nothing is offered, so nothing is paid"
    );
    for (what, bad) in [
        ("a dearer method", options(cents(year), cents(year + 1))),
        ("a dearer offer", options(cents(year + 1), cents(year))),
        (
            "no price at all",
            options(json!({}), json!({"method": "card"})),
        ),
        (
            "another currency",
            options(
                cents(year),
                json!({"amount_cents": year, "currency": "XAF"}),
            ),
        ),
        (
            "half a price",
            options(cents(year), json!({"amount_cents": year})),
        ),
    ] {
        assert!(!shown(&bad), "{what}");
    }
    assert!(prices::check_options(
        &options(cents(year), cents(year)),
        &ladder,
        "no such size",
        12
    )
    .is_err());
}
