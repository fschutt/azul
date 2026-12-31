//! The watch itself: one look after the other. The kernel says at once that a file changed ([`crate::notice`]); what it does not say (processes,
//! ports) is asked every [`EVERY`]; the whole content of our programs and the setuid files are gone through slowly behind that.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant, SystemTime},
};

use azul_crypto::{
    hash::{HashRole, Hasher},
    sig::SigningKeys,
};
use serde::{Deserialize, Serialize};

use crate::{
    alert::{Alert, Cause, Ending, Group, LeftOut, List, Wall, What},
    board::goes_by_another,
    canary::Canaries,
    desk::{name_of, read_json, write_json, Desk, State},
    files::{self, Holds, Place},
    hex,
    item::{Item, Items, Kind, Mark},
    judge::{News, Quiet, Told, QUIET_MS},
    left::{self, Left},
    notice::{Heard, Notice, Told as KernelTells},
    lookout::{self, Fetch, Memory, Programs, Said, MEMORY, PROGRAMS},
    machine::{self, Finding},
    now_ms,
    numbers::How,
    packages::Packages,
    proc::{Door, Proc, Process},
    room::Room,
    sessions::{self, Late, Says, Session, Sessions, Why},
    setuid::{Step, Walk},
    share::{is_left_out, Left as NoPlace, Shares, Whose},
    signed::{Beat, Comes, Signed, Start},
    silence::{Silence, BEAT_MS},
    tell::{Line, Say, Tell},
};

/// The time between two looks.
pub const EVERY: Duration = Duration::from_millis(500);
/// A place that changes again and again is read once in this time.
const SAME_PLACE_MS: u64 = 500;
/// The bytes of our programs that are read again with each look.
const PIECE: usize = 64 << 10;
/// How long a look goes through the names of files: a name that the server has to fetch from its disk takes many times as long as another one. More in
/// the first round, which finds what is there.
const WALK: Duration = Duration::from_micros(750);
const WALK_FIRST: Duration = Duration::from_millis(20);
const NAMES: usize = 25;
/// One place is read whole again in this time, whatever the kernel said.
const ONE_PLACE_MS: u64 = 10_000;
/// A port that was closed is gone after this time: a service that starts again opens it again.
const PORT_GONE_MS: u64 = 10_000;
/// Another server may go by another state for so long: the owner gives a new one to one server after the other.
const OTHER_STATE_MS: u64 = 60_000;
const STATE_MS: u64 = 30_000;
/// An update that does not work goes back in this time by itself.
const WAY_BACK_MS: u64 = 60 * 60_000;
/// What belongs to a changed program comes in this time: its unit, and the new start of the watch.
const FOLLOWS_MS: u64 = 15 * 60_000;
/// Reading /proc/net/tcp makes the kernel walk its whole connection table, which grows with the memory: 4 ms on a server with 16 GB. The tables are
/// therefore read so rarely that they take at most 1/200 of the time, but at least every `TABLES_MS`.
const TABLES_PART: u32 = 200;
const TABLES_MS: u64 = 2_000;
/// One open of a decoy file causes several kernel events (opened, read). Events within this time count as one open.
const ONE_OPENING_MS: u64 = 2_000;
/// How often the notes of the updates are read ([`crate::left`]).
const LEFT_MS: u64 = 2_000;
/// The time between two looks at the kernel and the restart.
const MACHINE_MS: u64 = 3_600_000;
/// The alerts of an earlier start that are told again.
const AGAIN_MS: u64 = 3_600_000;
/// The copies of changed files that are kept, by the account of the file, and the most bytes of one.
static COPIES: Shares = Shares { root: 48, account: 8, accounts: 48 };
const MOST_COPY: u64 = 1 << 20;
/// The processes that come with an alert. Those that it is about, and what they started, take at most so many of the places.
const PROCESSES: usize = 150;
const ABOUT: usize = 8;
const STARTED: usize = 60;
/// A copy that is older than this gives its place to a new one.
const COPY_MS: u64 = 7 * 24 * 3_600_000;
static CHANGES: &str = "changes.json";
static LEFT: &str = "left.json";
static WEAK: &str = "weak.json";
static NAMED: &str = "named.json";
static NOT_ALL: &str = "not-all.json";

/// How far below a service its programs are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// Its own children: what a job starts below them is the business of the job.
    Children,
    /// All of them.
    All,
}

/// A service of ours, and the programs that it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// The name of the process, and what it was started with: a word, or several that stand one behind the other.
    pub program: &'static str,
    pub word: &'static str,
    /// The names of the programs that it starts. It may always start itself.
    pub starts: &'static [&'static str],
    pub depth: Depth,
}

impl Service {
    /// Whether a process with this name and these words is this service. A process belongs to the first service of the list that says yes.
    #[must_use]
    pub fn is(&self, program: &str, words: &str) -> bool {
        self.program == program && format!(" {words} ").contains(&format!(" {} ", self.word))
    }
}

/// What the words of a process say about a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runs {
    /// It runs the job with this name.
    Job { name: String },
    /// It belongs to a job, and a process above it has the name.
    PartOfJob,
    Other,
}

/// What the program knows that uses the watch.
pub trait Host: Send {
    /// The version of a release that the owner signed and that has a program with this digest. `program` is the file that has it.
    fn vouches(&self, program: &Path, digest: &str) -> Option<String>;

    /// The calls to the kernel that each wall refused since the server was started. A wall that does not count is left out: that is no zero.
    fn refusals(&self) -> Vec<(Wall, u64)>;

    /// Whether the words of a process say that it runs a job: a port below it is no surprise.
    fn runs(&self, words: &str) -> Runs;

    /// Whether the words of a process say that it is a program which the owner named in the settings of this service, for example the script that writes a
    /// DNS record. It is no surprise below the service, and neither is what it starts itself.
    fn is_named(&self, _service: &Service, _words: &str) -> bool {
        false
    }

    /// The program that prints this unit file, when it is the one of a service of ours. An update brings the program and its unit.
    fn printer(&self, _unit: &Path) -> Option<PathBuf> {
        None
    }

    /// This unit as its program prints it now. The watch asks only after it knows that the owner announced the program which is in place.
    fn printed(&self, _unit: &Path) -> Option<String> {
        None
    }
}

/// What a watch is made of.
pub struct Setup {
    /// `/` and `/proc`; folders in the tests.
    pub root: PathBuf,
    pub proc: PathBuf,
    pub home: Option<PathBuf>,
    /// Our programs; the first one is the one that watches.
    pub programs: Vec<PathBuf>,
    /// More files with keys that may sign in.
    pub key_files: Vec<PathBuf>,
    /// The folders that have keys of ours: each gets a file that looks like one more ([`crate::canary`]).
    pub key_folders: Vec<PathBuf>,
    /// The folders where updates leave notes about closed parts.
    pub left: Vec<left::Place>,
    pub services: Vec<Service>,
    pub version: String,
    /// The account of the watch.
    pub account: u32,
    pub desk: Desk,
    pub keys: Arc<SigningKeys>,
    pub host: Box<dyn Host>,
    pub packages: Box<dyn Packages>,
    /// How the lists of advisories are asked; used where [`lookout::PROGRAMS`] is in the folder of the watch.
    pub fetch: Option<Box<dyn Fetch>>,
}

/// What the server was when the watch began for the first time. It counts until the owner signs a state.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct First {
    is_whole: bool,
    items: Items,
}

/// The file with the last start.
const BEGAN: &str = "began.json";

/// The start of the watch, for the next one.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Began {
    /// When the server was started, in seconds.
    server: Option<u64>,
    boot: u64,
    /// The digest of the program that watched.
    program: Option<String>,
    ended: Ending,
    /// The number of the newest announcement that has explained a new start.
    #[serde(default)]
    explained: u64,
}

/// The notes of the updates that were already reported.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct LeftTold {
    left: Vec<Left>,
    not_read: u64,
}

/// A process that belongs to a program which the owner named for a service. The next watch reads it: when the script has ended, nothing else says where
/// what it left running came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Named {
    process: u32,
    began: u64,
}

/// The last signed change of an item. A failed update puts back what was there, and so does the owner who takes an update back.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Change {
    item: Item,
    was: Option<Mark>,
    is: Mark,
    cause: Cause,
    at_ms: u64,
}

impl Change {
    /// Whether it happened in the last `span` milliseconds.
    fn is_within(&self, span: u64, now: u64) -> bool {
        (self.at_ms..=self.at_ms.saturating_add(span)).contains(&now)
    }
}

/// Where the owner said that an item gets this digest. `changes` are the signed ones that this computer knows, `file` is the one that has the digest.
fn signed_cause(changes: &[Change], desk: &Desk, host: &dyn Host, item: &Item, file: &Path, digest: &str, now: u64) -> Cause {
    // the last signed change, when it replaced a file with this digest
    let replaced = changes.iter().find(|change| change.item == *item && change.was.as_ref().and_then(Mark::digest) == Some(digest));
    let is_meant = |comes: &Comes| match comes {
        Comes::As { digest: wanted } => wanted == digest,
        Comes::Before => replaced.is_some(),
        // it has no digest
        Comes::Account { .. } => false,
    };
    for expected in desk.expected(now) {
        if expected.items.iter().any(|(named, comes)| named == item && is_meant(comes)) {
            return Cause::Expected { number: expected.number };
        }
    }
    // unannounced only soon after the update, and once: an old program with a known hole is not put back later
    if replaced.is_some_and(|change| change.cause != Cause::WentBack && change.is_within(WAY_BACK_MS, now)) {
        return Cause::WentBack;
    }
    match item.kind {
        Kind::Program => host.vouches(file, digest).map_or(Cause::NotSaid, |version| Cause::Release { version }),
        _ => Cause::NotSaid,
    }
}

