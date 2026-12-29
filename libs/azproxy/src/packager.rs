//! `azproxy package` and `azproxy template`: the packager of the zip form and the folders that a site starts from.
//!
//! The work is in `azlin-sdt` ([`azlin_sdt::pack`], [`azlin_sdt::convert`], [`azlin_sdt::templates`]), the same code that AzDrive calls.
//! This module hands it what only this computer knows: the owner's keys, the id that a host keeps in every version, the list of the
//! builds of a host, and the time.

use std::{
    cell::RefCell,
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    builds::LocalLedger,
    keys::OwnerKeys,
    convert::{self, Conversion},
    fate::Fates,
    hashed::Years,
    limits::{bytes_text, Limits as SdtLimits},
    pack, pack_checks, parts,
    partfile::PartFile,
    sent::{Bytes, Sent},
    sitefile, sitefill,
    sitemeta::Kind,
    siteschema,
    templates::{self, Template},
    text::hex,
    Container, FileSource, OpenOptions, SdtError,
};
use azul_crypto::{rng::OsRng, Rng};

use crate::{
    args::Parsed,
    builds::{self, Build},
    cli::{home_of, say, Env},
    home::Home,
    limits::Limits,
    package::{
        browser::{Answer, BrowserPhp, Kit, Parts, PartsSource},
        project::{self, Look, Wanted},
    },
    sqlgate::allowlist::Entry,
};

/// The program version that `[build]` and `min_azproxy` are checked against.
const PROGRAM_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a person reads for a count: `1 file`, `3 files`.
fn count_text(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

/// The failure for an error of the file crate: what the person can change is a refusal (2), the disk is 74.
pub(crate) fn failure(error: &SdtError) -> Failure {
    let exit = if error.kind == azlin_sdt::Kind::Io { exit::IO } else { exit::REFUSED };
    Failure::new(exit, error.code, error.to_string())
}

/// The failure for an error that belongs to the file `path`: the sentence starts with the path.
pub(crate) fn failure_of(path: &str, error: &SdtError) -> Failure {
    let exit = if error.kind == azlin_sdt::Kind::Io { exit::IO } else { exit::REFUSED };
    Failure::new(exit, error.code, format!("{path}: {error}"))
}

/// Reads the site file of a folder. A folder that has none is named in the sentence itself, every other fault starts with the folder.
pub(crate) fn site_of(folder: &Path, limits: &SdtLimits) -> Result<sitefile::Site, Failure> {
    sitefile::read(folder, PROGRAM_VERSION, limits).map_err(|error| if error.code == "sdt-pack-folder" { failure(&error) } else { failure_of(&folder.display().to_string(), &error) })
}

/// Writes what a build of `hosts` is into the list that `deploy`, `rollout` and `preview` read; a list that cannot be written is a
/// sentence on `err`, the file is made.
fn record_builds(home: &Home, hosts: &[String], version: u64, root: [u8; 32], now: u64, err: &mut dyn Write) {
    for host in hosts {
        if let Err(failure) = builds::record(home, host, Build { version, root, time: now }) {
            let _ = writeln!(err, "azproxy: the build is not in the list of builds of {host} ({}): azproxy deploy cannot name it", failure.message);
        }
    }
}

/// What was made, for the lines that say so.
struct Made<'a> {
    from: &'a str,
    to: &'a str,
    files: usize,
    variants: usize,
    size: u64,
    version: u64,
    root: &'a [u8],
    publisher: &'a [u8],
    /// What became of each file; nothing for a file that was only written in the new form.
    fates: &'a Fates,
    /// How many photos do not say any more where they were taken.
    places: usize,
    sent: Sent,
    years: Years,
}

/// What a browser keeps for a year without asking, and what says so; nothing for a site without such files.
fn years_line(years: &Years) -> String {
    let said: Vec<String> = [(years.by_name, "with a hash in the name"), (years.listed, "on the list hashed_names")].into_iter().filter(|(count, _)| *count > 0).map(|(count, why)| format!("{} {why}", count_text(count, "file"))).collect();
    if said.is_empty() { String::new() } else { format!("kept by a browser for a year: {}\n", said.join(", ")) }
}

/// What a visitor gets, in one line; nothing for a site where nothing became smaller.
fn sent_line(sent: &Sent) -> String {
    let of = |bytes: &Bytes| format!("{} to {}", bytes_text(bytes.before), bytes_text(bytes.after));
    if sent.all.after >= sent.all.before {
        return String::new();
    }
    let page = sent.page.as_ref().map_or_else(String::new, |page| format!(", first page {}", of(page)));
    format!("sent to a visitor: {}{page}\n", of(&sent.all))
}

