//! The signed map comes into the registry. The maps and the signatures here are real ones, by keys of
//! fixed seeds.

use azlin_cluster_map::fixture::{
    disk, even, first, grid, issuer, issuer_for, map_key, map_key_for, map_key_of, pay_at, root,
    root_of, vouched, vouched_by, vouched_for, CLUSTER,
};
use azlin_cluster_map::keys::{KeyRow, MapKey, PublicKeys, Uses};
use azlin_cluster_map::map::{
    ClusterMap, DiskState, FreeAccount, GroupKey, PaymentsKey, Rule, ServerState, SignUp,
    VoterCount,
};
use azlin_cluster_map::sign::MapRow;
use azlin_keys::UnixTime;
use azlin_regbase::{
    AccountKind, AnchorSet, AnchorsFrom, KeyWindow, LeaderTime, LogIndex, MapHash, MetaGroupId,
    SignerId, SignerPublic, VoterId,
};

use crate::apply::{refusal_defects, ApplyCtx, Sure};
use crate::canon::{from_slice, to_vec};
use crate::cluster_rows::{RevokedKeys, TakenMap};
use crate::digest::registry_digest;
use crate::dispatch::map::{apply_map, MapCmd, MapRefused, MapReply, SentMap, KEYS_OF_A_MAP};
use crate::error::StoreError;
use crate::store::{Change, MemRegistry, Overlay, RegistryRead, RegistryStore};
use crate::testkit::filler_signer;

/// When the maps were made.
const MADE: i64 = 1_760_000_000;

/// The registry of a group, and what it answers.
#[derive(Clone, Default)]
struct Group {
    reg: MemRegistry,
}

impl Group {
    /// A group that took `map` as its first one.
    fn with(map: &ClusterMap) -> Group {
        let mut group = Group::default();
        let cmd = MapCmd::First {
            issuer: issuer(),
            map: signed(map),
        };
        assert_eq!(group.hears(&cmd), MapReply::Taken);
        group
    }

    fn hears(&mut self, cmd: &MapCmd) -> MapReply {
        let now = UnixTime::from_secs(1_800_000_000);
        let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(1), now, Sure::Agreed);
        let applied = apply_map(&self.reg, &ctx, cmd).expect("the store answers");
        self.reg.commit(&applied.changes).expect("a commit");
        applied.reply
    }

    fn next(&mut self, map: &ClusterMap) -> MapReply {
        self.hears(&MapCmd::Next(signed(map)))
    }

    /// What it hears to a map that is refused. The keys, the voters and the newest map stay.
    fn refuses(&mut self, sent: SentMap) -> MapRefused {
        let before = self.state();
        let MapReply::Refused(why) = self.hears(&MapCmd::Next(sent)) else {
            panic!("it was taken");
        };
        assert_eq!(self.state(), before);
        why
    }

    /// The number of the newest map, the keys and the voters.
    fn state(&self) -> (u64, AnchorsFrom, Vec<KeyWindow>, Vec<VoterId>) {
        let anchors = self.reg.anchors().expect("anchors");
        let voters = self.reg.voters().expect("voters");
        (
            self.taken().memory.epoch,
            anchors.from,
            anchors.payments,
            voters.as_slice().to_vec(),
        )
    }

    /// The map keys that the registry has.
    fn map_keys(&self) -> Vec<KeyRow> {
        self.reg.map_keys().expect("the store answers")
    }

    fn taken(&self) -> TakenMap {
        let taken = self.reg.taken_map().expect("the store answers");
        taken.expect("a map was taken")
    }

    /// Since when the first key of the payments service in the registry is revoked.
    fn revoked(&self, key: &SignerId) -> Option<LeaderTime> {
        let anchors = self.reg.anchors().expect("anchors");
        let window = anchors.payments.iter().find(|one| one.id() == *key);
        window.expect("the map names the key").revoked_from
    }
}

/// Some key, another one for each `n`.
fn public(n: u8) -> PublicKeys {
    map_key_of(&root(), 0, n).public().clone()
}

/// Its name in the registry.
fn name(n: u8) -> SignerId {
    SignerId::from_bytes(*public(n).signer_id().bytes())
}

