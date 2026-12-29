//! `azproxy parts`: what a site is made of, and its update to newer versions with a way back.
//!
//! The folder of the site on this computer gets the new files. From it a version is made that only a preview sees ([`Servers::stage`]); its pages are compared
//! with the ones of the live site, and then everybody gets it. The same pages are asked again, and the version before comes back by itself when one is
//! worse. The order of the steps, the record on the disk and the way back are those of [`azlin_update_flow::flow`].
//!
//! The way back changes the program and never the data of the visitors. When the new version has another form of its data, the older program may not be
//! able to read it: then a person decides, and hears what is not in the copy.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    parts,
    text::hex,
    updates::{self, AddonKind, Addons, Knowledge},
};
use azlin_update_flow::{
    check::{compare, Finding, Findings, Sides, MOST_WHY},
    flow::{self, BackAlone, Bench, Closed, End, Hands, Opened, Overtime, Report, Task, Trouble, When},
    journal::{Journal, Place, Stage},
    lock,
    part::{Have, Kind, Newer, Offer, Part, Way, Weight, Where},
    said::Said,
};
use azul_storage::{CallLimits, HttpCall, Method, Transport};

use crate::packager::failure_of;

/// The most pages that are compared: the ones that the app names, and the first ones that its front page links to.
const MOST_PAGES: usize = 12;
/// How often a page that starts slowly or fails is asked, and the time between.
const ASKS: usize = 5;

// ---------------------------------------------------------------------------------------------------------------
// what is there, and what is newer

/// A file that brings a new version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A part that this program knows, with its SHA-256.
    Known(&'static parts::Part),
    /// What the directory of the makers names.
    Makers { kind: AddonKind, slug: String, url: String },
}

/// One part of a site with what is offered for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub part: Part,
    pub source: Option<Source>,
}

const fn kind_of(kind: AddonKind) -> Kind {
    match kind {
        AddonKind::Plugin => Kind::Plugin,
        AddonKind::Theme => Kind::Theme,
    }
}

fn get(transport: &dyn Transport, url: &str, most: u64) -> Result<Vec<u8>, String> {
    let call = HttpCall { method: Method::Get, url: url.to_string(), headers: Vec::new(), body: Vec::new(), content_type: String::new(), limits: CallLimits::object(most) };
    let reply = transport.send(&call).map_err(|why| format!("{url} cannot be reached: {why}"))?;
    if reply.status == 200 { Ok(reply.body) } else { Err(format!("{url} answered with status {}", reply.status)) }
}

/// The parts of the site `host` in the folder `dir`, each with the newest version. A directory that does not answer is said for its part.
///
/// # Errors
///
/// A refusal (2) for a site of which nothing is known.
pub fn look(transport: &dyn Transport, dir: &Path, host: &str) -> Result<(Knowledge, Vec<Found>), Failure> {
    let knowledge = updates::of_folder(dir).map_err(|error| failure_of("the parts", &error))?.ok_or_else(|| Failure::new(exit::REFUSED, "no-parts", format!("{} holds no app whose versions this program knows", dir.display())))?;
    let place = Where::Site(host.to_string());
    let have = |version: Option<String>| version.map_or(Have::NotKnown, Have::Version);
    let newer = |version: String| Offer::Newer(Newer { version, weight: Weight::Ordinary, news: String::new(), bytes: None, away_seconds: None });
    let mut out = Vec::new();
    let (version, _) = updates::core_in(dir, &knowledge.core);
    let offered = knowledge.newest_core().and_then(|part| updates::version_of_part(part).map(|version| (part, version)));
    let (offer, source) = match (&version, offered) {
        (Some(version), Some((part, new))) if updates::order(version, &new).is_lt() => (newer(new), Some(Source::Known(part))),
        (Some(_), Some(_)) => (Offer::None, None),
        (_, None) | (None, _) => (Offer::NoAnswer("its version is not known".into()), None),
    };
    let part = Part { id: format!("framework@{host}"), kind: Kind::Framework, name: knowledge.core.name.clone(), place: place.clone(), have: have(version), offer, way: Way::Flow, kept: None };
    out.push(Found { part, source });
    for kind in &knowledge.addons {
        for addon in updates::addons_in(dir, kind) {
            let asked = kind.asks_at(&addon.slug).ok_or_else(|| "it has no name in the directory".to_string()).and_then(|url| get(transport, &url, updates::MOST_ANSWER)).and_then(|answer| kind.read_answer(&addon.slug, &answer).map_err(|error| error.to_string()));
            let (offer, source) = match (&addon.version, asked) {
                (_, Err(why)) => (Offer::NoAnswer(why), None),
                (Some(version), Ok(new)) if updates::order(version, &new.version).is_ge() => (Offer::None, None),
                (Some(_) | None, Ok(new)) => (newer(new.version), Some(Source::Makers { kind: kind.kind, slug: addon.slug.clone(), url: new.url })),
            };
            let part = Part { id: format!("{}:{}@{host}", kind_of(kind.kind).word(), addon.slug), kind: kind_of(kind.kind), name: addon.name, place: place.clone(), have: have(addon.version), offer, way: Way::Flow, kept: None };
            out.push(Found { part, source });
        }
    }
    Ok((knowledge, out))
}

