//! Links and file requests for the tests of this crate.

use std::num::NonZeroU32;

use azlin_content::PackName;
use azlin_links::{ChangeMark, Changed, Pauses, PublicLinkId, Slug};
use azlin_regbase::{
    AccountId, DropId, LeaderTime, LogName, MemberId, ObjectName, RequestId, Sent, SpaceId,
    UserGroupId,
};
use azlin_requests::Coming;
use azlin_seams::{ByteCount, KeyId};
use azlin_spaces::{Actor, FileRequest, RequestRow};
use azlin_wire::values::{
    BytesLimit, CountLimit, DevicesLimit, Envelope, List, PasswordRecord, ReadBytes, ReadLength,
    SealedLinkKey, SealedMessage, SealedRequestKey, SealedTitle, Seconds, Setting, Switch,
};
use azlin_wire::verbs::{
    Audience, LinkCreate, LinkGrant, LinkKind, LinkOptions, LinkParts, LinkRequest, LinkWrap,
    Notify, PartOfObject, Rights,
};

use super::LinkNow;
use crate::said::Said;
use crate::testkit::filler_seal_key;

/// Long enough for something that is sealed.
const SEALED: usize = 64;

pub const REQUEST: RequestId = RequestId::from_bytes([1; 16]);
pub const COMMENTS: LogName = LogName::from_bytes([3; 16]);

pub fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

pub fn link_id(n: u8) -> PublicLinkId {
    PublicLinkId::from_bytes([1, 2, 3, 4, 5, 6, 7, n]).unwrap()
}

/// An object of a space. A file that came in is the shortest name to write.
pub fn object(n: u8) -> ObjectName {
    ObjectName::Drop {
        request: REQUEST,
        drop: DropId::from_bytes([n; 16]),
    }
}

pub fn grant(n: u8, part: PartOfObject) -> LinkGrant {
    LinkGrant {
        object: object(n),
        part,
    }
}

pub fn bytes(from: u64, count: u64) -> PartOfObject {
    PartOfObject::Bytes {
        from: ReadBytes::new(from).unwrap(),
        count: ReadLength::new(count).unwrap(),
    }
}

/// A key for the member `n`, of `length` bytes.
pub fn wrap_of(n: u8, length: usize) -> LinkWrap {
    LinkWrap {
        member: MemberId::from_bytes([n; 16]),
        key: KeyId::from_bytes([n; 32]),
        envelope: Envelope::new(vec![n; length]).unwrap(),
    }
}

/// The options of a link that has none.
pub fn none_set(audience: Audience) -> LinkOptions {
    LinkOptions {
        audience,
        app_only: Switch::Off,
        subfolders: Switch::Off,
        not_before: Setting::Unset,
        expires: Setting::Unset,
        expires_after_open: Setting::Unset,
        idle_expiry: Setting::Unset,
        one_time: Switch::Off,
        most_downloads: Setting::Unset,
        most_bytes: Setting::Unset,
        most_devices: Setting::Unset,
        rights: Rights::Download,
        upload: Switch::Off,
        edit: Switch::Off,
        comment: Switch::Off,
        reshare: Switch::Off,
        watermark: Switch::Off,
        notify: Notify::Never,
        open_log: Switch::Off,
        title: Setting::Unset,
        message: Setting::Unset,
        slug: Setting::Unset,
    }
}

