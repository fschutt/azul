use azlin_proto::placement::fixture::{issuer, map_key, map_key_of, root, root_of, vouched};
use azlin_proto::placement::sign::{key_trust, Use, Uses};

use super::*;

const T0: i64 = 1_760_000_000;

fn day(days: u64) -> DayStart {
    DayStart::from_start(LeaderTime::from_secs(days * SECONDS_OF_A_DAY)).unwrap()
}

fn number(number: u64) -> NonZeroU64 {
    NonZeroU64::new(number).unwrap()
}

fn said(does: Does) -> Said {
    Said {
        account: AccountId::from_bytes([0xab; 16]),
        number: number(4),
        day: day(20_370),
        does,
    }
}

/// The link of the address `/l/abcdefghijkl`.
fn link() -> PublicLinkId {
    "abcdefghijkl".parse().unwrap()
}

fn every_order(until: DayStart) -> [(&'static str, Does); 13] {
    [
        ("lock", Does::Lock),
        ("unlock", Does::Unlock),
        ("ban 20400", Does::Ban { until }),
        ("unban", Does::Unban),
        ("close", Does::Close),
        ("reopen", Does::Reopen),
        ("links_off", Does::LinksOff),
        ("links_on", Does::LinksOn),
        ("block_link abcdefghijkl", Does::BlockLink { link: link() }),
        (
            "unblock_link abcdefghijkl",
            Does::UnblockLink { link: link() },
        ),
        ("archive", Does::Archive),
        ("unarchive", Does::Unarchive),
        ("erase_again 20400", Does::EraseAgain { day: until }),
    ]
}

/// The text of each order, written by hand: a reader of another program can go by this.
#[test]
fn the_text_has_one_form() {
    let key = map_key(0);
    for (word, does) in every_order(day(20_400)) {
        let order = AccountOrder::issue(said(does), &key).unwrap();
        let hand = format!(
            "azlin-account-order-v1\naccount={}\nnumber=4\nday=20370\norder={word}\nvoucher={}\nsig={}\n",
            "ab".repeat(16),
            key.public().map_key_id(),
            b64(&order.sig),
        );
        assert_eq!(order.to_text(), hand);
        assert_eq!(AccountOrder::parse(&hand), Ok(order));
    }
}

#[test]
fn an_order_of_the_operator_counts() {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    for (_, does) in every_order(day(20_400)) {
        let order = AccountOrder::issue(said(does), &key).unwrap();
        let read = AccountOrder::parse(&order.to_text()).unwrap();
        assert_eq!(read.check(&trust, T0), Ok(said(does)));
    }
}

/// Whoever locks an account of others stops their work, so nobody but the operator can: not with a map key of his own, not with one that
/// signs maps only, and not by changing one line of a true order.
#[test]
fn nobody_else_orders_anything_about_an_account() {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    let his = map_key_of(&root_of(9), 0, 9);
    let order = AccountOrder::issue(said(Does::Lock), &his).unwrap();
    let voucher = his.public().map_key_id();
    let unknown = Err(RestoreSigRefusal::UnknownKey { key: voucher });
    assert_eq!(order.check(&trust, T0), unknown);

    let maps_only = root().vouch(&key, Uses::of(&[Use::Map]), 0, T0).unwrap();
    let maps_only = key_trust(Some(&issuer()), &[], &[maps_only]);
    let order = AccountOrder::issue(said(Does::Lock), &key).unwrap();
    let not_its_use = Err(RestoreSigRefusal::NotItsUse { key_gen: 0 });
    assert_eq!(order.check(&maps_only, T0), not_its_use);

    let bad = Err(RestoreSigRefusal::BadSignature { key_gen: 0 });
    let changes: [&dyn Fn(&mut AccountOrder); 5] = [
        &|order| order.said.account = AccountId::from_bytes([1; 16]),
        &|order| order.said.number = number(5),
        &|order| order.said.day = day(20_371),
        &|order| order.said.does = Does::Unlock,
        &|order| order.sig.truncate(100),
    ];
    for change in changes {
        let mut changed = order.clone();
        change(&mut changed);
        assert_eq!(changed.check(&trust, T0), bad);
    }
}

/// The word that a payments key has ended is signed by the same map key. Its signature never counts for an order about an account.
#[test]
fn the_signature_of_another_paper_does_not_count() {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    let mut order = AccountOrder::issue(said(Does::Lock), &key).unwrap();
    let text = signed_text(&order.said, &order.voucher);
    order.sig = key.sign_order(Order::KeyRevoke, text.as_bytes()).unwrap();
    let bad = Err(RestoreSigRefusal::BadSignature { key_gen: 0 });
    assert_eq!(order.check(&trust, T0), bad);
}

#[test]
fn a_text_that_is_not_exact_is_refused() {
    let ban = Does::Ban { until: day(20_400) };
    let good = AccountOrder::issue(said(ban), &map_key(0)).unwrap();
    let good = good.to_text();
    let ab = "ab".repeat(16);
    let edited = |find: &str, with: &str| {
        assert_eq!(good.matches(find).count(), 1, "{find}");
        good.replace(find, with)
    };
    for (text, want) in [
        (String::new(), TextError::WrongFormat),
        (edited("order-v1", "order-v2"), TextError::WrongFormat),
        (edited("number=4\n", ""), TextError::Lines),
        (
            edited("number=4\n", "number=4\nnumber=4\n"),
            TextError::Lines,
        ),
        (edited(&ab, &ab[2..]), TextError::Account),
        (edited("number=4", "number=0"), TextError::Number),
        (edited("number=4", "number=-4"), TextError::Number),
        (edited("number=4", "number=+4"), TextError::Lines),
        (edited("number=4", "number=04"), TextError::Lines),
        (edited("day=20370", "day="), TextError::Day),
        (edited("day=20370", "day=+20370"), TextError::Lines),
        (
            edited("day=20370", "day=18446744073709551615"),
            TextError::Day,
        ),
        (edited("order=ban 20400", "order=ban"), TextError::Order),
        (edited("order=ban 20400", "order=ban "), TextError::Order),
        (edited("order=ban 20400", "order=lock 3"), TextError::Order),
        (edited("order=ban 20400", "order=Lock"), TextError::Order),
        (edited("order=ban 20400", "order=delete"), TextError::Order),
        (
            edited("order=ban 20400", "order=block_link"),
            TextError::Order,
        ),
        (
            edited("order=ban 20400", "order=block_link abcdefghijk"),
            TextError::Order,
        ),
        (
            edited("order=ban 20400", "order=block_link ABCDEFGHIJKL"),
            TextError::Order,
        ),
        (
            edited("order=ban 20400", "order=close abcdefghijkl"),
            TextError::Order,
        ),
        (
            edited("order=ban 20400", "order=ban 020400"),
            TextError::Lines,
        ),
        (edited("voucher=", "voucher=g"), TextError::Voucher),
        (edited("sig=", "sig=!"), TextError::Signature),
        (good.replace('\n', "\r\n"), TextError::WrongFormat),
        (format!("{good}more\n"), TextError::Lines),
        (good.trim_end().to_string(), TextError::Lines),
        ("x".repeat(20_000), TextError::TooLong),
    ] {
        assert_eq!(AccountOrder::parse(&text), Err(want), "{text}");
    }
}
