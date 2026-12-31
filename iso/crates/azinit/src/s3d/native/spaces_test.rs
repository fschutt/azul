//! The messages about spaces, on their way to the metadata group and back.
//!
//! What an entry may do, who gets which key and what becomes of keys that come later has its tests in the registry
//! (`azlin_registry::dispatch::spaces`). Here is which order this server makes of a message, and what a device hears.

use azlin_creds::AppPerms;
use azlin_guest_proof::testkit::{member, Company};
use azlin_regbase::{DayStart, LeaderTime};
use azlin_registry::check::Places;
use azlin_registry::dispatch::spaces::refused::ListSays;
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, MemberId, RestoreEpoch, SpaceId};
use azlin_spaces::{EntryText, GrantRole, GrantTo, Grantee, HistoryMode, Payer, SpaceOp};
use azlin_teamlog::Role;
use azlin_wire::body::Body as _;
use azlin_wire::ids::{Again, LogName};
use azlin_wire::question::{Ask, Question};
use azlin_wire::refuse::{
    BadRequest, Conflict, Forbidden, LogNames, Lost, NotFound, Refusal, WhyBad, WhyForbidden,
    WhyWait,
};
use azlin_wire::values::{EntryCount, Envelope, Setting, Signatures, SpaceEntryBytes};
use azlin_wire::verbs::{SpaceChange, SpaceEntry, WrapKind};

use super::super::allowed::{May, Yes};
use super::super::guests::tests::log_of;
use super::super::test_bed::*;
use super::*;

const OTHER_SPACE: SpaceId = SpaceId::from_bytes([0x52; 16]);

/// An entry of the member list of a space, signed by Alice's laptop. The group looks at the signature, and here nobody does.
fn entry(space: SpaceId, op: SpaceOp) -> SpaceChange {
    let text = EntryText {
        space,
        seq: ChainSeq::new(4),
        prev: Hash48::from_bytes([3; 48]),
        epoch: RestoreEpoch::ZERO,
        signer: LAPTOP,
        team: log_place(2),
        op,
    };
    let bytes = text.preimage().expect("a short entry");
    SpaceChange {
        entry: SpaceEntry {
            entry: SpaceEntryBytes::new(bytes).expect("a short entry"),
            signatures: Signatures::new(vec![7; 64]).expect("a short signature"),
            cosigners: List::new(Vec::new()).expect("nobody"),
            passkeys: List::new(Vec::new()).expect("nobody"),
        },
        keys: List::new(Vec::new()).expect("no key"),
        ends: Setting::Unset,
        guests: Setting::Unset,
    }
}

fn bob_goes() -> SpaceOp {
    SpaceOp::Revoke {
        grantee: Grantee::Member(MemberId::from_bytes([2; 16])),
    }
}

fn no_older_files() -> SpaceOp {
    SpaceOp::History {
        mode: HistoryMode::Forward,
    }
}

fn bytes(change: &SpaceChange) -> Vec<u8> {
    change.write().expect("a short change")
}

fn added() -> Added {
    Added {
        seq: ChainSeq::new(4),
        hash: Hash48::from_bytes([4; 48]),
        time: LeaderTime::from_secs(NOW),
        again: Again::Now,
    }
}

/// What the leader says to the next order.
fn leader_says(bed: &Bed, reply: SpacesReply) {
    let replies = &mut bed.desk.around().replies;
    replies.push_back(Answer::Spaces(reply));
}

fn orders(bed: &Bed) -> Vec<Command> {
    bed.desk.around().orders.clone()
}

fn not_allowed() -> Refusal {
    let why = WhyBad::NotAllowed;
    BadRequest { why }.into()
}

/// A sealed key that nobody has signed.
fn a_key() -> WrappedKey {
    WrappedKey {
        kind: WrapKind::SpaceKey,
        epoch: Epoch::FIRST,
        recipient: KeyId::from_bytes([4; 32]),
        of: KeyOf::Space { space: HERS },
        envelope: Envelope::new(vec![9; 40]).expect("a short envelope"),
    }
}

// ---- a signed entry ----

