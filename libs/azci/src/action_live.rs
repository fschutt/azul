//! The steps of a job while it runs: each one is read again with what the steps before it gave.
//!
//! The plan of a job is made before anything runs, so an `if` or a value that reads `steps.x.outputs.y` is open in it. [`Live`] hands the steps
//! out one after the other, with everything filled in that is known by then: the outputs, what a step wrote to `GITHUB_ENV`, whether a step
//! failed. An action from the marketplace is opened here: the steps of a composite action come in its place, a JavaScript action runs as one step
//! (`action_js.rs`), with its programs before and after the job.
//!
//! What a step reads and nobody knows here stops the step, and the name is said. Nothing is taken for empty.

use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    rc::Rc,
};

use azlin_secrets::Zeroizing;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;

use crate::{
    action_context::{self as ctx, Outcome, Past, Places},
    action_fetch::{Named, Shelf},
    action_files::{self as files, Said},
    action_js::{self, Call, Grant, Home},
    action_meta::{self as meta, Meta, Runs},
    ci_secrets,
    dircache::Listing,
    job_scripts::Scripts,
    end::{Cause, StepEnd},
    export::{self, Unknown},
    file_worker::Worker,
    expr::{self, Context, Tri, Value},
    github::Facts,
    job_run::{self, Act, Exec, Options, Place, Plan, Planned, StepReport},
    step_place,
    workflow::{self, Job, Step, What},
};

/// How deep actions may use actions: the limit of GitHub.
pub const DEEPEST: usize = 10;
/// The most steps of a job with all its actions opened.
const MOST_STEPS: usize = 2_000;
/// The most values that the steps of a job blank.
const MOST_MASKS: usize = 2_000;
/// A value shorter than this is not blanked: it would blank half of the log.
const LEAST_MASK: usize = 3;
const MOST_SUMMARY: usize = 4 << 20;
/// The names of the values that steps asked to blank, as the later steps carry them.
static MASK_NAME: &str = "AZCI_MASK_";
/// Where the programs of the guest are.
pub static GUEST_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// An action with its files at hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    /// `actions/labeler@v5 at 8558fd74291d`
    pub title: String,
    pub home: Home,
    pub meta: Meta,
}

/// Where the actions of the marketplace come from.
pub trait Actions {
    fn take(&self, action: &str, version: &str) -> Result<Prepared, String>;
}

impl Actions for Shelf<'_> {
    fn take(&self, action: &str, version: &str) -> Result<Prepared, String> {
        let named = Named::parse(action, version)?;
        let kept = self.fetch(&named)?;
        let meta = meta::read(&kept.meta_text()?, &named.path).map_err(|why| format!("{}: {why}", named.text()))?;
        let title = if named.is_pinned() { format!("{}@{}", named.action(), kept.short()) } else { format!("{} at {}", named.text(), kept.short()) };
        Ok(Prepared { title, home: Home::Kept(kept), meta })
    }
}

/// Fetches an action and every action that it uses, before the first step runs: a name that cannot be had ends the job there.
/// `chain` are the actions that lead to it.
pub fn prepare(from: &dyn Actions, action: &str, version: &str, into: &mut BTreeMap<String, Rc<Prepared>>, chain: &mut Vec<String>) -> Result<(), String> {
    let key = key_of(action, version);
    if chain.contains(&key) {
        return Err(format!("{key}, which is itself used by it: it would never end"));
    }
    if into.contains_key(&key) {
        return Ok(());
    }
    if chain.len() >= DEEPEST {
        return Err(format!("{key}: actions use actions more than {DEEPEST} deep"));
    }
    let made = Rc::new(from.take(action, version)?);
    into.insert(key.clone(), made.clone());
    let Runs::Steps(list) = &made.meta.runs else { return Ok(()) };
    chain.push(key.clone());
    for step in workflow::steps_of(list) {
        let What::Uses { action, version, .. } = &step.what else { continue };
        if !action.starts_with("./") && job_run::is_marketplace(action) {
            prepare(from, action, version, into, chain).map_err(|why| format!("{key} uses {why}"))?;
        }
    }
    chain.pop();
    Ok(())
}

fn key_of(action: &str, version: &str) -> String {
    format!("{action}@{version}")
}

/// The job, or a composite action that runs.
#[derive(Default)]
struct Frame {
    parent: usize,
    /// The ids of its steps.
    ids: Vec<String>,
    past: BTreeMap<String, Past>,
    inputs: Vec<(String, Value)>,
    /// The `env` of the step that uses it.
    env: Vec<(String, String)>,
    /// A step of it failed, and which.
    failed: Option<String>,
    /// azci left a step of it out: what it gives is not known.
    left: Option<Cause>,
    /// `continue-on-error` of the step that uses it.
    go_on: bool,
    /// The id of that step.
    id: Option<String>,
    /// `github.action_path` and the name of the action.
    path: String,
    title: String,
    outputs: Vec<(String, String)>,
    /// The place of its files among the actions of the job, and where they come from.
    files: Option<(usize, Home)>,
}

enum Item {
    /// A step of a frame. `planned` is there for a step of the plan.
    Step { step: Rc<Step>, frame: usize, raw: Option<usize>, number: Option<usize>, planned: Option<Planned> },
    /// The program of an action that runs before the job.
    Pre { prepared: Rc<Prepared>, step: Rc<Step>, key: String },
    /// The steps of a composite action are done.
    Close(usize),
}

struct Post {
    call: Call,
    condition: Option<String>,
    label: String,
    key: String,
}

/// Why the steps of the job stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hold {
    /// A step before this one failed: GitHub skips it too.
    Failure(String),
    /// Nothing after that step counts: it could not run, or the time of the job was over.
    Stuck(String),
}

impl Hold {
    pub fn end(&self) -> StepEnd {
        match self {
            Hold::Failure(_) => StepEnd::Held,
            Hold::Stuck(_) => StepEnd::NotReached,
        }
    }

    pub fn why(&self) -> &str {
        match self {
            Hold::Failure(why) | Hold::Stuck(why) => why,
        }
    }
}

/// Why a step cannot be made ready.
enum NotReady {
    /// A part of it reads what is not known here.
    Unknown { part: String, names: Vec<String> },
    /// A `hashFiles` in it has no answer. An empty text in its place would be a wrong one: `if: hashFiles('x') != ''` would leave the step out without a word.
    Fails(String),
    /// The same in its variables. They are worked out before it starts, so its own `continue-on-error` does not count, as on GitHub.
    FailsAhead(String),
    Other(String),
}

impl NotReady {
    /// `text` is what the part of the step says, and `names` are what it reads and nobody knows.
    fn of(part: String, text: &str, names: Vec<String>, context: &Context) -> NotReady {
        match expr::no_digest_in(text, context) {
            Some(why) => NotReady::Fails(format!("{part}: {why}")),
            None => NotReady::Unknown { part, names },
        }
    }
}

impl From<String> for NotReady {
    fn from(why: String) -> NotReady {
        NotReady::Other(why)
    }
}

/// The outputs of the job, for the jobs after it.
pub struct Outputs {
    pub known: Json,
    /// The names of those that hang on what is not known here: a job that reads one does not find an empty text.
    pub open: Vec<String>,
    pub notes: Vec<String>,
}

/// What the step that was handed out last is.
#[derive(Default)]
struct Now {
    frame: usize,
    id: Option<String>,
    go_on: bool,
    key: String,
    /// Registered when the step has run.
    post: Option<Post>,
    after: bool,
    limit_s: Option<u64>,
    hold: Option<Hold>,
}

