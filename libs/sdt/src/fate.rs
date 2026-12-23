//! What became of each file of a site when it was packed: every file has one [`Fate`] in each [`Step`] that looks at its kind, and the packager
//! says how many there are of each.

use std::collections::BTreeMap;

/// One step of the packager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// Other forms of the pictures.
    Pictures,
    /// Styles, scripts and SVG pictures without comments and spaces.
    Texts,
    /// Compressed copies.
    Copies,
}

/// What a step did with a file.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fate {
    /// It goes out with fewer bytes.
    Smaller,
    /// The step was tried and saves nothing that is worth it.
    AlreadySmall,
    /// The step was not tried.
    Left(Why),
    /// The content is not what the name says, or is written in a way that the step cannot follow.
    NotUnderstood,
    Failed(Failure),
}

/// Why a file is left as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// The site turned the step off.
    TurnedOff,
    /// This program does not have the step.
    NotInThisProgram,
    /// Files of this kind are small by their making, or have no smaller form.
    Kind,
    TooSmall,
    TooLarge,
    /// What one package may hold in memory is used up.
    NoRoom,
    /// What one package may spend on pictures is used up; what was made is kept, so the next one goes on.
    NoTime,
    /// It is given to nobody, or with a preview link only.
    Closed,
    /// A picture that moves.
    Moves,
    /// A picture with colours that no other form keeps.
    Colours,
    /// A picture that only its notes turn the right way.
    Turned,
    /// The name holds a hash of the content.
    HashedName,
    /// A page or a script names the hash of the content.
    Integrity,
    /// A script reads it.
    ReadByScript,
    /// A script or a page is too large to look for the names in it.
    NamesNotRead,
    /// A page opens it as a file.
    Opened,
    /// A source map belongs to it.
    SourceMap,
    /// A part of WordPress, whose files are compared with a list.
    WordPress,
}

/// What went wrong with a file; the file is in the package as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Failure {
    /// The decoder stopped.
    Stopped,
    /// There was not enough memory.
    Memory,
    /// The encoder refused it.
    Encoder,
}

impl Step {
    /// Every step, in the order of a report.
    pub const ALL: [Step; 3] = [Step::Pictures, Step::Texts, Step::Copies];

    fn words(self) -> &'static str {
        match self {
            Step::Pictures => "pictures",
            Step::Texts => "styles, scripts, SVG",
            Step::Copies => "compressed copies",
        }
    }
}

impl Fate {
    fn words(self) -> &'static str {
        match self {
            Fate::Smaller => "smaller",
            Fate::AlreadySmall => "already small",
            Fate::Left(why) => why.words(),
            Fate::NotUnderstood => "not understood",
            Fate::Failed(what) => what.words(),
        }
    }
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Why::TurnedOff => "turned off",
            Why::NotInThisProgram => "not in this program",
            Why::Kind => "nothing to do for the kind",
            Why::TooSmall => "too small",
            Why::TooLarge => "too large",
            Why::NoRoom => "no room in the package",
            Why::NoTime => "for the next package, the time for this one is up",
            Why::Closed => "not public",
            Why::Moves => "moving",
            Why::Colours => "special colours",
            Why::Turned => "turned by their notes",
            Why::HashedName => "hash in the name",
            Why::Integrity => "hash in a page",
            Why::ReadByScript => "read by a script",
            Why::NamesNotRead => "beside a script too large to read",
            Why::Opened => "opened as a file",
            Why::SourceMap => "with a source map",
            Why::WordPress => "part of WordPress",
        }
    }
}

impl Failure {
    fn words(self) -> &'static str {
        match self {
            Failure::Stopped => "the decoder stopped",
            Failure::Memory => "not enough memory",
            Failure::Encoder => "the encoder refused",
        }
    }
}

/// The most files that a report names for a step.
const NAMED: usize = 5;

/// The fates of all files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fates {
    counts: BTreeMap<(Step, Fate), usize>,
    /// The files that somebody has to look at: not understood, or failed.
    named: BTreeMap<Step, Vec<(String, Fate)>>,
    files: BTreeMap<String, Vec<(Step, Fate)>>,
}

