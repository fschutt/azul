//! `SyncClient`: the connection to an account, its members and its spaces.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azlin_space_kit::{Host, LinkDesk, Service, ServiceFolder, SharedLink, Visitor};
use azul_core::json::OptionI64;
use azul_css::{corety::OptionString, AzString, StringVec};

use crate::{
    backend::{self, check_space_name},
    convert::strings,
    handles::{StorageSharedLink, StorageSpace, SyncClient},
    limits,
    seams::Seams,
    types::{StorageAccountDevice, StorageAccountDeviceVec, StorageAccountInfo, StorageInvitation, StorageInvitationVec, SyncError, SyncErrorKind},
};

pub(crate) struct ClientInner {
    pub(crate) seams: Seams,
    pub(crate) service: Service,
    /// The folder that stands in for the service.
    root: PathBuf,
}

/// The folder a `folder:` service names.
fn folder_of(service: &str) -> Option<PathBuf> {
    service.strip_prefix("folder:").filter(|p| !p.is_empty()).map(PathBuf::from)
}

fn string(text: &str) -> AzString {
    AzString::from(text.to_string())
}

/// An error of a call on an account. A device that was removed has to join again: `SignInAgain`.
pub(crate) fn of_service(service: &Service, error: azul_storage::DriveError) -> SyncError {
    let denied = matches!(error, azul_storage::DriveError::Denied { .. });
    let mut out = SyncError::from(error);
    if denied && service.info().is_ok_and(|info| !info.active && !info.locked_down) {
        out.kind = SyncErrorKind::SignInAgain;
    }
    out
}

impl SyncClient {
    /// The folder `service` stands for, or the error of a service this build cannot reach.
    fn root_of(seams: &Seams, service: &str, login: &str) -> Result<PathBuf, SyncError> {
        limits::text("the service", service, limits::LOGIN_BYTES_MAX)?;
        limits::text("the login", login, limits::LOGIN_BYTES_MAX)?;
        if service.trim().is_empty() || login.trim().is_empty() {
            return Err(SyncError::new(
                SyncErrorKind::InvalidConfig,
                "a service and a login are needed",
            ));
        }
        folder_of(service).or_else(|| seams.service_folder.clone()).ok_or_else(|| {
            SyncError::new(
                SyncErrorKind::Unsupported,
                format!("this build cannot reach {service} yet: the sign-in is not wired in"),
            )
        })
    }

    /// Connects to `service` with `login`, with the host's `seams`.
    ///
    /// A service is a host name, or `folder:<path>` for a folder that stands in for it. On a service
    /// without an account the first connection makes one, with `login` as the name of its first
    /// member. Another device joins with a code (`join_with`), and connects with any login from then on: its keys tell who it is.
    ///
    /// # Errors
    ///
    /// `LimitExceeded` for a text over its cap, `InvalidConfig` for an empty service or login,
    /// `Unsupported` for a service this build cannot reach, `Locked` for an account this device has
    /// not joined, `Corrupt` for a service that shows an older state than this device has seen.
    pub fn connect_with(seams: Seams, service: &str, login: &str) -> Result<SyncClient, SyncError> {
        let root = SyncClient::root_of(&seams, service, login)?;
        let host = backend::folder_host(&seams, &root)?;
        let service = Service::connect(host, login)?;
        Ok(SyncClient::wrap(ClientInner { seams, service, root }))
    }

    /// Joins an account with the code another device made with `invite` or `invite_member`.
    ///
    /// # Errors
    ///
    /// As `connect_with`; `InvalidConfig` for a code that is not a join code, `Denied` for one that
    /// was used or has expired.
    pub fn join_with(seams: Seams, service: &str, join_code: &str) -> Result<SyncClient, SyncError> {
        limits::text("the join code", join_code, limits::LOGIN_BYTES_MAX)?;
        if !Service::is_join_code(join_code) {
            return Err(SyncError::new(SyncErrorKind::InvalidConfig, "this is not a join code"));
        }
        let root = SyncClient::root_of(&seams, service, "join")?;
        let host: Host = backend::folder_host(&seams, &root)?;
        let service = Service::join(host, join_code)?;
        Ok(SyncClient::wrap(ClientInner { seams, service, root }))
    }

    fn parts(&self) -> Result<&ClientInner, SyncError> {
        self.inner().ok_or_else(|| SyncError::empty_handle("client"))
    }

