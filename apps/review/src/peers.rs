//! Several AzReviews in one review: the session of `azlin-review-link` in the window. When it listens, what it is told of the window and what
//! it moves here, and the file it keeps.
//!
//! OFF BY DEFAULT. Nothing listens and nothing is announced on the network until the user lets other computers join (Settings > Review
//! together). When it is on, an endpoint of its own is bound after the first frame, for the folder that is open; another folder is another
//! project and another endpoint. What it does is in `session.rs` of the link crate: this is the clock, the place of the window, and the files.
//!
//! What comes from another computer moves this window only through [`SessionEvent::Show`], which the session gives for a computer that holds
//! the screen or for one that the user follows; the file it names is looked for in the open folder's own tree and nowhere else.
//!
//! The state is [`Glue`], held by the app's state in a `RefCell` like the phone companion's; a callback reaches it through [`with_peers`].

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use azul::{
    callbacks::WriteBackCallbackType,
    prelude::*,
    task::TerminateTimer,
    time::SystemTimeDiff,
};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_review_link::{
    access::ScreenId,
    advert,
    discovery::Discovery,
    frame::Role,
    iroh_link::{IrohLink, IrohOptions},
    limits::SESSION_ALPN,
    link::{Link, Millis},
    pairing::{Entropy, OsEntropy},
    session::{Given, Gone, Here, Me, Session, SessionEvent, Who},
    session_frame::Refused,
};

use crate::{
    companion_io::{self, Loaded},
    peers_store::{self, Stored},
    ui, whiteboard_git, AppState,
};

/// The session as the app holds it, over whatever link was bound.
pub type Room = Session<Box<dyn Link>>;

/// How often the session is looked at while somebody is in it or a question is open, ms.
pub const POLL_ACTIVE_MS: u64 = 33;
/// How often it is looked at while nobody is, ms.
pub const POLL_IDLE_MS: u64 = 250;
/// How long the window has been up when the session is bound at a start, ms.
const FIRST_FRAME_MS: u64 = 900;
/// How long a word about what happened stands in the bar, ms.
const SAID_MS: Millis = 8_000;
/// How many lines of the log are kept, and how long one may be, bytes.
const MAX_LOG: usize = 40;
const MAX_LOG_BYTES: usize = 300;
/// How many lines go to the program's output in a minute: another computer can make as many as it likes.
const MAX_LINES_A_MINUTE: usize = 60;
/// The most characters of a file's name that are shown.
const MAX_FILE_CHARS: usize = 60;

/// What the session is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Others cannot find this computer.
    Off,
    /// On, and there is no folder, or the endpoint is not bound yet.
    Starting,
    /// Others may find it; how many are in the session.
    On(usize),
    Failed(String),
}

/// What a look at the session found, for the window to act on.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Polled {
    /// What the window shows of the session is another.
    pub changed: bool,
    /// What is kept changed: it is to be written.
    pub save: bool,
    /// The file and the page the window is to go to.
    pub show: Option<(String, u32)>,
    /// That file was looked for already, and is not here.
    pub missing: bool,
    /// The pace from now on, when it is another, ms.
    pub rate: Option<u64>,
    /// A board that came: what it is called here, and its document.
    pub board: Option<(String, Vec<u8>)>,
}

/// A page that waits until the pen is up.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    file: String,
    page: u32,
    since: Millis,
    /// Where the window was when it came: it is for that place, not for one the person went to himself.
    at: (String, u32),
}

/// How long a page may wait after the one who showed it has let go, ms: as long as a stroke takes.
const WAITS_MS: Millis = 3_000;

/// After how long a file that was not here is looked for again, ms: a pull may have brought it.
const MISSING_MS: Millis = 5_000;

/// The names this computer goes by, and what it reviews.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// The app's count of the folders it opened: another one is another project.
    pub workspace: u64,
    /// What two computers with the same project have in common (`peers_store::identity_of`).
    pub identity: String,
    pub user: String,
}