fn pays(n: u8) -> PaymentsKey {
    PaymentsKey {
        key: public(n),
        from: MADE,
        until: None,
    }
}

/// Map 1: four servers in one place, of which three vote.
fn map_one() -> ClusterMap {
    let mut map = grid(1, 4, 1, Rule::ONE_SERVER, even);
    map.created_at = MADE;
    map.voters = VoterCount::Three;
    map.payments = vec![pays(20)];
    map
}

/// The map after `map`, with `change`.
fn after(map: &ClusterMap, change: impl FnOnce(&mut ClusterMap)) -> ClusterMap {
    let mut next = map.successor(MADE);
    change(&mut next);
    next
}

fn signed_by(key: &MapKey, map: &ClusterMap) -> SentMap {
    SentMap {
        row: key.sign(map).expect("a signature"),
        keys: vec![vouched(key, MADE)],
    }
}

fn signed(map: &ClusterMap) -> SentMap {
    signed_by(&map_key(1), map)
}

/// Map key `gen` with a word of the root key that ends every key before it. It counts from the second of the entry on, so nobody
/// can say that key 1 has one more day.
fn ends_the_older(gen: u32) -> KeyRow {
    let word = root().vouch(&map_key(gen), Uses::ALL, gen, 1_800_000_000);
    word.expect("a word of the root key")
}

/// `map` with the word of the root key that `counts` are the ones that count.
fn settling(map: &ClusterMap, counts: &[&ClusterMap]) -> SentMap {
    let sent = signed(map);
    let counts = counts.iter().map(|one| (one.epoch, hash_of(one))).collect();
    SentMap {
        row: root().settle(&sent.row, counts).expect("the word"),
        ..sent
    }
}

fn hash_of(map: &ClusterMap) -> MapHash {
    azlin_cluster_map::sign::map_hash(map)
}

#[test]
fn a_newer_map_brings_its_keys_and_voters_in_one_step() {
    let one = map_one();
    let mut group = Group::with(&one);
    let voters =
        |numbers: &[u64]| -> Vec<VoterId> { numbers.iter().copied().map(VoterId::new).collect() };
    assert_eq!(group.state().3, voters(&[1, 2, 3]));

    let two = after(&one, |map| {
        map.servers[1].state = ServerState::Removed;
        map.disks[1].state = DiskState::Out;
        map.payments = vec![
            PaymentsKey {
                until: Some(MADE + 60),
                ..pays(20)
            },
            pays(21),
        ];
        map.groups = vec![GroupKey {
            group: 0,
            key: public(30),
            from: MADE + 5,
            until: Some(MADE + 90),
        }];
    });
    let cmd = MapCmd::Next(signed(&two));
    let now = UnixTime::from_secs(1_800_000_000);
    let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(2), now, Sure::Agreed);
    let applied = apply_map(&group.reg, &ctx, &cmd).expect("the store answers");
    assert_eq!(applied.reply, MapReply::Taken);
    let kinds: Vec<&str> = applied
        .changes
        .iter()
        .map(|change| match change {
            Change::PutAnchors(_) => "keys",
            Change::PutVoters(_) => "voters",
            Change::PutTakenMap(_) => "map",
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["keys", "voters", "map"]);

    group.reg.commit(&applied.changes).expect("a commit");
    let anchors = group.reg.anchors().expect("anchors");
    let AnchorsFrom::Map(mark) = anchors.from else {
        panic!("they come from a map");
    };
    assert_eq!((mark.number().get(), *mark.hash()), (2, hash_of(&two)));
    let named: Vec<SignerId> = anchors.payments.iter().map(KeyWindow::id).collect();
    assert_eq!(named, [name(20), name(21)]);
    let at = |stamp: i64| UnixTime::from_secs(stamp.unsigned_abs());
    assert_eq!(anchors.payments[0].not_after, Some(at(MADE + 60)));
    let [(of_group, identity)] = anchors.identity.as_slice() else {
        panic!("one key of a group");
    };
    assert_eq!((*of_group, identity.id()), (MetaGroupId::FIRST, name(30)));
    assert_eq!(identity.not_before, at(MADE + 5));
    assert_eq!(identity.not_after, Some(at(MADE + 90)));
    assert_eq!(group.state().3, voters(&[1, 3, 4]));
}