/// Whether the watch rings for a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rings {
    Yes,
    No,
}

/// Whether the watch of this computer rings when `program` becomes the file `to` now. A command that is about to do that asks it first, so that it can say so.
///
/// Example: `azci update --rollback` 20 minutes after the update is a note, and the same a day later rings: then it can be somebody who wants the old
/// program back because of its hole.
#[must_use]
pub fn rings_for(desk: &Desk, host: &dyn Host, program: &Path, to: &Path, now: u64) -> Rings {
    let changes: Vec<Change> = read_json(&desk.own_folder().join(CHANGES)).unwrap_or_default();
    let item = Item::new(Kind::Program, program.to_string_lossy());
    let cause = files::mark_of(to, Kind::Program).and_then(|mark| mark.digest().map(|digest| signed_cause(&changes, desk, host, &item, to, digest, now)));
    match cause {
        None | Some(Cause::NotSaid | Cause::NotKnown) => Rings::Yes,
        Some(Cause::Release { .. } | Cause::Expected { .. } | Cause::WentBack | Cause::Package { .. } | Cause::Job { .. }) => Rings::No,
    }
}

/// Goes through our programs a piece at a time.
#[derive(Default)]
struct Slow {
    at: usize,
    open: Option<(PathBuf, fs::File, Hasher)>,
}

/// A list that was too short, as it was told last.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct NotAll {
    left: LeftOut,
    at_ms: u64,
}

/// What became of the copy of a changed file.
enum Copied {
    Kept,
    /// The account of the file has all its places.
    NoPlace(Whose),
    TooLong,
    /// There is no file, or it cannot be read.
    NoFile,
}

impl Copied {
    /// For the evidence of the alert, when a person may miss the copy.
    fn line(&self) -> Option<String> {
        match self {
            Copied::Kept | Copied::NoFile => None,
            Copied::NoPlace(whose) => Some(format!("copy: none, there are {} files of {} already", COPIES.of(*whose), whose.word())),
            Copied::TooLong => Some(format!("copy: none, the file has more than {MOST_COPY} bytes")),
        }
    }
}

/// The refusals of one wall.
#[derive(Default)]
struct Refusals {
    /// The count of the wall at the last look.
    count: u64,
    /// The new ones that no alert holds yet.
    waits: u64,
    /// When the last alert was made.
    told_ms: Option<u64>,
}

/// The watch of one server.
pub struct Watch {
    setup: Setup,
    proc: Proc,
    first_any_port: u16,
    places: Vec<Place>,
    found: Vec<Items>,
    /// The lists that are too short at this moment, and what found no place in them.
    short: BTreeMap<List, NoPlace>,
    not_all: BTreeMap<(List, Whose), NotAll>,
    read_ms: Vec<u64>,
    stamps: Vec<Option<files::PlaceStamp>>,
    dirty: BTreeSet<usize>,
    /// Places that changed a moment ago. They are read once more with the next look: see [`files::Stamp`].
    once_more: BTreeSet<usize>,
    /// Places that were read again: a folder in them may be new.
    relisten: BTreeSet<usize>,
    ports: BTreeMap<Item, (Mark, Option<u64>)>,
    sockets: BTreeMap<Item, u64>,
    setuid: Items,
    walk: Walk,
    is_whole: bool,
    processes: BTreeMap<u32, Process>,
    services: BTreeMap<u32, usize>,
    /// The unit of systemd of each service that counts all programs below it.
    units: BTreeMap<u32, String>,
    belongs: BTreeMap<u32, Belongs>,
    /// The processes that were new in the last look, or had another name than before. They are read again until two looks read the same.
    young: BTreeSet<u32>,
    /// The processes that the next look judges once more: those of the ssh service where nobody is in yet, and those that may not run their own program yet.
    undecided: BTreeSet<u32>,
    sessions: Sessions,
    first: First,
    /// Changes that were explained by something the owner signed.
    known: Items,
    /// One for each item at most.
    changes: Vec<Change>,
    wanted: Items,
    baseline: Option<(u64, String)>,
    baseline_time: Option<SystemTime>,
    told: Told,
    quiet: Quiet,
    silence: Silence,
    other_since: BTreeMap<String, u64>,
    /// How many alerts of a start were missing when this server first heard of it, or when it told so last.
    missing: BTreeMap<(String, u64), u64>,
    /// How many alerts of a start that is no longer known were told, by server.
    unknown: BTreeMap<String, u64>,
    /// `None` before the first look.
    refused: Option<BTreeMap<Wall, Refusals>>,
    canaries: Canaries,
    /// When the last opening of a marker file began.
    opened: BTreeMap<String, u64>,
    /// The notes of the updates that were already reported.
    left: LeftTold,
    slow: Slow,
    again_at: usize,
    boot: u64,
    /// See [`Began::explained`].
    explained: u64,
    number: u64,
    beats: u64,
    has_changed: bool,
    last: Last,
    tables_costs: Costs,
}

/// How long the last few readings of the connection tables took.
#[derive(Default)]
struct Costs(VecDeque<Duration>);

impl Costs {
    /// One reading that waited for the processor among short ones does not count. Many long ones do: somebody opened a hundred thousand sockets.
    const HELD: usize = 5;

    fn put(&mut self, cost: Duration) {
        self.0.truncate(Costs::HELD - 1);
        self.0.push_front(cost);
    }

    /// How long after the last reading the next one comes. Before the first one nobody knows what it takes, so it counts as long.
    fn pause(&self) -> u64 {
        tables_after(self.0.iter().min().copied().unwrap_or(Duration::MAX))
    }
}

/// To which service a process belongs. It is kept for the time when the program between the two has ended: then the process hangs below process 1 and nothing
/// leads up to the service any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Belongs {
    /// To the service with this place in the list.
    To { at: usize },
    /// The owner named it for this service, or a program above it.
    Named,
}

/// When something was done last, in milliseconds.
#[derive(Default)]
struct Last {
    state: u64,
    place: u64,
    silence: u64,
    missing: u64,
    machine: u64,
    left: u64,
    tables: u64,
}

fn entries_of(place: &Place) -> List {
    List::Entries { path: place.path.to_string_lossy().into_owned() }
}

/// How long after one look at the tables the next one comes, when it took `cost`.
fn tables_after(cost: Duration) -> u64 {
    match u64::try_from(cost.saturating_mul(TABLES_PART).as_millis()).map_or(TABLES_MS, |ms| ms.min(TABLES_MS)) {
        ms if ms < SAME_PLACE_MS => 0,
        ms => ms,
    }
}

impl Watch {
    /// Reads how the server is now and what the watch before this one left. The alerts are the ones of the start.
    #[must_use]
    pub fn begin(setup: Setup, now: u64) -> (Watch, Vec<Alert>) {
        let own = setup.desk.own_folder();
        let places = files::places(&setup.root, setup.home.as_deref(), &setup.programs, &setup.key_files);
        let proc = Proc(setup.proc.clone());
        let first: Option<First> = read_json(&own.join("first.json"));
        let had_first = first.is_some();
        // Later than the start before, also when the clock was set back; and later than all before when the folder is gone, by the clock.
        let last: Option<Began> = read_json(&own.join(BEGAN));
        let boot = last.map_or(now, |last| now.max(last.boot.saturating_add(1)));
        // The stamps come before the content: a file that changes in between then has another stamp at the first look.
        let stamps: Vec<Option<files::PlaceStamp>> = places.iter().map(files::place_stamp).collect();
        let clock = crate::now_ms();
        let not_all: Vec<NotAll> = read_json(&own.join(NOT_ALL)).unwrap_or_default();
        let (found, left): (Vec<Items>, Vec<NoPlace>) = places.iter().map(|place| files::look(place).both()).unzip();
        let short = places.iter().zip(left).filter(|(_, left)| !left.is_empty()).map(|(place, left)| (entries_of(place), left)).collect();
        let once_more = stamps.iter().enumerate().filter(|(_, stamp)| stamp.is_some_and(|stamp| files::is_fresh(&stamp, clock))).map(|(at, _)| at).collect();
        let mut watch = Watch {
            first_any_port: proc.first_any_port(),
            found,
            short,
            not_all: not_all.into_iter().map(|told| ((told.left.list.clone(), told.left.whose), told)).collect(),
            read_ms: vec![now; places.len()],
            stamps,
            dirty: BTreeSet::new(),
            once_more,
            relisten: BTreeSet::new(),
            ports: BTreeMap::new(),
            sockets: BTreeMap::new(),
            setuid: Items::default(),
            walk: Walk::new(&setup.root),
            is_whole: false,
            processes: BTreeMap::new(),
            services: BTreeMap::new(),
            units: BTreeMap::new(),
            belongs: BTreeMap::new(),
            young: BTreeSet::new(),
            undecided: BTreeSet::new(),
            sessions: Sessions::default(),
            first: first.unwrap_or_default(),
            known: read_json(&own.join("known.json")).unwrap_or_default(),
            changes: read_json(&own.join(CHANGES)).unwrap_or_default(),
            wanted: Items::default(),
            baseline: None,
            baseline_time: None,
            told: read_json(&own.join("told.json")).unwrap_or_default(),
            quiet: Quiet::default(),
            silence: Silence::new(now),
            other_since: BTreeMap::new(),
            missing: BTreeMap::new(),
            unknown: BTreeMap::new(),
            refused: None,
            canaries: Canaries::set(&own, &setup.key_folders),
            opened: BTreeMap::new(),
            left: read_json(&own.join(LEFT)).unwrap_or_default(),
            slow: Slow::default(),
            again_at: 0,
            boot,
            explained: 0,
            number: 0,
            beats: 0,
            has_changed: true,
            last: Last::default(),
            tables_costs: Costs::default(),
            places,
            proc,
            setup,
        };
        let mut news = watch.began(now);
        watch.forget_blind();
        watch.look_at_ports(now);
        let named: Vec<Named> = read_json(&own.join(NAMED)).unwrap_or_default();
        watch.belongs = named.iter().filter(|named| watch.proc.began(named.process) == Some(named.began)).map(|named| (named.process, Belongs::Named)).collect();
        // who is signed in already is no news
        news.extend(watch.look_at_processes(now).into_iter().filter(|news| matches!(news.what, What::Child { .. })));
        let mut sessions = Sessions::default();
        sessions.begin(&watch.setup.root, now, &|number, leader| watch.says(number, leader));
        watch.sessions = sessions;
        if !had_first {
            watch.first.items = watch.items();
            watch.keep("first.json", &watch.first);
        }
        watch.read_baseline();
        watch.setuid = Items(watch.wanted.0.iter().filter(|(item, _)| item.kind == Kind::Setuid).map(|(item, mark)| (item.clone(), mark.clone())).collect());
        news.extend(watch.look_at_limits(now));
        news.extend(watch.judge(now));
        let alerts = watch.alerts(news, now);
        (watch, alerts)
    }

