//! What has to stand on the outside of a wrapped key.
//!
//! A server cannot open a wrap. But each wrap says on its outside whose key is in it, with which number and which id ([`Ctx`]), and its
//! signature covers that. The team log names the same key with the same id. Example: Anna's laptop makes key 2 and seals it for her phone.
//! Somebody on the way puts the wrap of key 1 in its place, which the laptop has signed too. It says "key 1", so it is refused. Without this
//! the phone would have nothing that opens key 2.

use azlin_keys::strong::hierarchy::group_ctx;
use azlin_keys::strong::names::names_ctx;
use azlin_keys::strong::person::{PersonKey, WrapName};
use azlin_keys::strong::{Ctx, StrongPublic};
use azlin_keys::Epoch;
use azlin_regbase::DeviceId;
use azlin_teamlog::{Op, RawEntry, Signer, TeamState};
use azlin_wire::verbs::{KeyOf, WrapKind, WrappedKey};
use azul_crypto::kem::KemPublic;

/// The device that has sealed the wraps of a change: the one that signed it. When somebody comes back, his paper has signed, and a paper seals
/// nothing. There it is the new laptop that comes with the change. `None`: a program signed it, or the payments service, and neither has the
/// key of a person or a group.
///
/// When an entry carries an order that was signed before, it is the device that signed the order. The wraps were made with it.
#[must_use]
pub fn who_seals(entries: &[RawEntry]) -> Option<DeviceId> {
    match entries.first()?.order_in_it().signer {
        Signer::Device(device) => Some(device),
        Signer::Recovery { .. } => entries
            .iter()
            .find_map(|entry| match entry.order_in_it().op {
                Op::DeviceAdd { device, .. } => Some(*device),
                _ => None,
            }),
        Signer::DelegateKey(_) | Signer::PaymentsKey => None,
    }
}

/// What has to stand on the outside of a wrap, by the key that the log names. `None`: the log names none with this number.
///
/// The key of the names in the log has one id for the life of the account, and the first entry says it. Example: whoever has Anna's stolen
/// phone draws a key of his own and seals it to Bob as "the key of the names". It has another id, so it does not lie in the place of the
/// right one.
#[must_use]
pub fn context(team: &TeamState, wrap: &WrappedKey) -> Option<Ctx> {
    let (epoch, to) = (wrap.epoch, wrap.recipient);
    match wrap.of {
        KeyOf::Member { member } => {
            let name = match wrap.kind {
                WrapKind::MemberKey | WrapKind::Recovery | WrapKind::Escrow => {
                    WrapName::Key { epoch, to }
                }
                WrapKind::Older => WrapName::Older { epoch, to },
                WrapKind::GroupKey | WrapKind::SpaceKey | WrapKind::Names => return None,
            };
            let named = team
                .keys_of(&member)
                .iter()
                .find(|key| key.epoch == epoch)?;
            let key = PersonKey {
                epoch,
                keys: StrongPublic::from_bytes(&named.keys.columns().to_bytes()).ok()?,
            };
            Some(key.ctx(&member, &name))
        }
        KeyOf::Group { group } if wrap.kind == WrapKind::GroupKey => {
            let named = team.group_key(&group).filter(|key| key.epoch == epoch)?;
            let public = KemPublic {
                suite: named.public.suite(),
                bytes: named.public.keys().to_vec(),
            };
            Some(group_ctx(&group, epoch, &public))
        }
        KeyOf::Names if wrap.kind == WrapKind::Names && epoch == Epoch::FIRST => {
            Some(names_ctx(&team.account(), &team.names_key()?))
        }
        KeyOf::Group { .. } | KeyOf::Names | KeyOf::Space { .. } => None,
    }
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod tests;