#[test]
fn the_map_leaves_the_keys_of_the_operator_as_they_are() {
    let one = map_one();
    let mut group = Group::with(&one);
    let mut anchors = group.reg.anchors().expect("anchors");
    anchors.operator = vec![KeyWindow {
        public: filler_signer(7),
        not_before: UnixTime::from_secs(5),
        not_after: None,
        revoked_from: None,
    }];
    group.reg.seed(&[Change::PutAnchors(anchors.clone())]);
    assert_eq!(group.next(&after(&one, |_| {})), MapReply::Taken);
    let now = group.reg.anchors().expect("anchors");
    assert_eq!(now.operator, anchors.operator);
}

#[test]
fn an_older_map_and_a_second_one_with_this_number_are_refused() {
    let one = map_one();
    let two = after(&one, |_| {});
    let other = after(&one, |map| map.disks[0].weight_milli = 500);
    let mut group = Group::with(&one);
    assert_eq!(group.next(&two), MapReply::Taken);
    assert_eq!(group.next(&two), MapReply::Same);
    assert_eq!(group.refuses(signed(&one)), MapRefused::Older);
    assert_eq!(group.taken().memory.dispute, None);
    let why = group.refuses(signed(&other));
    assert_eq!(why, MapRefused::AnotherWithThisNumber);

    // It is written down, once, and stops every later map: nobody knows which of the two counts.
    let written = group.taken();
    let dispute = written.memory.dispute.clone().expect("a dispute");
    assert_eq!((dispute.epoch, dispute.hashes.len()), (2, 2));
    let why = group.refuses(signed(&other));
    assert_eq!(why, MapRefused::AnotherWithThisNumber);
    assert_eq!(group.taken(), written);
    assert_eq!(group.next(&two), MapReply::Same);
    for three in [after(&two, |_| {}), after(&other, |_| {})] {
        let why = group.refuses(signed(&three));
        assert_eq!(why, MapRefused::AnotherWithThisNumber);
    }
}

#[test]
fn the_word_of_the_root_key_ends_a_dispute() {
    let one = map_one();
    let two = after(&one, |_| {});
    let other = after(&one, |map| map.disks[0].weight_milli = 500);
    let three = after(&two, |_| {});
    let four = after(&three, |map| map.payments = vec![pays(20), pays(21)]);

    // One group took 2. One took the other 2, and hears of the first one by the map that is built on
    // it. The word says that 2 and 3 count, so both take 4.
    for held in [&two, &other] {
        let mut group = Group::with(&one);
        assert_eq!(group.next(held), MapReply::Taken);
        let shown = if held == &two { &other } else { &three };
        let why = group.refuses(signed(shown));
        assert_eq!(why, MapRefused::AnotherWithThisNumber);
        let why = group.refuses(signed(&four));
        assert_eq!(why, MapRefused::AnotherWithThisNumber);

        let settled = settling(&four, &[&two, &three]);
        // the word belongs to map 4 and to no other one
        let sig = settled.row.sig.clone();
        let word = sig.splitn(3, '.').nth(2).expect("the word");
        let five = signed(&after(&four, |_| {}));
        let stolen = SentMap {
            row: MapRow {
                sig: format!("{}.{word}", five.row.sig),
                ..five.row
            },
            ..five
        };
        assert_eq!(group.refuses(stolen), MapRefused::NoWordOfTheRoot);

        assert_eq!(group.hears(&MapCmd::Next(settled)), MapReply::Settled);
        assert_eq!(group.taken().memory.dispute, None);
        assert_eq!(group.state().2.len(), 2);
        assert_eq!(group.next(&after(&four, |_| {})), MapReply::Taken);
    }
}

