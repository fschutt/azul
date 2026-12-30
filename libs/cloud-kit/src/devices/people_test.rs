//! What a computer writes down about the people whom it lets in. No server is asked.

use azlin_client::enroll::{Invitation, NewPerson};
use azlin_regbase::Place;
use azlin_seams::{AccountId, ChainSeq, DeviceId, RestoreEpoch};
use azlin_teamlog::{Actor, InviteSecret, Which, Wipe};

use super::*;

const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const BOB: MemberId = MemberId::from_bytes([7; 16]);
const CAROL: MemberId = MemberId::from_bytes([8; 16]);

/// Somebody who was invited into Anna's account under this number, with keys that nobody else has.
fn invited(member: MemberId) -> NewPerson {
    let invitation = Invitation {
        account: ANNA,
        member,
        role: InvitedAs::Member,
        company: None,
        secret: InviteSecret([9; 32]),
    };
    NewPerson::draw(invitation, &mut OsEntropy).unwrap()
}

/// Their answer, as Anna pastes it.
fn answers(person: &NewPerson) -> SeenAnswer {
    let text = person.answer().unwrap().squares().unwrap().join("\n");
    SeenAnswer::from_text(&text).unwrap()
}

/// Bob has read his six words to Anna.
fn with_bob(bob: &NewPerson) -> CompareNotes {
    let mut notes = CompareNotes::none();
    notes.compared(&answers(bob).same_words(), |_| true);
    // As it is on the disk of her laptop until tomorrow.
    let text = serde_json::to_string(&notes).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Somebody else has come into the account while Bob was asleep, so he needs another text for the same answer. RED when Anna has to compare the words
/// again, and when they count as compared before she did it.
#[test]
fn the_words_of_an_answer_are_compared_once() {
    let bob = invited(BOB);
    let first = CompareNotes::none().knows(answers(&bob));
    assert_eq!(first, AnswerSeen::New(answers(&bob)));
    let again = with_bob(&bob).knows(answers(&bob));
    let same = answers(&bob).same_words();
    assert_eq!(again, AnswerSeen::ComparedBefore(same));
}

/// Eve has read the line in Bob's mail, and sends an answer with her own keys a day after his. RED when it counts as the one that Anna has compared.
#[test]
fn another_answer_to_the_same_invitation_is_named() {
    let (bob, eve) = (invited(BOB), invited(BOB));
    let seen = with_bob(&bob).knows(answers(&eve));
    assert_eq!(seen, AnswerSeen::Another(answers(&eve)));
}

/// RED when a note that cannot be read counts as a comparison.
#[test]
fn a_damaged_note_asks_for_the_words_again() {
    let bob = invited(BOB);
    let mut notes = with_bob(&bob);
    for mark in notes.compared.values_mut() {
        mark.pop();
    }
    let seen = notes.knows(answers(&bob));
    assert_eq!(seen, AnswerSeen::Another(answers(&bob)));
}

/// Bob is in, and Carol is not yet. RED when his note stays for ever, and when hers goes with it.
#[test]
fn a_note_goes_when_the_invitation_is_not_open_any_more() {
    let (bob, carol) = (invited(BOB), invited(CAROL));
    let mut notes = with_bob(&bob);
    notes.compared(&answers(&carol).same_words(), |member| *member == CAROL);
    assert_eq!(notes.knows(answers(&bob)), AnswerSeen::New(answers(&bob)));
    let same = answers(&carol).same_words();
    assert_eq!(
        notes.knows(answers(&carol)),
        AnswerSeen::ComparedBefore(same)
    );
}

/// Anna presses "Share" twice. RED when the second time writes another entry, and when a smaller right is taken for a larger one.
#[test]
fn a_right_that_is_there_is_not_given_again() {
    let editor = RightStands::Counts(SharedAs::Editor);
    assert!(has(editor, SharedAs::Editor));
    assert!(!has(editor, SharedAs::Viewer));
    let waits = RightStands::Waits {
        role: SharedAs::Manager,
        until: Stamp::from_secs(1),
        now: Some(SharedAs::Editor),
    };
    assert!(has(waits, SharedAs::Manager));
    assert!(!has(waits, SharedAs::Editor));
    assert!(!has(RightStands::NotThere, SharedAs::Viewer));
}

/// Anna makes Bob an administrator at three o'clock, and it counts a day later. RED when a program that looks each minute does not see that the order
/// waits, and gives it again each minute.
#[test]
fn an_order_that_waits_stands_beside_the_person_whom_it_is_about() {
    let day = Stamp::from_secs(1_800_086_400);
    let waits = |order: Op, counts_from: Stamp| Waiting {
        place: Place {
            seq: ChainSeq::new(9),
            hash: Hash48::ZERO,
            restores: RestoreEpoch::ZERO,
        },
        order,
        by: Actor::Device {
            device: DeviceId::from_bytes([3; 16]),
            member: CAROL,
        },
        helpers: Vec::new(),
        asked_at: Stamp::from_secs(1_800_000_000),
        counts_from,
        names: None,
    };
    let role = Op::MemberRole {
        member: BOB,
        role: Role::Admin,
        admin_scope: None,
    };
    let next_day = Stamp::from_secs(1_800_172_800);
    let all = [
        waits(Op::MemberRemove { member: BOB }, next_day),
        waits(role, day),
        waits(Op::MemberSuspend { member: CAROL }, day),
        waits(
            Op::DeviceRemove {
                which: Which::One {
                    device: DeviceId::from_bytes([4; 16]),
                },
                wipe: Wipe::Keep,
            },
            day,
        ),
    ];
    let of = |whom: MemberId| {
        let found = later(all.iter(), &whom).into_iter();
        found
            .map(|later| (later.is, later.from))
            .collect::<Vec<_>>()
    };
    let bobs = [(LaterIs::Role(Role::Admin), day), (LaterIs::Out, next_day)];
    assert_eq!(of(BOB), bobs, "the earliest first");
    assert_eq!(of(CAROL), [(LaterIs::Suspended, day)]);
}
