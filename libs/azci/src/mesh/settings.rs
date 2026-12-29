//! The settings of the mesh and the disk maximum, in the file the AzCI folder already has: `ci.toml` (the `[lan]` and
//! `[metrics]` tables are its other readers).
//!
//! ```toml
//! [disk]
//! max_mb = 20480          # the disk maximum of this machine, in MiB
//! [mesh]
//! relay = "https://..."   # a relay of your own; absent: none (no public relay is ever asked)
//! request_minutes = 10    # how long a request to join stays open (1 to 60)
//! port = 7477             # the UDP port the listener service uses (1024 to 65535)
//! notify = true           # the window tells the system when a machine wants to join (false: the panel only)
//! [jobs]
//! keep_failed = 3         # the work folders of this many failed, cancelled or lost jobs stay (0 to 100)
//! max_mb = 8192           # the work folders of finished jobs together stay under this size, the oldest go first
//! [tools]
//! compiled_modules = "signed"  # "signed": a compiled module of the store is placed when the signed list names it; "local": every module is compiled here
//! list_days = 30          # the modules of a signed list are used for this many days after its issue (1 to 365)
//! [storage]
//! location = "drive:ci-logs"   # where the logs of jobs are kept besides this machine: drive:FOLDER or the whole path of a folder
//! when_full = "evict"     # over [jobs] max_mb: "evict" removes the oldest files, "fail" refuses a new job
//! [logs]
//! passed_minutes = 10     # the log of a passed job stays this long after its end (1 to 5256000)
//! failed_days = 7         # the log of a failed, cancelled or lost job stays this long (1 to 3650)
//! stream = "all"          # which logs go to the storage location: "all", "failed" or "none"
//! stream_kinds = ["generator", "builder", "runner", "publisher"]  # the classes of commands whose logs go there
//! important = ["warning"] # words that mark a line as important, besides error, FAILED and panicked
//! shorten = 0             # a finished log keeps this many of its last lines and every important line; 0 keeps all
//! ```
//!
//! The disk maximum stays the environment variable `AZCI_CACHE_MAX_MB` first (`cache::default_limit` asks it before
//! it comes here), then this file, then a tenth of the disk. A value out of range is brought into it and told on
//! stderr; a file that is no TOML is told and left alone. Nothing here crashes.

use std::{fs, path::Path};

use crate::job::Store;

/// The smallest disk maximum a setting may name, in MiB: a job's files and a tool do not fit below it.
pub const MIN_DISK_MB: u64 = 512;
/// The most of the disk the maximum may be, in percent.
pub const MAX_DISK_PERCENT: u64 = 90;
/// How long a request to join stays open, in minutes, when `ci.toml` says nothing.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub const REQUEST_MINUTES: u64 = 10;
/// The most a setting may make it, in minutes.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub const REQUEST_MAX_MINUTES: u64 = 60;

/// The UDP port the listener of a machine uses when `ci.toml` names none: the same number on every machine, so that a rule of a
/// firewall and the line that `install` prints stay the same from one start to the next.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub const LISTENER_PORT: u16 = 7477;
/// The lowest port a setting may name: the ports below it belong to the system.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub const LEAST_PORT: u16 = 1024;