/// The lines that say what was made; the last one says what to type next when `next` is set.
fn made_lines(made: &Made<'_>, next: bool) -> String {
    let key = hex(made.publisher);
    let mut text = format!(
        "packaged {}: {}, {}, {}, version {}, root {}\na link to this page ends with #pk={key}\n",
        made.from,
        count_text(made.files, "file"),
        count_text(made.variants, "variant"),
        bytes_text(made.size),
        made.version,
        &hex(made.root)[..16],
    );
    text.push_str(&sent_line(&made.sent));
    text.push_str(&made.fates.report());
    if made.places > 0 {
        text.push_str(&format!("the place where it was taken is out of {}\n", count_text(made.places, "photo")));
    }
    text.push_str(&years_line(&made.years));
    if next {
        text.push_str(&format!("Next: azproxy deploy {}\n", made.to));
    }
    text
}

/// `--files`: a line for each file, the one with the most bytes for a visitor first: the bytes in the folder, the bytes that go out, and what
/// became of it. A PHP file runs on the server, so its bytes go to nobody.
fn files_text(made: &pack::Packaged) -> String {
    let runs = |file: &&pack::PackedFile| made.kind == Kind::Wasix && file.path.to_ascii_lowercase().ends_with(".php");
    let (php, mut sent): (Vec<_>, Vec<_>) = made.list.iter().partition(runs);
    sent.sort_by(|a, b| b.bytes.after.cmp(&a.bytes.after).then_with(|| a.path.cmp(&b.path)));
    let mut text = format!("{:>12} {:>12}  file\n", "in folder", "sent");
    for file in sent {
        let mut said = made.fates.of_file(&file.path);
        if file.keep.for_a_year() {
            said.push_str("; kept for a year: the file ");
            said.push_str(file.keep.text());
        }
        text.push_str(&format!("{:>12} {:>12}  {}  {said}\n", file.bytes.before, file.bytes.after, file.path));
    }
    if !php.is_empty() {
        text.push_str(&format!("not sent, because PHP runs on the server: {}\n", count_text(php.len(), "file")));
    }
    text
}

/// Writes what [`package_folder`] made for `package`: the list of `--files`, then the lines that every run has.
pub(crate) fn say_made(parsed: &Parsed, out: &mut dyn Write, from: &str, to: &str, made: &pack::Packaged) -> Result<(), Failure> {
    if parsed.has("files") {
        say(out, &files_text(made))?;
    }
    say(out, &made_text(from, to, made, true))
}

/// The lines that say what [`package_folder`] made.
pub(crate) fn made_text(from: &str, to: &str, made: &pack::Packaged, next: bool) -> String {
    made_lines(&Made { from, to, files: made.files, variants: made.variants, size: made.size, version: made.version, root: &made.build_id, publisher: &made.publisher, fates: &made.fates, places: made.places, sent: made.sent, years: made.years }, next)
}

/// What to package.
#[derive(Clone, Debug)]
pub struct FolderRequest<'a> {
    /// The folder that holds `azproxy.json`.
    pub folder: &'a Path,
    /// The file to write.
    pub out: &'a Path,
    /// The number of this build; it has to be above every build of the host that this computer made.
    pub version: Option<u64>,
    /// Paths that look like secrets and go in on purpose.
    pub allow: &'a [String],
    /// Seconds since 1970 now.
    pub now: u64,
    /// `--valid-days N`: the file names an end `N` days after `now` in its signed text (from 1 to [`MAX_VALID_DAYS`]); `None` names none.
    pub valid_days: Option<u64>,
    /// For a site whose PHP runs in the browser: where its runtime comes from, and what looks like a secret in its code and is public by design.
    pub php: PhpRequest<'a>,
}

/// Where the PHP runtime for browsers comes from.
#[derive(Clone, Debug, Default)]
pub enum Runtime {
    /// This build can check no release: the PHP of the site runs on the server.
    #[default]
    Nowhere,
    /// A job deploys with a deploy key. Nobody is there who can say yes to the list of the code that every visitor can read, so the PHP of the
    /// site runs on the server.
    NobodyToAsk,
    /// The folder that the person named (`--php-runtime DIR`).
    Folder(PathBuf),
    /// The signed release; the file is kept beside the programs for servers.
    #[cfg(feature = "install")]
    Release(crate::server_program::ServerSource),
}

impl Runtime {
    /// The folder of `--php-runtime`, else the signed release, when this build can check one.
    pub(crate) fn of(named: Option<&str>, home: &Home, env: &Env) -> Runtime {
        if let Some(dir) = named {
            return Runtime::Folder(PathBuf::from(dir));
        }
        #[cfg(feature = "install")]
        {
            Runtime::of_source(crate::cli::server_source(home, env))
        }
        #[cfg(not(feature = "install"))]
        {
            // drop: a build without install knows no release, so it needs neither of the two
            let _ = (home, env);
            Runtime::Nowhere
        }
    }

