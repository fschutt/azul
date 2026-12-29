//! The updates in the window of AzCI: the shared list (`azlin_update_list`) with azci on this machine and on the others of its network. It asks and
//! orders through the command line of this program (`azci update --json`, `--apply`, `--rollback`, `NAME`), so that the window can end in the
//! middle of an update and nothing is lost.

use std::{
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, TryRecvError},
};

use azlin_update_flow::part::{Have, Kind, Newer, Offer, Part, Way, Weight, Where};
use azlin_update_list::{Act, Card, Host, Look, Press, Progress, Verdict, Word};
use azul::{callbacks::ButtonOnClickCallbackType, prelude::*};
use serde_json::Value;

/// The words that the command line gets; what came back is the last JSON of its output, or its last line.
type Answer = Result<Value, String>;

/// What was asked of the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
    Versions,
    /// An update or a way back of these parts, by their ids.
    Change(Vec<String>),
}

/// What the page of the updates holds.
#[derive(Default)]
pub struct Updates {
    /// The page is shown instead of the jobs.
    pub open: bool,
    unfolded: bool,
    parts: Vec<(Part, Progress)>,
    /// Reading the versions failed: why.
    wrong: String,
    work: Option<(Asked, Receiver<Answer>)>,
}

/// The name of the button that opens the page.
#[must_use]
pub fn button_words(updates: &Updates) -> String {
    match updates.count() {
        0 => "Updates".to_string(),
        count => format!("Updates ({count})"),
    }
}

/// Runs `azci update WORDS --json` beside the window.
fn ask(words: &[String]) -> Receiver<Answer> {
    let (tell, hear) = channel();
    let words = words.to_vec();
    std::thread::spawn(move || {
        let _ = tell.send(run(&words)); // drop: the window was closed
    });
    hear
}

