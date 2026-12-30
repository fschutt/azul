//! What a storage tries that somebody has broken into. It signs any head, and it has no key of a device.

mod common;

use azlin_chain::{CredentialKey, DocumentVerifier, GroupsOfMap, Signed};
use azlin_guest_proof::testkit::{
    answer, device, invitation, member, neighbours, Company, Servers,
};
use azlin_guest_proof::{Account, Head, Keys, NoProof, WhoIsWrong};
use azlin_known::{Read, Why};
use azlin_regbase::{document_verifier, MetaGroupId, Place};
use azlin_seams::{AccountId, ChainSeq, Hash48, MemberKind, RestoreEpoch};
use azlin_spaces::{Belongs, Moment, OtherTeam};
use azlin_teamlog::rows::{DeviceRow, MemberRow, NoRow, Row, RowId, TeamRows};
use azlin_teamlog::{entry_hash, DecodedEntry, DeviceState, MemberState, Op, Role, Signer};
use azlin_wire::values::{List, Setting, Signatures};
use azlin_wire::verbs::{MemberProof, TeamEntry, WhoIs};

use common::*;

/// Carol (3) and Dave (4) work at the company. Neither of them is an administrator.
fn company() -> Company {
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs
}

fn entries_of(company: &Company) -> Vec<TeamEntry> {
    company.entries().cloned().collect()
}

fn first_devices(numbers: &[u8]) -> Vec<RowId> {
    let each = numbers.iter().flat_map(|n| {
        let (member, device) = (member(*n), device(*n));
        [RowId::Member(member), RowId::Device(device)]
    });
    each.collect()
}

/// The row of the first device of member `of`, or of another number.
fn device_row(company: &Company, n: u8, of: u8) -> Row {
    Row::Device(DeviceRow {
        id: device(n),
        member: member(of),
        key: company.signer(&device(n)).id(),
        state: DeviceState::Active,
        hold: None,
        taken_out: None,
        out_from: None,
    })
}

fn member_row(n: u8, since: ChainSeq) -> Row {
    Row::Member(MemberRow {
        id: member(n),
        kind: MemberKind::Person,
        role: Role::Member,
        role_from: since,
        state: MemberState::Active,
        ends: None,
        out_from: None,
        out_at: None,
        away: Vec::new(),
        key: None,
    })
}

/// What a phone says that has seen this account for the first time in this answer.
fn refused(
    company: &Company,
    who: &WhoIs,
    rows: Vec<Row>,
    entries: Vec<TeamEntry>,
    ids: &[RowId],
    place: Place,
) -> NoProof {
    let servers = Servers::default();
    let tree = TeamRows::of(rows).expect("a tree");
    let proof = answer(entries, &tree, ids);
    let mut says = company.head_with(tree.root());
    says.place = place;
    let mut phone = Phone::of(&servers, company);
    let taken = phone.takes(who, &servers.sign(says), &proof, company.now());
    // Whatever it was, nobody is known now.
    let at = Moment {
        place: place.seq,
        time: company.now(),
        now: company.now(),
    };
    for n in [3, 4, 9] {
        let stood = phone.knows.device(&device(n), &member(n), &at);
        assert_eq!(stood, Read::NotKnown(Why::NoAnswer));
    }
    taken.expect_err("it is a lie")
}

/// The place behind the last entry, for one more.
fn next(company: &Company) -> ChainSeq {
    company.place().seq.next().expect("a short log")
}

/// An entry behind the end of the log that claims to be from device `by`, signed with the key of `key`.
fn one_more(company: &Company, by: u8, key: u8, op: Op) -> (TeamEntry, Place) {
    let last = company.place();
    let entry = DecodedEntry {
        account: company.account(),
        seq: next(company),
        prev: last.hash,
        at: company.now(),
        epoch: last.restores,
        signer: Signer::Device(device(by)),
        op,
        names: None,
    };
    let signed = company.signed(&entry, &device(key), &[]);
    let place = Place {
        seq: next(company),
        hash: entry_hash(signed.entry.as_bytes()),
        restores: last.restores,
    };
    (signed, place)
}

