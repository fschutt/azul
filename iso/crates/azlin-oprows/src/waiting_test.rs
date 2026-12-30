use azlin_proto::placement::fixture::{issuer, map_key, map_key_of, root_of, vouched};
use azlin_proto::placement::sign::{key_trust, MapKey};
use azlin_regbase::{DayStart, LeaderTime};

use super::*;
use crate::order::{Does, Said};

const T0: i64 = 1_760_000_000;
const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const BOB: AccountId = AccountId::from_bytes([2; 16]);

#[derive(Debug, PartialEq, Eq)]
struct Failed;

fn trust() -> MapTrust {
    key_trust(Some(&issuer()), &[], &[vouched(&map_key(0), T0)])
}

fn order_by(key: &MapKey, account: AccountId, number: u64, does: Does) -> AccountOrder {
    let said = Said {
        account,
        number: NonZeroU64::new(number).unwrap(),
        day: DayStart::from_start(LeaderTime::from_secs(0)).unwrap(),
        does,
    };
    AccountOrder::issue(said, key).unwrap()
}

fn order(account: AccountId, number: u64, does: Does) -> AccountOrder {
    order_by(&map_key(0), account, number, does)
}

fn sorted(orders: &[AccountOrder], newest: u64) -> ToSend {
    let texts: Vec<String> = orders.iter().map(AccountOrder::to_text).collect();
    let texts = texts.iter().map(String::as_str);
    to_send(texts, &trust(), T0, |_| Ok::<u64, Failed>(newest)).unwrap()
}

/// The rows of a table come in any order. RED when a ban goes after the order that took it away.
#[test]
fn the_orders_about_an_account_go_by_their_numbers() {
    let ban = order(ANNA, 4, Does::Lock);
    let unban = order(ANNA, 5, Does::Unlock);
    let bobs = order(BOB, 1, Does::LinksOff);
    let rows = [unban.clone(), bobs.clone(), ban.clone()];
    let found = sorted(&rows, 0);
    assert_eq!(found.send, [ban, unban.clone(), bobs]);
    assert_eq!(found.left_out, []);
    // what the registry has carried out does not go again, and it is no fault either
    let found = sorted(&rows, 4);
    assert_eq!(found.send, [unban]);
    assert_eq!(found.left_out, []);
}

/// Somebody who can write `ctl` adds a row that locks Anna's account. RED when it reaches the registry.
#[test]
fn a_row_that_the_operator_did_not_sign_stays_where_it_is() {
    let his = map_key_of(&root_of(9), 0, 9);
    let good = order(BOB, 1, Does::Lock);
    let forged = order_by(&his, ANNA, 9, Does::Lock).to_text();
    let changed = good.to_text().replace("order=lock", "order=archive");
    let texts = [forged.as_str(), "lock account 1", &changed, &good.to_text()].map(str::to_owned);
    let texts = texts.iter().map(String::as_str);
    let found = to_send(texts, &trust(), T0, |_| Ok::<u64, Failed>(0)).unwrap();
    assert_eq!(found.send, [good]);
    let key = his.public().map_key_id();
    let expected = [
        WhyNot::NotSigned(RestoreSigRefusal::UnknownKey { key }),
        WhyNot::Unreadable(TextError::WrongFormat),
        WhyNot::NotSigned(RestoreSigRefusal::BadSignature { key_gen: 0 }),
    ];
    let why: Vec<WhyNot> = found.left_out.iter().map(|left_out| left_out.why).collect();
    assert_eq!(why, expected);
}

/// Two computers of the operator signed order 4 about Anna, one to lock and one to unlock. Neither goes, and what comes after it does.
#[test]
fn two_orders_with_one_number_do_not_go() {
    let rows = [
        order(ANNA, 4, Does::Lock),
        order(ANNA, 5, Does::LinksOff),
        order(ANNA, 4, Does::Unlock),
    ];
    let found = sorted(&rows, 0);
    assert_eq!(found.send, [rows[1].clone()]);
    let number = NonZeroU64::new(4).unwrap();
    let why = WhyNot::TwoWithThisNumber {
        account: ANNA,
        number,
    };
    let expected = [LeftOut { row: 0, why }, LeftOut { row: 2, why }];
    assert_eq!(found.left_out, expected);
    // the same order twice is one order
    let twice = [order(ANNA, 4, Does::Lock), order(ANNA, 4, Does::Lock)];
    let found = sorted(&twice, 0);
    assert_eq!((found.send.len(), found.left_out.len()), (1, 0));
}

#[test]
fn a_registry_that_does_not_answer_is_no_empty_one() {
    let text = order(ANNA, 1, Does::Lock).to_text();
    let answer = to_send([text.as_str()], &trust(), T0, |_| Err(Failed));
    assert_eq!(answer, Err(Failed));
}
