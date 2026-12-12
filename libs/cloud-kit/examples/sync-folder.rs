//! Sync a folder between devices: pair a local folder with a path in a space, and changes travel
//! both ways. This is the "sync-folder" use case of the Sync SDK page.
//!
//! The calls in `main` are the surface the C API of the SDK is to have: plain structs and enums, a
//! result with an error that carries a message, no generics, no traits. Below the line
//! `the SDK surface` they stand on azlin-cloud-kit, the real sync engine of the Azlin apps: the folder
//! scan, the index, the three-way merge. The bucket is a store in memory here, so the program
//! needs no account and no network; `SyncClient::connect` is where the SDK reaches the service.
//!
//! Run it from the root of the repository:
//!
//!     cargo run -p azlin-cloud-kit --example sync-folder

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
};

use azcloud_kit::{
    store::{Conditional, RemoteObject, RemoteStore},
    sync::{sync_to, LocalRoot, RunHooks, SyncOptions, SyncReport, Target},
    CloudError, CloudResult,
};

const SERVICE: &str = "storage.azlin.io";
const DEMO_LOGIN: &str = "demo-0000-0000";

fn main() -> Result<(), SyncError> {
    // Two folders of this computer stand for two devices: a laptop and a phone.
    let scratch = scratch_folder("sync-folder")?;
    let laptop_dir = scratch.join("laptop");
    let phone_dir = scratch.join("phone");
    write_file(&laptop_dir.join("todo.txt"), "buy milk\n")?;
    write_file(&laptop_dir.join("ideas/plan.txt"), "sync the notes\n")?;

    let client = SyncClient::connect(SERVICE, DEMO_LOGIN)?;
    let space = client.open_space("notes")?;
    let folder = space.add_sync_folder(&laptop_dir.to_string_lossy(), "notes", SyncMode::TwoWay)?;
    let status = folder.status()?;
    println!("waiting: {}, conflicts: {}", status.pending, status.conflicts);
    let report = folder.sync_now()?;
    println!("sent {} files", report.files_up);

    // The phone pairs the same path of the same space and receives the files.
    let phone = space.add_sync_folder(&phone_dir.to_string_lossy(), "notes", SyncMode::TwoWay)?;
    let phone_report = phone.sync_now()?;
    println!("received {} files, {} bytes", phone_report.files_down, phone_report.bytes_down);
    let todo = fs::read_to_string(phone_dir.join("todo.txt"))?;
    println!("on the phone: {}", todo.trim());
    if todo.trim() != "buy milk" || phone_report.files_down != 2 || !phone_report.conflicts.is_empty() {
        return Err(SyncError::new("the phone did not get the files of the laptop"));
    }

    // A change on the phone travels back.
    write_file(&phone_dir.join("todo.txt"), "buy milk and bread\n")?;
    phone.sync_now()?;
    folder.sync_now()?;
    let back = fs::read_to_string(laptop_dir.join("todo.txt"))?;
    println!("on the laptop: {}", back.trim());
    if back.trim() != "buy milk and bread" {
        return Err(SyncError::new("the change of the phone did not reach the laptop"));
    }

    fs::remove_dir_all(&scratch)?;
    Ok(())
}

fn write_file(path: &Path, text: &str) -> Result<(), SyncError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)?;
    Ok(())
}

