//! Who gets in, and how far.

use azlin_creds::{AppPerms, GrantClaims, LinkRef, Scope, Scopes};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{AccountId, ClientVersion, DayStart, DeviceId, HelloFrom, LeaderTime, SpaceId};
use azlin_registry::rows::AccountState;
use azlin_seams::RestoreEpoch;
use azlin_wire::head::Header as _;
use azlin_wire::ids::{HeadNumber, UploadId};
use azlin_wire::refuse::{
    BadRequest, ClientTooOld, Forbidden, HowEnded, Lagging, Leader, Missing, NotFound, Overloaded,
    ProofSent, Refusal, RetryAfter, Revoked, WhatRevoked, WhyBad, WhyForbidden, WhyWait,
};
use azlin_wire::values::{Count, CredentialBytes, HeadCount, List, ReadBytes, Wait};
use azlin_wire::verbs::*;
use bytes::Bytes;

use super::super::allowed::May;
use super::super::answer::Ended;
use super::super::between::After as Then;
use super::super::store::Standing;
use super::super::test_bed::*;
use super::super::verbs::Rules;
use super::*;

fn forbidden(why: WhyForbidden) -> Refusal {
    Forbidden { why }.into()
}

fn revoked(what: WhatRevoked, proof: ProofSent) -> Refusal {
    Revoked { what, proof }.into()
}

fn no_space() -> Refusal {
    NotFound {
        what: Missing::Space,
    }
    .into()
}

fn head(space: SpaceId) -> HeadGet {
    HeadGet {
        space,
        newest: Newest::Never,
    }
}

const ALL: AppPerms = AppPerms::READ.union(AppPerms::WRITE);

/// Each question about a space, with the body that belongs to it.
fn questions(bed: &Bed, space: SpaceId) -> Vec<(azlin_wire::question::Question, Vec<u8>)> {
    let bytes = pack(1000);
    let name = name_of(&bytes);
    let new = new_head(b"a head", &part("log/1"), b"the entry that it names");
    let upload = UploadId::from_bytes([1; 16]);
    let key_epoch = azlin_seams::Epoch::new(1).unwrap();
    vec![
        (bed.put(space, &bytes).into(), bytes),
        (commit(space, upload, name.clone()).into(), vec![]),
        (
            ObjectGet {
                space,
                object: name.into(),
                from: ReadBytes::new(0).unwrap(),
                much: HowMuch::ToTheEnd,
            }
            .into(),
            vec![],
        ),
        (ObjectDelete { space }.into(), record().encode().unwrap()),
        (
            ObjectList {
                space,
                class: ObjectClass::Pack,
                which: WhichObjects::There,
                after: After::Start,
                most: Count::new(1).unwrap(),
            }
            .into(),
            vec![],
        ),
        (head(space).into(), vec![]),
        (
            HeadSet {
                space,
                expected: Expected::Never,
                key_epoch,
            }
            .into(),
            new.encode().unwrap(),
        ),
        (
            HeadList {
                space,
                from: HeadNumber::FIRST,
                most: HeadCount::new(1).unwrap(),
            }
            .into(),
            vec![],
        ),
    ]
}

/// RED when `enter` does not look at the scopes: Alice then reads and writes under the id of a space that she
/// knows and was never given. She hears that there is no such space, the same as for an id that nobody has.
#[tokio::test]
async fn a_space_of_another_account_is_not_there() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bob = bed.authority.app(BOB, &[(HIS, ALL)]);
    let bob = bed.guest(&bob).await;
    let (name, _) = bed.store(&bob, HIS, &pack(1000)).await;
    let before = bed.desk.entries();
    for (question, body) in questions(&bed, HIS) {
        let got = bed.ask(&alice, question.clone(), &body).await;
        assert_eq!(got.refused(), no_space(), "{question:?}");
    }
    for (question, body) in questions(&bed, SpaceId::from_bytes([0x77; 16])) {
        let got = bed.ask(&alice, question.clone(), &body).await;
        assert_eq!(got.refused(), no_space(), "{question:?}");
    }
    assert_eq!(bed.desk.entries(), before, "something was written");

    // Somebody signed the id of Bob's space into a credential of Alice. It leads into her own account, and there
    // is nothing.
    let wrong = bed.authority.app(ALICE, &[(HIS, ALL)]);
    let wrong = bed.guest(&wrong).await;
    let his = ObjectGet {
        space: HIS,
        ..get(&name, 0, HowMuch::ToTheEnd)
    };
    assert_eq!(bed.ask(&bob, his.clone(), b"").await.status(), Status::Ok);
    let got = bed.ask(&wrong, his, b"").await;
    let what = Missing::Object;
    assert_eq!(got.refused(), NotFound { what }.into());
}