/// The servers put a device of their own into the tree, for Carol. No entry has let it in.
#[test]
fn a_device_that_only_the_server_made_is_refused() {
    let theirs = company();
    let rows = || {
        let mut rows = theirs.each_row();
        rows.push(device_row(&theirs, 9, 3));
        rows
    };
    let mut ids = first_devices(&[1, 3]);
    ids.push(RowId::Device(device(9)));
    let who = whose(9);
    let why = refused(
        &theirs,
        &who,
        rows(),
        entries_of(&theirs),
        &ids,
        theirs.place(),
    );
    assert_eq!(why, NoProof::NobodyBroughtInDevice(device(9)));
    assert_eq!(why.who_is_wrong(), WhoIsWrong::TheStorage);

    // They write the entry as well. They do not have Carol's key, so they sign with their own.
    let mut entries = entries_of(&theirs);
    let (forged, place) = one_more(&theirs, 3, 9, theirs.device_add(3, 9));
    entries.push(forged);
    let why = refused(&theirs, &who, rows(), entries, &ids, place);
    assert_eq!(why, NoProof::BadSignature { place: place.seq });

    // Dave helps them. His key is right, and he may not let in a device for Carol.
    let mut entries = entries_of(&theirs);
    let (signed, place) = one_more(&theirs, 4, 4, theirs.device_add(3, 9));
    entries.push(signed);
    ids.extend(first_devices(&[4]));
    let why = refused(&theirs, &who, rows(), entries, &ids, place);
    assert_eq!(why, NoProof::NoRight { place: place.seq });
}

/// The same with a person.
#[test]
fn a_member_that_only_the_server_made_is_refused() {
    let theirs = company();
    let rows = || {
        let mut rows = theirs.each_row();
        rows.push(member_row(9, next(&theirs)));
        rows.push(device_row(&theirs, 9, 9));
        rows
    };
    let ids = first_devices(&[1, 9]);
    let why = refused(
        &theirs,
        &who(9),
        rows(),
        entries_of(&theirs),
        &ids,
        theirs.place(),
    );
    assert_eq!(why, NoProof::NobodyBroughtInMember(member(9)));

    // Dave invites the ninth member, and only an administrator may do that.
    let mut entries = entries_of(&theirs);
    let invites = invitation(9, Role::Member, [].into());
    let (signed, place) = one_more(&theirs, 4, 4, invites);
    entries.push(signed);
    let ids = first_devices(&[1, 4, 9]);
    let why = refused(&theirs, &who(9), rows(), entries, &ids, place);
    assert_eq!(why, NoProof::NoRight { place: place.seq });

    // An administrator has invited him, and he has not come yet. The servers say that he has.
    let mut entries = entries_of(&theirs);
    let invites = invitation(9, Role::Member, [].into());
    let (signed, place) = one_more(&theirs, 1, 1, invites);
    entries.push(signed);
    let mut rows = theirs.each_row();
    rows.push(member_row(9, place.seq));
    let ids = [first_devices(&[1]), vec![RowId::Member(member(9))]].concat();
    let why = refused(&theirs, &who(9), rows, entries, &ids, place);
    assert_eq!(why, NoProof::NobodyBroughtInMember(member(9)));
}

/// A row that says another key than the one that was let in.
#[test]
fn a_device_with_another_key_is_refused() {
    let theirs = company();
    let other_key = theirs.signer(&device(9)).id();
    let rows = theirs.each_row().into_iter().map(|row| match row {
        Row::Device(mut row) if row.id == device(3) => {
            row.key = other_key;
            Row::Device(row)
        }
        other => other,
    });
    let ids = first_devices(&[1, 3]);
    let why = refused(
        &theirs,
        &whose(3),
        rows.collect(),
        entries_of(&theirs),
        &ids,
        theirs.place(),
    );
    assert_eq!(why, NoProof::AnotherDevice(device(3)));
}

