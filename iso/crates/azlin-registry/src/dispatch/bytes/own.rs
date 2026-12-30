//! The bytes of the orders that no person sends: payments, the operator, the keys of the group and
//! the regular work.

use azlin_creds::Certificate;

use crate::account::{
    AccountOutcome, AccountRefusal, AccountReply, AccountSweep, AccountWrite, EntitlementPut,
    InvitationSweep, KeyRevocationCmd, KeyRevocationOutcome, KeyRevocationReply, OperatorRowCmd,
};
use crate::canon::{Canon, Reader, Writer};
use crate::devices;
use crate::error::CanonError;
use crate::keys::{KeyCmd, KeyOutcome, KeyRefusal, KeySweep};
use crate::session;

/// The most bytes that are read as a certificate: a public key, the signatures of the identity key
/// and a few numbers. The strongest suite needs about 8 KB.
const CERTIFICATE_MOST: usize = 32 * 1024;

// ---- the account --------------------------------------------------------------------------------

fields_in_bytes! { EntitlementPut { account, signed } }

fields_in_bytes! { OperatorRowCmd { signed } }

fields_in_bytes! { KeyRevocationCmd { signed } }

variants_in_bytes! { AccountOutcome {
    1 => Done(reply),
    2 => Stale { current },
    3 => Refused(why),
} }

fields_in_bytes! { AccountReply { account, write, state, holds } }

variants_in_bytes! { AccountWrite {
    1 => Created,
    2 => Updated,
    3 => Unchanged,
} }

variants_in_bytes! { AccountRefusal {
    1 => BadEntitlement,
    2 => KeyRevoked,
    3 => WrongAccount,
    4 => IssuedInTheFuture,
    5 => EntitlementConflict,
    6 => BadOperatorRow,
    7 => GraceTooLong,
    8 => BanInThePast,
    9 => NoSuchAccount,
    10 => NoSuchKey,
    11 => NotDeleting,
    12 => NotLocked,
    13 => AccountBanned,
    14 => KindGoesDown,
    15 => InvitationUsed,
    16 => InvitationOver,
} }

variants_in_bytes! { KeyRevocationOutcome {
    1 => Done(reply),
    2 => Refused(why),
} }

fields_in_bytes! { KeyRevocationReply { key, write } }

// ---- the keys of the group ----------------------------------------------------------------------

variants_in_bytes! { KeyCmd {
    1 => InstallIdentity { epoch, public, proof, sealed, seen },
    2 => StageCredential { cert, sealed, seen },
    3 => ProbeOk { epoch, proof },
    4 => ProbeFailed { epoch, why },
    5 => Activate { epoch },
    6 => Reseal { kind, epoch, voter, blob },
    7 => Retire { epoch },
    8 => Revoke { kind, epoch, reason },
} }

variants_in_bytes! { KeyOutcome {
    1 => Done,
    2 => Stale,
    3 => Refused(why),
} }

variants_in_bytes! { KeyRefusal {
    1 => WrongGroup,
    2 => NoVoters,
    3 => SealSet,
    4 => BlobTooBig,
    5 => IdentityNotInMap,
    6 => BadCertificate,
    7 => EpochOrder,
    8 => KeyReused,
    9 => AlreadyStaged,
    10 => NotProbed,
    11 => ProbeFailed,
    12 => BadProbe,
    13 => OutsideWindow,
    14 => StillValid,
    15 => NotInThatState,
    16 => NoSuchEpoch,
} }

/// Its own form, with a length in front. One that has none (a time after the year 9999) is an empty
/// text, which does not read.
impl Canon for Certificate {
    fn put(&self, w: &mut Writer) {
        match self.encode() {
            Ok(bytes) => w.blob(&bytes),
            Err(_) => w.blob(&[]),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Certificate, CanonError> {
        let bad = CanonError::BadValue("Certificate");
        let bytes = r.blob(CERTIFICATE_MOST)?;
        let cert = Certificate::decode(bytes).map_err(|_| bad)?;
        match cert.encode() {
            Ok(again) if again == bytes => Ok(cert),
            Ok(_) | Err(_) => Err(bad),
        }
    }
}

// ---- what the regular work did ------------------------------------------------------------------

fields_in_bytes! { AccountSweep { stepped, purge_due } }

impl Canon for InvitationSweep {
    fn put(&self, w: &mut Writer) {
        let InvitationSweep { gone, more } = self;
        w.count(*gone);
        more.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<InvitationSweep, CanonError> {
        Ok(InvitationSweep {
            gone: r.count()?,
            more: bool::get(r)?,
        })
    }
}

fields_in_bytes! { KeySweep { retired } }

impl Canon for devices::SweepReport {
    fn put(&self, w: &mut Writer) {
        let devices::SweepReport {
            activated,
            expired,
            pruned,
            more,
        } = self;
        w.count(*activated);
        w.count(*expired);
        w.count(*pruned);
        more.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<devices::SweepReport, CanonError> {
        Ok(devices::SweepReport {
            activated: r.count()?,
            expired: r.count()?,
            pruned: r.count()?,
            more: bool::get(r)?,
        })
    }
}

impl Canon for session::SweepReport {
    fn put(&self, w: &mut Writer) {
        let session::SweepReport {
            examined,
            never_opened,
            idle,
            more,
        } = self;
        w.count(*examined);
        w.count(*never_opened);
        w.count(*idle);
        more.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<session::SweepReport, CanonError> {
        Ok(session::SweepReport {
            examined: r.count()?,
            never_opened: r.count()?,
            idle: r.count()?,
            more: bool::get(r)?,
        })
    }
}