    /// The release of `source`, when this build has the key that checks it.
    #[cfg(feature = "install")]
    fn of_source(source: crate::server_program::ServerSource) -> Runtime {
        if source.release.is_some() {
            Runtime::Release(source)
        } else {
            Runtime::Nowhere
        }
    }
}

/// What the PHP of a browser needs from the person.
#[derive(Clone, Debug, Default)]
pub struct PhpRequest<'a> {
    pub runtime: Runtime,
    pub public: &'a [String],
    /// `--public-code`: the answer to the list of what every visitor can read.
    pub agreed: Option<&'a str>,
}

/// What the approved statements of a site show to every visitor, one line each.
fn statements_shown(entries: &[Entry]) -> Vec<String> {
    let shown = |entry: &Entry| entry.gives.as_ref().map_or_else(|| crate::sqlgate::settings::shown(&entry.template), |gives| gives.shown());
    entries.iter().map(|entry| format!("{} ({}): {}", entry.name, entry.kind.word(), shown(entry))).collect()
}

/// The approved statements of the folder of a site.
///
/// # Errors
///
/// A refusal (2) for a list that cannot be read, and for a statement that no visitor may run.
fn statements_of(folder: &Path) -> Result<Vec<Entry>, Failure> {
    let refused = |why: String| Failure::new(exit::REFUSED, "sdt-pack-statements", why);
    let Some(list) = azlin_sdt::statements::read_folder(folder).map_err(|error| failure(&error))? else { return Ok(Vec::new()) };
    let list = String::from_utf8_lossy(&list).into_owned();
    let texts = folder.join(azlin_sdt::statements::TEXT_FILE);
    if !texts.exists() {
        return Err(refused(format!("{} has a list of approved statements and no {}, so nobody can see what they show to every visitor: put it beside the list", folder.display(), azlin_sdt::statements::TEXT_FILE)));
    }
    let texts = fs::read_to_string(&texts).map_err(|error| Failure::io(&texts.display().to_string(), &error))?;
    crate::relay::store::parse_entries(&list, &texts, None).map_err(|why| refused(format!("{}: {why}", folder.display())))
}

/// The runtime and the statements of a folder, looked for when the packager asks. A failure of it is kept whole, because the packager hands on
/// errors that have no exit status of their own.
#[derive(Debug)]
struct Asked<'a> {
    folder: &'a Path,
    runtime: &'a Runtime,
    failed: RefCell<Option<Failure>>,
}

impl PartsSource for Asked<'_> {
    fn parts(&self) -> azlin_sdt::Result<Answer> {
        let found = match self.runtime {
            Runtime::NobodyToAsk => return Ok(Answer::Stays("a deploy key cannot say yes to the code that every visitor could read. Deploy from your computer when it is to run in the browser")),
            runtime => php_kit(runtime).and_then(|kit| match kit {
                Some(kit) => Ok(Answer::Parts(Box::new(Parts { kit, statements: statements_shown(&statements_of(self.folder)?) }))),
                None => Ok(Answer::Stays("there is no PHP runtime for the browser: this program can check no release, or the release has none")),
            }),
        };
        found.map_err(|failure| {
            let error = SdtError::input("php-browser", failure.message.clone());
            self.failed.replace(Some(failure));
            error
        })
    }
}

/// The PHP runtime for the browser. `None`: this build can check no release, or the release has none.
fn php_kit(runtime: &Runtime) -> Result<Option<Kit>, Failure> {
    match runtime {
        Runtime::Nowhere | Runtime::NobodyToAsk => Ok(None),
        Runtime::Folder(dir) => Kit::read(dir).map(Some),
        #[cfg(feature = "install")]
        Runtime::Release(source) => crate::server_program::php_for_browsers(source)
            .map_err(|failure| if failure.code == "source-unreachable" { Failure { message: format!("{}. The PHP of this site runs in the browser, and its runtime comes from there: try again later, or give a folder with it (--php-runtime DIR)", failure.message), ..failure } } else { failure })?
            .map(|bytes| Kit::unpack(&bytes))
            .transpose(),
    }
}

/// The most days a file may be valid, as the most a signed record may be.
pub const MAX_VALID_DAYS: u64 = crate::issue::MAX_VALID_DAYS;

