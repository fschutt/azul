use super::*;
use crate::fixture::{even, first, grid, payments_key, CLUSTER};

#[test]
fn broken_maps_are_refused() {
    let good = grid(1, 2, 3, Rule::ONE_SERVER, even);
    assert_eq!(good.validate(), Ok(()));
    let mut m = good.clone();
    m.disks[1].id = m.disks[0].id;
    assert!(m.validate().is_err(), "a disk id twice");
    let mut m = good.clone();
    m.disks[0].server = 99;
    assert!(m.validate().is_err(), "a disk on no server");
    let mut m = good.clone();
    m.servers[0].dc = 99;
    assert!(m.validate().is_err(), "a server in no datacenter");
    let mut m = good.clone();
    m.set_rule(Rule {
        max_per_dc: 2,
        max_per_server: 3,
        ..Rule::THREE_DCS
    });
    assert!(m.validate().is_err(), "more per server than per datacenter");
    let mut m = good.clone();
    m.servers[0].name = "x".repeat(300);
    assert!(m.validate().is_err(), "a name too long");
    let mut m = good.clone();
    m.cluster = "EU 1".into();
    assert!(m.validate().is_err(), "a bad cluster name");
    let mut m = good.clone();
    m.epoch = 0;
    assert!(m.validate().is_err(), "epoch 0");
    let mut m = good.clone();
    m.disks[1].tag = m.disks[0].tag.clone();
    m.disks[1].server = m.disks[0].server;
    assert!(
        m.validate().is_err(),
        "two disks of one server with one tag"
    );
    let mut m = good.clone();
    m.operator = " ".into();
    assert!(m.validate().is_err(), "nobody runs it");
    let mut m = good.clone();
    m.servers[0].sign_pubkey = String::new();
    assert!(m.validate().is_err(), "a server without a key");
    let mut m = good.clone();
    m.servers[0].sign_pubkey = m.servers[1].sign_pubkey.clone();
    assert!(m.validate().is_err(), "two servers with one signing key");
    let mut m = good.clone();
    m.servers[0].link = m.servers[1].link;
    assert!(m.validate().is_err(), "two servers with one link key");
    let mut m = good.clone();
    m.servers[0].seal = m.servers[1].seal;
    assert!(m.validate().is_err(), "two servers with one box key");
    for listed in [vec![42], vec![1, 1]] {
        let mut m = good.clone();
        m.meta_eligible = listed.clone();
        assert!(m.validate().is_err(), "may vote: {listed:?}");
        let mut m = good.clone();
        m.seeds = listed.clone();
        assert!(m.validate().is_err(), "seeds: {listed:?}");
    }
    let mut m = good;
    m.voters = VoterCount::Three;
    assert!(m.validate().is_err(), "three voters of two servers");
}

/// An address that an app would dial in vain, or that leads to two servers.
#[test]
fn an_address_that_cannot_be_dialed_is_refused() {
    let good = grid(1, 2, 1, Rule::ONE_SERVER, even);
    let addrs = |list: &[&str]| -> Vec<SocketAddr> {
        list.iter()
            .map(|a| a.parse().expect("an address"))
            .collect()
    };
    let judge = |list: &[&str]| {
        let mut m = good.clone();
        m.servers[0].udp = addrs(list);
        m.validate()
    };
    assert_eq!(judge(&["203.0.113.7:12611", "[2001:db8::7]:12611"]), Ok(()));
    let bad: [&[&str]; 7] = [
        &[],
        &["203.0.113.7:0"],
        &["0.0.0.0:12611"],
        &["[::]:12611"],
        &["224.0.0.1:12611"],
        &["203.0.113.7:12611", "203.0.113.8:12611"],
        // the address of server 2
        &["10.0.0.2:12611"],
    ];
    for bad in bad {
        assert!(judge(bad).is_err(), "{bad:?}");
    }
}

/// `standard` is always there, first, and with the pieces that every program cuts a chunk into.
#[test]
fn the_classes_of_a_map_are_checked() {
    let standard = Classes::standard_by(Rule::ONE_SERVER).standard().clone();
    let class = |name: &str, k: u8, m: u8| StorageClass {
        name: name.into(),
        k,
        m,
        rule: Rule {
            max_per_dc: 1,
            max_per_server: 1,
            whole_dc: false,
            whole_server: false,
        },
    };
    let read = |list: Vec<StorageClass>| Classes::try_from(list);
    let two = read(vec![standard.clone(), class("mirror", 1, 1)]).expect("two classes");
    let names: Vec<&str> = two.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["standard", "mirror"]);
    for bad in [
        vec![],
        vec![class("mirror", 1, 1), standard.clone()],
        vec![standard.clone(), standard.clone()],
        vec![standard.clone(), class("mirror", 0, 2)],
        vec![standard.clone(), class("mirror", 30, 3)],
        vec![standard.clone(), class("Mirror", 1, 1)],
        vec![class("standard", 5, 1)],
    ] {
        assert!(read(bad.clone()).is_err(), "{bad:?}");
    }
    let mut wide = class("mirror", 1, 1);
    wide.rule.max_per_dc = 3;
    assert!(read(vec![standard, wide]).is_err(), "3 of 2 pieces");
}