// ---------------------------------------------------------------------------------------------------------------
// the files

/// The new files of an update, by their paths in the folder of the site, and the folders that hold nothing else.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fresh {
    files: BTreeMap<String, Vec<u8>>,
    replaces: Vec<String>,
}

/// Downloads the new files of `wanted` into memory. A part that this program knows is compared with its SHA-256. An addition, like a plugin, comes from
/// the directory of its makers over HTTPS without a checksum; its size and its paths are limited.
///
/// # Errors
///
/// Why one cannot be had.
pub fn fetch(transport: &dyn Transport, knowledge: &Knowledge, wanted: &[&Found]) -> Result<Fresh, String> {
    let mut fresh = Fresh::default();
    for found in wanted {
        let Some(source) = &found.source else { return Err(format!("there is no newer version of {}", found.part.name)) };
        let mut own: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut put = |path: &str, bytes: &[u8]| {
            own.insert(path.to_string(), bytes.to_vec());
            Ok(())
        };
        match source {
            Source::Known(part) => {
                let bytes = get(transport, part.url, part.most_bytes)?;
                match parts::known(part, &bytes) {
                    parts::Known::Yes => {}
                    parts::Known::Other(sum) => return Err(format!("{} is another file than the one that this program knows (sha256 {sum})", part.url)),
                }
                parts::unpack(part, parts::OWN_LANGUAGE, &bytes, &mut put).map_err(|error| error.to_string())?;
                fresh.replaces.extend(knowledge.core.replaces.iter().cloned());
            }
            Source::Makers { kind, slug, url } => {
                let addons = addons_of(knowledge, *kind)?;
                let bytes = get(transport, url, updates::MOST_ADDON)?;
                addons.unpack(slug, &bytes, &mut put).map_err(|error| error.to_string())?;
                fresh.replaces.push(format!("{}/{slug}", addons.folder));
            }
        }
        fresh.files.extend(own);
    }
    Ok(fresh)
}

fn addons_of(knowledge: &Knowledge, kind: AddonKind) -> Result<&Addons, String> {
    knowledge.addons.iter().find(|addons| addons.kind == kind).ok_or_else(|| "this kind of addition is not known here".to_string())
}

fn named(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// What is at a path of the folder now, and is kept there.
fn copy_all(from: &Path, to: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(from).map_err(|error| named(from, &error))?;
    if meta.is_dir() {
        fs::create_dir_all(to).map_err(|error| named(to, &error))?;
        for entry in fs::read_dir(from).map_err(|error| named(from, &error))? {
            let entry = entry.map_err(|error| named(from, &error))?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(format!("{} is no file and no folder", from.display()));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|error| named(parent, &error))?;
    }
    fs::copy(from, to).map(drop).map_err(|error| named(to, &error))
}

/// Takes a file or a folder away; one that is not there is gone already.
fn take_away(path: &Path) -> Result<(), String> {
    let done = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    };
    done.map_err(|error| named(path, &error))
}

/// The copy of all that an update changes: the files and folders as they were, and the list of paths that were not there.
struct Copy {
    dir: PathBuf,
}