/// The session of the app: the file it keeps, the endpoint, the timer that looks at it.
pub struct Glue {
    path: PathBuf,
    /// What is kept: the switch, the name, the key, who was joined.
    pub stored: Stored,
    /// The system's name of this computer.
    computer: String,
    started: bool,
    loaded: bool,
    failed: Option<String>,
    room: Option<Room>,
    project: Option<Project>,
    /// The sessions that were left a moment ago: their last word is still on its way.
    ending: Vec<Room>,
    /// This program has the file and the key in it to itself. Another AzReview on the same data goes by a key of the moment and writes nothing.
    lock: Option<std::fs::File>,
    timer: Option<TimerId>,
    interval_ms: u64,
    clock: Instant,
    /// The member whose keys the strip shows (the first one when it is not in the session).
    chosen: Option<String>,
    said: Option<(String, Millis)>,
    /// A page that somebody else showed while the pen was down or a clip was recorded: the window goes there when that is over.
    waiting: Option<Waiting>,
    /// The file that was not here when somebody showed it last, and when that was: it is not looked for at every page he turns.
    missing: Option<(String, Millis)>,
    /// The user gave the name in this window (and not the file that is read again).
    named: bool,
    saving: bool,
    save_pending: bool,
    log: Vec<String>,
    /// The minute the lines are counted in, and how many it has.
    printed: (u64, usize),
}

