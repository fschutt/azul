//! The way of a file from the visitor into the drive is in `incoming_test.rs`, and the entries in the signed list are in `mail_server_test.rs`.

use std::sync::Arc;

use azlin_linkkit::testing::{send_to, shared};
use azlin_seams::{AccountId, MemberId};
use azlin_spaces::Actor;

use super::*;
use crate::devices::links_memory::LinksInMemory;

const NOW: Stamp = Stamp::from_secs(1_800_000_000);

fn later(seconds: u64) -> Stamp {
    Stamp::from_secs(NOW.as_secs() + seconds)
}

fn many(files: u32, bytes: u64) -> Most {
    Most {
        files: NonZeroU32::new(files).unwrap(),
        bytes: ByteCount::new(bytes),
    }
}

/// The company allows 50 files and an end after at most a week. A request that wants more is made smaller, and is not refused.
#[test]
fn a_request_stays_within_the_rules_of_the_account() {
    let strict = Bounds {
        until: Some(later(7)),
        files: 50,
        bytes: ByteCount::new(1_000),
    };
    let wants = [
        ((None, many(100, 5_000)), (Some(later(7)), many(50, 1_000))),
        (
            (Some(later(9)), many(50, 1_001)),
            (Some(later(7)), many(50, 1_000)),
        ),
        ((Some(later(2)), many(3, 10)), (Some(later(2)), many(3, 10))),
    ];
    for ((until, most), gets) in wants {
        assert_eq!(strict.around(until, most), gets);
    }
    let none = Bounds {
        until: None,
        files: u32::MAX,
        bytes: ByteCount::new(u64::MAX),
    };
    assert_eq!(none.around(None, Most::default()), (None, Most::default()));
    assert_eq!(none.around(Some(NOW), many(1, 1)), (Some(NOW), many(1, 1)));
}

fn asks(links: &SpaceLinks, title: &str, number: u8) {
    let mut share = Share::new(LinkKind::FolderLive, Audience::Anyone);
    share.title = Some(title);
    links.make(taking(share, &send_to(number))).unwrap();
}

/// An offer that a visitor may send back signed.
fn offers(links: &SpaceLinks, number: u8) {
    let (list, _) = shared(&[("offer.pdf", b"12 EUR")], &mut OsEntropy);
    let mut share = Share::new(LinkKind::File, Audience::Anyone);
    share.files = list.files;
    links.make(taking(share, &send_to(number))).unwrap();
}

#[test]
fn the_link_of_a_request_ends_with_it_unless_it_shows_files() {
    let memory = Arc::new(LinksInMemory::default());
    let links = memory.links();
    asks(&links, "Photos", 1);
    offers(&links, 2);
    let request = |number| RequestId::from_bytes([number; 16]);
    let left = || links.mine().unwrap().links.len();
    let made = memory.inside().created[0].0.clone();
    assert_eq!(made.options.upload, Switch::On);

    assert_eq!(end_with(&links, request(2)), ItsLink::ShowsFiles);
    assert_eq!(left(), 2);
    assert_eq!(end_with(&links, request(1)), ItsLink::Ended);
    assert_eq!(left(), 1);
    assert_eq!(end_with(&links, request(1)), ItsLink::None);
}

fn row(number: u8, made: u64, writer: Option<azlin_regbase::SignerPublic>) -> RequestRow {
    let SendTo { request, key } = send_to(number);
    RequestRow {
        request: FileRequest {
            request,
            key,
            writer,
            expires: None,
            most_files: FileRequest::START_FILES,
            most_bytes: FileRequest::START_SIZE,
        },
        made_at: later(made),
        by: Actor {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([1; 16]),
        },
        set_at: later(made),
        ended_at: None,
    }
}

/// The name comes from the link, because the signed list has none. The mailbox of a mail server is no request that a person has made.
#[test]
fn each_request_stands_there_with_its_name() {
    let memory = Arc::new(LinksInMemory::default());
    let links = memory.links();
    asks(&links, "Photos", 1);
    asks(&links, "Bills", 2);
    let server = azlin_regbase::DocumentKey::generate(&mut OsEntropy).unwrap();
    let rows = vec![
        row(1, 10, None),
        row(2, 30, None),
        row(3, 20, None),
        row(4, 40, Some(server.public().clone())),
    ];
    let asked = with_links(rows, links.mine().unwrap().links);
    let shown: Vec<_> = asked
        .iter()
        .map(|asked| (asked.name(), asked.is_open(NOW)))
        .collect();
    // The one in the middle has lost its link, so nobody can send there. What lies in it is still there.
    assert_eq!(
        shown,
        [(Some("Bills"), true), (None, false), (Some("Photos"), true)]
    );

    let mut over = asked[0].clone();
    over.row.request.expires = Some(NOW);
    assert!(!over.is_open(NOW));
}
