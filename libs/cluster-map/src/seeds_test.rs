//! What a stranger reads about getting an account: the list of the seeds says it as the map does.

use super::*;
use crate::fixture::{even, grid, pay_at};
use crate::map::{AccountKind, FreeAccount, Rule};
use crate::sign::map_hash;

/// Whoever opens an account has none yet, so he never gets the map. RED when the list says another way to an account than the map, or
/// another site, or when it does not read as it was written.
#[test]
fn a_stranger_hears_how_to_get_an_account_and_where_to_pay() {
    let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
    let free = SignUp::Free(FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    });
    for (sign_up, site) in [
        (SignUp::Paid, pay_at()),
        (SignUp::Invited, PayAt::Nobody),
        (free, pay_at()),
    ] {
        (map.sign_up, map.pay_at) = (sign_up, site.clone());
        let list = SeedList::of(&map, map_hash(&map));
        assert_eq!((list.sign_up, &list.pay_at), (sign_up, &site));
        assert_eq!(read(&list.text()), Ok(list));
    }
}

/// RED when an app goes on with a list that no map can have: an account that costs money and no site, or a free one without room. Such a
/// text is signed only by a program that does not look at its map.
#[test]
fn a_list_keeps_the_rules_of_a_map() {
    let map = grid(1, 1, 1, Rule::ONE_SERVER, even);
    let good = SeedList::of(&map, map_hash(&map));
    assert_eq!(read(&good.text()), Ok(good.clone()));
    let empty = FreeAccount {
        kind: AccountKind::Personal,
        bytes: 0,
        seats: 1,
    };
    for sign_up in [SignUp::Paid, SignUp::Free(empty)] {
        let bad = SeedList {
            sign_up,
            ..good.clone()
        };
        let judged = read(&bad.text());
        assert!(
            matches!(judged, Err(MapError::Invalid(_))),
            "{sign_up:?}: {judged:?}"
        );
    }
}

/// A list with a field less or a field more is not read half.
#[test]
fn a_list_has_all_of_its_fields_and_no_other() {
    let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
    map.pay_at = pay_at();
    let text = SeedList::of(&map, map_hash(&map)).text();
    assert!(read(&text).is_ok());
    for (from, to) in [
        (r#""sign_up":"invited","#, ""),
        (r#""pay_at":{"site":{"host":"pay.azlin.example"}},"#, ""),
        (r#""sign_up":"#, r#""note":"x","sign_up":"#),
    ] {
        let other = text.replacen(from, to, 1);
        assert_ne!(other, text, "setup: {from}");
        assert!(matches!(read(&other), Err(MapError::Invalid(_))), "{from}");
    }
}
