//! The plain data of the Sync SDK: enums, structs and the Vec, Option and Result wrappers around
//! them. Every type is `repr(C)` (an enum with data is `repr(C, u8)`), owns its data and has no
//! lifetime and no generic parameter. A string is `AzString`, a list of strings `StringVec`, bytes
//! are `U8Vec`, a missing number is `OptionU64` or `OptionI64`.
//!
//! This file imports nothing from the engine. The conversions are in `convert`. That is what lets
//! it move into libazul unchanged, where a build without the engine still has every type.
//!
//! Times are `i64` Unix seconds. A count is `u64`.

use std::fmt;

use azul_core::json::OptionI64;
use azul_css::{
    corety::{OptionString, OptionU64},
    AzString, StringVec, U8Vec,
};

/// What `{:?}` prints for a field with a secret. An app that prints a value to find a fault must not put a key into its log.
struct Secret;

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<secret>")
    }
}

impl Secret {
    /// `None`, or that there is one.
    fn of(text: &OptionString) -> Option<Secret> {
        text.as_ref().map(|_| Secret)
    }
}

// ---- enums without data ----------------------------------------------------------------------

/// What kind of failure a `SyncError` is. A program branches on this and shows `message`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncErrorKind {
    /// A name or path the drive refuses.
    InvalidName,
    /// The file, folder or space does not exist.
    NotFound,
    /// A byte range outside the file.
    InvalidRange,
    /// The login or the drive's key does not allow this.
    Denied,
    /// This device has no key for the drive yet.
    Locked,
    /// This device's key does not open the drive.
    KeyRefused,
    /// The service answered with an error.
    Service,
    /// The network failed. Try again later.
    Transport,
    /// The disk failed.
    Io,
    /// The service spoke in a way the client does not know.
    Protocol,
    /// This drive or this version does not do that.
    Unsupported,
    /// A setting is wrong.
    InvalidConfig,
    /// Someone else changed it, or it exists and was not to be replaced.
    Conflict,
    /// A file that another one names is still on its way to the drive. Try again later.
    NotArrived,
    /// What came back is not what was stored.
    Corrupt,
    /// The call was told to stop.
    Cancelled,
    /// A size or a count is over its cap. The message names the cap.
    LimitExceeded,
    /// The login must be made again: join with a new code.
    SignInAgain,
    /// None of the above.
    Other,
}

/// What a visitor of a link may do.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageLinkAccess {
    /// Reads the files.
    ReadOnly,
    /// Reads the files and adds some: to a folder, or a new version of a file.
    ReadWrite,
}

/// Who may open a link.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageLinkAudience {
    /// Anyone who has the URL.
    Anyone,
    /// Anyone who is signed in to the service.
    SignedIn,
    /// The members of the space.
    SpaceMembers,
    /// The members the options name. The URL alone opens nothing.
    People,
    /// Whoever asks and is approved with `approve_link`. The URL alone opens nothing.
    Approval,
}

/// When the maker of a link is told that it was opened.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageLinkNotify {
    /// Never.
    Never,
    /// The first time.
    FirstOpen,
    /// Every time.
    EveryOpen,
}

/// What a member may do in a space.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageSpaceRole {
    /// Reads.
    Viewer,
    /// Reads and writes.
    Editor,
    /// Reads, writes and manages the members.
    Manager,
    /// Adds files and reads none.
    Uploader,
}

/// How a folder and its path in a space follow each other.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncMode {
    /// Changes travel both ways.
    TwoWay,
    /// A backup: the folder is the source and nothing in the space changes it.
    UploadOnly,
}

/// What a synced folder is doing.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncFolderState {
    /// Nothing to do.
    Idle,
    /// A pass is running.
    Syncing,
    /// Paused by the caller or by a guard.
    Paused,
    /// The watch loop is not running.
    Stopped,
    /// The last pass left a problem or a question that needs an answer.
    NeedsAttention,
}

/// The answer to a file that changed on both sides.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncResolution {
    /// Keep this device's file.
    KeepMine,
    /// Take the other side's file.
    TakeTheirs,
    /// Keep both: this device's file gets a conflict name.
    KeepBoth,
}

/// How bad a problem is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncProblemSeverity {
    /// A file or a folder is not synced.
    Error,
    /// A file is synced, with a note.
    Warning,
}