/// Alice takes Bob out, and says that whoever comes later does not see the older files. Each entry reaches the group as it was sent, for her account and
/// this space, and she hears where it stands.
#[tokio::test]
async fn an_entry_reaches_the_group_as_it_was_sent() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let questions: [(Question, Message, SpaceOp); 2] = [
        (
            GrantRevoke { space: HERS }.into(),
            Message::GrantRevoke,
            bob_goes(),
        ),
        (
            SpaceHistorySet { space: HERS }.into(),
            Message::SpaceHistorySet,
            no_older_files(),
        ),
    ];
    let mut sent = Vec::new();
    for (question, message, op) in questions {
        let change = entry(HERS, op);
        leader_says(&bed, SpacesReply::Added(added()));
        let got = bed.ask(&laptop, question, &bytes(&change)).await;
        let Added {
            seq,
            hash,
            time,
            again,
        } = added();
        let stands = EntryAdded {
            seq,
            hash,
            time,
            again,
        };
        assert_eq!(got.done::<EntryAdded>(), stands);
        sent.push(Command::Spaces(SpacesCmd::Change(Sent {
            message,
            account: ALICE,
            space: HERS,
            change,
        })));
    }
    assert_eq!(orders(&bed), sent);
}

/// Twelve administrators of another company have let in one another, and the last one Dora. No device could check who she is, so the order goes nowhere.
/// Carol was let in by the founder, and the group decides about her.
#[tokio::test]
async fn a_guest_whom_nobody_can_check_is_not_let_in() {
    const CAROL: u8 = 2;
    const DORA: u8 = 15;
    let mut theirs = Company::new(2);
    for n in 2..15 {
        theirs.lets_in(n - 1, n, Role::Member, &[]);
        theirs.gets_role(n, Role::Admin);
    }
    theirs.lets_in(14, DORA, Role::Member, &[]);
    let bed = Bed::new();
    bed.desk.has(row(&theirs.account()));
    bed.desk.around().registry.seed(&log_of(&theirs));
    let laptop = bed.laptop().await;
    let lets_in = |n| SpaceOp::Grant {
        to: GrantTo::Guest {
            account: theirs.account(),
            member: member(n),
            first_entry: theirs.first_entry(),
            log: theirs.place(),
        },
        role: GrantRole::Viewer,
        cap_bytes: None,
        payer: Payer::Owner,
    };
    let dora = bytes(&entry(HERS, lets_in(DORA)));
    let got = bed.ask(&laptop, GrantSet { space: HERS }, &dora).await;
    let not_yet = WhyForbidden::NotYet;
    assert_eq!(got.refused(), Refusal::from(Forbidden { why: not_yet }));
    assert_eq!(orders(&bed), []);

    leader_says(&bed, SpacesReply::Added(added()));
    let carol = bytes(&entry(HERS, lets_in(CAROL)));
    let got = bed.ask(&laptop, GrantSet { space: HERS }, &carol).await;
    assert_eq!(got.done::<EntryAdded>().seq, added().seq);
}

/// No disk takes a new piece of a file: two signed maps have one number, for example, and the operator has not said which one counts. Bob is taken out of
/// the space all the same, because the entry, the rows and the keys lie with the metadata and never on the disks.
#[tokio::test]
async fn a_device_and_a_person_are_taken_out_during_a_dispute() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    bed.desk.fill_disks(12);
    let piece = vec![7; 2_000];
    let put = bed.put(HERS, &piece);
    let got = bed.ask(&laptop, put, &piece).await;
    assert_eq!(got.waits(), WhyWait::TooFew);

    leader_says(&bed, SpacesReply::Added(added()));
    let out = bytes(&entry(HERS, bob_goes()));
    let got = bed.ask(&laptop, GrantRevoke { space: HERS }, &out).await;
    assert_eq!(got.done::<EntryAdded>().seq, added().seq);
}

/// An app may be allowed to give a space a new key and nothing else, and that is asked by the name of the message. So an entry that takes Bob out does not
/// travel as a new key, and one about another space does not travel under the name of this one. The group hears of neither.
#[tokio::test]
async fn an_entry_under_another_name_goes_nowhere() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let out = bytes(&entry(HERS, bob_goes()));
    let got = bed.ask(&laptop, SpaceKeyRotate { space: HERS }, &out).await;
    assert_eq!(got.refused(), not_allowed());
    let elsewhere = bytes(&entry(OTHER_SPACE, bob_goes()));
    let got = bed
        .ask(&laptop, GrantRevoke { space: HERS }, &elsewhere)
        .await;
    assert_eq!(got.refused(), not_allowed());
    assert!(orders(&bed).is_empty());
}

