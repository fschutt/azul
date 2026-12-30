//! Links and file requests: who changes one, and what the credential of a link opens.

use std::num::NonZeroU32;

use azlin_contract::native::Right;
use azlin_creds::{LinkRef, LogRef, Scope, Scopes};
use azlin_links::{ChangeMark, Changed, Counters, PausedBy, Pauses, PublicLinkId};
use azlin_regbase::{DropId, LeaderTime, LogName, MemberId, ObjectName, RequestId, SpaceId};
use azlin_requests::Counted;
use azlin_seams::ByteCount;
use azlin_spaces::{Actor, FileRequest, GrantRole, GrantState, RequestRow};
use azlin_wire::values::{BytesLimit, List, ReadBytes, ReadLength, SealedLinkKey, Setting, Switch};
use azlin_wire::verbs::{
    Audience, LinkCreate, LinkGrant, LinkKind, LinkOptions, LinkParts, Notify, PartOfObject, Rights,
};

use super::bed::{
    account, at, is_yes, member, person, Bed, ANNA, BOB, CARL, DIARY, DORA, GUEST, NOW, PHOTOS,
};
use crate::check::{link_of, link_ref, About, Asker, Known, May, Part, Reach};
use crate::rows::{AccountDoor, MemberState};
use crate::said::Said;
use crate::share_rows::{BlockRow, LinkBlock, LinkNow, Replaced, RequestNow, ShareFact};
use crate::testkit::filler_seal_key;

const LINK: [u8; 8] = [0, 2, 3, 4, 5, 6, 7, 8];
const REQUEST: RequestId = RequestId::from_bytes([7; 16]);
const COMMENTS: LogName = LogName::from_bytes([3; 16]);

fn id(bytes: [u8; 8]) -> PublicLinkId {
    PublicLinkId::from_bytes(bytes).expect("the first four bits are zero")
}

/// An object of a space. A file that came in is the shortest name to write.
fn object(n: u8) -> ObjectName {
    ObjectName::Drop {
        request: REQUEST,
        drop: DropId::from_bytes([n; 16]),
    }
}

/// A link to the photos: the whole of object 1, and of object 2 the bytes 100 to 199. Whoever is
/// signed in may comment.
fn link(by: MemberId) -> LinkNow {
    let options = LinkOptions {
        audience: Audience::SignedIn,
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
        comment: Switch::On,
        reshare: Switch::Off,
        watermark: Switch::Off,
        notify: Notify::Never,
        open_log: Switch::Off,
        title: Setting::Unset,
        message: Setting::Unset,
        slug: Setting::Unset,
    };
    let what = LinkCreate {
        link: id(LINK),
        space: PHOTOS,
        kind: LinkKind::Selection,
        manifest: object(9),
        options,
        request: Setting::Unset,
        comments: Setting::Is(COMMENTS),
    };
    let part = PartOfObject::Bytes {
        from: ReadBytes::new(100).expect("a small number"),
        count: ReadLength::new(100).expect("a small number"),
    };
    let grants = vec![
        LinkGrant {
            object: object(1),
            part: PartOfObject::Whole,
        },
        LinkGrant {
            object: object(2),
            part,
        },
    ];
    let parts = LinkParts {
        grants: List::new(grants).expect("two are allowed"),
        password: Setting::Unset,
        wraps: List::new(Vec::new()).expect("none is allowed"),
        own: SealedLinkKey::new(vec![1; 40]).expect("a sealed key"),
    };
    LinkNow {
        what: Said::new(what).expect("a short question"),
        parts: Said::new(parts).expect("a short body"),
        by,
        made: at(0),
        keyed: at(0),
        pauses: Pauses::NONE,
        resumed: at(0),
        ended: None,
        changed: Changed::first(),
        asked: ChangeMark::from_bytes([1; 32]),
        forced: Vec::new(),
    }
}

/// A request of Anna for one file, which goes to the photos.
fn request() -> RequestNow {
    let ended_at: Option<LeaderTime> = None;
    RequestNow {
        space: PHOTOS,
        row: RequestRow {
            request: FileRequest {
                request: REQUEST,
                key: filler_seal_key(1),
                writer: None,
                expires: None,
                most_files: NonZeroU32::MIN,
                most_bytes: ByteCount::new(1_000),
            },
            made_at: at(0),
            by: Actor {
                account: account(),
                member: member(ANNA),
            },
            set_at: at(0),
            ended_at,
        },
        counted: Counted {
            files: 0,
            bytes: ByteCount::ZERO,
        },
        link: None,
    }
}

