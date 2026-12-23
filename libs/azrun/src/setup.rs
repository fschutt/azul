//! The setup step of a version (`[run.setup]`): the one-off work that makes an empty database a finished site with an admin, before the
//! first visitor.
//!
//! **Closed until it is set up.** Before each start of the app, also one after a crash, the runner asks the step `{"do":"check"}` (not before a
//! restart that the runner itself wants for an app that is well). The app starts only when the
//! answer is "set up"; until then the version is `unset`, no request reaches it, and so nobody finds an installer. What is true is in the
//! database of the site, not in a file of a server: a second server, a restored disk or another database are asked in the same way.
//!
//! **The owner's order.** The values and the secrets of the owner come once ([`Order`], the call `/v1/setup`) and go to the step on its standard
//! input: they are no word of a command line, no variable and no file, and the log has them replaced.
//!
//! **Exactly once** is the promise of the step: it writes down in the database who sets the site up ([`Order::holder`]) before it makes
//! anything else, and asks that line first. The codes with which it ends are [`SET_UP`], [`EMPTY`], [`BUSY`] and [`TAKEN`]; the last line of
//! its output that starts with `setup: ` is the sentence for the owner.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::{Duration, Instant},
};

use azlin_sdt::sitemeta_run::{Job, Setup, When};
use serde_json::{json, Map, Value};

use crate::{
    instance::{Instance, State},
    jobs,
    plan::host_ok,
};

/// The site is set up; for an order: by this run, or by one before it.
pub const SET_UP: i32 = 0;
/// The database is empty: the site needs its setup.
pub const EMPTY: i32 = 3;
/// Another server sets the site up now, or its setup was cut off a moment ago.
pub const BUSY: i32 = 4;
/// The database holds something that this step did not make, so nothing was changed. The site stays closed when that is no site that works.
pub const TAKEN: i32 = 5;
/// The step cannot say whether it did it: the database went away in the middle.
pub const UNSURE: i32 = 6;

/// How the line starts that the step says to the owner.
static SAID: &str = "setup: ";
/// The most characters of it.
const MOST_SAID: usize = 300;
/// The most bytes of the values and secrets of an order.
const MOST_BYTES: usize = 16 * 1024;
/// How often a step that fails is tried again with the same order, and the pause between.
const TRIES: usize = 3;
const PAUSE: Duration = Duration::from_secs(5);
/// How often the pause doubles for an order beside an app that answers: up to about five minutes.
const MOST_DOUBLINGS: u32 = 6;
/// How often a database that is not set up is looked at: soon at first, then twice a minute.
const LOOKS: [u64; 5] = [2, 4, 8, 15, 30];
/// What a step gets on top of its own time before another server may take the work over.
const LEASE_MARGIN: u64 = 300;

/// What the owner orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Setup,
    /// A new password for an admin who is there.
    Password,
}

impl Do {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Do::Setup => "setup",
            Do::Password => "password",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Do> {
        [Do::Setup, Do::Password].into_iter().find(|what| what.word() == word)
    }
}

/// An order of the owner with its values.
#[derive(Clone, PartialEq, Eq)]
pub struct Order {
    pub site: String,
    pub version: u64,
    /// The name of the order: the same on every server that got it.
    pub id: String,
    pub what: Do,
    /// The server: whoever began the work goes on with it at once, everybody else after its time.
    pub holder: String,
    /// When the owner gave the order, seconds since 1970: of two new passwords the later one stays, whatever server is late.
    pub issued: u64,
    pub values: Vec<(String, String)>,
    pub secrets: Vec<(String, String)>,
}

impl std::fmt::Debug for Order {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Order").field("site", &self.site).field("version", &self.version).field("id", &self.id).field("what", &self.what).finish_non_exhaustive()
    }
}

fn is_hex(text: &str) -> bool {
    (16..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn pairs(value: Option<&Value>, name: &str) -> Result<Vec<(String, String)>, String> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let map = value.as_object().filter(|map| map.len() <= 32).ok_or_else(|| format!("\"{name}\" is an object of at most 32 names and values"))?;
    map.iter().map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())).ok_or_else(|| format!("{key} of \"{name}\" is text"))).collect()
}