/// What a problem of a synced folder is about.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncProblemCode {
    /// A symbolic link was left out.
    SymlinkSkipped,
    /// A device, socket or pipe was left out.
    SpecialFile,
    /// A local name the drive cannot hold.
    BadName,
    /// A name on the drive this system cannot hold.
    BadRemoteName,
    /// A name that is invalid here.
    InvalidHere,
    /// A name that another system would refuse.
    Portability,
    /// A name that can mislead the eye.
    DisplayRisk,
    /// Two names that are one name on some systems.
    NameCollision,
    /// A file on one side and a folder on the other.
    TypeConflict,
    /// A path that passes through a link.
    ThroughLink,
    /// A link was refused.
    LinkRefused,
    /// A mount point inside the folder.
    MountPoint,
    /// A hard link.
    Hardlink,
    /// A file that cannot be read.
    Unreadable,
    /// A file changed while it was read.
    ChangedDuringSync,
    /// A file that is still being written.
    Settling,
    /// A save is in progress.
    SaveInProgress,
    /// A file that another program holds.
    Locked,
    /// A file over the size limit.
    TooLarge,
    /// The disk reserve would be used up.
    DiskReserve,
    /// The disk is full.
    DiskFull,
    /// The account's quota is used up.
    QuotaExceeded,
    /// A failure that goes away by itself.
    Transient,
    /// The service asked to slow down.
    RateLimited,
    /// The service cannot be reached.
    RemoteOffline,
    /// The login must be made again.
    SignInNeeded,
    /// This client is too old for the drive.
    UpdateNeeded,
    /// An entry of the drive cannot be read.
    RemoteEntryUnreadable,
    /// The drive's index cannot be read.
    RemoteIndexUnreadable,
    /// The drive went back to an older state.
    RemoteRollback,
    /// The server restored the drive.
    ServerRestored,
    /// A file's hash is not the one stored.
    HashMismatch,
    /// A file that would unpack to far more than it is.
    DecompressionBomb,
    /// Many deletes wait for an answer.
    MassDeleteHeld,
    /// A change that keeps coming back.
    LoopFrozen,
    /// A file deleted elsewhere was kept here.
    DeletedElsewhereKept,
    /// The synced folder is gone.
    RootMissing,
    /// The synced folder was replaced by another.
    RootReplaced,
    /// The folder's sync state was reset.
    StateReset,
    /// A rule file changed.
    IgnoreChange,
    /// A rename to a name that is invalid.
    RenamedToInvalid,
    /// Another pass is running.
    Busy,
    /// A disk error.
    IoError,
    /// A conflict waits for an answer.
    ConflictHeld,
    /// Uploads are paused.
    UploadsPaused,
    /// A change was held back.
    HeldBack,
    /// The drive moved to another server.
    ServerMoved,
    /// The drive accepts only reads for this login.
    ReadOnly,
    /// Extended attributes are not synced.
    XattrsNotSynced,
    /// The folder is too big to watch without polling.
    WatchLimited,
    /// A change that was not checked.
    Unchecked,
    /// None of the above.
    Other,
}

/// How a file stands on this device.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageFileStateKind {
    /// Only in the space. Downloaded when opened.
    CloudOnly,
    /// Coming down.
    Downloading,
    /// Going up.
    Uploading,
    /// On this device.
    OnDevice,
    /// On this device, encrypted. Decrypted when opened.
    OnDeviceEncrypted,
    /// Always kept on this device.
    Pinned,
    /// Changed here and in the space. Waits for an answer.
    Conflict,
    /// Not synced. The entry says why.
    Error,
}

/// Why a folder was paused by a guard.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoragePauseReason {
    /// A burst of changes. A program or a mistake may be at work.
    Burst,
    /// The drive's encryption needs attention.
    Encryption,
}

// ---- structs ---------------------------------------------------------------------------------

/// The error of every call: a kind to branch on and a message to show.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct SyncError {
    /// A sentence for a person.
    pub message: AzString,
    /// The service's error code. Empty when there was none.
    pub code: AzString,
    /// What kind of failure.
    pub kind: SyncErrorKind,
    /// Seconds the service asked to wait. 0 when it did not.
    pub retry_after_seconds: u32,
    /// The HTTP status of the service's answer. 0 when there was none.
    pub status: u16,
}

/// One file or folder of a space.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageObjectInfo {
    /// The path in the space. A folder ends with `/`.
    pub path: AzString,
    /// Bytes. 0 for a folder.
    pub size: u64,
    /// Last change, when the drive knows.
    pub modified: OptionI64,
    /// The drive's version tag, when it has one.
    pub etag: OptionString,
    /// Whether this is a folder.
    pub is_folder: bool,
}

impl_vec!(StorageObjectInfo, StorageObjectInfoVec, StorageObjectInfoVecDestructor, StorageObjectInfoVecDestructorType, StorageObjectInfoVecSlice, OptionStorageObjectInfo);
impl_vec_debug!(StorageObjectInfo, StorageObjectInfoVec);
impl_vec_clone!(StorageObjectInfo, StorageObjectInfoVec, StorageObjectInfoVecDestructor);
impl_vec_partialeq!(StorageObjectInfo, StorageObjectInfoVec);
impl_option!(StorageObjectInfo, OptionStorageObjectInfo, copy = false, [Debug, Clone, PartialEq]);

/// Bytes read from a file.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageBytes {
    /// The number of bytes.
    pub size: u64,
    /// The bytes.
    pub data: U8Vec,
}

/// One page of a listing.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageListPage {
    /// The folders at this level.
    pub folders: StringVec,
    /// The files at this level.
    pub objects: StorageObjectInfoVec,
    /// Where the next page starts. `None` on the last page.
    pub next: OptionString,
}