/// What the file says. `None`: not set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub disk_max_mb: Option<u64>,
    /// `[disk] keep_free_mb`: how much of the disk stays free (`disk_guard.rs`).
    pub disk_keep_free_mb: Option<u64>,
    pub relay: Option<String>,
    pub request_minutes: Option<u64>,
    /// `[mesh] notify`: false keeps the window from posting a system notification when a machine wants to join.
    pub notify: Option<bool>,
    /// `[mesh] port`: the UDP port of the listener service.
    pub port: Option<u16>,
    /// `[mesh] keys`: where the person wants the keys of this machine (see `net::custody`).
    pub keys: Option<KeysIn>,
    /// `[jobs] keep_failed`: how many failed jobs keep their work folder.
    pub jobs_keep_failed: Option<u64>,
    /// `[jobs] max_mb`: the size the work folders of finished jobs stay under.
    pub jobs_max_mb: Option<u64>,
    /// `[jobs] third_party`: whether the person asked for native jobs of repositories that are not the owner's. The node refuses them all the same
    /// (`native_policy::may_start_natively`) and says so where the option is set.
    pub jobs_third_party: Option<bool>,
    /// `[jobs] engine_lock`: `off` lets the engine of WASM jobs run without its lock (`engine_lock.rs`). For a machine that runs only its owner's code.
    pub jobs_engine_lock: Option<crate::engine_lock::Setting>,
    /// `[cache] lane`: `wasm` on a node that compiles in the WASM lane only, `native` on one that compiles natively. The entries this
    /// node makes name it.
    pub cache_lane: Option<String>,
    /// `[cache] peer_trust`: `owner` lets the entries of a peer count as they are while no pool list is set up. Else they are judged by
    /// the pool rules.
    pub cache_peer_trust: Option<String>,
    /// `[tools] compiled_modules`: `signed` or `local` (see `tools_list`).
    pub tools_modules: Option<ModuleSource>,
    /// `[tools] list_days`: how many days after its issue the modules of a signed list are used.
    pub tools_list_days: Option<u64>,
    /// `[tools] tool_days`: how many days after its issue the tool lines of a signed list are used by a machine that requires a list.
    pub tools_tool_days: Option<u64>,
    /// `[tools] require_list`: true takes a tool of the store only on a signed list that verified and is in date.
    pub tools_require_list: Option<bool>,
    /// `[storage] location`: where the logs of jobs are kept besides this machine, `drive:FOLDER` or the whole path of a folder.
    pub storage_location: Option<String>,
    /// `[storage] when_full`: what happens over `[jobs] max_mb`.
    pub storage_when_full: Option<WhenFull>,
    /// `[storage] keep_days`: how many days azci's files stay in the places a person named; 0 or no line keeps them.
    pub storage_keep_days: Option<u64>,
    /// `[jobs] runs_days`: how many days the logs and the artifacts of a workflow run stay on this machine.
    pub jobs_runs_days: Option<u64>,
    /// `[logs] passed_minutes`: how long the log of a passed job stays after its end.
    pub logs_passed_minutes: Option<u64>,
    /// `[logs] failed_days`: how long the log of a failed, cancelled or lost job stays after its end.
    pub logs_failed_days: Option<u64>,
    /// `[logs] stream`: which logs go to the storage location.
    pub logs_stream: Option<Stream>,
    /// `[logs] stream_kinds`: the classes of commands whose logs go to the storage location, by name.
    pub logs_stream_kinds: Option<Vec<String>>,
    /// `[logs] important`: words that mark a line as important, besides the three that are built in.
    pub logs_important: Vec<String>,
    /// `[logs] shorten`: how many of its last lines a finished log keeps; 0 keeps the whole log.
    pub logs_shorten: Option<u64>,
}

/// Where the keys of a machine are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysIn {
    /// In the keyring of the system.
    Keyring,
    /// In files with mode 0600.
    File,
}

impl KeysIn {
    #[cfg_attr(not(feature = "mesh"), allow(dead_code))]
    pub fn name(self) -> &'static str {
        match self {
            KeysIn::Keyring => "keyring",
            KeysIn::File => "file",
        }
    }

    pub fn parse(name: &str) -> Option<KeysIn> {
        [KeysIn::Keyring, KeysIn::File].into_iter().find(|place| place.name() == name)
    }
}

/// What happens when the files of finished jobs are over `[jobs] max_mb`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhenFull {
    /// The oldest files go: work folders and logs first, the logs a person read last.
    #[default]
    Evict,
    /// The files stay and a new job is refused.
    Fail,
}

impl WhenFull {
    pub fn name(self) -> &'static str {
        match self {
            WhenFull::Evict => "evict",
            WhenFull::Fail => "fail",
        }
    }

    pub fn parse(name: &str) -> Option<WhenFull> {
        [WhenFull::Evict, WhenFull::Fail].into_iter().find(|w| w.name() == name)
    }
}

/// Which logs go to the storage location.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stream {
    /// Every log, while its job runs and at its end.
    #[default]
    All,
    /// The log of a job that failed, at its end.
    Failed,
    /// Logs stay on this machine.
    None,
}

impl Stream {
    pub fn name(self) -> &'static str {
        match self {
            Stream::All => "all",
            Stream::Failed => "failed",
            Stream::None => "none",
        }
    }

    pub fn parse(name: &str) -> Option<Stream> {
        [Stream::All, Stream::Failed, Stream::None].into_iter().find(|s| s.name() == name)
    }
}

