//! The bytes of `session_refresh`.

use azlin_contract::DriveAccess;
use azlin_creds::OwnDevice;
use azlin_regbase::{Exporter, HardwareSignature, KeyProof};

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;
use crate::rows::ProofOnConnection;
use crate::session::{
    AttestationFacts, Grant, GrantFacts, Reaches, RefreshCmd, RefreshOutcome, RefreshRefusal,
    RefreshSubject, SsoFacts,
};

fields_in_bytes! { RefreshCmd {
    account, subject, nonce, client, restores, sso, attestation,
} }

variants_in_bytes! { RefreshSubject {
    1 => Device { device, proof, last, attempt },
    2 => App { member, proof },
    3 => Recovering { member, way, proof },
} }

fields_in_bytes! { ProofOnConnection { exporter, proof } }

fields_in_bytes! { KeyProof { signature, hardware } }

fields_in_bytes! { SsoFacts { provider, auth_time } }

fields_in_bytes! { AttestationFacts { policy } }

variants_in_bytes! { RefreshOutcome {
    1 => Granted(grant),
    2 => Refused(why),
    3 => NotTheNewest { attempt },
} }

fields_in_bytes! { Grant { facts, own, access } }

fields_in_bytes! { OwnDevice { device, last_seen, twice_on } }

fields_in_bytes! { GrantFacts {
    account, member, device, policy_epoch, issued_at, expires_at, nonce, reaches, sso, holder, hardware,
    place,
} }

variants_in_bytes! { Reaches {
    1 => AllOfThePerson,
    2 => Apps(apps),
    3 => Recovering,
} }

variants_in_bytes! { DriveAccess {
    1 => Writable,
    2 => ReadOnly(why),
    3 => Banned,
    4 => Closed,
} }

variants_in_bytes! { RefreshRefusal {
    1 => Unauthorized,
    2 => CredentialsRevoked,
    3 => DevicePending { hold_until },
    4 => AccountLocked,
    5 => AccountBanned { until },
    6 => ClientTooOld { min },
    7 => SsoRequired,
    8 => SsoStale,
    9 => AppExpired,
    10 => AppNotActive,
} }

impl Canon for Exporter {
    fn put(&self, w: &mut Writer) {
        w.raw(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<Exporter, CanonError> {
        Ok(Exporter::from_bytes(r.array::<{ Exporter::LEN }>()?))
    }
}

impl Canon for HardwareSignature {
    fn put(&self, w: &mut Writer) {
        w.raw(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<HardwareSignature, CanonError> {
        let bytes = r.array::<{ HardwareSignature::LEN }>()?;
        Ok(HardwareSignature::from_bytes(bytes))
    }
}
