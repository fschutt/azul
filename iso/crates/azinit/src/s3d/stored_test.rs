//! What a cluster says about an object, from the answers of its servers, and the receipt that one of them signs.

use azlin_content::pack::pack_name;
use azlin_content::PackId;
use azlin_mesh::Id;
use azlin_regbase::{
    document_verifier, signing_input, MapEpoch, MapHash, ObjectName, SignatureSet, SignerPublic,
    SpaceId,
};

use super::super::cluster::net::id_of;
use super::*;

/// The map with this number.
fn map(number: u64) -> MapMark {
    let hash = MapHash::of(&format!("map {number}"));
    MapMark::new(MapEpoch::new(number).unwrap(), hash).unwrap()
}

fn at(places: &[usize]) -> Positions {
    let places = places.iter();
    places.fold(Positions::NONE, |all, place| all.with(*place))
}

/// These pieces of a stripe, each on the disk where the map wants it.
fn home(places: &[usize]) -> Stripe {
    Stripe {
        there: at(places),
        at_home: at(places),
    }
}

/// These pieces, on a disk that only keeps them for another one.
fn away(places: &[usize]) -> Stripe {
    Stripe {
        there: at(places),
        at_home: Positions::NONE,
    }
}

/// A server of the first map whose disks have all said what they have.
fn has(stripes: Vec<Stripe>) -> Holds {
    Holds {
        map: map(1),
        stripes,
        disks: Disks::AllSaid,
        receipt: None,
    }
}

// ---- the numbers of the parts ----

/// Two stripes lie turned against each other on three servers. RED when a server signs for the places of one stripe only:
/// whoever adds the parts up then counts a piece that is not there.
#[test]
fn a_part_is_the_same_share_of_every_stripe() {
    let first = [Some(1), Some(1), Some(2), Some(2), Some(3), Some(3)];
    let turned = [Some(3), Some(1), Some(1), Some(2), Some(2), Some(3)];
    // what each server has of its own stripes comes out as the same two parts
    for (server, of_first, of_turned, wanted) in [
        (1, [0, 1], [1, 2], [0, 1]),
        (2, [2, 3], [3, 4], [2, 3]),
        (3, [4, 5], [0, 5], [4, 5]),
    ] {
        assert_eq!(parts(at(&of_first), &first), at(&wanted), "server {server}");
        assert_eq!(
            parts(at(&of_turned), &turned),
            at(&wanted),
            "server {server}"
        );
    }
}

/// RED when two pieces of one stripe get the same number: with them somebody could count 4 parts and have 3 pieces.
#[test]
fn every_piece_of_a_stripe_has_a_number_of_its_own() {
    for homes in [
        [Some(1), Some(1), Some(1), Some(1), Some(1), Some(1)],
        [Some(3), None, Some(1), Some(2), None, Some(1)],
        [None; SHARDS],
    ] {
        let mut seen = Positions::NONE;
        for place in 0..SHARDS {
            let part = parts(at(&[place]), &homes);
            assert_eq!(part.count(), 1);
            assert_eq!(part.and(seen), Positions::NONE, "place {place}: {homes:?}");
            seen = seen.or(part);
        }
        assert_eq!(seen, Positions::ALL);
    }
}

/// A server of another version can send any byte. RED when the two bits above the six pieces count as pieces.
#[test]
fn there_are_six_pieces_and_no_more() {
    assert_eq!(Positions(0xff).count(), SHARDS);
    assert_eq!(at(&[6, 7, 64, usize::MAX]).count(), 0);
    assert!(!Positions::ALL.has(SHARDS));
}

// ---- how safe an object is ----

#[test]
fn three_servers_with_two_pieces_each_may_lose_one() {
    let servers = [
        has(vec![home(&[0, 1])]),
        has(vec![home(&[2, 3])]),
        has(vec![home(&[4, 5])]),
    ];
    let may_lose = MayLose::OneServer;
    assert_eq!(weigh(1, &map(1), &servers), Pieces::Home { may_lose });
    // six servers with one each may lose two
    let servers: Vec<Holds> = (0..SHARDS).map(|place| has(vec![home(&[place])])).collect();
    let may_lose = MayLose::TwoServers;
    assert_eq!(weigh(1, &map(1), &servers), Pieces::Home { may_lose });
}