impl Order {
    /// Reads the JSON of the call. A refusal names no value.
    ///
    /// # Errors
    ///
    /// A sentence for a call that is no order.
    pub fn from_json(text: &str) -> Result<Order, String> {
        let value: Value = serde_json::from_str(text).map_err(|_| "the call is not JSON".to_string())?;
        let word = |name: &str| value.get(name).and_then(Value::as_str).ok_or_else(|| format!("the call needs \"{name}\""));
        let (site, id, holder) = (word("site")?, word("id")?, word("holder")?);
        if !host_ok(site) || !is_hex(id) || !is_hex(holder) {
            return Err("site is a host name, id and holder are 16 to 64 hexadecimal digits".to_string());
        }
        let what = Do::from_word(word("do")?).ok_or("do is setup or password")?;
        let version = value.get("version").and_then(Value::as_u64).ok_or("the call needs \"version\"")?;
        let issued = value.get("issued").and_then(Value::as_u64).ok_or("the call needs \"issued\"")?;
        let (values, secrets) = (pairs(value.get("values"), "values")?, pairs(value.get("secrets"), "secrets")?);
        if values.iter().chain(&secrets).map(|(name, text)| name.len() + text.len()).sum::<usize>() > MOST_BYTES {
            return Err(format!("the values and secrets are over {} KiB", MOST_BYTES / 1024));
        }
        Ok(Order { site: site.to_string(), version, id: id.to_string(), what, holder: holder.to_string(), issued, values, secrets })
    }

    /// The JSON of the call, as the proxy writes it.
    #[must_use]
    pub fn to_json(&self) -> String {
        json!({ "site": self.site, "version": self.version, "id": self.id, "do": self.what.word(), "holder": self.holder, "issued": self.issued, "values": object(&self.values), "secrets": object(&self.secrets) }).to_string()
    }

    /// Whether the step takes these names.
    ///
    /// # Errors
    ///
    /// A sentence with the name that it does not take.
    pub fn check(&self, setup: &Setup) -> Result<(), String> {
        let stranger = |given: &[(String, String)], known: &[String]| given.iter().find(|(name, _)| !known.contains(name)).map(|(name, _)| name.clone());
        match stranger(&self.values, &setup.values).or_else(|| stranger(&self.secrets, &setup.secrets)) {
            Some(name) => Err(format!("the setup of this version takes no {name:?}")),
            None => Ok(()),
        }
    }
}

fn object(pairs: &[(String, String)]) -> Value {
    Value::Object(pairs.iter().map(|(name, value)| (name.clone(), Value::String(value.clone()))).collect::<Map<_, _>>())
}

/// How an order stands, or how it ended: the same type in the runner, in the proxy, on the owner's computer and in its window. Between
/// programs it is one word ([`Stage::word`]).
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// It has not begun.
    Waits(For),
    Runs,
    /// This order did it.
    Done,
    /// The site was set up before, and nothing was changed.
    WasThere,
    /// Nothing more comes of it, and it did not happen.
    Refused(Why),
    /// Nobody can say whether it happened.
    NoAnswer(Silence),
    /// A word that this program does not know, from a newer one: never a good end.
    NotKnown,
}

/// What an order waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// The site is empty, and nobody has ordered its setup.
    Order,
    /// The records that somebody carries to the servers.
    Delivery,
    /// The version that takes it: it starts, or it is not there yet.
    Version,
    /// The runner of the server, which does not take calls now.
    Runner,
    /// The database that the owner connects.
    Database,
    /// The look at the site: its step cannot say now how the site stands (the database is off).
    Look,
    /// Another server, which is at it.
    OtherServer,
}

/// Why an order was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The step of the package said no.
    Step,
    /// The database holds something that is no site that works.
    Foreign,
    /// The runner refused the call.
    Call,
    /// It is over a day old.
    TooOld,
    /// It was sealed to another server, or cannot be read.
    Seal,
    /// The version has no setup step.
    NoStep,
}

/// What a silence leaves open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Silence {
    /// No server got the order.
    NotSent,
    /// The order was under way: it may have happened.
    MaybeDone,
}

