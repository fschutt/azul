//! `azsync_bench`: what the sync promises, measured. Passes of the engine AzDrive runs, each in a
//! process of its own, on an encrypted drive in the bucket of an S3 server on this computer.
//!
//! ```text
//! azsync_bench init  --home DIR --server http://127.0.0.1:PORT --bucket NAME --keys FILE [--delay-ms N]
//! azsync_bench kill  --home DIR [--kills 50] [--files 300] [--seed 1] [--folder-b DIR]
//! azsync_bench speed --home DIR [--files 20000] [--largest 20480] [--read 5000] [--big BYTES]
//! azsync_bench pass  --home DIR --device NAME --folder DIR [--tell yes]
//! azsync_bench read  --home DIR --device NAME --folder DIR --count N
//! ```
//!
//! `init` makes the drive: DIR is a new folder of this run, FILE holds the server's access key and
//! secret key, a line each. Every request waits `--delay-ms` first: the way to a server far away.
//!
//! `kill` works on two computers, `a` and `b`. In each round one of them changes files (new,
//! written over, deleted, renamed, whole folders renamed), a pass of one of them is ended with
//! SIGKILL at a random moment, sometimes files change again, sometimes the next pass is ended
//! too; then both sync. No file changes on both computers at once (on the computer that was
//! getting files only those change that had arrived), so what both must hold then is known
//! exactly: a file that is missing, holds other bytes, or is there twice is a fault. At
//! every tenth round a computer that joins new must get the same files from the drive alone. A
//! fault ends the run with exit 1 and leaves everything as it is; `story.txt` in the home tells
//! every change, every kill with the files the pass had told about, and what the drive held
//! before the passes that found the fault, whose states are in `before-a` and `before-b`.
//!
//! `speed` sends small files (up to `--largest` bytes), gets them on a second computer, reads some one
//! by one on a third, and sends and gets one big file; each line says seconds, requests and memory.
//! `pass --tell yes` also says how much memory the process has at each point of the pass.
//!
//! SIGKILL ends the program, not the computer: what the system had not written to the disk yet
//! is not lost by it. A power cut is not tested here.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::{Duration, Instant},
};

use azlin_run_program::{Cap, End, Env, Output, Program, Run, Time, KEPT_BYTES};
use azcloud_kit::sync::{
    retry::RetryingDrive,
    session::{AutoDownload, SyncSession, SyncSetup},
};
use azul_storage::{
    crypto::{device, keys::RecoveryKdf},
    encrypted::AutoEncrypted,
    http1,
    keyring::{KeyringError, KeyringStore},
    meta::{reclaim::ReclaimOptions, IndexProfile, MetaIndexProvider, RestoreSource},
    Credentials, Drive, HttpCall, HttpReply, ListRequest, Method, S3Config, S3Drive, Transport,
};
use serde::{Deserialize, Serialize};

type Done<T> = Result<T, String>;

/// The drive's name in the keyring and in the copies of its index.
const DRIVE: &str = "bench";

/// Where the drive of a run is (`place.json` in its home).
#[derive(Serialize, Deserialize)]
struct Place {
    server: String,
    bucket: String,
    access_key: String,
    secret_key: String,
    delay_ms: u64,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn at(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// Requests to a server on this computer, one connection each, every one `delay` later.
struct Wire {
    delay: Duration,
    asked: Arc<AtomicU64>,
}

impl Transport for Wire {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(self.delay);
        let rest = call.url.split_once("://").map_or(call.url.as_str(), |(_, rest)| rest);
        let host = rest.split(['/', '?']).next().unwrap_or_default();
        let mut stream = TcpStream::connect(host).map_err(|e| format!("{host}: {e}"))?;
        let limit = Some(Duration::from_secs(120));
        stream.set_read_timeout(limit).and_then(|()| stream.set_write_timeout(limit)).map_err(text)?;
        stream.write_all(&http1::encode_request(call)?).map_err(text)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(text)?;
        http1::decode_reply(&answer, call.method == Method::Head)
    }
}

/// The run's keyring: a file in its home, never the user's.
struct FileKeyring {
    path: PathBuf,
    turn: Mutex<()>,
}

impl FileKeyring {
    fn new(home: &Path) -> FileKeyring {
        FileKeyring { path: home.join("keyring.json"), turn: Mutex::new(()) }
    }