/// How a put treats what is already there.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StoragePutOptions {
    /// Write only when nothing is at the path.
    pub create_only: bool,
    /// Write only when the file still has this version tag.
    pub if_match: OptionString,
}

impl Default for StoragePutOptions {
    fn default() -> Self {
        StoragePutOptions { create_only: false, if_match: OptionString::None }
    }
}

impl StoragePutOptions {
    /// Writes only when nothing is at the path.
    #[must_use]
    pub fn with_create_only(mut self, create_only: bool) -> StoragePutOptions {
        self.create_only = create_only;
        self
    }

    /// Writes only when the file still has this version tag.
    #[must_use]
    pub fn with_if_match(mut self, etag: AzString) -> StoragePutOptions {
        self.if_match = OptionString::Some(etag);
        self
    }
}

/// The settings of an S3-compatible bucket: AWS S3, Cloudflare R2, `MinIO`.
#[repr(C)]
#[derive(Clone, PartialEq)]
pub struct StorageS3Config {
    /// The endpoint URL, `https://s3.eu-central-1.amazonaws.com`. `http://` is for a server on this computer.
    pub endpoint: AzString,
    /// The region. R2 takes `auto`.
    pub region: AzString,
    /// The bucket.
    pub bucket: AzString,
    /// Whether the bucket is in the path of the URL and not in the host name.
    pub path_style: bool,
    /// The access key id.
    pub access_key_id: AzString,
    /// The secret access key. It is wiped from memory when the drive is dropped.
    pub secret_access_key: AzString,
    /// The session token of temporary credentials.
    pub session_token: OptionString,
}

impl fmt::Debug for StorageS3Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let StorageS3Config { endpoint, region, bucket, path_style, access_key_id, secret_access_key: _, session_token } = self;
        f.debug_struct("StorageS3Config")
            .field("endpoint", endpoint)
            .field("region", region)
            .field("bucket", bucket)
            .field("path_style", path_style)
            .field("access_key_id", access_key_id)
            .field("secret_access_key", &Secret)
            .field("session_token", &Secret::of(session_token))
            .finish()
    }
}

impl StorageS3Config {
    /// The bucket `bucket` in `region` at the server `endpoint`, with an access key. The bucket is in the
    /// host name of each request, as AWS S3 and Cloudflare R2 want it.
    #[must_use]
    pub fn create(
        endpoint: AzString,
        region: AzString,
        bucket: AzString,
        access_key_id: AzString,
        secret_access_key: AzString,
    ) -> StorageS3Config {
        StorageS3Config {
            endpoint,
            region,
            bucket,
            path_style: false,
            access_key_id,
            secret_access_key,
            session_token: OptionString::None,
        }
    }

    /// The same settings with the bucket in the path of the URL: a server without a name for each bucket,
    /// such as `MinIO` on this computer.
    #[must_use]
    pub fn with_path_style(mut self, path_style: bool) -> StorageS3Config {
        self.path_style = path_style;
        self
    }

    /// The same settings with the session token of temporary credentials.
    #[must_use]
    pub fn with_session_token(mut self, token: AzString) -> StorageS3Config {
        self.session_token = OptionString::Some(token);
        self
    }
}

/// How a drive retries a call that failed for now.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageRetryPolicy {
    /// The most tries of one call, the first included.
    pub max_attempts: u32,
    /// The wait before the second try, in milliseconds. It doubles each time.
    pub base_delay_ms: u32,
    /// The longest wait, in milliseconds.
    pub max_delay_ms: u32,
}

impl Default for StorageRetryPolicy {
    fn default() -> Self {
        StorageRetryPolicy { max_attempts: 5, base_delay_ms: 200, max_delay_ms: 20_000 }
    }
}

/// The settings of a synced folder.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageSyncConfig {
    /// Paths left out, in the rule syntax of an ignore file.
    pub exclude: StringVec,
    /// The files that move at the same time. 0: the default.
    pub parallel: u32,
    /// Whether a pass only plans.
    pub dry_run: bool,
    /// Whether the folder starts paused.
    pub paused: bool,
    /// The most bytes one pass moves. `None`: no limit.
    pub transfer_limit_bytes: OptionU64,
}

impl Default for StorageSyncConfig {
    fn default() -> Self {
        StorageSyncConfig {
            exclude: StringVec::new(),
            parallel: 0,
            dry_run: false,
            paused: false,
            transfer_limit_bytes: OptionU64::None,
        }
    }
}

impl StorageSyncConfig {
    /// Leaves out the paths in `rules`.
    #[must_use]
    pub fn with_exclude(mut self, rules: StringVec) -> StorageSyncConfig {
        self.exclude = rules;
        self
    }

    /// Moves `parallel` files at the same time.
    #[must_use]
    pub fn with_parallel(mut self, parallel: u32) -> StorageSyncConfig {
        self.parallel = parallel;
        self
    }

    /// Plans and moves nothing.
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> StorageSyncConfig {
        self.dry_run = dry_run;
        self
    }