/// Every stage but the one without a word of its own.
static STAGES: [Stage; 18] = [
    Stage::Waits(For::Order),
    Stage::Waits(For::Delivery),
    Stage::Waits(For::Version),
    Stage::Waits(For::Runner),
    Stage::Waits(For::Database),
    Stage::Waits(For::Look),
    Stage::Waits(For::OtherServer),
    Stage::Runs,
    Stage::Done,
    Stage::WasThere,
    Stage::Refused(Why::Step),
    Stage::Refused(Why::Foreign),
    Stage::Refused(Why::Call),
    Stage::Refused(Why::TooOld),
    Stage::Refused(Why::Seal),
    Stage::Refused(Why::NoStep),
    Stage::NoAnswer(Silence::NotSent),
    Stage::NoAnswer(Silence::MaybeDone),
];

impl Stage {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Stage::Waits(For::Order) => "waits-order",
            Stage::Waits(For::Delivery) => "waits-delivery",
            Stage::Waits(For::Version) => "waits-version",
            Stage::Waits(For::Runner) => "waits-runner",
            Stage::Waits(For::Database) => "waits-database",
            Stage::Waits(For::Look) => "waits-look",
            Stage::Waits(For::OtherServer) => "waits-other-server",
            Stage::Runs => "runs",
            Stage::Done => "done",
            Stage::WasThere => "was-there",
            Stage::Refused(Why::Step) => "refused-step",
            Stage::Refused(Why::Foreign) => "refused-foreign",
            Stage::Refused(Why::Call) => "refused-call",
            Stage::Refused(Why::TooOld) => "refused-too-old",
            Stage::Refused(Why::Seal) => "refused-seal",
            Stage::Refused(Why::NoStep) => "refused-no-step",
            Stage::NoAnswer(Silence::NotSent) => "no-answer-not-sent",
            Stage::NoAnswer(Silence::MaybeDone) => "no-answer-maybe-done",
            Stage::NotKnown => "not-known",
        }
    }

    /// The stage of a word; one that this program does not know is [`Stage::NotKnown`].
    pub fn from_word(word: &str) -> Stage {
        STAGES.iter().copied().find(|stage| stage.word() == word).unwrap_or(Stage::NotKnown)
    }

    /// Whether nothing more comes of the order. What is not known may still go on.
    #[must_use]
    pub fn is_over(self) -> bool {
        match self {
            Stage::Done | Stage::WasThere | Stage::Refused(_) | Stage::NoAnswer(_) => true,
            Stage::Waits(_) | Stage::Runs | Stage::NotKnown => false,
        }
    }
}

/// What the state of a version says about its setup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    /// The order it is about; empty for a check.
    pub id: String,
    pub said: String,
}

impl Default for Progress {
    fn default() -> Progress {
        Progress { stage: Stage::Waits(For::Order), id: String::new(), said: String::new() }
    }
}

impl Progress {
    #[must_use]
    pub fn view(&self) -> Value {
        json!({ "state": self.stage.word(), "id": self.id, "said": self.said })
    }
}

/// The setup of one version: the order that waits for its turn, and how the last one went.
#[derive(Debug, Default)]
pub struct Desk {
    order: Mutex<Option<Order>>,
    /// Whether the order came since the last look at the database.
    is_new: AtomicBool,
    progress: Mutex<Progress>,
    /// The order that was tried last beside an app that answers, and how often.
    beside: Mutex<(String, u32)>,
}

impl Desk {
    fn put(&self, order: Order, is_new: bool) {
        *self.order.lock().unwrap_or_else(PoisonError::into_inner) = Some(order);
        self.is_new.store(is_new, Ordering::SeqCst);
    }

    fn take(&self) -> Option<Order> {
        self.is_new.store(false, Ordering::SeqCst);
        self.order.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    #[must_use]
    pub fn has_new_order(&self) -> bool {
        self.is_new.load(Ordering::SeqCst)
    }

    /// The pause after a try of the order `id` that has to be made again: each one is a start of the engine beside the app.
    fn pause_beside(&self, id: &str) -> Duration {
        let mut beside = self.beside.lock().unwrap_or_else(PoisonError::into_inner);
        if beside.0 != id {
            *beside = (id.to_string(), 0);
        }
        beside.1 += 1;
        PAUSE * 2u32.pow((beside.1 - 1).min(MOST_DOUBLINGS))
    }

    #[must_use]
    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn say(&self, stage: Stage, id: &str, said: &str) {
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner) = Progress { stage, id: id.to_string(), said: said.to_string() };
    }