    fn space(&self, name: &AzString, create: bool) -> Result<StorageSpace, SyncError> {
        let inner = self.parts()?;
        check_space_name(name.as_str())?;
        backend::refuse_plain_space(&inner.root, name.as_str())?;
        let space = inner.service.space(name.as_str(), create).map_err(|e| of_service(&inner.service, e))?;
        Ok(StorageSpace::of_kit(Arc::new(space), inner.service.clone(), inner.seams.clone()))
    }

    /// Opens the space `name`.
    ///
    /// # Errors
    ///
    /// `NotFound` when there is no such space for this member, `InvalidName` for a name that is not
    /// one word.
    pub fn open_space(&self, name: AzString) -> Result<StorageSpace, SyncError> {
        self.space(&name, false)
    }

    /// Makes the space `name`, or opens it when it exists.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a name that is not one word, `Denied` for a member that is no owner of the
    /// account, and what the service says.
    pub fn create_space(&self, name: AzString) -> Result<StorageSpace, SyncError> {
        self.space(&name, true)
    }

    /// The names of the spaces this member has a role in.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn list_spaces(&self) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        inner.service.space_names().map(strings).map_err(|e| of_service(&inner.service, e))
    }

    /// A code that lets one more device of this member join. It works once, for seven days. A code that
    /// nobody uses in that time costs every space of the member a new key.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn invite(&self) -> Result<AzString, SyncError> {
        let inner = self.parts()?;
        inner.service.invite_device().map(|code| string(&code)).map_err(|e| of_service(&inner.service, e))
    }

    /// A code for a new member of the account, called `name`. The member sees a space when it has a
    /// role in it (`StorageSpace.grant`).
    ///
    /// # Errors
    ///
    /// `Conflict` for a name that is taken, `Denied` for a member that is no owner.
    pub fn invite_member(&self, name: AzString) -> Result<AzString, SyncError> {
        let inner = self.parts()?;
        inner.service.invite_member(name.as_str()).map(|code| string(&code)).map_err(|e| of_service(&inner.service, e))
    }

    /// Takes the member called `name` out of the account: its devices are refused, its links and join codes
    /// end, and every space it could read gets a new key.
    ///
    /// Before that it takes in what the member and its links have sent, and looks that somebody who stays has
    /// the key of every space. `at_once` leaves that out: nothing comes before the removal.
    ///
    /// The answer names the spaces that wait for their new key, because this member does not manage them
    /// or has no key of them. Nobody writes there until one of their managers has opened the space. Call it
    /// again for the same name to go on after an error, or to ask what still waits.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that never was a member, `Denied` for a member that is no owner. `Denied` too
    /// when nobody who stays has the key of some spaces, or files wait where this member cannot take them
    /// in: the message names the spaces, and nothing was done.
    pub fn remove_member(&self, name: AzString, at_once: bool) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        inner.service.remove_member(name.as_str(), at_once).map(strings).map_err(|e| of_service(&inner.service, e))
    }

    /// The devices of the account, the oldest first.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn devices(&self) -> Result<StorageAccountDeviceVec, SyncError> {
        let inner = self.parts()?;
        let devices = inner.service.devices().map_err(|e| of_service(&inner.service, e))?;
        Ok(devices
            .into_iter()
            .map(|d| StorageAccountDevice {
                id: AzString::from(d.id),
                member: AzString::from(d.member),
                joined: i64::try_from(d.joined).unwrap_or(i64::MAX),
                this_device: d.own,
            })
            .collect::<Vec<_>>()
            .into())
    }

    /// Takes one device out of the account, by its id (`StorageAccountDevice.id`): it is refused, the join
    /// codes it made end, and every space it could read gets a new key. Answers and refuses as
    /// `remove_member`. An owner removes any device, a member its own. A device that takes itself out changes
    /// no key: a device of an owner does it when it connects, and a manager when it opens a space.
    ///
    /// Say `at_once` for a stolen device. Without it the links that take files and that this member made on
    /// the device go on, as they should for a computer that is replaced. Whoever has a stolen one could have
    /// made some, and would go on sending files through them.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no device, `Denied` for a device this member may not remove and for the
    /// only device of a member, who could not come back.
    pub fn remove_device(&self, id: AzString, at_once: bool) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        limits::text("the id of the device", id.as_str(), limits::PATH_BYTES_MAX)?;
        inner.service.remove_device(id.as_str(), at_once).map(strings).map_err(|e| of_service(&inner.service, e))
    }

    /// The join codes that nobody has used and that can still be used.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn invitations(&self) -> Result<StorageInvitationVec, SyncError> {
        let inner = self.parts()?;
        let open = inner.service.invitations().map_err(|e| of_service(&inner.service, e))?;
        Ok(open
            .into_iter()
            .map(|i| StorageInvitation {
                id: AzString::from(i.id),
                member: AzString::from(i.member),
                created_by: AzString::from(i.by),
                created: i64::try_from(i.made).unwrap_or(i64::MAX),
                expires: i64::try_from(i.until).unwrap_or(i64::MAX),
            })
            .collect::<Vec<_>>()
            .into())
    }

    /// Takes the join code with the id `id` (`StorageInvitation.id`) back: nobody joins with it any more,
    /// and the spaces whose keys it carries get new ones. Answers as `remove_member`.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no invitation, `Conflict` for one that was used or is over.
    pub fn withdraw_invitation(&self, id: AzString) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        limits::text("the id of the invitation", id.as_str(), limits::PATH_BYTES_MAX)?;
        inner.service.withdraw(id.as_str()).map(strings).map_err(|e| of_service(&inner.service, e))
    }

    /// What the account says of itself.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn info(&self) -> Result<StorageAccountInfo, SyncError> {
        let inner = self.parts()?;
        let info = inner.service.info()?;
        Ok(StorageAccountInfo {
            drive_id: AzString::from(info.account),
            name: AzString::from(inner.root.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())),
            tier: string("folder"),
            bytes_used: 0,
            bytes_quota: 0,
            member: AzString::from(info.member),
            locked_down: info.locked_down,
        })
    }

    /// A new recovery code: the one thing that cancels a lockdown. It is shown once and kept nowhere, and
    /// it counts only after `confirm_recovery_code`: ask the user to write it down and to type it.
    ///
    /// # Errors
    ///
    /// Without random bytes.
    pub fn create_recovery_code(&self) -> Result<AzString, SyncError> {
        self.parts()?;
        Ok(Service::new_recovery_code().map(|code| string(&code))?)
    }

    /// Makes `code` the recovery code of the account. `old_code` is the code the account has, to replace
    /// it: then every space gets a new key, which the old code does not open. The answer names the spaces
    /// the code does not open yet, because this device has no key of them. Call it again with the same
    /// code to go on after an error, or to ask what is left.
    ///
    /// # Errors
    ///
    /// `Conflict` when the account has another code and `old_code` is none, `Denied` for a wrong one and for
    /// a member that is no owner, `InvalidConfig` for a text that is no recovery code.
    pub fn confirm_recovery_code(&self, code: AzString, old_code: OptionString) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        limits::text("the recovery code", code.as_str(), limits::LOGIN_BYTES_MAX)?;
        let old = match &old_code {
            OptionString::Some(code) => {
                limits::text("the recovery code", code.as_str(), limits::LOGIN_BYTES_MAX)?;
                Some(code.as_str())
            }
            OptionString::None => None,
        };
        inner.service.set_recovery_code(code.as_str(), old).map(strings).map_err(|e| of_service(&inner.service, e))
    }

    /// Locks the account down: every device but this one is refused until the lockdown is
    /// cancelled with the recovery code, every open join code ends, and every space this member manages
    /// gets a new key. The answer names the other spaces: nobody writes there during the lockdown. Call it
    /// again on the same device to go on after an error.
    ///
    /// # Errors
    ///
    /// `Denied` for an account without a recovery code and for a member that is no owner.
    pub fn lockdown(&self) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        inner.service.lockdown().map(strings).map_err(|e| of_service(&inner.service, e))
    }

    /// Cancels a lockdown with the recovery code. Works on a device the lockdown refuses. Take a lost device
    /// out first (`remove_device`): every other one may act again.
    ///
    /// Then the code gives the devices the keys they do not have. Without a lockdown it does that alone:
    /// it finishes a cancel that stopped, and opens a space whose last device with a key is lost. The
    /// answer names the spaces where a device goes without, because the code does not open them.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no recovery code, `Denied` for another account's.
    pub fn lockdown_cancel(&self, recovery_code: AzString) -> Result<StringVec, SyncError> {
        limits::text("the recovery code", recovery_code.as_str(), limits::LOGIN_BYTES_MAX)?;
        Ok(strings(self.parts()?.service.lockdown_cancel(recovery_code.as_str())?))
    }

    /// Opens a link as this member. `password` is the one the link asks for. `agree_to_log` says
    /// that you know that the maker of the link may see that you opened it.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no link, `NotFound` for a link that is not there, `Denied`
    /// with the reason for a link that does not open for this member.
    pub fn open_link(&self, url: AzString, password: OptionString, agree_to_log: bool) -> Result<StorageSharedLink, SyncError> {
        let inner = self.parts()?;
        open_link(&inner.seams, Some((&inner.service, &inner.root)), &url, &password, agree_to_log)
    }

    /// Asks the maker of a link with the audience `Approval` for access. When it approved,
    /// `open_link` opens the link.
    ///
    /// # Errors
    ///
    /// `Conflict` for a link of another audience, `NotFound` for a link that is not there.
    pub fn ask_for_link(&self, url: AzString) -> Result<(), SyncError> {
        let inner = self.parts()?;
        let desk = desk_of(&url, Some(&inner.root))?;
        SharedLink::ask(&desk, url.as_str(), &inner.service).map_err(|e| of_service(&inner.service, e))
    }

    /// Checks a space name without a client.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a name that is not one word.
    pub fn check_space_name(name: &str) -> Result<(), SyncError> {
        check_space_name(name)
    }
}