impl Fates {
    /// Writes down what `step` did with the file at `path`.
    pub fn add(&mut self, step: Step, path: &str, fate: Fate) {
        *self.counts.entry((step, fate)).or_default() += 1;
        self.files.entry(path.to_string()).or_default().push((step, fate));
        match fate {
            Fate::NotUnderstood | Fate::Failed(_) => self.named.entry(step).or_default().push((path.to_string(), fate)),
            Fate::Smaller | Fate::AlreadySmall | Fate::Left(_) => {}
        }
    }

    /// Writes down that `step` did something else with the file at `path` than what it said before.
    pub fn change(&mut self, step: Step, path: &str, fate: Fate) {
        let before = self.files.get_mut(path).map_or_else(Vec::new, |fates| {
            let (out, stay) = std::mem::take(fates).into_iter().partition(|(of, _)| *of == step);
            *fates = stay;
            out
        });
        for key in before {
            if let Some(count) = self.counts.get_mut(&key) {
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(&key);
                }
            }
        }
        if let Some(files) = self.named.get_mut(&step) {
            files.retain(|(have, _)| have != path);
        }
        self.add(step, path, fate);
    }

    /// Takes over what another list says.
    pub fn extend(&mut self, other: Fates) {
        for (key, count) in other.counts {
            *self.counts.entry(key).or_default() += count;
        }
        for (step, files) in other.named {
            self.named.entry(step).or_default().extend(files);
        }
        for (path, fates) in other.files {
            self.files.entry(path).or_default().extend(fates);
        }
    }

    /// What became of the file at `path`, one part for each step that looked at it: `pictures: smaller; compressed copies: nothing to do for the kind`.
    #[must_use]
    pub fn of_file(&self, path: &str) -> String {
        let mut fates = self.files.get(path).cloned().unwrap_or_default();
        fates.sort_unstable();
        fates.iter().map(|(step, fate)| format!("{}: {}", step.words(), fate.words())).collect::<Vec<_>>().join("; ")
    }

    /// How many files had this fate.
    #[must_use]
    pub fn count(&self, step: Step, fate: Fate) -> usize {
        self.counts.get(&(step, fate)).copied().unwrap_or(0)
    }

    /// How many files a step has written down.
    #[must_use]
    pub fn all(&self, step: Step) -> usize {
        self.counts.iter().filter(|((of, _), _)| *of == step).map(|(_, count)| count).sum()
    }

    /// One line for each step that had files, with all five counts, and a line for the files that somebody has to look at.
    #[must_use]
    pub fn report(&self) -> String {
        let mut text = String::new();
        for step in Step::ALL {
            if self.all(step) == 0 {
                continue;
            }
            let (mut left, mut failed) = (Vec::new(), Vec::new());
            for (&(of, fate), count) in &self.counts {
                if of != step {
                    continue;
                }
                match fate {
                    Fate::Smaller | Fate::AlreadySmall | Fate::NotUnderstood => {}
                    Fate::Left(why) => left.push((*count, why.words())),
                    Fate::Failed(what) => failed.push((*count, what.words())),
                }
            }
            text.push_str(&format!(
                "{}: {} smaller, {} already small, {} left as they are{}, {} not understood, {} failed{}\n",
                step.words(),
                self.count(step, Fate::Smaller),
                self.count(step, Fate::AlreadySmall),
                total(&left),
                causes(&left),
                self.count(step, Fate::NotUnderstood),
                total(&failed),
                causes(&failed)
            ));
            if let Some(files) = self.named.get(&step) {
                let shown: Vec<&str> = files.iter().take(NAMED).map(|(path, _)| path.as_str()).collect();
                let more = if files.len() > NAMED { format!(" and {} more", files.len() - NAMED) } else { String::new() };
                text.push_str(&format!("  not understood or failed: {}{more}\n", shown.join(", ")));
            }
        }
        text
    }
}

fn total(parts: &[(usize, &str)]) -> usize {
    parts.iter().map(|(count, _)| count).sum()
}

fn causes(parts: &[(usize, &str)]) -> String {
    if parts.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = parts.iter().map(|(count, words)| format!("{count} {words}")).collect();
    format!(" ({})", parts.join(", "))
}

#[cfg(test)]
#[path = "fate_test.rs"]
mod tests;
