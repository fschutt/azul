//! The words of `azci` that a person reads before anything runs. One table (`help_text.rs`) holds every command: the line of the
//! top-level help, the sentence, the usage lines, the examples, the flags in the order of use and what else a reader needs.
//! `azci help` prints the top-level lines, `azci help COMMAND` and `azci COMMAND --help` print one command, and the tests read the
//! same table, so the help, the commands that exist and the examples cannot differ.

/// Where a command stands in the top-level help, in the order of use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Start,
    Run,
    Files,
    Machines,
    Agents,
    Cache,
    Rare,
    /// Not a command: a subject that `azci help NAME` explains.
    Topic,
}

/// The groups of the top-level help, with their titles.
pub static GROUPS: [(Group, &str); 7] = [
    (Group::Start, "Start here"),
    (Group::Run, "Run work"),
    (Group::Files, "CI files"),
    (Group::Machines, "Machines"),
    (Group::Agents, "Agents"),
    (Group::Cache, "Cache and tools"),
    (Group::Rare, "Less often"),
];

/// One command, or one subject.
pub struct Cmd {
    /// The words after `azci`: `run`, `ci watch`, `network create`.
    pub name: &'static str,
    pub group: Group,
    /// The lines of the top-level help: the command as typed, and what it does. Each line is one command.
    pub tops: &'static [(&'static str, &'static str)],
    /// What the command does, in one sentence.
    pub sentence: &'static str,
    /// One line for each way to call it; each begins with `azci`.
    pub usages: &'static [&'static str],
    /// A comment, then the example under it; each example is a line that begins with `azci`.
    pub examples: &'static [(&'static str, &'static str)],
    /// The flags, the most used first: the flag, the name of its value (empty for a switch), what it does.
    pub flags: &'static [(&'static str, &'static str, &'static str)],
    /// What else a reader needs, one line each.
    pub notes: &'static [&'static str],
}

impl Cmd {
    /// The flag of this command with this name.
    #[cfg(test)]
    pub fn flag(&self, name: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
        self.flags.iter().find(|(flag, _, _)| *flag == name)
    }
}

/// The width of the column of the commands in the top-level help.
const COLUMN: usize = 40;

/// A line of the top-level help.
fn top_line(head: &str, about: &str) -> String {
    if head.len() + 2 < COLUMN {
        format!("  {head:<width$}{about}", width = COLUMN - 2)
    } else {
        format!("  {head}  {about}")
    }
}

/// The command whose name is the longest prefix of these words.
pub fn find(words: &[&str]) -> Option<&'static Cmd> {
    (1..=words.len().min(2)).rev().find_map(|n| {
        let name = words[..n].join(" ");
        crate::help_text::COMMANDS.iter().find(|cmd| cmd.name == name)
    })
}

/// The lines of the top-level help, each command on a line of its own, in the order of use.
pub fn overview() -> Vec<String> {
    let mut lines = vec!["azci runs shell commands as CI jobs inside Wasmer (WASIX).".to_string()];
    #[cfg(feature = "gui")]
    lines.push("azci gui opens the window.".to_string());
    lines.push("Every line below is one command. Run azci help COMMAND for its flags and examples.".to_string());
    for (group, title) in GROUPS.iter() {
        lines.push(String::new());
        lines.push(title.to_string());
        for cmd in crate::help_text::COMMANDS.iter().filter(|cmd| cmd.group == *group) {
            for (head, about) in cmd.tops.iter() {
                lines.push(top_line(head, about));
            }
        }
        if *group == Group::Cache {
            for cache in crate::cache_help::COMMANDS.iter() {
                lines.push(top_line(&format!("azci cache {}", cache.name), cache.sentence));
            }
        }
    }
    lines.push(String::new());
    lines.push("Subjects".to_string());
    lines.push(top_line("azci help environment", "the variables that the program reads"));
    lines.push(top_line("azci help secrets", "the secrets of a job and where they come from"));
    lines
}

/// `azci help`.
pub fn top_text() -> String {
    overview().join("\n")
}