    /// Whether the watch before this one ended although the server did not.
    fn began(&mut self, now: u64) -> Vec<News> {
        let file = self.setup.desk.own_folder().join(BEGAN);
        let program = self.setup.programs.first().and_then(|path| files::mark_of(path, Kind::Program)).and_then(|mark| mark.digest().map(str::to_string));
        let server = self.proc.started();
        let before: Option<Began> = read_json(&file);
        self.explained = before.as_ref().map_or(0, |before| before.explained);
        // the kernel counts the start back from now, so it can differ by a second
        let same_start = before.filter(|before| matches!((before.server, server), (Some(before), Some(now)) if before.abs_diff(now) <= 2));
        let news = same_start.map(|before| {
            let cause = match (&program, self.setup.programs.first()) {
                (Some(digest), Some(path)) if before.program != program => self.cause_in_place(&Item::new(Kind::Program, path.to_string_lossy()), digest, now),
                _ => self.announced_start(now),
            };
            if let Cause::Expected { number } = cause {
                self.explained = self.explained.max(number);
            }
            let last_sign = self.setup.desk.state().map_or(before.boot, |state| state.at_ms.max(before.boot));
            News { what: What::BeganAgain { ended: before.ended, cause, away_ms: now.saturating_sub(last_sign) }, times: 1 }
        });
        self.keep(BEGAN, &Began { server, boot: self.boot, program, ended: Ending::Killed, explained: self.explained });
        news.into_iter().collect()
    }

    /// An install or an update of the owner starts the watch again when it is done, also when the watch itself stays the same program. So each announcement
    /// explains one new start.
    ///
    /// Example: the owner installs the app runner, and the watch starts again to see it. That is a note. Somebody who kills the watch a minute later rings, and
    /// so does a watch that is back only after more than [`crate::alert::MOST_AWAY_MS`]. The other servers say after [`crate::silence::SILENT_MS`] that this one is
    /// silent, and ask no announcement.
    fn announced_start(&self, now: u64) -> Cause {
        let newest = self.setup.desk.expected(now).iter().filter(|expected| expected.start == Start::Again).map(|expected| expected.number).max();
        newest.filter(|number| *number > self.explained).map_or(Cause::NotSaid, |number| Cause::Expected { number })
    }

    fn keep<T: Serialize>(&self, name: &str, value: &T) {
        // drop: what the watch remembers only saves alerts that were told before; a full disk must not end it
        let _ = write_json(&self.setup.desk.own_folder().join(name), value);
    }

    /// All items as they are now.
    fn items(&self) -> Items {
        let mut all = Items::default();
        for (item, mark) in self.found.iter().flat_map(|items| &items.0).chain(&self.setuid.0) {
            all.put(item.clone(), mark.clone());
        }
        self.ports.iter().for_each(|(item, (mark, _))| all.put(item.clone(), mark.clone()));
        all
    }

    /// Takes the state that the owner signed, when there is another one.
    fn read_baseline(&mut self) {
        let desk = &self.setup.desk;
        self.baseline_time = fs::metadata(desk.baseline_file(desk.own())).and_then(|meta| meta.modified()).ok();
        let baseline = desk.baseline(desk.own());
        let says = baseline.as_ref().map(|baseline| (baseline.serial, baseline.items.digest()));
        if says != self.baseline && self.baseline.is_some() {
            self.known = Items::default();
            self.keep("known.json", &self.known);
        }
        self.baseline = says;
        let mut wanted = baseline.map_or_else(|| self.first.items.clone(), |baseline| baseline.items);
        self.known.0.iter().for_each(|(item, mark)| wanted.put(item.clone(), mark.clone()));
        self.wanted = wanted;
        self.has_changed = true;
    }

    // ---------------------------------------------------------------------------------------------------------------
    // looking

    /// Listens to the folders of all places.
    pub fn listen(&mut self, notice: &mut Notice) {
        self.relisten.clear();
        (0..self.places.len()).for_each(|at| self.listen_to(notice, at));
        // drop: without systemd there is no such folder, and then the processes alone tell who came
        let _ = notice.listen(&sessions::folder(&self.setup.root), None, self.number_of_sessions());
        // their numbers come after those of the places
        for (at, canary) in self.canaries.files().to_vec().iter().enumerate() {
            if notice.listen_to_opening(canary, self.places.len() + at) == KernelTells::No {
                self.canaries.not_heard(canary);
            }
        }
    }

    /// The number that the kernel says for the folder with the sessions of systemd: the one behind the places and the canaries.
    fn number_of_sessions(&self) -> usize {
        self.places.len() + self.canaries.files().len()
    }

    /// The folders of keys without a canary that the kernel tells of.
    #[must_use]
    pub fn without_canary(&self) -> &[PathBuf] {
        self.canaries.missing()
    }

    /// Listens to the folders that may be new.
    pub fn listen_again(&mut self, notice: &mut Notice) {
        for at in std::mem::take(&mut self.relisten) {
            self.listen_to(notice, at);
        }
    }

