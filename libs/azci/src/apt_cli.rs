//! What azci knows of the programs `apt-get`, `apt`, `apt-cache`, `dpkg` and `dpkg-query`: their verbs and flags, and what is done with each. The
//! check of a workflow ([`read`]) and the program that a job finds (`apt_run.rs` writes it) are made from these tables, so they say the same.

use crate::shell::unquote;

/// More packages than this in one command are refused.
pub const MOST_PACKAGES: usize = 2_000;

/// The two families of programs, each with verbs and flags of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Apt,
    Dpkg,
}

/// The programs that a job finds.
pub static PROGRAMS: [(&str, Program); 5] = [("apt-get", Program::Apt), ("apt", Program::Apt), ("apt-cache", Program::Apt), ("dpkg", Program::Dpkg), ("dpkg-query", Program::Dpkg)];

pub fn program(name: &str) -> Option<Program> {
    PROGRAMS.iter().find(|(known, _)| *known == name).map(|(_, program)| *program)
}

/// What a verb does here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Install,
    /// It succeeds with this line: there is nothing that it could change.
    Nothing(&'static str),
    /// A package that this job installed cannot go again; any other one is not there.
    TakeAway,
    Version,
    /// `dpkg -s`: one package that the job installed, by its name.
    Status,
    /// `dpkg -l`: all of them.
    List,
    /// The name of the architecture in the archive of Ubuntu.
    Architecture,
    No(&'static str),
}

static LISTS: &str = "The package lists are read when a package is asked for.";
static NO_CHANGE: &str = "0 upgraded, 0 newly installed, 0 to remove.";
static ASKS: &str = "asks for the package lists of the machine, which are not here: apt-get install is";
static OWN_FILE: &str = "installs the file of a package: the programs in it are for a Linux machine, and none of them runs in WebAssembly";
static SOURCES: &str = "takes the source of a package, which is not here";
static OTHER_ARCH: &str = "asks for packages of another architecture, which are not here";
static UNKNOWN: &str = "is not one of the commands that are here";

/// The verbs of `apt-get`, `apt` and `apt-cache`.
pub static APT: [(&str, Verb); 38] = [
    ("install", Verb::Install),
    ("reinstall", Verb::Install),
    ("update", Verb::Nothing(LISTS)),
    ("upgrade", Verb::Nothing(NO_CHANGE)),
    ("dist-upgrade", Verb::Nothing(NO_CHANGE)),
    ("full-upgrade", Verb::Nothing(NO_CHANGE)),
    ("dselect-upgrade", Verb::Nothing(NO_CHANGE)),
    ("autoremove", Verb::Nothing(NO_CHANGE)),
    ("auto-remove", Verb::Nothing(NO_CHANGE)),
    ("autopurge", Verb::Nothing(NO_CHANGE)),
    ("clean", Verb::Nothing("")),
    ("autoclean", Verb::Nothing("")),
    ("auto-clean", Verb::Nothing("")),
    ("distclean", Verb::Nothing("")),
    ("check", Verb::Nothing("")),
    ("remove", Verb::TakeAway),
    ("purge", Verb::TakeAway),
    ("--version", Verb::Version),
    ("-v", Verb::Version),
    ("list", Verb::No(ASKS)),
    ("search", Verb::No(ASKS)),
    ("show", Verb::No(ASKS)),
    ("showpkg", Verb::No(ASKS)),
    ("policy", Verb::No(ASKS)),
    ("madison", Verb::No(ASKS)),
    ("depends", Verb::No(ASKS)),
    ("rdepends", Verb::No(ASKS)),
    ("pkgnames", Verb::No(ASKS)),
    ("indextargets", Verb::No(ASKS)),
    ("changelog", Verb::No(ASKS)),
    ("showsrc", Verb::No(SOURCES)),
    ("source", Verb::No(SOURCES)),
    ("build-dep", Verb::No(SOURCES)),
    ("download", Verb::No("leaves the file of a package in the folder, and its programs are for a Linux machine")),
    ("satisfy", Verb::No("takes a line of relations and no names of packages")),
    ("edit-sources", Verb::No("changes the sources of a machine, and there is no machine")),
    ("modernize-sources", Verb::No("changes the sources of a machine, and there is no machine")),
    ("moo", Verb::Nothing("")),
];

/// The verbs of `dpkg` and `dpkg-query`: they are flags there.
pub static DPKG: [(&str, Verb); 27] = [
    ("-s", Verb::Status),
    ("--status", Verb::Status),
    ("-W", Verb::List),
    ("--show", Verb::List),
    ("-l", Verb::List),
    ("--list", Verb::List),
    ("--print-architecture", Verb::Architecture),
    ("--version", Verb::Version),
    ("--configure", Verb::Nothing("")),
    ("--audit", Verb::Nothing("")),
    ("-C", Verb::Nothing("")),
    ("--print-foreign-architectures", Verb::Nothing("")),
    ("-r", Verb::TakeAway),
    ("--remove", Verb::TakeAway),
    ("-P", Verb::TakeAway),
    ("--purge", Verb::TakeAway),
    ("-i", Verb::No(OWN_FILE)),
    ("--install", Verb::No(OWN_FILE)),
    ("--unpack", Verb::No(OWN_FILE)),
    ("-x", Verb::No("unpacks the file of a package, which is not here yet")),
    ("--extract", Verb::No("unpacks the file of a package, which is not here yet")),
    ("--add-architecture", Verb::No(OTHER_ARCH)),
    ("--remove-architecture", Verb::No(OTHER_ARCH)),
    ("-L", Verb::No("asks for the list of the files of a package, which is not here yet")),
    ("--listfiles", Verb::No("asks for the list of the files of a package, which is not here yet")),
    ("-S", Verb::No("asks which package a file is from, which is not here yet")),
    ("--search", Verb::No("asks which package a file is from, which is not here yet")),
];

/// What a flag of apt does here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Nothing: nobody is asked, nothing is upgraded, and what a package recommends is named and never installed.
    Nothing,
    No(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flag {
    pub long: &'static str,
    pub short: Option<char>,
    /// The next word belongs to it.
    pub takes: bool,
    pub does: Does,
}

const fn value(long: &'static str, short: Option<char>, does: Does) -> Flag {
    Flag { long, short, takes: true, does }
}

const fn switch(long: &'static str, short: Option<char>, does: Does) -> Flag {
    Flag { long, short, takes: false, does }
}

static NOTHING_IN_PLACE: &str = "installs nothing, and the steps after it would miss the package";

/// The flags of apt, of all its verbs.
pub static FLAGS: [Flag; 34] = [
    value("option", Some('o'), Does::Nothing),
    value("config-file", Some('c'), Does::Nothing),
    value("target-release", Some('t'), Does::No("asks for the packages of another release")),
    value("default-release", None, Does::No("asks for the packages of another release")),
    value("host-architecture", None, Does::No(OTHER_ARCH)),
    switch("yes", Some('y'), Does::Nothing),
    switch("assume-yes", None, Does::Nothing),
    switch("quiet", Some('q'), Does::Nothing),
    switch("no-install-recommends", None, Does::Nothing),
    switch("install-recommends", None, Does::Nothing),
    switch("no-install-suggests", None, Does::Nothing),
    switch("install-suggests", None, Does::Nothing),
    switch("fix-broken", Some('f'), Does::Nothing),
    switch("fix-missing", Some('m'), Does::Nothing),
    switch("ignore-missing", None, Does::Nothing),
    switch("verbose-versions", Some('V'), Does::Nothing),
    switch("show-upgraded", Some('u'), Does::Nothing),
    switch("no-upgrade", None, Does::Nothing),
    switch("reinstall", None, Does::Nothing),
    switch("purge", None, Does::Nothing),
    switch("auto-remove", None, Does::Nothing),
    switch("autoremove", None, Does::Nothing),
    switch("force-yes", None, Does::Nothing),
    switch("no-show-upgraded", None, Does::Nothing),
    switch("no-remove", None, Does::Nothing),
    switch("error-on", None, Does::Nothing),
    switch("download-only", Some('d'), Does::No(NOTHING_IN_PLACE)),
    switch("simulate", Some('s'), Does::No(NOTHING_IN_PLACE)),
    switch("just-print", None, Does::No(NOTHING_IN_PLACE)),
    switch("dry-run", None, Does::No(NOTHING_IN_PLACE)),
    switch("print-uris", None, Does::No(NOTHING_IN_PLACE)),
    switch("only-upgrade", None, Does::No(NOTHING_IN_PLACE)),
    switch("build", Some('b'), Does::No(SOURCES)),
    switch("version", None, Does::Nothing),
];

/// Long flags that begin with one of these are accepted: they let apt do something that never comes up here.
pub static ACCEPTED: [&str; 2] = ["allow-", "no-allow-"];

pub fn verbs(program: Program) -> &'static [(&'static str, Verb)] {
    match program {
        Program::Apt => &APT,
        Program::Dpkg => &DPKG,
    }
}