/// RED when reading is enough to write.
#[tokio::test]
async fn whoever_may_read_may_not_write() {
    let bed = Bed::new();
    let reader = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let reader = bed.guest(&reader).await;
    for (question, body) in questions(&bed, HERS) {
        let reads = matches!(
            question.verb(),
            azlin_proto::contract4::native::Verb::ObjectGet
                | azlin_proto::contract4::native::Verb::ObjectList
                | azlin_proto::contract4::native::Verb::HeadGet
                | azlin_proto::contract4::native::Verb::HeadList
        );
        let got = bed.ask(&reader, question.clone(), &body).await;
        let refused = got.status() == Status::Forbidden;
        assert_eq!(refused, !reads, "{question:?}: {got:?}");
    }
    assert!(bed.desk.entries().is_empty());
}

/// Whoever makes a new state has to know the old one. RED when writing alone is enough: a program that only drops files
/// then replaces the head of the space.
#[tokio::test]
async fn whoever_may_only_write_changes_nothing() {
    let bed = Bed::new();
    let writer = bed.authority.app(ALICE, &[(HERS, AppPerms::WRITE)]);
    let writer = bed.guest(&writer).await;
    for (question, body) in questions(&bed, HERS) {
        let got = bed.ask(&writer, question.clone(), &body).await;
        assert_eq!(got.refused(), forbidden(WhyForbidden::Role), "{question:?}");
    }
    assert!(bed.desk.entries().is_empty());
}

/// "There is none", "not with your role", "not any more" and "I have not read that yet" are different answers to different
/// people. RED when two of them are one: an app then says "this project does not exist" to somebody who was let in a second
/// ago.
#[tokio::test]
async fn each_way_to_have_no_right_has_its_own_answer() {
    let bed = Bed::new();
    let person = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let guest = bed.guest(&person).await;
    let leader = Leader::Electing;
    let ask_again = RetryAfter {
        wait: Wait::new(10_000).unwrap(),
        why: WhyWait::Node,
    };
    let not_here = ProofSent::NotHere;
    for (may, hears) in [
        (May::Never, no_space()),
        (May::Smaller, forbidden(WhyForbidden::Role)),
        (May::Behind, Lagging { leader }.into()),
        (May::Expired, forbidden(WhyForbidden::Expired)),
        // this server cannot show the entry that ended it
        (May::Ended, ask_again.into()),
        (
            May::Revoked(WhatRevoked::Device),
            revoked(WhatRevoked::Device, not_here),
        ),
    ] {
        bed.desk.around().rights.insert(person.member, may);
        for (question, body) in questions(&bed, HERS) {
            let got = bed.ask(&guest, question.clone(), &body).await;
            assert_eq!(got.refused(), hears, "{question:?}");
        }
    }
    assert!(bed.desk.entries().is_empty());
}

/// A device that hears "your right has ended" closes the folder, and it checks the entries that say so first. RED when the
/// answer goes out without them, or when somebody whose credential is only too old gets them too.
#[tokio::test]
async fn whoever_is_out_gets_the_entries_that_say_so() {
    let bed = Bed::new();
    let person = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let guest = bed.guest(&person).await;
    let how = HowEnded::ByEntry {
        place: log_place(9),
    };
    let proof: &[u8] = b"the entries of the team log";
    bed.desk.around().ended = Some(Ended {
        how,
        proof: Bytes::from_static(b"the entries of the team log"),
    });
    let device = WhatRevoked::Device;
    for (may, hears, body) in [
        (May::Ended, forbidden(WhyForbidden::Ended { how }), proof),
        (
            May::Revoked(device),
            revoked(device, ProofSent::Follows),
            proof,
        ),
        (May::Expired, forbidden(WhyForbidden::Expired), b""),
    ] {
        bed.desk.around().rights.insert(person.member, may);
        let got = bed.ask(&guest, head(HERS), b"").await;
        assert_eq!((got.refused(), &got.body[..]), (hears, body));
    }
}