    fn listen_to(&self, notice: &mut Notice, at: usize) {
        let place = &self.places[at];
        let is_folder = fs::metadata(&place.path).is_ok_and(|meta| meta.is_dir());
        if is_folder {
            let below = fs::read_dir(&place.path).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path());
            for folder in std::iter::once(place.path.clone()).chain(below.take(512)) {
                // drop: a folder that the kernel does not tell of is seen with the next look, by the stamps of its files
                let _ = notice.listen(&folder, None, at);
            }
        }
        // the folder above says that the file is replaced or made; a program is followed to its file
        for path in [Some(place.path.clone()), fs::canonicalize(&place.path).ok()].into_iter().flatten() {
            if let (Some(above), Some(name)) = (path.parent(), path.file_name()) {
                // drop: a folder that the kernel does not tell of is seen with the next look, by the stamp of the file
                let _ = notice.listen(above, Some(name), at);
            }
        }
    }

    /// The kernel said something. The alerts are made at once.
    pub fn on_notice(&mut self, heard: Heard, now: u64) -> Vec<Alert> {
        let mut touched: Vec<String> = Vec::new();
        match heard {
            Heard::Nothing => {}
            Heard::Changed(mut heard) => {
                let sessions = self.number_of_sessions();
                if heard.contains(&sessions) {
                    self.sessions.hear(&self.setup.root, now);
                    heard.retain(|at| *at != sessions);
                }
                let (places, canaries): (Vec<usize>, Vec<usize>) = heard.into_iter().partition(|at| *at < self.places.len());
                self.dirty.extend(places);
                touched = canaries.into_iter().filter_map(|at| self.canaries.files().get(at - self.places.len()).map(|file| file.display().to_string())).collect();
            }
            Heard::Everything => {
                self.sessions.hear(&self.setup.root, now);
                self.dirty.extend(0..self.places.len());
            }
        }
        touched.retain(|canary| {
            let is_new = self.opened.get(canary).is_none_or(|begun| now.saturating_sub(*begun) >= ONE_OPENING_MS);
            if is_new {
                self.opened.insert(canary.clone(), now);
            }
            is_new
        });
        let mut news = Vec::new();
        if !touched.is_empty() {
            // whoever opened it may still be there, for the list that goes with the alert
            news.extend(self.look_at_processes(now));
        }
        for canary in touched {
            news.extend(self.quiet.tell(Group::Touched, canary.clone(), What::Touched { canary }, now));
        }
        self.read_dirty(now);
        news.extend(self.look_at_limits(now));
        news.extend(self.judge(now));
        self.alerts(news, now)
    }

    /// Reads the places that changed, each at most once in a while.
    fn read_dirty(&mut self, now: u64) {
        let due: Vec<usize> = self.dirty.iter().copied().filter(|at| now.saturating_sub(self.read_ms[*at]) >= SAME_PLACE_MS || self.read_ms[*at] > now).collect();
        for at in &due {
            self.dirty.remove(at);
            self.read_ms[*at] = now;
            let (items, left) = files::look(&self.places[*at]).both();
            self.has_changed |= items != self.found[*at];
            self.found[*at] = items;
            self.set_short(entries_of(&self.places[*at]), left);
            self.relisten.insert(*at);
        }
    }

    /// One look: what the kernel does not say by itself.
    pub fn look(&mut self, now: u64) -> Vec<Alert> {
        self.look_slowly(now);
        self.dirty.append(&mut self.once_more);
        // what the kernel did not say: a place that was not there, a file that is written and stays open, one that changed before the watch listened, a folder
        // that this account may not listen to
        for (at, place) in self.places.iter().enumerate() {
            let stamp = files::place_stamp(place);
            if stamp != self.stamps[at] {
                self.stamps[at] = stamp;
                self.dirty.insert(at);
                self.once_more.insert(at);
            }
        }
        self.read_dirty(now);
        let mut news = self.look_at_processes(now);
        news.extend(self.look_at_sessions(now));
        if now.saturating_sub(self.last.tables) >= self.tables_costs.pause() {
            self.last.tables = now;
            let begun = Instant::now();
            self.look_at_ports(now);
            self.tables_costs.put(begun.elapsed());
        }
        news.extend(self.look_at_walls(now));
        if now.saturating_sub(self.last.machine) >= MACHINE_MS {
            self.last.machine = now;
            news.extend(self.look_at_machine());
        }
        if now.saturating_sub(self.last.left) >= LEFT_MS {
            self.last.left = now;
            news.extend(self.look_at_left());
        }
        news.extend(self.quiet.over(now));
        let desk = &self.setup.desk;
        if fs::metadata(desk.baseline_file(desk.own())).and_then(|meta| meta.modified()).ok() != self.baseline_time {
            self.read_baseline();
        }
        if now.saturating_sub(self.last.silence) >= 1_000 {
            self.last.silence = now;
            news.extend(self.listen_to_others(now));
        }
        news.extend(self.look_at_limits(now));
        news.extend(self.judge(now));
        if now.saturating_sub(self.last.state) >= STATE_MS {
            self.write_state(now);
        }
        self.alerts(news, now)
    }

    fn write_state(&mut self, now: u64) {
        self.last.state = now;
        let left_out = self.left_out().into_iter().map(|((list, whose), count)| LeftOut { list, whose, count }).collect();
        self.keep("state.json", &State { at_ms: now, is_whole: self.is_whole, items: self.items(), left_out });
    }

    /// Takes what a look left out of a list.
    fn set_short(&mut self, list: List, left: NoPlace) {
        let held = self.short.remove(&list).unwrap_or_default();
        // an item that had no place and now has one, or is gone, is looked at again
        self.has_changed |= left.keys().ne(held.keys());
        if !left.is_empty() {
            self.short.insert(list, left);
        }
    }

    /// What found no place in the lists of this moment.
    fn left_out(&self) -> BTreeMap<(List, Whose), u64> {
        self.short.iter().flat_map(|(list, left)| left.iter().map(|(whose, count)| ((list.clone(), *whose), *count))).collect()
    }

    /// Whether an item that is not in a list may be there and only found no place in it.
    fn may_be_there(&self, item: &Item, mark: &Mark) -> bool {
        match item.kind {
            Kind::Port => self.short.get(&List::Ports).is_some_and(|left| is_left_out(left, item.whose(mark))),
            Kind::Setuid => self.short.get(&List::Setuid).is_some_and(|left| is_left_out(left, item.whose(mark))),
            Kind::Program | Kind::Service | Kind::Timer | Kind::User | Kind::Group | Kind::Key | Kind::Sshd | Kind::Sudo | Kind::Cron | Kind::Login | Kind::NotKnown => {
                !self.short.is_empty() && self.places.iter().any(|place| place.is_of_here(item) && self.short.contains_key(&entries_of(place)))
            }
        }
    }

    /// Whether the list was read since the start. Before that, nobody knows what finds no place in it: the first round through the folders takes a while.
    fn was_read(&self, list: &List) -> bool {
        match list {
            List::Setuid => self.is_whole,
            List::Ports | List::Processes | List::Entries { .. } | List::Changes { .. } | List::Names { .. } | List::NotKnown => true,
        }
    }

    /// Tells of each list that is too short, once for each account: again when twice as much found no place, and at most once in the quiet time.
    fn look_at_limits(&mut self, now: u64) -> Vec<News> {
        if self.not_all.is_empty() && self.short.is_empty() {
            return Vec::new();
        }
        let (left_out, held) = (self.left_out(), self.not_all.len());
        // one that is in order again is forgotten after the quiet time: an account that goes to and fro is told once a minute
        let mut not_all = std::mem::take(&mut self.not_all);
        not_all.retain(|key, told| left_out.contains_key(key) || !self.was_read(&key.0) || now.saturating_sub(told.at_ms) < QUIET_MS);
        self.not_all = not_all;
        let has_less = held != self.not_all.len();
        let mut out = Vec::new();
        for (key, count) in left_out {
            let is_told = |told: &NotAll| count < told.left.count.saturating_mul(2) || now.saturating_sub(told.at_ms) < QUIET_MS;
            if self.not_all.get(&key).is_some_and(is_told) {
                continue;
            }
            let left = LeftOut { list: key.0.clone(), whose: key.1, count };
            self.not_all.insert(key, NotAll { left: left.clone(), at_ms: now });
            out.push(News { what: What::NotAll { left }, times: 1 });
        }
        if has_less || !out.is_empty() {
            self.keep(NOT_ALL, &self.not_all.values().collect::<Vec<_>>());
        }
        out
    }

    fn look_slowly(&mut self, now: u64) {
        // the setuid files
        let is_first = !self.is_whole;
        let until = Instant::now() + if is_first { WALK_FIRST } else { WALK };
        let mut step = self.walk.step(NAMES);
        while step == Step::Going && Instant::now() < until {
            step = self.walk.step(NAMES);
        }
        match step {
            Step::Going => {
                // in the very first round, all files that are found are the starting point and no change
                if self.first.is_whole || self.baseline.is_some() {
                    for (item, mark) in self.walk.so_far() {
                        if self.setuid.0.get(item) != Some(mark) {
                            self.setuid.put(item.clone(), mark.clone());
                            self.has_changed = true;
                        }
                    }
                }
            }
            Step::Round(found) => {
                let (items, left) = found.both();
                self.has_changed |= items != self.setuid;
                self.setuid = items;
                self.set_short(List::Setuid, left);
                self.is_whole = true;
                if !self.first.is_whole {
                    self.setuid.0.iter().for_each(|(item, mark)| self.first.items.put(item.clone(), mark.clone()));
                    self.first.is_whole = true;
                    self.keep("first.json", &self.first);
                    self.read_baseline();
                }
                self.last.state = 0;
            }
        }
        // our programs: the kernel sends no event for a change through a memory-mapped file, so they are read again and again
        self.hash_a_piece();
        if now.saturating_sub(self.last.place) >= ONE_PLACE_MS {
            self.last.place = now;
            self.again_at = (self.again_at + 1) % self.places.len().max(1);
            if self.places.get(self.again_at).is_some_and(|place| place.holds != Holds::Files(Kind::Program)) {
                self.dirty.insert(self.again_at);
            }
        }
    }

    fn hash_a_piece(&mut self) {
        let Some((path, mut file, mut hasher)) = self.slow.open.take() else {
            let programs = &self.setup.programs;
            if let Some(path) = programs.get(self.slow.at % programs.len().max(1)) {
                self.slow.at = (self.slow.at + 1) % programs.len();
                self.slow.open = fs::File::open(path).ok().map(|file| (path.clone(), file, Hasher::new(HashRole::Content.alg())));
            }
            return;
        };
        let mut piece = vec![0; PIECE];
        match file.read(&mut piece) {
            Ok(0) => {
                let digest = hex(&hasher.finalize().bytes);
                let place = self.places.iter().position(|place| place.path == path);
                let held = place.and_then(|at| self.found[at].0.values().next()).and_then(Mark::digest);
                if held != Some(digest.as_str()) {
                    self.dirty.extend(place);
                }
            }
            Ok(count) => {
                hasher.update(&piece[..count]);
                self.slow.open = Some((path, file, hasher));
            }
            // drop: a program that cannot be read now is read again in the next round, and the kernel says what happened to it
            Err(_) => {}
        }
    }

    fn look_at_ports(&mut self, now: u64) {
        let (open, left) = self.proc.ports(self.first_any_port).both();
        self.set_short(List::Ports, left);
        self.sockets = open.iter().map(|(item, port)| (item.clone(), port.socket)).collect();
        for (item, port) in &open {
            let mark = Mark::Open { by: port.account };
            if self.ports.get(item) != Some(&(mark.clone(), None)) {
                self.has_changed |= self.ports.get(item).map(|(held, _)| held) != Some(&mark);
                self.ports.insert(item.clone(), (mark, None));
            }
        }
        let before = self.ports.len();
        self.ports.retain(|item, (_, gone)| {
            if open.contains_key(item) {
                return true;
            }
            now.saturating_sub(*gone.get_or_insert(now)) < PORT_GONE_MS
        });
        self.has_changed |= before != self.ports.len();
    }

    fn look_at_processes(&mut self, now: u64) -> Vec<News> {
        let (ids, left) = self.proc.ids(&|id| self.processes.get(&id).map(|process| process.account)).both();
        self.set_short(List::Processes, left);
        self.processes.retain(|id, _| ids.contains_key(id));
        self.services.retain(|id, _| ids.contains_key(id));
        self.units.retain(|id, _| ids.contains_key(id));
        self.belongs.retain(|id, _| ids.contains_key(id));
        // One that was just made does not run its own program yet: it has the words of its parent, and one that systemd starts is called `(NAME)` for up to
        // a tenth of a second. So a new process is read again, and those of our services with each look.
        let of_ours: Vec<u32> = self.processes.keys().copied().filter(|id| self.service_of(*id).is_some()).collect();
        let (young, undecided) = (std::mem::take(&mut self.young), std::mem::take(&mut self.undecided));
        let new: BTreeSet<u32> = ids.into_keys().filter(|id| !self.processes.contains_key(id) || young.contains(id) || undecided.contains(id)).chain(of_ours).collect();
        let mut fresh = Vec::new();
        for id in new {
            let Some(process) = self.proc.process(id) else { continue };
            // that its parent ended is no reason to judge it again
            let is_same = self.processes.get(&id).is_some_and(|known| (&known.name, &known.words) == (&process.name, &process.words));
            if !is_same || process.name.starts_with('(') {
                self.young.insert(id);
            }
            let at = self.setup.services.iter().position(|service| service.is(&process.name, &process.words));
            self.processes.insert(id, process);
            if is_same && !undecided.contains(&id) {
                continue;
            }
            match at {
                Some(at) => {
                    self.services.insert(id, at);
                    self.keep_unit(id, at);
                }
                // what looked like the service was a child of it that had not begun its own program
                None => {
                    self.services.remove(&id);
                    self.units.remove(&id);
                }
            }
            fresh.push(id);
        }
        let mut news = Vec::new();
        for id in fresh {
            self.keep_service(id);
            let Some(process) = self.processes.get(&id) else { continue };
            match self.proc.door(&self.setup.root, process, self.processes.get(&process.parent)) {
                Door::In { user, from } => {
                    // it gets its terminal in its name a moment later, and that is the same sign-in
                    self.young.remove(&id);
                    let has_shell = self.has_shell(&user);
                    // the same account from two addresses in one minute is told twice
                    let name = format!("{user} {}", from.words());
                    news.extend(self.quiet.tell(Group::SignIn { has_shell }, name, What::SignIn { user, has_shell, from }, now));
                    continue;
                }
                Door::NotYet => {
                    self.undecided.insert(id);
                    continue;
                }
                Door::Other => {}
            }
            let Some((service, program)) = self.stranger(id) else { continue };
            let service = service.program.to_string();
            if self.has_words_of_parent(id) && !undecided.contains(&id) {
                self.undecided.insert(id);
                continue;
            }
            news.extend(self.quiet.tell(Group::Child { service: service.clone() }, program.clone(), What::Child { service, program, process: id }, now));
        }
        news
    }

    /// What the processes say of a session.
    fn says(&self, number: &str, leader: u32) -> Says {
        let is_in = |process: &Process| match self.proc.door(&self.setup.root, process, self.processes.get(&process.parent)) {
            Door::In { .. } => true,
            Door::NotYet | Door::Other => false,
        };
        match self.processes.get(&leader) {
            None if self.sees_only_own() => Says::Hidden,
            None => Says::Ended,
            Some(_) if self.proc.session_number(leader).as_deref() != Some(number) => Says::Elsewhere,
            // the first process itself, or the one with the rights of the account that it started
            Some(_) if self.processes.values().any(|process| [process.id, process.parent].contains(&leader) && is_in(process)) => Says::Yes,
            Some(_) => Says::NotYet,
        }
    }

    /// Tells who is in, as systemd has written it down, when no process of the session says it.
    fn look_at_sessions(&mut self, now: u64) -> Vec<News> {
        let mut sessions = std::mem::take(&mut self.sessions);
        let late = sessions.look(&self.setup.root, now, &|number, leader| self.says(number, leader));
        self.sessions = sessions;
        let mut news = Vec::new();
        for Late { session: Session { leader, user, from, by, .. }, why } in late {
            let has_shell = self.has_shell(&user);
            let (name, what) = match why {
                Why::NoProcess => (format!("{user} {}", from.words()), What::SignIn { user, has_shell, from }),
                Why::NotSaid => (format!("{user} {} through {by}", from.words()), What::SignInNotRead { user, has_shell, from, by, process: leader }),
            };
            news.extend(self.quiet.tell(Group::SignIn { has_shell }, name, what, now));
        }
        news
    }

    /// Whether `/proc` shows this account only its own processes ([`machine::weak`] tells that). Process 1 is there on every server, and it belongs to root.
    fn sees_only_own(&self) -> bool {
        !self.processes.contains_key(&1)
    }

    /// Whether a process looks as if it did not run its own program yet. A thread of azrun that starts an app gives the new process its own name and the
    /// words of azrun for a moment. A stranger can copy these words, so this counts for one look only.
    fn has_words_of_parent(&self, id: u32) -> bool {
        let words = |id: u32| self.processes.get(&id).map(|process| (process.words.as_str(), process.parent));
        words(id).is_some_and(|(own, parent)| words(parent).is_some_and(|(of_parent, _)| own == of_parent))
    }

    fn has_shell(&self, user: &str) -> bool {
        let account = self.found.iter().find_map(|items| items.0.get(&Item::new(Kind::User, user)));
        // an account of a directory service is not in the file
        !matches!(account, Some(Mark::Account { shell, .. }) if shell.ends_with("nologin") || shell.ends_with("/false"))
    }

    /// Keeps the unit of a service that systemd started. The unit has the name of the program: somebody can start `azproxy serve` by hand in the terminal of an
    /// editor, and then all that the editor runs is in the same unit.
    fn keep_unit(&mut self, id: u32, at: usize) {
        let service = &self.setup.services[at];
        if service.depth != Depth::All {
            return;
        }
        let is_of = |unit: &String| unit.rsplit('/').next().is_some_and(|name| name.starts_with(service.program));
        if let Some(unit) = self.proc.unit(id).filter(is_of).filter(|unit| !self.units.values().any(|known| known == unit)) {
            self.units.insert(id, unit);
        }
    }

    /// Keeps which service a process belongs to: the one above it, or the one in whose unit it was started. A program that starts another one twice, so that
    /// the one in the middle ends, is found by the unit.
    fn keep_service(&mut self, id: u32) {
        let at = self.service_above(id).filter(|at| self.counts_all(*at)).or_else(|| {
            // a service itself is below none
            if self.units.is_empty() || self.units.contains_key(&id) {
                return None;
            }
            let unit = self.proc.unit(id)?;
            let (main, _) = self.units.iter().find(|(_, known)| **known == unit)?;
            self.services.get(main).copied()
        });
        let Some(at) = at else { return };
        let is_named = self.is_named(id, &self.setup.services[at]);
        let belongs = if is_named { Belongs::Named } else { Belongs::To { at } };
        if self.belongs.insert(id, belongs) != Some(belongs) && belongs == Belongs::Named {
            let named = self.belongs.iter().filter(|(_, belongs)| **belongs == Belongs::Named).filter_map(|(id, _)| Some(Named { process: *id, began: self.proc.began(*id)? }));
            self.keep(NAMED, &named.collect::<Vec<_>>());
        }
    }

    fn counts_all(&self, at: usize) -> bool {
        self.setup.services[at].depth == Depth::All
    }

    /// The program of the process, when it is one that its service never starts.
    fn stranger(&self, id: u32) -> Option<(&Service, String)> {
        let process = self.processes.get(&id)?;
        let service = &self.setup.services[self.service_of(id)?];
        // the name of the file, where this account may see it: a process can give itself another name
        let file = self.proc.program(id).and_then(|path| Some(path.file_name()?.to_string_lossy().trim_end_matches(" (deleted)").to_string()));
        let name = file.unwrap_or_else(|| process.name.clone());
        (name != service.program && !service.starts.contains(&name.as_str()) && !self.is_named(id, service)).then_some((service, name))
    }

    /// Whether the owner named this program, or one between it and the service, in the settings of the service ([`Host::is_named`]).
    fn is_named(&self, id: u32, service: &Service) -> bool {
        let mut at = id;
        for _ in 0..64 {
            let Some(process) = self.processes.get(&at).filter(|_| !self.services.contains_key(&at)) else { return false };
            if self.belongs.get(&at) == Some(&Belongs::Named) || self.setup.host.is_named(service, &process.words) {
                return true;
            }
            at = process.parent;
        }
        false
    }

    /// The service that a process belongs to, also when nothing leads up to it any more.
    fn service_of(&self, id: u32) -> Option<usize> {
        let above = self.service_above(id);
        let kept = || match self.belongs.get(&id)? {
            Belongs::To { at } => Some(*at),
            Belongs::Named => None,
        };
        above.filter(|at| self.counts_all(*at)).or_else(kept).or(above)
    }

    /// The service above a process: the outermost one that counts all below it, or else its parent.
    ///
    /// A program chooses its own name and words. An app below `azproxy serve` can call itself `azproxy alert serve`, and what it starts is still looked at
    /// as a part of `azproxy serve`.
    fn service_above(&self, id: u32) -> Option<usize> {
        let mut above = self.processes.get(&id)?.parent;
        let mut found = None;
        for level in 0..64 {
            if let Some(at) = self.services.get(&above) {
                if level == 0 || self.counts_all(*at) {
                    found = Some(*at);
                }
            }
            let Some(process) = self.processes.get(&above) else { break };
            above = process.parent;
        }
        found
    }

    /// The first refusal of a wall is told at once, and what comes in the minute after it is told as one sum when the minute is over.
    fn look_at_walls(&mut self, now: u64) -> Vec<News> {
        let counts = self.setup.host.refusals();
        let Some(walls) = &mut self.refused else {
            self.refused = Some(counts.into_iter().map(|(wall, count)| (wall, Refusals { count, ..Refusals::default() })).collect());
            return Vec::new();
        };
        for (wall, count) in counts {
            let held = walls.entry(wall).or_default();
            // a wall that counts from the start again has a smaller number
            held.waits = held.waits.saturating_add(count.checked_sub(held.count).unwrap_or(count));
            held.count = count;
        }
        let mut out = Vec::new();
        for (wall, held) in walls {
            if held.waits > 0 && held.told_ms.is_none_or(|told| now.saturating_sub(told) >= QUIET_MS) {
                held.told_ms = Some(now);
                out.push(News { what: What::Refused { wall: *wall, count: std::mem::take(&mut held.waits) }, times: 1 });
            }
        }
        out
    }

    /// Compares the notes of the updates with the reported ones. A new condition or version of a part is reported again.
    fn look_at_left(&mut self) -> Vec<News> {
        let found = left::look(&self.setup.left);
        let mut told = LeftTold { left: found.left, not_read: found.not_read };
        let mut out: Vec<What> = told.left.iter().filter(|left| !self.left.left.iter().any(|known| left.is_known_from(known))).map(|left| What::Left { left: left.clone() }).collect();
        for known in self.left.left.iter().filter(|known| !told.left.iter().any(|left| left.is_part(known))).cloned().collect::<Vec<_>>() {
            // an unreadable file may be the note about this part, so the part still counts as closed
            if told.not_read == 0 {
                out.push(What::LeftNoMore { left: known });
            } else {
                told.left.push(known);
            }
        }
        if told.not_read > self.left.not_read {
            out.push(What::LeftNotRead { files: told.not_read });
        }
        if told != self.left {
            self.keep(LEFT, &told);
            self.left = told;
        }
        out.into_iter().map(|what| News { what, times: 1 }).collect()
    }

    /// Whether the alert is about a note that is still there. Such an alert is sent again after a restart, whatever its age.
    fn is_still_left(&self, what: &What) -> bool {
        matches!(what, What::Left { left } if self.left.left.iter().any(|known| left.is_known_from(known)))
    }

    /// What the watch does not see on this server is told after each start: until that is fixed, no alert does not mean that all is well.
    fn forget_blind(&self) {
        let told: Vec<Finding> = read_json(&self.setup.desk.own_folder().join(WEAK)).unwrap_or_default();
        if told.iter().any(Finding::is_blind) {
            self.keep(WEAK, &told.into_iter().filter(|finding| !finding.is_blind()).collect::<Vec<_>>());
        }
    }

    /// What is not in order about the server itself. Each is told once, until it is fixed and comes back.
    fn look_at_machine(&self) -> Vec<News> {
        let told: Vec<Finding> = read_json(&self.setup.desk.own_folder().join(WEAK)).unwrap_or_default();
        let found = machine::weak(&self.setup.root, &self.setup.proc);
        if found != told {
            self.keep(WEAK, &found);
        }
        found.into_iter().filter(|finding| !told.contains(finding)).map(|finding| News { what: What::Weak { finding }, times: 1 }).collect()
    }

    fn listen_to_others(&mut self, now: u64) -> Vec<News> {
        // drop: a list that cannot be read for a moment is no reason to call a server silent
        let Ok(members) = self.setup.desk.members() else { return Vec::new() };
        let desk = &self.setup.desk;
        let others: Vec<&String> = members.keys().filter(|id| id.as_str() != desk.own()).collect();
        let beats: BTreeMap<String, Option<(u64, Beat)>> = others.iter().map(|id| ((*id).clone(), desk.last_beat(id))).collect();
        let last = beats.iter().map(|(id, beat)| (id.clone(), beat.as_ref().map(|(came, _)| *came))).collect();
        let mut out = self.silence.look(&last, now);
        for id in beats.keys() {
            if !goes_by_another(desk, id) {
                self.other_since.remove(id);
                continue;
            }
            let since = *self.other_since.entry(id.clone()).or_insert(now);
            if since != 0 && now.saturating_sub(since) >= OTHER_STATE_MS {
                self.other_since.insert(id.clone(), 0);
                out.push(What::OtherBaseline { server: id.clone() });
            }
        }
        if now.saturating_sub(self.last.missing) >= 30_000 {
            self.last.missing = now;
            for id in beats.keys() {
                let count = desk.of_unknown_start(id);
                let told = self.unknown.entry(id.clone()).or_insert(0);
                // Again when there are twice as many: somebody who sends them without end does not fill the list of this server.
                if count > 0 && count >= told.saturating_mul(2) {
                    *told = count;
                    out.push(What::UnknownStart { server: id.clone(), count });
                }
            }
            for (id, (came, beat)) in beats.iter().filter_map(|(id, beat)| Some((id, beat.as_ref()?))) {
                let count = desk.missing(id, beat.boot, beat.alerts);
                // An alert goes before the sign of life that counts it. Those from before this server heard of the start are no news.
                let told = self.missing.entry((id.clone(), beat.boot)).or_insert(count);
                if count > *told && now.saturating_sub(*came) < BEAT_MS * 2 {
                    out.push(What::AlertsMissing { server: id.clone(), count: count - *told });
                    *told = count;
                }
            }
        }
        out.into_iter().map(|what| News { what, times: 1 }).collect()
    }

    // ---------------------------------------------------------------------------------------------------------------
    // what it means

    fn judge(&mut self, now: u64) -> Vec<News> {
        if !self.has_changed && !self.told.waits() {
            return Vec::new();
        }
        let has_changed = std::mem::take(&mut self.has_changed);
        let (items, wanted) = (self.items(), std::mem::take(&mut self.wanted));
        let mut told = std::mem::take(&mut self.told);
        let mut signed = Vec::new();
        let news = told.judge(&items, &wanted, now, &|item, mark| self.may_be_there(item, mark), &mut |item, is| {
            let cause = self.cause(item, is, now);
            if let (Cause::Release { .. } | Cause::Expected { .. } | Cause::WentBack, Some(is)) = (&cause, is) {
                signed.push((item.clone(), is.clone(), cause.clone()));
            }
            cause
        });
        (self.told, self.wanted) = (told, wanted);
        if !signed.is_empty() {
            for (item, is, cause) in signed {
                self.told.settle(&item);
                self.changes.retain(|change| change.item != item);
                self.changes.push(Change { item: item.clone(), was: self.wanted.0.get(&item).cloned(), is: is.clone(), cause, at_ms: now });
                self.wanted.put(item.clone(), is.clone());
                self.known.put(item, is);
            }
            self.keep("known.json", &self.known);
            self.keep(CHANGES, &self.changes);
        }
        if !news.is_empty() {
            self.keep("told.json", &self.told);
        }
        if has_changed {
            self.write_state(now);
        }
        news
    }

    fn signed_cause(&self, item: &Item, digest: &str, now: u64) -> Cause {
        signed_cause(&self.changes, &self.setup.desk, self.setup.host.as_ref(), item, Path::new(&item.name), digest, now)
    }

    /// Where the owner said that the program in its place now has this digest. The watch may have seen it a moment ago already.
    fn cause_in_place(&self, program: &Item, digest: &str, now: u64) -> Cause {
        let seen = self.changes.iter().find(|change| change.item == *program && change.is.digest() == Some(digest) && change.is_within(FOLLOWS_MS, now));
        seen.map_or_else(|| self.signed_cause(program, digest, now), |change| change.cause.clone())
    }

    /// The unit of a service of ours that came with its program: the owner announced the program, and the unit is word for word what that program prints.
    fn printed_cause(&self, item: &Item, digest: &str, now: u64) -> Cause {
        if item.kind != Kind::Service {
            return Cause::NotSaid;
        }
        let unit = Path::new(&item.name);
        let Some(program) = self.setup.host.printer(unit) else { return Cause::NotSaid };
        let Some(mark) = files::mark_of(&program, Kind::Program) else { return Cause::NotSaid };
        let cause = mark.digest().map_or(Cause::NotSaid, |digest| self.cause_in_place(&Item::new(Kind::Program, program.to_string_lossy()), digest, now));
        // a program that nobody announced is not started
        let is_its_own = cause != Cause::NotSaid && self.setup.host.printed(unit).is_some_and(|text| crate::digest(text.as_bytes()) == digest);
        if is_its_own { cause } else { Cause::NotSaid }
    }

    /// The new account that the owner announced for a service.
    fn account_cause(&self, item: &Item, is: &Mark, now: u64) -> Cause {
        let Mark::Account { number: 1.., group: 1.., home, shell } = is else { return Cause::NotSaid };
        let is_meant = |comes: &Comes| match comes {
            Comes::Account { home: its_home, shell: its_shell } => its_home == home && its_shell == shell,
            Comes::As { .. } | Comes::Before => false,
        };
        let named = self.setup.desk.expected(now).into_iter().find(|expected| expected.items.iter().any(|(named, comes)| named == item && is_meant(comes)));
        named.map_or(Cause::NotSaid, |expected| Cause::Expected { number: expected.number })
    }

    /// The link that switches a service of ours on has the name and the cause of the unit it leads to: the owner announced the program, and the unit is the
    /// one it prints. A link with another name puts our service in the place of another one, and rings.
    fn link_cause(&self, item: &Item, to: &str, now: u64) -> Cause {
        let unit = Path::new(to);
        if Path::new(&item.name).file_name() != unit.file_name() {
            return Cause::NotSaid;
        }
        let Some(Mark::File { digest, .. }) = files::mark_of(unit, item.kind) else { return Cause::NotSaid };
        self.printed_cause(&Item::new(item.kind, to), &digest, now)
    }

    fn cause(&self, item: &Item, is: Option<&Mark>, now: u64) -> Cause {
        if let Some(digest) = is.and_then(Mark::digest) {
            let mut signed = self.signed_cause(item, digest, now);
            if signed == Cause::NotSaid {
                signed = self.printed_cause(item, digest, now);
            }
            if signed != Cause::NotSaid {
                return signed;
            }
        }
        let signed = match is {
            Some(mark @ Mark::Account { .. }) => self.account_cause(item, mark, now),
            Some(Mark::Link { to }) => self.link_cause(item, to, now),
            Some(Mark::File { .. } | Mark::Closed { .. } | Mark::Open { .. } | Mark::Members { .. } | Mark::Line { .. } | Mark::NotKnown) | None => Cause::NotSaid,
        };
        if signed != Cause::NotSaid {
            return signed;
        }
        if let Some(name) = self.job_of_port(item, is) {
            return Cause::Job { name };
        }
        match item.kind {
            Kind::Service | Kind::Timer | Kind::Cron | Kind::Login | Kind::Sshd | Kind::Sudo | Kind::Setuid => {
                let path = Path::new(&item.name);
                let path = match is {
                    // the link that switches a service on is of the package that has the service
                    Some(Mark::Link { .. }) => fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
                    _ => path.to_path_buf(),
                };
                self.setup.packages.package_of(&path).map_or(Cause::NotSaid, |name| Cause::Package { name })
            }
            Kind::Port | Kind::Program | Kind::User | Kind::Group | Kind::Key | Kind::NotKnown => Cause::NotSaid,
        }
    }

    /// The process that has the port open, when it is one of the account of the watch. Those of others cannot be asked, and to try it for each of their
    /// ports would take long: they can open many.
    fn holder(&self, item: &Item, is: Option<&Mark>) -> Option<u32> {
        let account = is.and_then(|mark| if let Mark::Open { by } = mark { Some(*by) } else { None }).filter(|by| *by == self.setup.account)?;
        self.proc.holder(*self.sockets.get(item)?, &self.processes, account)
    }

    /// The job that has a port open: the outermost one above the process. A job can start one more job inside of it, with any name.
    fn job_of_port(&self, item: &Item, is: Option<&Mark>) -> Option<String> {
        let mut at = self.holder(item, is).and_then(|id| self.processes.get(&id));
        let mut found = None;
        for _ in 0..64 {
            let Some(process) = at else { break };
            if process.account == self.setup.account {
                match self.setup.host.runs(&process.words) {
                    Runs::Job { name } => found = Some(crate::cut(&name, 40).to_string()),
                    Runs::PartOfJob => found = found.or_else(|| Some(String::new())),
                    Runs::Other => {}
                }
            }
            at = self.processes.get(&process.parent);
        }
        found
    }

    fn alerts(&mut self, news: Vec<News>, now: u64) -> Vec<Alert> {
        news.into_iter().map(|news| self.alert(news, now)).collect()
    }

    fn alert(&mut self, news: News, now: u64) -> Alert {
        self.alert_with(news, Vec::new(), now)
    }

    fn alert_with(&mut self, news: News, mut evidence: Vec<String>, now: u64) -> Alert {
        self.number += 1;
        if let What::PortsOfJob { name } = &news.what {
            evidence.extend(self.told.ports_of_job(name).into_iter().map(|port| format!("port: {}", port.name)));
        }
        if let What::Added { item, cause: Cause::NotSaid, .. } | What::Changed { item, cause: Cause::NotSaid, .. } = &news.what {
            if matches!(item.kind, Kind::Service | Kind::Timer) {
                evidence.extend(files::unit_lines(Path::new(&item.name)).into_iter().map(|line| format!("unit: {line}")));
            }
            if !matches!(item.kind, Kind::Port | Kind::User | Kind::Group | Kind::NotKnown) {
                evidence.extend(self.copy(item, now).line());
            }
        }
        let is_here = !matches!(news.what, What::Hole { .. } | What::NotLooked { .. });
        if is_here && news.what.weight() > crate::alert::Weight::Note {
            evidence.extend(self.process_lines(&news.what));
        }
        Alert { server: self.setup.desk.own().to_string(), network: self.setup.desk.network().to_string(), boot: self.boot, number: self.number, at_ms: now, version: self.setup.version.clone(), what: news.what, times: news.times, evidence }.capped()
    }

    /// The processes that an alert is about, the newest first.
    fn about(&self, what: &What) -> Vec<u32> {
        let of_service = |service: &String| self.services.iter().filter(|(_, at)| self.setup.services[**at].program == service).map(|(id, _)| *id).collect();
        let mut out: Vec<u32> = match what {
            What::Child { process, .. } | What::SignInNotRead { process, .. } => vec![*process],
            What::NotAll { left: LeftOut { list: List::Names { of: Group::Child { service }, .. }, .. } } => of_service(service),
            What::SignIn { user, .. } => {
                let is_theirs = |process: &&Process| match self.proc.door(&self.setup.root, process, self.processes.get(&process.parent)) {
                    Door::In { user: who, .. } => who == *user,
                    Door::NotYet | Door::Other => false,
                };
                self.processes.values().filter(is_theirs).map(|process| process.id).collect()
            }
            What::Added { item, is, .. } | What::Changed { item, is, .. } => self.holder(item, Some(is)).into_iter().collect(),
            What::Removed { .. }
            | What::PortsOfJob { .. }
            | What::Back { .. }
            | What::Refused { .. }
            | What::Touched { .. }
            | What::Hole { .. }
            | What::NotLooked { .. }
            | What::Weak { .. }
            | What::Left { .. }
            | What::LeftNoMore { .. }
            | What::LeftNotRead { .. }
            | What::BeganAgain { .. }
            | What::Ends
            | What::NotAll { .. }
            | What::LeftOut { .. }
            | What::Silent { .. }
            | What::HeardAgain { .. }
            | What::HearsNobody { .. }
            | What::OtherBaseline { .. }
            | What::AlertsMissing { .. }
            | What::UnknownStart { .. }
            | What::NotKnown => Vec::new(),
        };
        out.sort_by_key(|id| std::cmp::Reverse(*id));
        out.truncate(ABOUT);
        out
    }

    /// The processes for the evidence, a line for each: number, parent, account, name. First those that the alert is about, those above them and what they
    /// started, then the newest ones. A program that starts hundreds of others does not push its own trace out.
    fn process_lines(&self, what: &What) -> Vec<String> {
        let about = self.about(what);
        let (mut taken, mut out) = (BTreeSet::new(), Vec::new());
        let mut add = |word: &str, process: &Process| {
            let is_new = out.len() < PROCESSES && taken.insert(process.id);
            if is_new {
                out.push(format!("{word}: {}", process.line()));
            }
            is_new
        };
        about.iter().filter_map(|id| self.processes.get(id)).for_each(|process| {
            add("about", process);
        });
        for id in &about {
            let mut at = self.processes.get(id);
            while let Some(above) = at.and_then(|process| self.processes.get(&process.parent)) {
                // one that is there already has its own parents there
                if !add("parent", above) {
                    break;
                }
                at = Some(above);
            }
        }
        let mut started: BTreeMap<u32, Vec<&Process>> = BTreeMap::new();
        if !about.is_empty() {
            self.processes.values().for_each(|process| started.entry(process.parent).or_default().push(process));
        }
        let (mut wait, mut count) = (VecDeque::from(about), 0);
        while let Some(id) = wait.pop_front() {
            for child in started.get(&id).into_iter().flatten() {
                if count < STARTED && add("child", child) {
                    count += 1;
                    wait.push_back(child.id);
                }
            }
        }
        self.processes.values().rev().for_each(|process| {
            add("process", process);
        });
        out
    }

    /// Keeps the file as it is now, before the one who changed it cleans up. Each account has places of its own for its files, and its first copies stay for
    /// a week: a program that changes one file after the other takes no place from a file of root, and does not push out its own traces.
    fn copy(&self, item: &Item, now: u64) -> Copied {
        let from = item.name.split(' ').next().filter(|_| item.kind == Kind::Key).unwrap_or(&item.name);
        let Some(meta) = fs::metadata(from).ok().filter(fs::Metadata::is_file) else { return Copied::NoFile };
        if meta.len() > MOST_COPY {
            return Copied::TooLong;
        }
        let whose = Whose::of(files::owner(&meta));
        let word = match whose {
            Whose::Root => "root".to_string(),
            Whose::Account { number } => number.to_string(),
            Whose::HighNumbers | Whose::NotKnown => "high".to_string(),
        };
        let folder = self.setup.desk.own_folder().join("kept");
        // TIME-WHOSE-DIGEST, the oldest first
        let mut kept: Vec<(u64, bool, PathBuf)> = Vec::new();
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let mut parts = name.split('-');
            if let (Some(Ok(time)), Some(of)) = (parts.next().map(str::parse), parts.next()) {
                if (of == "root") == (whose == Whose::Root) {
                    kept.push((time, of == word, entry.path()));
                }
            }
        }
        kept.sort();
        let own = kept.iter().filter(|(_, is_own, _)| *is_own).count();
        let is_full = own >= COPIES.of(whose) || whose != Whose::Root && kept.len() >= COPIES.accounts;
        if is_full {
            let old = kept.iter().find(|(time, is_own, _)| *is_own && now.saturating_sub(*time) > COPY_MS);
            if !old.is_some_and(|(_, _, path)| fs::remove_file(path).is_ok()) {
                return Copied::NoPlace(whose);
            }
        }
        let mut bytes = Vec::new();
        if fs::File::open(from).and_then(|file| file.take(MOST_COPY).read_to_end(&mut bytes)).is_err() {
            return Copied::NoFile;
        }
        // drop: the alert goes out without the copy
        let _ = crate::desk::write(&folder.join(format!("{now}-{word}-{}", crate::cut(&crate::digest(from.as_bytes()), 12))), &bytes);
        Copied::Kept
    }

    /// The next sign of life.
    ///
    /// # Errors
    ///
    /// That it cannot be signed.
    pub fn beat(&mut self, now: u64) -> Result<Signed, crate::signed::NotTaken> {
        self.beats += 1;
        let desk = &self.setup.desk;
        let beat = Beat { server: desk.own().to_string(), network: desk.network().to_string(), boot: self.boot, number: self.beats, at_ms: now, baseline: self.baseline.clone(), alerts: self.number, version: self.setup.version.clone() };
        Signed::sign(&beat, &self.setup.keys)
    }

    /// Says that the watch was asked to end.
    fn end(&mut self, now: u64) -> Vec<Alert> {
        let program = self.setup.programs.first().and_then(|path| files::mark_of(path, Kind::Program)).and_then(|mark| mark.digest().map(str::to_string));
        self.keep(BEGAN, &Began { server: self.proc.started(), boot: self.boot, program, ended: Ending::Asked, explained: self.explained });
        self.canaries.take_away();
        self.alerts(vec![News { what: What::Ends, times: 1 }], now)
    }
}

