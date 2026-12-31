//! The two signed logs and the wrapped keys.

use azlin_seams::{ChainSeq, Epoch, Hash48};
use azlin_wire::{ids::Voucher, question::Ask, question::Question, values::*, verbs::*};

use super::{
    account, device, envelope, group, key, list, member, papers, passkey, place, request,
    signature_set, signatures, space, time, Rows, NOW,
};

pub fn team_entry() -> TeamEntry {
    TeamEntry {
        entry: TeamEntryBytes::new(vec![0x61, 0x62]).unwrap(),
        signatures: signatures(),
        cosigners: list(vec![]),
        passkeys: list(vec![passkey()]),
        names: Setting::Is(SealedNames::new(vec![0x33]).unwrap()),
    }
}

/// The same entry, signed by somebody else too.
fn with(by: CosignedBy) -> TeamEntry {
    TeamEntry {
        cosigners: list(vec![Cosigner {
            by,
            signatures: signature_set(),
        }]),
        ..team_entry()
    }
}

pub fn space_entry() -> SpaceEntry {
    SpaceEntry {
        entry: SpaceEntryBytes::new(vec![0x63, 0x64]).unwrap(),
        signatures: signatures(),
        cosigners: list(vec![]),
        passkeys: list(vec![]),
    }
}

pub fn wrapped(kind: WrapKind, of: KeyOf) -> WrappedKey {
    WrappedKey {
        kind,
        epoch: Epoch::new(3).unwrap(),
        recipient: key(),
        of,
        envelope: envelope(),
    }
}

pub fn added() -> EntryAdded {
    EntryAdded {
        seq: ChainSeq::new(9),
        hash: Hash48::from_bytes([0x17; 48]),
        time: time(NOW),
        again: Again::Now,
    }
}

/// An entry for the list of a space that brings nothing with it.
pub fn space_change() -> SpaceChange {
    SpaceChange {
        entry: space_entry(),
        keys: list(vec![]),
        ends: Setting::Unset,
        guests: Setting::Unset,
    }
}

/// A question that adds an entry to the list of a space, with its body and its answer.
pub(super) fn adding<Q: Ask<Answer = EntryAdded>>(rows: &mut Rows, question: Q, body: &SpaceChange)
where
    Question: From<Q>,
{
    rows.ask(question);
    rows.add(Q::VERB.name(), "body", body);
    rows.answer::<Q>("", &added());
}

pub(super) fn rows(rows: &mut Rows) {
    team(rows);
    spaces(rows);
    keys(rows);
}

fn team(rows: &mut Rows) {
    rows.ask(TeamLogAppend {
        adding: Adding::Member,
    });
    rows.ask_too(
        " of somebody who was invited",
        TeamLogAppend {
            adding: Adding::Invited {
                account: account(),
                member: member(),
            },
        },
    );
    rows.ask_too(
        " for a new account",
        TeamLogAppend {
            adding: Adding::First {
                account: account(),
                voucher: Setting::Is(Voucher::from_bytes([0x24; 32])),
            },
        },
    );
    let mut body = |what: &str, by| {
        rows.add(
            "team_log_append",
            what,
            &TeamChange {
                entries: list(vec![with(by)]),
                keys: list(vec![wrapped(
                    WrapKind::GroupKey,
                    KeyOf::Group { group: group() },
                )]),
                note: Setting::Is(SealedNote::new(vec![0x2a]).unwrap()),
            },
        );
    };
    body("body", CosignedBy::Device { device: device() });
    body(
        "body of a way back",
        CosignedBy::Recovery {
            member: member(),
            way: Way::Contacts,
        },
    );
    rows.answer::<TeamLogAppend>("", &added());

    rows.ask(TeamLogGet {
        from: ChainSeq::new(0),
        most: EntryCount::new(256).unwrap(),
        reading: Reading::Member,
    });
    rows.answer::<TeamLogGet>(
        "",
        &TeamLogGetAnswer {
            head: papers::team_head(),
            rows: azlin_wire::values::Rows::new(1).unwrap(),
            rest: Rest::More,
        },
    );
    rows.add(
        "team_log_get",
        "document of the answer",
        &TeamRow {
            seq: ChainSeq::new(0),
            time: time(NOW),
            entry: team_entry(),
        },
    );
}

