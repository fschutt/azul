use std::collections::BTreeSet;

use azlin_chain::{
    verify_record, ChainRefusal, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreRows,
    RestoreTrust, VerifiedRestore,
};
use azlin_keys::{strong::recovery::WayForm, strong::KeyBundle, SeededEntropy};
use azlin_seams::{AccountKind, MemberId, MemberKind, RestoreEpoch, Stamp};
use azlin_teamlog::{invite_hash, AppSpec, InviteSecret, Op, Refusal, Role, Signer, TeamState};

use super::{sign_all, LogEnd, NoEntry, Signed, Spot};
use crate::{
    enroll::{own_keys::public_of, NewAccount, OwnDevice},
    new_keys::names::{EntryNames, Name},
};

const NOW: Stamp = Stamp::from_secs(1_830_000_000);

fn drawn(seed: u64) -> SeededEntropy {
    SeededEntropy::from_u64(seed)
}

/// The names with which somebody opens an account. Her device has none here.
fn called(person: &str) -> EntryNames {
    EntryNames::Person {
        name: Name::new(person).unwrap(),
        mail: None,
        device: None,
    }
}

/// Anna's account, opened on her phone, and an app that she has invited. `joins` is the entry with which it comes in.
struct Invited {
    anna: NewAccount,
    log: TeamState,
    /// The first device of the app.
    first: OwnDevice,
    joins: Op,
}

fn invited() -> Invited {
    let anna =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), NOW, &mut drawn(1)).unwrap();
    let opens = anna.first_change(WayForm::ForTests, &mut drawn(2)).unwrap();
    let empty = TeamState::empty(anna.account());
    let opened = Signed::tried(
        &empty,
        LogEnd::JustNow,
        opens.entries.as_slice().to_vec(),
        NOW,
    )
    .unwrap();

    let member = MemberId::from_bytes([7; 16]);
    let secret = InviteSecret([8; 32]);
    let invitation = Op::MemberInvite {
        member,
        kind: MemberKind::App,
        role: Role::Member,
        invite_hash: invite_hash(&secret),
        groups: BTreeSet::new(),
        app: Some(AppSpec {
            scopes: BTreeSet::new(),
            expires_at: None,
        }),
    };
    let phone = anna.first_device();
    let by = (Signer::Device(phone.id()), &phone.signing_key().unwrap());
    let asked = Signed::behind(&opened.after, by, NOW, vec![invitation], &mut drawn(3)).unwrap();

    let first = OwnDevice::draw(&mut drawn(4)).unwrap();
    let joins = Op::MemberJoin {
        member,
        device: first.id(),
        member_keys: public_of(&KeyBundle::generate(&mut drawn(5)).unwrap()).unwrap(),
        device_keys: first.public().clone(),
        secret,
    };
    Invited {
        anna,
        log: asked.after,
        first,
        joins,
    }
}

/// What the rules say when this device signs beside the app, under this id.
fn beside(at: &Invited, named: &OwnDevice, signs: &OwnDevice) -> Result<Signed, NoEntry> {
    let first = &at.first;
    Signed::with_another(
        &at.log,
        (Signer::Device(first.id()), &first.signing_key().unwrap()),
        (named.id(), &signs.signing_key().unwrap()),
        NOW,
        at.joins.clone(),
        &mut drawn(6),
    )
}

fn why(refused: Result<Signed, NoEntry>) -> Option<Refusal> {
    match refused {
        Err(NoEntry::Refused(why)) => Some(why),
        Ok(_) | Err(_) => None,
    }
}

#[test]
fn the_device_that_invited_somebody_signs_beside_him() {
    let at = invited();
    let phone = at.anna.first_device();
    let signed = beside(&at, phone, phone).unwrap();
    assert!(signed.after.device(&at.first.id()).is_some());
}