#[test]
fn a_revoked_key_stays_revoked_after_the_next_map() {
    let one = map_one();
    let mut group = Group::with(&one);
    let from = UnixTime::from_secs(1_790_000_000);
    let mut anchors = group.reg.anchors().expect("anchors");
    anchors.payments[0].revoked_from = Some(from);
    group.reg.seed(&[Change::PutAnchors(anchors)]);

    let two = after(&one, |_| {});
    assert_eq!(group.next(&two), MapReply::Taken);
    assert_eq!(group.revoked(&name(20)), Some(from));

    // Map 3 leaves the key out, and so do the keys in the registry. Map 4 names it again: by mistake,
    // or because somebody has the map key.
    let three = after(&two, |map| map.payments = vec![pays(21)]);
    assert_eq!(group.next(&three), MapReply::Taken);
    assert_eq!(group.taken().revoked.since(&name(20)), Some(from));
    let four = after(&three, |map| map.payments = vec![pays(20), pays(21)]);
    assert_eq!(group.next(&four), MapReply::Taken);
    assert_eq!(group.revoked(&name(20)), Some(from));
    assert_eq!(group.revoked(&name(21)), None);
}

#[test]
fn the_root_key_comes_with_the_first_map_and_stays() {
    let one = map_one();
    let mut group = Group::default();
    let next = MapCmd::Next(signed(&one));
    let no_root = MapReply::Refused(MapRefused::NoRootKey);
    assert_eq!(group.hears(&next), no_root);
    assert_eq!(group.reg.issuer(), Ok(None));

    // a first map that does not hold brings no root key either
    let theirs = MapCmd::First {
        issuer: issuer_for(&root_of(2), CLUSTER),
        map: signed(&one),
    };
    let not_signed = MapReply::Refused(MapRefused::NotSigned);
    assert_eq!(group.hears(&theirs), not_signed);
    assert_eq!(group.reg.issuer(), Ok(None));

    let mut group = Group::with(&one);
    assert_eq!(group.reg.issuer(), Ok(Some(issuer())));
    for map in [&one, &after(&one, |_| {})] {
        for issuer in [issuer(), issuer_for(&root_of(2), CLUSTER)] {
            let map = signed(map);
            let again = group.hears(&MapCmd::First { issuer, map });
            assert_eq!(again, MapReply::Refused(MapRefused::HasARootKey));
        }
    }
    assert_eq!(group.reg.issuer(), Ok(Some(issuer())));
    assert_eq!(group.taken().memory.epoch, 1);
}

#[test]
fn a_map_that_the_operator_did_not_sign_for_this_cluster_is_refused() {
    let one = map_one();
    let two = after(&one, |_| {});
    let mut group = Group::with(&one);
    let key = map_key(1);
    let good = signed(&two);

    // the row of the key is right, and somebody else signed the map
    let thief = map_key_of(&root(), 1, 9);
    let forged = SentMap {
        row: thief.sign(&two).expect("a signature"),
        ..good.clone()
    };
    assert_eq!(group.refuses(forged), MapRefused::NotSigned);
    // another root key vouches for the next key
    let key = map_key(2);
    let vouched = SentMap {
        row: key.sign(&two).expect("a signature"),
        keys: vec![vouched_by(&root_of(2), &key, MADE)],
    };
    assert_eq!(group.refuses(vouched), MapRefused::NotSigned);
    // one letter of the text is another one
    let changed = SentMap {
        row: MapRow {
            body: good.row.body.replacen("s1", "s9", 1),
            ..good.row.clone()
        },
        ..good.clone()
    };
    assert_eq!(group.refuses(changed), MapRefused::NotSigned);
    // what stands around the text says another number than the text
    let wrong = SentMap {
        row: MapRow {
            epoch: 3,
            ..good.row.clone()
        },
        ..good.clone()
    };
    assert_eq!(group.refuses(wrong), MapRefused::Unreadable);

    // the cluster for trials of the same operator
    let trials = issuer_for(&root(), "trials");
    let theirs = after(&one, |map| map.cluster = "trials".into());
    let sent = signed_by(&map_key_for(trials, 1, 2), &theirs);
    assert_eq!(group.refuses(sent.clone()), MapRefused::OtherCluster);
    let renamed = SentMap {
        row: MapRow {
            cluster: CLUSTER.into(),
            ..sent.row
        },
        ..sent
    };
    assert_eq!(group.refuses(renamed), MapRefused::NotSigned);

    // and the good one is taken after all of them
    assert_eq!(group.hears(&MapCmd::Next(good)), MapReply::Taken);
}