/// The credential that somebody gets who opened the link.
fn visitor(bed: &Bed) -> Known {
    let mut known = bed.known(ANNA);
    known.who.device = None;
    let scopes = vec![
        Scope::LinkRead {
            link: link_ref(&id(LINK)),
        },
        Scope::LogAppend {
            log: LogRef::from_bytes(*COMMENTS.as_bytes()),
        },
    ];
    known.reach = Reach::Only(Scopes::new(scopes).expect("two scopes"));
    known
}

fn bytes(from: u64, much: Option<u64>) -> Part {
    Part {
        from: ByteCount::new(from),
        much: much.map(ByteCount::new),
    }
}

#[test]
fn a_link_opens_what_it_names_and_what_lies_beside_it_stays_shut() {
    let mut bed = Bed::new();
    bed.share(ShareFact::Link(link(member(ANNA))));
    let visitor = visitor(&bed);
    let opens = |about| bed.with(visitor.clone(), Right::Open, about);

    let yes = opens(About::Object(PHOTOS, object(1)));
    let May::Yes(yes) = yes else {
        panic!("the link names it: {yes:?}");
    };
    assert_eq!((yes.owner, yes.space), (Some(account()), Some(PHOTOS)));
    // the list of what the link shows, and a part of something that is named whole
    assert!(is_yes(&opens(About::Object(PHOTOS, object(9)))));
    let some = bytes(5, Some(10));
    assert!(is_yes(&opens(About::Part(PHOTOS, object(1), some))));

    for (part, allowed) in [
        (bytes(100, Some(100)), true),
        (bytes(150, Some(50)), true),
        (bytes(99, Some(2)), false),
        (bytes(150, Some(51)), false),
        // how long the object is says nobody here
        (bytes(150, None), false),
        (bytes(150, Some(0)), false),
        (bytes(u64::MAX, Some(1)), false),
    ] {
        let heard = opens(About::Part(PHOTOS, object(2), part));
        assert_eq!(is_yes(&heard), allowed, "{part:?}: {heard:?}");
    }
    assert_eq!(opens(About::Object(PHOTOS, object(2))), May::Smaller);
    assert_eq!(opens(About::Object(PHOTOS, object(3))), May::Smaller);
    // an object with the same name in another space
    assert_eq!(opens(About::Object(DIARY, object(1))), May::Never);
    assert_eq!(opens(About::Space(PHOTOS)), May::Smaller);
}

#[test]
fn a_visitor_reads_and_comments_and_nothing_else() {
    let mut bed = Bed::new();
    bed.share(ShareFact::Link(link(member(ANNA))));
    let visitor = visitor(&bed);
    let hears = |right, about| bed.with(visitor.clone(), right, about);
    // The row says that Anna made it, and Anna manages the photos. That is not his right.
    for right in Right::ALL.iter().copied() {
        for about in [
            About::Account,
            About::Space(PHOTOS),
            About::Object(PHOTOS, object(1)),
            About::Log(PHOTOS, COMMENTS),
            About::Link(LINK),
        ] {
            let allowed = match (right, &about) {
                (Right::Anybody, _)
                | (Right::Open, About::Object(_, _))
                | (Right::Append, About::Log(_, _)) => true,
                (_, _) => false,
            };
            let heard = is_yes(&hears(right, about.clone()));
            assert_eq!(heard, allowed, "{right:?}, {about:?}");
        }
    }
    let another = LogName::from_bytes([4; 16]);
    assert_eq!(
        hears(Right::Append, About::Log(PHOTOS, another)),
        May::Smaller
    );
    assert_eq!(
        hears(Right::Append, About::Log(DIARY, COMMENTS)),
        May::Never
    );
}

#[test]
fn a_link_that_ended_or_has_a_new_key_opens_nothing_more() {
    let mut bed = Bed::new();
    let opens = |bed: &Bed| {
        let about = About::Object(PHOTOS, object(1));
        bed.with(visitor(bed), Right::Open, about)
    };
    assert_eq!(opens(&bed), May::Never, "there is no such link");

    let mut now = link(member(ANNA));
    now.keyed = at(NOW - 50);
    bed.share(ShareFact::Link(now.clone()));
    assert_eq!(opens(&bed), May::Expired, "it has another key since then");

    now.keyed = at(0);
    now.ended = Some(at(NOW - 1));
    bed.share(ShareFact::Link(now));
    assert_eq!(opens(&bed), May::Ended);

    bed.share(ShareFact::Replaced(Replaced {
        link: id(LINK),
        to: id([0, 9, 9, 9, 9, 9, 9, 9]),
        at: at(NOW - 1),
    }));
    assert_eq!(opens(&bed), May::Never, "the old address names no link");
}