    /// Starts paused or not.
    #[must_use]
    pub fn with_paused(mut self, paused: bool) -> StorageSyncConfig {
        self.paused = paused;
        self
    }

    /// Moves at most `bytes` in one pass.
    #[must_use]
    pub fn with_transfer_limit_bytes(mut self, bytes: u64) -> StorageSyncConfig {
        self.transfer_limit_bytes = OptionU64::Some(bytes);
        self
    }
}

/// One stored version of a file.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageFileVersion {
    /// The id to give to `restore_version`.
    pub version_id: AzString,
    /// When this version was written.
    pub time: i64,
    /// Bytes. 0 for a delete.
    pub size: u64,
    /// Whether this version is a delete.
    pub deleted: bool,
}

impl_vec!(StorageFileVersion, StorageFileVersionVec, StorageFileVersionVecDestructor, StorageFileVersionVecDestructorType, StorageFileVersionVecSlice, OptionStorageFileVersion);
impl_vec_debug!(StorageFileVersion, StorageFileVersionVec);
impl_vec_clone!(StorageFileVersion, StorageFileVersionVec, StorageFileVersionVecDestructor);
impl_vec_partialeq!(StorageFileVersion, StorageFileVersionVec);
impl_option!(StorageFileVersion, OptionStorageFileVersion, copy = false, [Debug, Clone, PartialEq]);

/// A link to a file or a folder.
#[repr(C)]
#[derive(Clone, PartialEq)]
pub struct StorageLink {
    /// The id to give to `revoke_link`.
    pub id: AzString,
    /// The URL. It holds the key: treat it as a secret.
    pub url: AzString,
    /// What a visitor may do.
    pub access: StorageLinkAccess,
    /// When it ends, when it does.
    pub expires: OptionI64,
    /// The member who made it.
    pub created_by: AzString,
    /// The complete downloads.
    pub downloads: u64,
    /// The members who wait for `approve_link`.
    pub waiting: StringVec,
}

impl fmt::Debug for StorageLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let StorageLink {
            id,
            url: _,
            access,
            expires,
            created_by,
            downloads,
            waiting,
        } = self;
        f.debug_struct("StorageLink")
            .field("id", id)
            .field("url", &Secret)
            .field("access", access)
            .field("expires", expires)
            .field("created_by", created_by)
            .field("downloads", downloads)
            .field("waiting", waiting)
            .finish()
    }
}

impl_vec!(StorageLink, StorageLinkVec, StorageLinkVecDestructor, StorageLinkVecDestructorType, StorageLinkVecSlice, OptionStorageLink);
impl_vec_debug!(StorageLink, StorageLinkVec);
impl_vec_clone!(StorageLink, StorageLinkVec, StorageLinkVecDestructor);
impl_vec_partialeq!(StorageLink, StorageLinkVec);
impl_option!(StorageLink, OptionStorageLink, copy = false, [Debug, Clone, PartialEq]);

/// The options of a new link. The default is a link for anyone, without an end.
#[repr(C)]
#[derive(Clone, PartialEq)]
pub struct StorageLinkOptions {
    /// What a visitor may do.
    pub access: StorageLinkAccess,
    /// Who may open it.
    pub audience: StorageLinkAudience,
    /// The names of the members, for the audience `People`.
    pub people: StringVec,
    /// The password. The service never sees it.
    pub password: OptionString,
    /// When it begins, Unix seconds.
    pub not_before: OptionI64,
    /// When it ends, Unix seconds.
    pub expires: OptionI64,
    /// How many seconds after the first open it ends. 0 for no such end.
    pub expires_after_open_seconds: u64,
    /// After how many seconds without an open it ends. 0 for no such end.
    pub idle_seconds: u64,
    /// Whether the first complete download ends it.
    pub one_time: bool,
    /// How many downloads it serves. 0 for no limit.
    pub max_downloads: u32,
    /// How many bytes it serves. 0 for no limit.
    pub max_bytes: u64,
    /// On how many devices it opens. 0 for no limit.
    pub max_devices: u16,
    /// How many bytes visitors may add with it, all files together. 0 for the usual 10 GB.
    pub max_upload_bytes: u64,
    /// Shown by the visitor's program, not saved.
    pub preview_only: bool,
    /// Whether the visitor's program offers to pass it on.
    pub allow_reshare: bool,
    /// Whether previews carry the name of the visitor.
    pub watermark: bool,
    /// When you are told of an open. The audit of the space lists them, as the service counted them.
    pub notify: StorageLinkNotify,
    /// Whether the audit says who opened it. Not for the audience `Anyone`.
    pub open_log: bool,
    /// A title for the visitor. The service never sees it.
    pub title: OptionString,
    /// A message for the visitor. The service never sees it.
    pub message: OptionString,
}