impl Glue {
    /// The session of an app whose file is `path` (not read yet: off, and nothing written until it is read).
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            stored: Stored::default(),
            computer: String::new(),
            started: false,
            loaded: false,
            failed: None,
            room: None,
            project: None,
            ending: Vec::new(),
            lock: None,
            timer: None,
            interval_ms: POLL_IDLE_MS,
            clock: Instant::now(),
            chosen: None,
            said: None,
            waiting: None,
            missing: None,
            named: false,
            saving: false,
            save_pending: false,
            log: Vec::new(),
            printed: (0, 0),
        }
    }

    /// The milliseconds since this glue was made: the clock the session is polled with.
    #[must_use]
    pub fn now(&self) -> Millis {
        u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    #[must_use]
    pub fn status(&self) -> Status {
        match (&self.failed, &self.room) {
            _ if !self.stored.enabled => Status::Off,
            (_, Some(room)) => Status::On(room.members().len()),
            (Some(why), None) => Status::Failed(why.clone()),
            (None, None) => Status::Starting,
        }
    }

    /// The session, while the endpoint is bound.
    #[must_use]
    pub fn room(&self) -> Option<&Room> {
        self.room.as_ref()
    }

    /// Does `f` with the session and the clock, when there is one.
    pub fn with_room(&mut self, f: impl FnOnce(&mut Room, Millis)) {
        let now = self.now();
        if let Some(room) = self.room.as_mut() {
            f(room, now);
        }
    }

    /// The name this computer goes by: the user's word for it, else the system's.
    #[must_use]
    pub fn name(&self) -> &str {
        if self.stored.name.is_empty() {
            &self.computer
        } else {
            &self.stored.name
        }
    }

    /// The system's name of this computer (what stands when the user gave none).
    #[must_use]
    pub fn system_name(&self) -> &str {
        &self.computer
    }

    /// The member whose keys the strip shows.
    #[must_use]
    pub fn chosen(&self) -> Option<String> {
        let members = self.room.as_ref()?.members();
        let wanted = members.iter().find(|m| Some(&m.who.id) == self.chosen.as_ref()).or(members.first())?;
        Some(wanted.who.id.clone())
    }

    /// The strip shows the keys of the member `id`.
    pub fn choose(&mut self, id: &str) {
        self.chosen = Some(id.to_string());
    }

    /// A word about what happened a moment ago.
    #[must_use]
    pub fn said(&self) -> Option<&str> {
        self.said.as_ref().map(|(text, _)| text.as_str())
    }

    /// The board could not be sent.
    fn not_sent(&mut self) {
        let now = self.now();
        self.say(now, t("azreview-peers-board-not-sent"));
    }

    fn say(&mut self, now: Millis, text: String) {
        self.said = Some((text, now));
    }

    fn note(&mut self, text: &str) {
        // (one line, whatever another computer put in the name it said)
        let plain: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let (line, _cut) = azul_review_link::limits::cut_bytes(plain.trim(), MAX_LOG_BYTES, "session log line");
        let minute = self.now() / 60_000;
        if self.printed.0 != minute {
            self.printed = (minute, 0);
        }
        self.printed.1 += 1;
        if self.printed.1 <= MAX_LINES_A_MINUTE {
            println!("AZREVIEW_SESSION {line}");
        }
        if self.log.len() >= MAX_LOG {
            self.log.remove(0);
        }
        self.log.push(line);
    }

    // ---- on, off, and for which project

    /// The file was read. Whether others may join, as it says.
    pub fn apply_loaded(&mut self, loaded: Loaded) -> bool {
        if let Some(problem) = &loaded.problem {
            self.note(problem);
        }
        let (stored, problems) = Stored::parse(loaded.text.as_deref().unwrap_or(""));
        for problem in &problems {
            self.note(problem);
        }
        // (a switch that was turned on in the meantime stays)
        let on = self.stored.enabled;
        self.stored = stored;
        self.stored.enabled |= on;
        self.loaded = true;
        self.stored.enabled
    }

    /// The user lets others join, or not. Whether that is another answer than before.
    pub fn set_enabled(&mut self, on: bool) -> bool {
        if !self.loaded || self.stored.enabled == on {
            return false;
        }
        self.hold_file();
        self.stored.enabled = on;
        self.failed = None;
        if !on {
            self.close();
        }
        self.note(if on { "turned on" } else { "turned off" });
        true
    }

    /// The user gives this computer a name. Whether it goes by another one now (the others hear of it at the next start, or at once when nobody is in the session).
    pub fn set_name(&mut self, name: &str) -> bool {
        let before = self.name().to_string();
        let name = crate::companion_store::clean_name(name);
        let name = if name == self.computer { String::new() } else { name };
        if name == self.stored.name {
            // (a field that is left as it was is nothing to keep)
            return false;
        }
        self.hold_file();
        self.stored.name = name;
        self.named = true;
        let changed = self.name() != before;
        if changed && self.room.as_ref().is_some_and(|r| r.members().is_empty() && r.questions().is_empty()) {
            // the next look binds it anew, under the new name; a session that is going is not ended for it
            self.close();
        }
        changed
    }

    /// The computer `id` is not known any more: it is a stranger next time, whatever it was. (What is kept says so at once: the caller writes it.)
    pub fn forget(&mut self, id: &str) {
        self.hold_file();
        let now = self.now();
        if let Some(room) = self.room.as_mut() {
            room.forget(now, id);
        }
        self.stored.known.retain(|r| r.peer != id);
    }

    /// Nobody is in the session any more, and nobody finds this computer. The endpoint is closed when its last word has gone ([`Self::poll_at`]).
    pub fn close(&mut self) {
        let now = self.now();
        if let Some(mut room) = self.room.take() {
            room.wind_up(now);
            self.ending.push(room);
        }
        self.project = None;
        self.said = None;
        self.chosen = None;
        self.waiting = None;
        self.missing = None;
    }

    /// Whether an endpoint may be bound now: not while the one before it has its last word (two with one key would be one computer to the others).
    #[must_use]
    pub fn may_bind(&self) -> bool {
        self.ending.is_empty()
    }

    /// Whether the timer has something to do: others may join, or a session that was left is not closed yet.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.stored.enabled || !self.ending.is_empty()
    }

    /// Whether the window reviews something else than the endpoint was bound for (`workspace`: the app's count of the folders it opened).
    #[must_use]
    pub fn is_stale(&self, workspace: u64) -> bool {
        self.stored.enabled && self.project.as_ref().is_none_or(|p| p.workspace != workspace)
    }

    /// Binds the endpoint for `project` and announces it on the local network. A project that was bound before is left.
    fn bind(&mut self, project: Project) {
        self.close();
        self.hold_file();
        let me = self.me(&project);
        let own = self.lock.is_some();
        let options = IrohOptions {
            alpn: SESSION_ALPN,
            secret_key: self.stored.key().filter(|_| own),
            advertised: Some(peers_store::advertised(&project.identity, &me.computer, &me.user)),
            ..IrohOptions::default()
        };
        match IrohLink::bind(&options) {
            Ok(link) => {
                if own && self.stored.key().is_none() {
                    if let Some(key) = link.secret_key() {
                        self.stored.set_key(key);
                    }
                }
                let discovery = link.discovery();
                self.bind_with(Box::new(link), Box::new(discovery), Box::new(OsEntropy), project);
            }
            Err(why) => {
                self.note(&format!("could not start: {why}"));
                self.failed = Some(azul_review_link::limits::cut_bytes(&why, MAX_LOG_BYTES, "bind error").0);
                // (it is tried again when the switch is moved, or for another folder)
                self.project = Some(project);
            }
        }
    }

    /// One program at a time has the file: two endpoints with one key would be one computer to the others, and what the one writes the other
    /// would write over. The program that gets it reads the file again (another one may have written it since), but for the switch and the name
    /// the user has set in this window.
    fn hold_file(&mut self) {
        // (nor while a session goes under a key of the moment: what it knows is not what the file knows)
        if self.lock.is_some() || !self.loaded || self.room.is_some() {
            return;
        }
        let path = self.path.with_extension("lock");
        let file = path.parent().and_then(|dir| {
            azul_storage::durable::create_private_dirs(dir).ok()?;
            std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&path).ok()
        });
        self.lock = file.filter(|file| !matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        if self.lock.is_none() {
            self.note("another AzReview on this data goes by this computer's key: this one is a new computer to the others, and keeps nothing");
            return;
        }
        if let Some(text) = companion_io::look(&self.path).text {
            let (mut kept, _problems) = Stored::parse(&text);
            kept.enabled = self.stored.enabled;
            if self.named {
                kept.name = std::mem::take(&mut self.stored.name);
            }
            self.stored = kept;
        }
    }

    fn me(&self, project: &Project) -> Me {
        Me {
            computer: self.name().to_string(),
            user: project.user.clone(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            project: advert::project_hash(&project.identity),
        }
    }

    /// Starts the session over `link`.
    pub fn bind_with(&mut self, link: Box<dyn Link>, discovery: Box<dyn Discovery>, entropy: Box<dyn Entropy>, project: Project) {
        let mut room = Session::new(link, discovery, self.me(&project), entropy);
        room.load_known(self.stored.known.clone());
        self.room = Some(room);
        self.project = Some(project);
        self.failed = None;
        self.note("listening");
    }

    // ---- a look at it

    /// How often the session is to be looked at now.
    #[must_use]
    pub fn wanted_interval_ms(&self) -> u64 {
        let busy = self.room.as_ref().is_some_and(|r| !r.members().is_empty() || !r.questions().is_empty());
        if busy {
            POLL_ACTIVE_MS
        } else {
            POLL_IDLE_MS
        }
    }

    /// One look at the session at `now`, while the window shows `here`.
    pub fn poll_at(&mut self, now: Millis, here: Vec<Here>) -> Polled {
        let mut out = Polled::default();
        self.ending.retain_mut(|room| {
            let _over = room.poll(now);
            let open = !room.is_over(now);
            if !open {
                room.close(now);
            }
            open
        });
        if let Some(room) = self.room.take() {
            self.look_at(room, now, here, &mut out);
        }
        if self.said.as_ref().is_some_and(|(_, at)| now.saturating_sub(*at) > SAID_MS) {
            self.said = None;
            out.changed = true;
        }
        let wanted = self.wanted_interval_ms();
        if wanted != self.interval_ms {
            self.interval_ms = wanted;
            out.rate = Some(wanted);
        }
        out
    }

    fn look_at(&mut self, mut room: Room, now: Millis, here: Vec<Here>, out: &mut Polled) {
        room.set_here(now, here);
        for event in room.poll(now) {
            match event {
                SessionEvent::Changed => out.changed = true,
                SessionEvent::Joined(who) => {
                    self.note("a computer joined");
                    self.say(now, t_args("azreview-peers-joined", &[("who", Arg::from(who_words(&who)))]));
                    out.changed = true;
                }
                SessionEvent::Gone(who, why) => {
                    self.note(if why == Gone::Left { "a computer left" } else { "a computer was lost" });
                    let key = if why == Gone::Left { "azreview-peers-left" } else { "azreview-peers-lost" };
                    self.say(now, t_args(key, &[("who", Arg::from(who_words(&who)))]));
                    out.changed = true;
                }
                SessionEvent::NotJoined(who, why) => {
                    self.note(&format!("a joining came to nothing: {why:?}"));
                    self.say(now, t_args(refused_key(why), &[("who", Arg::from(who_words(&who)))]));
                    out.changed = true;
                }
                SessionEvent::LeadEnded(who) => {
                    self.say(now, t_args("azreview-peers-lead-ended", &[("who", Arg::from(who_words(&who)))]));
                    out.changed = true;
                }
                SessionEvent::LeadRefused(who) => {
                    self.say(now, t_args("azreview-peers-declined", &[("who", Arg::from(who_words(&who)))]));
                    out.changed = true;
                }
                SessionEvent::Keep => {
                    self.stored.set_known(room.known());
                    out.save = true;
                }
                // (of two pages in one look only the last one is anywhere to go)
                SessionEvent::Show { screen: ScreenId::MAIN, file, page } => out.show = Some((file, page)),
                SessionEvent::Stay => {
                    out.show = None;
                    self.waiting = None;
                }
                SessionEvent::Show { .. } => {}
                SessionEvent::Gift { who, name, bytes } => {
                    self.note("a board came");
                    let args = [("name", Arg::from(name)), ("who", Arg::from(who_words(&who)))];
                    out.board = Some((t_args("azreview-peers-board-of", &args), bytes));
                }
                SessionEvent::GiftTaken(who) => self.say(now, t_args("azreview-peers-board-taken", &[("who", Arg::from(who_words(&who)))])),
                SessionEvent::GiftRefused(who) => self.say(now, t_args("azreview-peers-board-refused", &[("who", Arg::from(who_words(&who)))])),
                SessionEvent::GiftLost(who) => self.say(now, t_args("azreview-peers-board-lost", &[("who", Arg::from(who_words(&who)))])),
                SessionEvent::Diagnostic(text) => self.note(&text),
            }
        }
        self.room = Some(room);
    }

    /// The page somebody else showed here could not be shown.
    fn not_here(&mut self, file: &str) {
        let now = self.now();
        self.missing = Some((file.to_string(), now));
        self.say(now, t_args("azreview-peers-no-file", &[("file", Arg::from(file_words(file)))]));
    }

    /// Whether `file` was looked for a moment ago and is not here.
    fn is_missing(&self, now: Millis, file: &str) -> bool {
        self.missing.as_ref().is_some_and(|(name, at)| name == file && now.saturating_sub(*at) < MISSING_MS)
    }

    /// The page to go to now: `came` or the one that waits, unless the window (which is at `at`) is `held` (the pen is down, a clip is recorded):
    /// then it waits. One that waited is for the place the window was at, and for as long as somebody moves this screen.
    fn to_show(&mut self, now: Millis, came: Option<(String, u32)>, at: (String, u32), held: bool) -> Option<(String, u32)> {
        if let Some((file, page)) = came {
            self.waiting = Some(Waiting { file, page, since: now, at: at.clone() });
        }
        let moved = self.room.as_ref().is_some_and(|r| r.driver_of(ScreenId::MAIN).is_some() || r.following().is_some());
        self.waiting = self.waiting.take().filter(|w| w.at == at && (moved || now.saturating_sub(w.since) <= WAITS_MS));
        if held {
            return None;
        }
        self.waiting.take().map(|w| (w.file, w.page))
    }

    /// The person at this window goes his own way: a page of somebody else that waits is none any more.
    pub fn own_way(&mut self) {
        self.waiting = None;
        self.missing = None;
    }

    // ---- the writes (one at a time, and none before the file was read)

    fn want_write(&mut self) -> Option<(PathBuf, Vec<u8>)> {
        if !self.loaded || self.lock.is_none() {
            return None;
        }
        if self.saving {
            self.save_pending = true;
            return None;
        }
        self.saving = true;
        Some((self.path.clone(), self.stored.to_json().into_bytes()))
    }

    fn write_ended(&mut self, error: Option<&str>) -> Option<(PathBuf, Vec<u8>)> {
        self.saving = false;
        if let Some(error) = error {
            self.note(&format!("could not keep the session's file: {error}"));
        }
        let next = std::mem::take(&mut self.save_pending).then(|| self.want_write()).flatten();
        if next.is_none() && !self.stored.enabled {
            // off: another program on this data may have the file
            self.lock = None;
        }
        next
    }

    /// What the state dump says of the session (never the key).
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        let (status, failed) = match self.status() {
            Status::Off => ("off", None),
            Status::Starting => ("starting", None),
            Status::On(_) => ("on", None),
            Status::Failed(why) => ("failed", Some(why)),
        };
        let room = self.room.as_ref();
        let screens = |m: &azul_review_link::session::Member| m.screens.iter().map(|s| serde_json::json!({"file": s.file, "page": s.page, "hold": format!("{:?}", s.hold)})).collect::<Vec<_>>();
        serde_json::json!({
            "enabled": self.stored.enabled,
            "status": status,
            "failed": failed,
            "name": self.name(),
            "has_key": self.stored.key().is_some(),
            "known": self.stored.known.len(),
            "neighbours": room.map_or_else(Vec::new, |r| r.neighbours().iter().map(|n| who_words(&n.who)).collect::<Vec<_>>()),
            "questions": room.map_or_else(Vec::new, |r| r.questions().iter().map(|q| format!("{q:?}").split([' ', '{']).next().unwrap_or("").to_string()).collect::<Vec<_>>()),
            "members": room.map_or_else(Vec::new, |r| r.members().iter().map(|m| serde_json::json!({"who": who_words(&m.who), "mine": m.mine, "lets_us": m.lets_us, "screens": screens(m)})).collect::<Vec<_>>()),
            "driven": room.and_then(|r| r.driver_of(ScreenId::MAIN)).map(|w| who_words(&w)),
            "lead": room.map(|r| format!("{:?}", r.lead()).split([' ', '{']).next().unwrap_or("").to_string()),
            "following": room.is_some_and(|r| r.following().is_some()),
            "said": self.said(),
            "log": self.log,
        })
    }
}

