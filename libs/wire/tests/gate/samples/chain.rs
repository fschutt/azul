//! The two signed logs and the wrapped keys.

use azlin_regbase::SignerId;
use azlin_seams::{ChainSeq, Epoch, Hash48, RestoreEpoch};
use azlin_wire::{ids::HeadNumber, question::Ask, question::Question, values::*, verbs::*};

use super::{device, envelope, group, head_hash, key, list, signatures, space, time, Rows, NOW};

fn cosigner() -> Cosigner {
    Cosigner {
        device: device(),
        signatures: signatures(),
    }
}

fn team_entry() -> TeamEntry {
    TeamEntry {
        entry: TeamEntryBytes::new(vec![0x61, 0x62]).unwrap(),
        signatures: signatures(),
        cosigners: list(vec![cosigner()]),
        passkeys: list(vec![PasskeyProof {
            device: device(),
            client_data: PasskeyDocument::new(vec![0x7b, 0x7d]).unwrap(),
            authenticator_data: PasskeyDocument::new(vec![0x31]).unwrap(),
            signature: PasskeySignature::new(vec![0x32]).unwrap(),
        }]),
        names: Setting::Is(SealedNames::new(vec![0x33]).unwrap()),
    }
}

fn space_entry() -> SpaceEntry {
    SpaceEntry {
        entry: SpaceEntryBytes::new(vec![0x63, 0x64]).unwrap(),
        signatures: signatures(),
        cosigners: list(vec![]),
    }
}

fn wrapped(kind: WrapKind) -> WrappedKey {
    WrappedKey {
        kind,
        epoch: Epoch::new(3).unwrap(),
        recipient: key(),
        envelope: envelope(),
    }
}

/// A verb that adds an entry, with its answer.
fn adding<Q: Ask<Answer = EntryAdded>>(rows: &mut Rows, question: Q)
where
    Question: From<Q>,
{
    rows.ask(question);
    rows.answer::<Q>(
        "",
        &EntryAdded {
            seq: ChainSeq::new(9),
            hash: Hash48::from_bytes([0x17; 48]),
            time: time(NOW),
        },
    );
}

pub fn part() -> EntriesAnswer {
    EntriesAnswer {
        head: SignedHead {
            seq: ChainSeq::new(9),
            hash: Hash48::from_bytes([0x17; 48]),
            restores: RestoreEpoch::new(1),
            signed: time(NOW),
            signer: SignerId::from_bytes([0x18; 48]),
            signatures: signatures(),
        },
        rows: azlin_wire::values::Rows::new(1).unwrap(),
        rest: Rest::More,
    }
}

pub(super) fn rows(rows: &mut Rows) {
    adding(rows, TeamLogAppend {});
    rows.add(
        "team_log_append",
        "body",
        &TeamChange {
            entry: team_entry(),
            keys: list(vec![wrapped(WrapKind::GroupKey)]),
        },
    );
    rows.ask(TeamLogGet {
        from: ChainSeq::new(0),
        most: EntryCount::new(256).unwrap(),
    });
    rows.answer::<TeamLogGet>("", &part());
    rows.add(
        "team_log_get",
        "document of the answer",
        &TeamRow {
            seq: ChainSeq::new(0),
            time: time(NOW),
            entry: team_entry(),
        },
    );

    adding(rows, SpaceCreate { space: space() });
    rows.add(
        "space_create",
        "body",
        &SpaceChange {
            entry: space_entry(),
            keys: list(vec![wrapped(WrapKind::SpaceKey), wrapped(WrapKind::Older)]),
        },
    );
    adding(
        rows,
        SpaceKeyRotate {
            space: space(),
            last: Expected::Head {
                number: HeadNumber::new(6).unwrap(),
                hash: head_hash(),
            },
        },
    );
    adding(rows, SpaceHistorySet { space: space() });
    adding(rows, GrantSet { space: space() });
    adding(rows, GrantRevoke { space: space() });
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

    rows.ask(SpaceKeyGet {
        of: KeysOf::Group { group: group() },
        from: Epoch::new(2).unwrap(),
    });
    rows.answer::<SpaceKeyGet>(
        "",
        &SpaceKeyGetAnswer {
            newest: Epoch::new(3).unwrap(),
            rest: Rest::End,
        },
    );
    rows.add(
        "space_key_get",
        "body of the answer",
        &WrappedKeys {
            keys: list(vec![wrapped(WrapKind::GroupKey)]),
        },
    );
}