/// The credential of a link counts for a quarter of an hour. What ends in that time ends at once, for a
/// comment and for the next object.
#[test]
fn a_link_that_is_shut_since_shows_no_more_and_takes_no_comment() {
    let comments = |bed: &Bed| {
        let about = About::Log(PHOTOS, COMMENTS);
        bed.with(visitor(bed), Right::Append, about)
    };
    let reads = |bed: &Bed| {
        let about = About::Object(PHOTOS, object(1));
        bed.with(visitor(bed), Right::Open, about)
    };
    let both = |bed: &Bed| [comments(bed), reads(bed)];
    let with = |change: &dyn Fn(&mut LinkNow)| {
        let mut bed = Bed::new();
        let mut now = link(member(CARL));
        change(&mut now);
        bed.share(ShareFact::Link(now));
        bed
    };
    assert!(both(&with(&|_| {})).iter().all(is_yes));

    let ends = |secs| {
        with(&|now: &mut LinkNow| {
            let mut what = now.what.header().clone();
            what.options.expires = Setting::Is(at(secs));
            now.what = Said::new(what).expect("a short question");
        })
    };
    let last_second = both(&ends(NOW + 1));
    assert!(last_second.iter().all(is_yes), "{last_second:?}");
    assert_eq!(both(&ends(NOW)), [May::Ended, May::Ended]);
    let paused = with(&|now| now.pauses = Pauses::NONE.with(PausedBy::Owner));
    assert_eq!(
        both(&paused),
        [May::Smaller, May::Smaller],
        "somebody can go on with it"
    );

    // whoever has its address still reads what lies in an archived space
    let mut archived = with(&|_| {});
    archived.space(PHOTOS, Some(NOW));
    assert_eq!(comments(&archived), May::Smaller);
    assert!(is_yes(&reads(&archived)));

    // his links wait with somebody who is suspended, and go with somebody who is out
    let mut suspended = with(&|_| {});
    suspended.member_is(CARL, MemberState::Suspended);
    assert_eq!(both(&suspended), [May::Smaller, May::Smaller]);
    let mut out = with(&|_| {});
    out.leaves(CARL);
    out.member_is(CARL, MemberState::Removed);
    assert_eq!(both(&out), [May::Ended, May::Ended]);
}

/// The servers have counted what went out. A limit of the link holds for whoever has opened it before, too.
#[test]
fn whoever_has_opened_a_link_stops_at_its_limits() {
    let opens = |change: &dyn Fn(&mut LinkOptions), downloads, bytes_served| {
        let mut bed = Bed::new();
        let mut now = link(member(ANNA));
        let mut what = now.what.header().clone();
        change(&mut what.options);
        now.what = Said::new(what).expect("a short question");
        bed.share(ShareFact::Link(now));
        let used = Counters {
            downloads,
            bytes_served: ByteCount::new(bytes_served),
            ..Counters::zero()
        };
        bed.share(ShareFact::Used(id(LINK), used));
        let about = About::Object(PHOTOS, object(1));
        bed.with(visitor(&bed), Right::Open, about)
    };
    let once = |options: &mut LinkOptions| options.one_time = Switch::On;
    assert!(is_yes(&opens(&once, 0, 0)));
    assert_eq!(opens(&once, 1, 0), May::Ended);

    let some_bytes = |options: &mut LinkOptions| {
        options.most_bytes = Setting::Is(BytesLimit::new(60).expect("a limit"));
    };
    assert!(is_yes(&opens(&some_bytes, 0, 59)));
    assert_eq!(opens(&some_bytes, 0, 60), May::Smaller);
    assert!(is_yes(&opens(&|_| {}, 7, 60)), "without a limit");
}

/// A link still opens when its space is archived, so somebody has to be able to end it.
#[test]
fn a_link_into_an_archived_space_can_be_ended() {
    let mut bed = Bed::new();
    bed.share(ShareFact::Link(link(member(CARL))));
    bed.space(PHOTOS, Some(NOW));
    let changes = |n| bed.hears(n, Right::Manage, About::Link(LINK));
    assert!(is_yes(&changes(ANNA)));
    assert!(is_yes(&changes(CARL)));
    assert_eq!(changes(BOB), May::Smaller);
    let files = bed.hears(ANNA, Right::Change, About::Space(PHOTOS));
    assert_eq!(files, May::Smaller);
}