fn verb(program: Program, word: &str) -> Verb {
    verbs(program).iter().find(|(name, _)| *name == word).map_or(Verb::No(UNKNOWN), |(_, verb)| *verb)
}

fn flag(long: &str) -> Result<Flag, String> {
    let known = FLAGS.iter().find(|flag| flag.long == long).copied();
    let accepted = || ACCEPTED.iter().any(|start| long.starts_with(start)).then_some(Flag { long: "", short: None, takes: false, does: Does::Nothing });
    known.or_else(accepted).ok_or_else(|| format!("--{long} is not a flag of apt that is known here"))
}

/// One word of an install: `name`, `name=1.2*`, `name/noble`, `name:arm64`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Wanted {
    pub name: String,
    /// The version behind the `=`, with a `*` for any end; `None` for the one that Ubuntu has.
    pub version: Option<String>,
}

fn is_name(word: &str) -> bool {
    word.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

impl Wanted {
    /// Reads a word of an install, or says why it is no package that can be here.
    pub fn read(word: &str) -> Result<Wanted, String> {
        if word.starts_with(['.', '/', '~']) || word.ends_with(".deb") {
            return Err(format!("{word}: {OWN_FILE}"));
        }
        let (name, version) = word.split_once('=').map_or((word, None), |(name, version)| (name, Some(version.to_string())));
        if let Some((_, release)) = name.split_once('/') {
            return Err(format!("{word}: it is the package of the release {release} by name, and only the ones of the image are here"));
        }
        if let Some((_, arch)) = name.split_once(':').filter(|(_, arch)| !matches!(*arch, "any" | "native" | "all")) {
            return Err(format!("{word}: a package of the architecture {arch}, which is not here"));
        }
        let name = name.split(':').next().unwrap_or(name);
        let plain = |text: &String| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "+.-~:*".contains(c));
        if !is_name(name) || !version.as_ref().is_none_or(plain) {
            return Err(format!("{}: not the name of a package", crate::textfmt::cut(&word.replace(char::is_control, "?"), 80)));
        }
        Ok(Wanted { name: name.to_string(), version })
    }
}

