//! Accounts on Azlin servers ([`crate::space_mail`] of a build with the encryption), in a build that has none: their drives are always
//! encrypted, so this build opens none of them and says why.

use std::sync::Arc;

use azul_storage::{keyring::KeyringStore, Drive, DriveError};

use crate::{
    store::{DriveFolder, MailStore},
    sync::{Progress, SyncError, SyncReport},
};

const NO_ENCRYPTION: &str = "this build of AzMail has no encryption, so it opens no account on Azlin servers";

#[derive(Clone)]
pub(crate) struct Place;

impl Place {
    pub(crate) fn of(_root: &DriveFolder, _account_id: &str, _keyring: Arc<dyn KeyringStore>) -> Place {
        Place
    }
}

#[derive(Clone, Default)]
pub(crate) struct Mailboxes;

impl Mailboxes {
    pub(crate) fn files(&self, _place: &Place) -> Result<Arc<dyn Drive>, DriveError> {
        Err(DriveError::Denied {
            message: String::from(NO_ENCRYPTION),
        })
    }
}

pub(crate) fn sync(
    _mailboxes: &Mailboxes,
    _place: &Place,
    _store: &MailStore,
    _now: i64,
    _progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    Err(SyncError::Auth(String::from(NO_ENCRYPTION)))
}

/// The code of a device that comes into an account. This build makes none.
pub(crate) enum Coming {}

#[derive(Clone)]
pub(crate) enum Begun {
    #[allow(dead_code, reason = "a build without the encryption is in no account")]
    In,
    #[allow(dead_code, reason = "a build without the encryption shows no code")]
    Shown(Arc<Coming>),
}

pub(crate) fn begin(_mailboxes: &Mailboxes, _place: &Place) -> Result<Begun, String> {
    Err(String::from(NO_ENCRYPTION))
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "no line is read in a build without the encryption")]
pub(crate) enum NotConnected {
    NotTheLine,
    NotLetIn,
    Other(String),
}

pub(crate) fn hears(coming: &Coming, _line: &str) -> Result<(), NotConnected> {
    match *coming {}
}

pub(crate) fn shown(coming: &Coming) -> (&str, &str) {
    match *coming {}
}