/// A server is away and the two others keep its pieces. RED when that is "at home": the app then frees its own copy, and
/// with the next server the file is gone.
#[test]
fn pieces_on_two_servers_are_not_at_home() {
    let six_on_two = [
        has(vec![Stripe {
            there: at(&[0, 1, 4]),
            at_home: at(&[0, 1]),
        }]),
        has(vec![Stripe {
            there: at(&[2, 3, 5]),
            at_home: at(&[2, 3]),
        }]),
    ];
    let may_lose = MayLose::NoServer;
    let said = weigh(1, &map(1), &six_on_two);
    assert_eq!(said, Pieces::NotHome { may_lose });

    // 4 different pieces on each of the two: either of them is enough
    let four_each = [
        has(vec![away(&[0, 1, 4, 5])]),
        has(vec![away(&[2, 3, 4, 5])]),
    ];
    let may_lose = MayLose::OneServer;
    let said = weigh(1, &map(1), &four_each);
    assert_eq!(said, Pieces::NotHome { may_lose });
}

/// RED when the best stripe speaks for the whole object: a file with one stripe that cannot be read is no file.
#[test]
fn the_worst_stripe_decides() {
    let servers = [
        has(vec![home(&[0, 1]), home(&[0, 1])]),
        has(vec![home(&[2, 3]), home(&[2, 3])]),
        has(vec![home(&[4, 5]), Stripe::default()]),
    ];
    let may_lose = MayLose::NoServer;
    let said = weigh(2, &map(1), &servers);
    assert_eq!(said, Pieces::NotHome { may_lose });
}

/// RED when a server that goes by another map, or that speaks of another object, makes the pieces "at home".
#[test]
fn another_map_and_another_number_of_stripes_do_not_count() {
    let ours = [has(vec![home(&[0, 1])]), has(vec![home(&[2, 3])])];
    let third = has(vec![home(&[4, 5])]);
    let old = Holds {
        map: map(2),
        ..third.clone()
    };
    let longer = has(vec![home(&[4, 5]), home(&[4, 5])]);
    for (third, wanted) in [
        (
            third,
            Pieces::Home {
                may_lose: MayLose::OneServer,
            },
        ),
        // its pieces are there, so they count for what can be lost
        (
            old,
            Pieces::NotHome {
                may_lose: MayLose::OneServer,
            },
        ),
        (
            longer,
            Pieces::NotHome {
                may_lose: MayLose::NoServer,
            },
        ),
    ] {
        let servers = [ours[0].clone(), ours[1].clone(), third];
        assert_eq!(weigh(1, &map(1), &servers), wanted);
    }
}

#[test]
fn an_object_without_stripes_is_never_at_home() {
    let may_lose = MayLose::NoServer;
    let said = weigh(0, &map(1), &[has(vec![])]);
    assert_eq!(said, Pieces::NotHome { may_lose });
}

// ---- whether it is whole ----

fn not_known(why: WhyNotKnown) -> ObjectHealth {
    ObjectHealth::NotKnown { why }
}

fn short(missing: u64, spare: u64) -> ObjectHealth {
    ObjectHealth::Short {
        missing: ShardCount::new(missing).unwrap(),
        spare: ShardCount::new(spare).unwrap(),
        read: Setting::Unset,
    }
}

/// What two servers say when the third one has these pieces and its disks are like this.
fn with_third(third: Option<(&[usize], Disks)>) -> ObjectHealth {
    let third = third.map(|(pieces, disks)| Holds {
        disks,
        ..has(vec![home(pieces)])
    });
    let answers = [
        Some(has(vec![home(&[0, 1])])),
        Some(has(vec![home(&[2])])),
        third,
    ];
    health_of(1, &map(1), &answers)
}