/// The days of `--valid-days` for the end that a file names (`package`, and `deploy` of a folder): from 1 to [`MAX_VALID_DAYS`].
///
/// # Errors
///
/// A usage failure (64) for a word that is no number of days in that range.
pub fn file_valid_days(parsed: &Parsed) -> Result<Option<u64>, Failure> {
    let Some(text) = parsed.value("valid-days") else { return Ok(None) };
    match text.parse::<u64>() {
        Ok(days) if (1..=MAX_VALID_DAYS).contains(&days) => Ok(Some(days)),
        _ => Err(Failure::usage(format!("--valid-days is a number of days from 1 to {MAX_VALID_DAYS}"))),
    }
}

/// What [`package_folder`] made, and what was said on the way.
#[derive(Debug)]
pub struct Built {
    pub made: pack::Packaged,
    /// What was done that the person should read (the owner key moved into the keyring, an `azproxy.json` was made of the `sdt.toml`).
    pub notes: Vec<String>,
}

/// Packages a folder with the owner key and the ledger of this computer, and adds the build to the list of the builds of each host.
/// A list that cannot be written is a sentence in `Built::notes`: the file is made.
///
/// # Errors
///
/// A refusal (2) for the first check that the folder fails (the sentence names the file and the way out), (74) for the disk,
/// (78) for a damaged key file.
pub fn package_folder(home: &Home, request: &FolderRequest<'_>, limits: &SdtLimits, rng: &mut dyn Rng) -> Result<Built, Failure> {
    let mut built = package_as(home, request, limits, None, &mut LocalLedger { home: home.dir() }, rng)?;
    for host in &built.made.hosts {
        if let Err(failure) = builds::record(home, host, Build { version: built.made.version, root: built.made.build_id, time: request.now }) {
            built.notes.push(format!("the build is not in the list of builds of {host} ({}): azproxy deploy cannot name it", failure.message));
        }
    }
    Ok(built)
}

/// Packages a folder with keys and a ledger of the caller: for a computer that has a deploy key and no owner key ([`crate::deploykey::send`]).
///
/// # Errors
///
/// As [`package_folder`].
pub fn package_with(home: &Home, request: &FolderRequest<'_>, limits: &SdtLimits, keys: &OwnerKeys, ledger: &mut dyn pack::Ledger, rng: &mut dyn Rng) -> Result<Built, Failure> {
    package_as(home, request, limits, Some(keys), ledger, rng)
}

/// `None` as `keys`: the owner keys of this computer, which are made when there are none.
fn package_as(home: &Home, request: &FolderRequest<'_>, limits: &SdtLimits, keys: Option<&OwnerKeys>, ledger: &mut dyn pack::Ledger, rng: &mut dyn Rng) -> Result<Built, Failure> {
    // The folder is looked at before the owner's keys are asked for: a folder that has no azproxy.json needs no key.
    let site = sitefile::read(request.folder, PROGRAM_VERSION, limits).map_err(|error| failure(&error))?;
    crate::package::closed::look(request.folder, &site.meta, limits)?;
    // A list that cannot be read is a reason to stop only for a site that uses it in the browser, which reads it again and says so.
    let reads_have_rules = statements_of(request.folder).is_ok_and(|entries| !entries.is_empty() && entries.iter().all(|entry| entry.gives.is_some()));
    let halves = crate::package::functions::prepare(request.folder, &site.meta, reads_have_rules)?;
    let asked_for = Asked { folder: request.folder, runtime: &request.php.runtime, failed: RefCell::new(None) };
    let browser = BrowserPhp { source: &asked_for, public: request.php.public, reads_have_rules, agreed: request.php.agreed };
    let until = match request.valid_days {
        Some(days) if (1..=MAX_VALID_DAYS).contains(&days) => Some(request.now.saturating_add(days * 86_400)),
        Some(_) => return Err(Failure::usage(format!("--valid-days is a number of days from 1 to {MAX_VALID_DAYS}"))),
        None => None,
    };
    let generator = format!("azproxy {PROGRAM_VERSION}");
    let mut notes = Vec::new();
    let held;
    let keys: &OwnerKeys = match keys {
        Some(keys) => keys,
        None => {
            held = home.owner_keys(true)?;
            notes.clone_from(&held.notes);
            &held.keys
        }
    };
    let asked = pack::Request { folder: request.folder, out: request.out, version: request.version, allow: request.allow, now: request.now, until, generator: &generator, program_version: PROGRAM_VERSION, browser: Some(&browser) };
    #[cfg(feature = "smaller")]
    let smaller = azlin_optimize::site::Smaller::new(Some(home.dir())).telling(pictures_so_far);
    #[cfg(feature = "smaller")]
    let optimizer: Option<&dyn pack::Optimizer> = Some(&smaller);
    #[cfg(not(feature = "smaller"))]
    let optimizer: Option<&dyn pack::Optimizer> = None;
    let made = pack::pack_smaller(&asked, &halves.own, optimizer, ledger, keys, limits, rng).map_err(|error| asked_for.failed.take().unwrap_or_else(|| failure(&error)))?;
    notes.extend(halves.notes);
    notes.extend(made.made.as_deref().map(sitefile::made_text));
    Ok(Built { made, notes })
}