    fn change<T>(&self, f: impl FnOnce(&mut BTreeMap<String, String>) -> T) -> Result<T, KeyringError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let failed = |e: String| KeyringError::Failed(e);
        let mut entries: BTreeMap<String, String> = match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| failed(text(e)))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(failed(text(e))),
        };
        let before = entries.clone();
        let out = f(&mut entries);
        if entries != before {
            let json = serde_json::to_vec(&entries).map_err(|e| failed(text(e)))?;
            azul_storage::durable::replace_cache_private(&self.path, &json).map_err(|e| failed(text(e)))?;
        }
        Ok(out)
    }
}

impl KeyringStore for FileKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.change(|entries| entries.get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.change(|entries| {
            entries.insert(key.to_string(), secret.to_string());
        })
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.change(|entries| {
            entries.remove(key);
        })
    }
}

fn place(home: &Path) -> Done<Place> {
    let path = home.join("place.json");
    serde_json::from_slice(&fs::read(&path).map_err(at(&path))?).map_err(text)
}

/// The bucket as an app opens it, and the requests it was sent.
fn bucket(place: &Place) -> Done<(Arc<dyn Drive>, Arc<AtomicU64>)> {
    let asked = Arc::new(AtomicU64::new(0));
    let config = S3Config {
        endpoint: place.server.clone(),
        region: String::from("us-east-1"),
        bucket: place.bucket.clone(),
        path_style: true,
    };
    let wire = Wire { delay: Duration::from_millis(place.delay_ms), asked: Arc::clone(&asked) };
    let s3 = S3Drive::new(config, Credentials::new(&place.access_key, &place.secret_key), Box::new(wire)).map_err(text)?;
    Ok((Arc::new(RetryingDrive::new(Arc::new(s3))), asked))
}

/// The drive as `device` has it, its copy of the index kept between passes, as AzDrive keeps it.
fn drive(home: &Path, device: &str) -> Done<(Arc<dyn Drive>, Arc<AtomicU64>)> {
    let (bucket, asked) = bucket(&place(home)?)?;
    let provider = MetaIndexProvider::new(IndexProfile {
        device_name: device.to_string(),
        cache_root: Some(home.join(device).join("index")),
        lazy: true,
        packing: true,
        new_files: azul_storage::content::NewFiles::Objects,
        // gate:restore-none allow: the drive of a measurement has no token server to ask [B2-139]
        restore: RestoreSource::none("the drive of a measurement has no token server to ask"),
        reclaim: ReclaimOptions::shadow(),
    });
    let keyring = Arc::new(FileKeyring::new(home));
    Ok((Arc::new(AutoEncrypted::new(bucket, DRIVE, keyring, Some(Arc::new(provider)))), asked))
}

fn init(flags: &Flags) -> Done<()> {
    let home = flags.path("home")?;
    let keys = flags.path("keys")?;
    let lines = fs::read_to_string(&keys).map_err(at(&keys))?;
    let mut lines = lines.lines().map(|l| l.trim().to_string());
    let place = Place {
        server: flags.need("server")?.to_string(),
        bucket: flags.need("bucket")?.to_string(),
        access_key: lines.next().unwrap_or_default(),
        secret_key: lines.next().unwrap_or_default(),
        delay_ms: flags.number("delay-ms", 0)?,
    };
    if home.join("place.json").exists() {
        return Err(format!("{} is a run already", home.display()));
    }
    azul_storage::durable::create_private_dirs(&home).map_err(text)?;
    let json = serde_json::to_vec(&place).map_err(text)?;
    azul_storage::durable::replace_cache_private(&home.join("place.json"), &json).map_err(text)?;
    let kdf = RecoveryKdf::fresh().map_err(text)?;
    device::setup_new_drive(bucket(&place)?.0.as_ref(), &FileKeyring::new(&home), DRIVE, kdf).map_err(text)?;
    println!("a new encrypted drive in {}/{}", place.server, place.bucket);
    Ok(())
}