#[test]
fn six_pieces_are_whole_and_four_can_be_read() {
    let whole = [
        Some(has(vec![home(&[0, 1])])),
        Some(has(vec![home(&[2, 3])])),
        Some(has(vec![home(&[4, 5])])),
    ];
    let pieces = Pieces::Home {
        may_lose: MayLose::OneServer,
    };
    let read = Setting::Unset;
    let said = health_of(1, &map(1), &whole);
    assert_eq!(said, ObjectHealth::Whole { read, pieces });
    assert_eq!(with_third(Some((&[4, 5], Disks::AllSaid))), short(1, 1));
    assert_eq!(with_third(Some((&[4], Disks::AllSaid))), short(2, 0));
    // a piece that lies on two servers is one piece
    assert_eq!(with_third(Some((&[2, 4], Disks::AllSaid))), short(2, 0));
}

/// RED when a server that starts again makes a file a lost one: the app then deletes its entry, and an hour later the pieces
/// are back.
#[test]
fn nobody_calls_a_file_lost_while_somebody_has_not_answered() {
    let silent = not_known(WhyNotKnown::NoAnswer);
    assert_eq!(with_third(None), silent);
    // the server answers, and one of its disks does not
    assert_eq!(with_third(Some((&[], Disks::SomeSilent))), silent);
    // enough pieces are there, and how many are missing nobody can say
    assert_eq!(with_third(Some((&[4], Disks::SomeSilent))), silent);
    // the disk was given up, and with another cable it can come back
    let failed = not_known(WhyNotKnown::Failed);
    assert_eq!(with_third(Some((&[], Disks::SomeFailed))), failed);
    assert_eq!(with_third(Some((&[4], Disks::SomeFailed))), short(2, 0));
    // all have looked, and three pieces bring nothing back
    let said = with_third(Some((&[], Disks::AllSaid)));
    assert_eq!(said, ObjectHealth::Lost);
}

/// A server that knows another number of stripes speaks of another object. RED when that is an answer: with it a file whose
/// pieces lie on that server would be a lost one.
#[test]
fn an_answer_about_something_else_is_none() {
    let answers = [
        Some(has(vec![home(&[0, 1])])),
        Some(has(vec![home(&[2, 3]), home(&[2, 3])])),
        Some(has(vec![home(&[4])])),
    ];
    let said = health_of(1, &map(1), &answers);
    assert_eq!(said, not_known(WhyNotKnown::NoAnswer));
    let said = health_of(0, &map(1), &[Some(has(vec![]))]);
    assert_eq!(said, not_known(WhyNotKnown::Unreadable));
}

/// Map 2 brings a fourth server, and two pieces have moved to it. The server that asks still has map 1 and does not ask
/// it. RED when these two are missing: a whole file is then a lost one, as long as that server has the old map.
#[test]
fn a_piece_is_missing_only_when_all_go_by_one_map() {
    let newer = |stripes| Holds {
        map: map(2),
        ..has(stripes)
    };
    for third in [&[][..], &[4]] {
        let answers = [
            Some(has(vec![home(&[0, 1])])),
            Some(newer(vec![home(&[2])])),
            Some(newer(vec![home(third)])),
        ];
        let said = health_of(1, &map(1), &answers);
        assert_eq!(said, not_known(WhyNotKnown::NoAnswer), "{third:?}");
    }
    // what is there is there, by whatever map
    let answers = [
        Some(has(vec![home(&[0, 1, 2])])),
        Some(newer(vec![home(&[3, 4, 5])])),
    ];
    let said = health_of(1, &map(1), &answers);
    assert!(matches!(said, ObjectHealth::Whole { .. }), "{said:?}");
}