pub struct Live<'a> {
    plan: &'a Plan,
    options: &'a Options,
    place: Place,
    /// Who unpacks an action, or why nobody does here.
    worker: Result<Worker, String>,
    facts: Facts,
    places: Places,
    base: Context,
    queue: VecDeque<Item>,
    frames: Vec<Frame>,
    /// The `env` of the job.
    job_env: Vec<(String, String)>,
    env_unknown: Vec<(String, Vec<String>)>,
    /// What the steps put into `GITHUB_ENV`.
    env: Vec<(String, String)>,
    prepared: BTreeMap<String, Rc<Prepared>>,
    /// Why an action could not be had, by its name.
    refused: BTreeMap<String, String>,
    states: BTreeMap<String, Vec<(String, String)>>,
    posts: Vec<Post>,
    /// The values that steps asked to blank.
    masks: Vec<Zeroizing<String>>,
    /// The secrets of the job, with their names.
    known: Vec<(String, Zeroizing<String>)>,
    /// The container of the job.
    image: Option<workflow::Image>,
    /// The highest number of a step so far, and the number of the last step of the plan that was handed out.
    last: usize,
    at: usize,
    opened: usize,
    now: Now,
    /// A step that had to run could not, or the time of the job is over: nothing after it counts.
    stuck: Option<String>,
    /// Why the container of the job is not known: the first program that would run says it, and none runs.
    no_container: Option<String>,
    pub unresolved: Vec<String>,
    /// The scripts of the checkout.
    scripts: Scripts,
    /// The line for scripts that were not read ([`Scripts::cut`]).
    unread: Option<String>,
    /// What the steps wrote to `GITHUB_STEP_SUMMARY`.
    pub summary: String,
}