impl fmt::Debug for StorageLinkOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let StorageLinkOptions {
            access,
            audience,
            people,
            password,
            not_before,
            expires,
            expires_after_open_seconds,
            idle_seconds,
            one_time,
            max_downloads,
            max_bytes,
            max_devices,
            max_upload_bytes,
            preview_only,
            allow_reshare,
            watermark,
            notify,
            open_log,
            title,
            message,
        } = self;
        f.debug_struct("StorageLinkOptions")
            .field("access", access)
            .field("audience", audience)
            .field("people", people)
            .field("password", &Secret::of(password))
            .field("not_before", not_before)
            .field("expires", expires)
            .field("expires_after_open_seconds", expires_after_open_seconds)
            .field("idle_seconds", idle_seconds)
            .field("one_time", one_time)
            .field("max_downloads", max_downloads)
            .field("max_bytes", max_bytes)
            .field("max_devices", max_devices)
            .field("max_upload_bytes", max_upload_bytes)
            .field("preview_only", preview_only)
            .field("allow_reshare", allow_reshare)
            .field("watermark", watermark)
            .field("notify", notify)
            .field("open_log", open_log)
            .field("title", &Secret::of(title))
            .field("message", &Secret::of(message))
            .finish()
    }
}

impl Default for StorageLinkOptions {
    fn default() -> Self {
        StorageLinkOptions {
            access: StorageLinkAccess::ReadOnly,
            audience: StorageLinkAudience::Anyone,
            people: StringVec::from_const_slice(&[]),
            password: OptionString::None,
            not_before: OptionI64::None,
            expires: OptionI64::None,
            expires_after_open_seconds: 0,
            idle_seconds: 0,
            one_time: false,
            max_downloads: 0,
            max_bytes: 0,
            max_devices: 0,
            max_upload_bytes: 0,
            preview_only: false,
            allow_reshare: false,
            watermark: false,
            notify: StorageLinkNotify::Never,
            open_log: false,
            title: OptionString::None,
            message: OptionString::None,
        }
    }
}

impl StorageLinkOptions {
    /// The same options with a password.
    #[must_use]
    pub fn with_password(mut self, password: AzString) -> StorageLinkOptions {
        self.password = OptionString::Some(password);
        self
    }

    /// The same options with an end, Unix seconds.
    #[must_use]
    pub fn with_expires(mut self, expires: i64) -> StorageLinkOptions {
        self.expires = OptionI64::Some(expires);
        self
    }

    /// The same options for the members `people` only.
    #[must_use]
    pub fn with_people(mut self, people: StringVec) -> StorageLinkOptions {
        self.audience = StorageLinkAudience::People;
        self.people = people;
        self
    }

    /// The same options with another audience.
    #[must_use]
    pub fn with_audience(mut self, audience: StorageLinkAudience) -> StorageLinkOptions {
        self.audience = audience;
        self
    }

    /// The same options with another access.
    #[must_use]
    pub fn with_access(mut self, access: StorageLinkAccess) -> StorageLinkOptions {
        self.access = access;
        self
    }

    /// The same options for one download.
    #[must_use]
    pub fn with_one_time(mut self, one_time: bool) -> StorageLinkOptions {
        self.one_time = one_time;
        self
    }
}

/// A member of a space and its role.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageSpaceMember {
    /// The name of the member.
    pub name: AzString,
    /// What it may do.
    pub role: StorageSpaceRole,
}

impl_vec!(StorageSpaceMember, StorageSpaceMemberVec, StorageSpaceMemberVecDestructor, StorageSpaceMemberVecDestructorType, StorageSpaceMemberVecSlice, OptionStorageSpaceMember);
impl_vec_debug!(StorageSpaceMember, StorageSpaceMemberVec);
impl_vec_clone!(StorageSpaceMember, StorageSpaceMemberVec, StorageSpaceMemberVecDestructor);
impl_vec_partialeq!(StorageSpaceMember, StorageSpaceMemberVec);
impl_option!(StorageSpaceMember, OptionStorageSpaceMember, copy = false, [Debug, Clone, PartialEq]);

/// A device of the account.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageAccountDevice {
    /// The id, for `SyncClient.remove_device`.
    pub id: AzString,
    /// The member it belongs to.
    pub member: AzString,
    /// When it joined, Unix seconds.
    pub joined: i64,
    /// Whether it is the device that asks.
    pub this_device: bool,
}

impl_vec!(StorageAccountDevice, StorageAccountDeviceVec, StorageAccountDeviceVecDestructor, StorageAccountDeviceVecDestructorType, StorageAccountDeviceVecSlice, OptionStorageAccountDevice);
impl_vec_debug!(StorageAccountDevice, StorageAccountDeviceVec);
impl_vec_clone!(StorageAccountDevice, StorageAccountDeviceVec, StorageAccountDeviceVecDestructor);
impl_vec_partialeq!(StorageAccountDevice, StorageAccountDeviceVec);
impl_option!(StorageAccountDevice, OptionStorageAccountDevice, copy = false, [Debug, Clone, PartialEq]);