/// What a stranger hears of everything but the map and himself.
#[tokio::test]
async fn a_stranger_gets_the_seeds_and_no_more() {
    let bed = Bed::new();
    let (guest, _) = bed.stranger();
    for (question, body) in questions(&bed, HERS) {
        let got = bed.ask(&guest, question, &body).await;
        assert_eq!(got.refused(), forbidden(WhyForbidden::Stranger));
    }
    let cancel = PackCancel {
        upload: UploadId::from_bytes([1; 16]),
    };
    let got = bed.ask(&guest, cancel, b"").await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::Stranger));

    let (got, then) = bed
        .ask_after(&guest, hello(Caller::Stranger), b"", None)
        .await;
    assert_eq!(then, Then::Same, "he is still a stranger");
    assert_eq!(got.done::<HelloAnswer>().map, map_number(3));
    let got = bed.ask(&guest, MapGet { has: HasMap::Never }, b"").await;
    let map = got.done::<MapGetAnswer>();
    assert_eq!(map.body, MapBody::Seeds);
    assert_eq!(got.body, b"the signed seeds");

    let has = HasMap::Map { map: map.map };
    let alice = bed.alice().await;
    let got = bed.ask(&alice, MapGet { has: HasMap::Never }, b"").await;
    assert_eq!(got.done::<MapGetAnswer>().body, MapBody::Map);
    let got = bed.ask(&alice, MapGet { has }, b"").await;
    assert_eq!(got.done::<MapGetAnswer>().body, MapBody::Same);
}

/// Somebody copied a credential and has no key. RED when `hello` hands the credential on without the proof.
#[tokio::test]
async fn a_credential_without_the_signature_of_its_key_is_refused() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let (guest, exporter) = bed.stranger();
    let shown = HelloBody {
        proof: Proof::None,
        ..alice.shows(exporter)
    };
    let (got, then) = bed.hello(&guest, &shown).await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::NotProven));
    assert_eq!(then, Then::End(Status::Forbidden));
    assert!(guest.session().is_none());
}

/// Somebody recorded a whole `hello` and sends it once more, on a connection of his own. RED when the proof is not
/// checked against the exporter of this connection.
#[tokio::test]
async fn a_proof_holds_on_its_own_connection_only() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let (_, hers) = bed.stranger();
    let recorded = alice.shows(hers);
    let (thief, _) = bed.stranger();
    let (got, _) = bed.hello(&thief, &recorded).await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::NotProven));
}

/// RED when the certificate is not checked against the identity keys of the signed map.
#[tokio::test]
async fn a_credential_of_another_cluster_is_refused() {
    let bed = Bed::new();
    let other = Authority::new().app(ALICE, &[(HERS, ALL)]);
    let (guest, exporter) = bed.stranger();
    let (got, _) = bed.hello(&guest, &other.shows(exporter)).await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::NotProven));
}

/// A connection can stay open for days, and a credential does not. RED when its time is looked at in `hello` only.
#[tokio::test]
async fn a_credential_ends_on_an_open_connection() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let (guest, exporter) = bed.stranger();
    bed.hello(&guest, &alice.shows(exporter)).await;
    bed.desk.around().now = NOW + HOUR - 1;
    let got = bed.ask(&guest, head(HERS), b"").await;
    assert_eq!(got.status(), Status::Ok);
    bed.desk.around().now = NOW + HOUR;
    let got = bed.ask(&guest, head(HERS), b"").await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::Expired));

    // the same credential does not help, and the connection stays for a new one
    let (got, then) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::Expired));
    assert_eq!(then, Then::Same);
    let app = Scope::App(azlin_creds::AppScope {
        space: HERS,
        perms: ALL,
    });
    let claims = GrantClaims {
        issued_at: LeaderTime::from_secs(NOW + HOUR),
        expires_at: LeaderTime::from_secs(NOW + 2 * HOUR),
        scopes: Some(Scopes::new(vec![app]).unwrap()),
        ..alice.claims()
    };
    let credential = bed.authority.sign(claims);
    let alice = alice.with(credential);
    let (got, then) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!((got.status(), then), (Status::Ok, Then::Known));
    let got = bed.ask(&guest, head(HERS), b"").await;
    assert_eq!(got.status(), Status::Ok);
}