/// `azci help COMMAND` and `azci COMMAND --help`.
pub fn command_text(cmd: &Cmd) -> String {
    let mut lines = vec![cmd.sentence.to_string()];
    if !cmd.usages.is_empty() {
        lines.push(String::new());
        lines.push("usage, one line for each form:".to_string());
        lines.extend(cmd.usages.iter().map(|u| u.to_string()));
    }
    if !cmd.examples.is_empty() {
        lines.push(String::new());
        lines.push("examples, one on each line:".to_string());
        for (comment, example) in cmd.examples.iter() {
            lines.push(format!("# {comment}"));
            lines.push(example.to_string());
        }
    }
    if !cmd.flags.is_empty() {
        lines.push(String::new());
        lines.push("flags, the most used first:".to_string());
        for (flag, value, text) in cmd.flags.iter() {
            let name = if value.is_empty() { flag.to_string() } else { format!("{flag} {value}") };
            lines.push(format!("  {name:<22}{text}"));
        }
    }
    if !cmd.notes.is_empty() {
        lines.push(String::new());
        lines.extend(cmd.notes.iter().map(|n| n.to_string()));
    }
    lines.join("\n")
}

/// The text a start without arguments prints at a terminal: what azci is, the window word and the first commands.
#[cfg(feature = "gui")]
pub fn short_help(display: bool) -> String {
    let mut text = String::from(
        "azci runs shell commands as CI jobs inside Wasmer (WASIX).
azci gui opens the window.

  azci run -- '<cmd>'               start a command as a job and print its code
  azci status                       the jobs of this machine
  azci wait CODE                    wait for a job to end
  azci logs CODE                    the log of a job
  azci check                        which jobs of your CI files azci can run
  azci help                         every command, one on each line",
    );
    if !display {
        text.push_str("\n\n");
        text.push_str(azlin_start_mode::NO_DISPLAY);
    }
    text
}

/// What the arguments ask of the help, if they ask: `azci help`, `azci help COMMAND`, `azci COMMAND --help`, `azci COMMAND -h`.
/// The words after a `--` are the command of a job and never a flag of azci. `azci cache` answers for itself.
pub fn requested(args: &[String]) -> Option<Result<String, String>> {
    let mut own: Vec<&str> = Vec::new();
    let mut rest = args.iter().map(String::as_str).take_while(|a| *a != "--");
    while let Some(arg) = rest.next() {
        // the machine a command is meant for is no word of the command
        if matches!(arg, "--node" | "--via") {
            rest.next();
        } else {
            own.push(arg);
        }
    }
    let words: Vec<&str> = own.iter().copied().filter(|a| !a.starts_with('-')).collect();
    match own.first().copied() {
        None | Some("cache") => return None,
        Some("help") => {
            let asked = &words[1..];
            let own_help = own.len() > 1 && own.iter().any(|a| matches!(*a, "-h" | "--help"));
            return Some(match (asked.is_empty(), own_help) {
                (true, true) => topic_text(&["help"]),
                (true, false) => Ok(top_text()),
                _ => topic_text(asked),
            });
        }
        Some("-h" | "--help") => return Some(Ok(top_text())),
        _ => {}
    }
    if !own.iter().any(|a| matches!(*a, "-h" | "--help")) {
        return None;
    }
    find(&words).map(|cmd| Ok(command_text(cmd)))
}

/// The text of `azci help WORDS`: one command or one subject.
fn topic_text(words: &[&str]) -> Result<String, String> {
    match find(words) {
        Some(cmd) => Ok(command_text(cmd)),
        None => Err(format!("{:?} is not a command or a subject: azci help lists them", words.join(" "))),
    }
}

/// The help of the command that this word names: what a command says when it is called with nothing to do.
#[cfg(feature = "mesh")]
pub fn text_of(word: &str) -> String {
    find(&[word]).map_or_else(top_text, command_text)
}

/// The lines of every text that a reader meets, by name: the product text that the tests read.
#[cfg(test)]
pub fn all_texts() -> Vec<(String, String)> {
    let mut texts = vec![("azci help".to_string(), top_text())];
    #[cfg(feature = "gui")]
    {
        texts.push(("short help".to_string(), short_help(true)));
        texts.push(("short help, no display".to_string(), short_help(false)));
    }
    for cmd in crate::help_text::COMMANDS.iter() {
        texts.push((format!("azci help {}", cmd.name), command_text(cmd)));
    }
    texts
}

#[cfg(test)]
#[path = "help_test.rs"]
mod tests;
