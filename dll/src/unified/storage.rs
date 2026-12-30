//! Unified `azul.storage` (the Sync SDK).
//!
//! The classes (`SyncClient`, `StorageDrive`, `StorageSpace`, `SyncFolder`, `StorageCancel`,
//! `StorageLog`, `StorageSharedLink`) and their data types are in the crate `azlin-storage-sdk`; `api.json` names them
//! by their path there. This module has what a host that only knows a string cannot give them:
//! the constructors that make the seams (where the sync state lives, the device name) and hand
//! them to the engine.
//!
//! Without the feature `storage` the same functions exist and answer `Unsupported` ("built
//! without the storage module"), so the C API is the same on every target. Each function is
//! written once, with the two builds inside its body, because the tool that reads this file for
//! `api.json` takes one function of each name.

use azul_core::refany::RefAny;
use azul_css::{corety::OptionString, AzString};
use azul_layout::callbacks::ResumeCallback;
use azul_storage_sdk::{
    StorageDrive, StorageDriveCallback, StorageS3Config, StorageSharedLink, SyncClient, SyncError,
    SyncFolder,
};

/// The seams of this library: the sync state under the data root the Azlin apps share, the keys in
/// the keyring of the system, in the entries of this program, or in the file a server names for them.
/// A program in C or Python has no start of its own that could hand the settings in, so its variables are
/// read here, where its call comes in, and nowhere deeper.
/// Requests go through azul's HTTP client. Every client and drive begins here, so this is where the wall
/// around the decoders is made ready: a damaged file is an error of that file, with or without a window.
#[cfg(feature = "storage")]
fn seams() -> azul_storage_sdk::Seams {
    #[cfg(az_desktop)]
    crate::desktop::panic_hooks::stand();
    let os_data_dir = azul_layout::file::FilePath::get_data_dir()
        .map(|dir| std::path::PathBuf::from(dir.inner.as_str()))
        .filter(|dir| !dir.as_os_str().is_empty());
    let settings = azul_storage_sdk::HostSettings::of(|name| std::env::var_os(name), os_data_dir);
    azul_storage_sdk::Seams::host(settings, SystemKeyring).with_http(AzulHttp::new())
}

/// How many seconds a server's address is used again.
#[cfg(feature = "storage")]
const DNS_CACHE_SECS: u32 = 300;

/// azul's HTTP client for the engine. A drive has a pool of connections of its own, which goes with it.
/// The client offers hybrid (post-quantum) key exchange groups only: a server without one is refused, and
/// the error names it.
#[cfg(feature = "storage")]
struct AzulHttp(azul_layout::http::HttpClient);

#[cfg(feature = "storage")]
impl AzulHttp {
    fn new() -> AzulHttp {
        use azul_layout::http::{HttpClient, HttpClientConfig};
        AzulHttp(HttpClient::create(HttpClientConfig::new().with_dns_cache_secs(DNS_CACHE_SECS)))
    }
}