impl<'a> Live<'a> {
    /// `actions` is `None` where no action of the marketplace is run.
    pub fn new(plan: &'a Plan, job: &'a Job, options: &'a Options, (place, worker): (Place, Result<Worker, String>), places: Places, work: &Path, actions: Option<&dyn Actions>) -> Live<'a> {
        let facts = options.facts.clone();
        let mut base = ctx::of_job(job, &facts, &places, &options.secret_names);
        for name in options.own_token.iter().flat_map(|_| ctx::TOKEN_NAMES) {
            base.set(name, expr::Value::Text(options.own_token.clone().unwrap_or_default()));
        }
        let needs: Vec<(String, Option<Json>)> = options.assume.iter().map(|(job, folder)| (job.clone(), ctx::report_beside(folder))).collect();
        ctx::put_needs(&mut base, &needs);
        let mut live = Live {
            plan,
            options,
            place,
            worker,
            facts,
            places,
            base,
            queue: VecDeque::new(),
            frames: vec![Frame::default()],
            job_env: plan.job_env.clone(),
            env_unknown: Vec::new(),
            env: Vec::new(),
            prepared: BTreeMap::new(),
            refused: BTreeMap::new(),
            states: BTreeMap::new(),
            posts: Vec::new(),
            masks: Vec::new(),
            known: Vec::new(),
            image: plan.image.clone(),
            last: plan.steps.iter().map(|step| step.number).max().unwrap_or(0),
            at: 0,
            opened: 0,
            now: Now::default(),
            stuck: None,
            no_container: None,
            unresolved: Vec::new(),
            scripts: Scripts::of(&plan.root),
            unread: plan.unread.clone(),
            summary: String::new(),
        };
        live.read_job_env(job);
        live.read_image();
        live.fill_queue(actions);
        if place == Place::Guest && files::folder_is_ours(work).is_ok() {
            // what cannot be written is missing for the action that reads it, which says so
            let _ = step_place::stream_below(work, ".azci-job/event.json", &mut live.payload().to_string().as_bytes(), 0o600);
            // `RUNNER_TEMP` is there before the first step
            let _ = std::fs::create_dir(work.join(".azci-job/temp"));
        }
        live
    }

    /// The `env` of the job that the plan left open.
    fn read_job_env(&mut self, job: &Job) {
        for (name, text) in &job.env_open {
            if self.job_env.iter().any(|(there, _)| there == name) {
                continue;
            }
            let mut context = self.base.clone();
            ctx::put_env(&mut context, &self.job_env, &self.env_unknown);
            match ctx::filled(text, &context) {
                Ok(value) => self.job_env.push((name.clone(), value)),
                Err(names) => {
                    self.unresolved.push(format!("unresolved: job {}, env of the job: {name} = {text}", job.id));
                    self.env_unknown.push((name.clone(), names));
                }
            }
        }
    }

    /// The container of the job with its variables, which can be secrets and outputs of other jobs. While one is not known, no
    /// program of the job runs.
    fn read_image(&mut self) {
        let Some(image) = self.image.take() else { return };
        let mut context = self.base.clone();
        ctx::put_env(&mut context, &self.job_env, &self.env_unknown);
        let filled = |text: &String| ctx::filled(text, &context).map_err(|names| ctx::missing_text("the container of the job", &names));
        match (filled(&image.name), image.flags.iter().map(filled).collect::<Result<Vec<_>, _>>()) {
            (Ok(name), Ok(flags)) => self.image = Some(workflow::Image { name, flags }),
            (Err(why), _) | (_, Err(why)) => {
                self.unresolved.push(format!("unresolved: {why}"));
                self.no_container = Some(why);
            }
        }
    }

    /// The container of the job, worked out.
    pub fn image(&self) -> Option<&workflow::Image> {
        self.image.as_ref()
    }

    fn fill_queue(&mut self, actions: Option<&dyn Actions>) {
        let mut inside = false;
        for planned in &self.plan.steps {
            // the plan lists the steps of a local action behind the step that uses it; they are opened again when it runs
            if planned.raw.is_none() && inside {
                // an action of the marketplace that a local one uses is fetched now like any other
                if let (Some(What::Uses { action, version, .. }), Some(from), true) = (planned.source.as_ref().map(|step| &step.what), actions, planned.act == Act::Foreign) {
                    if let Err(why) = prepare(from, action, version, &mut self.prepared, &mut Vec::new()) {
                        self.refused.insert(key_of(action, version), why);
                    }
                }
                continue;
            }
            // by the step and not by what is done with it: the steps of an action whose `if` is false stay behind it too
            inside = planned.source.as_ref().is_some_and(|step| matches!(&step.what, What::Uses { action, .. } if action.starts_with("./")));
            let Some(step) = planned.source.clone() else { continue };
            self.frames[0].ids.extend(step.id.clone());
            if let (What::Uses { action, version, .. }, Some(from), true) = (&step.what, actions, planned.act == Act::Foreign) {
                let key = key_of(action, version);
                match prepare(from, action, version, &mut self.prepared, &mut Vec::new()) {
                    Ok(()) => {
                        let prepared = self.prepared[&key].clone();
                        if matches!(&prepared.meta.runs, Runs::Script(script) if script.pre.is_some()) {
                            self.queue.push_back(Item::Pre { prepared, step: step.clone(), key: planned.number.to_string() });
                        }
                    }
                    Err(why) => {
                        self.refused.insert(key, why);
                    }
                }
            }
            self.queue.push_back(Item::Step { step, frame: 0, raw: planned.raw, number: Some(planned.number), planned: Some(planned.clone()) });
        }
        // the programs that run before the job go before every step
        let (pre, steps): (Vec<Item>, Vec<Item>) = std::mem::take(&mut self.queue).into_iter().partition(|item| matches!(item, Item::Pre { .. }));
        self.queue.extend(pre.into_iter().chain(steps));
    }

    /// How many steps there are, as far as it is known.
    pub fn count(&self) -> usize {
        self.plan.steps.len() + self.queue.iter().filter(|item| matches!(item, Item::Pre { .. })).count()
    }

    fn number(&mut self) -> usize {
        self.last += 1;
        self.last
    }

    /// The number of a step of an action. The plan has counted the steps of a local action behind the step that uses it, in the order in which
    /// they run; any other step gets a number behind all of the plan.
    fn number_in(&mut self, frame: usize) -> usize {
        let next = self.at + 1;
        let counted = matches!(self.frames[frame].files, Some((_, Home::Local(_)))) && self.plan.steps.iter().any(|planned| planned.number == next && planned.raw.is_none());
        if counted {
            next
        } else {
            self.number()
        }
    }

    /// What an expression in `frame` can read.
    fn context(&self, frame: usize) -> Context {
        let at = &self.frames[frame];
        let mut context = if frame == 0 { self.base.clone() } else { self.base.without("inputs").without("secrets") };
        if frame > 0 {
            for (name, value) in &at.inputs {
                context.set(&format!("inputs.{name}"), value.clone());
            }
            context.set_null_under("inputs");
            for (name, text) in [("github.action_path", &at.path), ("github.action", &at.title)] {
                context.set(name, Value::Text(text.clone()));
            }
            // the token of the job is an empty text for an action when the job has none; the step says so
            if context.get("github.token").is_unknown() {
                context.set("github.token", Value::Text(String::new()));
            }
        }
        ctx::put_steps(&mut context, &at.ids, &at.past);
        let unknown: &[(String, Vec<String>)] = &self.env_unknown;
        ctx::put_env(&mut context, self.env_of(frame).iter(), unknown);
        ctx::put_status(&mut context, at.failed.is_some());
        context
    }

    /// The variables of a step in `frame`, the later ones win: the job, what the steps gave, the steps that use the actions around it.
    fn env_of(&self, frame: usize) -> Vec<(String, String)> {
        let mut out = self.job_env.clone();
        out.extend(self.env.iter().cloned());
        let mut chain = Vec::new();
        let mut at = frame;
        while at > 0 {
            chain.push(at);
            at = self.frames[at].parent;
        }
        for at in chain.into_iter().rev() {
            out.extend(self.frames[at].env.iter().cloned());
        }
        out
    }

    /// The next step, ready to be done. `None` when the job is at its end.
    pub fn next(&mut self, work: &Path) -> Option<Planned> {
        loop {
            let Some(item) = self.queue.pop_front() else { return self.next_post(work) };
            match item {
                Item::Close(frame) => self.close(frame, work),
                Item::Pre { prepared, step, key } => return Some(self.pre(&prepared, &step, key, work)),
                Item::Step { step, frame, raw, number, planned } => {
                    let number = number.unwrap_or_else(|| self.number_in(frame));
                    self.at = if number <= self.plan.steps.len() { number } else { self.at };
                    return Some(self.step(&step, frame, raw, number, planned, work));
                }
            }
        }
    }

    /// The scripts of the checkout, as the steps of a guest start them: they work in a copy, and the checkout stays as it is.
    pub fn scripts(&self) -> &Scripts {
        &self.scripts
    }

    /// The line for scripts of the job that were not read.
    pub fn unread(&self) -> Option<String> {
        self.unread.clone().or_else(|| self.scripts.cut())
    }

    /// Why the step that was handed out last is not run, when a step before it failed or could not run.
    pub fn hold(&self) -> Option<Hold> {
        self.now.hold.clone()
    }

    /// Whether the steps of the job stopped: what it leaves behind is not whole.
    pub fn has_stopped(&self) -> bool {
        self.stuck.is_some() || self.frames[0].failed.is_some()
    }

    /// Whether all of these names are values of steps that azci left out: what reads them is left out with them.
    fn hangs_on_left_out(&self, frame: usize, names: &[String]) -> bool {
        let is_left = |name: &String| {
            let id = name.strip_prefix("steps.").and_then(|rest| rest.split('.').next());
            id.is_some_and(|id| self.frames[frame].past.iter().any(|(there, past)| there.eq_ignore_ascii_case(id) && past.left.is_some()))
        };
        !names.is_empty() && names.iter().all(is_left)
    }

    /// What is done with a step of which `part` reads `names`, which nobody knows here. The cause is never the one of the step that gives the value:
    /// a step that only reads what a release or a deploy says does something else, and nobody has seen it pass.
    fn not_known(&self, frame: usize, part: &str, names: &[String]) -> Act {
        let why = ctx::missing_text(part, names);
        if self.hangs_on_left_out(frame, names) {
            Act::LeftOut(Cause::NeedsLeftOut, format!("{why}: azci left out the step that gives it"))
        } else {
            Act::NoRun(why)
        }
    }

    pub fn limit(&self, limit_s: u64) -> u64 {
        self.now.limit_s.map_or(limit_s, |own| own.min(limit_s))
    }

    /// Whether a failure of a step of `frame` is let pass, by its own `continue-on-error` or by that of a step that uses its action.
    fn let_pass(&self, frame: usize, own: bool) -> bool {
        let mut at = frame;
        let mut go_on = own;
        while at > 0 {
            go_on |= self.frames[at].go_on;
            at = self.frames[at].parent;
        }
        go_on
    }

    fn step(&mut self, step: &Rc<Step>, frame: usize, raw: Option<usize>, number: usize, planned: Option<Planned>, work: &Path) -> Planned {
        let mut context = self.context(frame);
        context.set_folder(work, &self.worker);
        let key = planned.as_ref().map_or_else(|| format!("{}.{number}", self.frames[frame].title), |planned| planned.number.to_string());
        self.now = Now { frame, id: step.id.clone(), key, ..Now::default() };
        let label = label_of(step, number, &context);
        let mut out = Planned { number, label, raw, guess: false, act: Act::Skip(String::new()), source: Some(step.clone()) };
        // whether it runs
        let condition = field_text(&step.raw.step, "if").unwrap_or_default();
        let judged = Live::decided(&condition, step, &context);
        let failed = self.frames[frame].failed.clone();
        let stuck = self.stuck.clone();
        if let Some(hold) = stuck.map(Hold::Stuck).or(failed.filter(|_| !names_a_status(&condition)).map(Hold::Failure)) {
            // with --keep-going every step says what it says
            if !self.options.keep_going {
                out.act = Act::Skip(hold.why().to_string());
                self.now.hold = Some(hold);
                return out;
            }
        }
        if let Some(why) = expr::no_digest_in(&condition, &context).filter(|_| judged == Tri::Unknown) {
            out.act = Act::Fails(format!("its `if`: {why}"));
            return out;
        }
        match judged {
            Tri::False => {
                out.act = Act::Skip("its `if` is false".to_string());
                return out;
            }
            Tri::Unknown => match (self.plan.unknown, &planned) {
                (Unknown::Block, _) => {
                    out.act = self.not_known(frame, "its `if`", &expr::unknown_in_condition(&condition, &context));
                    return out;
                }
                (Unknown::Skip, Some(planned)) if !planned.guess => {}
                (Unknown::Skip, _) => {
                    out.guess = true;
                    out.act = Act::LeftOut(Cause::IfUnknown, "its `if` is not known (--unknown run runs it)".to_string());
                    return out;
                }
                (Unknown::Run, planned) => out.guess = planned.as_ref().map_or(true, |planned| planned.guess),
            },
            Tri::True => {}
        }
        if let Some(why) = &self.no_container {
            out.act = Act::NoRun(why.clone());
            return out;
        }
        // what it does, with everything filled in
        match self.read_step(step, frame, &context, number, work) {
            Ok(act) => {
                // an action that reads the payload finds less than on GitHub
                out.guess |= matches!(act, Act::Action(_)) && self.facts.lacks_payload();
                out.act = act;
            }
            Err(why) => {
                self.now.go_on |= step.continue_on_error;
                out.act = match why {
                    NotReady::Unknown { part, names } => self.not_known(frame, &part, &names),
                    NotReady::Fails(why) => Act::Fails(why),
                    NotReady::FailsAhead(why) => {
                        self.now.go_on = false;
                        Act::Fails(why)
                    }
                    NotReady::Other(why) => Act::NoRun(why),
                };
            }
        }
        out
    }

    /// The answer of an `if`, with what is known now. What the reader of the file knew and this run does not (the answer of a step cache) counts
    /// too.
    fn decided(condition: &str, step: &Step, context: &Context) -> Tri {
        match expr::condition(condition, context) {
            Tri::Unknown if !names_a_status(condition) => step.condition,
            known => known,
        }
    }

    /// Reads the step again with what is known now, and what azci does with it.
    fn read_step(&mut self, step: &Step, frame: usize, context: &Context, number: usize, work: &Path) -> Result<Act, NotReady> {
        let mut context = context.clone();
        let source = &step.raw.step;
        let strict = self.plan.unknown == Unknown::Block;
        self.now.go_on = match workflow_field(source, "continue-on-error") {
            Some(Yaml::String(text)) => expr::value_of(text, &context).truthy() == Tri::True,
            Some(value) => value.as_bool() == Some(true),
            None => false,
        };
        self.now.limit_s = match workflow_field(source, "timeout-minutes") {
            Some(Yaml::String(text)) => expr::value_of(text, &context).text().and_then(|text| text.trim().parse::<f64>().ok()),
            Some(value) => value.as_f64(),
            None => None,
        }
        .filter(|minutes| minutes.is_finite() && *minutes > 0.0)
        .map(|minutes| (minutes * 60.0).ceil() as u64);
        for name in ["continue-on-error", "timeout-minutes"] {
            if let Some(why) = field_text(source, name).filter(|text| text.contains("${{") && expr::value_of(text, &context).is_unknown()).and_then(|text| expr::no_digest_in(&text, &context)) {
                return Err(NotReady::Fails(format!("its {name}: {why}")));
            }
        }
        // the env of the step, which its other parts can read
        let mut own = Vec::new();
        let mut open = Vec::new();
        for (name, text) in meta::pairs(workflow_field(source, "env"), "its env")? {
            match ctx::filled(&text, &context) {
                Ok(value) => own.push((name, value)),
                Err(names) => match NotReady::of(format!("its variable {name}"), &text, names, &context) {
                    NotReady::Unknown { names, .. } if !strict => {
                        self.unresolved.push(format!("unresolved: step {number}: {name} = {text}"));
                        open.push((name, names));
                    }
                    NotReady::Fails(why) => return Err(NotReady::FailsAhead(why)),
                    why => return Err(why),
                },
            }
        }
        for (name, _) in &open {
            context.set(&format!("env.{name}"), Value::unknown());
        }
        for (name, value) in &own {
            context.set(&format!("env.{name}"), Value::Text(value.clone()));
        }
        let mut filled = step.clone();
        filled.env = own.iter().cloned().collect();
        filled.env_open = BTreeMap::new();
        let folder = field_text(source, "working-directory").or_else(|| step.raw.directory.clone());
        filled.working_directory = match folder {
            Some(text) => Some(ctx::filled(&text, &context).map_err(|names| NotReady::of("its working-directory".to_string(), &text, names, &context))?).filter(|folder| !folder.is_empty()),
            None => None,
        };
        let mut unknown_inputs: Vec<(String, Vec<String>)> = Vec::new();
        // why the key of a cache step is not known: it finds no cache, and the step does not fail
        let mut no_key: Option<String> = None;
        match &mut filled.what {
            What::Run { script, .. } => {
                let text = field_text(source, "run").unwrap_or_default();
                *script = match ctx::filled(&text, &context) {
                    Ok(text) => text,
                    Err(names) => match NotReady::of("its script".to_string(), &text, names, &context) {
                        NotReady::Unknown { names, .. } if !strict => {
                            self.unresolved.extend(names.iter().map(|name| format!("unresolved: step {number}: script = ${{{{ {name} }}}}")));
                            expr::fill(&text, &context)
                        }
                        why => return Err(why),
                    },
                };
            }
            What::Uses { action, with, .. } => {
                let of_cache = |name: &str| (*action == "actions/cache" || action.starts_with("actions/cache/")) && matches!(name, "key" | "restore-keys");
                with.clear();
                for (name, text) in meta::pairs(workflow_field(source, "with"), "its with")? {
                    let value = match ctx::filled(&text, &context) {
                        Ok(value) => value,
                        Err(names) => {
                            if let Some(why) = expr::no_digest_in(&text, &context) {
                                if !of_cache(&name) {
                                    return Err(NotReady::Fails(format!("its input {name}: {why}")));
                                }
                                no_key.get_or_insert(why);
                            }
                            unknown_inputs.push((name.clone(), names));
                            expr::fill(&text, &context)
                        }
                    };
                    with.insert(name, value);
                }
            }
            What::Nothing => {}
        }
        // a secret in an input of an action that azci does itself (the token of a checkout) is not used
        let changed;
        let scripts = match self.place {
            Place::Guest => &self.scripts,
            // the steps run in the checkout itself: the step before this one may have written the script
            Place::Native => {
                changed = Scripts::of(&self.plan.root);
                &changed
            }
        };
        let listing = Listing::new(work);
        let listing = match context.digests() {
            Some(digests) => listing.knowing(digests.clone()),
            None => listing.read_by(&self.worker),
        };
        let act = job_run::act_of(&filled, scripts, &listing, number)?;
        let cut = scripts.cut();
        self.unread = self.unread.take().or(cut);
        match act {
            // the text has the reason when the key is one `hashFiles`, and not when it is in a longer expression
            Act::Own(text, outputs) => match no_key.filter(|why| !text.contains(why.as_str())) {
                Some(why) => Ok(Act::Own(format!("{text}; {why}"), outputs)),
                None => Ok(Act::Own(text, outputs)),
            },
            Act::Cache { .. } => {
                if let Some(why) = no_key {
                    crate::dircache::say_no_digest(&format!("step {number}: a restore key of the cache is left out"), &why);
                }
                Ok(act)
            }
            // a step that writes to GitHub gets what every script gets
            Act::Asks(run, cause, why, gh) => match *run {
                Act::Run { script, interpreter, env, dir, .. } => {
                    let run = self.script_of(frame, script, interpreter, env, dir, strict)?;
                    Ok(Act::Asks(Box::new(run), cause, why, gh))
                }
                other => Ok(Act::Asks(Box::new(other), cause, why, gh)),
            },
            Act::Run { script, interpreter, env, dir, .. } => Ok(self.script_of(frame, script, interpreter, env, dir, strict)?),
            Act::Foreign => {
                if let Some((name, names)) = unknown_inputs.into_iter().next() {
                    return Err(NotReady::Unknown { part: format!("its input {name}"), names });
                }
                self.open(&filled, own, frame, &context, number, work)
            }
            Act::Opens(_) => {
                if let Some((name, names)) = unknown_inputs.into_iter().next().filter(|_| strict) {
                    return Err(NotReady::Unknown { part: format!("its input {name}"), names });
                }
                self.open(&filled, own, frame, &context, number, work)
            }
            other => Ok(other),
        }
    }

    /// A script as it runs: with the variables of a runner, what the steps before wrote to `GITHUB_ENV`, and the secrets that are pasted into its text.
    fn script_of(&self, frame: usize, script: String, interpreter: String, env: Vec<(String, String)>, dir: Option<String>, strict: bool) -> Result<Act, String> {
                if let Some((name, names)) = self.env_unknown.first().filter(|_| strict) {
                    return Err(ctx::missing_text(&format!("the variable {name} of the job"), names));
                }
                let mut all = self.shell_env(frame);
                all.extend(env);
                let (script, secrets) = ctx::pasted(&script, &interpreter).unwrap_or((script, Vec::new()));
                all.extend(secrets);
                Ok(Act::Run { script, interpreter, env: all, dir, keep_going: self.let_pass(frame, self.now.go_on) })
    }

    /// The variables that a script of `frame` finds besides those of the job, which its wrapper sets.
    fn shell_env(&self, frame: usize) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if self.place == Place::Guest {
            out.extend(self.run_env(frame).into_iter().filter(|(name, _)| !matches!(name.as_str(), "GITHUB_OUTPUT" | "GITHUB_ENV" | "GITHUB_PATH" | "GITHUB_STATE" | "PATH" | "RUNNER_OS" | "RUNNER_ARCH")));
        }
        // the first ones are those of the plan, which the wrapper of the script sets
        out.extend(self.env_of(frame).into_iter().skip(self.plan.job_env.len()));
        // a name that a shell cannot export is for JavaScript actions only
        out.retain(|(name, _)| export::env_name(name).is_ok());
        out
    }

