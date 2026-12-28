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
    /// The new program was not put in: why.
    Stayed(String),
    /// The new program was not good, and the old one runs again: why.
    WentBack(String),
    /// A person has to look: why.
    Open(String),
    /// The update still runs.
    Running,
    /// It could not begin: why.
    NotBegun(String),
    /// No answer of this run.
    Nothing,
}

/// The word of an update that still runs, in the answer. The others are the words of `End`.
pub const RUNNING: &str = "running";
/// The word of one that could not begin.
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
        NOT_BEGUN => Said::NotBegun(why),
        other => Said::Open(format!("the node says {:?}, which this azci does not know", other.chars().take(40).collect::<String>())),
    }
}

/// The tests that say nothing for the new program: the ones that failed before too, and the ones that were not made.
fn notes(answer: &Value) -> Vec<String> {
    let tests = answer.get("tests");
    let list = |key: &str| tests.and_then(|tests| tests.get(key)).and_then(Value::as_array).cloned().unwrap_or_default();
    let clean = |text: &str| crate::terminal::plain(text).chars().take(200).collect::<String>();
    let bad = list("bad_before").iter().filter_map(Value::as_str).map(|name| format!("{}: did not work before the update either", clean(name))).collect::<Vec<_>>();
    let not = list("not_tested").iter().filter_map(|pair| Some(format!("{}: not tested, {}", clean(pair.get(0)?.as_str()?), clean(pair.get(1)?.as_str()?)))).collect::<Vec<_>>();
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