/// What one pass did, as its process says it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Told {
    error: Option<String>,
    seconds: f64,
    up: usize,
    down: usize,
    /// What a pass between two computers that never change files at once must not have.
    conflicts: usize,
    held: usize,
    errors: Vec<String>,
    waits_for_the_user: bool,
    asked: u64,
    peak_mb: u64,
}

/// The most memory this process had, in MB (Linux; 0 elsewhere).
fn peak_mb() -> u64 {
    memory_mb("VmHWM:")
}

/// A line of what the system says of this process's memory, in MB.
fn memory_mb(what: &str) -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix(what)).unwrap_or_default();
    line.trim().trim_end_matches("kB").trim().parse::<u64>().unwrap_or(0) / 1024
}

fn pass(flags: &Flags) -> Done<()> {
    let (home, name, folder) = (flags.path("home")?, flags.need("device")?, flags.path("folder")?);
    let tell = flags.0.contains_key("tell");
    let begin = Instant::now();
    let (drive, asked) = drive(&home, name)?;
    let mut setup = SyncSetup::new(DRIVE, "", &folder);
    setup.auto_download = AutoDownload::Everything;
    let mut session = SyncSession::named(setup, home.join(name).join("state"), name, drive);
    if tell {
        let last = Mutex::new(String::new());
        session = session.with_points(Arc::new(move |point: &str| {
            // Once for a point that many files pass one after the other.
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            if *last != point {
                eprintln!("point {point}: {} MB now, {} MB at the most", memory_mb("VmRSS:"), peak_mb());
                *last = point.to_string();
            }
        }));
    }
    let result = session.pass(&AtomicBool::new(false), &mut |event| {
        if tell {
            eprintln!("{event:?}");
        }
    });
    let mut told = Told { seconds: begin.elapsed().as_secs_f64(), asked: asked.load(Ordering::SeqCst), peak_mb: peak_mb(), ..Told::default() };
    match result {
        Ok(pass) => {
            if let Some(r) = pass.report {
                told.up = r.files_up;
                told.down = r.files_down;
                told.conflicts = r.conflicts.len() + r.merge_clashes.len();
                told.held = r.held.len();
                told.errors = r.errors;
                told.errors.extend(r.file_errors.into_iter().map(|(key, why)| format!("{key}: {why}")));
                told.waits_for_the_user = r.mass_delete.is_some() || r.paused.is_some();
            }
        }
        Err(e) => told.error = Some(text(e)),
    }
    println!("{}", serde_json::to_string(&told).map_err(text)?);
    Ok(())
}

/// A repeatable stream of numbers (splitmix64).
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn bytes(&mut self, len: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0) + 8);
        while (out.len() as u64) < len {
            out.extend_from_slice(&self.next().to_le_bytes());
        }
        out.truncate(usize::try_from(len).unwrap_or(0));
        out
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> Option<&'a T> {
        all.get(usize::try_from(self.below(all.len() as u64)).unwrap_or(0))
    }
}

/// One computer of a run.
#[derive(Clone)]
struct Computer {
    home: PathBuf,
    name: String,
    folder: PathBuf,
}

impl Computer {
    fn new(home: &Path, name: &str) -> Done<Computer> {
        let folder = home.join(name).join("folder");
        fs::create_dir_all(&folder).map_err(at(&folder))?;
        Ok(Computer { home: home.to_path_buf(), name: name.to_string(), folder })
    }