/// The name of the message in this file and the one that is asked for the right are written down in two places. They are the same for each message.
#[test]
fn every_message_is_the_one_whose_name_it_has() {
    let names = [
        (Message::SpaceCreate, SpaceCreate::VERB),
        (Message::SpaceKeyRotate, SpaceKeyRotate::VERB),
        (Message::SpaceHistorySet, SpaceHistorySet::VERB),
        (Message::GrantSet, GrantSet::VERB),
        (Message::GrantRevoke, GrantRevoke::VERB),
        (Message::RetentionSet, RetentionSet::VERB),
        (Message::RequestCreate, RequestCreate::VERB),
        (Message::RequestRevoke, RequestRevoke::VERB),
    ];
    for (message, verb) in names {
        assert_eq!(verb_of(message), verb);
        assert_eq!(message.kind().word(), verb.name());
    }
}

/// An order that is handed over with another right than the one that was looked at is stopped before it is written down.
#[test]
fn an_order_belongs_to_the_space_that_was_looked_at() {
    let sent = Sent {
        message: Message::GrantRevoke,
        account: ALICE,
        space: HERS,
        change: entry(HERS, bob_goes()),
    };
    let fits = |verb, about| sent.is_what_was_asked(verb, &about).is_ok();
    assert!(fits(Verb::GrantRevoke, About::Space(HERS)));
    assert!(!fits(Verb::GrantSet, About::Space(HERS)));
    assert!(!fits(Verb::GrantRevoke, About::Space(OTHER_SPACE)));
    assert!(!fits(Verb::GrantRevoke, About::Account));
}

/// The new key does not name how far two logs go. The laptop hears which ones, so that it asks for a new table and makes its entry once more.
#[tokio::test]
async fn a_refusal_of_the_group_comes_with_its_body() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let logs = [1, 2].map(|n| LogName::from_bytes([n; 16])).to_vec();
    let names = LogNames {
        logs: List::new(logs).expect("two logs"),
    };
    leader_says(&bed, SpacesReply::Refused(NotTaken::Ends(names.clone())));
    let out = bytes(&entry(HERS, bob_goes()));
    let got = bed.ask(&laptop, GrantRevoke { space: HERS }, &out).await;
    let with = Lost::Ends;
    assert_eq!(got.refused(), Conflict { with }.into());
    assert_eq!(got.body, names.write().expect("two names"));

    leader_says(&bed, SpacesReply::Refused(NotTaken::List(ListSays::Role)));
    let got = bed.ask(&laptop, GrantRevoke { space: HERS }, &out).await;
    let why = WhyForbidden::Role;
    assert_eq!(got.refused(), Forbidden { why }.into());
}

/// The sealed keys of a change were signed by a laptop that no log of a team names. This server has asked the leader for what it had not read, and it is
/// still so. The group does not have to look at a single signature.
#[tokio::test]
async fn keys_from_a_laptop_that_nobody_knows_go_nowhere() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let why = WhyForbidden::EntrySignature;
    let refused: Refusal = Forbidden { why }.into();

    let keys = List::new(vec![a_key()]).expect("one key");
    let change = SpaceChange {
        keys,
        ..entry(HERS, bob_goes())
    };
    let question = GrantRevoke { space: HERS };
    let got = bed.ask(&laptop, question, &bytes(&change)).await;
    assert_eq!(got.refused(), refused);

    let later = NewWraps {
        keys: List::new(vec![a_key()]).expect("one key"),
        damaged: List::new(Vec::new()).expect("no place"),
    };
    let later = later.write().expect("a short body");
    let got = bed.ask(&laptop, KeysAdd {}, &later).await;
    assert_eq!(got.refused(), refused);
    assert!(orders(&bed).is_empty());
}

// ---- space_key_get ----

