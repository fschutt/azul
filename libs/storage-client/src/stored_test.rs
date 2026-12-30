use azlin_cluster_map::open::{open, Seen};
use azlin_content::pack::pack_name;
use azlin_regbase::{DocumentKey, DropId, RequestId};
use azlin_seams::SpaceId;
use azlin_wire::{
    head::Header,
    ids::{Named, ObjectName},
    values::{PublicKey, Signatures},
    verbs::{PackReceipt, ReceiptText, PACK_RECEIPT_V1},
};

use super::{
    judge, weigh, worse_of, Enough, Holders, MayLose, NotProved, Pieces, Receipt, Stored,
    TooFewReceipts,
};
use crate::{group::tests::Random, node::NodeId, testkit::Cluster};

/// Six parts, of which four bring the data back, and three servers have to sign.
const THREE: Enough = Enough {
    servers: 3,
    parts: 4,
};

fn node(number: u8) -> NodeId {
    NodeId::parse(&format!("{number:02x}").repeat(48)).unwrap()
}

fn receipts(of: &[(u8, &[u64])]) -> Vec<Receipt> {
    of.iter()
        .map(|(number, parts)| Receipt {
            node: node(*number),
            parts: parts.to_vec(),
        })
        .collect()
}

/// How many servers may be lost, or None when the pack does not count as stored.
fn weighed(of: &[(u8, &[u64])], enough: Enough) -> Option<MayLose> {
    weigh(&receipts(of), enough)
}

#[test]
fn enough_servers_have_signed() {
    let two_each: &[(u8, &[u64])] = &[(1, &[0, 1]), (2, &[2, 3]), (3, &[4, 5])];
    assert_eq!(weighed(two_each, THREE), Some(MayLose::OneServer));
    let one_each: &[(u8, &[u64])] = &[
        (1, &[0]),
        (2, &[1]),
        (3, &[2]),
        (4, &[3]),
        (5, &[4]),
        (6, &[5]),
    ];
    assert_eq!(weighed(one_each, THREE), Some(MayLose::TwoServers));
    // One of three is away, and the two others hold three parts each.
    let two = Enough {
        servers: 2,
        ..THREE
    };
    let three_each: &[(u8, &[u64])] = &[(1, &[0, 1, 2]), (2, &[3, 4, 5])];
    assert_eq!(weighed(three_each, two), Some(MayLose::NoServer));
    assert_eq!(weighed(three_each, THREE), None);
}

/// A storage with one server: nobody else can sign.
#[test]
fn a_storage_with_one_server_says_it_alone() {
    let one = Enough {
        servers: 1,
        parts: 4,
    };
    let all: &[(u8, &[u64])] = &[(1, &[0, 1, 2, 3, 4, 5])];
    assert_eq!(weighed(all, one), Some(MayLose::NoServer));
    assert_eq!(weighed(all, THREE), None);
    assert_eq!(weighed(&[], one), None);
}

/// One server that somebody has taken over signs for everybody, or five times.
#[test]
fn one_server_does_not_sign_for_the_others() {
    let five_times: &[(u8, &[u64])] = &[
        (1, &[0, 1]),
        (1, &[2, 3]),
        (1, &[4, 5]),
        (1, &[0]),
        (1, &[1]),
    ];
    assert_eq!(weighed(five_times, THREE), None);
    let holds_nothing: &[(u8, &[u64])] = &[(1, &[0, 1, 2, 3, 4, 5]), (2, &[]), (3, &[])];
    assert_eq!(weighed(holds_nothing, THREE), None);
    let no_such_part: &[(u8, &[u64])] = &[(1, &[0, 1, 2, 3]), (2, &[32]), (3, &[u64::MAX])];
    assert_eq!(weighed(no_such_part, THREE), None);
}

/// Three servers hold the same two parts. Together they have two, and four are needed.
#[test]
fn one_part_on_two_servers_is_counted_once() {
    let same: &[(u8, &[u64])] = &[(1, &[0, 1]), (2, &[0, 1]), (3, &[0, 1])];
    assert_eq!(weighed(same, THREE), None);
    // Two servers hold four different parts each, so one of them is enough.
    let two = Enough {
        servers: 2,
        ..THREE
    };
    let four_each: &[(u8, &[u64])] = &[(1, &[0, 1, 2, 3]), (2, &[2, 3, 4, 5])];
    assert_eq!(weighed(four_each, two), Some(MayLose::OneServer));
}

#[test]
fn receipts_that_say_less_than_the_server_win() {
    use MayLose::{NoServer, OneServer, TwoServers};
    let home = |may_lose| Pieces::Home { may_lose };
    let not_home = |may_lose| Pieces::NotHome { may_lose };
    for (said, by_receipts, counts) in [
        (home(OneServer), OneServer, home(OneServer)),
        (home(OneServer), TwoServers, home(OneServer)),
        // The server says that all is where it belongs, and the receipts do not have it.
        (home(TwoServers), OneServer, not_home(OneServer)),
        (home(OneServer), NoServer, not_home(NoServer)),
        (not_home(OneServer), TwoServers, not_home(OneServer)),
        (not_home(TwoServers), NoServer, not_home(NoServer)),
    ] {
        assert_eq!(
            worse_of(said, by_receipts),
            counts,
            "{said:?}, {by_receipts:?}"
        );
    }
}

const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);

fn mail(drop: u8, bytes: &[u8]) -> Named {
    let name = ObjectName::Drop {
        request: RequestId::from_bytes([2; 16]),
        drop: DropId::from_bytes([drop; 16]),
    };
    let hash = pack_name(bytes);
    Named { name, hash }
}

