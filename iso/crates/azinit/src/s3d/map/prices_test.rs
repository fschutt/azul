use std::path::Path;

use azlin_proto::placement::fixture::{issuer, map_key, root, vouched};
use azlin_proto::placement::prices::SignedPrices;
use azlin_proto::placement::sign::{key_trust, KeyRow, MapKey, Uses};
use azlin_proto::prices::{seeds, sign_change, sign_ladder, Ladder, PriceChange, NOTICE_DAYS};

use super::*;

const T0: i64 = 1_791_255_600;

fn at(secs: i64) -> UnixSecs {
    UnixSecs::new(T0 + secs)
}

fn trust(rows: &[KeyRow]) -> MapTrust {
    key_trust(Some(&issuer()), &[], rows)
}

/// The operator's first map key, vouched for a second before [`T0`].
fn first_key() -> (MapKey, MapTrust) {
    let key = map_key(0);
    let trust = trust(&[vouched(&key, T0 - 1)]);
    (key, trust)
}

/// Price list `number`, sold from `from` on.
fn list(number: u64, from: UnixSecs) -> Ladder {
    let mut list = seeds().remove(0);
    list.version = number;
    list.active_from = Some(from.get());
    list
}

fn signed(key: &MapKey, list: &Ladder) -> SignedRow {
    sign_ladder(key, list, T0).expect("signs")
}

fn rows(lists: Vec<SignedRow>) -> PriceRows {
    PriceRows {
        lists,
        changes: Vec::new(),
    }
}

fn node(dir: &Path, trust: &MapTrust) -> PriceState {
    PriceState::load(Some(dir.to_path_buf()), trust, at(0))
}

/// The number of the list that the node hands out, and what an app reads from its bytes.
fn on_sale(state: &PriceState) -> (u64, SignedPrices) {
    match state.listed() {
        Known::Known(Listed::Signed { number, bytes }) => {
            let read = SignedPrices::from_bytes(&bytes).expect("an app reads it");
            (number.get(), read)
        }
        other => panic!("no price list: {other:?}"),
    }
}

/// The database was put back to an older copy, in which list 2 does not stand yet. List 1 was cheaper. The node goes on with list 2, also
/// after a restart, and when the database is away at the start.
#[test]
fn an_older_price_does_not_come_back_with_an_older_database() {
    let dir = tempfile::tempdir().unwrap();
    let (key, trust) = first_key();
    let both = [1, 2].map(|n| signed(&key, &list(n, at(0))));
    let state = node(dir.path(), &trust);
    assert_eq!(state.take(&trust, &rows(both.to_vec()), at(0)), [""; 0]);
    assert_eq!(on_sale(&state).0, 2);
    let older = rows(vec![both[0].clone()]);
    state.take(&trust, &older, at(60));
    assert_eq!(on_sale(&state).0, 2);
    drop(state);
    let state = node(dir.path(), &trust);
    assert_eq!(on_sale(&state).0, 2, "before the first poll");
    state.take(&trust, &older, at(120));
    assert_eq!(on_sale(&state).0, 2);
}

/// Four states that an app must not mix up: nobody has asked yet, the operator signed nothing, what is there is not the operator's, and
/// a list that is signed and sold from tomorrow on.
#[test]
fn prices_that_were_not_read_are_not_no_prices() {
    let dir = tempfile::tempdir().unwrap();
    let (key, trust) = first_key();
    let state = node(dir.path(), &trust);
    assert_eq!(state.listed(), Known::NotKnown(Why::NoAnswer));
    state.not_read(&trust, at(0));
    assert_eq!(state.listed(), Known::NotKnown(Why::NoAnswer));
    state.take(&trust, &rows(vec![]), at(0));
    assert_eq!(state.listed(), Known::Known(Listed::NotSigned));

    let mut changed = signed(&key, &list(1, at(0)));
    changed.body = changed
        .body
        .replacen("\"month_cents\":", "\"month_cents\":1", 1);
    let said = state.take(&trust, &rows(vec![changed]), at(1));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("price_ladders 1 does not count"),
        "{said:?}"
    );
    assert_eq!(state.listed(), Known::NotKnown(Why::Unreadable));

    let tomorrow = signed(&key, &list(1, at(86_400)));
    state.take(&trust, &rows(vec![tomorrow]), at(2));
    assert_eq!(state.listed(), Known::Known(Listed::NotSigned));
    // the database is away on the next day, and the list is sold all the same
    state.not_read(&trust, at(86_400));
    assert_eq!(on_sale(&state).0, 1);
}