    /// This program as another computer that does `what`, with `more` words.
    fn command(&self, what: &str, more: &[&str], time: Time) -> Done<Run> {
        let words = [what, "--device", &self.name].into_iter().chain(more.iter().copied()).map(OsStr::new);
        let folders = [OsStr::new("--home"), self.home.as_os_str(), OsStr::new("--folder"), self.folder.as_os_str()];
        let env = Env::WholeOfThePerson { because: "it is this program again, and the bench is started by hand" };
        Ok(Run::new(Program::file(std::env::current_exe().map_err(text)?), words.chain(folders), env, time))
    }

    fn told(&self, what: &str, more: &[&str]) -> Done<Told> {
        let because = "how long it takes is what is measured";
        // the answer is the last line
        let ran = self.command(what, more, Time::NoLimit { because })?.out(Output::Kept(Cap::last(KEPT_BYTES))).run().map_err(text)?;
        let said = ran.out.text();
        let answer = said.lines().last().and_then(|line| serde_json::from_str(line).ok());
        answer.ok_or_else(|| format!("{} {} and gave no answer: {}", self.name, ran.end, ran.err.text()))
    }

    /// A pass to its end; an error when it did not do all of it.
    fn sync(&self) -> Done<Told> {
        let told = self.told("pass", &[])?;
        if told.error.is_some() || !told.errors.is_empty() || told.waits_for_the_user || told.conflicts + told.held > 0 {
            return Err(format!("the pass of {} did not go through: {told:?}", self.name));
        }
        Ok(told)
    }

    /// A pass that is ended with SIGKILL after `wait`: the last file it told about, `None` when it
    /// had ended before.
    fn killed_after(&self, wait: Duration, story: &mut Story) -> Done<Option<String>> {
        let heard = self.home.join(format!("{}-heard.txt", self.name));
        let file = fs::File::create(&heard).map_err(at(&heard))?;
        // no grace: it ends as in a crash
        let run = self.command("pass", &["--tell", "yes"], Time::AtMost(wait))?.grace(Duration::ZERO);
        let ended = !matches!(run.out(Output::Dropped).err(Output::File(file)).run().map_err(text)?.end, End::OverTime(_));
        let told = fs::read_to_string(&heard).map_err(at(&heard))?;
        story.tell(&format!("{} {} after {} ms, it had told:\n{told}", self.name, if ended { "ended by itself" } else { "was killed" }, wait.as_millis()))?;
        let last = told.lines().last().map_or_else(|| String::from("before the first file"), |l| l.chars().take(100).collect());
        Ok((!ended).then_some(last))
    }
}

/// What happened in a run, step by step (`story.txt`).
struct Story(fs::File);

impl Story {
    fn new(home: &Path) -> Done<Story> {
        let path = home.join("story.txt");
        fs::File::create(&path).map(Story).map_err(at(&path))
    }

    fn tell(&mut self, line: &str) -> Done<()> {
        writeln!(self.0, "{line}").map_err(text)
    }
}

/// What the passes of a round begin with: the drive's keys told, both computers' states copied.
fn keep_before(home: &Path, story: &mut Story, computers: &[&Computer]) -> Done<()> {
    for computer in computers {
        let (from, to) = (home.join(&computer.name).join("state"), home.join(format!("before-{}", computer.name)));
        if to.exists() {
            fs::remove_dir_all(&to).map_err(at(&to))?;
        }
        fs::create_dir(&to).map_err(at(&to))?;
        for entry in fs::read_dir(&from).map_err(at(&from))? {
            let entry = entry.map_err(text)?;
            if entry.file_type().map_err(text)?.is_file() {
                fs::copy(entry.path(), to.join(entry.file_name())).map_err(at(&to))?;
            }
        }
    }
    let (drive, _) = drive(home, "looker")?;
    let mut request = ListRequest::recursive("");
    request.refresh = true;
    loop {
        let page = drive.list(&request).map_err(text)?;
        for object in &page.objects {
            story.tell(&format!("  the drive has {} ({} bytes)", object.key, object.size))?;
        }
        let Some(next) = page.next else { return Ok(()) };
        request.continuation = Some(next);
    }
}

/// The files both computers must hold, by key.
type Files = BTreeMap<String, Vec<u8>>;