#[cfg(feature = "storage")]
impl azul_storage_sdk::HttpSender for AzulHttp {
    fn send(
        &self,
        request: azul_storage_sdk::HttpRequest,
    ) -> Result<azul_storage_sdk::HttpAnswer, azul_storage_sdk::HttpFailure> {
        use azul_layout::http::{HttpError, HttpMethod, HttpRequestConfig, ResultHttpResponseHttpError};
        use azul_storage_sdk::{HttpAnswer, HttpFailure};
        let method = match request.method {
            "GET" => HttpMethod::Get,
            "HEAD" => HttpMethod::Head,
            "PUT" => HttpMethod::Put,
            "POST" => HttpMethod::Post,
            "DELETE" => HttpMethod::Delete,
            other => return Err(HttpFailure::Other(format!("{other} is no request of a bucket"))),
        };
        let mut config = HttpRequestConfig::new()
            .with_timeout(request.timeout_secs)
            .with_send_timeout(request.send_timeout_secs)
            .with_recv_timeout(request.recv_timeout_secs)
            .with_max_size(request.max_answer)
            .with_user_agent("azul-storage")
            .with_client(self.0.clone());
        for (name, value) in request.headers {
            config = config.with_header(name, value);
        }
        config.follow_redirects = false;
        let (url, body) = (AzString::from(request.url), azul_css::U8Vec::from_vec(request.body));
        match config.http_request_blocking(method, url, body, AzString::from(request.content_type)) {
            ResultHttpResponseHttpError::Ok(answer) => Ok(HttpAnswer {
                status: answer.status_code,
                headers: answer
                    .headers
                    .as_slice()
                    .iter()
                    .map(|h| (h.name.as_str().to_string(), h.value.as_str().to_string()))
                    .collect(),
                body: answer.body.into_library_owned_vec(),
            }),
            ResultHttpResponseHttpError::Err(HttpError::Timeout) => Err(HttpFailure::TimedOut),
            ResultHttpResponseHttpError::Err(HttpError::DnsFailed(why)) => {
                Err(HttpFailure::NoSuchHost(why.as_str().to_string()))
            }
            ResultHttpResponseHttpError::Err(why) => Err(HttpFailure::Other(why.to_string())),
        }
    }
}

/// The keyring of the system for the engine. Every call of the SDK blocks and belongs on a worker
/// thread, so the system may show its own unlock dialog here.
#[cfg(feature = "storage")]
struct SystemKeyring;

#[cfg(feature = "storage")]
impl SystemKeyring {
    /// The error of an answer that is not the one a call wants.
    fn error(answer: &azul_core::keyring::KeyringResult) -> azul_storage_sdk::KeyringError {
        use azul_core::keyring::KeyringResult;
        use azul_storage_sdk::KeyringError;
        match answer {
            KeyringResult::Denied
            | KeyringResult::WouldPrompt
            | KeyringResult::Cancelled
            | KeyringResult::Failed
            | KeyringResult::LockedOut => KeyringError::Denied,
            KeyringResult::Unavailable => KeyringError::Unavailable,
            // Never the answer itself: it can hold a secret.
            _ => KeyringError::Failed(String::from("it did not do what was asked")),
        }
    }
}

#[cfg(feature = "storage")]
impl azul_storage_sdk::KeyringStore for SystemKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, azul_storage_sdk::KeyringError> {
        use azul_core::keyring::KeyringResult;
        match crate::unified::keyring::Keyring::get_blocking(AzString::from(key.to_string())) {
            KeyringResult::Retrieved(secret) => Ok(Some(secret.as_str().to_string())),
            KeyringResult::NotFound => Ok(None),
            other => Err(Self::error(&other)),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), azul_storage_sdk::KeyringError> {
        use azul_core::keyring::KeyringResult;
        let (key, secret) = (AzString::from(key.to_string()), AzString::from(secret.to_string()));
        match crate::unified::keyring::Keyring::store_blocking(key, secret) {
            KeyringResult::Stored => Ok(()),
            other => Err(Self::error(&other)),
        }
    }

    fn delete(&self, key: &str) -> Result<(), azul_storage_sdk::KeyringError> {
        use azul_core::keyring::KeyringResult;
        match crate::unified::keyring::Keyring::delete_blocking(AzString::from(key.to_string())) {
            KeyringResult::Deleted | KeyringResult::NotFound => Ok(()),
            other => Err(Self::error(&other)),
        }
    }

    fn protection(&self) -> azul_storage_sdk::Protection {
        azul_storage_sdk::Protection::Os
    }
}

/// Connects to the storage service `service` with `login`. `folder:<path>` names a folder that
/// stands in for the service. The first connection to a service without an account makes one, with
/// `login` as the name of its first member. Another device joins with a code first (`join`).
///
/// # Errors
///
/// `InvalidConfig` or `LimitExceeded` for an argument the SDK refuses, `Locked` for an account this
/// device has not joined, `Unsupported` for a service this version cannot sign in to or for a
/// library built without the storage module, or the engine's error.
pub fn connect(service: AzString, login: AzString) -> Result<SyncClient, SyncError> {
    #[cfg(feature = "storage")]
    {
        SyncClient::connect_with(seams(), service.as_str(), login.as_str())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (service, login);
        Err(SyncError::no_engine())
    }
}