/// Whoever is on a connection stays the one he is. RED when a second credential simply takes the place of the first.
#[tokio::test]
async fn a_connection_belongs_to_one() {
    let bed = Bed::new();
    let bob = bed.authority.app(BOB, &[(HIS, ALL)]);
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let (guest, exporter) = bed.stranger();
    bed.hello(&guest, &alice.shows(exporter)).await;
    let (got, then) = bed.hello(&guest, &bob.shows(exporter)).await;
    let order = Refusal::from(BadRequest { why: WhyBad::Order });
    assert_eq!(got.refused(), order);
    assert_eq!(then, Then::Same);
    let got = bed.ask(&guest, hello(Caller::Stranger), b"").await;
    assert_eq!(got.refused(), order);
    assert_eq!(guest.session().unwrap().known.who.account, ALICE);
}

/// RED when a renewed credential takes a second place, or when a place is not given back.
#[tokio::test]
async fn a_device_has_so_many_connections() {
    let bed = Bed::with(Rules {
        connections_per_device: 2,
        ..Rules::STANDARD
    });
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let first = bed.guest(&alice).await;
    let (second, exporter) = bed.stranger();
    for _ in 0..3 {
        let (got, _) = bed.hello(&second, &alice.shows(exporter)).await;
        assert_eq!(got.status(), Status::Ok);
    }
    let (third, exporter) = bed.stranger();
    let (got, then) = bed.hello(&third, &alice.shows(exporter)).await;
    let others = List::new(vec![]).unwrap();
    assert_eq!(got.refused(), Overloaded { others }.into());
    assert_eq!(then, Then::End(Status::Overloaded));
    drop(first);
    bed.guest(&alice).await;
}

/// RED when the connections that came with a link are counted by nobody: whoever has one link then takes all places of the server. RED too when a
/// visitor who says `hello` again needs a second place, and when he keeps an app out.
#[tokio::test]
async fn the_people_of_one_network_have_so_many_connections_with_links() {
    let bed = Bed::with(Rules {
        visitors_per_network: 2,
        ..Rules::STANDARD
    });
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let link = link_of(&bed, &alice);
    let (first, _) = bed.stranger();
    let (second, _) = bed.stranger();
    for guest in [&first, &second, &first, &second] {
        let (got, _) = bed.hello(guest, &link).await;
        assert_eq!(got.status(), Status::Ok, "{got:?}");
    }
    let (third, _) = bed.stranger();
    let (got, then) = bed.hello(&third, &link).await;
    let full = Status::Overloaded;
    assert_eq!((got.status(), then), (full, Then::End(full)));
    bed.guest(&alice).await;

    drop(first);
    let (fourth, _) = bed.stranger();
    let (got, _) = bed.hello(&fourth, &link).await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
}

/// The check of one credential waits for the leader, and the client says `hello` again on the same connection. RED when that is checked too: with a
/// hundred at once one connection keeps the line full for everybody.
#[tokio::test]
async fn a_connection_says_hello_once_at_a_time() {
    let bed = Bed::new();
    let next = bed.authority.with_another_key(2);
    let (guest, exporter) = bed.stranger();
    let shows = |authority: &Authority| {
        let alice = authority.app(ALICE, &[(HERS, ALL)]);
        alice.shows(exporter)
    };
    let (new, known) = (shows(&next), shows(&bed.authority));
    bed.desk.around().fault = Some(Fault::Silent(READS_ON));
    let waits = bed.hello(&guest, &new);
    let again = async {
        bed.desk.met_silence().await;
        let heard = bed.hello(&guest, &known).await;
        bed.desk.speak();
        heard
    };
    let (_, (got, _)) = tokio::join!(waits, again);
    let order = Refusal::from(BadRequest { why: WhyBad::Order });
    assert_eq!(got.refused(), order);
    let (got, _) = bed.hello(&guest, &known).await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
}

/// Which device it is says the credential, and what it may do says the registry, which this node does not have yet.
/// RED when "no scopes" is taken for "everything".
#[tokio::test]
async fn a_device_may_nothing_without_a_registry() {
    let bed = Bed::new();
    let device = bed.authority.device(ALICE);
    let (guest, exporter) = bed.stranger();
    let from = HelloFrom::Device(DeviceId::from_bytes([7; 16]));
    let (got, _) = bed.hello(&guest, &device.shows_as(from, exporter)).await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
    let got = bed.ask(&guest, head(HERS), b"").await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::Role));
}

/// What somebody shows who opens a link that `person` has made. It has no key, so there is no proof.
fn link_of(bed: &Bed, person: &Person) -> HelloBody {
    let link = LinkRef::from_bytes([3; 16]);
    let claims = GrantClaims {
        scopes: Some(Scopes::new(vec![Scope::LinkRead { link }]).unwrap()),
        holder: Holder::WhoeverHasIt,
        ..person.claims()
    };
    HelloBody {
        credential: CredentialBytes::new(bed.authority.sign(claims)).unwrap(),
        proof: Proof::None,
    }
}