const FOLDERS: &[&str] = &["", "docs/", "docs/deep/er/", "Bücher & Pläne/", "many/"];

fn size(draw: &mut Draw) -> u64 {
    match draw.below(100) {
        0..=2 => 0,
        3..=69 => 1 + draw.below(4 * 1024),
        70..=89 => 4 * 1024 + draw.below(60 * 1024),
        90..=96 => 600 * 1024 + draw.below(1400 * 1024),
        _ => (9 + draw.below(10)) * 1024 * 1024,
    }
}

fn write(folder: &Path, key: &str, bytes: &[u8]) -> Done<()> {
    let path = folder.join(key);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(at(parent))?;
    }
    fs::write(&path, bytes).map_err(at(&path))
}

fn rename(folder: &Path, from: &str, to: &str) -> Done<()> {
    let to = folder.join(to);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(at(parent))?;
    }
    fs::rename(folder.join(from), &to).map_err(at(&to))
}

/// A new name, never one that was there before.
fn fresh_key(draw: &mut Draw, count: &mut u64) -> String {
    *count += 1;
    format!("{}file {count:05}.bin", draw.of(FOLDERS).copied().unwrap_or_default())
}

/// The user changes `n` files in `folder`, and `files` with them.
fn change(draw: &mut Draw, count: &mut u64, files: &mut Files, folder: &Path, n: u64, story: &mut Story) -> Done<()> {
    for _ in 0..n {
        let keys: Vec<String> = files.keys().cloned().collect();
        let old = draw.of(&keys).cloned();
        match (draw.below(100), old) {
            (40..=64, Some(key)) => {
                let len = size(draw);
                let bytes = draw.bytes(len);
                write(folder, &key, &bytes)?;
                story.tell(&format!("the user writes over {key} ({len} bytes)"))?;
                files.insert(key, bytes);
            }
            (65..=76, Some(key)) => {
                let path = folder.join(&key);
                fs::remove_file(&path).map_err(at(&path))?;
                story.tell(&format!("the user deletes {key}"))?;
                files.remove(&key);
            }
            (77..=93, Some(key)) => {
                let to = fresh_key(draw, count);
                rename(folder, &key, &to)?;
                story.tell(&format!("the user renames {key} to {to}"))?;
                if let Some(bytes) = files.remove(&key) {
                    files.insert(to, bytes);
                }
            }
            (94..=99, Some(key)) if key.contains('/') => {
                let top = key.split('/').next().unwrap_or_default().to_string();
                *count += 1;
                let to = format!("folder {count:05}");
                rename(folder, &top, &to)?;
                story.tell(&format!("the user renames the folder {top} to {to}"))?;
                let moved: Vec<String> = keys.iter().filter(|k| k.starts_with(&format!("{top}/"))).cloned().collect();
                for key in moved {
                    if let Some(bytes) = files.remove(&key) {
                        files.insert(format!("{to}{}", &key[top.len()..]), bytes);
                    }
                }
            }
            _ => {
                let key = fresh_key(draw, count);
                let len = size(draw);
                let bytes = draw.bytes(len);
                write(folder, &key, &bytes)?;
                story.tell(&format!("the user makes {key} ({len} bytes)"))?;
                files.insert(key, bytes);
            }
        }
    }
    Ok(())
}