/// How the last watch of this server ended. While it runs this is [`Ending::Killed`]: only a goodbye is written down. `None`: no watch ever ran here.
pub(crate) fn last_end(desk: &Desk) -> Option<Ending> {
    read_json::<Began>(&desk.own_folder().join(BEGAN)).map(|began| began.ended)
}

/// The file that asks a watch to end.
#[must_use]
pub fn stop_file(desk: &Desk) -> PathBuf {
    desk.own_folder().join("stop")
}

/// Asks the watch to say that it ends, and waits a moment for it.
///
/// # Errors
///
/// The disk.
pub fn goodbye(desk: &Desk) -> std::io::Result<()> {
    goodbye_within(desk, Duration::from_secs(5))
}

/// [`goodbye`] with the time that the watch has for it.
fn goodbye_within(desk: &Desk, time: Duration) -> std::io::Result<()> {
    let stop = stop_file(desk);
    crate::desk::write(&stop, b"")?;
    let until = Instant::now() + time;
    while stop.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    let file = desk.own_folder().join(BEGAN);
    match read_json::<Began>(&file) {
        // no watch took the word, so the last one had ended by itself before. From now on none is meant to run, and the board does not call it silent
        Some(began) if stop.exists() => write_json(&file, &Began { ended: Ending::Asked, ..began }),
        Some(_) | None => Ok(()),
    }
}