/// The invitation names the first entry of the account. The servers show an account of their own, with its own
/// owner, under the number that was asked for.
#[test]
fn another_genesis_than_the_invited_one_is_refused() {
    let servers = Servers::default();
    let theirs = company();
    let (head, proof) = theirs.answers(&servers, &whose(3));
    let signatures = document_verifier();
    let keys = Keys {
        documents: servers.documents(),
        signatures: &signatures,
    };
    let mut named = Account::new(theirs.account(), Hash48::from_bytes([9; 48]));
    let taken = named.take(&whose(3), &head, &proof, Head::Kept, &keys);
    let came = theirs.first_entry();
    assert_eq!(taken, Err(NoProof::AnotherAccount { came }));

    // A whole proof out of another account. Its head is signed, too, by the same servers.
    let other = {
        let mut other = Company::new(7);
        other.lets_in(1, 3, Role::Member, &[]);
        other
    };
    let (other_head, other_proof) = other.answers(&servers, &whose(3));
    let mut phone = Phone::of(&servers, &theirs);
    let taken = phone.takes(&whose(3), &other_head, &other_proof, theirs.now());
    assert_eq!(taken, Err(NoProof::OtherAccount));
    let tree = other.settled().rows().expect("a tree");
    let relabelled = servers.sign(theirs.head_with(tree.root()));
    let taken = phone.takes(&whose(3), &relabelled, &other_proof, theirs.now());
    let came = other.first_entry();
    assert_eq!(taken, Err(NoProof::AnotherAccount { came }));
}

/// Somebody else has signed the head, once under his own name and once under that of the servers. For the first one the phone looks whether the
/// group has a new key, and the second one is a lie.
#[test]
fn a_head_that_the_servers_did_not_sign_is_refused() {
    let servers = Servers::default();
    let theirs = company();
    let (right, proof) = theirs.answers(&servers, &whose(3));
    let unknown = theirs.head(&Servers::new(1));
    let mut phone = Phone::of(&servers, &theirs);
    let taken = phone.takes(&whose(3), &unknown, &proof, theirs.now());
    assert_eq!(taken, Err(NoProof::KeyNotKnown));
    assert_eq!(NoProof::KeyNotKnown.who_is_wrong(), WhoIsWrong::AskAgain);

    let signatures = unknown.signatures().to_vec();
    let forged = Signed::new(*unknown.told(), right.signer(), signatures).expect("a head");
    let taken = phone.takes(&whose(3), &forged, &proof, theirs.now());
    assert_eq!(taken, Err(NoProof::HeadNotSigned));
    assert_eq!(
        NoProof::HeadNotSigned.who_is_wrong(),
        WhoIsWrong::TheStorage
    );
}

/// Carol is a guest in a folder of another storage, and her map does not name its metadata group yet. That is no lie, and no yes either.
#[test]
fn a_head_of_a_group_that_is_not_known_waits_for_the_map() {
    struct NoMap;
    impl GroupsOfMap for NoMap {
        fn group_of(&self, _: &AccountId) -> Option<MetaGroupId> {
            None
        }

        fn keys_of(&self, _: MetaGroupId) -> &[CredentialKey] {
            &[]
        }
    }
    let theirs = company();
    let (head, proof) = theirs.answers(&Servers::default(), &whose(3));
    let signatures = document_verifier();
    let documents = DocumentVerifier {
        groups: &NoMap,
        signatures: &signatures,
    };
    let keys = Keys {
        documents,
        signatures: &signatures,
    };
    let mut knows = Account::new(theirs.account(), theirs.first_entry());
    let before = format!("{knows:?}");
    let taken = knows.take(&whose(3), &head, &proof, Head::Kept, &keys);
    assert_eq!(taken, Err(NoProof::KeyNotKnown));
    assert_eq!(format!("{knows:?}"), before);
}