impl Copy {
    fn list(&self) -> PathBuf {
        self.dir.join("paths")
    }

    /// Copies the `paths` of the folder `site`. The list of paths is written last, so a copy without it was broken off and is thrown away.
    fn make(&self, site: &Path, paths: &[String]) -> Result<(), String> {
        take_away(&self.dir)?;
        fs::create_dir_all(self.dir.join("files")).map_err(|error| named(&self.dir, &error))?;
        let mut list = String::new();
        for path in paths {
            let from = site.join(path);
            let is_there = fs::symlink_metadata(&from).is_ok();
            if is_there {
                copy_all(&from, &self.dir.join("files").join(path))?;
            }
            list.push_str(if is_there { "kept " } else { "new " });
            list.push_str(path);
            list.push('\n');
        }
        let part = self.dir.join("paths.part");
        fs::write(&part, list).and_then(|()| fs::File::open(&part)?.sync_all()).and_then(|()| fs::rename(&part, self.list())).map_err(|error| named(&part, &error))
    }

    /// Puts every path back as it was. It can be done twice.
    fn put_back(&self, site: &Path) -> Result<(), String> {
        let list = fs::read_to_string(self.list()).map_err(|error| named(&self.list(), &error))?;
        for line in list.lines() {
            let (kept, path) = line.split_once(' ').ok_or_else(|| format!("{} holds an odd line", self.list().display()))?;
            take_away(&site.join(path))?;
            if kept == "kept" {
                copy_all(&self.dir.join("files").join(path), &site.join(path))?;
            }
        }
        Ok(())
    }
}

impl Fresh {
    /// The paths that change: the folders that are replaced whole, and each file beside them.
    fn paths(&self) -> Vec<String> {
        let is_below = |file: &str| self.replaces.iter().any(|folder| file.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/')));
        self.replaces.iter().cloned().chain(self.files.keys().filter(|file| !is_below(file)).cloned()).collect()
    }

    fn write(&self, site: &Path) -> Result<(), String> {
        for folder in &self.replaces {
            take_away(&site.join(folder))?;
        }
        for (path, bytes) in &self.files {
            let file = site.join(path);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(|error| named(parent, &error))?;
            }
            fs::write(&file, bytes).map_err(|error| named(&file, &error))?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the servers and the pages

/// What an update does on the servers of the site. The real one runs the commands of this program; the tests have one in memory.
pub trait Servers {
    /// Uploads the folder as a preview. Visitors still get the old version; a browser with the returned word gets the new one.
    ///
    /// # Errors
    ///
    /// The servers do not have it.
    fn stage(&mut self) -> Result<String, String>;
    /// Everybody gets the staged version.
    ///
    /// # Errors
    ///
    /// Not every server gives it.
    fn live(&mut self) -> Result<(), String>;
    /// Everybody gets the version before.
    ///
    /// # Errors
    ///
    /// Not every server gives it.
    fn back(&mut self) -> Result<(), String>;
    /// Asks for a page of the site, as the browser of the preview `word` or as any other: its status and the page.
    ///
    /// # Errors
    ///
    /// No answer.
    fn page(&mut self, path: &str, preview: Option<&str>) -> Result<(u16, Vec<u8>), String>;
    fn pause(&mut self);
}

/// The pages of the same site that a page links to, in their order: plain paths only, no words behind `?`.
fn links(host: &str, page: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(page);
    let mut out: Vec<String> = Vec::new();
    for piece in text.split("href=").skip(1) {
        let Some(quote) = piece.chars().next().filter(|c| "\"'".contains(*c)) else { continue };
        let Some(link) = piece[1..].split(quote).next() else { continue };
        let path = [format!("https://{host}"), format!("http://{host}")].iter().find_map(|start| link.strip_prefix(start.as_str())).unwrap_or(link);
        let is_page = path.starts_with('/') && !path.starts_with("//") && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.%~".contains(&b));
        let is_file = path.rsplit('/').next().is_some_and(|last| last.contains('.'));
        if is_page && !is_file && !out.iter().any(|have| have == path) {
            out.push(path.to_string());
        }
    }
    out
}

struct SiteHands<'a> {
    host: String,
    folder: PathBuf,
    knowledge: Knowledge,
    fresh: Fresh,
    copy: Copy,
    servers: &'a mut dyn Servers,
    pages: Vec<String>,
    schema: Schema,
}

/// Whether the new version has another form of its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Schema {
    Same,
    Changes,
    NotKnown,
}

impl SiteHands<'_> {
    fn ask(&mut self, path: &str, preview: Option<&str>) -> Finding {
        let mut last = Finding::NotTested("not asked".into());
        for turn in 0..ASKS {
            if turn > 0 {
                self.servers.pause();
            }
            last = match self.servers.page(path, preview) {
                Ok((status, page)) => Finding::Page { status, bytes: page.len() as u64 },
                Err(why) => Finding::Bad(why.into()),
            };
            // an app that starts answers 503 for a while
            if matches!(last, Finding::Page { status, .. } if status < 500) {
                break;
            }
        }
        last
    }

