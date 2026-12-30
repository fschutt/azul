//! A person as `azlin_keys::strong::person` needs her: her newest key, the devices that count, and all her ways back.
//!
//! That module has the rules about the envelopes of a person's key: who must get the newest one, and which old ones may go. A device
//! that makes a change asks it, and so does the server that takes the change. Both get the person from here, so they never disagree
//! about who belongs to her.
//!
//! *Example.* Anna's phone makes a new key while a new paper of hers waits for its time. If the phone left the waiting paper out, that
//! paper would open nothing on the day on which it begins to count. The phone and the server both read the waiting set here.

use azlin_keys::strong::person::{Person, PersonDevice, PersonKey};
use azlin_keys::strong::recovery::{SetNumber, StandingWays, WayPublic, WaySet};
use azlin_keys::strong::{StrongError, StrongPublic};
use azlin_regbase::Way;
use azlin_seams::{Epoch, MemberId, Stamp};
use azul_crypto::kem::KemPublic;

use crate::devices::PublicKeys;
use crate::member_keys::WaysStand;
use crate::ops::WayKeys;
use crate::state::TeamState;

/// Why somebody has no keys that count.
///
/// Implements planning/architecture.md section 5.5.
///
/// Caller: `TeamState::person_now`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoPersonKeys {
    /// He is not in the team, or has no key yet: the invitation is still open.
    #[error("nobody in the team with a key")]
    NotIn,
    /// He has no way back that counts. An app never has one.
    #[error("no way back is set")]
    NoWayBack,
    /// A public key in the log cannot be used, or the sets of ways contradict each other.
    #[error("the keys in the team log cannot be used: {0}")]
    Unusable(StrongError),
}

impl From<StrongError> for NoPersonKeys {
    fn from(why: StrongError) -> NoPersonKeys {
        NoPersonKeys::Unusable(why)
    }
}

/// The two public keys of a person or a device.
fn strong(keys: &PublicKeys) -> Result<StrongPublic, StrongError> {
    StrongPublic::from_bytes(&keys.columns().to_bytes())
}

/// A set of ways as a `recovery_set` names it.
fn set<'a>(
    number: Epoch,
    ways: impl IntoIterator<Item = (&'a Way, &'a WayKeys)>,
) -> Result<WaySet, StrongError> {
    let ways = ways
        .into_iter()
        .map(|(way, keys)| {
            let suite = keys.seal.suite().0.to_be_bytes();
            let bytes = [suite.as_slice(), keys.seal.keys(), keys.sign.keys()].concat();
            let public = StrongPublic::from_bytes(&bytes)?;
            Ok(WayPublic {
                way: *way,
                sign: public.verify,
                seal: public.kem,
            })
        })
        .collect::<Result<Vec<WayPublic>, StrongError>>()?;
    WaySet::new(SetNumber(number.get()), ways)
}

impl TeamState {
    /// The person with everything that a new key of hers is sealed to at `now`. A device that still waits is not among her devices. The
    /// recovery key of the company is there for a managed person only.
    ///
    /// # Errors
    ///
    /// See [`NoPersonKeys`].
    ///
    /// Implements planning/architecture.md section 5.5.
    ///
    /// Caller: the server that takes a change of her key or of her ways back (TEAMLOG-APPLY), and the device that makes one
    /// (ENROLL-WIRE, KEYS-IN).
    pub fn person_now(&self, member: &MemberId, now: Stamp) -> Result<Person, NoPersonKeys> {
        let found = self.member(member).ok_or(NoPersonKeys::NotIn)?;
        let keys = found.keys.as_ref().ok_or(NoPersonKeys::NotIn)?;
        let devices = self
            .devices_of(member)
            .filter(|device| device.state.is_active_at(now))
            .map(|device| {
                Ok(PersonDevice {
                    device: device.id,
                    kem: strong(&device.keys)?.kem,
                })
            })
            .collect::<Result<Vec<PersonDevice>, StrongError>>()?;
        let counts = found.recovery.as_ref().ok_or(NoPersonKeys::NoWayBack)?;
        let mut waiting = Vec::new();
        for ways in self.ways_of(member) {
            match ways.stands {
                WaysStand::Counts => {}
                WaysStand::Waits(_) => waiting.push(set(ways.number, ways.ways)?),
            }
        }
        Ok(Person {
            member: *member,
            key: PersonKey {
                epoch: found.key_epoch,
                keys: strong(keys)?,
            },
            devices,
            ways: StandingWays::new(set(counts.number, &counts.ways)?, waiting)?,
            company: self
                .escrow_pub()
                .filter(|_| found.managed)
                .map(|company| KemPublic {
                    suite: company.suite(),
                    bytes: company.keys().to_vec(),
                }),
        })
    }
}
