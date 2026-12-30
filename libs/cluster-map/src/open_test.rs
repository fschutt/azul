use super::*;
use crate::fixture::{
    even, grid, issuer_for, link, map_key, map_key_for, map_key_of, root, root_of, vouched,
    vouched_by, PORT,
};
use crate::keys::{MapKey, RestoreSigRefusal};
use crate::map::{ClusterMap, Rule, ServerState};
use crate::seeds::Seed;

const T0: i64 = 1_760_000_000;

fn map(epoch: u64) -> ClusterMap {
    let mut m = grid(1, 3, 1, Rule::ONE_SERVER, even);
    m.cluster = "eu1".into();
    m.epoch = epoch;
    m
}

/// `map` signed by `key`, as a server hands it out.
fn signed(key: &MapKey, map: &ClusterMap) -> SignedMap {
    SignedMap::of(&key.sign(map).expect("signs"), &vouched(key, T0))
}

fn bytes(map: &ClusterMap) -> Vec<u8> {
    signed(&map_key(0), map).to_bytes().expect("bytes")
}

fn anchors() -> Anchors {
    Anchors {
        root: root().id(),
        cluster: Some("eu1".into()),
    }
}

fn why(signed: &[u8], anchors: &Anchors, seen: &Seen) -> Refused {
    open(signed, anchors, seen).expect_err("refused")
}

#[test]
fn an_app_reads_the_servers_out_of_a_signed_map() {
    let mut m = map(4);
    m.servers[1].state = ServerState::Removed;
    m.disks[1].state = DiskState::Out;
    m.disks[2].state = DiskState::Draining;
    let sent = bytes(&m);
    let opened = open(&sent, &anchors(), &Seen::Never).expect("a map");
    assert_eq!(opened.epoch(), 4);
    let dial = |server: ServerId, standing| Dial {
        server,
        key: link(server),
        udp: vec![SocketAddr::from(([10, 0, 0, server as u8], PORT))],
        standing,
    };
    assert_eq!(
        opened.servers(),
        [dial(1, Standing::Serving), dial(3, Standing::Leaving)]
    );
    // the same bytes again are the same map
    let again = open(&sent, &anchors(), &opened.seen()).expect("the same map");
    assert_eq!(again, opened);
    // and so is the same map with a new signature, which has other bytes each time
    let again = open(&bytes(&m), &anchors(), &opened.seen()).expect("the same map");
    assert_eq!((again.hash, again.map), (opened.hash, opened.map));
}

/// The app starts again, reads the copy it kept, and asks a server that gives it an older map: signed, whole, and refused. A second map
/// with the number of the one it has is refused as well, and a newer one is taken.
#[test]
fn an_older_map_is_refused_after_a_restart() {
    let (old, now) = (bytes(&map(3)), bytes(&map(4)));
    let seen = open(&now, &anchors(), &Seen::Never).expect("a map").seen();
    let seen = open(&now, &anchors(), &seen).expect("the copy").seen();
    assert_eq!(
        why(&old, &anchors(), &seen),
        Refused::Older {
            seen: 4,
            offered: 3
        }
    );
    let mut other = map(4);
    other.disks[0].weight_milli = 500;
    assert_eq!(
        why(&bytes(&other), &anchors(), &seen),
        Refused::Fork { epoch: 4 }
    );
    assert!(open(&bytes(&map(5)), &anchors(), &seen).is_ok());
}