/// Nothing of this leaves the computer: there is no `Signed`, and only that is sent.
#[test]
fn a_join_without_the_signature_of_a_known_device_is_refused_here() {
    let at = invited();
    let first = &at.first;
    let key = first.signing_key().unwrap();
    let by = (Signer::Device(first.id()), &key);
    let alone = sign_all(
        Spot::after(&at.log).unwrap(),
        by,
        NOW,
        vec![at.joins.clone()],
        &mut drawn(6),
    );
    let alone = Signed::tried(&at.log, LogEnd::JustNow, alone.unwrap(), NOW);
    assert_eq!(why(alone), Some(Refusal::InviteInvalid));

    let stranger = OwnDevice::draw(&mut drawn(9)).unwrap();
    assert_eq!(
        why(beside(&at, &stranger, &stranger)),
        Some(Refusal::SignerUnknown)
    );
    // The id of the phone, and a signature that the phone did not make.
    let phone = at.anna.first_device();
    assert_eq!(
        why(beside(&at, phone, &stranger)),
        Some(Refusal::BadSignature)
    );
}

/// The log has gone on since a device signed, and it does not know the device any more. Whoever sends the order hears that it is made again, and not
/// only that a signature counts for nothing.
#[test]
fn an_order_behind_an_older_end_is_late_whoever_signed_it() {
    let at = invited();
    let phone = at.anna.first_device();
    let later = beside(&at, phone, phone).unwrap().after;
    let gone = OwnDevice::draw(&mut drawn(9)).unwrap();
    let key = gone.signing_key().unwrap();
    let signed = sign_all(
        Spot::after(&at.log).unwrap(),
        (Signer::Device(gone.id()), &key),
        NOW,
        vec![at.joins.clone()],
        &mut drawn(10),
    );
    let signed = signed.unwrap();
    let tried = |log: &TeamState| Signed::tried(log, LogEnd::JustNow, signed.clone(), NOW);
    assert_eq!(why(tried(&at.log)), Some(Refusal::SignerUnknown));
    assert!(matches!(
        why(tried(&later)),
        Some(Refusal::Chain(ChainRefusal::Gap { .. }))
    ));
}

/// Nobody checks here who has signed a restore. That is tested where the records are read.
struct AnySignature;

impl RestoreTrust for AnySignature {
    fn check(&self, _: &RestoreRecord) -> Result<(), RestoreRefusal> {
        Ok(())
    }
}

/// The storage came back from a copy that has no account yet.
fn restore(number: RestoreEpoch) -> VerifiedRestore {
    let rows = RestoreRows::new([]).unwrap();
    let notice = RestoreNotice {
        record: rows.record(number, NOW).unwrap(),
        rows: Vec::new(),
    };
    verify_record(&notice, &AnySignature).unwrap()
}

/// The storage was set back to a copy in March, and Anna opens her account in April. Both of her entries name this restore, and the servers would
/// take neither of them without.
#[test]
fn an_account_that_is_opened_after_a_restore_names_it() {
    let anna =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), NOW, &mut drawn(1)).unwrap();
    let march = RestoreEpoch::new(9);
    let never = TeamState::empty(anna.account());
    let mut set_back = never.clone();
    set_back.raise_floor(&restore(march)).unwrap();
    let opens = |storage: &TeamState, after| {
        let change = anna.first_change_at(NOW, after, WayForm::ForTests, &mut drawn(2));
        let entries = change.unwrap().entries.into_vec();
        Signed::tried(storage, LogEnd::JustNow, entries, NOW)
    };
    let opened = opens(&set_back, march).unwrap().after;
    assert_eq!(opened.tip().epoch(), march);
    assert!(opened.device(&anna.first_device().id()).is_some());
    assert!(matches!(
        why(opens(&set_back, RestoreEpoch::ZERO)),
        Some(Refusal::Chain(ChainRefusal::BelowRestoreEpoch { .. }))
    ));
    // A restore that the storage has not had is no better.
    assert!(matches!(
        why(opens(&never, march)),
        Some(Refusal::EpochNotAnnounced { .. })
    ));
}