/// Everybody who has the map names the same voters: one of each datacenter first. A removed server is none, and neither is one that
/// the operator did not name.
#[test]
fn the_voters_stand_in_different_datacenters() {
    let mut m = grid(3, 2, 1, Rule::THREE_DCS_TWO_SERVERS, even);
    assert_eq!(m.voting(), [1]);
    m.voters = VoterCount::Three;
    assert_eq!(m.voting(), [1, 3, 5]);
    m.servers.reverse();
    assert_eq!(m.voting(), [1, 3, 5], "the order of the list says nothing");
    m.voters = VoterCount::Five;
    assert_eq!(m.voting(), [1, 2, 3, 4, 5]);
    m.voters = VoterCount::Three;
    m.meta_eligible = vec![2, 4, 3];
    assert_eq!(m.voting(), [2, 3, 4]);
    m.meta_eligible.clear();
    let first = m.servers.iter_mut().find(|s| s.id == 1).expect("server 1");
    first.state = ServerState::Removed;
    assert_eq!(m.voting(), [2, 3, 5]);
}

#[test]
fn a_disk_never_comes_back_from_out() {
    use DiskState::*;
    assert!(New.may_become(BurnIn));
    assert!(BurnIn.may_become(In));
    assert!(In.may_become(Draining));
    assert!(Draining.may_become(Out));
    assert!(In.may_become(Out), "a disk can die at any time");
    assert!(!Out.may_become(In));
    assert!(!Out.may_become(New));
    assert!(!New.may_become(In), "no data before burn-in");
}

/// TESTREVIEW27: every one of the 25 moves against a table written out by
/// hand, so a refactor that lets a disk with data go back to burn-in (which writes the whole
/// disk) or come back from `Out` fails here, not in production.
#[test]
fn disk_state_transitions_match_the_table_for_all_25_pairs() {
    use DiskState::*;
    let states = [New, BurnIn, In, Draining, Out];
    // rows: from; columns: to, in the order of `states`
    let table: [[bool; 5]; 5] = [
        // New     BurnIn  In     Draining Out
        [true, true, false, false, true],   // New
        [true, true, true, false, true],    // BurnIn
        [false, false, true, true, true],   // In
        [false, false, true, true, true],   // Draining
        [false, false, false, false, true], // Out
    ];
    let mut allowed = 0;
    for (i, from) in states.iter().enumerate() {
        for (j, to) in states.iter().enumerate() {
            let want = table[i][j];
            assert_eq!(
                from.may_become(*to),
                want,
                "{} -> {}",
                from.as_str(),
                to.as_str()
            );
            allowed += usize::from(want);
        }
    }
    assert_eq!(allowed, 14, "the table itself: 5 stays and 9 moves");
    // the moves that would destroy data, named
    for (from, to) in [
        (In, BurnIn),
        (Draining, BurnIn),
        (In, New),
        (Draining, New),
        (Out, Draining),
        (Out, BurnIn),
        (Out, In),
        (Out, New),
    ] {
        assert!(!from.may_become(to), "{} -> {}", from.as_str(), to.as_str());
    }
}

#[test]
fn the_loosening_goes_server_first_then_datacenter() {
    let r = Rule::THREE_DCS_TWO_SERVERS;
    assert_eq!(r.limits(0), (2, 1));
    assert_eq!(r.limits(1), (2, 2));
    assert_eq!(r.limits(2), (3, 2));
    assert_eq!(r.limits(3), (3, 3));
    assert_eq!(r.limits(10), (6, 6));
    assert_eq!(Rule::named("one-server"), Some(Rule::ONE_SERVER));
    assert_eq!(Rule::THREE_DCS.name(), "three-dcs");
}