/// Map key 0 was stolen, and the operator replaced it: map 5 is signed by key 1. The thief signs a map 6 with a server of his own, and
/// the root did vouch for his key once. An app that has seen map 5 takes neither his map nor his list of the seeds, also after a
/// restart, when it has nothing but the copy of map 5.
#[test]
fn a_map_by_a_replaced_key_is_refused() {
    let (stolen, new) = (map_key(0), map_key(1));
    let kept = signed(&new, &map(5)).to_bytes().expect("bytes");
    let before = open(&bytes(&map(4)), &anchors(), &Seen::Never).expect("a map");
    let taken = open(&kept, &anchors(), &before.seen()).expect("the next map");
    let copy = open(&kept, &anchors(), &Seen::Never).expect("the copy");
    let refused = Refused::ReplacedKey {
        seen: 1,
        offered: 0,
    };
    for seen in [taken.seen(), copy.seen()] {
        assert_eq!(why(&bytes(&map(6)), &anchors(), &seen), refused);
        assert_eq!(
            open_seeds(&seeds_of(&map(6)), &anchors(), &seen),
            Err(refused.clone())
        );
        let next = signed(&new, &map(6)).to_bytes().expect("bytes");
        assert!(open(&next, &anchors(), &seen).is_ok());
    }

    // the key that signed the map of the app is the one whose restore it follows
    let trust = taken.key.trust_alone(&anchors().root);
    let check = |key: &MapKey| {
        let signature = key.sign_restore(b"restore 1").expect("signs");
        let name = key.public().map_key_id();
        trust.check_restore(&name, b"restore 1", &signature, T0)
    };
    assert_eq!(check(&new), Ok(()));
    let key = stolen.public().map_key_id();
    assert_eq!(check(&stolen), Err(RestoreSigRefusal::UnknownKey { key }));
}

#[test]
fn a_map_of_another_operator_or_cluster_is_refused() {
    let theirs = root_of(2);
    let key = map_key_of(&theirs, 0, 1);
    let mut m = map(4);
    m.root = theirs.id();
    let row = key.sign(&m).expect("signs");
    let foreign = SignedMap::of(&row, &vouched_by(&theirs, &key, T0));
    let foreign = foreign.to_bytes().expect("bytes");
    assert_eq!(why(&foreign, &anchors(), &Seen::Never), Refused::NotSigned);
    let mut second = map(4);
    second.cluster = "us1".into();
    let us1 = map_key_for(issuer_for(&root(), "us1"), 0, 1);
    let second = signed(&us1, &second).to_bytes().expect("bytes");
    assert_eq!(
        why(&second, &anchors(), &Seen::Never),
        Refused::OtherCluster {
            named: "us1".into()
        }
    );
    // at the first contact the name is not known yet
    let first = Anchors {
        cluster: None,
        ..anchors()
    };
    assert!(open(&second, &first, &Seen::Never).is_ok());
}

/// Any byte of the text, a signature of another key, and the root's word for another key: not signed. Cut bytes: not readable.
#[test]
fn a_map_that_was_touched_is_refused() {
    let good = signed(&map_key(0), &map(4));
    let judge = |s: &SignedMap| why(&s.to_bytes().expect("bytes"), &anchors(), &Seen::Never);
    let mut touched = good.clone();
    touched.body = good.body.replacen("16000", "16001", 1);
    assert_eq!(judge(&touched), Refused::NotSigned);
    let thief = map_key_of(&root(), 0, 9);
    let mut forged = signed(&thief, &map(4));
    assert!(open(&forged.to_bytes().expect("bytes"), &anchors(), &Seen::Never).is_ok());
    forged.key = good.key.clone();
    assert_eq!(judge(&forged), Refused::NotSigned);
    let mut borrowed = good.clone();
    borrowed.key.pubkey = thief.public().to_string();
    borrowed.sig = signed(&thief, &map(4)).sig;
    assert_eq!(judge(&borrowed), Refused::NotSigned);
    let whole = good.to_bytes().expect("bytes");
    let cuts: [&[u8]; 3] = [&whole[..whole.len() - 1], &whole[..100], &[]];
    for cut in cuts {
        assert!(matches!(
            why(cut, &anchors(), &Seen::Never),
            Refused::Unreadable { .. }
        ));
    }
}