/// Four pieces are left, and one of them moves while the servers look, so each look finds three. RED when the file is lost
/// by that.
#[test]
fn a_piece_that_moves_is_not_lost() {
    let look = |of_first: &[usize], of_second: &[usize]| Look {
        here: map(1),
        stripes: 1,
        answers: [of_first, of_second]
            .map(|places| Some(has(vec![home(places)])))
            .to_vec(),
    };
    let one_moves = look(&[0, 1], &[2]);
    assert_eq!(one_moves.health(), ObjectHealth::Lost);
    // the second look finds it where it went
    let there = look(&[0, 1], &[2, 3]);
    assert_eq!(health_after(&one_moves, &there), short(2, 0));
    // the second look misses another one
    let another_moves = look(&[0], &[2, 3]);
    let silent = not_known(WhyNotKnown::NoAnswer);
    assert_eq!(health_after(&one_moves, &another_moves), silent);
    // both miss the same ones
    let said = health_after(&one_moves, &one_moves);
    assert_eq!(said, ObjectHealth::Lost);
}

/// The disks of a server say together what the one says that knows the least.
#[test]
fn one_silent_disk_makes_a_server_a_silent_one() {
    let all = [Disks::AllSaid, Disks::SomeFailed, Disks::SomeSilent];
    for (a, one) in all.into_iter().enumerate() {
        for (b, other) in all.into_iter().enumerate() {
            assert_eq!(one.and(other), all[a.max(b)]);
        }
    }
}

// ---- the receipt ----

fn text(node: Id) -> ReceiptText {
    let parts = [0, 1].map(|part| ShardPlace::new(part).unwrap());
    ReceiptText {
        node: NodeId::from_bytes(*node.bytes()),
        space: SpaceId::from_bytes([4; 16]),
        name: ObjectName::Pack {
            id: PackId::from_bytes([5; 16]),
        },
        hash: pack_name(b"a pack"),
        parts: List::new(parts.to_vec()).unwrap(),
        map: map(1),
        time: LeaderTime::from_secs(1_760_000_000),
    }
}

/// RED when the receipt is signed with another key than the one that the map names, or over other bytes than those that an
/// app checks: then no app ever frees the space of a file.
#[test]
fn a_receipt_is_signed_with_the_key_that_the_map_names() {
    let seed = Seed::generate();
    let key = ReceiptKey::of(&seed).unwrap();
    let receipt = key.sign(text(id_of(&seed))).unwrap();

    let public = SignerPublic::from_bytes(receipt.public.as_bytes()).unwrap();
    assert_eq!(public.suite(), azlin_mesh::SUITE);
    let link = seed.mesh_keys().verify_keys();
    assert_eq!(public.keys(), link.to_bytes());
    assert_eq!(Id::of(&link), id_of(&seed));
    assert_eq!(receipt.text.node.as_bytes(), id_of(&seed).bytes());

    let signatures = SignatureSet::from_bytes(receipt.signatures.as_bytes()).unwrap();
    let signed = |text: &ReceiptText| signing_input(&PACK_RECEIPT_V1, &text.encode().unwrap());
    let holds = |text| public.check(&document_verifier(), &signed(text), &signatures);
    assert!(holds(&receipt.text).is_ok());
    // for another part it says nothing
    let mut other = receipt.text.clone();
    other.parts = List::new(vec![ShardPlace::new(2).unwrap()]).unwrap();
    assert!(holds(&other).is_err());
}

/// RED when a server can answer with the receipt of another one: it takes the place of the good one in the list.
#[test]
fn a_receipt_in_the_name_of_another_server_is_left_out() {
    let (seed, other) = (Seed::generate(), Seed::generate());
    let key = ReceiptKey::of(&seed).unwrap();
    let from = NodeId::from_bytes(*id_of(&seed).bytes());
    let answer = |receipt: Option<Vec<u8>>| Holds {
        receipt,
        ..has(vec![home(&[0, 1])])
    };
    let good = key.sign(text(id_of(&seed))).unwrap();
    let written = good.encode().unwrap();
    assert_eq!(
        receipt_of(&from, &answer(Some(written.clone()))),
        Some(good)
    );
    let false_name = key.sign(text(id_of(&other))).unwrap().encode().unwrap();
    let cut = written[..written.len() - 1].to_vec();
    for wrong in [None, Some(vec![]), Some(cut), Some(false_name)] {
        assert_eq!(receipt_of(&from, &answer(wrong)), None);
    }
}