    /// The variables of a runner, for a step in the guest.
    fn run_env(&self, frame: usize) -> Vec<(String, String)> {
        let pair = |name: &str, value: String| (name.to_string(), value);
        let mut out = vec![pair("CI", "true".to_string()), pair("GITHUB_ACTIONS", "true".to_string())];
        out.extend(self.facts.variables());
        let text = |name: &str| self.base.get(name).text().unwrap_or_default();
        for name in ["workspace", "job", "workflow", "event_name", "event_path"] {
            out.push((format!("GITHUB_{}", name.to_ascii_uppercase()), text(&format!("github.{name}"))));
        }
        for name in ["os", "arch", "name", "environment", "temp", "tool_cache"] {
            out.push((format!("RUNNER_{}", name.to_ascii_uppercase()), text(&format!("runner.{name}"))));
        }
        for (name, file) in [("GITHUB_OUTPUT", files::OUTPUT), ("GITHUB_ENV", files::ENV), ("GITHUB_PATH", files::PATH), ("GITHUB_STATE", files::STATE), ("GITHUB_STEP_SUMMARY", files::SUMMARY)] {
            out.push(pair(name, self.places.below(file)));
        }
        if frame > 0 {
            out.push(pair("GITHUB_ACTION_PATH", self.frames[frame].path.clone()));
        }
        // gh sends nobody a count of its calls
        if self.options.tools.iter().any(|tool| tool == "gh") {
            out.push(pair("GH_TELEMETRY", "false".to_string()));
        }
        // tools find what an action or a step put into the home folder (`~/.npmrc`)
        out.push(pair("HOME", self.places.home()));
        out.push(pair("PATH", GUEST_PATH.to_string()));
        out.retain(|(_, value)| !value.is_empty());
        out
    }