/// How many servers have to say "I hold it". One server has 1; three servers hold 2 pieces each, and 2 of them give the data back; with one
/// piece on a server it is 4.
#[test]
fn the_receipts_follow_the_rule_and_the_servers() {
    let by_rule = |map: ClusterMap| map.receipts_by_rule();
    assert_eq!(by_rule(grid(1, 1, 12, Rule::ONE_SERVER, even)), 1);
    assert_eq!(by_rule(grid(1, 3, 2, Rule::THREE_SERVERS, even)), 2);
    assert_eq!(by_rule(grid(3, 1, 2, Rule::THREE_DCS_ONE_SERVER, even)), 2);
    assert_eq!(by_rule(grid(3, 3, 2, Rule::THREE_DCS, even)), 4);
    // two servers that take data, whatever the rule would like
    let mut two = grid(3, 1, 1, Rule::MANY_DCS, even);
    two.disks[2].state = DiskState::Draining;
    assert_eq!(by_rule(two), 2);
    // and none yet
    assert_eq!(by_rule(grid(1, 1, 0, Rule::ONE_SERVER, even)), 1);
}

/// Under a map that asks for more receipts than there can be no app frees a copy, ever. So there is no such map, and none that asks for
/// no receipt.
#[test]
fn a_map_that_asks_for_receipts_nobody_can_give_is_refused() {
    let judge = |map: &ClusterMap, receipts_needed: u8| {
        let map = ClusterMap {
            receipts_needed,
            ..map.clone()
        };
        map.validate().is_ok()
    };
    let one = grid(1, 1, 12, Rule::ONE_SERVER, even);
    assert!(judge(&one, 1));
    assert!(!judge(&one, 0) && !judge(&one, 2));
    // 6 pieces with 2 on each server lie on 3 servers, also when there are 5
    let five = grid(1, 5, 1, Rule::THREE_SERVERS, even);
    assert!(judge(&five, 3) && !judge(&five, 4));
    // a server without a disk that takes data holds nothing
    let mut three = grid(1, 3, 1, Rule::THREE_SERVERS, even);
    three.disks[0].state = DiskState::Draining;
    assert!(judge(&three, 2) && !judge(&three, 3));
}

/// Somebody who can write into the database puts his own key into the row of server 1. A secret for server 1 is sealed only to the key
/// that the signed map names, and a server that was removed gets none, also not to its right key.
#[test]
fn a_secret_is_sealed_only_to_the_key_that_the_map_names() {
    let key = |byte| KemPublic {
        suite: azul_crypto::registry::SUITE_STRONG_1024,
        bytes: vec![byte; 1_665],
    };
    let mut server = crate::fixture::server(1, 1);
    server.seal = BoxId::of(&key(7));
    assert_eq!(server.takes_secrets_by(&key(7)), Ok(()));
    assert_eq!(server.takes_secrets_by(&key(8)), Err(NoSeal::OtherKey));
    server.state = ServerState::Removed;
    assert_eq!(server.takes_secrets_by(&key(7)), Err(NoSeal::Removed));
}

/// The operator gives a small account to whoever asks. RED when a map counts whose free account has no room or takes nobody, when the kind
/// of the account is no word that this program knows, or when a new cluster gives storage away before the operator said so.
#[test]
fn a_free_account_has_room_and_a_kind() {
    let mut m = grid(1, 2, 3, Rule::ONE_SERVER, even);
    assert_eq!(m.sign_up, SignUp::Invited);
    let free = FreeAccount {
        kind: AccountKind::Personal,
        bytes: 1,
        seats: 1,
    };
    for (account, good) in [
        (free, true),
        (FreeAccount { bytes: 0, ..free }, false),
        (FreeAccount { seats: 0, ..free }, false),
    ] {
        m.sign_up = SignUp::Free(account);
        assert_eq!(m.validate().is_ok(), good, "{account:?}");
    }
    let read = |text: &str| serde_json::from_str::<SignUp>(text).ok();
    let written = r#"{"free":{"kind":"personal","bytes":1,"seats":1}}"#;
    assert_eq!(read(written), Some(SignUp::Free(free)));
    assert_eq!(read(&written.replace("personal", "Personal")), None);
    assert_eq!(read(&written.replace("personal", "company")), None);
}

/// The registry takes a map only when somebody says what an account may use and somebody keeps the accounts. Every server takes such a map
/// for its files all the same, so nobody would notice before the first person wants an account.
#[test]
fn a_map_without_a_payments_key_or_a_voter_is_not_for_the_registry() {
    let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
    map.payments.clear();
    assert_eq!(map.validate(), Ok(()));
    assert_eq!(
        map.fits_the_registry(),
        Err(NotForTheRegistry::NoPaymentsKey)
    );
    map.payments = vec![payments_key(0)];
    assert_eq!(map.fits_the_registry(), Ok(()));

    let mut empty = first(CLUSTER, Rule::ONE_SERVER, 0);
    empty.payments = vec![payments_key(0)];
    assert_eq!(empty.validate(), Ok(()));
    assert_eq!(empty.fits_the_registry(), Err(NotForTheRegistry::NoVoters));
}