/// The most words `[logs] important` adds; the rest are named in the diagnostic and left out.
pub const MOST_IMPORTANT_WORDS: usize = 32;
/// The longest word of `[logs] important`, in bytes.
pub const LONGEST_IMPORTANT_WORD: usize = 64;
/// The longest `[storage] location`, in bytes.
pub const LONGEST_LOCATION: usize = 300;

/// Whether `text` is a storage location: `drive:FOLDER`, or the whole path of a folder. A location is one line of at most
/// [`LONGEST_LOCATION`] bytes with no quote and no backslash, so that it is written to `ci.toml` as it is.
pub fn is_location(text: &str) -> bool {
    let plain = !text.is_empty() && text.len() <= LONGEST_LOCATION && !text.chars().any(|c| c.is_control() || c == '"' || c == '\\');
    let drive = text.strip_prefix("drive:").is_some_and(|folder| !folder.trim_matches('/').is_empty());
    plain && (drive || (!text.contains("://") && Path::new(text).is_absolute()))
}

/// A word of `[logs] important`: printable ASCII with no quote and no backslash, at most [`LONGEST_IMPORTANT_WORD`] bytes.
pub fn is_important_word(word: &str) -> bool {
    !word.is_empty() && word.len() <= LONGEST_IMPORTANT_WORD && word.bytes().all(|b| (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\')
}

/// Where the compiled modules of a job come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleSource {
    /// A module of the tool store is placed when the signed list names it.
    Signed,
    /// Every module is compiled on this machine.
    Local,
}

/// The file: `ci.toml` in the AzCI folder.
pub fn file(store: &Store) -> std::path::PathBuf {
    store.root.join("ci.toml")
}

/// Reads the settings of `text`. `name` is for the diagnostics.
pub fn parse(text: &str, name: &str) -> Settings {
    let mut settings = Settings::default();
    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(why) => {
            eprintln!("AzCI: {name}: {why}");
            return settings;
        }
    };
    if let Some(disk) = table.get("disk").and_then(toml::Value::as_table) {
        match disk.get("max_mb").map(toml::Value::as_integer) {
            Some(Some(mb)) if mb > 0 => settings.disk_max_mb = Some(mb as u64),
            Some(_) => eprintln!("AzCI: {name}: [disk] max_mb must be a whole number of MiB above 0, ignored"),
            None => {}
        }
        match disk.get("keep_free_mb").map(toml::Value::as_integer) {
            Some(Some(mb)) if mb >= 0 => settings.disk_keep_free_mb = Some(mb as u64),
            Some(_) => eprintln!("AzCI: {name}: [disk] keep_free_mb must be a whole number of MiB, ignored"),
            None => {}
        }
    }
    if let Some(jobs) = table.get("jobs").and_then(toml::Value::as_table) {
        match jobs.get("keep_failed").map(toml::Value::as_integer) {
            Some(Some(n)) if n >= 0 => settings.jobs_keep_failed = Some(n as u64),
            Some(_) => eprintln!("AzCI: {name}: [jobs] keep_failed must be a whole number from 0 to 100, ignored"),
            None => {}
        }
        match jobs.get("runs_days").map(toml::Value::as_integer) {
            Some(Some(n)) if (1..=3650).contains(&n) => settings.jobs_runs_days = Some(n as u64),
            Some(_) => eprintln!("AzCI: {name}: [jobs] runs_days must be a whole number from 1 to 3650, ignored"),
            None => {}
        }
        match jobs.get("third_party").map(toml::Value::as_bool) {
            Some(Some(on)) => {
                if on {
                    eprintln!("AzCI: {}", crate::native_policy::third_party_option_line(name));
                }
                settings.jobs_third_party = Some(on);
            }
            Some(None) => eprintln!("AzCI: {name}: [jobs] third_party must be true or false, ignored"),
            None => {}
        }
        match jobs.get("engine_lock").map(|v| v.as_str().and_then(crate::engine_lock::Setting::parse)) {
            Some(Some(setting)) => settings.jobs_engine_lock = Some(setting),
            Some(None) => eprintln!("AzCI: {name}: [jobs] engine_lock is \"on\" or \"off\", ignored: the lock stays on"),
            None => {}
        }
        match jobs.get("max_mb").map(toml::Value::as_integer) {
            Some(Some(mb)) if mb > 0 => settings.jobs_max_mb = Some(mb as u64),
            Some(_) => eprintln!("AzCI: {name}: [jobs] max_mb must be a whole number of MiB above 0, ignored"),
            None => {}
        }
    }
    if let Some(cache) = table.get("cache").and_then(toml::Value::as_table) {
        match cache.get("lane").map(toml::Value::as_str) {
            Some(Some(lane)) if crate::cache::NODE_LANES.contains(&lane) => settings.cache_lane = Some(lane.to_string()),
            Some(_) => eprintln!("AzCI: {name}: [cache] lane is \"wasm\" or \"native\", ignored"),
            None => {}
        }
        match cache.get("peer_trust").map(toml::Value::as_str) {
            Some(Some("owner")) => settings.cache_peer_trust = Some("owner".to_string()),
            Some(_) => eprintln!("AzCI: {name}: [cache] peer_trust is \"owner\", ignored"),
            None => {}
        }
    }
    if let Some(tools) = table.get("tools").and_then(toml::Value::as_table) {
        match tools.get("compiled_modules").map(toml::Value::as_str) {
            Some(Some("signed")) => settings.tools_modules = Some(ModuleSource::Signed),
            Some(Some("local")) => settings.tools_modules = Some(ModuleSource::Local),
            Some(_) => eprintln!("AzCI: {name}: [tools] compiled_modules is \"signed\" or \"local\", ignored"),
            None => {}
        }
        match tools.get("list_days").map(toml::Value::as_integer) {
            Some(Some(days)) if (1..=crate::tools_list::MOST_LIST_DAYS as i64).contains(&days) => settings.tools_list_days = Some(days as u64),
            Some(_) => eprintln!("AzCI: {name}: [tools] list_days must be a whole number from 1 to {}, ignored", crate::tools_list::MOST_LIST_DAYS),
            None => {}
        }
        match tools.get("tool_days").map(toml::Value::as_integer) {
            Some(Some(days)) if (1..=crate::tools_list::MOST_LIST_DAYS as i64).contains(&days) => settings.tools_tool_days = Some(days as u64),
            Some(_) => eprintln!("AzCI: {name}: [tools] tool_days must be a whole number from 1 to {}, ignored", crate::tools_list::MOST_LIST_DAYS),
            None => {}
        }
        match tools.get("require_list").map(toml::Value::as_bool) {
            Some(Some(on)) => settings.tools_require_list = Some(on),
            Some(None) => eprintln!("AzCI: {name}: [tools] require_list must be true or false, ignored"),
            None => {}
        }
    }
    if let Some(storage) = table.get("storage").and_then(toml::Value::as_table) {
        match storage.get("location").map(toml::Value::as_str) {
            Some(Some(location)) if is_location(location) => settings.storage_location = Some(location.to_string()),
            // `location = ""` is how `azci set storage-location off` says no location
            Some(Some("")) => {}
            Some(_) => eprintln!("AzCI: {name}: [storage] location is drive:FOLDER or the whole path of a folder, ignored"),
            None => {}
        }
        match storage.get("keep_days").map(toml::Value::as_integer) {
            Some(Some(days)) if (0..=3650).contains(&days) => settings.storage_keep_days = Some(days as u64),
            Some(_) => eprintln!("AzCI: {name}: [storage] keep_days must be a whole number from 0 to 3650, ignored"),
            None => {}
        }
        match storage.get("when_full").map(|v| v.as_str().and_then(WhenFull::parse)) {
            Some(Some(when)) => settings.storage_when_full = Some(when),
            Some(None) => eprintln!("AzCI: {name}: [storage] when_full is \"evict\" or \"fail\", ignored"),
            None => {}
        }
    }
    if let Some(logs) = table.get("logs").and_then(toml::Value::as_table) {
        match logs.get("passed_minutes").map(toml::Value::as_integer) {
            Some(Some(minutes)) if minutes > 0 => settings.logs_passed_minutes = Some(minutes as u64),
            Some(_) => eprintln!("AzCI: {name}: [logs] passed_minutes must be a whole number of minutes above 0, ignored"),
            None => {}
        }
        match logs.get("failed_days").map(toml::Value::as_integer) {
            Some(Some(days)) if days > 0 => settings.logs_failed_days = Some(days as u64),
            Some(_) => eprintln!("AzCI: {name}: [logs] failed_days must be a whole number of days above 0, ignored"),
            None => {}
        }
        match logs.get("stream").map(|v| v.as_str().and_then(Stream::parse)) {
            Some(Some(stream)) => settings.logs_stream = Some(stream),
            Some(None) => eprintln!("AzCI: {name}: [logs] stream is \"all\", \"failed\" or \"none\", ignored"),
            None => {}
        }
        match logs.get("stream_kinds").map(|v| words_of(v, crate::step_class::Class::ALL.len(), &|word| crate::step_class::Class::ALL.iter().any(|c| c.name() == word))) {
            Some(Some(kinds)) if !kinds.is_empty() => settings.logs_stream_kinds = Some(kinds),
            Some(_) => eprintln!("AzCI: {name}: [logs] stream_kinds is a list of one to four of generator, builder, runner and publisher, ignored"),
            None => {}
        }
        match logs.get("important").map(|v| (v.as_array().map_or(0, Vec::len), words_of(v, usize::MAX, &is_important_word))) {
            Some((count, Some(mut words))) => {
                if count > MOST_IMPORTANT_WORDS {
                    eprintln!("AzCI: {name}: [logs] important holds {count} words, the first {MOST_IMPORTANT_WORDS} are used");
                    words.truncate(MOST_IMPORTANT_WORDS);
                }
                settings.logs_important = words;
            }
            Some((_, None)) => eprintln!("AzCI: {name}: [logs] important is a list of words of at most {LONGEST_IMPORTANT_WORD} ASCII characters, ignored"),
            None => {}
        }
        match logs.get("shorten").map(toml::Value::as_integer) {
            Some(Some(lines)) if lines >= 0 => settings.logs_shorten = Some(lines as u64),
            Some(_) => eprintln!("AzCI: {name}: [logs] shorten must be a whole number of lines, 0 or above, ignored"),
            None => {}
        }
    }
    if let Some(mesh) = table.get("mesh").and_then(toml::Value::as_table) {
        match mesh.get("request_minutes").map(toml::Value::as_integer) {
            Some(Some(minutes)) if minutes > 0 => settings.request_minutes = Some(minutes as u64),
            Some(_) => eprintln!("AzCI: {name}: [mesh] request_minutes must be a whole number of minutes above 0, ignored"),
            None => {}
        }
        match mesh.get("notify").map(toml::Value::as_bool) {
            Some(Some(on)) => settings.notify = Some(on),
            Some(None) => eprintln!("AzCI: {name}: [mesh] notify must be true or false, ignored"),
            None => {}
        }
        match mesh.get("port").map(toml::Value::as_integer) {
            Some(Some(port)) if (i64::from(LEAST_PORT)..=i64::from(u16::MAX)).contains(&port) => settings.port = Some(port as u16),
            Some(_) => eprintln!("AzCI: {name}: [mesh] port must be a whole number from {LEAST_PORT} to {}, ignored", u16::MAX),
            None => {}
        }
        match mesh.get("keys").map(|v| v.as_str().and_then(KeysIn::parse)) {
            Some(Some(place)) => settings.keys = Some(place),
            Some(None) => eprintln!("AzCI: {name}: [mesh] keys is keyring or file, ignored"),
            None => {}
        }
        if let Some(relay) = mesh.get("relay").and_then(toml::Value::as_str) {
            if relay.is_empty() {
                // `relay = ""` is how `azci mesh set relay off` says no relay
            } else if relay.starts_with("https://") && relay.len() <= 300 {
                settings.relay = Some(relay.to_string());
            } else {
                eprintln!("AzCI: {name}: [mesh] relay must be an https:// address of at most 300 characters, ignored");
            }
        }
    }
    settings
}