/// The servers sign two heads of one second with two teams.
#[test]
fn a_wrong_root_is_a_signed_lie() {
    let servers = Servers::default();
    let theirs = company();
    let mut phone = Phone::of(&servers, &theirs);
    phone.asks(&theirs, &whose(3)).expect("a right answer");
    let rows = theirs.each_row().into_iter();
    let without_dave = rows.filter(|row| row.id() != RowId::Member(member(4)));
    let tree = TeamRows::of(without_dave).expect("a tree");
    let head = servers.sign(theirs.head_with(tree.root()));
    let proof = MemberProof {
        neighbours: Setting::Is(neighbours(&tree, &RowId::Member(member(4)))),
        ..answer(Vec::new(), &tree, &first_devices(&[1]))
    };
    let taken = phone.takes(&who(4), &head, &proof, theirs.now());
    let Err(NoProof::Lie(lie)) = taken else {
        panic!("{taken:?}");
    };
    assert_eq!(lie.came, head);
    assert_eq!(lie.known, theirs.head(&servers));
}

/// Somebody asks about Carol, and the storage answers about Dave. Or it leaves out the row of the one who let
/// Carol in, or the entry with which she came. That is no "no".
#[test]
fn a_row_that_is_not_shown_is_not_known() {
    let servers = Servers::default();
    let theirs = company();
    let mut phone = Phone::of(&servers, &theirs);
    let (head, about_dave) = theirs.answers(&servers, &whose(4));
    let taken = phone.takes(&whose(3), &head, &about_dave, theirs.now());
    assert_eq!(taken, Err(NoProof::NotAsked));

    let tree = theirs.settled().rows().expect("a tree");
    let without_the_owner = answer(entries_of(&theirs), &tree, &first_devices(&[3]));
    let taken = phone.takes(&whose(3), &head, &without_the_owner, theirs.now());
    assert!(
        matches!(taken, Err(NoProof::SignerNotShown { .. })),
        "{taken:?}"
    );
    let why = taken.expect_err("just looked");
    assert_eq!(why.who_is_wrong(), WhoIsWrong::AskAgain);

    let mut entries = entries_of(&theirs);
    entries.remove(2);
    let without_the_join = answer(entries, &tree, &first_devices(&[1, 3]));
    let taken = phone.takes(&whose(3), &head, &without_the_join, theirs.now());
    assert!(taken.is_err());
    let belongs = phone.knows.member(&member(3));
    assert_eq!(belongs, Read::NotKnown(Why::NoAnswer));
    assert!(phone.knows.head().is_none());
}

/// The account has no such device. Two rows beside each other show it, and two others do not.
#[test]
fn only_the_two_rows_beside_it_show_that_somebody_is_not_there() {
    let servers = Servers::default();
    let theirs = company();
    let mut phone = Phone::of(&servers, &theirs);
    phone.asks(&theirs, &whose(9)).expect("a right answer");
    let at = Moment {
        place: theirs.place().seq,
        time: theirs.now(),
        now: theirs.now(),
    };
    let stood = phone.knows.device(&device(9), &member(9), &at);
    assert_eq!(stood, Read::NotThere);

    // The neighbours of device 9 are not those of device 3, which is there.
    let (head, about_nine) = theirs.answers(&servers, &whose(9));
    let mut other = Phone::of(&servers, &theirs);
    let taken = other.takes(&whose(3), &head, &about_nine, theirs.now());
    assert_eq!(taken, Err(NoProof::Row(NoRow::NotBeside)));
}