// The endpoints go with the app. (The word that it leaves may not arrive: then the others ask their person again when it comes back.)
impl Drop for Glue {
    fn drop(&mut self) {
        let now = self.now();
        for mut room in self.room.take().into_iter().chain(std::mem::take(&mut self.ending)) {
            room.close(now);
        }
    }
}

/// The name of a file that another computer named, as it is shown: without what turns the text around it, and not longer than a line has room for.
#[must_use]
pub fn file_words(file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    crate::agent_limits::cap_chars(&advert::clean(name), MAX_FILE_CHARS).0
}

/// Another computer in the reviewer's words: the person and the computer, or the one that is known.
#[must_use]
pub fn who_words(who: &Who) -> String {
    match (who.user.is_empty(), who.computer.is_empty()) {
        (false, false) => format!("{} ({})", who.user, who.computer),
        (false, true) => who.user.clone(),
        (true, false) => who.computer.clone(),
        (true, true) => t("azreview-peers-somebody"),
    }
}

/// The words for a joining that came to nothing.
fn refused_key(why: Refused) -> &'static str {
    match why {
        Refused::Declined => "azreview-peers-declined",
        Refused::NoAnswer => "azreview-peers-no-answer",
        Refused::Busy => "azreview-peers-busy",
        Refused::OtherProject => "azreview-peers-other-project",
        Refused::Version => "azreview-peers-version",
        Refused::Tampered => "azreview-peers-tampered",
    }
}

