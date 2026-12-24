//! What the tests of azproxy share: a key set, a `.sdt` file written with the writer of `azlin-sdt` from a few files, and a folder
//! drive to put it in.

use std::path::Path;

use azlin_sdt::{
    sdtfile::{self, Build, FileInput, OpenOptions, SdtFile},
    zip::Compress,
    BridgeKey, Content, Limits, OwnerKeys, Suite,
};
use azul_crypto::rng::OsRng;

use crate::relay::{
    backend::BackendKind,
    store::{RelayConfig, RelayMode},
};

pub const SITE: [u8; 16] = [0xa1; 16];

/// The host that the files of the tests are for.
pub const HOST: &str = "site.example.org";

/// The version of the program that the files of the tests are made for.
pub const PROGRAM: &str = env!("CARGO_PKG_VERSION");

/// The id of a server on the links between servers, made of one byte.
pub fn link(byte: u8) -> azlin_mesh::Id {
    link_beside(&azlin_sdt::text::hex(&[byte; 16]))
}

/// The id on the links of the server whose bridge key has the fingerprint `id`, for a test that opens no link.
pub fn link_beside(id: &str) -> azlin_mesh::Id {
    azlin_mesh::Id::parse(&id.repeat(3)).unwrap()
}

/// The id on the links of the server with this state folder.
pub fn link_of(store: &crate::store::Store) -> azlin_mesh::Id {
    azlin_mesh::Id::of(&store.link_key().unwrap().verify_keys())
}

pub struct Keyset {
    pub owner: OwnerKeys,
    pub bridge: BridgeKey,
}

pub fn keyset() -> Keyset {
    let mut rng = OsRng;
    Keyset { owner: OwnerKeys::generate(Suite::DEFAULT, &mut rng).unwrap(), bridge: BridgeKey::generate(Suite::DEFAULT, &mut rng).unwrap() }
}

/// What a file that a test wrote says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Written {
    /// The hash of `sdt.toml`: the root that records name.
    pub root: [u8; 32],
    pub site_id: [u8; 16],
    pub version: u64,
    pub publisher: [u8; 32],
}

/// The settings that `relay bind` writes for the MySQL database of an app.
pub fn database_of_an_app() -> RelayConfig {
    let address = Some("mysql://shop@db.example.net:3306/shop".to_string());
    RelayConfig { engine: BackendKind::MySql, mode: RelayMode::Text, address, secret_name: "DB_PASSWORD".to_string(), ..Default::default() }
}

/// The `sdt.toml` of the files of the tests, with the lines of `more` added at the end.
pub fn authored(more: &str) -> String {
    format!("format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"Test site\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n{more}")
}

/// A signed `.sdt` file of `site` at `version` holding `files`, with the `sdt.toml` of [`authored`] and `more` added to it.
pub fn container_with(keys: &Keyset, authored_text: &str, site: [u8; 16], version: u64, files: &[(&str, &[u8])]) -> (Vec<u8>, Written) {
    container_ending(keys, authored_text, site, version, files, 1_800_000_000, None)
}

/// [`container_with`] built at `built_at` and, when `until` is given, signed to be taken no later than that second.
pub fn container_ending(keys: &Keyset, authored_text: &str, site: [u8; 16], version: u64, files: &[(&str, &[u8])], built_at: u64, until: Option<u64>) -> (Vec<u8>, Written) {
    // A name that starts with variants/ is a copy of a file as it is; any other is a file of the site.
    let contents: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(path, bytes)| {
            let name = if path.starts_with("variants/") {
                (*path).to_string()
            } else {
                format!("files{}", if path.starts_with('/') { (*path).to_string() } else { format!("/{path}") })
            };
            (name, bytes.to_vec())
        })
        .collect();
    let items: Vec<FileInput<'_>> = contents.iter().map(|(name, bytes)| FileInput { name: name.clone(), content: bytes as &dyn Content, compress: Compress::Stored }).collect();
    let build = Build { authored: authored_text, version, built_at, until, generator: "azproxy test", site_id: site, program_version: PROGRAM };
    let (bytes, written) = sdtfile::write(Vec::new(), &build, &items, &keys.owner, &Limits::default(), &mut OsRng).unwrap();
    (bytes, Written { root: written.build_id, site_id: site, version, publisher: written.publisher })
}

/// A signed `.sdt` file of `site` at `version` holding `files`.
pub fn container(keys: &Keyset, site: [u8; 16], version: u64, files: &[(&str, &[u8])]) -> (Vec<u8>, Written) {
    container_with(keys, &authored(""), site, version, files)
}

/// A file that is opened, with the bytes it was opened from.
pub struct Opened {
    pub file: SdtFile,
    pub bytes: Vec<u8>,
}

impl Opened {
    /// The root that records name.
    pub fn root(&self) -> [u8; 32] {
        self.file.build_id
    }
}

/// The same file opened as a proxy opens it.
pub fn open(bytes: Vec<u8>, _keys: &Keyset) -> Opened {
    let file = sdtfile::open(&bytes, &OpenOptions { limits: Limits::default(), program_version: PROGRAM.to_string(), publisher: None }).unwrap();
    Opened { file, bytes }
}

/// Decodes an opened file into the folder `dest`, as a proxy does when it takes a file.
pub fn decode(opened: &Opened, dest: &Path) -> Result<crate::site::Decoded, azdrive_cli::tools::exit::Failure> {
    crate::site::decode(&opened.file, &opened.bytes, dest)
}

/// The files of a small site: a front page, a page in a folder, a style sheet, a 404 page.
pub fn small_site() -> Vec<(&'static str, &'static [u8])> {
    vec![("index.html", b"<h1>front</h1>"), ("docs/index.html", b"<h1>docs</h1>"), ("style.css", b"body{margin:0}"), ("404.html", b"<h1>not here</h1>")]
}

/// Puts `bytes` into the folder `drive` under `name` (made with the parent folders), with the date `stamp` (seconds since
/// 1970): two files that are put one after the other differ in their date, whatever their size.
pub fn put(drive: &Path, name: &str, bytes: &[u8], stamp: u64) {
    let path = drive.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(stamp)).unwrap();
}

/// A server of the sites in a folder, as far as the commands see it: it follows the plans that signed records left, and says what it gives.
pub struct Visited {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    turns: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Visited {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(turns) = self.turns.take() {
            let _ = turns.join();
        }
    }
}

pub fn visited(root: &Path) -> Visited {
    let proxy = crate::store::Store::new(root);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ended = stop.clone();
    let running = crate::serving::Running::take(&proxy);
    let turns = std::thread::spawn(move || {
        let _running = running;
        let mut holders: Vec<(String, Option<crate::serving::Holder>)> = Vec::new();
        while !ended.load(std::sync::atomic::Ordering::SeqCst) {
            for host in proxy.site_names() {
                let Ok(store) = proxy.site(&host) else { continue };
                let live = store.current().ok().flatten().and_then(|dir| crate::site::Site::load(&dir).ok());
                let shared = crate::server::Shared::new(live);
                let _ = crate::rollout::take(&store, &crate::limits::Limits::default(), &shared);
                if !holders.iter().any(|(name, _)| *name == host) {
                    holders.push((host.clone(), crate::serving::Holder::take(&store)));
                }
                if let Some((_, Some(holder))) = holders.iter_mut().find(|(name, _)| *name == host) {
                    holder.tell(crate::serving::Gives::of(&shared));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    Visited { stop, turns: Some(turns) }
}