/// Asks the lists of advisories in a thread of its own, for as long as somebody hears it.
fn look_out(desk: &Desk, fetch: Box<dyn Fetch>, say: Say) -> mpsc::Receiver<Said> {
    let (tell, hear) = mpsc::sync_channel(64);
    let (desk, own) = (desk.clone(), desk.own_folder());
    std::thread::spawn(move || {
        let mut memory: Memory = read_json(&own.join(MEMORY)).unwrap_or_default();
        loop {
            let list = match fs::read_to_string(own.join(PROGRAMS)) {
                Ok(text) => Programs::parse(&text).unwrap_or_else(|why| {
                    say(&format!("{PROGRAMS}: {why}"));
                    Programs::default()
                }),
                // drop: without a list only our own programs are asked about
                Err(_) => Programs::default(),
            };
            for said in lookout::round(&list, &mut memory, &*fetch, now_ms(), desk.free(Room::Hole, now_ms())) {
                if tell.send(said).is_err() {
                    return;
                }
            }
            // drop: what is told twice after the next start is better than what is not told
            let _ = write_json(&own.join(MEMORY), &memory);
            std::thread::sleep(Duration::from_millis(lookout::EVERY_MS));
        }
    });
    hear
}

/// Watches until it is asked to end ([`stop_file`]).
///
/// # Errors
///
/// That the kernel does not tell of files here, so the watch would be blind between two rounds.
pub fn run(mut setup: Setup, line: Arc<dyn Line>, say: Say) -> Result<(), String> {
    let desk = setup.desk.clone();
    let mut notice = Notice::new().map_err(|error| format!("the kernel does not say when a file changes: {error}"))?;
    let stop = stop_file(&desk);
    // drop: it is not there most of the time
    let _ = fs::remove_file(&stop);
    let mut earlier = desk.alerts();
    let mut tell = Tell::new(line, Arc::clone(&say));
    let holes = setup.fetch.take().map(|fetch| look_out(&desk, fetch, Arc::clone(&say)));
    let (mut watch, mut alerts) = Watch::begin(setup, now_ms());
    watch.listen(&mut notice);
    watch.without_canary().iter().for_each(|folder| say(&format!("no file that looks like a key could be put into {}", folder.display())));
    // In their order: the others take a lower number behind a higher one as late.
    let mut signed: BTreeMap<(u64, u64), (String, u64, Signed)> = BTreeMap::new();
    earlier.sort_by_key(|kept| (kept.alert.boot, kept.alert.number));
    let mut resend: Vec<(String, u64, Signed)> = earlier.iter().filter(|kept| kept.alert.server == desk.own() && (now_ms().saturating_sub(kept.came_ms) < AGAIN_MS || watch.is_still_left(&kept.alert.what)) && kept.alert.weight() > crate::alert::Weight::Note).filter_map(|kept| Some((kept.id.clone(), kept.alert.at_ms, desk.signed_alert(&kept.id)?))).collect();
    let (mut next_look, mut next_beat, mut next_members) = (Instant::now() + EVERY, Instant::now(), Instant::now());
    loop {
        if Instant::now() >= next_members {
            next_members = Instant::now() + Duration::from_secs(5);
            if let Ok(members) = desk.members() {
                let new = tell.servers(members.keys().filter(|id| id.as_str() != desk.own()));
                resend.extend(signed.values().cloned());
                for server in &new {
                    resend.iter().for_each(|(name, at, signed)| tell.alert(name, *at, signed, Some(server.as_str())));
                }
                resend.clear();
            }
        }
        for alert in std::mem::take(&mut alerts) {
            let name = name_of(&alert);
            say(&format!("{}: {}", alert.weight().word(), crate::prompt::plain(&alert.what.sentence(), 300)));
            let Ok(text) = Signed::sign(&alert, &watch.setup.keys) else {
                say(&format!("alert {name} could not be signed"));
                continue;
            };
            tell.alert(&name, alert.at_ms, &text, None);
            match desk.take_alert(&text, now_ms()).map(|took| took.how) {
                Ok(How::Kept | How::Before) => {}
                Ok(How::Counted) => say(&format!("alert {name} is only counted here: there are too many")),
                Err(why) => say(&format!("alert {name} is not kept here: {why}")),
            }
            // for a server that is new in the network, or that no thread could be made for yet
            signed.insert((alert.boot, alert.number), (name, alert.at_ms, text));
        }
        signed.retain(|_, (_, at, _)| now_ms().saturating_sub(*at) < 60_000);
        if stop.exists() {
            for alert in watch.end(now_ms()) {
                if let Ok(text) = Signed::sign(&alert, &watch.setup.keys) {
                    tell.alert(&name_of(&alert), alert.at_ms, &text, None);
                    // drop: the others have it
                    let _ = desk.take_alert(&text, now_ms());
                }
            }
            let until = Instant::now() + Duration::from_secs(3);
            while !tell.is_done() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            // drop: the next watch takes it away
            let _ = fs::remove_file(&stop);
            return Ok(());
        }
        if Instant::now() >= next_beat {
            next_beat = Instant::now() + Duration::from_millis(BEAT_MS);
            if let Ok(beat) = watch.beat(now_ms()) {
                tell.beat(&beat);
            }
            let count = tell.left_out();
            if count > 0 {
                alerts = watch.alerts(vec![News { what: What::LeftOut { count }, times: 1 }], now_ms());
            }
        }
        let heard = notice.wait(next_look.saturating_duration_since(Instant::now()));
        if heard != Heard::Nothing {
            alerts.extend(watch.on_notice(heard, now_ms()));
        }
        if Instant::now() >= next_look {
            next_look = Instant::now() + EVERY;
            alerts.extend(watch.look(now_ms()));
            for (what, words) in holes.iter().flat_map(mpsc::Receiver::try_iter) {
                alerts.push(watch.alert_with(News { what, times: 1 }, words, now_ms()));
            }
        }
        watch.listen_again(&mut notice);
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