#[test]
fn a_map_key_that_was_replaced_signs_no_later_map() {
    let one = map_one();
    let two = after(&one, |_| {});
    let three = after(&two, |_| {});
    let mut group = Group::with(&one);
    let by_the_next = MapCmd::Next(signed_by(&map_key(2), &two));
    assert_eq!(group.hears(&by_the_next), MapReply::Taken);
    assert_eq!(group.refuses(signed(&three)), MapRefused::ReplacedKey);
}

/// Somebody has stolen map key 1 and leads the group from a server that he took over. He signs a map that names a payments key of his own.
/// The operator has made key 2, and no map of key 2 is there yet. RED when the registry asks only the key that comes with a map.
#[test]
fn a_replaced_map_key_brings_no_payments_key() {
    let one = map_one();
    let thiefs = after(&one, |map| map.payments.push(pays(66)));
    let mut group = Group::with(&one);
    let mut too_late = group.clone();
    assert_eq!(
        too_late.next(&thiefs),
        MapReply::Taken,
        "nobody knows it yet"
    );

    let key_two = MapCmd::Keys(vec![ends_the_older(2)]);
    assert_eq!(group.hears(&key_two), MapReply::KeysTaken);
    let before = group.state();
    assert_eq!(before.0, 1, "the map is the same one");
    assert_eq!(group.refuses(signed(&thiefs)), MapRefused::ReplacedKey);
    // he leaves key 2 out of what he sends, or says that it is another one
    let mut renamed = signed(&thiefs);
    renamed.keys = vec![vouched(&map_key_of(&root(), 2, 9), MADE)];
    assert_eq!(group.refuses(renamed), MapRefused::ReplacedKey);

    let honest = after(&one, |map| map.payments.push(pays(21)));
    let by_key_two = MapCmd::Next(SentMap {
        row: map_key(2).sign(&honest).expect("a signature"),
        keys: Vec::new(),
    });
    assert_eq!(group.hears(&by_key_two), MapReply::Taken);
    assert_eq!(group.state().2.len(), 2);
}

#[test]
fn a_map_key_comes_once_and_stays() {
    let one = map_one();
    let mut group = Group::default();
    let two = vouched(&map_key(2), MADE);
    let brings = |keys: &[&KeyRow]| MapCmd::Keys(keys.iter().copied().cloned().collect());
    let no_root = MapReply::Refused(MapRefused::NoRootKey);
    assert_eq!(group.hears(&brings(&[&two])), no_root);
    assert!(group.map_keys().is_empty());

    let mut group = Group::with(&one);
    let first = group.map_keys();
    assert_eq!(first.iter().map(|key| key.gen).collect::<Vec<_>>(), [1]);
    assert_eq!(group.hears(&brings(&[&two])), MapReply::KeysTaken);
    let both = [first[0].clone(), two.clone()];
    assert_eq!(group.map_keys(), both);
    assert_eq!(group.hears(&brings(&[&two, &first[0]])), MapReply::Same);
    assert_eq!(group.hears(&brings(&[])), MapReply::Same);

    // none of these counts, and none takes the place of one that does
    let another = vouched(&map_key_of(&root(), 2, 9), MADE);
    let by_a_thief = vouched_by(&root_of(9), &map_key(3), MADE);
    let of_the_trials = vouched(&map_key_for(issuer_for(&root(), "trials"), 3, 1), MADE);
    let mut longer = vouched(&map_key(3), MADE);
    longer.lowest = 3;
    for (key, why) in [
        (&another, MapRefused::AnotherKeyWithThisNumber),
        (&by_a_thief, MapRefused::NotSigned),
        (&of_the_trials, MapRefused::OtherCluster),
        (&longer, MapRefused::NotSigned),
    ] {
        assert_eq!(group.hears(&brings(&[key])), MapReply::Refused(why));
        assert_eq!(group.map_keys(), both);
    }
    // a good one beside a bad one is taken
    let three = vouched(&map_key(3), MADE);
    assert_eq!(
        group.hears(&brings(&[&by_a_thief, &three])),
        MapReply::KeysTaken
    );
    assert_eq!(group.map_keys(), [both[0].clone(), two, three]);
}