    fn ask_all(&mut self, preview: Option<&str>) -> Findings {
        let mut out = Findings::default();
        for path in self.pages.clone() {
            let found = self.ask(&path, preview);
            out.note(&path, found);
        }
        out
    }

    /// The pages of the app, and the first ones that its front page links to.
    fn choose_pages(&mut self) {
        let mut pages = self.knowledge.pages.clone();
        if let Ok((200, page)) = self.servers.page("/", None) {
            for link in links(&self.host, &page) {
                // the name of a finding is as long as this at most, and the page is asked by it later
                if link.chars().count() <= MOST_WHY && !pages.contains(&link) {
                    pages.push(link);
                }
            }
        }
        pages.truncate(MOST_PAGES);
        self.pages = pages;
    }

    /// The live site gives the new version, or did for a moment: this file is there.
    fn live_file(&self) -> PathBuf {
        self.copy.dir.with_extension("live")
    }
}

/// The copy holds the files of the site. Orders and comments of visitors are in the database and stay there on the way back, so a site stays open during
/// its update. [`Hands::back_alone`] checks whether the old version can read the database.
fn stays_open() -> Closed {
    Closed::NotNeeded("the way back changes files and no data".into())
}

/// Every question and every upload has its own end ([`Overtime::EndsItself`]); this is more than all of them together.
const STEP_TIME: Duration = Duration::from_secs(3600);