    /// Opens the action that the step uses: a JavaScript action is one step, the steps of a composite action go in front of the queue.
    fn open(&mut self, step: &Step, own: Vec<(String, String)>, frame: usize, context: &Context, number: usize, work: &Path) -> Result<Act, NotReady> {
        let What::Uses { action, version, with } = &step.what else { return Err("it uses no action".to_string().into()) };
        let depth = self.depth(frame);
        if depth >= DEEPEST {
            return Err(format!("{action}: actions use actions more than {DEEPEST} deep").into());
        }
        let prepared = if action.starts_with("./") {
            Rc::new(self.local(action, work)?)
        } else {
            let key = key_of(action, version);
            if let Some(why) = self.refused.get(&key) {
                return Err(why.clone().into());
            }
            self.prepared.get(&key).cloned().ok_or_else(|| format!("the action {key} is not run here"))?
        };
        let mut notes = Vec::new();
        if self.facts.lacks_payload() && matches!(prepared.meta.runs, Runs::Script(_)) {
            notes.push(format!("the payload of the event {} is not known here", self.facts.event_name()));
        }
        let inputs = self.inputs_of(&prepared, with, context, &mut notes)?;
        match &prepared.meta.runs {
            Runs::Docker(image) => Err(format!("{}: unsupported: docker (it runs the image {image})", prepared.title).into()),
            // the runner of GitHub leaves it out for an action of the repository itself
            Runs::Script(script) if frame > 0 && script.pre.is_some() && !action.starts_with("./") => {
                Err(format!("{}: its program {} has to run before the job, and azci does not do that for an action inside of another one", prepared.title, script.pre.as_deref().unwrap_or("")).into())
            }
            Runs::Script(script) => {
                let mut env = self.action_env(&prepared, frame, &own, &inputs);
                env.extend(self.states.get(&self.now.key).into_iter().flatten().map(|(name, value)| (format!("STATE_{name}"), value.clone())));
                let hosts = self.hosts_for(&env);
                let call = Call { title: prepared.title.clone(), home: prepared.home.clone(), main: script.main.clone(), env, notes, hosts };
                if let Some(program) = &script.post {
                    let call = Call { main: program.clone(), notes: Vec::new(), ..call.clone() };
                    let label = if step.name.is_empty() { action.clone() } else { step.name.clone() };
                    self.now.post = Some(Post { call, condition: script.post_if.clone(), label: format!("Post {label}"), key: self.now.key.clone() });
                }
                Ok(Act::Action(Box::new(call)))
            }
            Runs::Steps(list) => {
                let steps = workflow::steps_of(list);
                self.opened += steps.len();
                if self.opened > MOST_STEPS {
                    return Err(format!("{}: the job has more than {MOST_STEPS} steps with its actions opened", prepared.title).into());
                }
                let relative = action_js::unpack(&self.worker, work, &prepared.home, number)?;
                let inside = match &prepared.home {
                    Home::Kept(kept) if !kept.named.path.is_empty() => format!("{relative}/{}", kept.named.path),
                    _ => relative,
                };
                let at = self.frames.len();
                self.frames.push(Frame {
                    parent: frame,
                    ids: steps.iter().filter_map(|step| step.id.clone()).collect(),
                    inputs: inputs.into_iter().map(|(name, value)| (name, Value::Text(value))).collect(),
                    env: own,
                    go_on: self.now.go_on,
                    id: step.id.clone(),
                    path: self.places.below(&inside),
                    title: prepared.title.clone(),
                    outputs: prepared.meta.outputs.clone(),
                    files: Some((number, prepared.home.clone())),
                    ..Frame::default()
                });
                self.queue.push_front(Item::Close(at));
                for step in steps.into_iter().rev() {
                    self.queue.push_front(Item::Step { step: Rc::new(step), frame: at, raw: None, number: None, planned: None });
                }
                let more = notes.iter().map(|note| format!("; {note}")).collect::<String>();
                Ok(Act::Opens(format!("{}{more}", prepared.title)))
            }
        }
    }