/// "Update this program" only for a map that the operator signed. The same high number under another signature is not signed, or
/// anybody could stop every app with it.
#[test]
fn a_later_form_asks_for_an_update_only_when_it_is_signed() {
    let body = r#"{"form":3,"map":{"cluster":"eu1"},"later":1}"#;
    let of = |key: &MapKey| SignedMap {
        key: vouched(&map_key(0), T0),
        sig: key.sign_map(body).expect("signs"),
        body: body.into(),
    };
    let judge = |s: SignedMap| why(&s.to_bytes().expect("bytes"), &anchors(), &Seen::Never);
    assert_eq!(
        judge(of(&map_key(0))),
        Refused::NewerThanThisProgram {
            raised: LaterRelease::Form(3)
        }
    );
    assert_eq!(judge(of(&map_key_of(&root(), 0, 9))), Refused::NotSigned);
}

/// The length is looked at before anything is read: a valid map with a megabyte of spaces behind it is not even begun.
#[test]
fn more_bytes_than_a_map_can_have_are_refused_unread() {
    let mut long = bytes(&map(4));
    long.resize(MAX_SIGNED, b' ');
    assert!(open(&long, &anchors(), &Seen::Never).is_ok());
    long.push(b' ');
    assert!(matches!(
        why(&long, &anchors(), &Seen::Never),
        Refused::Unreadable { .. }
    ));
}

/// The list that a stranger gets of `map`.
fn seeds_of(map: &ClusterMap) -> Vec<u8> {
    let key = map_key(0);
    let row = key.sign(map).expect("signs");
    let list = SignedSeeds::of(&row, map, &vouched(&key, T0));
    list.to_bytes().expect("bytes")
}

/// Somebody without an account learns the seeds, who runs the cluster, how to get an account and nothing else: no address between the
/// servers, no name of another server and no disk stands in the bytes.
#[test]
fn a_stranger_gets_the_seeds_and_not_the_map() {
    let mut m = map(4);
    m.seeds = vec![1, 3];
    let bytes = seeds_of(&m);
    let list = open_seeds(&bytes, &anchors(), &Seen::Never).expect("a list");
    let seed = |server: ServerId| Seed {
        key: link(server),
        udp: vec![SocketAddr::from(([10, 0, 0, server as u8], PORT))],
    };
    assert_eq!(list.seeds, [seed(1), seed(3)]);
    assert_eq!((list.operator.as_str(), list.epoch), ("Test", 4));
    let text = String::from_utf8(bytes).expect("text");
    let hidden = [link(2).to_string(), ":9001".into(), "capacity".into()];
    for word in &hidden {
        assert!(!text.contains(word), "{word}");
        assert!(crate::sign::text_of(&m).contains(word), "{word}");
    }
}

/// The app was a stranger first and has the map now. A list of an older map, a list that was touched, the list in place of the map and
/// the map in place of the list are refused.
#[test]
fn a_list_of_seeds_is_judged_like_a_map() {
    let mut old = map(3);
    old.seeds = vec![1];
    let mut now = map(4);
    now.seeds = vec![1];
    let seen = open(&bytes(&now), &anchors(), &Seen::Never).expect("a map");
    let seen = seen.seen();
    let list = seeds_of(&now);
    assert!(open_seeds(&list, &anchors(), &seen).is_ok());
    let no = |bytes: &[u8]| open_seeds(bytes, &anchors(), &seen).expect_err("refused");
    assert_eq!(
        no(&seeds_of(&old)),
        Refused::Older {
            seen: 4,
            offered: 3
        }
    );
    let mut other = now.clone();
    other.disks[0].weight_milli = 500;
    assert_eq!(no(&seeds_of(&other)), Refused::Fork { epoch: 4 });
    let text = String::from_utf8(list.clone()).expect("text");
    let touched = text.replacen("10.0.0.1", "10.0.0.9", 1);
    assert_eq!(no(touched.as_bytes()), Refused::NotSigned);
    assert_eq!(no(&bytes(&now)), Refused::NotSigned);
    assert_eq!(why(&list, &anchors(), &seen), Refused::NotSigned);
}
