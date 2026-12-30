//! Whether the operator signed the record of a restore. He does it with the key that signs the map.

use azlin_chain::{RestoreRecord, RestoreRefusal, RestoreSig, RestoreTrust};
use azlin_proto::placement::names::MapKeyId;
use azlin_proto::placement::sign::MapTrust;
use azlin_seams::{Hash48, VerifyError};

/// The keys that sign the map at a moment.
pub struct MapKeys {
    keys: MapTrust,
    now: i64,
}

impl MapKeys {
    /// `now`: seconds since 1970.
    #[must_use]
    pub const fn new(keys: MapTrust, now: i64) -> MapKeys {
        MapKeys { keys, now }
    }

    /// The names of those that count now.
    pub fn names(&self) -> Vec<Hash48> {
        let count = |gen| self.keys.accepts(gen, self.now);
        let pins = self.keys.trusted().iter().filter(|pin| count(pin.gen));
        pins.map(|pin| Hash48::from_bytes(*pin.key.map_key_id().bytes()))
            .collect()
    }

    fn signed(&self, record: &RestoreRecord, by: &RestoreSig) -> Result<(), RestoreRefusal> {
        let key = MapKeyId::from_bytes(*by.key.as_bytes());
        let bytes = record.signed_bytes();
        let checked = self.keys.check_restore(&key, &bytes, &by.sig, self.now);
        checked.map_err(|why| {
            log::warn!(target: "azlin::restore", "somebody brought the record of a restore that does not count: {why}");
            RestoreRefusal::BadSignature(VerifyError::BadSignature)
        })
    }
}

/// Every signature has to count, and not only one of them. A record keeps its signatures, and each device takes the first one that it can check.
impl RestoreTrust for MapKeys {
    fn check(&self, record: &RestoreRecord) -> Result<(), RestoreRefusal> {
        if record.signatures.is_empty() {
            return Err(RestoreRefusal::Unsigned);
        }
        let mut signatures = record.signatures.iter();
        signatures.try_for_each(|by| self.signed(record, by))
    }
}