fn scratch_folder(name: &str) -> Result<PathBuf, SyncError> {
    let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

// ---- the SDK surface ------------------------------------------------------------------------

/// What went wrong, as a sentence.
#[derive(Debug)]
pub struct SyncError {
    pub message: String,
}

impl SyncError {
    pub fn new(message: &str) -> SyncError {
        SyncError { message: message.to_string() }
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<CloudError> for SyncError {
    fn from(error: CloudError) -> SyncError {
        SyncError { message: error.to_string() }
    }
}

impl From<std::io::Error> for SyncError {
    fn from(error: std::io::Error) -> SyncError {
        SyncError { message: error.to_string() }
    }
}

/// How a folder and its path in the space follow each other. `UploadOnly` is a backup: the folder
/// is the source, and nothing that happens in the space changes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    TwoWay,
    UploadOnly,
}

/// What a run would move now.
pub struct SyncStatus {
    pub pending: u64,
    pub conflicts: u64,
}

/// What a run moved. The field names are those of the SDK's `StorageSyncReport`; a run of the SDK
/// reports more than this program reads.
pub struct StorageSyncReport {
    pub files_up: u64,
    pub bytes_up: u64,
    pub files_down: u64,
    pub bytes_down: u64,
    pub conflicts: Vec<String>,
}

/// The connection to the storage service.
pub struct SyncClient {
    cloud: Arc<Cloud>,
}

impl SyncClient {
    /// Connects to `service` with a login. The program has no account to open, so the store is
    /// one in memory that every space of this client shares.
    pub fn connect(service: &str, login: &str) -> Result<SyncClient, SyncError> {
        if service.is_empty() || login.is_empty() {
            return Err(SyncError::new("a service and a login are needed"));
        }
        Ok(SyncClient { cloud: Arc::new(Cloud::default()) })
    }

    pub fn open_space(&self, name: &str) -> Result<StorageSpace, SyncError> {
        if name.is_empty() || name.contains('/') {
            return Err(SyncError::new("the name of a space is one word"));
        }
        Ok(StorageSpace { cloud: Arc::clone(&self.cloud), name: name.to_string() })
    }
}

/// A space: a part of the storage with its own files.
pub struct StorageSpace {
    cloud: Arc<Cloud>,
    name: String,
}

impl StorageSpace {
    /// Pairs the folder `local_path` of this device with `path` in the space.
    pub fn add_sync_folder(
        &self,
        local_path: &str,
        path: &str,
        mode: SyncMode,
    ) -> Result<SyncFolder, SyncError> {
        let local = PathBuf::from(local_path);
        fs::create_dir_all(&local)?;
        // The engine keeps what it knows of a folder in an index file, beside the folder.
        let state = local.with_extension("sync");
        fs::create_dir_all(&state)?;
        let device = local
            .file_name()
            .map_or_else(|| "device".to_string(), |n| n.to_string_lossy().into_owned());
        Ok(SyncFolder {
            cloud: Arc::clone(&self.cloud),
            space: self.name.clone(),
            prefix: format!("{}/{}", self.name, path.trim_matches('/')),
            local,
            index: state.join("index.json"),
            device,
            mode,
        })
    }
}

/// A folder paired with a path of a space.
pub struct SyncFolder {
    cloud: Arc<Cloud>,
    space: String,
    prefix: String,
    local: PathBuf,
    index: PathBuf,
    device: String,
    mode: SyncMode,
}

impl SyncFolder {
    /// What a run would move now. Nothing is moved.
    pub fn status(&self) -> Result<SyncStatus, SyncError> {
        let report = self.run(true)?;
        let moves = report.files_up + report.files_down + report.deleted_here + report.deleted_there;
        Ok(SyncStatus { pending: moves as u64, conflicts: report.conflicts.len() as u64 })
    }

    /// Moves the changes now, both ways.
    pub fn sync_now(&self) -> Result<StorageSyncReport, SyncError> {
        let report = self.run(false)?;
        Ok(StorageSyncReport {
            files_up: report.files_up as u64,
            bytes_up: report.bytes_up,
            files_down: report.files_down as u64,
            bytes_down: report.bytes_down,
            conflicts: report.conflicts,
        })
    }

    fn run(&self, dry_run: bool) -> Result<SyncReport, SyncError> {
        let mut options = SyncOptions::new(&self.prefix, &self.space, &self.device)?;
        options.dry_run = dry_run;
        let hooks = RunHooks { backup: self.mode == SyncMode::UploadOnly, ..RunHooks::default() };
        let root = LocalRoot::folder(&self.local);
        let store: &dyn RemoteStore = &*self.cloud;
        Ok(sync_to(Target::Index(store), &root, &self.index, &options, &hooks)?)
    }
}

/// The bucket of the demo: objects in memory with an entity tag each, as an S3 bucket has them.
/// `put_if` is the compare-and-swap the sync commits its index with.
#[derive(Default)]
struct Cloud {
    objects: Mutex<BTreeMap<String, Stored>>,
    tags: AtomicU64,
}

struct Stored {
    bytes: Vec<u8>,
    etag: String,
}

impl Cloud {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Stored>> {
        self.objects.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next_etag(&self) -> String {
        (self.tags.fetch_add(1, Ordering::SeqCst) + 1).to_string()
    }
}

impl RemoteStore for Cloud {
    fn get_unless(&self, key: &str, etag: Option<&str>) -> CloudResult<Conditional> {
        Ok(match self.lock().get(key) {
            None => Conditional::NotFound,
            Some(object) if etag == Some(object.etag.as_str()) => Conditional::NotModified,
            Some(object) => Conditional::Found {
                body: object.bytes.clone(),
                etag: Some(object.etag.clone()),
            },
        })
    }

    fn fetch(&self, key: &str, _size: u64) -> CloudResult<Option<Vec<u8>>> {
        Ok(self.lock().get(key).map(|object| object.bytes.clone()))
    }

    fn put(&self, key: &str, data: &[u8]) -> CloudResult<String> {
        let etag = self.next_etag();
        self.lock()
            .insert(key.to_string(), Stored { bytes: data.to_vec(), etag: etag.clone() });
        Ok(etag)
    }

    fn put_if(
        &self,
        key: &str,
        data: &[u8],
        if_match: Option<&str>,
    ) -> CloudResult<Option<String>> {
        let mut objects = self.lock();
        let current = objects.get(key).map(|object| object.etag.as_str());
        let wins = match (current, if_match) {
            (None, None) => true,
            (Some(have), Some(want)) => have == want,
            _ => false,
        };
        if !wins {
            return Ok(None);
        }
        let etag = self.next_etag();
        objects.insert(key.to_string(), Stored { bytes: data.to_vec(), etag: etag.clone() });
        Ok(Some(etag))
    }

    fn head(&self, key: &str) -> CloudResult<Option<u64>> {
        Ok(self.lock().get(key).map(|object| object.bytes.len() as u64))
    }

    fn delete(&self, key: &str) -> CloudResult<()> {
        self.lock().remove(key);
        Ok(())
    }

    fn list(&self, prefix: &str) -> CloudResult<Vec<RemoteObject>> {
        Ok(self
            .lock()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, object)| RemoteObject {
                key: key.clone(),
                size: object.bytes.len() as u64,
                modified: None,
            })
            .collect())
    }
}