    fn depth(&self, frame: usize) -> usize {
        let (mut at, mut depth) = (frame, 0);
        while at > 0 {
            at = self.frames[at].parent;
            depth += 1;
        }
        depth
    }

    /// An action of the repository itself, as it stands in the folder of the job now: a step before may have brought it.
    fn local(&self, action: &str, work: &Path) -> Result<Prepared, String> {
        let relative = action.trim_start_matches("./").trim_end_matches('/');
        if !job_run::plain_relative(relative) {
            return Err(format!("{action}: a local action is a folder below the one of the job"));
        }
        for name in ["action.yml", "action.yaml"] {
            let file = format!("{relative}/{name}");
            if let Some(open) = crate::step_read::file_if_there(work, &file).map_err(|why| format!("{action}: {why}"))? {
                let text = open.text(crate::action_fetch::LARGEST_META)?;
                let meta = meta::read(&text, relative).map_err(|why| format!("{action}: {why}"))?;
                return Ok(Prepared { title: action.to_string(), home: Home::Local(relative.to_string()), meta });
            }
        }
        Err(format!("{action}: there is no action.yml in the checkout"))
    }

    /// The inputs of an action: what the step gives, else the default. The token of the job is empty when the job has none, with a note.
    fn inputs_of(&self, prepared: &Prepared, with: &BTreeMap<String, String>, context: &Context, notes: &mut Vec<String>) -> Result<Vec<(String, String)>, NotReady> {
        let mut defaults = context.clone();
        let no_token = context.get("github.token").is_unknown() || context.get("github.token") == Value::Text(String::new());
        if no_token {
            defaults.set("github.token", Value::Text(String::new()));
        }
        let mut out = Vec::new();
        for (name, input) in &prepared.meta.inputs {
            let given = with.iter().find(|(there, _)| there.eq_ignore_ascii_case(name)).map(|(_, value)| value.clone());
            let value = match (given, &input.default) {
                (Some(value), _) => value,
                (None, Some(text)) => {
                    if no_token && expr::references_in(text).iter().any(|name| name.eq_ignore_ascii_case("github.token")) {
                        notes.push(format!("the job has no token: the input {name} is empty"));
                    }
                    let part = format!("{}: the default of its input {name}", prepared.title);
                    ctx::filled(text, &defaults).map_err(|names| match expr::no_digest_in(text, &defaults) {
                        Some(why) => NotReady::Fails(format!("{part}: {why}")),
                        None => NotReady::Other(ctx::missing_text(&part, &names)),
                    })?
                }
                (None, None) if input.required => {
                    notes.push(format!("the required input {name} is not given"));
                    String::new()
                }
                (None, None) => String::new(),
            };
            out.push((name.clone(), value));
        }
        let unexpected = prepared.meta.unexpected(with);
        if !unexpected.is_empty() {
            notes.push(format!("the action has no input {}", unexpected.join(", ")));
        }
        for name in unexpected {
            out.push((name.to_string(), with[name].clone()));
        }
        Ok(out)
    }

    /// The whole environment of a JavaScript action.
    fn action_env(&self, prepared: &Prepared, frame: usize, own: &[(String, String)], inputs: &[(String, String)]) -> Vec<(String, String)> {
        let mut all: BTreeMap<String, String> = BTreeMap::new();
        all.extend(self.env_of(frame));
        all.extend(own.iter().cloned());
        // the variables of the runner win, as on GitHub; HOME and PATH are the ones of a step before
        for (name, value) in self.run_env(0) {
            if !(matches!(name.as_str(), "HOME" | "PATH") && all.contains_key(&name)) {
                all.insert(name, value);
            }
        }
        all.insert("HOME".to_string(), all.get("HOME").cloned().unwrap_or_else(|| self.places.home()));
        all.insert("GITHUB_ACTION".to_string(), format!("azci{}", self.now.key.replace(|c: char| !c.is_ascii_alphanumeric(), "_")));
        if let Home::Kept(kept) = &prepared.home {
            all.insert("GITHUB_ACTION_REPOSITORY".to_string(), kept.named.repository.clone());
            all.insert("GITHUB_ACTION_REF".to_string(), kept.named.reference.clone());
        }
        all.extend(inputs.iter().map(|(name, value)| (meta::variable_of(name), value.clone())));
        all.into_iter().collect()
    }

    /// The hosts an action may reach: the API of the server, when the step hands it the token of the job.
    fn hosts_for(&self, env: &[(String, String)]) -> Vec<String> {
        let token = expr::secret_mark(ctx::TOKEN);
        if env.iter().any(|(_, value)| value.contains(&token)) {
            action_js::api_hosts(self.facts.field("api_url"))
        } else {
            Vec::new()
        }
    }

    fn pre(&mut self, prepared: &Rc<Prepared>, step: &Rc<Step>, key: String, work: &Path) -> Planned {
        let number = self.number();
        let mut context = self.context(0);
        context.set_folder(work, &self.worker);
        let label = format!("Pre {}", label_of(step, number, &context));
        self.now = Now { key: key.clone(), after: true, ..Now::default() };
        let mut out = Planned { number, label, raw: None, guess: false, act: Act::Skip(String::new()), source: None };
        let Runs::Script(script) = &prepared.meta.runs else { return out };
        let Some(program) = &script.pre else { return out };
        let condition = script.pre_if.as_deref().unwrap_or("always()");
        out.act = match (expr::condition(condition, &context), &self.no_container) {
            (Tri::False, _) => Act::Skip("its `pre-if` is false".to_string()),
            (Tri::Unknown, _) => condition_not_known("its `pre-if`", condition, &context),
            (Tri::True, Some(why)) => Act::NoRun(why.clone()),
            (Tri::True, None) => {
                let with: Result<BTreeMap<String, String>, NotReady> = meta::pairs(workflow_field(&step.raw.step, "with"), "its with").map_err(NotReady::Other).and_then(|pairs| {
                    pairs.into_iter().map(|(name, text)| ctx::filled(&text, &context).map(|value| (name.clone(), value)).map_err(|names| NotReady::of(format!("its input {name}"), &text, names, &context))).collect()
                });
                let mut notes = Vec::new();
                match with.and_then(|with| self.inputs_of(prepared, &with, &context, &mut notes)) {
                    Ok(inputs) => {
                        let env = self.action_env(prepared, 0, &[], &inputs);
                        let hosts = self.hosts_for(&env);
                                        Act::Action(Box::new(Call { title: prepared.title.clone(), home: prepared.home.clone(), main: program.clone(), env, notes, hosts }))
                    }
                    Err(NotReady::Fails(why) | NotReady::FailsAhead(why)) => Act::Fails(why),
                    Err(NotReady::Other(why)) => Act::NoRun(why),
                    Err(NotReady::Unknown { part, names }) => Act::NoRun(ctx::missing_text(&part, &names)),
                }
            }
        };
        out
    }

