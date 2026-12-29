//! What the scripts of a checkout do, for all steps of a job: which one publishes, which one calls GitHub or `docker`, which one starts programs.
//!
//! A script of 20,000 lines can start another script in each line, and a workflow has room for 2,000 steps that do the same. So a file is read once,
//! what was found in it counts for every line that starts it, and the address of the repository is asked of git once. All files together have
//! [`MOST_TEXT`] of room; the ones after that stay unread, and [`Scripts::cut`] is the line that says so in the log.
//!
//! Nothing is read again, so whoever lets steps change the checkout makes a new `Scripts` for each step.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    docker_run, door_reach,
    end::Cause,
    job_run::plain_relative,
    shell::{self, Command, Kind, Reading, Script, Shell},
    step_class::{self, Class, Context, InScript, PathState},
    step_read,
};

/// So much text of scripts is read.
const MOST_TEXT: u64 = 32 << 20;
/// What a file takes of the room at least, also one that is not there: to look for it takes time too.
const LEAST_COST: u64 = 1 << 10;
/// How deep scripts that start scripts are read.
const DEEPEST: usize = 2;
/// So much of a name stands in a line of the log.
const MOST_NAME: usize = 200;

/// What a script sends out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sends {
    /// The first command that does.
    pub why: String,
    /// Each of them sends it to GitHub, where azci answers.
    pub github: bool,
    /// A command of the script, or of one that it starts, is `gh`.
    pub gh: bool,
    /// The script does something else besides, which does not run either when it is left out.
    pub more: bool,
}

impl Sends {
    /// The cause when the step is left out, and what azci saw.
    pub fn left_out(&self) -> (Cause, String) {
        match (self.more, self.github) {
            (true, _) => (Cause::SendsAndMore, format!("{}; what else the step does did not run either", self.why)),
            (false, true) => (Cause::NoAnswerHere, self.why.clone()),
            (false, false) => (Cause::Publishes, self.why.clone()),
        }
    }
}

/// What the script does that a command starts.
#[derive(Clone)]
enum Started {
    /// The command starts none, the checkout does not have it, or scripts start scripts too deep.
    NoScript,
    SendsNothing,
    Sends(Arc<Sends>),
}

/// What stands at a path of the checkout.
#[derive(Clone)]
enum Held {
    Text(Arc<str>),
    /// A file that is no text, or one that is longer than a script may be.
    NoText,
    /// No file of the checkout. A step before can have left a link to any file of this machine: that one is not read, as the guest does not read it
    /// either.
    Missing,
    /// The files before it took all of the room.
    NoRoom,
}

/// The answers to one question, by the script that was read for it.
type Answers = RefCell<HashMap<Reading, bool>>;

/// The scripts of one checkout.
pub struct Scripts {
    root: PathBuf,
    /// By the path of the file, in one spelling.
    held: RefCell<HashMap<String, Held>>,
    /// Whether a script of a language starts programs, by the language and the path.
    programs: RefCell<HashMap<(String, String), InScript>>,
    sends: RefCell<HashMap<Reading, Started>>,
    github: Answers,
    docker: Answers,
    /// `owner/name` of the checkout, when its origin is on github.com.
    own: OnceCell<Option<String>>,
    room: Cell<u64>,
    /// The first file that found no room.
    first_unread: OnceCell<String>,
}

impl Scripts {
    pub fn of(root: &Path) -> Scripts {
        Scripts::with_room(root, MOST_TEXT)
    }

