//! Which order an entry brings in, and whose signature stands where.
//!
//! As a rule the entry is the order, and whoever gave it has signed the entry. When a second person has to sign it too, others
//! can write into the log meanwhile. Then the device of one of the two makes an entry of its own, with the order in it as both
//! have signed it (`order_carry`, planning/architecture.md section 5.9). Example: Anna and Bob make Carol an administrator. Bob
//! signs two hours after Anna, and his laptop carries the order. The proof about Carol then has three signatures at that place:
//! the one of Bob's laptop under the entry, and those of Anna and Bob under the order.
//!
//! The entry says that somebody has put the order in at this place, so its signature is checked as well
//! ([`crate::account::Account`]). Otherwise a hacked server could keep an order that both have signed and then given up, and put
//! it in months later.
//!
//! What single entries cannot show is whether something had changed since the order was signed, for example that Bob was
//! suspended in between. The servers and every member ask that, because they have the whole log. For a guest the row under the
//! signed root says how it ended.

use azlin_regbase::CosignedBy;
use azlin_seams::{DeviceId, Stamp};
use azlin_teamlog::{DecodedEntry, Op, RawEntry, Signer, A_DAY, MAX_AHEAD};

use crate::refuse::NoProof;

/// How an order came into the log.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Comes<'a> {
    /// The entry is the order.
    ByItself,
    /// This device has put it into an entry of its own. `says` is what was signed.
    Carried {
        by: DeviceId,
        says: &'a DecodedEntry,
    },
}

/// The order of an entry, with the signatures under it.
#[derive(Clone, Debug)]
pub(crate) struct Order<'a> {
    /// It is never an `order_carry`.
    pub(crate) op: &'a Op,
    /// Who signed it first.
    pub(crate) signer: Signer,
    /// What each of them has signed.
    pub(crate) text: &'a [u8],
    /// The signature of the first one.
    pub(crate) first: &'a [u8],
    /// Those who have signed along.
    pub(crate) beside: Vec<(CosignedBy, &'a [u8])>,
    pub(crate) comes: Comes<'a>,
}

/// Finds the order of an entry. The signatures are only sorted here, and nobody has checked one.
///
/// # Errors
///
/// The entry carries an order that cannot stand in it: one of another account, or one without the signature of whoever gave it.
/// No server and no member takes such an entry.
pub(crate) fn order_of(entry: &RawEntry) -> Result<Order<'_>, NoProof> {
    let place = entry.seq;
    let beside = entry.cosigs.iter().map(|(by, set)| (*by, set.as_slice()));
    let mut beside: Vec<(CosignedBy, &[u8])> = beside.collect();
    let Op::OrderCarry { order } = &entry.op else {
        return Ok(Order {
            op: &entry.op,
            signer: entry.signer,
            text: &entry.preimage,
            first: &entry.sig,
            beside,
            comes: Comes::ByItself,
        });
    };
    let says = order.says();
    let is_of_here = says.account == entry.account && says.epoch == entry.epoch;
    let by = match entry.signer {
        Signer::Device(by) if is_of_here && says.seq <= entry.seq => by,
        Signer::Device(_)
        | Signer::DelegateKey(_)
        | Signer::PaymentsKey
        | Signer::Recovery { .. } => return Err(NoProof::DoesNotFit { place }),
    };
    // Under the entry stands the signature of the device that carries the order. So the first one stands among the others.
    let first = signs_beside(&says.signer).ok_or(NoProof::DoesNotFit { place })?;
    let at = beside.iter().position(|(by, _)| *by == first);
    let (_, first) = beside.remove(at.ok_or(NoProof::BadSignature { place })?);
    Ok(Order {
        op: &says.op,
        signer: says.signer,
        text: order.as_bytes(),
        first,
        beside,
        comes: Comes::Carried { by, says },
    })
}

/// How the first signer of a carried order stands beside the entry. `None`: a key of a service gave it. No device belongs to
/// that one, so nobody can carry its order.
pub(crate) const fn signs_beside(first: &Signer) -> Option<CosignedBy> {
    match first {
        Signer::Device(device) => Some(CosignedBy::Device { device: *device }),
        Signer::Recovery { member, way } => Some(CosignedBy::Recovery {
            member: *member,
            way: *way,
        }),
        Signer::DelegateKey(_) | Signer::PaymentsKey => None,
    }
}

/// Whether an order that was signed at `signed` was too old when the entry that carries it came. The servers take it for a day,
/// and a clock can be ten minutes fast.
///
/// The servers also refuse an order from more than ten minutes in the future, by their own clock. Here `came` can be the time
/// of the device that put the order in, and the clock of that one can be an hour slow. So nobody is refused for that here.
pub(crate) fn was_too_old(signed: Stamp, came: Stamp) -> bool {
    let end = signed.checked_add(A_DAY);
    let end = end.and_then(|end| end.checked_add(MAX_AHEAD));
    end.is_some_and(|end| end < came)
}