    /// After the last step: the programs that actions run after the job, the last action first.
    fn next_post(&mut self, work: &Path) -> Option<Planned> {
        let post = self.posts.pop()?;
        let number = self.number();
        self.now = Now { key: post.key.clone(), after: true, ..Now::default() };
        let mut out = Planned { number, label: post.label, raw: None, guess: false, act: Act::Skip(String::new()), source: None };
        if let Some(why) = self.stuck.clone().filter(|_| !self.options.keep_going) {
            out.act = Act::Skip(why.clone());
            self.now.hold = Some(Hold::Stuck(why));
            return Some(out);
        }
        let condition = post.condition.as_deref().unwrap_or("always()");
        let mut context = self.context(0);
        context.set_folder(work, &self.worker);
        out.act = match expr::condition(condition, &context) {
            Tri::False => Act::Skip("its `post-if` is false".to_string()),
            Tri::Unknown => condition_not_known("its `post-if`", condition, &context),
            Tri::True => {
                let mut call = post.call;
                // what the steps since then put into GITHUB_ENV, and what the action noted for itself
                for (name, value) in &self.env {
                    if !name.starts_with("INPUT_") {
                        put(&mut call.env, name, value);
                    }
                }
                for (name, value) in self.states.get(&post.key).into_iter().flatten() {
                    put(&mut call.env, &format!("STATE_{name}"), value);
                }
                Act::Action(Box::new(call))
            }
        };
        Some(out)
    }

    /// The end of a composite action: its outputs, and what its steps came to.
    fn close(&mut self, frame: usize, work: &Path) {
        let mut context = self.context(frame);
        context.set_folder(work, &self.worker);
        let mut complete = true;
        let mut outputs = Vec::new();
        for (name, text) in &self.frames[frame].outputs {
            match ctx::filled(text, &context) {
                Ok(value) => outputs.push((name.clone(), value)),
                Err(_) => {
                    complete = false;
                    if let Some(why) = expr::no_digest_in(text, &context) {
                        crate::dircache::say_no_digest(&format!("the output {name} of an action is not known"), &why);
                    }
                }
            }
        }
        let at = &self.frames[frame];
        let (parent, failed, left, go_on, id) = (at.parent, at.failed.clone(), at.left, at.go_on, at.id.clone());
        if let Some((number, home)) = at.files.clone() {
            action_js::pack_away(work, &home, number);
        }
        let outcome = match (&failed, left) {
            (Some(_), _) => Some(Outcome::Failure),
            (None, Some(_)) => None,
            (None, None) => Some(Outcome::Success),
        };
        let conclusion = if go_on { Some(Outcome::Success) } else { outcome };
        if let Some(id) = id {
            self.frames[parent].past.insert(id, Past { outputs, complete, outcome, conclusion, left });
        }
        if let Some(cause) = left {
            self.frames[parent].left.get_or_insert(cause);
        }
        if let (Some(why), false) = (failed, go_on) {
            self.frames[parent].failed.get_or_insert(why);
        }
    }

    /// The texts that nobody may see, each with its name, the longest first: a value that holds another one is taken whole.
    fn hidden_texts(&self) -> Vec<(String, &str)> {
        let secrets = self.known.iter().map(|(name, value)| (name.clone(), value.as_str()));
        let masks = self.masks.iter().enumerate().map(|(at, mask)| (format!("{MASK_NAME}{at}"), mask.as_str()));
        let mut out: Vec<(String, &str)> = secrets.chain(masks).filter(|(_, text)| text.len() >= LEAST_MASK).collect();
        out.sort_by_key(|(_, text)| std::cmp::Reverse(text.len()));
        out
    }

    /// The text with every such value replaced, in one walk: what is put in is not searched again.
    fn replaced(&self, text: &str, by: impl Fn(&str) -> String) -> String {
        let hidden = self.hidden_texts();
        let mut starts = [false; 256];
        hidden.iter().for_each(|(_, value)| starts[usize::from(value.as_bytes()[0])] = true);
        let (mut out, mut from, mut at) = (String::new(), 0, 0);
        let bytes = text.as_bytes();
        while at < bytes.len() {
            match hidden.iter().find(|(_, value)| starts[usize::from(bytes[at])] && bytes[at..].starts_with(value.as_bytes())) {
                Some((name, value)) => {
                    out.push_str(&text[from..at]);
                    out.push_str(&by(name));
                    at += value.len();
                    from = at;
                }
                None => at += 1,
            }
        }
        out.push_str(&text[from..]);
        out
    }

    /// What the guest of the step gets besides the folder of the job and the secrets that its variables name.
    pub fn grant(&self, planned: &Planned) -> Grant {
        let env = match &planned.act {
            Act::Run { env, .. } => env,
            Act::Action(call) => &call.env,
            _ => return Grant::default(),
        };
        let named = ci_secrets::marked_in(self.job_env.iter().chain(env).map(|(_, value)| value.as_str()));
        // every value is blanked in the log of the step; one that the step does not name does not enter its guest
        let mut values = Vec::new();
        let mut blank = Vec::new();
        for (at, value) in self.masks.iter().enumerate() {
            let name = format!("{MASK_NAME}{at}");
            if named.contains(&name) {
                values.push((name, value.clone()));
            } else {
                blank.push(value.clone());
            }
        }
        let hosts = match &planned.act {
            Act::Action(call) => call.hosts.clone(),
            _ => Vec::new(),
        };
        Grant { values, blank, hosts, step: Some((planned.number, planned.label.clone(), matches!(planned.act, Act::Action(_)))) }
    }

    /// Puts the secrets of the job and the values that were asked to be blank out of a text, each by its name: from then on they are carried
    /// like a secret, in no file and only to the step that names what holds them.
    fn unmasked(&self, text: &str) -> String {
        self.replaced(text, expr::secret_mark)
    }

    /// Whether there was room for it.
    fn add_mask(&mut self, value: &str) -> bool {
        let value = value.trim_end_matches(['\r', '\n']);
        // the relay has blanked the command itself
        if value.len() < LEAST_MASK || value.bytes().all(|b| b == b'*') || self.masks.iter().any(|there| there.as_str() == value) {
            return true;
        }
        if self.masks.len() >= MOST_MASKS {
            return false;
        }
        self.masks.push(Zeroizing::new(value.to_string()));
        true
    }

    /// Reads what the step left behind and judges how it came out. A step that wrote what is not understood failed.
    pub fn done(&mut self, planned: &Planned, report: &mut StepReport, exec: &dyn Exec) {
        let work = exec.work();
        let now = std::mem::take(&mut self.now);
        let mut past = Past { outputs: Vec::new(), complete: true, outcome: None, conclusion: None, left: None };
        if report.end.has_run() {
            self.known = exec.known();
            let log = matches!(planned.act, Act::Run { .. }).then(|| exec.log_of_last()).flatten();
            let mut said = log.map(|log| files::commands_in(&log)).unwrap_or_default();
            said.extend(exec.blanked().into_iter().map(Said::Mask));
            match self.gather(&work, said, &now) {
                Ok(outputs) => past.outputs = outputs,
                Err(why) => {
                    if report.end == StepEnd::Passed {
                        (report.end, report.reason) = (StepEnd::Failed, why);
                    } else {
                        report.reason.push_str(&format!("; {why}"));
                    }
                }
            }
            if let Some(post) = now.post {
                self.posts.push(post);
            }
        } else if now.hold.is_none() {
            match (&planned.act, report.end, report.outputs.take()) {
                // what it is follows from its own steps
                (Act::Opens(_), StepEnd::Provided, _) => return,
                (_, _, Some(outputs)) => past.outputs = outputs,
                // what the workflow leaves out gives empty texts
                (_, StepEnd::Skipped, None) => {}
                (Act::Checkout { .. }, _, None) => {
                    past.outputs = [("commit", "sha"), ("ref", "ref")].iter().filter_map(|(name, field)| Some((name.to_string(), self.facts.field(field)?.to_string()))).collect();
                    past.complete = past.outputs.len() == 2;
                }
                _ => past.complete = false,
            }
        }
        // what a program said of its failure can hold what nobody may see
        report.reason = self.hidden(&report.reason);
        report.tail.iter_mut().for_each(|line| *line = self.hidden(line));
        let (end, named) = (report.end, format!("step {}", report.number));
        past.outcome = end.outcome();
        past.conclusion = past.outcome;
        if end.is_failure() {
            // a step without a result did not fail as a step may
            if now.go_on && end.may_be_let_pass() {
                past.conclusion = Some(Outcome::Success);
            } else {
                self.frames[now.frame].failed.get_or_insert(format!("{named} failed"));
            }
            if end.may_be_let_pass() && self.let_pass(now.frame, now.go_on) {
                report.end = StepEnd::LetPass;
            }
        }
        match end {
            StepEnd::LeftOut(cause) => {
                past.left = Some(cause);
                self.frames[now.frame].left.get_or_insert(cause);
            }
            StepEnd::CouldNotRun => {
                if !now.go_on {
                    self.stuck.get_or_insert(format!("{named} could not run"));
                }
            }
            StepEnd::JobTimedOut => {
                self.stuck.get_or_insert(format!("the time of the job was over at {named}"));
            }
            StepEnd::Passed
            | StepEnd::Failed
            | StepEnd::LetPass
            | StepEnd::NoResult
            | StepEnd::TimedOut
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit
            | StepEnd::Cancelled
            | StepEnd::Assumed
            | StepEnd::Provided
            | StepEnd::Collected
            | StepEnd::Skipped
            | StepEnd::Held
            | StepEnd::NotReached => {}
        }
        if let Some(id) = now.id {
            self.frames[now.frame].past.insert(id, past);
        }
    }