/// The user of a computer whose pass was cut while it got files changes some that had arrived.
fn change_arrived(draw: &mut Draw, count: &mut u64, files: &mut Files, folder: &Path, story: &mut Story) -> Done<()> {
    let arrived: Vec<String> = files
        .iter()
        .filter(|(key, bytes)| fs::read(folder.join(key)).is_ok_and(|found| found == **bytes))
        .map(|(key, _)| key.clone())
        .collect();
    for _ in 0..3 {
        let Some(key) = draw.of(&arrived).filter(|key| files.contains_key(*key)).cloned() else { continue };
        match draw.below(3) {
            0 => {
                let len = size(draw);
                let bytes = draw.bytes(len);
                write(folder, &key, &bytes)?;
                story.tell(&format!("the other user writes over {key} ({len} bytes)"))?;
                files.insert(key, bytes);
            }
            1 => {
                let path = folder.join(&key);
                fs::remove_file(&path).map_err(at(&path))?;
                story.tell(&format!("the other user deletes {key}"))?;
                files.remove(&key);
            }
            _ => {
                // To the top: a file put into a folder that the drive has renamed follows that folder.
                *count += 1;
                let to = format!("file {count:05}.bin");
                rename(folder, &key, &to)?;
                story.tell(&format!("the other user renames {key} to {to}"))?;
                if let Some(bytes) = files.remove(&key) {
                    files.insert(to, bytes);
                }
            }
        }
    }
    Ok(())
}

/// The files of `folder` by key, without the sync's own (`.azlin`).
fn listed(folder: &Path) -> Done<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    let mut open = vec![(String::new(), folder.to_path_buf())];
    while let Some((prefix, dir)) = open.pop() {
        for entry in fs::read_dir(&dir).map_err(at(&dir))? {
            let entry = entry.map_err(text)?;
            let key = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if key == ".azlin" {
                continue;
            }
            if entry.file_type().map_err(text)?.is_dir() {
                open.push((format!("{key}/"), entry.path()));
            } else {
                out.insert(key, entry.path());
            }
        }
    }
    Ok(out)
}

/// What is wrong in `computer`'s folder: nothing, when it holds exactly `files`.
fn faults(files: &Files, computer: &Computer) -> Done<Vec<String>> {
    let mut there = listed(&computer.folder)?;
    let mut out = Vec::new();
    for (key, bytes) in files {
        match there.remove(key) {
            None => out.push(format!("{}: LOST {key} ({} bytes)", computer.name, bytes.len())),
            Some(path) => {
                let found = fs::read(&path).map_err(at(&path))?;
                if found != *bytes {
                    out.push(format!("{}: OTHER BYTES in {key} ({} here, {} written)", computer.name, found.len(), bytes.len()));
                }
            }
        }
    }
    out.extend(there.into_keys().map(|key| format!("{}: ONE TOO MANY {key}", computer.name)));
    Ok(out)
}

fn must_hold(files: &Files, computers: &[&Computer], when: &str) -> Done<()> {
    let mut all = Vec::new();
    for computer in computers {
        all.extend(faults(files, computer)?);
    }
    if all.is_empty() {
        return Ok(());
    }
    all.truncate(40);
    Err(format!("FAULT {when}:\n  {}", all.join("\n  ")))
}