fn run(words: &[String]) -> Answer {
    let program = std::env::current_exe().map_err(|why| why.to_string())?;
    let done = Command::new(program).arg("update").args(words).arg("--json").stdin(Stdio::null()).output().map_err(|why| why.to_string())?;
    let (out, err) = (String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    if let Ok(answer) = serde_json::from_str(out.trim()) {
        return Ok(answer);
    }
    let last = err.lines().chain(out.lines()).rev().find(|line| !line.trim().is_empty());
    Err(last.map_or_else(|| "azci update said nothing".to_string(), |line| line.trim_start_matches("AzCI: ").chars().take(300).collect()))
}

/// The machines of `azci update --json` as parts.
fn parts_of(answer: &Value) -> Vec<Part> {
    let machines = answer.get("machines").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let of = |machine: &Value| {
        let text = |key: &str| machine.get(key).and_then(Value::as_str).map(|text| text.chars().take(200).collect::<String>());
        let is_here = machine.get("this_machine").and_then(Value::as_bool) == Some(true);
        let name = text("name").unwrap_or_else(|| "?".to_string());
        let offer = match (text("state").as_deref(), text("latest")) {
            (Some("behind"), Some(version)) => Offer::Newer(Newer { version, weight: Weight::Ordinary, news: String::new(), bytes: None, away_seconds: None }),
            (Some("current" | "ahead"), _) => Offer::None,
            (_, _) => Offer::NoAnswer(text("why").unwrap_or_else(|| "azci did not say why".to_string())),
        };
        Part {
            id: if is_here { "azci@".to_string() } else { format!("azci@{name}") },
            kind: Kind::Azci,
            name: "azci".to_string(),
            place: if is_here { Where::ThisComputer } else { Where::Machine(name) },
            have: text("azci").map_or(Have::NotKnown, Have::Version),
            offer,
            way: Way::Flow,
            kept: None,
        }
    };
    machines.iter().map(of).collect()
}

/// How a change of the part `id` ended, from the JSON of the command.
fn end_of(id: &str, answer: &Answer) -> Progress {
    let answer = match answer {
        Ok(answer) => answer,
        Err(why) => return Progress::Ended { verdict: Verdict::Look, text: why.clone() },
    };
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    // the others answer in a list, this machine for itself
    if let Some(machines) = answer.get("machines").and_then(Value::as_array) {
        let name = id.trim_start_matches("azci@");
        let Some(found) = machines.iter().find(|machine| text(machine, "name") == name) else { return Progress::Rests };
        let verdict = match text(found, "state").as_str() {
            "updated" | "current" => Verdict::Good,
            "old" | "taken-back" => Verdict::WentBack,
            _ => Verdict::Look,
        };
        return Progress::Ended { verdict, text: text(found, "message") };
    }
    let good = answer.pointer("/tests/good").and_then(Value::as_u64);
    match text(answer, "end").as_str() {
        "done" => Progress::Ended { verdict: Verdict::Good, text: good.map_or_else(|| "Updated".to_string(), |good| format!("Updated: {good} tests passed")) },
        "went-back" | "stayed-old" => Progress::Ended { verdict: Verdict::WentBack, text: format!("The version from before runs: {}", text(answer, "why")) },
        "" => Progress::Rests,
        _ => Progress::Ended { verdict: Verdict::Look, text: text(answer, "why") },
    }
}

impl Updates {
    fn count(&self) -> usize {
        self.parts.iter().filter(|(part, _)| part.newer().is_some()).count()
    }

    /// Asks for the versions, unless something runs.
    pub fn look(&mut self) {
        if self.work.is_none() {
            self.wrong.clear();
            self.work = Some((Asked::Versions, ask(&[])));
        }
    }

    fn change(&mut self, ids: Vec<String>, words: &[String]) {
        if self.work.is_some() {
            return;
        }
        for (part, progress) in &mut self.parts {
            if ids.contains(&part.id) {
                *progress = Progress::Runs("Updating".to_string());
            }
        }
        self.work = Some((Asked::Change(ids), ask(words)));
    }

    /// The machines with something newer: the others first, this one last, because its program is replaced.
    fn all(&mut self) {
        let late: Vec<String> = self.parts.iter().filter(|(part, _)| part.newer().is_some()).map(|(part, _)| part.id.clone()).collect();
        let others: Vec<String> = late.iter().filter(|id| *id != "azci@").cloned().collect();
        if others.is_empty() {
            self.change(late, &["--apply".to_string()]);
        } else {
            let names: Vec<String> = others.iter().map(|id| id.trim_start_matches("azci@").to_string()).collect();
            self.change(others, &names);
        }
    }

    /// Takes what came back. True when the page changed.
    pub fn hear(&mut self) -> bool {
        let Some((asked, hear)) = &self.work else { return false };
        let answer = match hear.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("azci update ended without an answer".to_string()),
        };
        let asked = asked.clone();
        self.work = None;
        self.take(&asked, &answer);
        // asks each machine which version it runs now
        if matches!(asked, Asked::Change(_)) {
            self.look();
        }
        true
    }

    fn take(&mut self, asked: &Asked, answer: &Answer) {
        match (asked, answer) {
            (Asked::Versions, Err(why)) => self.wrong = why.clone(),
            (Asked::Versions, Ok(answer)) => {
                let before = std::mem::take(&mut self.parts);
                let ended = |id: &str| before.iter().find(|(part, _)| part.id == id).map_or(Progress::Rests, |(_, progress)| progress.clone());
                self.parts = parts_of(answer).into_iter().map(|part| (part.clone(), ended(&part.id))).collect();
            }
            (Asked::Change(ids), answer) => {
                for (part, progress) in self.parts.iter_mut().filter(|(part, _)| ids.contains(&part.id)) {
                    *progress = end_of(&part.id, answer);
                }
            }
        }
    }
}

/// How the window finds the updates in its data.
pub type Find = fn(&mut RefAny, &mut dyn FnMut(&mut Updates));

