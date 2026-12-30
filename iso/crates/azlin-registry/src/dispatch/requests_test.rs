//! Files come into a request, and devices take them out. What a stranger can do with the address of a request meets one refusal each.

use azlin_links::{PausedBy, Pauses};
use azlin_regbase::{sign_sender, AccountId, DocumentKey, DropId, SpaceId};
use azlin_requests::Coming;
use azlin_seams::ByteCount;
use azlin_spaces::{Actor, RequestRow};
use azlin_wire::verbs::{Audience, LinkKind};

use super::{
    here, take, taken_out, written, NotTaken, NumberTaken, RequestsCmd, RequestsReply, Upload,
};
use crate::apply::{refusal_defects, Applied};
use crate::canon::{from_slice, to_vec};
use crate::check::tests::bed::{self, Bed, ANNA, NOW, PHOTOS};
use crate::dispatch::links::look::request;
use crate::dispatch::tests::support::{entry, TODAY};
use crate::dispatch::Order;
use crate::share_rows::example::{
    coming, link, link_id, none_set, parts, request_row, wrap_of, REQUEST,
};
use crate::share_rows::{
    BlockRow, LinkBlock, LinkNow, Replaced, RequestNow, ShareFact, ShareRowOf,
};
use crate::store::{Change, RegistryRead, RegistryStore as _};
use crate::testkit::{signing_key, Fixture, SeededEntropy};

const SPACE: SpaceId = SpaceId::from_bytes([2; 16]);
const HOUR: u64 = 3_600;

/// An account with a request that takes files for an hour.
fn with(row: RequestRow) -> Fixture {
    let mut fx = Fixture::new();
    let change = written(&fx.reg, fx.account, SPACE, row).unwrap().unwrap();
    fx.reg.seed(&[change]);
    fx
}

fn open_for_all() -> RequestRow {
    request_row(TODAY + HOUR)
}

/// A mail server is the only one that sends into this one.
fn from_one_sender(key: &DocumentKey) -> RequestRow {
    let mut row = open_for_all();
    row.request.writer = Some(key.public().clone());
    row
}

fn upload(fx: &Fixture, coming: Coming) -> RequestsCmd {
    RequestsCmd::Upload(Upload {
        account: fx.account,
        coming,
        sender: None,
    })
}

fn signed(fx: &Fixture, coming: Coming, key: &DocumentKey) -> RequestsCmd {
    let sender = sign_sender(&coming.sent, key, &mut SeededEntropy::new(9)).unwrap();
    RequestsCmd::Upload(Upload {
        account: fx.account,
        coming,
        sender: Some(sender),
    })
}

/// Gives the order `secs` seconds after the day began and writes what comes of it.
fn give(fx: &mut Fixture, secs: u64, cmd: &RequestsCmd) -> RequestsReply {
    let applied = cmd.apply(&fx.reg, &entry(fx, secs)).unwrap();
    fx.commit(&applied).unwrap();
    applied.reply
}

/// The order is refused with this word, and it writes no row.
#[track_caller]
fn is_refused(fx: &Fixture, secs: u64, cmd: &RequestsCmd, why: NotTaken) {
    let applied = cmd.apply(&fx.reg, &entry(fx, secs)).unwrap();
    assert_eq!(applied, Applied::nothing(RequestsReply::Refused(why)));
}

fn now(fx: &Fixture) -> RequestNow {
    request(&fx.reg, &fx.account, &REQUEST).unwrap().unwrap()
}

/// The files and the bytes that the request counts.
fn counts(fx: &Fixture) -> (u32, u64) {
    let counted = now(fx).counted;
    (counted.files, counted.bytes.get())
}

fn take_out(fx: &mut Fixture, drops: &[u8]) {
    let files: Vec<_> = drops
        .iter()
        .map(|n| (REQUEST, DropId::from_bytes([*n; 16])))
        .collect();
    let at = entry(fx, 60).ctx.now;
    let changes = taken_out(&fx.reg, fx.account, &files, at).unwrap();
    fx.reg.commit(&changes).unwrap();
}

