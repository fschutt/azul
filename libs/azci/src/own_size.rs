//! Whether a native job got what its line in azci.json asks for. A job starts on a smaller machine with what there is, says so in its first line, and keeps
//! it in its result: when it fails, a reader sees that it ran with less.

use std::fmt;

use serde_json::{json, Value};

/// One thing that a box is given a number of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Cpus,
    Memory,
    Disk,
    Files,
    Processes,
    Open,
    Log,
    Minutes,
}

impl What {
    /// In the order of the fields of [`crate::own_limits::Limits`].
    pub const ALL: [What; 8] = [What::Cpus, What::Memory, What::Disk, What::Files, What::Processes, What::Open, What::Log, What::Minutes];

    /// Its name in a setting.
    pub fn name(self) -> &'static str {
        match self {
            What::Cpus => "cpus",
            What::Memory => "memory",
            What::Disk => "disk",
            What::Files => "files",
            What::Processes => "processes",
            What::Open => "open",
            What::Log => "log",
            What::Minutes => "minutes",
        }
    }

    fn of_name(name: &str) -> Option<What> {
        What::ALL.into_iter().find(|what| what.name() == name)
    }

    fn unit(self) -> &'static str {
        match self {
            What::Memory | What::Disk | What::Log => " MB",
            What::Cpus | What::Files | What::Processes | What::Open | What::Minutes => "",
        }
    }
}

/// What a job got less of than it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Less {
    pub what: What,
    pub asked: u64,
    pub got: u64,
}

impl fmt::Display for Less {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} instead of {}{}", self.what.name(), self.got, self.asked, self.what.unit())
    }
}

/// The size of the box of a job beside what its line in azci.json asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Size {
    /// All of it, or the job has no such line.
    #[default]
    AsAsked,
    /// Never empty.
    Less(Vec<Less>),
}

impl Size {
    pub fn of(less: Vec<Less>) -> Size {
        if less.is_empty() { Size::AsAsked } else { Size::Less(less) }
    }

    fn list(&self) -> &[Less] {
        match self {
            Size::AsAsked => &[],
            Size::Less(less) => less,
        }
    }

    fn told(&self, before: &str) -> Option<String> {
        match self {
            Size::AsAsked => None,
            Size::Less(less) => Some(format!("{before}: {}", less.iter().map(Less::to_string).collect::<Vec<_>>().join(", "))),
        }
    }

    /// The first line of the job.
    pub fn at_the_start(&self) -> Option<String> {
        self.told("this machine is smaller than azci.json asks for, and the job does not wait for a larger one. It gets")
    }

    /// What is said beside the end of a job that did not pass.
    pub fn at_a_failure(&self) -> Option<String> {
        self.told("ran with less than asked for")
    }

    /// `cpus 6 3,memory 7168 2000`: the names with what was asked and what was given.
    pub fn tag(&self) -> String {
        self.list().iter().map(|less| format!("{} {} {}", less.what.name(), less.asked, less.got)).collect::<Vec<_>>().join(",")
    }

    pub fn of_tag(tag: &str) -> Size {
        let one = |text: &str| {
            let mut words = text.split(' ');
            let less = Less { what: What::of_name(words.next()?)?, asked: words.next()?.parse().ok()?, got: words.next()?.parse().ok()? };
            words.next().is_none().then_some(less)
        };
        Size::of(tag.split(',').filter_map(one).take(What::ALL.len()).collect())
    }

    pub fn to_json(&self) -> Value {
        self.list().iter().map(|less| json!({"what": less.what.name(), "asked": less.asked, "got": less.got})).collect()
    }

    pub fn of_json(value: &Value) -> Size {
        let one = |value: &Value| Some(Less { what: What::of_name(value["what"].as_str()?)?, asked: value["asked"].as_u64()?, got: value["got"].as_u64()? });
        Size::of(value.as_array().into_iter().flatten().filter_map(one).take(What::ALL.len()).collect())
    }
}

#[cfg(test)]
#[path = "own_size_test.rs"]
mod tests;