/// Joins the account of an invitation at the service `service`. A code works once. Afterwards this
/// device connects with `connect`.
///
/// # Errors
///
/// As `connect`; `InvalidConfig` for a text that is no join code, `Denied` for one that was used or
/// has expired.
pub fn join(service: AzString, join_code: AzString) -> Result<SyncClient, SyncError> {
    #[cfg(feature = "storage")]
    {
        SyncClient::join_with(seams(), service.as_str(), join_code.as_str())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (service, join_code);
        Err(SyncError::no_engine())
    }
}

/// Opens a link without an account. `password` is the one the link asks for. `agree_to_log` says
/// that you know that the maker of the link may see that you opened it.
///
/// # Errors
///
/// `InvalidConfig` for a text that is no link, `NotFound` for a link that is not there, `Denied`
/// with the reason for a link that does not open for you, `Unsupported` for a library built
/// without the storage module.
pub fn open(
    url: AzString,
    password: OptionString,
    agree_to_log: bool,
) -> Result<StorageSharedLink, SyncError> {
    #[cfg(feature = "storage")]
    {
        StorageSharedLink::open_with(seams(), url, password, agree_to_log)
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (url, password, agree_to_log);
        Err(SyncError::no_engine())
    }
}

/// A drive over a folder of this computer.
///
/// # Errors
///
/// `InvalidName` for an empty path, `Unsupported` for a library built without the storage
/// module, or the engine's error.
pub fn local(path: AzString) -> Result<StorageDrive, SyncError> {
    #[cfg(feature = "storage")]
    {
        StorageDrive::local_with(seams(), path.as_str())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = path;
        Err(SyncError::no_engine())
    }
}

/// A drive over an S3-compatible bucket. Nothing is sent until the first call on the drive. The files are in
/// the bucket as they are, under their names: a program that writes the bucket another way sees the same.
///
/// The connection is encrypted and needs a server with a hybrid (post-quantum) key exchange. One without is
/// refused, and the error names it. `http://` is taken for a server on this computer only.
///
/// # Errors
///
/// `InvalidConfig` for a setting that is wrong, `Unsupported` for a library built without the storage
/// module, or the engine's error.
pub fn s3(config: StorageS3Config) -> Result<StorageDrive, SyncError> {
    #[cfg(feature = "storage")]
    {
        StorageDrive::s3_with(seams(), &config)
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = config;
        Err(SyncError::no_engine())
    }
}

/// A drive whose files the host program keeps. Every call of the engine becomes a request to
/// `callback`, which answers it. With `serial` the requests take turns, so `callback` need not be
/// thread-safe. `callback` must not call the SDK on this drive. A library built without the
/// storage module gives a drive that holds nothing: every call on it answers `Unsupported`.
pub fn custom(data: RefAny, callback: StorageDriveCallback, serial: bool) -> StorageDrive {
    #[cfg(feature = "storage")]
    {
        StorageDrive::custom_with(seams(), data, callback, serial)
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (data, callback, serial);
        StorageDrive::default()
    }
}

/// Delivers the events of the passes of `folder` to `callback`: the plan, each file that starts
/// and each that ends. `callback` runs on the UI loop with a `StorageSyncEventResult` that its
/// `downcast` reads. A new callback replaces the old one. A library built without the storage
/// module never passes, so no event comes.
pub fn set_on_event(folder: &SyncFolder, data: RefAny, callback: ResumeCallback) {
    #[cfg(feature = "storage")]
    {
        folder.set_event_sink(std::sync::Arc::new(move |event| {
            let result = azul_storage_sdk::StorageSyncEventResult { event };
            let _ = azul_layout::request::complete(data.clone(), callback.clone(), result);
        }));
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (folder, data, callback);
    }
}