/// Runs `f` on the session and the app's state, when the app has them and the glue is not held already.
pub fn with_peers<R>(app: &RefAny, f: impl FnOnce(&mut Glue, &AppState) -> R) -> Option<R> {
    let mut handle = app.clone();
    let state = handle.downcast_ref::<AppState>()?;
    let mut glue = state.peers.try_borrow_mut().ok()?;
    Some(f(&mut glue, &state))
}

/// What the window shows now, as the others are told: the open file and the page in view.
#[must_use]
pub fn place_of(s: &AppState) -> Vec<Here> {
    let (file, pages) = s.file().map_or((String::new(), 0), |f| (f.display.clone(), f.page_count()));
    let number = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    vec![Here { id: ScreenId::MAIN, role: Role::Review, file, page: number(s.visible_page), pages: number(pages) }]
}

/// What is reviewed now (`None`: no folder is open). It reads some small files of the repository.
fn project_of(s: &AppState) -> Option<Project> {
    if s.root.as_os_str().is_empty() {
        return None;
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let facts = whiteboard_git::read(&s.root, home.as_deref());
    let identity = peers_store::identity_of(&s.root, facts.as_ref())?;
    Some(Project { workspace: s.workspace, identity, user: facts.and_then(|f| f.author).unwrap_or_default() })
}

// ==== the start ====

/// The window exists: the file of the session is read (on a Thread); when it says that others may join, the endpoint is bound after the first
/// frame.
pub fn start(app: &RefAny, info: &mut CallbackInfo) {
    let path = with_peers(app, |g, _| (!std::mem::replace(&mut g.started, true)).then(|| g.path.clone())).flatten();
    if let Some(path) = path {
        companion_io::spawn_load(info, app, path, on_loaded as WriteBackCallbackType);
    }
}

extern "C" fn on_loaded(data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(loaded) = companion_io::take_loaded(&mut msg) else {
        return Update::DoNothing;
    };
    let on = with_peers(&data, |g, _| {
        g.computer = peers_store::computer_name(&|name| std::env::var(name).ok(), &small_text);
        g.apply_loaded(loaded)
    });
    if on == Some(true) {
        ensure_timer(&data, &mut info, FIRST_FRAME_MS);
    }
    Update::DoNothing
}

/// A small file of the system, as text.
fn small_text(path: &str) -> Option<String> {
    use std::io::Read as _;
    let mut text = String::new();
    std::fs::File::open(Path::new(path)).ok()?.take(64 * 1024).read_to_string(&mut text).ok()?;
    Some(text)
}

// ==== the timer ====

fn timer_of(app: &RefAny, info: &CallbackInfo, ms: u64) -> Timer {
    Timer::create(app.clone(), on_poll, info.get_system_time_fn()).with_interval(Duration::System(SystemTimeDiff::from_millis(ms)))
}

/// Starts the timer that looks at the session, when it is on and has none; the first look binds the endpoint.
pub fn ensure_timer(app: &RefAny, info: &mut CallbackInfo, ms: u64) {
    let id = with_peers(app, |g, _| {
        if !g.stored.enabled || g.timer.is_some() {
            return None;
        }
        let id = TimerId::unique();
        g.timer = Some(id);
        g.interval_ms = ms;
        Some(id)
    })
    .flatten();
    if let Some(id) = id {
        let timer = timer_of(app, info, ms);
        info.add_timer(id, timer);
    }
}

extern "C" fn on_poll(data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let polled = with_peers(&data, |g, s| {
        if !g.is_busy() {
            // turned off while the timer ran: it ends too
            g.timer = None;
            return None;
        }
        let (stale, key) = (g.is_stale(s.workspace), g.stored.key());
        if stale {
            // the first look, or another folder was opened
            g.close();
            if let Some(project) = project_of(s).filter(|_| g.may_bind()) {
                g.bind(project);
            }
        }
        let now = g.now();
        let mut polled = g.poll_at(now, place_of(s));
        let at = (s.file().map(|f| f.display.clone()).unwrap_or_default(), u32::try_from(s.visible_page).unwrap_or(u32::MAX));
        let open = at.0.clone();
        polled.show = g.to_show(now, polled.show.take(), at, s.is_drawing() || s.recording.is_some());
        polled.missing = polled.show.as_ref().is_some_and(|(file, _)| *file != open && g.is_missing(now, file));
        polled.changed |= stale && g.project.is_some();
        // (a first key is kept)
        polled.save |= g.stored.key() != key;
        Some(polled)
    });
    let polled = match polled {
        None => return TimerCallbackReturn::continue_unchanged(),
        Some(None) => return TimerCallbackReturn { should_update: Update::RefreshDom, should_terminate: TerminateTimer::Terminate },
        Some(Some(polled)) => polled,
    };
    if polled.save {
        save(&data, &mut info.callback_info);
    }
    if let Some((name, bytes)) = polled.board {
        crate::whiteboard_plug::take_sent_board(&data, &mut info.callback_info, name, bytes);
    }
    let shown = polled.show.is_some();
    if let Some((file, page)) = polled.show {
        if !polled.missing && !go_to(&data, &mut info.callback_info, &file, page) {
            with_peers(&data, |g, _| g.not_here(&file));
        }
    }
    let update = if polled.changed || shown { Update::RefreshDom } else { Update::DoNothing };
    if let Some(ms) = polled.rate {
        // the same look at another pace: a new timer takes over from this one
        let id = TimerId::unique();
        with_peers(&data, |g, _| g.timer = Some(id));
        let timer = timer_of(&data, &info.callback_info, ms);
        info.callback_info.add_timer(id, timer);
        return TimerCallbackReturn { should_update: update, should_terminate: TerminateTimer::Terminate };
    }
    TimerCallbackReturn { should_update: update, should_terminate: TerminateTimer::Continue }
}

/// The window goes to `page` of `file` of the open folder. `false`: there is no such file here.
pub fn go_to(app: &RefAny, info: &mut CallbackInfo, file: &str, page: u32) -> bool {
    let mut data = app.clone();
    // (looked for before anything is left: somebody who follows a person in files that are not here would write his own at every page)
    let (open_already, is_here) = data.downcast_ref::<AppState>().map_or((false, false), |s| (s.file().is_some_and(|f| f.display == file), s.has_file(file)));
    if !open_already && (!is_here || !crate::session_io::go_to_file(app, info, file)) {
        return false;
    }
    let page = {
        let Some(mut s) = data.downcast_mut::<AppState>() else {
            return false;
        };
        let last = s.file().map_or(1, crate::code::SourceFile::page_count).saturating_sub(1);
        let page = usize::try_from(page).unwrap_or(usize::MAX).min(last);
        s.visible_page = page;
        s.touch_companion();
        page
    };
    ui::scroll_to_page(info, page, ui::zoom_of(&data));
    info.trigger_all_virtual_view_rerender();
    true
}

// ==== a board goes out ====

struct SendInit {
    job: Option<(String, String, crate::whiteboard_export::ExportRequest)>,
}

/// The document of a board that is to go to `id`.
struct SendDone {
    id: String,
    name: String,
    bytes: Vec<u8>,
}

/// The open board is written as a document, on a Thread, and then offered to `id`.
pub fn send_board(app: &RefAny, info: &mut CallbackInfo, id: &str) {
    let mut handle = app.clone();
    let job = handle.downcast_ref::<AppState>().and_then(|s| crate::whiteboard_plug::board_to_send(&s));
    if let Some((name, request)) = job {
        let init = SendInit { job: Some((id.to_string(), name, request)) };
        info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(init), app.clone(), send_worker));
    }
}