/// A join code that nobody has used yet. The code itself is in no list.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageInvitation {
    /// The id, for `SyncClient.withdraw_invitation`.
    pub id: AzString,
    /// The member who joins with it.
    pub member: AzString,
    /// The member who made it.
    pub created_by: AzString,
    /// When it was made, Unix seconds.
    pub created: i64,
    /// Until when it works, Unix seconds.
    pub expires: i64,
}

impl_vec!(StorageInvitation, StorageInvitationVec, StorageInvitationVecDestructor, StorageInvitationVecDestructorType, StorageInvitationVecSlice, OptionStorageInvitation);
impl_vec_debug!(StorageInvitation, StorageInvitationVec);
impl_vec_clone!(StorageInvitation, StorageInvitationVec, StorageInvitationVecDestructor);
impl_vec_partialeq!(StorageInvitation, StorageInvitationVec);
impl_option!(StorageInvitation, OptionStorageInvitation, copy = false, [Debug, Clone, PartialEq]);

/// Why a file that was sent to a space is not in it by itself.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageHeldReason {
    /// Its sender, or the member who made the link it came through, may not send files here any more. Example: Ben was
    /// removed while his file was on its way.
    SenderMayNotSend,
    /// The link it came through had ended, and whoever ended it did not see this file yet.
    LinkHadEnded,
}

/// A file that was sent to a space and that a manager decides about. `why` says for what reason.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageHeldFile {
    /// The id to give to `take_held_file` and `refuse_held_file`.
    pub id: AzString,
    /// The path the sender wanted.
    pub path: AzString,
    /// Bytes.
    pub size: u64,
    /// When it was sent, Unix seconds. Only the sender says so: it may have been sent later.
    pub time: i64,
    /// The member who sent it, or who made the link it came through.
    pub member: AzString,
    /// The id of the link it came through. Anybody who has the link may have sent it.
    pub link_id: OptionString,
    /// Why it is not in the space.
    pub why: StorageHeldReason,
}

impl_vec!(StorageHeldFile, StorageHeldFileVec, StorageHeldFileVecDestructor, StorageHeldFileVecDestructorType, StorageHeldFileVecSlice, OptionStorageHeldFile);
impl_vec_debug!(StorageHeldFile, StorageHeldFileVec);
impl_vec_clone!(StorageHeldFile, StorageHeldFileVec, StorageHeldFileVecDestructor);
impl_vec_partialeq!(StorageHeldFile, StorageHeldFileVec);
impl_option!(StorageHeldFile, OptionStorageHeldFile, copy = false, [Debug, Clone, PartialEq]);

/// A line of a log.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageLogLine {
    /// Its number, from 1.
    pub number: u64,
    /// When it was written, Unix seconds, by the clock of the device that wrote it.
    pub time: i64,
    /// The member who wrote it.
    pub member: AzString,
    /// The text.
    pub text: AzString,
}

impl_vec!(StorageLogLine, StorageLogLineVec, StorageLogLineVecDestructor, StorageLogLineVecDestructorType, StorageLogLineVecSlice, OptionStorageLogLine);
impl_vec_debug!(StorageLogLine, StorageLogLineVec);
impl_vec_clone!(StorageLogLine, StorageLogLineVec, StorageLogLineVecDestructor);
impl_vec_partialeq!(StorageLogLine, StorageLogLineVec);
impl_option!(StorageLogLine, OptionStorageLogLine, copy = false, [Debug, Clone, PartialEq]);

/// What the account says of itself.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageAccountInfo {
    /// The id of the drive.
    pub drive_id: AzString,
    /// Its name.
    pub name: AzString,
    /// The tier of the plan.
    pub tier: AzString,
    /// Bytes used.
    pub bytes_used: u64,
    /// Bytes the plan holds. 0 when unknown.
    pub bytes_quota: u64,
    /// The member this device is.
    pub member: AzString,
    /// Whether the account is locked down.
    pub locked_down: bool,
}

/// What a pass is about to move.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageSyncPlan {
    /// The files that go up.
    pub up_files: u64,
    /// Their bytes.
    pub up_bytes: u64,
    /// The files that come down.
    pub down_files: u64,
    /// Their bytes.
    pub down_bytes: u64,
}

/// A file began to move.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageTransferStart {
    /// The path in the space.
    pub path: AzString,
    /// Whether it goes up. `false`: it comes down.
    pub upload: bool,
    /// Its bytes.
    pub bytes: u64,
}

/// A file finished moving, or failed.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageTransferEnd {
    /// The path in the space.
    pub path: AzString,
    /// Whether it went up.
    pub upload: bool,
    /// Its bytes.
    pub bytes: u64,
    /// Why it failed. `None` when it did not.
    pub error: OptionString,
}

/// What a synced folder tells while a pass runs.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq)]
pub enum StorageSyncEvent {
    /// The plan of the pass.
    Planned(StorageSyncPlan),
    /// A file began to move.
    Started(StorageTransferStart),
    /// A file finished moving, or failed.
    Finished(StorageTransferEnd),
}

impl_option!(StorageSyncEvent, OptionStorageSyncEvent, copy = false, [Debug, Clone, PartialEq]);