/// A site with many new pictures takes minutes, and the person sees that it goes on.
#[cfg(feature = "smaller")]
fn pictures_so_far(done: usize, all: usize) {
    // drop: not `eprintln!`, which panics when nobody reads the standard error any more
    let _ = writeln!(std::io::stderr(), "azproxy: {done} of {all} pictures are done");
}

/// `azproxy package FOLDER FILE.sdt` and `azproxy package OLD.sdt NEW.sdt`.
///
/// # Errors
///
/// A usage failure (64) for words that do not fit, a refusal (2) for the first check that the folder fails (the sentence names the file
/// and the way out), (74) for the disk, (78) for a damaged key file.
pub fn package_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    // A folder without a site file is a project: a PHP site is taken apart (package::repo_command), and FILE.sdt may wait; finished pages get
    // their azproxy.json (project::ready).
    let (from, to) = match parsed.positionals.as_slice() {
        [from, to] => (from, Some(to)),
        [from] if Path::new(from).is_dir() && !sitefile::present(Path::new(from)) => (from, None),
        _ => return Err(Failure::usage("package: give the folder and the file to write: azproxy package FOLDER FILE.sdt (a folder without azproxy.json: azproxy package REPO --site HOST). Try: azproxy help package")),
    };
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let home = home_of(env)?;
    let folder = Path::new(from);
    let is_new = folder.is_dir() && !sitefile::present(folder);
    let hosts = parsed.values("site");
    let wanted = Wanted::of(parsed, "package", hosts.first().copied())?;
    if is_new {
        if let Look::Php(name) = project::look(folder)? {
            if parsed.has("allow-found") {
                return Err(Failure::usage("package: --allow-found goes with a folder that has an azproxy.json, where it writes the files; for this one give --allow PATH"));
            }
            if let Some(flag) = wanted.flag() {
                return Err(Failure::usage(format!("package: --{flag} goes with a folder of finished pages, and {from} is {name}")));
            }
            if parsed.has("optimize") {
                return Err(Failure::usage("package: --optimize goes with a folder that has an azproxy.json, where it writes what is made smaller"));
            }
            if parsed.has("files") && parsed.has("dry-run") {
                return Err(Failure::usage("package: --files lists what is in the .sdt file, and --dry-run makes none"));
            }
            return crate::package::repo_command(parsed, env, &home, &limits, (from.as_str(), to.map(String::as_str)), out, err);
        }
    }
    let Some(to) = to else { return Err(Failure::usage("package: give the file to write: azproxy package FOLDER FILE.sdt --site HOST")) };
    if parsed.has("optimize") && !folder.is_dir() {
        return Err(Failure::usage("package: --optimize goes with a folder, where it writes into azproxy.json"));
    }
    if parsed.has("files") && !folder.is_dir() {
        return Err(Failure::usage("package: --files goes with a folder; a file of an earlier version is written again as it is"));
    }
    for flag in ["overlay", "sql", "engine", "dry-run", "no-history", "fix-history", "lenient"] {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("package: --{flag} goes with the folder of a PHP site that has no azproxy.json (azproxy package REPO --site HOST)")));
        }
    }
    if folder.is_file() {
        if let Some(flag) = wanted.flag() {
            return Err(Failure::usage(format!("package: --{flag} goes with a folder")));
        }
        return migrate(parsed, env, &home, &limits, (from.as_str(), to.as_str()), out, err);
    }
    if is_new && hosts.len() > 1 {
        return Err(Failure::usage(format!("package: {from} has no azproxy.json: name one host with --site HOST, and write the others into the azproxy.json that azproxy makes")));
    }
    if !is_new && parsed.has("site") && (!folder.is_dir() || hosts.len() > 1 || !project::is_unnamed(folder, &limits.sdt)?) {
        return Err(Failure::usage("package: --site goes with a file of an earlier version (azproxy package OLD.sdt NEW.sdt --site HOST) or a folder without azproxy.json; the host of this folder is in its azproxy.json"));
    }
    if folder.is_dir() {
        project::ready(folder, &wanted, &limits.sdt, &mut OsRng, err)?;
    }
    let version = parsed.value("version").map(|text| text.parse::<u64>().map_err(|_| Failure::usage("--version is a whole number"))).transpose()?;
    let allow: Vec<String> = parsed.values("allow").iter().map(|path| (*path).to_string()).collect();
    let secret_ok: Vec<String> = parsed.values("secret-ok").iter().map(|place| (*place).to_string()).collect();
    let valid_days = file_valid_days(parsed)?;
    if parsed.has("allow-found") {
        allow_found(Path::new(from), &allow, &limits.sdt, err)?;
    }
    if let Some(words) = parsed.value("optimize") {
        optimize(Path::new(from), words, &limits.sdt, err)?;
    }
    let built = package_folder(&home, &FolderRequest { folder: Path::new(from), out: Path::new(to), version, allow: &allow, now: env.now, valid_days, php: PhpRequest { runtime: Runtime::of(parsed.value("php-runtime"), &home, env), public: &secret_ok, agreed: parsed.value("public-code") } }, &limits.sdt, &mut OsRng)?;
    for note in &built.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    for warning in &built.made.warnings {
        let _ = writeln!(err, "azproxy: warning: {warning}");
    }
    say_made(parsed, out, from, to, &built.made)?;
    Ok(exit::OK)
}