/// Carol's company, and how far the author of the new key had read its team log.
pub(super) fn guest_places() -> GuestPlaces {
    GuestPlaces {
        places: list(vec![GuestPlace {
            account: account(),
            place: place(4),
        }]),
    }
}

fn spaces(rows: &mut Rows) {
    let of = KeyOf::Space { space: space() };
    adding(
        rows,
        SpaceCreate { space: space() },
        &SpaceChange {
            keys: list(vec![wrapped(WrapKind::SpaceKey, of)]),
            ..space_change()
        },
    );
    adding(
        rows,
        SpaceKeyRotate { space: space() },
        &SpaceChange {
            keys: list(vec![
                wrapped(WrapKind::SpaceKey, of),
                wrapped(WrapKind::Older, of),
            ]),
            ends: Setting::Is(papers::signed_ends()),
            guests: Setting::Is(guest_places()),
            ..space_change()
        },
    );
    adding(rows, SpaceHistorySet { space: space() }, &space_change());
    adding(rows, GrantSet { space: space() }, &space_change());
    adding(rows, GrantRevoke { space: space() }, &space_change());

    rows.ask(SpaceChainGet {
        space: space(),
        from: ChainSeq::new(8),
        most: EntryCount::new(1).unwrap(),
    });
    rows.answer::<SpaceChainGet>("", &part());
    rows.add(
        "space_chain_get",
        "document of the answer",
        &SpaceRow {
            seq: ChainSeq::new(8),
            time: time(NOW),
            entry: space_entry(),
        },
    );
}

pub fn part() -> SpaceChainGetAnswer {
    SpaceChainGetAnswer {
        head: papers::space_head(),
        rows: azlin_wire::values::Rows::new(1).unwrap(),
        rest: Rest::More,
    }
}

fn keys(rows: &mut Rows) {
    rows.ask(SpaceKeyGet {
        of: KeysOf::Group { group: group() },
        from: Epoch::new(2).unwrap(),
        after: Setting::Is(WrapPlace {
            epoch: Epoch::new(3).unwrap(),
            kind: WrapKind::GroupKey,
            recipient: key(),
        }),
    });
    rows.answer::<SpaceKeyGet>("", &SpaceKeyGetAnswer { rest: Rest::End });
    rows.add(
        "space_key_get",
        "body of the answer",
        &WrappedKeys {
            keys: list(vec![
                wrapped(WrapKind::MemberKey, KeyOf::Member { member: member() }),
                wrapped(WrapKind::Names, KeyOf::Names),
            ]),
        },
    );
    rows.ask_too(
        " for those who have no wrap",
        SpaceKeyGet {
            of: KeysOf::Missing {
                of: KeyOf::Space { space: space() },
            },
            from: Epoch::new(3).unwrap(),
            after: Setting::Unset,
        },
    );
    rows.add(
        "space_key_get",
        "body with those who have no wrap",
        &MissingWraps {
            wraps: list(vec![MissingWrap {
                kind: WrapKind::GroupKey,
                recipient: key(),
            }]),
        },
    );
    rows.ask_too(
        " for the key of a file request",
        SpaceKeyGet {
            of: KeysOf::Request {
                space: space(),
                request: request(),
            },
            from: Epoch::FIRST,
            after: Setting::Unset,
        },
    );
    rows.add(
        "space_key_get",
        "body with the proof of a file request",
        &papers::right_proof(),
    );

    rows.ask(KeysAdd {});
    rows.add(
        "keys_add",
        "body",
        &NewWraps {
            keys: list(vec![wrapped(
                WrapKind::GroupKey,
                KeyOf::Group { group: group() },
            )]),
            damaged: list(vec![WrapAt {
                of: KeyOf::Member { member: member() },
                place: WrapPlace {
                    epoch: Epoch::new(3).unwrap(),
                    kind: WrapKind::MemberKey,
                    recipient: key(),
                },
            }]),
        },
    );
    rows.answer::<KeysAdd>("", &KeysAddAnswer {});
    rows.add(
        "keys_add",
        "body of the answer",
        &WrapsAdded {
            outcomes: list(vec![
                WrapAdded::Stored,
                WrapAdded::AlreadyThere,
                WrapAdded::NotNewest,
                WrapAdded::NoClaim,
                WrapAdded::KeyDue,
                WrapAdded::Unsound {
                    why: WhyUnsound::Context,
                },
            ]),
            damaged: list(CalledDamaged::ALL.to_vec()),
        },
    );
}