struct Pressed {
    window: RefAny,
    find: Find,
    act: Act,
}

extern "C" fn on_press(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut window, find, act)) = data.downcast_ref::<Pressed>().map(|pressed| (pressed.window.clone(), pressed.find, pressed.act.clone())) else {
        return Update::DoNothing;
    };
    find(&mut window, &mut |updates| match &act {
        Act::Check => updates.look(),
        Act::All => updates.all(),
        // no machine of azci is updated by hand
        Act::Copy(_) => {}
        Act::Fold => updates.unfolded = !updates.unfolded,
        Act::Update(id) if id == "azci@" => updates.change(vec![id.clone()], &["--apply".to_string()]),
        Act::Update(id) => updates.change(vec![id.clone()], &[id.trim_start_matches("azci@").to_string()]),
        Act::Back(id) => updates.change(vec![id.clone()], &["--rollback".to_string()]),
    });
    Update::RefreshDom
}

struct Window<'a> {
    window: &'a RefAny,
    find: Find,
    is_busy: bool,
    count: usize,
}

impl Host for Window<'_> {
    fn word(&self, word: Word<'_>) -> String {
        match word {
            Word::Check => "Check for updates".to_string(),
            Word::All(0) => "Update all".to_string(),
            Word::All(count) => format!("Update all ({count})"),
            Word::Update => "Update".to_string(),
            Word::Copy => "Copy".to_string(),
            Word::Back(version) => format!("Go back to {version}"),
            Word::ThisComputer => "This computer".to_string(),
            Word::Security => "Security updates".to_string(),
            Word::UpToDate(count) => format!("Up to date ({count})"),
            Word::NotInstalled => "Not installed".to_string(),
            Word::NotLooked => "not checked yet".to_string(),
            Word::VersionNotKnown => "Version unknown".to_string(),
            Word::NoAnswer => "no answer".to_string(),
            Word::Elsewhere(who) => format!("Update through {who}"),
            Word::Bytes(bytes) => format!("{} MB", bytes.div_ceil(1_000_000)),
            Word::Away(seconds) => format!("Offline for {seconds} s"),
        }
    }

    fn press(&self, act: &Act) -> Option<Press> {
        let held = match act {
            Act::Copy(_) => return None,
            Act::Fold => None,
            Act::Check | Act::Update(_) | Act::Back(_) => self.is_busy.then(|| "Still working".to_string()),
            Act::All if self.is_busy => Some("Still working".to_string()),
            Act::All => (self.count == 0).then(|| "Everything is up to date.".to_string()),
        };
        let callback: ButtonOnClickCallbackType = on_press;
        Some(Press { data: RefAny::new(Pressed { window: self.window.clone(), find: self.find, act: act.clone() }), callback, held })
    }

    fn prefix(&self) -> &'static str {
        "azci"
    }
}

/// The page. `narrow`: the window is as wide as a phone.
#[must_use]
pub fn page(updates: &Updates, window: &RefAny, find: Find, narrow: bool) -> Dom {
    let host = Window { window, find, is_busy: updates.work.is_some(), count: updates.count() };
    let mut page = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 12px; padding: 12px; flex-grow: 1; min-width: 0px; min-height: 0px; overflow-y: auto; box-sizing: border-box;")
        .with_id("azci-updates")
        .with_child(azlin_update_list::buttons(&host, updates.count(), Vec::new()));
    if !updates.wrong.is_empty() {
        page.add_child(Dom::create_p_with_text(updates.wrong.as_str()).with_css("overflow-wrap: anywhere;"));
    }
    let cards = updates.parts.iter().map(|(part, progress)| Card { progress: progress.clone(), ..Card::of(part.clone()) }).collect();
    page.add_child(azlin_update_list::view(&host, Look { narrow, open: updates.unfolded }, cards));
    page
}

#[cfg(test)]
#[path = "gui_updates_test.rs"]
mod tests;