    fn with_room(root: &Path, room: u64) -> Scripts {
        Scripts {
            root: root.to_path_buf(),
            held: RefCell::default(),
            programs: RefCell::default(),
            sends: RefCell::default(),
            github: RefCell::default(),
            docker: RefCell::default(),
            own: OnceCell::new(),
            room: Cell::new(room),
            first_unread: OnceCell::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The line for the log when a file found no room.
    pub fn cut(&self) -> Option<String> {
        let first = self.first_unread.get()?;
        Some(format!("the scripts that are started here have more than {} MiB together: {first} and the ones after it are not read, so what they need or publish is not known", MOST_TEXT >> 20))
    }

    fn held(&self, path: &str) -> Held {
        if !plain_relative(path) {
            return Held::Missing;
        }
        let name = shell::one_spelling(path);
        if let Some(known) = self.held.borrow().get(&name) {
            return known.clone();
        }
        let found = self.read(&name);
        // a name that found no room is not kept either: there is no end of them
        if !matches!(found, Held::NoRoom) {
            self.held.borrow_mut().insert(name, found.clone());
        }
        found
    }

    fn read(&self, name: &str) -> Held {
        if self.first_unread.get().is_some() {
            return Held::NoRoom;
        }
        let largest = shell::LARGEST_SCRIPT as u64;
        let open = step_read::file_inside(&self.root, name);
        // one that is too long is not read at all
        let cost = open.as_ref().map(|open| open.size).filter(|size| *size <= largest).unwrap_or(0).max(LEAST_COST);
        let Some(left) = self.room.get().checked_sub(cost) else {
            let _first = self.first_unread.set(name.chars().filter(|sign| !sign.is_control()).take(MOST_NAME).collect());
            return Held::NoRoom;
        };
        self.room.set(left);
        match open.map(|open| open.text(largest)) {
            None => Held::Missing,
            Some(Err(_)) => Held::NoText,
            Some(Ok(text)) => Held::Text(text.into()),
        }
    }

    /// The text of a script of the checkout, also behind a link that stays in it.
    pub fn text(&self, path: &str) -> Option<Arc<str>> {
        match self.held(path) {
            Held::Text(text) => Some(text),
            Held::NoText | Held::Missing | Held::NoRoom => None,
        }
    }

    pub fn state(&self, path: &str) -> PathState {
        match self.held(path) {
            Held::Text(_) => PathState::Script,
            Held::NoText => PathState::Binary,
            Held::Missing | Held::NoRoom => PathState::Missing,
        }
    }

    /// Whether the script at `path`, written in `language`, starts programs.
    pub fn programs_in(&self, language: &str, path: &str) -> InScript {
        let text = match self.held(path) {
            Held::Text(text) => text,
            Held::NoText | Held::Missing => return InScript::NotThere,
            Held::NoRoom => return InScript::NotRead,
        };
        let key = (language.to_string(), shell::one_spelling(path));
        *self.programs.borrow_mut().entry(key).or_insert_with(|| step_class::in_script(language, &text))
    }

    /// `owner/name` of the checkout, when its origin is on github.com.
    fn own_name(&self) -> Option<String> {
        self.own.get_or_init(|| crate::github::origin(&self.root)?.strip_prefix("github.com/").map(str::to_string)).clone()
    }

    /// What a script sends out, with the scripts of the checkout that it starts.
    pub fn sends(&self, script: &str, kind: Shell) -> Option<Sends> {
        self.sends_of(script, kind, 0)
    }

    /// Reads the script that a command starts: `bash -o pipefail x.sh`, `bash -c TEXT`, `./x.sh`. One that is read in (`. x.sh`) is left out: it can be a
    /// list of functions of which nobody calls the one that publishes.
    fn sent_by(&self, command: &Command, kind: Shell, depth: usize) -> Started {
        if command.kind != Kind::Program || depth >= DEEPEST {
            return Started::NoScript;
        }
        let started = |sends: Option<Sends>| sends.map_or(Started::SendsNothing, |sends| Started::Sends(Arc::new(sends)));
        let (file, shell) = match command.script() {
            Script::Text(text) => return started(self.sends_of(&text, Shell::Bash, depth + 1)),
            Script::File(file) => (file, Shell::Bash),
            // a file `gh` of the checkout is not the program `gh`
            Script::NoShell if command.program.contains('/') => (command.program.as_str(), kind),
            Script::NoShell | Script::Input => return Started::NoScript,
        };
        let Some(text) = self.text(file) else { return Started::NoScript };
        let reading = (shell::one_spelling(file), depth, shell);
        if let Some(known) = self.sends.borrow().get(&reading) {
            return known.clone();
        }
        let found = started(self.sends_of(&text, shell, depth + 1).map(|sends| Sends { why: format!("{file}: {}", sends.why), ..sends }));
        self.sends.borrow_mut().insert(reading, found.clone());
        found
    }

    fn sends_of(&self, script: &str, kind: Shell, depth: usize) -> Option<Sends> {
        let functions = step_class::functions_of(script);
        let path_state = |path: &str| self.state(path);
        let programs_in = |language: &str, path: &str| self.programs_in(language, path);
        let earlier: Vec<(usize, String, Option<Class>)> = Vec::new();
        let cx = Context { path_state: &path_state, programs_in: &programs_in, earlier: &earlier, functions: &functions, artifacts: false, checkout: true };
        // the first command that sends to GitHub, and the first that sends elsewhere
        let (mut to_github, mut elsewhere): (Option<String>, Option<String>) = (None, None);
        let (mut gh, mut more) = (false, false);
        for command in shell::commands(script, kind) {
            gh |= shell::program_base(&command.program) == "gh";
            match self.sent_by(&command, kind, depth) {
                Started::NoScript => {}
                // it does something else
                Started::SendsNothing => {
                    more = true;
                    continue;
                }
                Started::Sends(sends) => {
                    gh |= sends.gh;
                    more |= sends.more;
                    let first = if sends.github { &mut to_github } else { &mut elsewhere };
                    first.get_or_insert_with(|| sends.why.clone());
                    continue;
                }
            }
            match step_class::judge(&command, &cx) {
                Some(judgement) if judgement.class == Some(Class::Publisher) => {
                    let first = if door_reach::is_github_call(&command, &|| self.own_name()) { &mut to_github } else { &mut elsewhere };
                    first.get_or_insert_with(|| format!("{}: {}", command.text(), judgement.why));
                }
                Some(_) => more |= !step_class::is_shell_work(&command),
                None => more |= !functions.contains(&command.program) && !step_class::is_shell_work(&command),
            }
        }
        let github = elsewhere.is_none();
        elsewhere.or(to_github).map(|why| Sends { why, github, gh, more })
    }

    /// Whether a script, or a script of the checkout that it starts, calls GitHub.
    pub fn calls_github(&self, script: &str, kind: Shell) -> bool {
        self.any(script, kind, &self.github, &|command| door_reach::is_github_call(command, &|| self.own_name()))
    }

    /// Whether a script, or a script of the checkout that it starts, calls `docker`.
    pub fn calls_docker(&self, script: &str, kind: Shell) -> bool {
        self.any(script, kind, &self.docker, &docker_run::runs_docker)
    }

    fn any(&self, script: &str, kind: Shell, known: &Answers, is: &dyn Fn(&Command) -> bool) -> bool {
        shell::any_command(script, kind, DEEPEST, &|file| self.text(file).map(|text| text.to_string()), is, &mut known.borrow_mut())
    }
}

#[cfg(test)]
#[path = "job_scripts_test.rs"]
mod tests;