/// `--allow-found`: every file of the folder that looks like a secret is named in `package.allow` of its `azproxy.json`, and `err` says each. A file
/// that no library brings (`.env`, `id_rsa`, `.git/`) stays refused: it is named by itself or not at all.
pub(crate) fn allow_found(folder: &Path, allow: &[String], limits: &SdtLimits, err: &mut dyn Write) -> Result<(), Failure> {
    let found = pack::suspects(folder, allow, PROGRAM_VERSION, limits).map_err(|error| failure(&error))?;
    let (own, rest): (Vec<_>, Vec<_>) = found.into_iter().partition(pack_checks::Suspect::is_own);
    pack_checks::refuse_suspects(&own).map_err(|error| failure(&error))?;
    if rest.is_empty() {
        return Ok(());
    }
    let paths: Vec<String> = rest.iter().map(|one| one.path.clone()).collect();
    rewrite(folder, limits, err, |base| sitefill::allow(base, &paths, PROGRAM_VERSION))?;
    for one in &rest {
        let _ = writeln!(err, "azproxy: package.allow of {} names {}", sitefile::FILE, one.text());
    }
    Ok(())
}

/// The words of `--optimize`: `pictures`, `texts`, `copies` with commas between them, or `all`, or `none`.
fn parts_of(words: &str) -> Result<Vec<sitefill::Part>, Failure> {
    match words {
        "all" => Ok(sitefill::Part::ALL.to_vec()),
        "none" => Ok(Vec::new()),
        words => {
            if let Some(word) = words.split(',').find(|word| !sitefill::Part::ALL.iter().any(|part| part.word() == *word)) {
                return Err(Failure::usage(format!("--optimize: {word:?} is not known here: give all, none, or some of pictures, texts and copies (example: --optimize pictures,copies)")));
            }
            Ok(sitefill::Part::ALL.into_iter().filter(|part| words.split(',').any(|word| word == part.word())).collect())
        }
    }
}

/// The largest `azproxy.json` that is read for [`optimized`].
const MAX_SITE_FILE: u64 = 1024 * 1024;

/// What the `azproxy.json` of a folder has made smaller; `None` for a folder without one.
///
/// # Errors
///
/// (74) for a file that cannot be read, (2) for one that is no `azproxy.json`.
pub fn optimized(folder: &Path) -> Result<Option<Vec<sitefill::Part>>, Failure> {
    let path = folder.join(sitefile::FILE);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = azlin_sdt::source::read_plain_file(&path, None, MAX_SITE_FILE).map_err(|error| failure(&error))?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::new(exit::REFUSED, "sdt-toml-syntax", format!("{} is no text", path.display())))?;
    sitefill::optimized(&text, PROGRAM_VERSION).map(Some).map_err(|error| failure(&error))
}

/// `--optimize LIST`: what the packager makes smaller is written into `optimize` of the folder's `azproxy.json`, for this build and the later ones.
pub(crate) fn optimize(folder: &Path, words: &str, limits: &SdtLimits, err: &mut dyn Write) -> Result<(), Failure> {
    let parts = parts_of(words)?;
    rewrite(folder, limits, err, |base| sitefill::optimize(base, &parts, PROGRAM_VERSION))
}