/// The leader sends a map that is refused, and with it the next map key.
#[test]
fn the_keys_of_a_refused_map_stay() {
    let one = map_one();
    let two = after(&one, |_| {});
    let mut group = Group::with(&one);
    assert_eq!(group.next(&two), MapReply::Taken);
    let mut older = signed(&one);
    // key 1 signs for one more day beside it
    older.keys.push(vouched(&map_key(2), 1_800_000_000));
    assert_eq!(group.refuses(older), MapRefused::Older);
    assert_eq!(group.map_keys().len(), 2);
}

/// The root key lets key 2 sign something that this program does not know. A server with a newer program takes the row.
#[test]
fn a_map_key_of_a_later_release_stops_this_server_and_is_not_refused() {
    let mut group = Group::with(&map_one());
    let row = vouched_for(&map_key(2), "map,parcels", MADE);
    let ctx = ApplyCtx::new(
        MetaGroupId::FIRST,
        LogIndex::new(2),
        UnixTime::from_secs(1_800_000_000),
        Sure::Agreed,
    );
    let applied = apply_map(&group.reg, &ctx, &MapCmd::Keys(vec![row]));
    assert_eq!(applied, Err(StoreError::NeedsUpdate.into()));

    // The root never said this. Whoever sends it stops no server.
    let mut made_up = vouched(&map_key(2), MADE);
    made_up.uses.push_str(",parcels");
    let before = group.map_keys();
    let not_signed = MapReply::Refused(MapRefused::NotSigned);
    assert_eq!(group.hears(&MapCmd::Keys(vec![made_up])), not_signed);
    assert_eq!(group.map_keys(), before);
}

/// What the order asks before, the store asks again.
#[test]
fn a_store_replaces_no_map_key() {
    let group = Group::with(&map_one());
    let first = group.map_keys();
    let another = Change::AddMapKey(vouched(&map_key_of(&root(), 1, 9), MADE));
    let two = vouched(&map_key(2), MADE);
    let mut reg = group.reg.clone();
    let both = [Change::AddMapKey(two.clone()), another.clone()];
    assert!(matches!(reg.commit(&both), Err(StoreError::Corrupt(_))));
    assert_eq!(reg.map_keys(), Ok(first.clone()), "all or none");

    let mut over = Overlay::new(&group.reg);
    over.push(&[Change::AddMapKey(two.clone()), another]);
    assert_eq!(over.map_keys(), Ok(vec![first[0].clone(), two]));
}

#[test]
fn every_field_of_a_map_key_is_in_the_digest() {
    let row = vouched(&map_key(2), MADE);
    let digest = |row: &KeyRow| {
        let mut reg = MemRegistry::default();
        reg.seed(&[Change::AddMapKey(row.clone())]);
        registry_digest(&reg).expect("a digest")
    };
    type Edit = fn(&mut KeyRow);
    let edits: [Edit; 7] = [
        |row| row.gen = 3,
        |row| row.cluster.push('x'),
        |row| row.uses.push('x'),
        |row| row.lowest = 1,
        |row| row.pubkey.push('x'),
        |row| row.vouch.push('x'),
        |row| row.activated_at += 1,
    ];
    let mut seen = vec![
        registry_digest(&MemRegistry::default()).expect("a digest"),
        digest(&row),
    ];
    for edit in edits {
        let mut other = row.clone();
        edit(&mut other);
        assert_eq!(from_slice(&to_vec(&other)), Ok(other.clone()));
        let digest = digest(&other);
        assert!(!seen.contains(&digest), "{other:?}");
        seen.push(digest);
    }
}

/// The operator opens the cluster to everybody, and closes it again.
#[test]
fn the_registry_knows_from_the_map_who_gets_an_account() {
    let one = map_one();
    let mut group = Group::with(&one);
    assert_eq!(group.taken().sign_up, SignUp::Invited);
    let free = SignUp::Free(FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    });
    let mut map = one;
    let mut seen = vec![registry_digest(&group.reg)];
    for sign_up in [free, SignUp::Paid] {
        map = after(&map, |map| {
            map.sign_up = sign_up;
            map.pay_at = pay_at();
        });
        assert_eq!(group.next(&map), MapReply::Taken);
        assert_eq!(group.taken().sign_up, sign_up);
        assert_eq!(from_slice(&to_vec(&group.taken())), Ok(group.taken()));
        let digest = registry_digest(&group.reg);
        assert!(!seen.contains(&digest));
        seen.push(digest);
    }
}

