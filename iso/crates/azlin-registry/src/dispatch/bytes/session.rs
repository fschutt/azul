//! The bytes of `session_refresh`.

use azlin_contract::DriveAccess;
use azlin_regbase::{Exporter, HardwareSignature, KeyProof, SignatureSet};

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;
use crate::rows::ProofOnConnection;
use crate::session::{
    AttestationFacts, DeviceProof, Grant, GrantFacts, RefreshCmd, RefreshOutcome, RefreshRefusal,
    RefreshSubject, SsoFacts,
};

/// The most bytes that are read as the signatures of one signer. The strongest suite needs about
/// 5 KB, and [`SignatureSet::from_bytes`] refuses every length but that of its suite.
const SIGNATURES_MOST: usize = 16 * 1024;

fields_in_bytes! { RefreshCmd {
    account, subject, new_hash, new_family, nonce, client, restores, sso, attestation,
} }

variants_in_bytes! { RefreshSubject {
    1 => Device { device, proof },
    2 => App { member, proof },
    3 => Recovering { member, way, proof },
} }

variants_in_bytes! { DeviceProof {
    1 => Token { family, hash },
    2 => Key(proof),
} }

fields_in_bytes! { ProofOnConnection { exporter, proof } }

fields_in_bytes! { KeyProof { signature, hardware } }

fields_in_bytes! { SsoFacts { provider, auth_time } }

fields_in_bytes! { AttestationFacts { policy } }

variants_in_bytes! { RefreshOutcome {
    1 => Granted(grant),
    2 => Refused(why),
} }

fields_in_bytes! { Grant { facts, generation, family_expires_at, access } }

fields_in_bytes! { GrantFacts {
    account, member, device, family, policy_epoch, issued_at, expires_at, nonce, scopes, sso, holder,
    hardware, place,
} }

variants_in_bytes! { DriveAccess {
    1 => Writable,
    2 => ReadOnly(why),
    3 => Banned,
    4 => Closed,
} }

variants_in_bytes! { RefreshRefusal {
    1 => Unauthorized,
    2 => TokenReuse,
    3 => CredentialsRevoked,
    4 => DevicePending { hold_until },
    5 => AccountLocked,
    6 => AccountBanned { until },
    7 => ClientTooOld { min },
    8 => SsoRequired,
    9 => SsoStale,
    10 => AppExpired,
    11 => AppNotActive,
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

impl Canon for SignatureSet {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<SignatureSet, CanonError> {
        SignatureSet::from_bytes(r.blob(SIGNATURES_MOST)?)
            .map_err(|_| CanonError::BadValue("SignatureSet"))
    }
}
