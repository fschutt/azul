use super::*;
use crate::fixture::{
    issuer, issuer_for, map_key, map_key_for, map_key_of, root, root_of, vouched, vouched_by,
};
use crate::keys::{MapKey, Uses, KEY_OVERLAP_SECS};

const T0: i64 = 1_790_000_000;
const LIST: &[u8] = b"list 7";

fn anchor(lowest: u32) -> PriceAnchor {
    PriceAnchor {
        issuer: issuer(),
        lowest,
    }
}

fn signed(key: &MapKey, message: &[u8]) -> String {
    key.sign_prices(message).expect("signs")
}

fn seen(key: &MapKey, gen: u32) -> SignerSeen {
    SignerSeen {
        gen,
        key: key.public().map_key_id(),
    }
}

/// What an app that starts from `anchor` says to one list by `key`, given `rows`.
fn shown(
    anchor: &PriceAnchor,
    before: Option<SignerSeen>,
    rows: &[KeyRow],
    key: &MapKey,
    gen: u32,
    now: i64,
) -> Result<Option<SignerSeen>, NotHisList> {
    let mut signers = Signers::new(anchor, before, rows);
    signers.check(gen, LIST, &signed(key, LIST), now)?;
    Ok(signers.seen())
}

/// S0951: the operator replaced map key 1. A program that was built before knows only the root key, and it shows the prices by key 2.
#[test]
fn a_new_map_key_with_the_word_of_the_root_key_is_taken_without_an_update() {
    let (first, second) = (map_key(1), map_key(2));
    let build = anchor(1);
    let before = shown(&build, None, &[vouched(&first, T0)], &first, 1, T0).expect("prices");
    assert_eq!(before, Some(seen(&first, 1)));
    let rows = [vouched(&second, T0 + 100)];
    let after = shown(&build, before, &rows, &second, 2, T0 + 100).expect("prices");
    assert_eq!(after, Some(seen(&second, 2)));
}

/// The way back is closed: whoever found map key 1 later shows no price to a computer that has seen one by map key 2, whatever its
/// clock says and although the answer does not mention key 2.
#[test]
fn a_replaced_key_shows_no_price_where_its_successor_was_seen() {
    let (first, second) = (map_key(1), map_key(2));
    let rows = [vouched(&first, T0)];
    for now in [T0, T0 + 100, 0] {
        assert_eq!(
            shown(&anchor(1), Some(seen(&second, 2)), &rows, &first, 1, now),
            Err(NotHisList::Replaced { gen: 1 })
        );
    }
    // a computer that has never seen a price: the build or the card that was made after the theft says it
    assert_eq!(
        shown(&anchor(2), None, &rows, &first, 1, T0),
        Err(NotHisList::Replaced { gen: 1 })
    );
    // the operator let key 1 go on for one day, and that day is over
    let both = [vouched(&first, T0), vouched(&second, T0 + 100)];
    let end = T0 + 100 + KEY_OVERLAP_SECS;
    assert!(shown(&anchor(1), None, &both, &first, 1, end - 1).is_ok());
    assert_eq!(
        shown(&anchor(1), None, &both, &first, 1, end),
        Err(NotHisList::Replaced { gen: 1 })
    );
    // he ended it at once
    let ends = root()
        .vouch(&second, Uses::ALL, 2, T0 + 100)
        .expect("a vouch");
    let both = [vouched(&first, T0), ends];
    assert_eq!(
        shown(&anchor(1), None, &both, &first, 1, T0 + 100),
        Err(NotHisList::Replaced { gen: 1 })
    );
}

/// The root key vouched twice for generation 2, once on a computer that was restored. The key seen first stays.
#[test]
fn a_second_key_with_the_number_of_the_one_seen_is_refused() {
    let (own, other) = (map_key(2), map_key_of(&root(), 2, 9));
    let rows = [vouched(&other, T0)];
    assert_eq!(
        shown(&anchor(1), Some(seen(&own, 2)), &rows, &other, 2, T0),
        Err(NotHisList::OtherKey { gen: 2 })
    );
    let first_time = shown(&anchor(1), None, &rows, &other, 2, T0);
    assert_eq!(first_time, Ok(Some(seen(&other, 2))));
}

/// Every key that is none of his: no row, another root key, another cluster of the same root key, a key for the map alone, a list
/// that is not the signed one.
#[test]
fn a_list_counts_only_by_a_key_that_may_sign_prices_for_this_cluster() {
    let key = map_key(1);
    let judge =
        |rows: &[KeyRow], key: &MapKey| shown(&anchor(1), None, rows, key, 1, T0).unwrap_err();
    assert_eq!(judge(&[], &key), NotHisList::NoRow { gen: 1 });
    let theirs = root_of(2);
    let foreign = map_key_of(&theirs, 1, 1);
    assert_eq!(
        judge(&[vouched_by(&theirs, &foreign, T0)], &foreign),
        NotHisList::NotVouched {
            gen: 1,
            why: KeyFault::OtherRoot
        }
    );
    let elsewhere = map_key_for(issuer_for(&root(), "us1"), 1, 1);
    assert_eq!(
        judge(&[vouched(&elsewhere, T0)], &elsewhere),
        NotHisList::NotVouched {
            gen: 1,
            why: KeyFault::OtherCluster
        }
    );
    let uses = Uses::parse("map,seeds").expect("uses");
    let map_only = root().vouch(&key, uses, 1, T0).expect("a vouch");
    assert_eq!(judge(&[map_only], &key), NotHisList::NotItsUse { gen: 1 });
    let mut signers = Signers::new(&anchor(1), None, &[vouched(&key, T0)]);
    assert_eq!(
        signers.check(1, b"list 8", &signed(&key, LIST), T0),
        Err(NotHisList::BadSignature { gen: 1 })
    );
    assert_eq!(signers.seen(), None, "a wrong list says nothing about keys");
}