/// Each option set to something else than in [`none_set`]. No rule holds for all of them together, so this is no link that somebody has.
pub fn all_set(audience: Audience) -> LinkOptions {
    LinkOptions {
        audience,
        app_only: Switch::On,
        subfolders: Switch::On,
        not_before: Setting::Is(at(10)),
        expires: Setting::Is(at(20)),
        expires_after_open: Setting::Is(Seconds::new(30).unwrap()),
        idle_expiry: Setting::Is(Seconds::new(40).unwrap()),
        one_time: Switch::On,
        most_downloads: Setting::Is(CountLimit::new(CountLimit::MOST).unwrap()),
        most_bytes: Setting::Is(BytesLimit::new(60).unwrap()),
        most_devices: Setting::Is(DevicesLimit::new(DevicesLimit::MOST).unwrap()),
        rights: Rights::PreviewOnly,
        upload: Switch::On,
        edit: Switch::On,
        comment: Switch::On,
        reshare: Switch::On,
        watermark: Switch::On,
        notify: Notify::EveryOpen,
        open_log: Switch::On,
        title: Setting::Is(SealedTitle::new(vec![7; SEALED]).unwrap()),
        message: Setting::Is(SealedMessage::new(vec![8; SEALED]).unwrap()),
        slug: Setting::Is(Slug::parse("meters-2026").unwrap()),
    }
}

pub fn every_audience() -> Vec<Audience> {
    let groups = [3, 4].map(|n| UserGroupId::from_bytes([n; 16])).to_vec();
    let people = [5, 6].map(|n| MemberId::from_bytes([n; 16])).to_vec();
    vec![
        Audience::Anyone,
        Audience::SignedIn,
        Audience::Members,
        Audience::Groups {
            groups: List::new(groups).unwrap(),
        },
        Audience::People {
            people: List::new(people).unwrap(),
        },
        Audience::Approval,
    ]
}

/// The request with its key, as a link shows it.
pub fn shown_request() -> LinkRequest {
    LinkRequest {
        id: REQUEST,
        key: SealedRequestKey::new(vec![4; SEALED]).unwrap(),
    }
}

/// The whole of object 1, 50 bytes of object 2, a password, and a key for each of these people.
pub fn parts(wraps: Vec<LinkWrap>) -> LinkParts {
    LinkParts {
        grants: List::new(vec![
            grant(1, PartOfObject::Whole),
            grant(2, bytes(100, 50)),
        ])
        .unwrap(),
        password: Setting::Is(PasswordRecord::new(vec![5; 61]).unwrap()),
        wraps: List::new(wraps).unwrap(),
        own: SealedLinkKey::new(vec![6; SEALED]).unwrap(),
    }
}

/// The link 8 into the space `[2; 16]`, made by the member `[4; 16]`, and over.
pub fn link(options: LinkOptions, kind: LinkKind, parts: LinkParts) -> LinkNow {
    let what = LinkCreate {
        link: link_id(8),
        space: SpaceId::from_bytes([2; 16]),
        kind,
        manifest: object(9),
        options,
        request: Setting::Is(shown_request()),
        comments: Setting::Is(COMMENTS),
    };
    LinkNow {
        what: Said::new(what).unwrap(),
        parts: Said::new(parts).unwrap(),
        by: MemberId::from_bytes([4; 16]),
        made: at(1),
        keyed: at(2),
        pauses: Pauses::NONE,
        resumed: at(1),
        ended: Some(at(3)),
        changed: Changed::first(),
        asked: ChangeMark::from_bytes([1; 32]),
        forced: Vec::new(),
    }
}

/// A file request for three files and 10 MiB from everybody, until the second `until`.
pub fn request_row(until: u64) -> RequestRow {
    RequestRow {
        request: FileRequest {
            request: REQUEST,
            key: filler_seal_key(1),
            writer: None,
            expires: Some(at(until)),
            most_files: NonZeroU32::new(3).unwrap(),
            most_bytes: ByteCount::mib(10),
        },
        made_at: at(1),
        by: Actor {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([4; 16]),
        },
        set_at: at(1),
        ended_at: None,
    }
}

/// A file of `length` bytes for the request, or a later piece of the file `first`.
pub fn coming(drop: u8, length: u64, first: Option<u8>) -> Coming {
    Coming {
        sent: Sent {
            request: REQUEST,
            drop: DropId::from_bytes([drop; 16]),
            length,
            hash: PackName::from_bytes([drop; 32]),
        },
        first: first.map(|n| DropId::from_bytes([n; 16])),
    }
}
