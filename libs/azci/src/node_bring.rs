//! The update of azci on a node over ssh: the node makes it itself, in the order of `machine_update`, so it needs no connection until it is over.
//!
//! The program that was sent lies as `azci.new` on the node. The program that works there puts it in; an azci that cannot do that yet leaves it to the
//! new one. What came of it stays on the node in a file with the word of this run: after a lost connection it is read there.

use serde_json::Value;

/// The command on the node: `azci __take-new RUN SHA384`, and `azci __take-new can`, which ends with 0.
pub const COMMAND: &str = "__take-new";
/// The word that asks whether the program knows [`COMMAND`].
pub const CAN: &str = "can";
/// The file with the answer, in the folder of the update beside the program.
pub const ANSWER: &str = "answer.json";
/// The most that is read of an answer.
const MOST_ANSWER: usize = 64 << 10;

/// What a node says of its update.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Said {
    /// It runs the new program, and every test that was good before is good again: the notes about the others.
    Done { notes: Vec<String> },
    /// There is no newer program for it.
    Current,
    /// Putting the new program in failed: why.
    Stayed(String),
    /// The new program failed its tests, and the old one runs again: why.
    WentBack(String),
    /// A person has to look: why.
    Open(String),
    /// The update still runs.
    Running,
    /// The update was refused at its start: why.
    NotBegun(String),
    /// No answer of this run.
    Nothing,
}

/// The word of an update that still runs, in the answer. The others are the words of `End`.
pub const RUNNING: &str = "running";
/// The word of an update that found the newest version already there.
pub const CURRENT: &str = "current";
/// The word of an update that was refused at its start.
pub const NOT_BEGUN: &str = "not-begun";

/// Reads the answer of the update `run`. What stands before the first `{` is a greeting of the shell.
pub fn read(run: &str, text: &str) -> Said {
    let Some(json) = text.find('{').map(|at| &text[at..]).filter(|json| json.len() <= MOST_ANSWER) else { return Said::Nothing };
    let Some(answer) = serde_json::Deserializer::from_str(json).into_iter::<Value>().next().and_then(Result::ok) else { return Said::Nothing };
    let word = |key: &str| answer.get(key).and_then(Value::as_str).unwrap_or_default();
    if word("run") != run {
        return Said::Nothing;
    }
    let why: String = crate::terminal::plain(word("why")).chars().take(600).collect();
    match word("end") {
        "done" => Said::Done { notes: notes(&answer) },
        "stayed-old" => Said::Stayed(why),
        "went-back" => Said::WentBack(why),
        "undecided" | "broken" => Said::Open(why),
        RUNNING => Said::Running,
        CURRENT => Said::Current,
        NOT_BEGUN => Said::NotBegun(why),
        other => Said::Open(format!("the node says {:?}, which this azci does not know", other.chars().take(40).collect::<String>())),
    }
}

/// How long the sender waits before it asks again, and how often it asks.
pub const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(10);
const MOST_ASKS: usize = 180;
/// A machine that answers this often without a word about the run counts as one where the update did not start.
const NEVER_BEGAN: usize = 3;

/// The word of one update: the machine names it in its answer.
pub fn new_run() -> Result<String, String> {
    crate::door_secrets::word("run-")
}

/// What came of the update `run`, also when the connection was lost on the way: `first` is what is known now, and `ask` gives the answer that the
/// machine keeps, none while it cannot be reached.
pub fn settle(run: &str, first: Said, ask: &mut dyn FnMut() -> Option<String>, pause: &mut dyn FnMut()) -> Said {
    let (mut last, mut unknown) = (first, 0);
    for _ in 0..MOST_ASKS {
        if !matches!(last, Said::Nothing | Said::Running) {
            break;
        }
        pause();
        let Some(text) = ask() else { continue };
        let said = read(run, &text);
        if said == Said::Nothing {
            unknown += 1;
            // the run was seen before, so it did start: the end is unknown
            if unknown >= NEVER_BEGAN && last == Said::Nothing {
                return Said::NotBegun("the connection was lost before the update began".to_string());
            }
        } else {
            last = said;
        }
    }
    last
}

/// The tests without a comparison: the ones that failed before the update too, and the ones that were skipped.
fn notes(answer: &Value) -> Vec<String> {
    let tests = answer.get("tests");
    let list = |key: &str| tests.and_then(|tests| tests.get(key)).and_then(Value::as_array).cloned().unwrap_or_default();
    let clean = |text: &str| crate::terminal::plain(text).chars().take(200).collect::<String>();
    let bad = list("bad_before").iter().filter_map(Value::as_str).map(|name| format!("{}: did not work before the update either", clean(name))).collect::<Vec<_>>();
    let skipped = |pair: &Value| serde_json::from_value::<(String, azlin_update_flow::said::Said)>(pair.clone()).ok();
    let not = list("not_tested").iter().filter_map(skipped).map(|(name, why)| format!("{}: not tested, {}", clean(&name), clean(&why.to_string()))).collect::<Vec<_>>();
    bad.into_iter().chain(not).take(20).collect()
}

/// The script that lets the node update itself with the `azci.new` that was sent; its output is the answer. `run` is a word of letters and digits, `sha384`
/// are hex digits.
pub fn begin_script(folder: &str, run: &str, sha384: &str) -> String {
    format!("cd {folder} || exit 1; p=./azci; $p {COMMAND} {CAN} >/dev/null 2>&1 || p=./azci.new; exec $p {COMMAND} {run} {sha384}")
}

/// The script that prints the answer of the last update.
pub fn answer_script(folder: &str) -> String {
    format!("cat {folder}/.azci.update/{ANSWER}")
}

/// The script that puts the kept program back, with its tests.
pub fn back_script(folder: &str) -> String {
    format!("{folder}/azci update --rollback --json")
}

#[cfg(test)]
#[path = "node_bring_test.rs"]
mod tests;