/// The scope of a link names the link. Which files are behind it this node cannot say yet. RED when a credential
/// that has any scope gets into the space.
#[tokio::test]
async fn a_link_may_nothing_as_long_as_the_node_knows_no_links() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let (guest, _) = bed.stranger();
    let (got, _) = bed.hello(&guest, &link_of(&bed, &alice)).await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
    for (question, body) in questions(&bed, HERS) {
        let got = bed.ask(&guest, question, &body).await;
        assert_eq!(got.refused(), forbidden(WhyForbidden::Role));
    }
}

/// Many people have the same link, so their connections count for the network that they come from, and those of an app for the app. RED when
/// somebody can come with the link and go on as the app: it then has more connections than it may.
#[tokio::test]
async fn whoever_came_with_a_link_does_not_go_on_as_an_app() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let order = Refusal::from(BadRequest { why: WhyBad::Order });
    let (guest, exporter) = bed.stranger();
    let (got, _) = bed.hello(&guest, &link_of(&bed, &alice)).await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
    let (got, then) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!((got.refused(), then), (order.clone(), Then::Same));

    let guest = bed.guest(&alice).await;
    let (got, then) = bed.hello(&guest, &link_of(&bed, &alice)).await;
    assert_eq!((got.refused(), then), (order, Then::Same));
}

#[tokio::test]
async fn an_account_that_was_made_a_moment_ago_is_known() {
    let bed = Bed::new();
    // the leader has not read of this one either
    let nobody = AccountId::from_bytes([0xee; 16]);
    let nobody = bed.authority.app(nobody, &[(HERS, ALL)]);
    let (guest, exporter) = bed.stranger();
    let (got, _) = bed.hello(&guest, &nobody.shows(exporter)).await;
    assert_eq!(got.refused(), forbidden(WhyForbidden::NotProven));

    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    bed.desk.around().unread.insert(ALICE);
    bed.guest(&alice).await;
}

/// An account was made a moment ago, and nobody leads the group. RED when that is "you are nobody": the
/// device then throws a good credential away, although the next node may know the account.
#[tokio::test]
async fn a_node_that_cannot_look_says_try_again_and_never_not_proven() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    bed.desk.around().unread.insert(ALICE);
    bed.desk.around().fault = Some(Fault::NoLeader);
    let (guest, exporter) = bed.stranger();
    let (got, _) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!(got.status(), Status::Overloaded);

    bed.desk.around().fault = None;
    bed.guest(&alice).await;
}

/// This node has no row of an account while a device of it is connected. RED when the device hears that its account was
/// closed, because it then signs its owner out.
#[tokio::test]
async fn an_account_that_this_node_does_not_know_is_not_closed() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    bed.desk.around().unread.insert(ALICE);
    for (question, body) in questions(&bed, HERS) {
        let got = bed.ask(&alice, question.clone(), &body).await;
        assert_eq!(got.status(), Status::Overloaded, "{question:?}");
    }
    assert!(bed.desk.entries().is_empty());
}

/// Nobody has paid for an account for months, and it is locked. RED when its devices do not hear that it is closed, or when
/// anything is still given out.
#[tokio::test]
async fn a_locked_account_says_that_it_is_closed() {
    let bed = Bed::new();
    let what = WhatRevoked::Account;
    bed.desk
        .change(&ALICE, |row| row.state = AccountState::Locked);
    let alice = bed.alice().await;
    for (question, body) in questions(&bed, HERS) {
        let got = bed.ask(&alice, question.clone(), &body).await;
        let closed = revoked(what, ProofSent::NotHere);
        assert_eq!(got.refused(), closed, "{question:?}");
    }
    assert!(bed.desk.entries().is_empty());
}

/// "I cannot look" is not "you may not": a device that hears the second one throws its credential away. RED when a
/// failed read is taken for an account that is not there.
#[tokio::test]
async fn a_node_that_cannot_read_its_rows_turns_nobody_away() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let known = bed.guest(&alice).await;
    bed.desk.around().fault = Some(Fault::NoAccounts);
    let (guest, exporter) = bed.stranger();
    let (got, _) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert!(matches!(
        got.refused(),
        Refusal::RetryAfter(RetryAfter { .. })
    ));
    let got = bed.ask(&known, head(HERS), b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
}