    /// Says how the order `id` ended, unless a newer one has the desk by now.
    fn say_the_end(&self, stage: Stage, id: &str, said: &str) {
        let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        if progress.id == id {
            (progress.stage, progress.said) = (stage, said.to_string());
        }
    }
}

/// What a process gets on its standard input, and the last sentence it says to the owner.
#[derive(Clone, Default)]
pub struct Talk {
    pub input: Vec<u8>,
    /// What the log must not show.
    pub hide: Vec<String>,
    said: Arc<Mutex<String>>,
}

impl Talk {
    fn new(value: &Value, hide: Vec<String>) -> Talk {
        Talk { input: format!("{value}\n").into_bytes(), hide, said: Arc::default() }
    }

    /// Looks at a line of the output, whose secrets are replaced already.
    pub fn hear(&self, line: &str) {
        if let Some(text) = line.strip_prefix(SAID) {
            let plain: String = text.chars().filter(|c| !c.is_control()).take(MOST_SAID).collect();
            *self.said.lock().unwrap_or_else(PoisonError::into_inner) = plain.trim().to_string();
        }
    }

    fn said(&self) -> String {
        self.said.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// The secrets of an order as a log could show them: as they are, and as JSON and as a URL write them.
fn hidden(secrets: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (_, value) in secrets {
        let json = Value::String(value.clone()).to_string();
        let url: String = value.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect();
        for form in [value.clone(), json.trim_matches('"').to_string(), url] {
            if !out.contains(&form) {
                out.push(form);
            }
        }
    }
    out
}

/// The words of the step. PHP is told to leave the arguments of a call out of what it says about an error: a password can be one of them.
fn words(command: &[String]) -> Vec<String> {
    let mut words = command.to_vec();
    if words.first().is_some_and(|word| word == "php") {
        words.splice(1..1, ["-d", "zend.exception_ignore_args=1", "-d", "display_errors=0"].map(str::to_string));
    }
    words
}

/// What the step answered with the code it ended with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    SetUp,
    Empty,
    Busy,
    Taken,
    /// Any other code: it did not do it.
    No,
    /// It was ended before it came to an end, or cannot say whether it did it.
    Silent,
}

impl Answer {
    fn of(code: Option<i32>) -> Answer {
        match code {
            Some(SET_UP) => Answer::SetUp,
            Some(EMPTY) => Answer::Empty,
            Some(BUSY) => Answer::Busy,
            Some(TAKEN) => Answer::Taken,
            Some(UNSURE) | None => Answer::Silent,
            Some(_) => Answer::No,
        }
    }
}

/// How a run of the step ended, and what it said.
struct Ended {
    answer: Answer,
    said: String,
}

/// What comes after a setup that ran.
enum Next {
    /// The site is set up: the app starts.
    Start,
    /// The order is kept, and the site is looked at again after a pause.
    Look,
    /// The order is over, and the site stays closed.
    Closed,
}

fn run(instance: &Arc<Instance>, setup: &Setup, name: &str, talk: &Talk, kill_after: Duration, beside_app: bool) -> Ended {
    // A step before the start has no process beside it; a new password has, and that one reads its database anew when it grew.
    let when = if beside_app { When::AfterStart } else { When::BeforeSwitch };
    let job = Job { name: name.to_string(), command: words(&setup.command), when, timeout_seconds: setup.timeout_seconds };
    let result = jobs::run_with(instance, &job, kill_after, &|| instance.is_stopping(), Some(talk));
    let said = talk.said();
    let said = match (said.is_empty(), result.ok()) {
        (false, _) => said,
        (true, true) => String::new(),
        (true, false) => format!("{} (azproxy logs has more)", result.note),
    };
    Ended { answer: Answer::of(if result.timed_out || result.skipped { None } else { result.code }), said }
}

impl Instance {
    /// Takes an order for this version.
    ///
    /// # Errors
    ///
    /// The status and a sentence: 409 for a version without a setup step or one that is not ready for the order.
    pub fn order(self: &Arc<Instance>, order: Order) -> Result<(), (u16, String)> {
        let setup = self.plan.run.setup.as_ref().ok_or_else(|| (409, format!("version {} of {} has no setup step", self.plan.version, self.plan.site)))?;
        order.check(setup).map_err(|why| (400, why))?;
        let progress = self.desk().progress();
        // The proxy says an order again when it did not hear the answer.
        if progress.id == order.id {
            match progress.stage {
                Stage::Runs | Stage::Done | Stage::WasThere | Stage::Refused(_) | Stage::NoAnswer(_) | Stage::NotKnown => return Ok(()),
                Stage::Waits(_) => {}
            }
        }
        match (order.what, self.state()) {
            (Do::Setup, State::Unset | State::Starting) => {
                self.desk().put(order, true);
                self.wake();
                // The app may have begun to answer between the two.
                if self.state() == State::Ready {
                    self.take_what_is_left();
                }
                Ok(())
            }
            (Do::Setup | Do::Password, State::Ready) => self.carry_out_beside(setup, order).map_err(|why| (500, why)),
            (_, state) => Err((409, format!("version {} of {} is {}", self.plan.version, self.plan.site, state.word()))),
        }
    }

