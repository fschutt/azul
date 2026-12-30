use azlin_content::PackId;
use azlin_seams::SpaceId;

use super::{weigh, worse_of, Enough, MayLose, Pieces, Receipt, Weighed};
use crate::node::NodeId;

const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);
const PACK: PackId = PackId::from_bytes([2; 16]);

/// Six parts, of which four bring the data back, and three servers have to sign.
const THREE: Enough = Enough {
    servers: 3,
    parts: 4,
};

fn node(number: u8) -> NodeId {
    NodeId::parse(&format!("{number:02x}").repeat(48)).unwrap()
}

fn receipts(of: &[(u8, &[u8])]) -> Vec<Receipt> {
    of.iter()
        .map(|(number, parts)| Receipt {
            node: node(*number),
            parts: parts.to_vec(),
        })
        .collect()
}

/// How many servers may be lost, or None when the pack does not count as stored.
fn weighed(of: &[(u8, &[u8])], enough: Enough) -> Option<MayLose> {
    match weigh(SPACE, PACK, &receipts(of), enough) {
        Weighed::Enough { stored, may_lose } => {
            assert_eq!((stored.space(), stored.pack()), (SPACE, PACK));
            Some(may_lose)
        }
        Weighed::TooFew => None,
    }
}

#[test]
fn enough_servers_have_signed() {
    let two_each: &[(u8, &[u8])] = &[(1, &[0, 1]), (2, &[2, 3]), (3, &[4, 5])];
    assert_eq!(weighed(two_each, THREE), Some(MayLose::OneServer));
    let one_each: &[(u8, &[u8])] = &[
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
    let three_each: &[(u8, &[u8])] = &[(1, &[0, 1, 2]), (2, &[3, 4, 5])];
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
    let all: &[(u8, &[u8])] = &[(1, &[0, 1, 2, 3, 4, 5])];
    assert_eq!(weighed(all, one), Some(MayLose::NoServer));
    assert_eq!(weighed(all, THREE), None);
    assert_eq!(weighed(&[], one), None);
}

/// One server that somebody has taken over signs for everybody, or five times.
#[test]
fn one_server_does_not_sign_for_the_others() {
    let five_times: &[(u8, &[u8])] = &[
        (1, &[0, 1]),
        (1, &[2, 3]),
        (1, &[4, 5]),
        (1, &[0]),
        (1, &[1]),
    ];
    assert_eq!(weighed(five_times, THREE), None);
    let holds_nothing: &[(u8, &[u8])] = &[(1, &[0, 1, 2, 3, 4, 5]), (2, &[]), (3, &[])];
    assert_eq!(weighed(holds_nothing, THREE), None);
    let no_such_part: &[(u8, &[u8])] = &[(1, &[0, 1, 2, 3]), (2, &[32]), (3, &[255])];
    assert_eq!(weighed(no_such_part, THREE), None);
}

/// Three servers hold the same two parts. Together they have two, and four are needed.
#[test]
fn one_part_on_two_servers_is_counted_once() {
    let same: &[(u8, &[u8])] = &[(1, &[0, 1]), (2, &[0, 1]), (3, &[0, 1])];
    assert_eq!(weighed(same, THREE), None);
    // Two servers hold four different parts each, so one of them is enough.
    let two = Enough {
        servers: 2,
        ..THREE
    };
    let four_each: &[(u8, &[u8])] = &[(1, &[0, 1, 2, 3]), (2, &[2, 3, 4, 5])];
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