/// What a callback of `SyncFolder.set_on_event` receives, as a `RefAny` that `downcast` reads.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageSyncEventResult {
    /// The event.
    pub event: StorageSyncEvent,
}

impl_option!(
    StorageSyncEventResult,
    OptionStorageSyncEventResult,
    copy = false,
    [Debug, Clone, PartialEq]
);

impl StorageSyncEventResult {
    /// Reads the `result` that a `ResumeCallback` of `SyncFolder.set_on_event` receives.
    ///
    /// # Arguments
    ///
    /// * `result` - The `RefAny` the callback was given as its result.
    ///
    /// # Returns
    ///
    /// The event, or `None` when `result` holds something else.
    #[must_use]
    pub fn downcast(mut result: azul_core::refany::RefAny) -> OptionStorageSyncEventResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

/// A file changed on both sides, waiting for an answer.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageHeldConflict {
    /// The path in the space.
    pub path: AzString,
    /// What this device has, in a few words.
    pub here: AzString,
    /// What the other side has, in a few words.
    pub there: AzString,
    /// The other side's bytes.
    pub there_size: u64,
    /// The device that wrote the other side.
    pub there_device: AzString,
}

impl_vec!(StorageHeldConflict, StorageHeldConflictVec, StorageHeldConflictVecDestructor, StorageHeldConflictVecDestructorType, StorageHeldConflictVecSlice, OptionStorageHeldConflict);
impl_vec_debug!(StorageHeldConflict, StorageHeldConflictVec);
impl_vec_clone!(StorageHeldConflict, StorageHeldConflictVec, StorageHeldConflictVecDestructor);
impl_vec_partialeq!(StorageHeldConflict, StorageHeldConflictVec);
impl_option!(StorageHeldConflict, OptionStorageHeldConflict, copy = false, [Debug, Clone, PartialEq]);

/// A guard that paused the folder.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StoragePause {
    /// Why.
    pub reason: StoragePauseReason,
    /// Since when.
    pub since: i64,
    /// How many changes were held.
    pub changes: u64,
    /// Some of the files.
    pub files: StringVec,
}

impl_option!(StoragePause, OptionStoragePause, copy = false, [Debug, Clone, PartialEq]);

/// A delete of many files that waits for an answer.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageMassDelete {
    /// Whether the deletes are on this device. `false`: on the other side.
    pub here: bool,
    /// How many files.
    pub count: u64,
    /// Out of how many.
    pub of: u64,
    /// Some of the files.
    pub keys: StringVec,
}

impl_option!(StorageMassDelete, OptionStorageMassDelete, copy = false, [Debug, Clone, PartialEq]);

/// One problem of a synced folder.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct SyncProblem {
    /// What it is about.
    pub code: SyncProblemCode,
    /// How bad it is.
    pub severity: SyncProblemSeverity,
    /// The path it is about. Empty when it is about the folder.
    pub path: AzString,
    /// A sentence for a person.
    pub detail: AzString,
    /// Since when.
    pub since: i64,
    /// How many more of the same kind were left out of the list.
    pub more: u64,
}

impl_vec!(SyncProblem, SyncProblemVec, SyncProblemVecDestructor, SyncProblemVecDestructorType, SyncProblemVecSlice, OptionSyncProblem);
impl_vec_debug!(SyncProblem, SyncProblemVec);
impl_vec_clone!(SyncProblem, SyncProblemVec, SyncProblemVecDestructor);
impl_vec_partialeq!(SyncProblem, SyncProblemVec);
impl_option!(SyncProblem, OptionSyncProblem, copy = false, [Debug, Clone, PartialEq]);

/// One file of a synced folder and where it stands.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageFileEntry {
    /// The path in the space.
    pub path: AzString,
    /// How it stands on this device.
    pub state: StorageFileStateKind,
    /// Bytes.
    pub size: u64,
    /// Last change, Unix seconds.
    pub modified: i64,
    /// Bytes moved so far, while it moves.
    pub done: u64,
    /// Bytes to move, while it moves.
    pub total: u64,
    /// Why it is not synced, when it is not.
    pub error: OptionString,
}

impl_vec!(StorageFileEntry, StorageFileEntryVec, StorageFileEntryVecDestructor, StorageFileEntryVecDestructorType, StorageFileEntryVecSlice, OptionStorageFileEntry);
impl_vec_debug!(StorageFileEntry, StorageFileEntryVec);
impl_vec_clone!(StorageFileEntry, StorageFileEntryVec, StorageFileEntryVecDestructor);
impl_vec_partialeq!(StorageFileEntry, StorageFileEntryVec);
impl_option!(StorageFileEntry, OptionStorageFileEntry, copy = false, [Debug, Clone, PartialEq]);