    /// The app answers now. An order that came while it started is carried out beside it: none stays here with its secrets.
    pub(crate) fn take_what_is_left(self: &Arc<Instance>) {
        let Some(setup) = &self.plan.run.setup else { return };
        if let Some(order) = self.desk().take() {
            if let Err(why) = self.carry_out_beside(setup, order) {
                self.note(&why);
            }
        }
    }

    /// Carries an order out while the app answers: a new password, or a setup that this site or another server may have had already.
    fn carry_out_beside(self: &Arc<Instance>, setup: &Setup, order: Order) -> Result<(), String> {
        let id = order.id.clone();
        self.desk().say(Stage::Runs, &id, "");
        let (this, setup) = (Arc::clone(self), setup.clone());
        let begun = std::thread::Builder::new().name(format!("azrun-order-v{}", self.plan.version)).spawn(move || {
            let ended = this.carry_out(&setup, &order, true);
            let stage = this.stage_beside(order.what, ended.answer);
            if let Stage::Waits(_) = stage {
                // It is given again as soon as it is said.
                this.desk().say_the_end(Stage::Runs, &order.id, &ended.said);
                this.rest_beside(this.desk().pause_beside(&order.id));
            }
            this.desk().say_the_end(stage, &order.id, &ended.said);
        });
        begun.map(|_| ()).map_err(|error| {
            let why = format!("cannot start a thread: {error}");
            self.desk().say(Stage::Waits(For::Look), &id, &why);
            why
        })
    }

    /// What an answer means for a site that is there. What waits here is given again by the proxy.
    fn stage_beside(&self, what: Do, answer: Answer) -> Stage {
        match (what, answer) {
            (_, Answer::SetUp) => Stage::Done,
            (_, Answer::Silent) => self.stage_of_a_silence(),
            // The same order on another server: it may end without having done it.
            (_, Answer::Busy) => Stage::Waits(For::OtherServer),
            (Do::Setup, Answer::Taken) => Stage::WasThere,
            // Only the database knows whether this order made the site.
            (Do::Setup, Answer::Empty | Answer::No) => Stage::Waits(For::Look),
            (Do::Password, Answer::Empty | Answer::Taken | Answer::No) => Stage::Refused(Why::Step),
        }
    }

    /// The step was ended before it said anything. With the version that stops, the next one gets the same order: the step knows what it has done.
    fn stage_of_a_silence(&self) -> Stage {
        if self.is_stopping() {
            Stage::Waits(For::Version)
        } else {
            Stage::NoAnswer(Silence::MaybeDone)
        }
    }

    fn carry_out(self: &Arc<Instance>, setup: &Setup, order: &Order, beside_app: bool) -> Ended {
        let lease = setup.timeout_seconds + self.kill_after().as_secs() + LEASE_MARGIN;
        let value = json!({ "do": order.what.word(), "id": order.id, "holder": order.holder, "issued": order.issued, "lease_seconds": lease, "site": self.plan.host, "values": object(&order.values), "secrets": object(&order.secrets) });
        run(self, setup, order.what.word(), &Talk::new(&value, hidden(&order.secrets)), self.kill_after(), beside_app)
    }