/// On the day of the change an answer holds list 7 by map key 1 and the announced list 8 by map key 2. It is right now, so it is right
/// a minute later as well.
#[test]
fn an_answer_that_was_right_is_right_again() {
    let (first, second) = (map_key(1), map_key(2));
    let rows = [vouched(&first, T0), vouched(&second, T0 + 100)];
    let mut before = None;
    for now in [T0 + 100, T0 + 160] {
        let mut signers = Signers::new(&anchor(1), before, &rows);
        for (gen, key, list) in [(2, &second, &b"list 8"[..]), (1, &first, LIST)] {
            assert_eq!(signers.check(gen, list, &signed(key, list), now), Ok(()));
        }
        before = signers.seen();
        assert_eq!(before, Some(seen(&first, 1)));
    }
}

/// The two texts that a build, a card and a keyring hold.
#[test]
fn an_anchor_and_a_seen_key_are_written_in_one_way() {
    let anchor = anchor(3);
    let text = format!("g3:{}:eu1", root().id());
    assert_eq!(anchor.to_string(), text);
    assert_eq!(PriceAnchor::parse(&format!(" {text}\n")), Ok(anchor));
    let key = seen(&map_key(12), 12);
    let kept = format!("g12:{}", map_key(12).public().map_key_id());
    assert_eq!(key.to_string(), kept);
    assert_eq!(SignerSeen::parse(&kept), Ok(key));
    for bad in [
        "".to_string(),
        "g3".to_string(),
        text.replace("g3", "3"),
        text.replace("g3", "g03"),
        text.replace("g3", "g+3"),
        text.replace("g3", "g4294967296"),
        text.replace(":eu1", ""),
        text.replace(":eu1", ":"),
        text.replace(":eu1", ":eu1:"),
        kept.clone(),
    ] {
        assert_eq!(PriceAnchor::parse(&bad), Err(NotAnAnchor), "{bad}");
    }
    for bad in ["", "g12", &kept.replace("g12", "g012"), &text] {
        assert_eq!(SignerSeen::parse(bad), Err(NotASigner), "{bad}");
    }
}

/// The body of the answer to `price_list`, written out by hand.
#[test]
fn signed_prices_have_these_bytes() {
    let row = KeyRow {
        gen: 2,
        cluster: "eu1".into(),
        uses: "map,prices".into(),
        lowest: 1,
        pubkey: "PUB".into(),
        vouch: "ROOT.SIG".into(),
        activated_at: 1_790_000_000,
    };
    let list = |key_gen: u32, body: &str| SignedList {
        key_gen,
        sig: "TWO".into(),
        body: body.into(),
    };
    let mut other = row.clone();
    other.gen = 1;
    let prices = SignedPrices::of(vec![list(2, r#"{"version":7}"#)], &[other, row]);
    let text = concat!(
        r#"{"keys":[{"gen":2,"cluster":"eu1","uses":"map,prices","lowest":1,"pubkey":"PUB","vouch":"ROOT.SIG","#,
        r#""activated_at":1790000000}],"#,
        r#""lists":[{"key_gen":2,"sig":"TWO","body":"{\"version\":7}"}]}"#
    );
    assert_eq!(
        prices.to_bytes().map(String::from_utf8),
        Ok(Ok(text.to_string()))
    );
    assert_eq!(SignedPrices::from_bytes(text.as_bytes()), Ok(prices));
    let more = text.replace(r#""lists""#, r#""more":1,"lists""#);
    assert!(SignedPrices::from_bytes(more.as_bytes()).is_err());
}

/// An answer that is too large is refused before it is read, and no server sends one.
#[test]
fn signed_prices_have_a_limit() {
    let list = |bytes: usize| SignedList {
        key_gen: 1,
        sig: String::new(),
        body: "x".repeat(bytes),
    };
    let empty = SignedPrices::of(vec![list(0)], &[]);
    let frame = empty.to_bytes().expect("small").len();
    let full = SignedPrices::of(vec![list(MAX_SIGNED_PRICES - frame)], &[]);
    let bytes = full.to_bytes().expect("exactly the limit");
    assert_eq!(SignedPrices::from_bytes(&bytes), Ok(full));
    let over = SignedPrices::of(vec![list(MAX_SIGNED_PRICES - frame + 1)], &[]);
    assert!(over.to_bytes().is_err());
    let sent = serde_json::to_vec(&over).expect("text");
    assert!(SignedPrices::from_bytes(&sent).is_err());
    let rows: Vec<KeyRow> = (0..=8).map(|gen| vouched(&map_key(gen), T0)).collect();
    let lists = (0..=8).map(|key_gen| SignedList {
        key_gen,
        ..list(0)
    });
    let nine = SignedPrices::of(lists.collect(), &rows);
    assert_eq!(nine.keys.len(), MAX_PRICE_SIGNERS + 1);
    assert!(nine.to_bytes().is_err());
    let sent = serde_json::to_vec(&nine).expect("text");
    assert!(SignedPrices::from_bytes(&sent).is_err());
}