/// A list of words of `ci.toml`: at most `most` of them, each one that `good` takes. `None` for anything else.
fn words_of(value: &toml::Value, most: usize, good: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let items = value.as_array()?;
    let words: Vec<String> = items.iter().filter_map(toml::Value::as_str).filter(|word| good(word)).map(str::to_string).collect();
    (words.len() == items.len() && words.len() <= most).then_some(words)
}

/// The text of the `ci.toml` in `root`, for everything that reads this file; `None` when there is none. A file that is there and cannot be read,
/// or is no TOML, is an error: somebody has set something in it, and nobody can say what.
pub fn text_in(root: &Path) -> Result<Option<String>, String> {
    let path = root.join("ci.toml");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        // a link to a file that is gone is there
        Err(why) if why.kind() == std::io::ErrorKind::NotFound && fs::symlink_metadata(&path).is_err() => return Ok(None),
        Err(why) => return Err(format!("{}: {why}", path.display())),
    };
    match text.parse::<toml::Table>() {
        Ok(_) => Ok(Some(text)),
        Err(why) => Err(format!("{}: {why}", path.display())),
    }
}

impl Settings {
    /// What counts while the `ci.toml` cannot be read: nothing that the person may have asked to keep goes, and the keys stay where they are.
    fn unread() -> Settings {
        Settings {
            keys: Some(KeysIn::File),
            storage_when_full: Some(WhenFull::Fail),
            jobs_keep_failed: Some(100),
            jobs_runs_days: Some(3650),
            logs_passed_minutes: Some(crate::log_keep::MOST_PASSED_MINUTES),
            logs_failed_days: Some(crate::log_keep::MOST_FAILED_DAYS),
            ..Settings::default()
        }
    }