#[test]
fn a_removed_server_does_not_come_back() {
    let one = map_one();
    let two = after(&one, |map| {
        map.servers[3].state = ServerState::Removed;
        map.disks[3].state = DiskState::Out;
    });
    let back = after(&two, |map| {
        map.servers[3].state = ServerState::Member;
        map.disks.push(disk(50, 4));
    });
    let mut group = Group::with(&one);
    assert_eq!(group.next(&two), MapReply::Taken);
    assert_eq!(group.refuses(signed(&back)), MapRefused::TakesBack);
}

#[test]
fn a_map_without_what_the_registry_needs_is_refused() {
    let one = map_one();
    let mut group = Group::with(&one);
    let nobody_pays = after(&one, |map| map.payments = Vec::new());
    let why = group.refuses(signed(&nobody_pays));
    assert_eq!(why, MapRefused::NoPaymentsKey);
    let too_early = after(&one, |map| map.payments[0].from = -1);
    let why = group.refuses(signed(&too_early));
    assert_eq!(why, MapRefused::Unreadable);

    let mut empty = first(CLUSTER, Rule::ONE_SERVER, MADE);
    empty.payments = vec![pays(20)];
    let mut group = Group::default();
    let founding = MapCmd::First {
        issuer: issuer(),
        map: signed(&empty),
    };
    let no_voters = MapReply::Refused(MapRefused::NoVoters);
    assert_eq!(group.hears(&founding), no_voters);
    assert_eq!(group.reg.issuer(), Ok(None));
}

/// The registry remembers each payments key that was revoked, also when no map names it any more. When that list is full it takes no
/// map, because a stolen key that it forgets would count again.
#[test]
fn a_list_of_revoked_keys_that_is_full_takes_no_map() {
    let one = map_one();
    let mut group = Group::with(&one);
    let some_time = UnixTime::from_secs(5);
    let revoked = |number: usize| {
        let mut key = public(1).to_bytes();
        key[..8].copy_from_slice(&number.to_be_bytes());
        KeyWindow {
            public: SignerPublic::new(KEYS_OF_A_MAP, &key).expect("a key of this length"),
            not_before: some_time,
            not_after: None,
            revoked_from: Some(some_time),
        }
    };
    let mut taken = group.taken();
    taken.revoked.learn(&AnchorSet {
        payments: (0..=RevokedKeys::MOST).map(revoked).collect(),
        ..group.reg.anchors().expect("anchors")
    });
    assert_eq!(taken.revoked.count(), RevokedKeys::MOST + 1);
    group.reg.seed(&[Change::PutTakenMap(taken)]);
    let why = group.refuses(signed(&after(&one, |_| {})));
    assert_eq!(why, MapRefused::TooManyKeys);
}

#[test]
fn every_server_comes_to_the_same_rows() {
    let one = map_one();
    let other = after(&one, |map| map.disks[0].weight_milli = 500);
    let orders = [
        MapCmd::First {
            issuer: issuer(),
            map: signed(&one),
        },
        MapCmd::Next(signed(&after(&one, |_| {}))),
        MapCmd::Next(signed(&other)),
    ];
    let (mut here, mut there) = (Group::default(), Group::default());
    let mut seen = Vec::new();
    for order in &orders {
        // the other server reads the order out of the log
        let read: MapCmd = from_slice(&to_vec(order)).expect("an order");
        assert_eq!(&read, order);
        assert_eq!(here.hears(order), there.hears(&read));
        let digest = registry_digest(&here.reg).expect("a digest");
        assert_eq!(registry_digest(&there.reg), Ok(digest));
        // each step can be seen in the digest, also the dispute that the last one opens
        assert!(!seen.contains(&digest));
        seen.push(digest);
        let taken = here.taken();
        assert_eq!(from_slice(&to_vec(&taken)), Ok(taken));
    }
}

#[test]
fn every_refusal_has_a_code_and_a_word() {
    for why in &MapRefused::VARIANTS {
        assert_eq!(refusal_defects(why), Vec::<&str>::new(), "{why:?}");
    }
}