/// What one pass of a synced folder did, or what it would do.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageSyncReport {
    /// Whether the pass only planned.
    pub dry_run: bool,
    /// Whether the pass was stopped.
    pub cancelled: bool,
    /// The files looked at.
    pub scanned: u64,
    /// The files that went up.
    pub files_up: u64,
    /// Their bytes.
    pub bytes_up: u64,
    /// The files that came down.
    pub files_down: u64,
    /// Their bytes.
    pub bytes_down: u64,
    /// The files deleted on this device.
    pub deleted_here: u64,
    /// The files deleted in the space.
    pub deleted_there: u64,
    /// The files that were the same on both sides.
    pub unchanged: u64,
    /// The folders made.
    pub folders_made: u64,
    /// The folders removed.
    pub folders_removed: u64,
    /// The files in conflict.
    pub conflicts: StringVec,
    /// The files merged without a conflict.
    pub merged: StringVec,
    /// The files that failed, with why.
    pub errors: StringVec,
    /// Notes for a person.
    pub notes: StringVec,
    /// The files a plan would move.
    pub planned: StringVec,
    /// The problems of the folder.
    pub problems: SyncProblemVec,
    /// The conflicts that wait for an answer.
    pub held: StorageHeldConflictVec,
    /// A guard that paused the folder.
    pub paused: OptionStoragePause,
    /// A mass delete that waits for an answer.
    pub mass_delete: OptionStorageMassDelete,
    /// Why the pass refused to run, when it did.
    pub refused: OptionString,
}

impl_option!(StorageSyncReport, OptionStorageSyncReport, copy = false, [Debug, Clone, PartialEq]);

/// Where a synced folder stands now.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct SyncStatus {
    /// What it is doing.
    pub state: SyncFolderState,
    /// Files that wait to move.
    pub pending: u64,
    /// Files in conflict.
    pub conflicts: u64,
    /// When the last pass ended.
    pub last_sync: OptionI64,
    /// What the last pass failed with.
    pub error: OptionString,
    /// How many problems the folder has.
    pub problems: u64,
}

/// What a read-back of both sides found.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageVerifyReport {
    /// The files checked.
    pub checked: u64,
    /// The files whose two sides differ, or whose stored bytes decayed.
    pub mismatched: StringVec,
    /// The files that differed and were put right from the good side.
    pub healed: StringVec,
    /// The files that could not be read.
    pub unread: StringVec,
    /// The files that changed while they were read.
    pub changed: StringVec,
}

/// What a remove did.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageRemoveReport {
    /// The files removed.
    pub removed: u64,
    /// The paths that were left, with why.
    pub failed: StringVec,
}

/// What a download to a file did.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageGetReport {
    /// The path in the space.
    pub path: AzString,
    /// The file written.
    pub local_path: AzString,
    /// The bytes written.
    pub bytes: u64,
}

/// A transfer in progress.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageProgress {
    /// The path in the space.
    pub path: AzString,
    /// Bytes done.
    pub done: u64,
    /// Bytes in all, when known.
    pub total: OptionU64,
}

// ---- results ---------------------------------------------------------------------------------

/// `Ok` for a call that gives nothing back, or the error.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq)]
pub enum ResultVoidSyncError {
    /// The call worked.
    Ok,
    /// The call failed.
    Err(SyncError),
}

impl ResultVoidSyncError {
    /// The result as a Rust `Result`.
    pub fn into_result(self) -> Result<(), SyncError> {
        match self {
            ResultVoidSyncError::Ok => Ok(()),
            ResultVoidSyncError::Err(e) => Err(e),
        }
    }
}

impl From<Result<(), SyncError>> for ResultVoidSyncError {
    fn from(r: Result<(), SyncError>) -> Self {
        match r {
            Ok(()) => ResultVoidSyncError::Ok,
            Err(e) => ResultVoidSyncError::Err(e),
        }
    }
}

impl_result!(StorageObjectInfo, SyncError, ResultStorageObjectInfoSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageObjectInfoVec, SyncError, ResultStorageObjectInfoVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageBytes, SyncError, ResultStorageBytesSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageListPage, SyncError, ResultStorageListPageSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageGetReport, SyncError, ResultStorageGetReportSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageRemoveReport, SyncError, ResultStorageRemoveReportSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageFileVersionVec, SyncError, ResultStorageFileVersionVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageLink, SyncError, ResultStorageLinkSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageLinkVec, SyncError, ResultStorageLinkVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageSpaceMemberVec, SyncError, ResultStorageSpaceMemberVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageAccountDeviceVec, SyncError, ResultStorageAccountDeviceVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageInvitationVec, SyncError, ResultStorageInvitationVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageHeldFileVec, SyncError, ResultStorageHeldFileVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageLogLineVec, SyncError, ResultStorageLogLineVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageAccountInfo, SyncError, ResultStorageAccountInfoSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageSyncReport, SyncError, ResultStorageSyncReportSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StorageVerifyReport, SyncError, ResultStorageVerifyReportSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(StringVec, SyncError, ResultStringVecSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
impl_result!(AzString, SyncError, ResultStringSyncError, copy = false, clone = false, [Debug, Clone, PartialEq]);
