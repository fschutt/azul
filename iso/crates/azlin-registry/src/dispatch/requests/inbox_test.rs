//! Two requests: one into the photos, which Carl only reads, and one into the diary, which he manages.

use azlin_regbase::{DropId, RequestId, SpaceId};
use azlin_requests::{Counted, Counts, DropRow};
use azlin_spaces::{GrantRole, GrantState};
use azlin_wire::values::InboxCount;
use azlin_wire::verbs::{AfterDrop, InboxList, InboxOf, Rest};

use super::{files, sends_by_a_grant, Files};
use crate::check::tests::bed::{
    account, at, person, Bed, ANNA, BOB, CARL, DIARY, DORA, GUEST, NOW, PHOTOS,
};
use crate::share_rows::example::{coming, request_row};
use crate::share_rows::{Gone, Here, RequestNow, ShareFact};

const INTO_PHOTOS: RequestId = RequestId::from_bytes([0x11; 16]);
const INTO_DIARY: RequestId = RequestId::from_bytes([0x22; 16]);

fn bed() -> Bed {
    let mut bed = Bed::new();
    for (id, space) in [(INTO_PHOTOS, PHOTOS), (INTO_DIARY, DIARY)] {
        let mut row = request_row(NOW + 3_600);
        row.request.request = id;
        bed.share(ShareFact::Request(RequestNow {
            space,
            row,
            counted: Counted::default(),
            link: None,
        }));
    }
    bed
}

fn row(request: RequestId, n: u8) -> DropRow {
    let mut what = coming(n, 10, None);
    what.sent.request = request;
    DropRow {
        what,
        at: at(NOW),
        counts: Counts::ForGood,
    }
}

fn lies_there(bed: &mut Bed, request: RequestId, n: u8) {
    bed.share(ShareFact::Here(Here {
        row: row(request, n),
        sender: None,
    }));
}

fn asks(bed: &Bed, by: u8, of: InboxOf, after: AfterDrop) -> Files {
    let ask = InboxList {
        of,
        after,
        most: InboxCount::new(2).unwrap(),
    };
    let (reg, by) = (&bed.fx.reg, bed.known(by));
    files(reg, bed.teams(), &by, &account(), &ask, at(NOW)).unwrap()
}

/// The requests and the numbers of the files in a part of the list.
fn names(found: &Files) -> Vec<(RequestId, u8)> {
    let files = found.files.iter();
    files
        .map(|file| (file.request, file.drop.as_bytes()[0]))
        .collect()
}

/// RED when the question for all requests is answered with the right that it came in with: everybody in the account has that one.
#[test]
fn all_requests_are_only_those_of_spaces_that_he_may_change() {
    let mut bed = bed();
    lies_there(&mut bed, INTO_PHOTOS, 1);
    lies_there(&mut bed, INTO_DIARY, 2);
    let hears = |by, of| names(&asks(&bed, by, of, AfterDrop::Start));
    let space = |space: SpaceId| InboxOf::Space { space };
    let request = |request| InboxOf::Request { request };

    assert_eq!(hears(CARL, InboxOf::Everything), [(INTO_DIARY, 2)]);
    assert_eq!(hears(BOB, InboxOf::Everything), [(INTO_PHOTOS, 1)]);
    assert!(hears(DORA, InboxOf::Everything).is_empty());
    // and a question for one of them gives no more
    assert!(hears(CARL, space(PHOTOS)).is_empty());
    assert!(hears(CARL, request(INTO_PHOTOS)).is_empty());
    assert_eq!(hears(CARL, space(DIARY)), [(INTO_DIARY, 2)]);
    assert_eq!(hears(BOB, request(INTO_PHOTOS)), [(INTO_PHOTOS, 1)]);
}

/// Anna is in both spaces. The files 1 and 2 of the first request were taken out, and their rows stay for ever.
#[test]
fn a_list_goes_on_behind_what_was_taken_out() {
    let mut bed = bed();
    bed.grant(DIARY, person(ANNA), GrantRole::Editor);
    for n in [1, 2] {
        let row = row(INTO_PHOTOS, n);
        bed.share(ShareFact::Gone(Gone { row, at: at(NOW) }));
    }
    for (request, n) in [(INTO_PHOTOS, 3), (INTO_DIARY, 4), (INTO_DIARY, 5)] {
        lies_there(&mut bed, request, n);
    }
    let first = asks(&bed, ANNA, InboxOf::Everything, AfterDrop::Start);
    assert_eq!(names(&first), [(INTO_PHOTOS, 3), (INTO_DIARY, 4)]);
    assert_eq!(first.rest, Rest::More);
    let after = AfterDrop::Drop {
        request: INTO_DIARY,
        drop: DropId::from_bytes([4; 16]),
    };
    let second = asks(&bed, ANNA, InboxOf::Everything, after);
    assert_eq!(names(&second), [(INTO_DIARY, 5)]);
    assert_eq!(second.rest, Rest::End);
    // the place of the part before stands in a request of a space that somebody is not in
    assert!(asks(&bed, BOB, InboxOf::Everything, after).files.is_empty());
}

/// The receipts for a file name the servers that have it.
#[test]
fn only_a_grant_for_this_request_shows_where_a_file_is() {
    let mut bed = bed();
    let hears = |bed: &Bed, by| {
        let (reg, by) = (&bed.fx.reg, bed.known(by));
        let whose = (account(), PHOTOS);
        sends_by_a_grant(reg, bed.teams(), &by, whose, &INTO_PHOTOS, at(NOW)).unwrap()
    };
    assert!(!hears(&bed, DORA), "she is in no space");
    let other = GrantRole::Uploader {
        request: INTO_DIARY,
    };
    bed.grant(PHOTOS, person(DORA), other);
    assert!(!hears(&bed, DORA), "she sends to another request");
    let this = GrantRole::Uploader {
        request: INTO_PHOTOS,
    };
    bed.grant(PHOTOS, person(DORA), this);
    assert!(hears(&bed, DORA));
    bed.grant_is(PHOTOS, person(DORA), this, GrantState::Revoked);
    assert!(!hears(&bed, DORA), "her grant was ended");
    assert!(!hears(&bed, GUEST), "he belongs to another account");
}