fn kill(flags: &Flags) -> Done<()> {
    let home = flags.path("home")?;
    let kills = flags.number("kills", 50)?;
    let mut draw = Draw(flags.number("seed", 1)?);
    let a = Computer::new(&home, "a")?;
    let mut b = Computer::new(&home, "b")?;
    if flags.0.contains_key("folder-b") {
        b.folder = flags.path("folder-b")?;
    }
    let (mut files, mut count) = (Files::new(), 0);
    for _ in 0..flags.number("files", 300)? {
        let (key, len) = (fresh_key(&mut draw, &mut count), size(&mut draw).min(64 * 1024));
        let bytes = draw.bytes(len);
        write(&a.folder, &key, &bytes)?;
        files.insert(key, bytes);
    }
    // How long a pass takes, by whether its computer made the changes: the kill comes within it.
    let mut takes = [a.sync()?.seconds, b.sync()?.seconds];
    must_hold(&files, &[&a, &b], "before the first kill")?;
    println!("{} files on both computers; first passes {:.1} s and {:.1} s", files.len(), takes[0], takes[1]);
    let (mut done, mut rounds, mut early, mut middle) = (0, 0, 0, 0);
    let mut story = Story::new(&home)?;
    while done < kills {
        rounds += 1;
        if rounds > kills * 10 {
            return Err(format!("only {done} of {rounds} passes were still running when they were to be ended"));
        }
        let (mine, other) = if draw.one_in(2) { (&a, &b) } else { (&b, &a) };
        let changes = 1 + draw.below(12);
        story.tell(&format!("\n== round {rounds}: {} changes files", mine.name))?;
        change(&mut draw, &mut count, &mut files, &mine.folder, changes, &mut story)?;
        let getting = draw.one_in(2);
        if getting {
            takes[0] = takes[0] / 2.0 + mine.sync()?.seconds / 2.0;
        }
        let victim = if getting { other } else { mine };
        for _ in 0..1 + draw.below(2) {
            #[allow(clippy::cast_precision_loss)]
            let wait = Duration::from_secs_f64(takes[usize::from(getting)] * 1.1 * draw.below(1000) as f64 / 1000.0);
            let Some(last) = victim.killed_after(wait, &mut story)? else { break };
            done += 1;
            early += u64::from(last.starts_with("before"));
            middle += u64::from(last.starts_with("Started") || last.starts_with("Planned"));
            println!("kill {done:3}: {} {} after {:4} ms, last: {last}", victim.name, if getting { "gets " } else { "sends" }, wait.as_millis());
            // The user goes on before the next pass.
            if getting {
                if draw.one_in(2) {
                    change_arrived(&mut draw, &mut count, &mut files, &other.folder, &mut story)?;
                }
            } else if draw.one_in(2) {
                change(&mut draw, &mut count, &mut files, &mine.folder, 2, &mut story)?;
            }
        }
        keep_before(&home, &mut story, &[&a, &b])?;
        let sent = mine.sync()?.seconds;
        let got = other.sync()?.seconds;
        takes[0] = takes[0] / 2.0 + sent / 2.0;
        takes[1] = takes[1] / 2.0 + got / 2.0;
        mine.sync()?;
        must_hold(&files, &[&a, &b], &format!("after kill {done}, round {rounds}"))?;
        if rounds % 10 == 0 {
            let fresh = Computer::new(&home, &format!("new-{rounds}"))?;
            fresh.sync()?;
            must_hold(&files, &[&fresh], &format!("on a computer that joined after kill {done}"))?;
            let gone = home.join(&fresh.name);
            fs::remove_dir_all(&gone).map_err(at(&gone))?;
        }
    }
    let fresh = Computer::new(&home, "new-last")?;
    fresh.sync()?;
    must_hold(&files, &[&fresh], "on a computer that joined at the end")?;
    println!(
        "OK {done} kills in {rounds} rounds ({early} before the first file, {middle} while a file travelled, {} between files or after them); {} files, nothing lost, changed or doubled",
        done - early - middle,
        files.len()
    );
    Ok(())
}

fn read(flags: &Flags) -> Done<()> {
    let (home, folder) = (flags.path("home")?, flags.path("folder")?);
    let count = usize::try_from(flags.number("count", 5000)?).map_err(text)?;
    let begin = Instant::now();
    let (drive, asked) = drive(&home, flags.need("device")?)?;
    let mut read = 0;
    for (key, path) in listed(&folder)?.into_iter().take(count) {
        if drive.get(&key).map_err(|e| format!("{key}: {e}"))? != fs::read(&path).map_err(at(&path))? {
            return Err(format!("the drive gave other bytes for {key}"));
        }
        read += 1;
    }
    let told = Told { seconds: begin.elapsed().as_secs_f64(), down: read, asked: asked.load(Ordering::SeqCst), peak_mb: peak_mb(), ..Told::default() };
    println!("{}", serde_json::to_string(&told).map_err(text)?);
    Ok(())
}

fn say(what: &str, told: &Told) {
    println!("SPEED | {what} | {:.1} s | {} up, {} down | {} requests | {} MB", told.seconds, told.up, told.down, told.asked, told.peak_mb);
}