/// Changes the `azproxy.json` of a folder: the new text is written beside it and takes its place in one step. A text that stays as it is is not written.
pub(crate) fn rewrite(folder: &Path, limits: &SdtLimits, err: &mut dyn Write, change: impl FnOnce(&str) -> azlin_sdt::error::Result<String>) -> Result<(), Failure> {
    let path = folder.join(sitefile::FILE);
    // A folder with the file of before gets its azproxy.json now, as every other run gives it.
    if let Some(text) = sitefile::read(folder, PROGRAM_VERSION, limits).map_err(|error| failure(&error))?.made {
        sitefile::keep(folder, &text, &mut OsRng).map_err(|error| failure(&error))?;
        let _ = writeln!(err, "azproxy: {}", sitefile::made_text(&path));
    }
    let base = fs::read_to_string(&path).map_err(|error| Failure::new(exit::IO, "sdt-io", format!("{} cannot be read: {error}", path.display())))?;
    let text = change(&base).map_err(|error| failure(&error))?;
    if text == base {
        return Ok(());
    }
    let mut part = PartFile::create(&path, &mut OsRng).map_err(|error| failure(&error))?;
    part.write_all(text.as_bytes()).map_err(|error| Failure::new(exit::IO, "sdt-io", format!("{} cannot be written: {error}", path.display())))?;
    part.commit().map_err(|error| failure(&error))
}

/// The number of the new file of a migration: one above the old file and one above every build of the hosts that this computer knows,
/// or the number that was asked for when that is above the builds.
fn migrated_version(asked: Option<u64>, old: u64, known: Option<u64>, hosts: &[String]) -> Result<u64, Failure> {
    let host = hosts.first().map_or("the site", String::as_str);
    match (asked, known) {
        (Some(wanted), Some(top)) if wanted <= top => Err(Failure::new(exit::REFUSED, "sdt-pack-version", format!("version {top} is the highest build of {host} on this computer; this build is {wanted}: package without --version, or give a number above {top}"))),
        (Some(wanted), _) => Ok(wanted),
        (None, _) => old.max(known.unwrap_or(0)).checked_add(1).ok_or_else(|| Failure::new(exit::REFUSED, "sdt-pack-version", format!("the version of {host} is the last number there is"))),
    }
}

/// `azproxy package OLD.sdt NEW.sdt --site HOST`: the file of an earlier version, opened with the owner's key, written again as the zip form.
fn migrate(parsed: &Parsed, env: &Env, home: &Home, limits: &Limits, (from, to): (&str, &str), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.has("allow") || parsed.has("allow-found") {
        return Err(Failure::usage("package: --allow goes with a folder; a file of an earlier version is written again as it is"));
    }
    let hosts: Vec<String> = parsed.values("site").iter().map(|host| (*host).to_string()).collect();
    if hosts.is_empty() {
        return Err(Failure::usage(format!("package: {from} is a file of an earlier version and does not say which host it serves: add --site HOST (for example --site pages.example.org)")));
    }
    for host in &hosts {
        if !crate::store::valid_site_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
        }
    }
    let asked = parsed.value("version").map(|text| text.parse::<u64>().map_err(|_| Failure::usage("--version is a whole number"))).transpose()?;
    let owner = home.owner_keys(false)?;
    for note in &owner.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    let source = FileSource::open(Path::new(from)).map_err(|error| failure_of(from, &error))?;
    let container = Container::open(source, &owner.keys.slot_secret, &OpenOptions { limits: limits.sdt.clone(), publisher: None }).map_err(|error| failure_of(from, &error))?;
    let mut known = None;
    for host in &hosts {
        known = known.max(azlin_sdt::builds::highest(home.dir(), host).map_err(|error| failure(&error))?);
    }
    let version = migrated_version(asked, container.version(), known, &hosts)?;
    let generator = format!("azproxy {PROGRAM_VERSION}");
    let how = Conversion { hosts: &hosts, version: Some(version), built_at: env.now, generator: &generator, program_version: PROGRAM_VERSION };
    let part = PartFile::create(Path::new(to), &mut OsRng).map_err(|error| failure_of(to, &error))?;
    let (writer, written) = convert::convert(&container, &how, &owner.keys, &limits.sdt, &mut OsRng, BufWriter::new(part)).map_err(|error| failure_of(from, &error))?;
    let part = writer.into_inner().map_err(|error| Failure::io(to, error.error()))?;
    pack::read_back(part.part_path(), &written, PROGRAM_VERSION, &limits.sdt).map_err(|error| failure_of(to, &error))?;
    part.commit().map_err(|error| failure_of(to, &error))?;
    record_builds(home, &hosts, version, written.build_id, env.now, err);
    let files = container.manifest().files.len();
    say(out, &made_lines(&Made { from, to, files, variants: written.entries.saturating_sub(files), size: written.size, version, root: &written.build_id, publisher: &written.publisher, fates: &Fates::default(), places: 0, sent: Sent::default(), years: Years::default() }, true))?;
    Ok(exit::OK)
}