    fn gather(&mut self, work: &Path, said: Vec<Said>, now: &Now) -> Result<Vec<(String, String)>, String> {
        let mut wrong: Vec<String> = Vec::new();
        let mut take = |file: &str| files::take(work, file).unwrap_or_else(|why| {
            wrong.push(why);
            String::new()
        });
        let (masks, output, env, state, summary) = (take(files::MASKS), take(files::OUTPUT), take(files::ENV), take(files::STATE), take(files::SUMMARY));
        let mut fits = true;
        for line in masks.lines() {
            if let Ok(value) = serde_json::from_str::<String>(line) {
                value.lines().for_each(|line| fits &= self.add_mask(line));
            }
        }
        for each in &said {
            if let Said::Mask(value) = each {
                value.lines().for_each(|line| fits &= self.add_mask(line));
            }
        }
        if !fits {
            wrong.push(format!("the job asked to blank more than {MOST_MASKS} values"));
        }
        let mut read = |text: &str, variable: &str| files::pairs(text).unwrap_or_else(|why| {
            wrong.push(format!("what it wrote to {variable} is not understood: {why}"));
            Vec::new()
        });
        let (mut outputs, variables, mut states) = (read(&output, "GITHUB_OUTPUT"), read(&env, "GITHUB_ENV"), read(&state, "GITHUB_STATE"));
        for each in said {
            match each {
                Said::Output(name, value) => outputs.push((name, value)),
                Said::State(name, value) => states.push((name, value)),
                Said::Refused(why) => wrong.push(why),
                Said::Path(_) | Said::Mask(_) => {}
            }
        }
        for (name, value) in variables {
            if name.eq_ignore_ascii_case("NODE_OPTIONS") {
                wrong.push("the variable NODE_OPTIONS cannot be set through GITHUB_ENV".to_string());
            } else if !name.starts_with("GITHUB_") && !name.starts_with("RUNNER_") {
                let value = self.unmasked(&value);
                put(&mut self.env, &name, &value);
            }
        }
        if !states.is_empty() {
            let states: Vec<(String, String)> = states.into_iter().map(|(name, value)| (name, self.unmasked(&value))).collect();
            let kept = self.states.entry(now.key.clone()).or_default();
            states.iter().for_each(|(name, value)| put(kept, name, value));
        }
        if self.summary.len() + summary.len() <= MOST_SUMMARY {
            self.summary.push_str(&self.hidden(&summary));
        }
        match wrong.is_empty() {
            true => Ok(outputs.into_iter().map(|(name, value)| (name, self.unmasked(&value))).collect()),
            false => Err(wrong.join("; ")),
        }
    }

    /// A text without the secrets of the job and the values that were asked to be blank.
    fn hidden(&self, text: &str) -> String {
        self.replaced(text, |_| "***".to_string())
    }

    /// The outputs of the job for the jobs after it. A value that holds a secret is left out, as on GitHub: the report is a file.
    pub fn outputs(&self, job: &Job, work: &Path) -> Outputs {
        let mut context = self.context(0);
        context.set_folder(work, &self.worker);
        let mut out = serde_json::Map::new();
        let (mut open, mut notes) = (Vec::new(), Vec::new());
        for (name, text) in &job.outputs {
            match ctx::filled(text, &context) {
                Ok(value) if expr::holds_secret(&value) => notes.push(format!("the output {name} of the job holds a secret and is left out")),
                Ok(value) => {
                    out.insert(name.clone(), json!(value));
                }
                Err(names) => {
                    let part = format!("the output {name} of the job");
                    notes.push(expr::no_digest_in(text, &context).map_or_else(|| ctx::missing_text(&part, &names), |why| format!("{part}: {why}")));
                    open.push(name.clone());
                }
            }
        }
        Outputs { known: Json::Object(out), open, notes }
    }

    /// The payload of the event, as the file that `GITHUB_EVENT_PATH` names.
    pub fn payload(&self) -> Json {
        let inputs: Vec<(String, String)> = self.base.under("github.event.inputs").into_iter().filter_map(|(name, value)| Some((name, value.text()?))).collect();
        self.facts.payload(&inputs)
    }
}

/// What becomes of a program before or after the job whose condition is not known.
fn condition_not_known(part: &str, condition: &str, context: &Context) -> Act {
    match expr::no_digest_in(condition, context) {
        Some(why) => Act::Fails(format!("{part}: {why}")),
        None => Act::NoRun(ctx::missing_text(part, &expr::unknown_in_condition(condition, context))),
    }
}

fn put(list: &mut Vec<(String, String)>, name: &str, value: &str) {
    list.retain(|(there, _)| there != name);
    list.push((name.to_string(), value.to_string()));
}

fn workflow_field<'y>(yaml: &'y Yaml, name: &str) -> Option<&'y Yaml> {
    meta::field(yaml, name).filter(|value| !value.is_null())
}

fn field_text(yaml: &Yaml, name: &str) -> Option<String> {
    meta::field(yaml, name).and_then(meta::text)
}

/// The words `success()`, `failure()`, `always()` and `cancelled()` in an `if`: without one the step runs only when no step before it failed.
fn names_a_status(condition: &str) -> bool {
    workflow::names_status(condition) || condition.replace(' ', "").to_ascii_lowercase().contains("success()")
}

fn label_of(step: &Step, number: usize, context: &Context) -> String {
    let name = field_text(&step.raw.step, "name").unwrap_or_else(|| step.name.clone());
    if !name.is_empty() {
        // a name shows what is known and no secret
        let name = expr::fill(&name, context);
        let name = if expr::holds_secret(&name) { step.name.clone() } else { name };
        return name.replace('\n', " ");
    }
    match &step.what {
        What::Uses { action, .. } => action.clone(),
        _ => format!("step {number}"),
    }
}

#[cfg(test)]
#[path = "action_live_test.rs"]
mod tests;