    /// Whether the window posts a notification when a machine wants to join (on unless the file says false).
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn notifications_on(&self) -> bool {
        self.notify.unwrap_or(true)
    }

    /// The UDP port of the listener service: the setting, else [`LISTENER_PORT`].
    #[cfg_attr(not(feature = "mesh"), allow(dead_code))]
    pub fn listener_port(&self) -> u16 {
        self.port.unwrap_or(LISTENER_PORT)
    }

    /// How long a request to join stays open, in minutes: the setting brought into 1 to [`REQUEST_MAX_MINUTES`] (and said
    /// on stderr when it was brought), else [`REQUEST_MINUTES`].
    #[cfg_attr(not(feature = "mesh"), allow(dead_code))]
    pub fn request_minutes(&self) -> u64 {
        match self.request_minutes {
            None => REQUEST_MINUTES,
            Some(minutes) if minutes > REQUEST_MAX_MINUTES => {
                eprintln!("AzCI: [mesh] request_minutes {minutes} is over the most, {REQUEST_MAX_MINUTES}; using {REQUEST_MAX_MINUTES}");
                REQUEST_MAX_MINUTES
            }
            Some(minutes) => minutes,
        }
    }
}

/// The settings of this machine. A file that cannot be read is said, and then nothing of azci's is cleaned up ([`Settings::unread`]).
pub fn load(store: &Store) -> Settings {
    match text_in(&store.root) {
        Ok(Some(text)) => parse(&text, &file(store).display().to_string()),
        Ok(None) => Settings::default(),
        Err(why) => {
            eprintln!("AzCI: {why}: no setting of this file counts, and nothing is cleaned up until it can be read");
            Settings::unread()
        }
    }
}