impl Hands for SiteHands<'_> {
    fn begins(&mut self, _journal: &Journal) {}

    fn limit(&self, _stage: Stage) -> Duration {
        STEP_TIME
    }

    fn may_begin(&mut self, _before: &Findings) -> Result<(), Said> {
        Ok(())
    }

    fn close(&mut self) -> Closed {
        stays_open()
    }

    fn closed(&mut self) -> Closed {
        stays_open()
    }

    fn open(&mut self) -> Opened {
        Opened::Answers
    }

    fn test(&mut self, when: When, before: &Findings) -> Findings {
        match when {
            When::Before => self.choose_pages(),
            When::After | When::Opened | When::Back if self.pages.is_empty() => {
                // an update that is taken up again asks the pages of its first round
                self.pages = before.iter().map(|(page, _)| page.to_string()).collect();
            }
            When::After | When::Opened | When::Back => {}
        }
        self.ask_all(None)
    }

    fn keep(&mut self) -> Result<String, Said> {
        self.copy.make(&self.folder, &self.fresh.paths())?;
        take_away(&self.live_file())?;
        Ok(self.copy.dir.display().to_string())
    }

    fn put_in(&mut self) -> Result<(), Said> {
        self.fresh.write(&self.folder)?;
        let word = self.servers.stage()?;
        // both are asked now: a page that somebody wrote since the first test is on both
        let live = self.ask_all(None);
        let preview = self.ask_all(Some(&word));
        let compared = compare(&live, &preview, Sides::Both);
        if !compared.worse.is_empty() {
            return Err(format!("in the preview {}", flow::Why::Worse(compared.worse)).into());
        }
        // written before the switch: a way back has to go to the servers from now on
        fs::write(self.live_file(), "").map_err(|error| named(&self.live_file(), &error))?;
        Ok(self.servers.live()?)
    }

    fn put_back(&mut self) -> Result<(), Said> {
        Ok(self.copy.put_back(&self.folder)?)
    }

    fn start_old(&mut self) -> Result<(), Said> {
        if self.live_file().exists() {
            self.servers.back()?;
            take_away(&self.live_file())?;
        }
        Ok(())
    }

    fn back_alone(&mut self) -> BackAlone {
        match self.schema {
            _ if !self.live_file().exists() => BackAlone::Yes,
            Schema::Same => BackAlone::Yes,
            Schema::Changes => BackAlone::AskFirst("nothing that was written, but the new version changed the form of the data, and the old one may not read it".into()),
            Schema::NotKnown => BackAlone::AskFirst("it is not known what: the form of the data is not known".into()),
        }
    }

    fn to_type(&self) -> String {
        format!("azproxy parts go-on --site {}", self.host)
    }

    fn trouble(&mut self, trouble: &Trouble) {
        eprintln!("AzProxy: the update of {} does not get on ({}, start {}). To go on with it: {}", self.host, trouble.stage.word(), trouble.starts, trouble.to_type);
    }

    fn tidy(&mut self, end: &End) {
        match end {
            // the copy stays for a way back by hand
            End::Done { .. } | End::Undecided { .. } | End::Broken { .. } => {}
            End::StayedOld { .. } | End::WentBack { .. } => {
                let _ = take_away(&self.copy.dir); // drop: the next update writes over it
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the update

/// Where the updates of a site keep their record: `updates/<host>` in the folder of azproxy.
#[derive(Clone, Debug)]
pub struct Desk {
    dir: PathBuf,
}

/// What was kept of the last update that was done, for a way back by hand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Last {
    pub from: String,
    pub to: String,
    pub at_ms: u64,
}

impl Desk {
    /// `host` was checked: it is a host name.
    #[must_use]
    pub fn new(home: &Path, host: &str) -> Desk {
        Desk { dir: home.join("updates").join(host) }
    }

    fn copy(&self) -> Copy {
        Copy { dir: self.dir.join("copy") }
    }

    fn last_file(&self) -> PathBuf {
        self.dir.join("last.json")
    }

    /// The last update that is in place and can be taken back.
    #[must_use]
    pub fn last(&self) -> Option<Last> {
        let value: serde_json::Value = serde_json::from_slice(&fs::read(self.last_file()).ok()?).ok()?;
        let text = |key: &str| value.get(key)?.as_str().map(str::to_string);
        Some(Last { from: text("from")?, to: text("to")?, at_ms: value.get("at_ms")?.as_u64()? })
    }

    /// The update that is not over: from which version to which. It waits for a person, or was broken off.
    #[must_use]
    pub fn open(&self) -> Option<(String, String)> {
        // a record that cannot be read is said when somebody updates: the list shows the parts all the same
        Place::new(&self.dir).read().ok().flatten().map(|journal| (journal.from, journal.to))
    }

    fn note_last(&self, last: Option<&Last>) -> Result<(), String> {
        match last {
            None => take_away(&self.last_file()),
            Some(last) => fs::write(self.last_file(), serde_json::json!({ "from": last.from, "to": last.to, "at_ms": last.at_ms }).to_string()).map_err(|error| named(&self.last_file(), &error)),
        }
    }
}

/// The names and versions of the parts as one text: `WordPress 7.1.2, Good Forms 5.9.3`.
fn words(parts: &[&Found], version: &dyn Fn(&Part) -> String) -> String {
    let all: Vec<String> = parts.iter().map(|found| format!("{} {}", found.part.name, version(&found.part))).collect();
    let text = all.join(", ");
    if text.chars().count() <= 300 { text } else { format!("{} parts ({})", all.len(), &hex(&azul_crypto::hash::sha256_parts(&[text.as_bytes()]))[..8]) }
}

fn failed(why: impl std::fmt::Display) -> Failure {
    Failure::new(exit::FAILED, "site-update", why.to_string())
}

/// Updates the parts `wanted` of the site `host` in `folder`.
///
/// # Errors
///
/// Nothing was changed: another update runs or is not over, or a file cannot be had.
#[allow(clippy::too_many_arguments)]
pub fn update(transport: &dyn Transport, desk: &Desk, folder: &Path, host: &str, knowledge: Knowledge, wanted: &[&Found], servers: &mut dyn Servers, clock: &dyn Fn() -> u64, on: &mut dyn FnMut(Stage)) -> Result<Report, Failure> {
    let turn = lock::take(&desk.dir).map_err(failed)?;
    let fresh = fetch(transport, &knowledge, wanted).map_err(|why| Failure::new(exit::TRY_LATER, "download", format!("{why}: nothing was changed")))?;
    let schema = schema_of(folder, &knowledge, &fresh);
    let from = words(wanted, &|part| match &part.have {
        Have::Version(version) => version.clone(),
        Have::NotInstalled | Have::NotKnown => "?".to_string(),
    });
    let to = words(wanted, &|part| part.newer().map_or_else(|| "?".to_string(), |newer| newer.version.clone()));
    let mut hands = SiteHands { host: host.to_string(), folder: folder.to_path_buf(), knowledge, fresh, copy: desk.copy(), servers, pages: Vec::new(), schema };
    let task = Task { part: format!("the site {host}"), from: from.clone(), to: to.clone() };
    let place = Place::new(&desk.dir);
    // the copy of the last update goes when this one keeps its own
    let report = flow::run(&turn, &task, &mut hands, &mut Bench { place: &place, clock, on, overtime: Overtime::EndsItself }).map_err(failed)?;
    let last = matches!(report.end, End::Done { .. }).then(|| Last { from, to, at_ms: clock() });
    desk.note_last(last.as_ref()).map_err(failed)?;
    Ok(report)
}

/// Whether the form of the data changes: read from the file of the new version.
fn schema_of(folder: &Path, knowledge: &Knowledge, fresh: &Fresh) -> Schema {
    let is_core = knowledge.core.replaces.iter().any(|path| fresh.replaces.contains(path));
    // an addition has its own tables, and no file of it says their form
    if !is_core {
        return Schema::NotKnown;
    }
    let (_, old) = updates::core_in(folder, &knowledge.core);
    match (old, knowledge.schema_in(&|path| fresh.files.get(path).map(Vec::as_slice))) {
        (Some(old), Some(new)) if old == new && fresh.replaces.len() == knowledge.core.replaces.len() => Schema::Same,
        (Some(old), Some(new)) if old != new => Schema::Changes,
        (_, _) => Schema::NotKnown,
    }
}

/// Which way a person takes for an update that waits, or for the last one that was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Takes up what was broken off, as far as it goes without a decision.
    GoOn,
    /// The version before.
    Back,
    /// The new version stays, although a test is worse.
    Stay,
}

/// Ends an update that is not over, or takes the last one back. None when there is nothing of the kind.
///
/// # Errors
///
/// Another update runs, or the record cannot be read.
#[allow(clippy::too_many_arguments)]
pub fn choose(choice: Choice, desk: &Desk, folder: &Path, host: &str, servers: &mut dyn Servers, clock: &dyn Fn() -> u64, on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, Failure> {
    let turn = lock::take(&desk.dir).map_err(failed)?;
    let place = Place::new(&desk.dir);
    let knowledge = updates::of_folder(folder).map_err(|error| failure_of("the parts", &error))?.ok_or_else(|| Failure::new(exit::REFUSED, "no-parts", format!("{} holds no app whose versions this program knows", folder.display())))?;
    // what a copy cannot tell any more: a person is asked before the program goes back
    let mut hands = SiteHands { host: host.to_string(), folder: folder.to_path_buf(), knowledge, fresh: Fresh::default(), copy: desk.copy(), servers, pages: Vec::new(), schema: Schema::NotKnown };
    let mut bench = Bench { place: &place, clock, on, overtime: Overtime::EndsItself };
    let now = Copy { dir: hands.copy.dir.with_extension("newer") };
    // a way back that was broken off goes on as one
    let is_backwards = now.list().exists();
    let is_open = place.read().map_err(failed)?.is_some();
    let mut backwards = Backwards { site: &mut hands, now };
    let done = match choice {
        Choice::Back if !is_open => {
            let Some(last) = desk.last() else { return Ok(None) };
            let task = Task { part: format!("the site {host}"), from: last.to, to: last.from };
            let report = flow::run(&turn, &task, &mut backwards, &mut bench).map_err(failed)?;
            if matches!(report.end, End::Done { .. }) {
                desk.note_last(None).map_err(failed)?;
            }
            return Ok(Some(report));
        }
        Choice::GoOn if is_backwards => flow::resume(&turn, &mut backwards, &mut bench),
        Choice::Stay if is_backwards => flow::stay_by_hand(&turn, &mut backwards, &mut bench),
        Choice::Back if is_backwards => flow::back_by_hand(&turn, &mut backwards, &mut bench),
        Choice::GoOn => flow::resume(&turn, backwards.site, &mut bench),
        Choice::Stay => flow::stay_by_hand(&turn, backwards.site, &mut bench),
        Choice::Back => flow::back_by_hand(&turn, backwards.site, &mut bench),
    }
    .map_err(failed)?;
    if let Some(report) = &done {
        let is_old = match report.end {
            End::Done { .. } => is_backwards,
            End::WentBack { .. } | End::StayedOld { .. } => !is_backwards,
            End::Undecided { .. } | End::Broken { .. } => return Ok(done),
        };
        let last = (!is_old && !is_backwards).then(|| Last { from: report.from.clone(), to: report.to.clone(), at_ms: clock() });
        if is_old || last.is_some() {
            desk.note_last(last.as_ref()).map_err(failed)?;
        }
    }
    Ok(done)
}

/// The way back from an update that is over: an update like any other, from the new version to the kept one, with tests before and after.
struct Backwards<'a, 'b> {
    site: &'a mut SiteHands<'b>,
    /// The version that runs now, for the way back of the way back.
    now: Copy,
}

impl Hands for Backwards<'_, '_> {
    fn begins(&mut self, journal: &Journal) {
        self.site.begins(journal);
    }

    fn limit(&self, stage: Stage) -> Duration {
        self.site.limit(stage)
    }

    fn may_begin(&mut self, _before: &Findings) -> Result<(), Said> {
        Ok(())
    }

    fn close(&mut self) -> Closed {
        stays_open()
    }

    fn closed(&mut self) -> Closed {
        stays_open()
    }

    fn open(&mut self) -> Opened {
        Opened::Answers
    }

    fn test(&mut self, when: When, before: &Findings) -> Findings {
        self.site.test(when, before)
    }

    fn keep(&mut self) -> Result<String, Said> {
        let file = self.site.copy.list();
        let list = fs::read_to_string(&file).map_err(|error| named(&file, &error))?;
        let paths: Vec<String> = list.lines().filter_map(|line| line.split_once(' ')).map(|(_, path)| path.to_string()).collect();
        self.now.make(&self.site.folder, &paths)?;
        Ok(self.now.dir.display().to_string())
    }

    fn put_in(&mut self) -> Result<(), Said> {
        fs::write(self.site.live_file(), "").map_err(|error| named(&self.site.live_file(), &error))?;
        self.site.put_back()?;
        self.site.start_old()
    }

    fn put_back(&mut self) -> Result<(), Said> {
        Ok(self.now.put_back(&self.site.folder)?)
    }

    fn start_old(&mut self) -> Result<(), Said> {
        // the servers have no way forward: the version is put on again from the folder
        self.site.servers.stage()?;
        fs::write(self.site.live_file(), "").map_err(|error| named(&self.site.live_file(), &error))?;
        Ok(self.site.servers.live()?)
    }

    /// The version that ran until a moment ago comes back: what it wrote, it reads.
    fn back_alone(&mut self) -> BackAlone {
        BackAlone::Yes
    }

    fn to_type(&self) -> String {
        self.site.to_type()
    }

    fn trouble(&mut self, trouble: &Trouble) {
        self.site.trouble(trouble);
    }

    fn tidy(&mut self, end: &End) {
        if end.is_over() {
            let _ = take_away(&self.now.dir); // drop: the next one writes over it
        }
    }
}

#[cfg(test)]
#[path = "site_parts_test.rs"]
mod tests;