/// Carol is known here, and in the next tree she has no row at all. A row is never taken away.
#[test]
fn somebody_who_has_no_row_any_more_is_a_lie() {
    let servers = Servers::default();
    let mut theirs = company();
    let mut phone = Phone::of(&servers, &theirs);
    phone.asks(&theirs, &whose(3)).expect("a right answer");
    theirs.lets_in(1, 5, Role::Member, &[]);
    let id = RowId::Device(device(3));
    let rows = theirs.each_row().into_iter().filter(|row| row.id() != id);
    let tree = TeamRows::of(rows).expect("a tree");
    let proof = MemberProof {
        neighbours: Setting::Is(neighbours(&tree, &id)),
        ..answer(Vec::new(), &tree, &first_devices(&[1]))
    };
    let head = servers.sign(theirs.head_with(tree.root()));
    let taken = phone.takes(&whose(3), &head, &proof, theirs.now());
    assert_eq!(taken, Err(NoProof::RowIsGone));
}

/// One byte of a signature is another one, an entry comes a second time, or one comes from behind the head.
#[test]
fn entries_that_were_changed_are_refused() {
    let servers = Servers::default();
    let theirs = company();
    let (head, proof) = theirs.answers(&servers, &whose(3));
    let sent = proof.entries.as_slice().to_vec();
    let with = |entries: Vec<TeamEntry>| MemberProof {
        entries: List::new(entries).expect("few"),
        ..proof.clone()
    };
    let says = |proof: MemberProof| {
        let mut phone = Phone::of(&servers, &theirs);
        phone.takes(&whose(3), &head, &proof, theirs.now())
    };
    assert_eq!(says(with(sent.clone())), Ok(()));

    let mut changed = sent.clone();
    let mut bytes = changed[1].signatures.as_bytes().to_vec();
    *bytes.last_mut().expect("a signature") ^= 1;
    changed[1].signatures = Signatures::new(bytes).expect("as long as before");
    let refused = says(with(changed));
    assert!(
        matches!(refused, Err(NoProof::BadSignature { .. })),
        "{refused:?}"
    );

    let mut twice = sent.clone();
    twice.push(sent[1].clone());
    let refused = says(with(twice));
    assert!(
        matches!(refused, Err(NoProof::OutOfOrder { .. })),
        "{refused:?}"
    );

    // The head of the first entry, and entries from after it.
    let first = Company::new(2);
    let early = servers.sign(first.head_with(head.told().state));
    let mut phone = Phone::of(&servers, &theirs);
    let refused = phone.takes(&whose(3), &early, &proof, first.now());
    assert!(
        matches!(refused, Err(NoProof::OutOfOrder { .. })),
        "{refused:?}"
    );
}

/// Something signed names an entry of this log that is not the one the storage shows.
#[test]
fn two_histories_of_a_log_are_noticed() {
    let servers = Servers::default();
    let theirs = company();
    let mut phone = Phone::of(&servers, &theirs);
    phone.knows.must_reach(Place {
        seq: theirs.place().seq,
        hash: Hash48::from_bytes([9; 48]),
        restores: RestoreEpoch::new(0),
    });
    let taken = phone.asks(&theirs, &whose(3));
    let place = theirs.place().seq;
    assert_eq!(taken, Err(NoProof::TwoHistories { place }));
}

/// After an answer that was refused the phone knows what it knew before.
#[test]
fn a_refused_answer_leaves_all_as_it_was() {
    let servers = Servers::default();
    let theirs = company();
    let mut phone = Phone::of(&servers, &theirs);
    phone.asks(&theirs, &whose(3)).expect("a right answer");
    let before = format!("{:?}", phone.knows);
    let mut rows = theirs.each_row();
    rows.push(device_row(&theirs, 9, 3));
    let tree = TeamRows::of(rows).expect("a tree");
    let mut later = theirs.clone();
    later.waits(60);
    let ids = [first_devices(&[1, 3]), vec![RowId::Device(device(9))]].concat();
    let proof = answer(entries_of(&theirs), &tree, &ids);
    let head = servers.sign(later.head_with(tree.root()));
    let taken = phone.takes(&whose(9), &head, &proof, later.now());
    assert_eq!(taken, Err(NoProof::NobodyBroughtInDevice(device(9))));
    assert_eq!(format!("{:?}", phone.knows), before);
    assert_eq!(phone.knows.member(&member(3)), Read::Known(Belongs::Yes));
}