/// `azproxy template list`, `azproxy template init NAME [DIR]` and `azproxy template schema`.
///
/// # Errors
///
/// A usage failure (64) for a word that is no verb or a name that is no template, (74) for a folder that cannot be written.
pub fn template_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => {
            for template in &templates::TEMPLATES {
                say(out, &format!("{}\n", templates::list_line(template)))?;
            }
            say(out, "Next: azproxy template init NAME writes the folder of a template\n")?;
            Ok(exit::OK)
        }
        ["schema"] => {
            say(out, &siteschema::text_of_schema())?;
            Ok(exit::OK)
        }
        ["init"] => Err(Failure::usage(format!("template init: name the template: azproxy template init NAME [DIR]. The names: {}", templates::names().join(", ")))),
        ["init", name] | ["init", name, _] => {
            let template = templates::find(name).ok_or_else(|| Failure::usage(format!("template init: there is no template {name:?}. The names: {}", templates::names().join(", "))))?;
            let dir = words.get(2).copied().unwrap_or(*name);
            let start = Start::of(parsed, template)?;
            init(template, dir, &start, out)?;
            if start.download {
                crate::template_parts::get(&azdrive_cli::transport::UreqTransport::new(), name, Path::new(dir), &start.language, start.small, out)?;
            }
            say(out, &templates::next_lines(template, dir, start.host.is_some(), start.download).iter().map(|line| format!("{line}\n")).collect::<String>())?;
            Ok(exit::OK)
        }
        _ => Err(Failure::usage("template: the words are list, init NAME [DIR] and schema. Try: azproxy help template")),
    }
}

/// What the flags of `template init` say of the new site.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Start {
    host: Option<String>,
    download: bool,
    language: String,
    /// The app keeps its data in a file of its own.
    small: bool,
}

impl Start {
    fn of(parsed: &Parsed, template: &Template) -> Result<Start, Failure> {
        let has_setup = template.files.iter().any(|file| file.path == SETUP_FILE);
        if let Some(flag) = ["language", "database"].into_iter().find(|flag| !has_setup && parsed.value(flag).is_some()) {
            return Err(Failure::usage(format!("template init: --{flag} is for a template with a setup, and {} has none", template.name)));
        }
        let host = parsed.value("site").map(str::to_string);
        if let Some(host) = host.as_deref().filter(|host| !crate::store::valid_site_name(host)) {
            return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example www.example.org)")));
        }
        let language = parsed.value("language").unwrap_or(parts::OWN_LANGUAGE).to_string();
        if !parts::valid_language(&language) {
            return Err(Failure::usage(format!("{language:?} is no language of WordPress: de_DE_formal, fr_FR or en_US are some")));
        }
        let small = match parsed.value("database") {
            None | Some("small") => true,
            Some("outside") => false,
            Some(other) => return Err(Failure::usage(format!("template init: --database is small (a file of the app) or outside (a MySQL database), not {other:?}"))),
        };
        Ok(Start { host, download: parsed.has("download"), language, small })
    }

    /// The text of a file of the template, with the language and the kind of the database in the values of the setup.
    fn text(&self, path: &str, text: String) -> String {
        if path != SETUP_FILE {
            return text;
        }
        let outside = if self.small { "" } else { ",\n  \"database\": \"outside\"" };
        text.replace(&format!("\"language\": \"{}\"", parts::OWN_LANGUAGE), &format!("\"language\": \"{}\"{outside}", self.language))
    }
}

/// The values of the setup of a new site, beside `azproxy.json`.
pub(crate) const SETUP_FILE: &str = "setup.json";

/// Writes the files of `template` into `dir`. A file that is there already is left as it is, and the answer says so.
fn init(template: &Template, dir: &str, start: &Start, out: &mut dyn Write) -> Result<(), Failure> {
    let folder = Path::new(dir);
    if folder.exists() && !folder.is_dir() {
        return Err(Failure::new(exit::REFUSED, "template-folder", format!("{dir} is a file: name a folder for the template, for example azproxy template init {} {}-site", template.name, template.name)));
    }
    let mut lines = String::new();
    for (path, text) in templates::render(template, dir, start.host.as_deref()) {
        let text = start.text(&path, text);
        let target = folder.join(&path);
        let shown = target.display();
        if fs::symlink_metadata(&target).is_ok() {
            lines.push_str(&format!("kept {shown} (it is there already)\n"));
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| Failure::io(&parent.display().to_string(), &error))?;
        }
        // create_new fails for anything that is at the name, a link too, so a file that appeared since the look above is never written over.
        let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                lines.push_str(&format!("kept {shown} (it is there already)\n"));
                continue;
            }
            Err(error) => return Err(Failure::io(&shown.to_string(), &error)),
        };
        file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(|error| Failure::io(&shown.to_string(), &error))?;
        lines.push_str(&format!("wrote {shown}\n"));
    }
    say(out, &lines)
}

#[cfg(test)]
#[path = "packager_test.rs"]
mod tests;
