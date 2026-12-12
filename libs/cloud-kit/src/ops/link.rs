//! Links: a read-only link to one file of a drive.

use azul_storage::verbs::{OpsError, OpsErrorKind};

use crate::{account::Account, share};

pub use crate::share::Link;

/// A link to the object at `key`, readable by anyone who has the URL, until `expires_secs`
/// seconds from now. The service caps how long a link lives and says so in the link's `note`.
///
/// # Errors
///
/// `Denied` when the account's credentials are gone, `Usage` for a key the drive refuses, and
/// whatever signing the link says.
pub fn link_create(
    account: &Account,
    endpoint: &str,
    key: &str,
    expires_secs: i64,
) -> Result<Link, OpsError> {
    azul_storage::verbs::check_key_for_link(key)?;
    Ok(share::public_link(account, endpoint, key, expires_secs, crate::now())?)
}

/// The error of a link verb the service does not have.
#[must_use]
pub fn unsupported(what: &str) -> OpsError {
    OpsError::new(OpsErrorKind::Unsupported, format!("the service cannot do {what} yet"))
}

/// The links this account made. The service has no list route yet.
///
/// # Errors
///
/// Always `Unsupported` until the service has one.
pub fn link_list(_account: &Account) -> Result<Vec<Link>, OpsError> {
    Err(unsupported("listing links"))
}

/// Revokes a link. The service has no revoke route yet. A link made here ends by itself when its
/// time is over.
///
/// # Errors
///
/// Always `Unsupported` until the service has one.
pub fn link_revoke(_account: &Account, _key: &str) -> Result<(), OpsError> {
    Err(OpsError::new(
        OpsErrorKind::Unsupported,
        "the service cannot revoke a link yet; it ends when its time is over",
    ))
}