#[tokio::test]
async fn a_node_that_leaves_takes_no_writes() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1000);
    for (standing, read, write) in [
        (Standing::Works, Status::Ok, Status::Ok),
        (Standing::Draining, Status::Ok, Status::Overloaded),
        (Standing::Left, Status::Overloaded, Status::Overloaded),
    ] {
        bed.desk.around().standing = standing;
        let got = bed.ask(&alice, head(HERS), b"").await;
        assert_eq!(got.status(), read, "{standing:?}");
        let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
        assert_eq!(got.status(), write, "{standing:?}");
    }
}

/// The states themselves are in account_test.rs; this is that every verb asks.
#[tokio::test]
async fn a_closed_account_is_closed_for_every_question() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let what = WhatRevoked::Account;
    let over = DayStart::of(LeaderTime::from_secs(NOW - 48 * HOUR));
    bed.desk.change(&ALICE, |row| row.ban_until = Some(over));
    for (question, body) in questions(&bed, HERS) {
        let got = bed.ask(&alice, question.clone(), &body).await;
        let closed = revoked(what, ProofSent::NotHere);
        assert_eq!(got.refused(), closed, "{question:?}");
    }
    assert!(bed.desk.entries().is_empty());
}

#[tokio::test]
async fn an_app_that_is_too_old_hears_which_one_it_needs() {
    let smallest = ClientVersion::new(1, 2, 0);
    let bed = Bed::with(Rules {
        smallest,
        ..Rules::STANDARD
    });
    let (guest, _) = bed.stranger();
    let (got, then) = bed
        .ask_after(&guest, hello(Caller::Stranger), b"", None)
        .await;
    assert_eq!(got.refused(), ClientTooOld { smallest }.into());
    assert_eq!(then, Then::End(Status::ClientTooOld));
}

/// A device that has read more of the team log than this server goes to another one: this one may not know yet that somebody
/// was let in, or taken out. RED when the server does not say how far it is, or when it says it to somebody who only has a
/// link, or who was taken out a minute ago: how often a team changes is not his business.
#[tokio::test]
async fn a_device_hears_how_far_this_server_has_read() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, ALL)]);
    let stand = |got: Got| got.done::<HelloAnswer>().stand;
    let (guest, exporter) = bed.stranger();
    let (got, _) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!(stand(got), Setting::Unset, "the log has no entry yet");

    bed.desk.around().stand = Some(log_place(4));
    let (got, _) = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!(stand(got), Setting::Is(log_place(4)));

    for (may, says) in [
        (May::Ended, Setting::Unset),
        // this server does not know the entry yet that the credential names, and says how far it is
        (May::Behind, Setting::Is(log_place(4))),
    ] {
        bed.desk.around().rights.insert(alice.member, may);
        let (got, _) = bed.hello(&guest, &alice.shows(exporter)).await;
        assert_eq!(stand(got), says);
    }

    let (guest, _) = bed.stranger();
    let (got, _) = bed.hello(&guest, &link_of(&bed, &alice)).await;
    assert_eq!(stand(got), Setting::Unset);
    let (guest, _) = bed.stranger();
    let got = bed.ask(&guest, hello(Caller::Stranger), b"").await;
    assert_eq!(stand(got), Setting::Unset);
    assert_eq!(guest.client(), Some(ClientVersion::new(1, 0, 0)));
}

/// Without a map nobody knows where a shard belongs.
#[tokio::test]
async fn a_node_without_a_map_says_so() {
    let bed = Bed::new();
    bed.desk.around().map = None;
    let (guest, _) = bed.stranger();
    let got = bed.ask(&guest, hello(Caller::Stranger), b"").await;
    assert_eq!(got.status(), Status::NotReady);
    let got = bed.ask(&guest, MapGet { has: HasMap::Never }, b"").await;
    assert_eq!(got.status(), Status::NotReady);
}

/// The head that a device has seen is newer than the one here. The leader has read it, so `lagging` would send the
/// device on a search for a server that does not exist.
#[tokio::test]
async fn a_head_that_went_back_is_shown_as_it_is() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let ask = HeadGet {
        space: HERS,
        newest: Newest::Head {
            number: HeadNumber::new(9).unwrap(),
        },
    };
    let got = bed.ask(&alice, ask, b"").await.done::<HeadGetAnswer>();
    let restores = RestoreEpoch::ZERO;
    let never = HeadNow::Never { restores };
    assert_eq!((got.head, got.seen), (never, Seen::Leader));
}