/// What a command of a script asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Install(Install),
    /// It is answered from what the job installed, or it does nothing.
    Nothing,
}

/// The words of an install, taken apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    pub wanted: Vec<Wanted>,
    /// Words that the script makes up when it runs.
    pub open: Vec<String>,
    /// Words that are no package, each with the reason.
    pub refused: Vec<String>,
}

/// Reads the words behind the program `name`, as a script has them. The error is the line of the refusal.
pub fn read(name: &str, words: &[String]) -> Result<Asked, String> {
    let program = program(name).ok_or_else(|| format!("{name} {UNKNOWN}"))?;
    let words: Vec<&str> = words.iter().map(|word| unquote(word)).collect();
    if program == Program::Dpkg {
        // what stands in front of the verb (`--force-all`, `-f...`) is about files of packages, and the verb says no to these
        let found = words.iter().find(|word| DPKG.iter().any(|(verb, _)| verb == *word || (verb.starts_with("--") && word.split('=').next() == Some(verb))));
        return match found.map(|word| verb(program, word.split('=').next().unwrap_or(word))) {
            Some(Verb::No(why)) => Err(format!("{name} {} {why}", found.unwrap_or(&""))),
            Some(Verb::Install | Verb::Nothing(_) | Verb::TakeAway | Verb::Version | Verb::Status | Verb::List | Verb::Architecture) => Ok(Asked::Nothing),
            None => Err(format!("{name} {} {UNKNOWN}", words.first().unwrap_or(&""))),
        };
    }
    let (mut asked, mut found, mut rest) = (None, Install::default(), words.into_iter());
    while let Some(word) = rest.next() {
        if asked.is_none() && matches!(verb(program, word), Verb::Version) {
            return Ok(Asked::Nothing);
        }
        if let Some(long) = word.strip_prefix("--") {
            let (long, given) = long.split_once('=').map_or((long, None), |(long, value)| (long, Some(value)));
            let flag = flag(long)?;
            if let Does::No(why) = flag.does {
                return Err(format!("--{long} {why}"));
            }
            if flag.takes && given.is_none() && rest.next().is_none() {
                return Err(format!("--{long} needs a value"));
            }
            continue;
        }
        if let Some(mut letters) = word.strip_prefix('-').filter(|letters| !letters.is_empty()) {
            while let Some(short) = letters.chars().next() {
                letters = &letters[short.len_utf8()..];
                // `-q=2`
                if short == '=' {
                    break;
                }
                let flag = FLAGS.iter().find(|flag| flag.short == Some(short)).ok_or_else(|| format!("-{short} is not a flag of apt that is known here"))?;
                if let Does::No(why) = flag.does {
                    return Err(format!("-{short} {why}"));
                }
                if flag.takes {
                    if letters.is_empty() && rest.next().is_none() {
                        return Err(format!("-{short} needs a value"));
                    }
                    break;
                }
            }
            continue;
        }
        if asked.is_none() {
            asked = Some((word, verb(program, word)));
            continue;
        }
        if found.wanted.len() + found.open.len() + found.refused.len() >= MOST_PACKAGES {
            return Err(format!("more than {MOST_PACKAGES} packages in one command"));
        }
        if word.contains(['$', '`']) {
            found.open.push(word.to_string());
        } else {
            match Wanted::read(word) {
                Ok(wanted) => found.wanted.push(wanted),
                Err(why) => found.refused.push(why),
            }
        }
    }
    match asked {
        None => Ok(Asked::Nothing),
        Some((_, Verb::Install)) => Ok(Asked::Install(found)),
        Some((_, Verb::Nothing(_) | Verb::TakeAway | Verb::Version | Verb::Status | Verb::List | Verb::Architecture)) => Ok(Asked::Nothing),
        Some((word, Verb::No(why))) => Err(format!("{name} {word} {why}")),
    }
}

#[cfg(test)]
#[path = "apt_cli_test.rs"]
mod tests;