/// Where the person wants the keys of this machine. A `ci.toml` that is there and cannot be read may say `file`, so it does.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub fn keys_choice(store: &Store) -> Option<KeysIn> {
    match text_in(&store.root) {
        Ok(Some(text)) => parse(&text, &file(store).display().to_string()).keys,
        Ok(None) => None,
        Err(_) => Settings::unread().keys,
    }
}

/// The lane `[cache] lane` of the `ci.toml` of this machine names; `None` when the file names none.
pub fn cache_lane_setting() -> Option<String> {
    Store::open_default().ok().and_then(|store| load(&store).cache_lane)
}

/// The value `[cache] peer_trust` of the `ci.toml` of this machine names (`owner`); `None` when the file names none.
pub fn cache_peer_trust_setting() -> Option<String> {
    Store::open_default().ok().and_then(|store| load(&store).cache_peer_trust)
}

/// The total size of the disk `dir` is on, in KB (`df -Pk`).
pub fn disk_total_kb(dir: &Path) -> Option<u64> {
    disk_columns(dir).map(|(total, _)| total)
}

/// The free space of the disk `dir` is on, in KB.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub fn disk_free_kb(dir: &Path) -> Option<u64> {
    disk_columns(dir).map(|(_, free)| free)
}

fn disk_columns(dir: &Path) -> Option<(u64, u64)> {
    let mut at = dir;
    while !at.exists() {
        at = at.parent()?;
    }
    crate::system::disk_kb(at)
}