extern "C" fn send_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((id, name, request)) = init.downcast_mut::<SendInit>().and_then(|mut i| i.job.take()) else {
        return;
    };
    let written = crate::whiteboard_azboard::document(&request.data, &request.meta, &crate::whiteboard_azboard::Pictures::Embedded);
    let done = SendDone { id, name, bytes: written.text.into_bytes() };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_board_written as WriteBackCallbackType, RefAny::new(Some(done)))));
}

extern "C" fn on_board_written(app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_mut::<Option<SendDone>>().and_then(|mut m| m.take()) else {
        return Update::DoNothing;
    };
    with_peers(&app, |g, _| {
        let mut given = None;
        g.with_room(|room, now| given = Some(room.give(now, &done.id, &done.name, done.bytes)));
        match given {
            Some(Given::Offered) => {}
            // (`None`: the session has ended meanwhile)
            Some(Given::NotThisSize | Given::OneIsUnderWay | Given::NotHere) | None => g.not_sent(),
        }
    });
    Update::RefreshDom
}

// ==== the file ====

/// Writes what is kept, on a Thread; one write is in flight at a time and another asked for meanwhile follows it.
pub fn save(app: &RefAny, info: &mut CallbackInfo) {
    if let Some((path, bytes)) = with_peers(app, |g, _| g.want_write()).flatten() {
        companion_io::spawn_save(info, app, path, bytes, on_saved as WriteBackCallbackType);
    }
}

extern "C" fn on_saved(data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(saved) = companion_io::take_saved(&mut msg) else {
        return Update::DoNothing;
    };
    if let Some((path, bytes)) = with_peers(&data, |g, _| g.write_ended(saved.error.as_deref())).flatten() {
        companion_io::spawn_save(&mut info, &data, path, bytes, on_saved as WriteBackCallbackType);
    }
    Update::DoNothing
}

#[cfg(test)]
#[path = "peers_test.rs"]
mod peers_test;