/// Whether `path` is a folder of this computer. Windows signs in at another one as soon as somebody asks for a
/// path there, and has many ways to write one, so only the known ways to name a folder here are taken.
fn is_here(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', "\\");
    match text.strip_prefix(r"\\?\") {
        // `C:\files` in its long form. The other names behind this prefix lead anywhere.
        Some(rest) => rest.starts_with(|c: char| c.is_ascii_alphabetic()) && rest.get(1..3) == Some(r":\"),
        None => !text.starts_with(r"\\") && !text.starts_with(r"\?"),
    }
}

/// The service that serves a link. A link comes from somebody else, so it does not make this computer
/// sign in to another one: a folder over there is opened by a client that is connected to it (`own`).
fn desk_of(url: &AzString, own: Option<&Path>) -> Result<LinkDesk, SyncError> {
    limits::text("the link", url.as_str(), limits::LINK_BYTES_MAX)?;
    let address = url.as_str().trim().split('#').next().unwrap_or_default();
    let base = address.rsplit_once("/l/").map_or("", |(base, _)| base);
    match folder_of(base) {
        Some(root) if !is_here(&root) && own.is_none_or(|own| own != root) => Err(SyncError::new(
            SyncErrorKind::Denied,
            "this link is in a folder of another computer: connect to that folder first and open the link as a member",
        )),
        Some(root) if root.is_dir() => Ok(LinkDesk::new(Arc::new(ServiceFolder::new(root)))),
        Some(_) => Err(SyncError::new(SyncErrorKind::NotFound, "the folder of this link is not there")),
        None if base.is_empty() => Err(SyncError::new(SyncErrorKind::InvalidConfig, "this is not a link")),
        None => Err(SyncError::unsupported(&format!("a link of {base}"))),
    }
}

pub(crate) fn open_link(
    seams: &Seams,
    member: Option<(&Service, &Path)>,
    url: &AzString,
    password: &OptionString,
    agree_to_log: bool,
) -> Result<StorageSharedLink, SyncError> {
    let desk = desk_of(url, member.map(|(_, root)| root))?;
    let service = member.map(|(service, _)| service);
    let password = match password {
        OptionString::Some(text) => {
            limits::text("the password", text.as_str(), limits::LOGIN_BYTES_MAX)?;
            Some(text.as_str())
        }
        OptionString::None => None,
    };
    let visitor = Visitor { service, password, device: crate::link::device_token(seams)?, log_ok: agree_to_log };
    Ok(StorageSharedLink::over(SharedLink::open(desk, url.as_str(), &visitor)?))
}

/// A time of the types as seconds since 1970. A time before that is a mistake.
pub(crate) fn seconds(what: &str, time: &OptionI64) -> Result<Option<u64>, SyncError> {
    match time {
        OptionI64::None => Ok(None),
        OptionI64::Some(t) => u64::try_from(*t)
            .map(Some)
            .map_err(|_| SyncError::new(SyncErrorKind::InvalidConfig, format!("{what} is before 1970"))),
    }
}

#[cfg(test)]
#[path = "client_test.rs"]
mod client_test;