/// A disk maximum in MiB brought into its range for the disk `dir` is on: the floor, and 90 percent of the disk. The
/// second item says what was changed.
pub fn clamp_disk_mb(mb: u64, dir: &Path) -> (u64, Option<String>) {
    if mb < MIN_DISK_MB {
        return (MIN_DISK_MB, Some(format!("the disk maximum {mb} MiB is below the floor of {MIN_DISK_MB} MiB; {MIN_DISK_MB} MiB is used")));
    }
    if let Some(total_kb) = disk_total_kb(dir) {
        let ceiling = total_kb / 1024 / 100 * MAX_DISK_PERCENT;
        if ceiling >= MIN_DISK_MB && mb > ceiling {
            return (ceiling, Some(format!("the disk maximum {mb} MiB is over {MAX_DISK_PERCENT} percent of this disk; {ceiling} MiB is used")));
        }
    }
    (mb, None)
}

/// The disk maximum from `ci.toml`, in MiB, already in its range. Tells what it changed on stderr. `None`: not set.
/// Called by `cache::default_limit` after the environment variable and before the tenth of the disk.
pub fn disk_max_mb_setting() -> Option<u64> {
    let store = Store::open_default().ok()?;
    let mb = load(&store).disk_max_mb?;
    let (mb, note) = clamp_disk_mb(mb, &store.root);
    if let Some(note) = note {
        eprintln!("AzCI: {note}");
    }
    Some(mb)
}

/// The text of `ci.toml` with `key = value` in the table `[table]`: the key is replaced when it is there, else added at
/// the end of the table, else a table is added at the end of the file. Nothing else changes.
pub fn with_value(text: &str, table: &str, key: &str, value: &str) -> String {
    let header = format!("[{table}]");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut start = None;
    for (at, line) in lines.iter().enumerate() {
        if line.trim() == header {
            start = Some(at);
            break;
        }
    }
    let new_line = format!("{key} = {value}");
    match start {
        Some(start) => {
            let mut end = lines.len();
            for (at, line) in lines.iter().enumerate().skip(start + 1) {
                if line.trim_start().starts_with('[') {
                    end = at;
                    break;
                }
            }
            let mut found = None;
            for (at, line) in lines.iter().enumerate().take(end).skip(start + 1) {
                let name = line.split('=').next().unwrap_or("").trim();
                if name == key && line.contains('=') {
                    found = Some(at);
                    break;
                }
            }
            match found {
                Some(at) => lines[at] = new_line,
                None => {
                    // after the last line of the table that is not empty
                    let mut at = end;
                    while at > start + 1 && lines[at - 1].trim().is_empty() {
                        at -= 1;
                    }
                    lines.insert(at, new_line);
                }
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(header);
            lines.push(new_line);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Writes `key = value` into `[table]` of `ci.toml`. The file is written whole or not at all, one writer after the other, and a file that cannot be
/// read stays as it is: whatever is in it would be lost.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub fn set(store: &Store, table: &str, key: &str, value: &str) -> Result<(), String> {
    let path = file(store);
    crate::fsio::locked(&path, || {
        let before = text_in(&store.root).map_err(|why| format!("{why}; nothing was written: mend this file or move it away first"))?.unwrap_or_default();
        let after = with_value(&before, table, key, value);
        if after.parse::<toml::Table>().is_err() {
            return Err(format!("{} would not be TOML after the change; nothing was written", path.display()));
        }
        crate::fsio::write_whole(&path, after)
    })
}

/// `20G`, `20480`, `512M`: a size in MiB. Whole numbers only; the unit is M (default) or G or T, also written MB, MiB, GB, GiB, TB, TiB.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub fn parse_size_mb(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => text.split_at(at),
        None => (text, ""),
    };
    let number: u64 = digits.parse().map_err(|_| format!("{text:?} is not a size: write 20480, 512M or 20G"))?;
    let times = match unit.to_ascii_uppercase().as_str() {
        "" | "M" | "MB" | "MIB" => 1,
        "G" | "GB" | "GIB" => 1024,
        "T" | "TB" | "TIB" => 1024 * 1024,
        _ => return Err(format!("{text:?} is not a size: write 20480, 512M or 20G")),
    };
    number.checked_mul(times).ok_or_else(|| format!("{text:?} is too large"))
}

/// Where the disk maximum of this machine comes from, in words: the variable, `ci.toml` or the default.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub fn disk_max_source(store: &Store) -> &'static str {
    let from_env = std::env::var("AZCI_CACHE_MAX_MB").ok().and_then(|v| v.parse::<u64>().ok()).is_some();
    if from_env {
        "the variable AZCI_CACHE_MAX_MB"
    } else if load(store).disk_max_mb.is_some() {
        "[disk] max_mb of ci.toml"
    } else {
        "the default: a tenth of the disk"
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
