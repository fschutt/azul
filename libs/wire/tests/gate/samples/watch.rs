//! The stream on which a node says what changes.

use azlin_regbase::{LogIndex, MetaGroupEpoch, MetaGroupId, SmallText, SpaceId};
use azlin_seams::ChainSeq;
use azlin_wire::{
    ids::{Fingerprint, ObjectName},
    values::{Amount, Seconds},
    verbs::*,
};

use super::{account, device, devices, list, pack, repository, space, Rows, LOG};

fn position() -> Position {
    Position {
        group: MetaGroupId::new(2),
        epoch: MetaGroupEpoch::new(1),
        index: LogIndex::new(70_000),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    rows.ask(Watch {
        cursor: list(vec![position()]),
        first: Amount::of(3000),
    });
    rows.answer::<Watch>(
        "",
        &WatchAnswer {
            alive: Seconds::new(30).unwrap(),
        },
    );

    let mut wish = |what: &str, wish| rows.add("watch", what, &WatchWish { wish });
    wish(
        "document that wants a space",
        Wish::Spaces {
            wanted: list(vec![WantedSpace {
                space: space(),
                level: Level::Live,
            }]),
        },
    );
    let last = SpaceId::from_bytes([0xff; 16]);
    wish(
        "document that compares",
        Wish::Compare {
            ranges: list(vec![SpaceRange {
                from: space(),
                to: last,
                fingerprint: Fingerprint::from_bytes([0x1d; 32]),
            }]),
        },
    );

    let mut news = |what: &str, news| {
        rows.add(
            "watch",
            what,
            &WatchNews {
                at: position(),
                news,
            },
        );
    };
    news(
        "news of the team log",
        News::TeamLog {
            account: account(),
            seq: ChainSeq::new(9),
            op: SmallText::new("device_add").unwrap(),
            subject: Subject::Device { device: device() },
        },
    );
    news(
        "news of objects",
        News::ObjectsWritten {
            space: space(),
            names: list(vec![ObjectName::Pack { id: pack().1 }, repository(LOG)]),
        },
    );
    news(
        "news of a difference",
        News::Differ {
            spans: list(vec![SpaceSpan {
                from: space(),
                to: last,
            }]),
        },
    );
    news(
        "news of a device that is there",
        News::PeerOnline {
            address: devices::address(),
        },
    );
    news("news of nothing", News::Alive);
    news(
        "news of a key that came",
        News::KeyArrived {
            at: KeysAt::Account { account: account() },
        },
    );
    news(
        "news of a key that somebody waits for",
        News::KeyAwaited {
            at: KeysAt::Space { space: space() },
        },
    );
}