/// A printer did not get the answer, sends the scan again, and Anna has already moved it into a folder.
#[test]
fn a_file_that_was_sent_twice_is_there_once_even_when_a_device_has_taken_it() {
    let mut fx = with(open_for_all());
    let scan = upload(&fx, coming(1, 500, None));
    assert_eq!(give(&mut fx, 0, &scan), RequestsReply::Taken);
    assert_eq!(counts(&fx), (1, 500));
    is_refused(&fx, 1, &scan, NotTaken::ThereAlready);

    take_out(&mut fx, &[1]);
    let drop = DropId::from_bytes([1; 16]);
    assert_eq!(here(&fx.reg, &fx.account, &REQUEST, &drop).unwrap(), None);
    is_refused(&fx, 120, &scan, NotTaken::ThereAlready);
    // and the answer is the same when the request has ended in between
    is_refused(&fx, 2 * HOUR, &scan, NotTaken::ThereAlready);
}

#[test]
fn another_file_with_the_same_number_does_not_replace_the_first_one() {
    let mut fx = with(open_for_all());
    let first = upload(&fx, coming(1, 500, None));
    give(&mut fx, 0, &first);
    let other = upload(&fx, coming(1, 501, None));
    is_refused(&fx, 1, &other, NotTaken::IdTaken);
}

#[test]
fn a_request_takes_files_until_its_end_and_as_many_as_it_says() {
    let mut fx = with(open_for_all());
    let file = |fx: &Fixture, n, length| upload(fx, coming(n, length, None));
    let late = file(&fx, 1, 1);
    is_refused(&fx, HOUR, &late, NotTaken::Over);

    let most = ByteCount::mib(10).get();
    let too_long = file(&fx, 1, most + 1);
    is_refused(&fx, 0, &too_long, NotTaken::TooManyBytes);
    for n in 1..=3 {
        let one = file(&fx, n, 10);
        assert_eq!(give(&mut fx, 0, &one), RequestsReply::Taken);
    }
    let fourth = file(&fx, 4, 10);
    is_refused(&fx, 0, &fourth, NotTaken::TooManyFiles);

    // a stranger's files count for good: an emptied request does not fill the space again
    take_out(&mut fx, &[1, 2, 3]);
    assert_eq!(counts(&fx), (3, 30));
    is_refused(&fx, 0, &fourth, NotTaken::TooManyFiles);
}

#[test]
fn a_later_piece_comes_only_behind_a_first_one_that_lies_there() {
    let mut fx = with(open_for_all());
    let second = upload(&fx, coming(2, 100, Some(1)));
    is_refused(&fx, 0, &second, NotTaken::NoFirst);
    let first = upload(&fx, coming(1, 100, None));
    give(&mut fx, 0, &first);
    assert_eq!(give(&mut fx, 0, &second), RequestsReply::Taken);
    // one file, and the piece of 100 bytes counts as 1 MiB
    assert_eq!(counts(&fx), (1, 100 + ByteCount::mib(1).get()));

    // a piece is no first one
    let behind_a_piece = upload(&fx, coming(3, 100, Some(2)));
    is_refused(&fx, 0, &behind_a_piece, NotTaken::NoFirst);
    // and what a device has taken out gets no more pieces
    take_out(&mut fx, &[1, 2]);
    let third = upload(&fx, coming(3, 100, Some(1)));
    is_refused(&fx, 0, &third, NotTaken::NoFirst);
}

