//! A database moves in one order only, and no row is lost on the way.

use azlin_proto::placement::endpoints::Database;
use azlin_proto::placement::fixture::{databases_at, issuer, map_key, vouched};
use azlin_proto::placement::sign::key_trust;

use super::*;

const T0: i64 = 1_760_000_000;
const AT_CTL: &str = "libsql://azlin-trial.turso.test";
const AT_REL: &str = "libsql://azlin-trial-rel.turso.test";

/// The addresses of a cluster; `moved`: `rel` has its own.
fn addresses(moved: bool) -> Vec<Address> {
    let at = |of, url: &str, databases: &[Database]| Address {
        of,
        url: url.to_string(),
        databases: databases.to_vec(),
    };
    let rest = [
        Database::Ctl,
        Database::Fleet,
        Database::Tele,
        Database::Bulk,
    ];
    if moved {
        vec![
            at(Db::Ctl, AT_CTL, &rest),
            at(Db::Rel, AT_REL, &[Database::Rel]),
        ]
    } else {
        let all: Vec<Database> = lists::of_a_server().collect();
        vec![at(Db::Ctl, AT_CTL, &all)]
    }
}

/// List `number` of `server`, as the operator signed it; `moved`: it names the new address of `rel`.
fn list(server: ServerId, number: u64, moved: bool) -> (ServerId, DatabaseList) {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    let url = |db| match db {
        Database::Rel if moved => AT_REL.to_string(),
        _ => AT_CTL.to_string(),
    };
    let signed = databases_at(server, number, &key, url);
    (server, signed.check(&trust, T0).expect("the operator's"))
}

/// RED when the old tables go while server 2 still reads there: it finds no release, or writes where nobody looks any more.
#[test]
fn nothing_leaves_the_old_place_before_every_server_says_that_it_has_moved() {
    let servers = [1, 2];
    let uses = |number| Ok(HeldList::Uses { number });
    let refused = |uses, offered| {
        let databases = vec!["rel".to_string()];
        Ok(HeldList::Refused {
            uses,
            offered,
            databases,
        })
    };
    let look = |moved: bool, lists: &[(ServerId, DatabaseList)], says| {
        let lists: BTreeMap<_, _> = lists.iter().cloned().collect();
        let says: BTreeMap<_, _> = [1, 2].into_iter().zip(says).collect();
        stage(Db::Rel, &addresses(moved), &servers, &lists, &says)
    };

    assert_eq!(look(false, &[], [uses(1), uses(1)]), Stage::NotBegun);
    // server 2 uses a list, but no list with the new address was made for it
    let half = [list(1, 5, true), list(2, 5, false)];
    assert_eq!(
        look(true, &half, [uses(5), uses(5)]),
        Stage::ListsMissing(vec![2])
    );
    let all = [list(1, 6, true), list(2, 9, true)];
    for (says, why) in [
        (uses(8), NotYet::OlderList { uses: 8, wanted: 9 }),
        (Ok(HeldList::None), NotYet::NoList),
        (Err(NotYet::Quiet), NotYet::Quiet),
        (
            refused(8, 9),
            NotYet::DidNotOpen {
                offered: 9,
                databases: vec!["rel".to_string()],
            },
        ),
    ] {
        assert_eq!(
            look(true, &all, [uses(6), says]),
            Stage::Waiting(vec![(2, why)])
        );
    }
    let changed = Stage::Changed(EverybodyMoved(()));
    assert_eq!(look(true, &all, [uses(6), uses(9)]), changed);
    // server 2 has a list that is in no table any more: it may lead to the old address
    for says in [uses(10), refused(9, 10)] {
        let missing = Stage::ListsMissing(vec![2]);
        assert_eq!(look(true, &all, [uses(6), says]), missing);
    }
    // a server that has never reported
    let lists: BTreeMap<_, _> = all.into_iter().collect();
    let says = BTreeMap::from([(1, uses(6))]);
    let never = NotYet::NoWord(NoWord::NoRow);
    assert_eq!(
        stage(Db::Rel, &addresses(true), &servers, &lists, &says),
        Stage::Waiting(vec![(2, never)])
    );
}

/// A statement that joins two databases works for as long as they lie together. This list grows when such a statement is taken apart.
#[test]
fn only_a_database_that_is_read_alone_can_move() {
    let can: Vec<Db> = Db::ALL
        .into_iter()
        .filter(|db| may_move(*db).is_ok())
        .collect();
    assert_eq!(can, [Db::Rel]);
}

/// RED when the operator is told to save an answer that has no lists in it: the servers stay without the control database.
#[test]
fn the_lists_for_the_servers_are_in_the_file_that_is_named() {
    let (saved, made) = (lists_by_hand(true), lists_by_hand(false));
    assert!(saved.contains("Save this answer"), "{saved}");
    assert!(made.contains("rotate --json --yes > new.json"), "{made}");
    for said in [saved, made] {
        assert!(said.contains("azctl server papers NAME --file new.json"));
    }
}

/// Whoever ended the tokens has to give new ones to everybody who has one, first to azctl, which gives the others theirs.
#[test]
fn after_a_theft_azctl_gets_the_first_new_token() {
    for db in Db::ALL {
        assert_eq!(holders(db).first(), Some(&Holder::AzCtl), "{}", db.name());
    }
    assert!(holders(Db::Ctl).contains(&Holder::Watcher));
    assert!(holders(Db::Biz).contains(&Holder::PaymentsService));
}
