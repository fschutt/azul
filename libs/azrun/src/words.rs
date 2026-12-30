//! The words between the runner, the proxy and the computer of the owner: how an order for the setup stands, how a job ended, what the kernel keeps
//! an app to; and which names of files are code. Nothing here runs anything, so a program for a desktop has this file and not the runner.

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

/// How the last run of a job of a live version ended. Its word goes over the link of the runner (`Instance::view`) to the proxy.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastRun {
    /// It did not run since this version started: its time has not come.
    NotYet,
    /// Another server of the network runs it and knows how it ended.
    Elsewhere,
    /// It ended with 0.
    Done,
    /// It ended with another code, or its engine did.
    Failed,
    /// It was ended because it ran over its time.
    OverTime,
    /// It never began: the site was busy or is not set up, the engine did not start, or a job before it failed.
    NotStarted,
    /// The runner has no thread for the jobs of this version: none of them runs.
    NoClock,
}

impl LastRun {
    pub const ALL: [LastRun; 7] = [LastRun::NotYet, LastRun::Elsewhere, LastRun::Done, LastRun::Failed, LastRun::OverTime, LastRun::NotStarted, LastRun::NoClock];

    /// The word in the state of the runner and in the state file of the proxy.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            LastRun::NotYet => "not-yet",
            LastRun::Elsewhere => "elsewhere",
            LastRun::Done => "done",
            LastRun::Failed => "failed",
            LastRun::OverTime => "over-time",
            LastRun::NotStarted => "not-started",
            LastRun::NoClock => "no-clock",
        }
    }

    /// The one with this word; `None` is a word that this version does not know, and never a good answer.
    #[must_use]
    pub fn of_word(word: &str) -> Option<LastRun> {
        LastRun::ALL.into_iter().find(|last| last.word() == word)
    }
}

/// Whether the caps are in force on this server, and why not.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    InForce,
    /// In force, and there is so little left now that a process that takes too much would meet the limit of all apps, or the end of the memory of the
    /// server, before its own cap.
    LittleRoom,
    /// In force, and what the apps hold, or the server has left, cannot be read.
    NotMeasured,
    /// In force, and the system refused a group to a process that runs now.
    SomeWithout,
    /// A person started the runner, not the service manager.
    ByHand,
    /// The kernel has no control groups of version 2.
    NoGroups,
    /// The system does not hand the control of memory to the runner.
    NoController,
    /// The system refused a group.
    Refused,
}

impl Standing {
    pub const ALL: [Standing; 8] = [Standing::InForce, Standing::LittleRoom, Standing::NotMeasured, Standing::SomeWithout, Standing::ByHand, Standing::NoGroups, Standing::NoController, Standing::Refused];

    /// The word in the state of the runner.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Standing::InForce => "in-force",
            Standing::LittleRoom => "little-room",
            Standing::NotMeasured => "not-measured",
            Standing::SomeWithout => "some-without",
            Standing::ByHand => "by-hand",
            Standing::NoGroups => "no-groups",
            Standing::NoController => "no-controller",
            Standing::Refused => "refused",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<Standing> {
        Standing::ALL.into_iter().find(|standing| standing.word() == word)
    }

    /// The sentence for the log and the status.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Standing::InForce => "in force: an app that takes too much ends alone",
            Standing::LittleRoom => "in force, with little room: there is so little memory left that an app that takes too much can slow or end another one, too",
            Standing::NotMeasured => "in force: whether there is memory enough for an app that takes too much to end alone cannot be read",
            Standing::SomeWithout => "NOT in force for some processes: the system refused them a control group, and the log of their site says why",
            Standing::ByHand => "not in force: a person started the app runner, not its service",
            Standing::NoGroups => "NOT in force: this system has no control groups of version 2",
            Standing::NoController => "NOT in force: the system does not hand the control of memory to the app runner (Delegate=memory)",
            Standing::Refused => "NOT in force: the system refused a control group to the app runner",
        }
    }
}

/// What the kernel keeps each app of a runner to. The engine keeps it to its own connections before that, whatever the kernel is; the files of the other
/// sites are kept by the kernel.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The apps run as plain programs, without an engine: no walls are asked for.
    NotAsked,
    /// The system gives no walls that hold: an app would have the walls of its engine only, so none starts there.
    EngineOnly,
    /// The same, and the owner of the machine said that apps start all the same.
    EngineAgreed,
    /// Its own files (Landlock 1 to 3).
    Files,
    /// Its own files and its own ports (from Landlock 4 on).
    FilesAndPorts,
    /// The same, by the sandbox of a Mac.
    Profile,
}

