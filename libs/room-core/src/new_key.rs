//! Whether a device makes a new key for everybody although it has one for the members of now ([`NewKey`]).

/// How long a room waits per member before a device answers a broken key with a new one, ms. A key goes to everybody within half a
/// second or so: in a room of 100 a handful make one, not all of them.
const PAUSE_PER_MEMBER_MS: u64 = 60;

/// How long a device goes on with the key it has when the service takes no more new ones, ms.
const REFUSED_PAUSE_MS: u64 = 60_000;

/// The wish for a new key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub(crate) enum NewKey {
    #[default]
    NotAsked,
    /// At once: somebody was let in, or the service has no record of the key.
    Now,
    /// This device's copy of a key of the epoch `bad` does not open. Everybody it concerns waits until `from_ms` (`None`: the wait has
    /// not begun) for a newer key of somebody else.
    UnlessNewer { bad: u64, from_ms: Option<u64> },
}

/// What is to be done about a [`NewKey`] now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) enum Due {
    Make,
    NotYet,
}

impl NewKey {
    /// A message came under a key of the epoch `bad` whose copy does not open.
    pub(crate) const fn after_a_broken_copy(self, bad: u64) -> Self {
        match self {
            Self::NotAsked => Self::UnlessNewer { bad, from_ms: None },
            Self::Now => Self::Now,
            Self::UnlessNewer { bad: before, from_ms } => Self::UnlessNewer { bad: if bad > before { bad } else { before }, from_ms },
        }
    }

    /// The service takes no more keys for now. With a key at hand (`has_one`) this device writes with that one meanwhile.
    pub(crate) const fn after_too_many(self, has_one: bool, now_ms: u64) -> Self {
        match self {
            Self::UnlessNewer { bad, from_ms: _ } if has_one => Self::UnlessNewer { bad, from_ms: Some(now_ms + REFUSED_PAUSE_MS) },
            Self::NotAsked | Self::Now | Self::UnlessNewer { .. } => self,
        }
    }

    /// Looks at the wish at `now_ms`. `newest`: the epoch of the newest key this device can use for the members of now.
    pub(crate) fn look(&mut self, device: &str, members: usize, newest: Option<u64>, now_ms: u64) -> Due {
        match *self {
            Self::NotAsked => Due::NotYet,
            Self::Now => Due::Make,
            Self::UnlessNewer { bad, .. } if newest.is_some_and(|epoch| epoch > bad) => {
                *self = Self::NotAsked;
                Due::NotYet
            }
            Self::UnlessNewer { bad, from_ms } => {
                let from = from_ms.unwrap_or_else(|| now_ms + pause_ms(device, bad, members));
                *self = Self::UnlessNewer { bad, from_ms: Some(from) };
                if now_ms >= from {
                    Due::Make
                } else {
                    Due::NotYet
                }
            }
        }
    }
}

/// How long `device` waits for somebody else's key: another time for each device and each epoch.
fn pause_ms(device: &str, bad: u64, members: usize) -> u64 {
    // FNV-1a: it only has to spread the devices, whoever chooses his id chooses his place in the queue
    let mixed = device.bytes().chain(bad.to_le_bytes()).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    (mixed >> 16) % (PAUSE_PER_MEMBER_MS * members.max(1) as u64)
}

#[cfg(test)]
#[path = "new_key_test.rs"]
mod new_key_test;