/// Bob was let in at another server a moment ago, and this one has not read of it. "You have no key" would be wrong, so it is said only after this server
/// has read as far as the leader. While nobody leads the group, the phone hears that it should ask again.
#[tokio::test]
async fn nobody_hears_that_he_has_no_key_from_a_server_that_is_behind() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let ask = SpaceKeyGet {
        of: KeysOf::Owner,
        from: Epoch::FIRST,
        after: Setting::Unset,
    };
    bed.desk.around().fault = Some(Fault::NoLeader);
    let got = bed.ask(&laptop, ask.clone(), &[]).await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    bed.desk.around().fault = None;
    let got = bed.ask(&laptop, ask, &[]).await;
    let why = WhyForbidden::Role;
    assert_eq!(got.refused(), Forbidden { why }.into());
}

// ---- keys_add ----

/// Four keys come. The second one has no good signature, so the group hears only of the other three. Each answer stands at the place of its key.
#[test]
fn every_key_has_its_answer_at_its_own_place() {
    let keys: Vec<WrappedKey> = [1, 2, 3, 4]
        .map(|n| WrappedKey {
            recipient: KeyId::from_bytes([n; 32]),
            ..a_key()
        })
        .to_vec();
    let (bad, why) = (keys[1].recipient, WhyUnsound::Signature);
    let Looked { signed, unsound } = Looked::at(keys.clone(), |key| {
        if key.recipient == bad {
            Err(why)
        } else {
            Ok(())
        }
    });
    let good = [&keys[0], &keys[2], &keys[3]];
    assert_eq!(signed.iter().collect::<Vec<_>>(), good);
    let says = vec![
        WrapAdded::Stored,
        WrapAdded::AlreadyThere,
        WrapAdded::NoClaim,
    ];
    let all = [
        WrapAdded::Stored,
        WrapAdded::Unsound { why },
        WrapAdded::AlreadyThere,
        WrapAdded::NoClaim,
    ];
    assert_eq!(together(unsound.clone(), says.clone()), Some(all.to_vec()));
    // An answer for a key too few or too many is that of another order, and nobody hears it.
    assert_eq!(together(unsound.clone(), says[..2].to_vec()), None);
    let more = [says.as_slice(), &[WrapAdded::Stored]].concat();
    assert_eq!(together(unsound, more), None);
}

/// Bob is a guest in a space of Alice, and her account is closed. RED when he still reads who else is in the space. RED too when Alice does not see the
/// list while her account is locked: she has to know the newest entry before she can take somebody out.
#[tokio::test]
async fn a_closed_account_shows_its_people_to_no_guest() {
    let bed = Bed::new();
    let alice = bed.laptop().await;
    let person = bed.authority.app(BOB, &[(HERS, AppPerms::READ)]);
    let yes = May::Yes(Yes {
        owner: Some(ALICE),
        space: Some(HERS),
        places: Places::default(),
    });
    {
        let mut around = bed.desk.around();
        around.rights.insert(person.member, yes.clone());
        around.rights_of_the_leader.insert(person.member, yes);
    }
    let bob = bed.guest(&person).await;
    let ask = || SpaceChainGet {
        space: HERS,
        from: ChainSeq::MIN,
        most: EntryCount::new(10).unwrap(),
    };
    // this server has no such list, and that is what both hear as long as the account is open
    let no_list = Refusal::from(NotFound {
        what: Missing::Space,
    });
    assert_eq!(bed.ask(&bob, ask(), b"").await.refused(), no_list);
    let day = |time| DayStart::of(LeaderTime::from_secs(time));
    let why = WhyForbidden::Role;
    let may_not = Refusal::from(Forbidden { why });
    for until in [day(NOW - 48 * HOUR), day(NOW)] {
        bed.desk.change(&ALICE, |row| row.ban_until = Some(until));
        let got = bed.ask(&bob, ask(), b"").await;
        assert_eq!(got.refused(), may_not, "{until:?}");
        assert!(got.body.is_empty());
        let got = bed.ask(&alice, ask(), b"").await;
        assert_eq!(got.refused(), no_list, "{until:?}");
    }
    // the ban has begun, and until its last day everybody may copy what is there
    bed.desk
        .change(&ALICE, |row| row.ban_until = Some(day(NOW + 72 * HOUR)));
    assert_eq!(bed.ask(&bob, ask(), b"").await.refused(), no_list);
}