fn speed(flags: &Flags) -> Done<()> {
    let home = flags.path("home")?;
    let (count, reads, big) = (flags.number("files", 20_000)?, flags.number("read", 5000)?, flags.number("big", 0)?);
    let largest = flags.number("largest", 20 * 1024)?;
    let mut draw = Draw(7);
    let (a, b) = (Computer::new(&home, "a")?, Computer::new(&home, "b")?);
    let mut files = Files::new();
    for i in 0..count {
        let len = largest / 20 + draw.below(largest - largest / 20);
        let (key, bytes) = (format!("many/{:03}/{i:06}.bin", i / 100), draw.bytes(len));
        write(&a.folder, &key, &bytes)?;
        files.insert(key, bytes);
    }
    say(&format!("{count} files of {} to {largest} bytes, sent", largest / 20), &a.sync()?);
    say("the same, on a second computer", &b.sync()?);
    must_hold(&files, &[&b], "after the first passes")?;
    say("a pass with nothing to do, first computer", &a.sync()?);
    say("a pass with nothing to do, second computer", &b.sync()?);
    let third = Computer { folder: a.folder.clone(), ..Computer::new(&home, "c")? };
    say("small files read one by one on a third", &third.told("read", &["--count", &reads.to_string()])?);
    if big > 0 {
        let path = a.folder.join("big.bin");
        let mut out = std::io::BufWriter::new(fs::File::create(&path).map_err(at(&path))?);
        let block = draw.bytes(1 << 20);
        for i in 0..big >> 20 {
            // Each MB is another one, so that no two parts are the same.
            out.write_all(&i.to_le_bytes()).and_then(|()| out.write_all(&block[8..])).map_err(at(&path))?;
        }
        out.into_inner().map_err(text)?.sync_all().map_err(at(&path))?;
        say(&format!("one file of {} MB, sent", big >> 20), &a.sync()?);
        say("the same, on a second computer", &b.sync()?);
        if !same(&path, &b.folder.join("big.bin"))? {
            return Err(String::from("FAULT: the big file holds other bytes on the second computer"));
        }
    }
    println!("OK the bytes are the same everywhere");
    Ok(())
}

fn same(one: &Path, two: &Path) -> Done<bool> {
    let (mut one, mut two) = (fs::File::open(one).map_err(at(one))?, fs::File::open(two).map_err(at(two))?);
    if one.metadata().map_err(text)?.len() != two.metadata().map_err(text)?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = one.read(&mut x).map_err(text)?;
        if n == 0 {
            return Ok(true);
        }
        two.read_exact(&mut y[..n]).map_err(text)?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

/// `--name value` pairs.
struct Flags(BTreeMap<String, String>);

impl Flags {
    fn read(args: &[String]) -> Done<Flags> {
        let mut out = BTreeMap::new();
        for pair in args.chunks(2) {
            match pair {
                [name, value] if name.starts_with("--") => {
                    out.insert(name[2..].to_string(), value.clone());
                }
                _ => return Err(format!("{pair:?} is no --name value")),
            }
        }
        Ok(Flags(out))
    }

    fn need(&self, name: &str) -> Done<&str> {
        self.0.get(name).map(String::as_str).ok_or_else(|| format!("--{name} is needed"))
    }

    fn path(&self, name: &str) -> Done<PathBuf> {
        std::path::absolute(self.need(name)?).map_err(text)
    }

    fn number(&self, name: &str, default: u64) -> Done<u64> {
        self.0.get(name).map_or(Ok(default), |v| v.parse().map_err(|_| format!("--{name} {v} is no number")))
    }
}

fn main() {
    azcloud_kit::sync::local::raise_open_files_limit();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = args.split_first().map_or(("", &args[..]), |(first, rest)| (first.as_str(), rest));
    let result = Flags::read(rest).and_then(|flags| match command {
        "init" => init(&flags),
        "pass" => pass(&flags),
        "kill" => kill(&flags),
        "speed" => speed(&flags),
        "read" => read(&flags),
        _ => Err(String::from("one of: init, pass, kill, speed, read")),
    });
    if let Err(e) = result {
        eprintln!("azsync_bench: {e}");
        std::process::exit(1);
    }
}