/// A node without a map key that it believes cannot judge a price: it says that it does not know them, and it does not throw away what
/// it has.
#[test]
fn without_a_key_that_it_believes_a_node_says_nothing_about_prices() {
    let dir = tempfile::tempdir().unwrap();
    let (key, trust) = first_key();
    let one = rows(vec![signed(&key, &list(1, at(0)))]);
    let state = node(dir.path(), &trust);
    state.take(&trust, &one, at(0));
    let nobody = MapTrust::default();
    state.take(&nobody, &one, at(1));
    assert_eq!(state.listed(), Known::NotKnown(Why::Unreadable));
    state.take(&trust, &rows(vec![]), at(2));
    assert_eq!(on_sale(&state).0, 1, "it still has the list");
}

/// Map key 0 was stolen, and the thief signed list 2. The word of the root key for key 1 ends key 0 at once, and `azctl` signs the
/// operator's own list again with key 1. The node sells by that one, and nothing of the thief's is left.
#[test]
fn the_list_of_a_stolen_key_goes_and_the_operators_own_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (stolen, before) = first_key();
    let own = list(1, at(0));
    let thiefs = signed(&stolen, &list(2, at(0)));
    let state = node(dir.path(), &before);
    state.take(
        &before,
        &rows(vec![signed(&stolen, &own), thiefs.clone()]),
        at(0),
    );
    assert_eq!(on_sale(&state).0, 2);

    let next = map_key(1);
    let word = root().vouch(&next, Uses::ALL, 1, T0 + 10).expect("a vouch");
    let after = trust(&[vouched(&stolen, T0 - 1), word]);
    let said = state.take(&after, &rows(vec![signed(&next, &own), thiefs]), at(20));
    assert_eq!(said.len(), 1, "{said:?}");
    let (number, read) = on_sale(&state);
    assert_eq!(number, 1);
    assert_eq!(read.lists[0].key_gen, 1);
    let keys: Vec<u32> = read.keys.iter().map(|key| key.gen).collect();
    assert_eq!(keys, [1], "only the key that signed");
}

/// Two computers of the operator signed two price lists 1. A node that took one of them does not change over to the other, or two nodes
/// would sell at two prices in turn.
#[test]
fn of_two_lists_with_one_number_the_first_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (key, trust) = first_key();
    let one = signed(&key, &list(1, at(0)));
    let mut dearer = list(1, at(0));
    dearer.tiers[0]
        .prices
        .get_mut("EUR")
        .expect("euros")
        .month_cents += 100;
    let other = signed(&key, &dearer);
    assert_ne!(one.hash, other.hash);
    let state = node(dir.path(), &trust);
    state.take(&trust, &rows(vec![one.clone()]), at(0));
    let said = state.take(&trust, &rows(vec![other]), at(1));
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(on_sale(&state).1.lists[0].body, one.body);
}

/// An app shows today's price and the one that is announced, so both lists come, first the one that is sold now.
#[test]
fn an_announced_change_brings_the_list_that_it_leads_to() {
    let dir = tempfile::tempdir().unwrap();
    let (key, trust) = first_key();
    let mut next = list(2, at(0));
    next.active_from = Some(T0 + 86_400);
    let change = PriceChange {
        id: 1,
        from_version: 1,
        to_version: 2,
        announced_at: T0,
        effective_at: T0 + NOTICE_DAYS.secs().to_i64() + 1,
        tiers: Vec::new(),
        note: String::new(),
    };
    let offered = PriceRows {
        lists: vec![signed(&key, &list(1, at(0))), signed(&key, &next)],
        changes: vec![sign_change(&key, &change, T0).expect("signs")],
    };
    let state = node(dir.path(), &trust);
    assert_eq!(state.take(&trust, &offered, at(1)), [""; 0]);
    let (number, read) = on_sale(&state);
    assert_eq!((number, read.lists.len()), (1, 2));
}

#[test]
fn the_setting_of_the_cluster_says_how_somebody_gets_an_account() {
    for (setting, want) in [
        (None, Known::Known(SignUp::Invited)),
        (Some("invite"), Known::Known(SignUp::Invited)),
        (Some("paid"), Known::Known(SignUp::Paid)),
        (Some("free"), Known::Known(SignUp::Free)),
        // a word of a later release is not "everybody" and not "nobody"
        (Some("payd"), Known::NotKnown(Why::Unreadable)),
        (Some(""), Known::NotKnown(Why::Unreadable)),
    ] {
        assert_eq!(sign_up(setting), want, "{setting:?}");
    }
}