    /// Holds the version back until its site is set up. Returns false when the version is to stop.
    pub(crate) fn wait_until_set_up(self: &Arc<Instance>) -> bool {
        let Some(setup) = self.plan.run.setup.clone() else { return true };
        let mut looks = 0;
        // A preview on folders of its own has a copy of the site: it is never set up by itself.
        let may_set_up = self.on_own_folders() != Some(true);
        loop {
            if self.is_stopping() {
                return false;
            }
            let look = run(self, &setup, "setup-check", &Talk::new(&json!({ "do": "check", "site": self.plan.host }), Vec::new()), self.kill_after(), false);
            let order = if may_set_up { self.desk().take() } else { None };
            match (look.answer, order) {
                (Answer::SetUp, None) => return true,
                (Answer::SetUp, Some(order)) => {
                    // Asked first: the same order on another server, or the same one a moment ago, has done it.
                    let ended = self.carry_out(&setup, &order, false);
                    self.desk().say(self.stage_beside(order.what, ended.answer), &order.id, &ended.said);
                    return true;
                }
                (Answer::Empty | Answer::Busy, Some(order)) => {
                    // Closed from here on: no job of the clock runs beside the setup.
                    self.close_until_set_up();
                    match self.set_up(&setup, order) {
                        Next::Start => return true,
                        Next::Look => looks = 0,
                        Next::Closed => {
                            looks = 0;
                            continue;
                        }
                    }
                }
                (Answer::Taken, Some(order)) => self.desk().say(Stage::Refused(Why::Foreign), &order.id, &look.said),
                // It cannot be said how the site stands: the order waits for the next look.
                (Answer::No | Answer::Silent, Some(order)) => {
                    self.desk().say(Stage::Waits(For::Look), &order.id, &look.said);
                    self.desk().put(order, false);
                }
                (answer, None) => {
                    let progress = self.desk().progress();
                    // How the last order ended stays to be read, and so does one that still runs beside the app that ended.
                    if progress.id.is_empty() || !(progress.stage.is_over() || progress.stage == Stage::Runs) {
                        let stage = match answer {
                            Answer::SetUp | Answer::Empty => Stage::Waits(For::Order),
                            Answer::Busy => Stage::Waits(For::OtherServer),
                            Answer::Taken => Stage::Refused(Why::Foreign),
                            Answer::No | Answer::Silent => Stage::Waits(For::Look),
                        };
                        self.desk().say(stage, "", &look.said);
                    }
                }
            }
            if self.rest_unset(Duration::from_secs(LOOKS[looks.min(LOOKS.len() - 1)])) {
                return false;
            }
            looks += 1;
        }
    }

    /// Runs the setup of an order.
    fn set_up(self: &Arc<Instance>, setup: &Setup, order: Order) -> Next {
        let mut turn = 1;
        loop {
            self.desk().say(Stage::Runs, &order.id, "");
            let ended = self.carry_out(setup, &order, false);
            let stage = match ended.answer {
                Answer::SetUp => {
                    self.desk().say(Stage::Done, &order.id, &ended.said);
                    return Next::Start;
                }
                // The other server may end without having done it, and what fills the database may be the site that it made: the order stays
                // here, and the next look says which.
                Answer::Busy | Answer::Taken => {
                    self.desk().say(Stage::Waits(For::OtherServer), &order.id, &ended.said);
                    self.desk().put(order, false);
                    return Next::Look;
                }
                Answer::Empty | Answer::No => Stage::Refused(Why::Step),
                Answer::Silent => self.stage_of_a_silence(),
            };
            if self.is_stopping() {
                self.desk().say(Stage::Waits(For::Version), &order.id, &ended.said);
                return Next::Closed;
            }
            if turn == TRIES {
                self.desk().say(stage, &order.id, &ended.said);
                return Next::Closed;
            }
            turn += 1;
            self.rest(PAUSE);
        }
    }

    /// Waits for `how_long`, or until the app no longer answers: a site that is closed does not wait for a pause.
    fn rest_beside(&self, how_long: Duration) {
        let until = Instant::now() + how_long;
        while Instant::now() < until && self.state() == State::Ready {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits for `how_long`, or until the version stops.
    fn rest(&self, how_long: Duration) {
        let until = Instant::now() + how_long;
        while Instant::now() < until && !self.is_stopping() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
#[path = "setup_test.rs"]
mod tests;