/// A mailbox that is emptied takes mail for years, and nobody but the mail server puts a letter into it.
#[test]
fn only_the_sender_of_a_request_sends_and_an_emptied_mailbox_has_room_again() {
    let (hers, his) = (signing_key(1), signing_key(2));
    let mut fx = with(from_one_sender(&hers));
    let mail = |n| coming(n, 10, None);
    is_refused(&fx, 0, &upload(&fx, mail(1)), NotTaken::OtherSender);
    is_refused(&fx, 0, &signed(&fx, mail(1), &his), NotTaken::OtherSender);
    // a signature for another letter
    let RequestsCmd::Upload(other) = signed(&fx, mail(2), &hers);
    let swapped = RequestsCmd::Upload(Upload {
        coming: mail(1),
        ..other
    });
    is_refused(&fx, 0, &swapped, NotTaken::OtherSender);

    for n in 1..=3 {
        let letter = signed(&fx, mail(n), &hers);
        assert_eq!(give(&mut fx, 0, &letter), RequestsReply::Taken);
    }
    let fourth = signed(&fx, mail(4), &hers);
    is_refused(&fx, 0, &fourth, NotTaken::TooManyFiles);
    take_out(&mut fx, &[1]);
    assert_eq!(counts(&fx), (2, 20));
    assert_eq!(give(&mut fx, 0, &fourth), RequestsReply::Taken);
}

/// A device names a file twice and one that is not there: the counts go down once.
#[test]
fn files_are_taken_out_once() {
    let hers = signing_key(1);
    let mut fx = with(from_one_sender(&hers));
    for n in 1..=2 {
        let letter = signed(&fx, coming(n, 10, None), &hers);
        give(&mut fx, 0, &letter);
    }
    take_out(&mut fx, &[1, 1, 7]);
    assert_eq!(counts(&fx), (1, 10));
    take_out(&mut fx, &[1]);
    assert_eq!(counts(&fx), (1, 10));
}

fn link_row(ended: bool) -> LinkNow {
    let mut row = link(
        none_set(Audience::Members),
        LinkKind::File,
        parts(vec![wrap_of(5, 80)]),
    );
    if !ended {
        row.ended = None;
    }
    row
}

fn put(fx: &mut Fixture, fact: ShareFact) {
    let account = fx.account;
    fx.reg
        .seed(&[Change::PutShareRow(ShareRowOf { account, fact })]);
}

/// The visitors of a link know the number of its request. When the link is over, they send no more files.
#[test]
fn the_request_of_a_link_ends_with_the_link() {
    let mut fx = with(open_for_all());
    let shown = RequestNow {
        link: Some(link_id(8)),
        ..now(&fx)
    };
    put(&mut fx, ShareFact::Request(shown));
    put(&mut fx, ShareFact::Link(link_row(false)));
    let one = upload(&fx, coming(1, 10, None));
    assert_eq!(give(&mut fx, 0, &one), RequestsReply::Taken);

    put(&mut fx, ShareFact::Link(link_row(true)));
    let two = upload(&fx, coming(2, 10, None));
    is_refused(&fx, 0, &two, NotTaken::Over);
    // the link has a new key, and whoever has the old address sends no more either
    let replaced = Replaced {
        link: link_id(8),
        to: link_id(9),
        at: entry(&fx, 0).ctx.now,
    };
    put(&mut fx, ShareFact::Replaced(replaced));
    is_refused(&fx, 0, &two, NotTaken::Over);
}

/// Anna pauses a link. Whoever has opened it before still knows the number of its request.
#[test]
fn the_request_of_a_link_waits_with_the_link() {
    let mut fx = with(open_for_all());
    let shown = RequestNow {
        link: Some(link_id(8)),
        ..now(&fx)
    };
    put(&mut fx, ShareFact::Request(shown));
    let paused = LinkNow {
        pauses: Pauses::NONE.with(PausedBy::Owner),
        ..link_row(false)
    };
    put(&mut fx, ShareFact::Link(paused));
    let one = upload(&fx, coming(1, 10, None));
    is_refused(&fx, 0, &one, NotTaken::Over);

    put(&mut fx, ShareFact::Link(link_row(false)));
    let block = |is| {
        ShareFact::Block(BlockRow {
            link: link_id(8),
            is,
            at: entry(&with(open_for_all()), 0).ctx.now,
        })
    };
    put(&mut fx, block(LinkBlock::Blocked));
    is_refused(&fx, 0, &one, NotTaken::Over);
    put(&mut fx, block(LinkBlock::NotBlocked));
    assert_eq!(give(&mut fx, 0, &one), RequestsReply::Taken);
}

