//! Whether something can be sealed to the keys that an entry names (planning/architecture.md section 5.5).
//!
//! The rows check the length of such a key. Here it is checked that it is a key at all. Example: a thief has
//! Anna's phone and lets a tablet in whose key is no point of the curve. Anna's laptop could then make no next
//! key for her any more, because it has to be sealed to every device of hers, the tablet included.

use azlin_regbase::SealPublic;
use azul_crypto::kem::KemPublic;

use super::*;
use crate::devices::PublicKeys;

/// Every key for sealing in this order is one.
pub(super) fn can_be_sealed_to(op: &Op) -> Result<(), Refusal> {
    match op {
        Op::Genesis {
            member_keys,
            device_keys,
            ..
        }
        | Op::MemberJoin {
            member_keys,
            device_keys,
            ..
        } => {
            of_a_bundle(member_keys)?;
            of_a_bundle(device_keys)
        }
        Op::DeviceAdd { keys, .. } => of_a_bundle(keys),
        Op::MemberRekey { keys, .. } => of_a_bundle(&keys.keys),
        Op::GroupRekey { keys, .. } => of_a_row(&keys.public),
        Op::RecoverySet { ways, .. } => ways.values().try_for_each(|way| of_a_row(&way.seal)),
        Op::EscrowSet { escrow_pub, .. } => of_a_row(escrow_pub),
        Op::AuditKeySet { audit_pub } => of_a_row(audit_pub),
        Op::DeviceRemove { .. }
        | Op::MemberInvite { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::PolicySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::DeviceRefuse { .. }
        | Op::PasskeysSet { .. }
        | Op::Stop { .. }
        | Op::AccountDelete => Ok(()),
        Op::OrderCarry { order } => can_be_sealed_to(&order.says().op),
    }
}

fn of_a_bundle(keys: &PublicKeys) -> Result<(), Refusal> {
    let columns = keys.columns();
    valid(KemPublic {
        suite: columns.suite(),
        bytes: columns.kem_pub().to_vec(),
    })
}

fn of_a_row(key: &SealPublic) -> Result<(), Refusal> {
    valid(KemPublic {
        suite: key.suite(),
        bytes: key.keys().to_vec(),
    })
}

fn valid(key: KemPublic) -> Result<(), Refusal> {
    key.validate()
        .map_err(|_| args("nothing can be sealed to one of these keys"))
}