/// This key signs this text, whoever the text names.
fn signed_by(key: &DocumentKey, text: ReceiptText) -> PackReceipt {
    let bytes = text.encode().unwrap();
    let signatures = key.sign(&PACK_RECEIPT_V1, &bytes, &mut Random).unwrap();
    PackReceipt {
        text,
        signatures: Signatures::new(signatures.as_bytes().to_vec()).unwrap(),
        public: PublicKey::new(key.public().to_bytes()).unwrap(),
    }
}

/// Two of three servers have to sign, and one has. Somebody who has taken over the server between them makes up the second receipt in each
/// way that he can. The program would delete the mail at the old provider.
#[test]
fn a_receipt_that_somebody_made_up_does_not_count() {
    let storage = Cluster::of(3, 2);
    let map = open(storage.map(), &storage.anchors(), &Seen::Never).unwrap();
    let holders = Holders::of(&map.map);
    let object = mail(3, b"a sealed mail");
    let receipt = |number| storage.receipt(number, SPACE, &object);
    let judged = |receipts: &[PackReceipt]| {
        let judged = judge(&holders, SPACE, &object, receipts);
        judged.map(|(stored, _)| stored.object)
    };
    let good = Ok(object.clone());
    assert_eq!(judged(&[receipt(1), receipt(2)]), good);

    let thief = DocumentKey::generate(&mut Random).unwrap();
    let in_the_name_of_2 = signed_by(&thief, receipt(2).text);
    let with_the_key_of_2 = PackReceipt {
        public: receipt(2).public,
        ..in_the_name_of_2.clone()
    };
    let more_parts = PackReceipt {
        text: ReceiptText {
            parts: receipt(3).text.parts,
            ..receipt(2).text
        },
        ..receipt(2)
    };
    let made_up = [
        // A server that is not in the map.
        receipt(9),
        in_the_name_of_2,
        with_the_key_of_2,
        more_parts,
        // What server 2 has signed about another mail, about other bytes, and about another space.
        storage.receipt(2, SPACE, &mail(4, b"a sealed mail")),
        storage.receipt(2, SPACE, &mail(3, b"another mail")),
        storage.receipt(2, SpaceId::from_bytes([9; 16]), &object),
        // Server 1 once more.
        receipt(1),
    ];
    for (case, second) in made_up.into_iter().enumerate() {
        let two = [receipt(1), second.clone()];
        assert_eq!(judged(&two), Err(TooFewReceipts), "case {case}");
        // Beside two good ones it takes nothing away.
        let three = [receipt(1), second, receipt(2)];
        assert_eq!(judged(&three), good, "case {case}");
    }
}

/// Two of three servers have to sign. Server 1 has signed by one map and server 2 by the next one, in which the parts can have other numbers.
/// Together they say nothing. When both have signed by the same map, whichever it is, that is enough.
#[test]
fn receipts_of_two_maps_are_not_counted_together() {
    let mut storage = Cluster::of(3, 2);
    let object = mail(3, b"a sealed mail");
    let before = [1, 2].map(|number| storage.receipt(number, SPACE, &object));
    let map = open(storage.map(), &storage.anchors(), &Seen::Never).unwrap();
    let holders = Holders::of(&map.map);
    let judged = |receipts: &[PackReceipt]| {
        let judged = judge(&holders, SPACE, &object, receipts);
        judged.map(|(stored, _)| stored.object)
    };
    storage.next_map();
    let next = [1, 2].map(|number| storage.receipt(number, SPACE, &object));
    let mut twin = storage.clone();
    twin.another_map_with_this_number();
    let twin = twin.receipt(2, SPACE, &object);

    let good = Ok(object.clone());
    assert_eq!(judged(&before), good);
    assert_eq!(judged(&next), good);
    let [first, _second] = before;
    let [next_first, next_second] = next;
    let few = Err(TooFewReceipts);
    assert_eq!(judged(&[first.clone(), next_second.clone()]), few);
    // The number of the map is the same, and it is another map.
    assert_eq!(judged(&[next_first.clone(), twin]), few);
    // One of an older map beside two good ones takes nothing away.
    assert_eq!(judged(&[first, next_first, next_second]), good);
}

/// The server of a mail address shows a paper for a mail that it has put into the space.
#[test]
fn a_paper_about_something_else_proves_nothing() {
    let storage = Cluster::of(3, 2);
    let object = mail(3, b"a sealed mail");
    let read = |paper: &[u8]| {
        let read = Stored::from_paper(paper, &storage.anchors(), &Seen::Never, SPACE, &object);
        read.map(|(stored, _)| stored.object)
    };
    let paper = storage.paper(SPACE, &object, &[1, 2]);
    assert_eq!(read(&paper), Ok(object.clone()));
    let few = Err(NotProved::TooFew(TooFewReceipts));
    assert_eq!(read(&storage.paper(SPACE, &object, &[2])), few);

    let other = mail(3, b"another mail");
    let about_another = storage.paper(SPACE, &other, &[1, 2]);
    assert_eq!(read(&about_another), Err(NotProved::OtherObject));
    // One receipt about it is enough to refuse the paper: whoever made it has mixed two up.
    let both = vec![
        storage.receipt(1, SPACE, &object),
        storage.receipt(2, SPACE, &object),
        storage.receipt(3, SPACE, &other),
    ];
    assert_eq!(read(&storage.paper_of(both)), Err(NotProved::OtherObject));

    // Cut off, and of another form.
    let cut = Err(NotProved::Unreadable);
    assert_eq!(read(&paper[..paper.len() - 1]), cut);
    assert_eq!(read(&paper[..4]), cut);
    assert_eq!(read(&[]), cut);
    let mut form = paper;
    form[0] += 1;
    assert_eq!(read(&form), cut);
}