/// A manager gives the request more room. What came in before still counts, and it still belongs to its link.
#[test]
fn a_changed_request_counts_on() {
    let mut fx = with(open_for_all());
    let one = upload(&fx, coming(1, 10, None));
    give(&mut fx, 0, &one);
    let before = RequestNow {
        link: Some(link_id(8)),
        ..now(&fx)
    };
    put(&mut fx, ShareFact::Request(before.clone()));
    let row = request_row(TODAY + 2 * HOUR);
    let change = written(&fx.reg, fx.account, SPACE, row.clone())
        .unwrap()
        .unwrap();
    fx.reg.commit(&[change]).unwrap();
    assert_eq!(now(&fx), RequestNow { row, ..before });
}

/// The address of a request stands in mails. If somebody else could take its number, the files would come to him.
#[test]
fn nobody_else_takes_the_number_of_a_request() {
    let fx = with(open_for_all());
    let somebody = AccountId::from_bytes([0x99; 16]);
    let taken = written(&fx.reg, somebody, SPACE, open_for_all()).unwrap();
    assert_eq!(taken, Err(NumberTaken));
    let other_space = SpaceId::from_bytes([3; 16]);
    let taken = written(&fx.reg, fx.account, other_space, open_for_all()).unwrap();
    assert_eq!(taken, Err(NumberTaken));
}

#[test]
fn a_request_of_another_account_is_not_there() {
    let fx = with(open_for_all());
    let elsewhere = RequestsCmd::Upload(Upload {
        account: AccountId::from_bytes([0x99; 16]),
        coming: coming(1, 10, None),
        sender: None,
    });
    is_refused(&fx, 0, &elsewhere, NotTaken::NoRequest);
}

#[test]
fn an_order_is_the_same_after_the_log_and_each_refusal_has_its_word() {
    let fx = with(open_for_all());
    for cmd in [
        upload(&fx, coming(1, 10, None)),
        signed(&fx, coming(2, 10, Some(1)), &signing_key(1)),
    ] {
        assert_eq!(from_slice::<RequestsCmd>(&to_vec(&cmd)).unwrap(), cmd);
    }
    for why in NotTaken::VARIANTS {
        assert_eq!(refusal_defects(why), Vec::<&str>::new(), "{why:?}");
    }
}

/// A thief has Anna's phone and makes a request with it. She locks everything but her laptop, and looks at the requests of the space: she sets
/// the one that she wants to keep once more.
#[test]
fn a_request_from_before_the_lock_takes_no_files_until_it_is_set_again() {
    let mut team = Bed::new();
    team.gets_a_phone(ANNA, ANNA);
    let set = |team: &mut Bed, secs| {
        let row = RequestRow {
            by: Actor {
                account: bed::account(),
                member: bed::member(ANNA),
            },
            set_at: bed::at(secs),
            ..request_row(bed::at(NOW + HOUR).as_secs())
        };
        let change = written(&team.fx.reg, bed::account(), PHOTOS, row);
        team.fx.reg.seed(&[change.unwrap().unwrap()]);
    };
    let upload = Upload {
        account: bed::account(),
        coming: coming(1, 500, None),
        sender: None,
    };
    let why = |team: &Bed, secs| {
        let taken = take(&team.fx.reg, team.teams(), &upload, bed::at(secs));
        taken.unwrap().err()
    };

    set(&mut team, NOW);
    assert_eq!(why(&team, NOW), None);
    team.locks_the_others(ANNA, NOW);
    assert_eq!(why(&team, NOW), Some(NotTaken::Over));
    set(&mut team, NOW + 1);
    assert_eq!(why(&team, NOW + 1), None);
}