impl Kept {
    pub const ALL: [Kept; 6] = [Kept::NotAsked, Kept::EngineOnly, Kept::EngineAgreed, Kept::Files, Kept::FilesAndPorts, Kept::Profile];

    /// What a kernel with this version of Landlock keeps; 0 is a kernel without it.
    pub const fn of_landlock(version: u32) -> Kept {
        match version {
            0 => Kept::EngineOnly,
            1..=3 => Kept::Files,
            4.. => Kept::FilesAndPorts,
        }
    }

    /// The word in the state of the runner.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kept::NotAsked => "not asked",
            Kept::EngineOnly => "engine only",
            Kept::EngineAgreed => "engine only, agreed",
            Kept::Files => "files",
            Kept::FilesAndPorts => "files and ports",
            Kept::Profile => "sandbox of macOS",
        }
    }

    /// The one with this word; `None` is a word that this version does not know, and never a good answer.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Kept> {
        Kept::ALL.into_iter().find(|kept| kept.word() == word)
    }

    /// The sentence for the log of the runner and the status of the proxy.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Kept::NotAsked => "none: the apps run without an engine",
            Kept::EngineAgreed => "none: this server has no walls that hold, and azrun was told to go without them (--without-walls). A website that gets out of its engine reads the files of the others",
            Kept::EngineOnly => "none: this server has no walls that hold, which keep a website out of the files of the others. A Linux needs version 5.13 or newer with Landlock switched on, and a Mac a sandbox that holds",
            Kept::Files => "the engine and azrun keep each app to its own connections, the kernel to its own files (from Linux 6.7 on to its own ports too)",
            Kept::FilesAndPorts => "the engine and azrun keep each app to its own connections, the kernel to its own files and ports",
            Kept::Profile => "the engine and azrun keep each app to its own connections, the sandbox of macOS to its own files, ports and program. A Mac has no cap for its memory",
        }
    }
}

/// Whose the processes and the folders of the sites are.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Users {
    /// The user of the runner has them all.
    One,
    /// Each site has a user of its own.
    Each,
}

impl Users {
    pub const ALL: [Users; 2] = [Users::One, Users::Each];

    /// The word in the state of the runner.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Users::One => "one for all",
            Users::Each => "one for each site",
        }
    }

    /// The one with this word; `None` is a word that this version does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Users> {
        Users::ALL.into_iter().find(|users| users.word() == word)
    }

    /// The sentence for the log of the runner and the status of the proxy.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Users::One => "one user for all sites: the walls alone keep a website out of the files of the others. The service of a Linux server that allows user namespaces gives each site a user of its own",
            Users::Each => "a user for each site: a website that gets out of its engine and past the walls is still kept out of the files and processes of the others",
        }
    }
}

/// Where a server is on the way from one user for all sites to a user for each. The update asks the runner for it, and the status shows it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Crossing {
    /// There is no step to take: the server is over, or has one user for all sites and stays so.
    Done,
    /// The small site of the runner starts.
    Trying,
    /// The small site gave its start page: the update may write the mark.
    Ready,
    /// It did not, for this reason. No folder of a site was touched.
    Failed(String),
}

impl Crossing {
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Crossing::Done => "done",
            Crossing::Trying => "trying",
            Crossing::Ready => "ready",
            Crossing::Failed(_) => "failed",
        }
    }

    /// The reason of one that failed.
    #[must_use]
    pub fn why(&self) -> Option<&str> {
        match self {
            Crossing::Failed(why) => Some(why),
            Crossing::Done | Crossing::Trying | Crossing::Ready => None,
        }
    }

    /// The one with this word and this reason; `None` for a word that this version does not know, and for a failure without a reason.
    #[must_use]
    pub fn of(word: &str, why: Option<&str>) -> Option<Crossing> {
        match (word, why) {
            ("done", _) => Some(Crossing::Done),
            ("trying", _) => Some(Crossing::Trying),
            ("ready", _) => Some(Crossing::Ready),
            ("failed", Some(why)) => Some(Crossing::Failed(why.to_string())),
            _ => None,
        }
    }
}

/// The sites that are down because their folders could not go to their own user, each with the reason.
#[must_use]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeptOut(pub std::collections::BTreeMap<String, String>);

/// Neither a persistent folder here nor the files of a version at the proxy give such a file as bytes.
pub use azlin_sdt::path::runs_as_code;

#[cfg(test)]
#[path = "words_test.rs"]
mod tests;