#[test]
fn a_link_is_changed_by_a_manager_and_by_whoever_made_it() {
    let mut bed = Bed::new();
    bed.share(ShareFact::Link(link(member(CARL))));
    let changes = |bed: &Bed, n| bed.hears(n, Right::Manage, About::Link(LINK));
    assert!(is_yes(&changes(&bed, ANNA)), "she manages the photos");
    assert!(is_yes(&changes(&bed, CARL)), "he made it and still reads");
    assert_eq!(changes(&bed, BOB), May::Smaller);
    assert_eq!(changes(&bed, GUEST), May::Smaller);
    assert_eq!(changes(&bed, DORA), May::Never);
    // a new version of a live folder needs the right to change the folder
    let points = |bed: &Bed, n| bed.hears(n, Right::Change, About::Link(LINK));
    assert!(is_yes(&points(&bed, BOB)));
    assert_eq!(points(&bed, CARL), May::Smaller);

    bed.grant_is(PHOTOS, person(CARL), GrantRole::Viewer, GrantState::Revoked);
    assert_eq!(changes(&bed, CARL), May::Ended, "he is out of the photos");
    let unknown = About::Link([0, 1, 1, 1, 1, 1, 1, 1]);
    assert_eq!(bed.hears(ANNA, Right::Manage, unknown), May::Never);
    let no_id = About::Link([0xff; 8]);
    assert_eq!(bed.hears(ANNA, Right::Manage, no_id), May::Never);
}

#[test]
fn whoever_knows_the_address_of_a_file_request_sends_to_it() {
    let mut bed = Bed::new();
    let sends =
        |bed: &Bed, request| bed.may_as(Asker::Stranger, Right::Drop, About::Request(request));
    assert_eq!(sends(&bed, REQUEST), May::Never);
    bed.share(ShareFact::Request(request()));
    let May::Yes(yes) = sends(&bed, REQUEST) else {
        panic!("the request is there");
    };
    assert_eq!((yes.owner, yes.space), (Some(account()), Some(PHOTOS)));
    let stranger = |about| bed.may_as(Asker::Stranger, Right::Drop, about);
    assert_eq!(stranger(About::Space(PHOTOS)), May::Smaller);
    // ending it is a matter of the space
    let ends = |n| bed.hears(n, Right::Manage, About::Request(REQUEST));
    assert!(is_yes(&ends(ANNA)));
    assert_eq!(ends(BOB), May::Smaller);
    assert_eq!(ends(DORA), May::Never);
}

/// Somebody has opened a link a moment ago, and his credential counts for a quarter of an hour. Then the
/// operator closes the account of its maker, or blocks this one link.
#[test]
fn what_the_operator_ends_is_over_for_whoever_has_a_credential() {
    let mut bed = Bed::new();
    bed.share(ShareFact::Link(link(member(ANNA))));
    bed.share(ShareFact::Request(request()));
    let visitor = visitor(&bed);
    let reads_and_writes = |bed: &Bed| {
        [
            (Right::Open, About::Object(PHOTOS, object(1))),
            (Right::Append, About::Log(PHOTOS, COMMENTS)),
        ]
        .map(|(right, about)| is_yes(&bed.with(visitor.clone(), right, about)))
    };
    let sends = |bed: &Bed| {
        let about = About::Request(REQUEST);
        is_yes(&bed.may_as(Asker::Stranger, Right::Drop, about))
    };
    let block = |is| {
        ShareFact::Block(BlockRow {
            link: id(LINK),
            is,
            at: at(NOW),
        })
    };
    assert_eq!((reads_and_writes(&bed), sends(&bed)), ([true; 2], true));
    bed.the_operator_makes_it(AccountDoor::Closed);
    assert_eq!((reads_and_writes(&bed), sends(&bed)), ([false; 2], false));
    bed.the_operator_makes_it(AccountDoor::Open);
    assert_eq!((reads_and_writes(&bed), sends(&bed)), ([true; 2], true));

    bed.share(block(LinkBlock::Blocked));
    assert_eq!(reads_and_writes(&bed), [false; 2]);
    bed.share(block(LinkBlock::NotBlocked));
    assert_eq!(reads_and_writes(&bed), [true; 2]);
}

#[test]
fn a_credential_names_a_link_in_one_way() {
    let link = id(LINK);
    assert_eq!(link_of(&link_ref(&link)), Some(link));
    let mut longer = *link_ref(&link).as_bytes();
    longer[15] = 1;
    assert_eq!(link_of(&LinkRef::from_bytes(longer)), None);
    assert_eq!(link_of(&LinkRef::from_bytes([0xff; 16])), None);
}

#[test]
fn a_link_of_another_account_is_not_the_one_of_this_credential() {
    let mut bed = Bed::new();
    bed.share(ShareFact::Link(link(member(ANNA))));
    let mut visitor = visitor(&bed);
    let elsewhere = bed.known(GUEST);
    visitor.who = elsewhere.who;
    visitor.who.device = None;
    visitor.place = elsewhere.place;
    let about = About::Object(PHOTOS, object(1));
    assert_eq!(bed.with(visitor, Right::Open, about), May::Never);
    let unknown: SpaceId = DIARY;
    assert_eq!(
        bed.hears(BOB, Right::Open, About::Object(unknown, object(1))),
        May::Never
    );
}
