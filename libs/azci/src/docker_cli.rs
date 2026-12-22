//! What azci knows of the `docker` program: the verbs, the flags of `docker run`, and what is done with each. The check of a workflow
//! ([`read`]) and the program that a job finds (`docker_run.rs` writes it) are made from these two tables, so they say the same.

use crate::shell::unquote;

/// What a flag of `docker run` does here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// A folder of the job, or a named one, at another place.
    Volume,
    Mount,
    Env,
    EnvFile,
    Folder,
    Entry,
    /// The command reads the input of the step.
    Input,
    /// Nothing to do: there is no other machine that it could be about.
    Nothing,
    /// The namespace of the machine: `host` is refused.
    Space,
    /// Refused, with the reason.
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

/// The reason of the flags that ask for the machine under a container.
pub static KERNEL: &str = "asks for the kernel of the machine; the programs here run in WebAssembly and have none";
static BESIDE: &str = "starts a container that goes on beside the step, which is not here yet";

/// The flags of `docker run`, those of `docker create` and the options of a job's `container` with them.
pub static FLAGS: [Flag; 74] = [
    value("volume", Some('v'), Does::Volume),
    value("mount", None, Does::Mount),
    value("env", Some('e'), Does::Env),
    value("env-file", None, Does::EnvFile),
    value("workdir", Some('w'), Does::Folder),
    value("entrypoint", None, Does::Entry),
    switch("interactive", Some('i'), Does::Input),
    value("pid", None, Does::Space),
    value("ipc", None, Does::Space),
    value("uts", None, Does::Space),
    value("userns", None, Does::Space),
    value("cgroupns", None, Does::Space),
    switch("privileged", None, Does::No(KERNEL)),
    value("cap-add", None, Does::No(KERNEL)),
    value("device", None, Does::No(KERNEL)),
    value("device-cgroup-rule", None, Does::No(KERNEL)),
    value("gpus", None, Does::No(KERNEL)),
    value("runtime", None, Does::No(KERNEL)),
    value("cgroup-parent", None, Does::No(KERNEL)),
    value("volumes-from", None, Does::No("takes the folders of another container; name them with -v")),
    value("volume-driver", None, Does::No("needs a plugin of Docker")),
    switch("detach", Some('d'), Does::No(BESIDE)),
    switch("rm", None, Does::Nothing),
    switch("tty", Some('t'), Does::Nothing),
    switch("init", None, Does::Nothing),
    switch("quiet", Some('q'), Does::Nothing),
    switch("read-only", None, Does::Nothing),
    switch("no-healthcheck", None, Does::Nothing),
    switch("oom-kill-disable", None, Does::Nothing),
    switch("publish-all", Some('P'), Does::Nothing),
    switch("sig-proxy", None, Does::Nothing),
    switch("disable-content-trust", None, Does::Nothing),
    value("name", None, Does::Nothing),
    value("hostname", Some('h'), Does::Nothing),
    value("domainname", None, Does::Nothing),
    value("user", Some('u'), Does::Nothing),
    value("group-add", None, Does::Nothing),
    value("publish", Some('p'), Does::Nothing),
    value("expose", None, Does::Nothing),
    value("network", None, Does::Nothing),
    value("net", None, Does::Nothing),
    value("network-alias", None, Does::Nothing),
    value("add-host", None, Does::Nothing),
    value("dns", None, Does::Nothing),
    value("dns-search", None, Does::Nothing),
    value("dns-option", None, Does::Nothing),
    value("ip", None, Does::Nothing),
    value("platform", None, Does::Nothing),
    value("pull", None, Does::Nothing),
    value("restart", None, Does::Nothing),
    value("label", Some('l'), Does::Nothing),
    value("label-file", None, Does::Nothing),
    value("annotation", None, Does::Nothing),
    value("log-driver", None, Does::Nothing),
    value("log-opt", None, Does::Nothing),
    value("security-opt", None, Does::Nothing),
    value("cap-drop", None, Does::Nothing),
    value("memory", Some('m'), Does::Nothing),
    value("memory-swap", None, Does::Nothing),
    value("memory-reservation", None, Does::Nothing),
    value("cpus", None, Does::Nothing),
    value("cpu-shares", Some('c'), Does::Nothing),
    value("cpuset-cpus", None, Does::Nothing),
    value("pids-limit", None, Does::Nothing),
    value("shm-size", None, Does::Nothing),
    value("tmpfs", None, Does::Nothing),
    value("ulimit", None, Does::Nothing),
    value("sysctl", None, Does::Nothing),
    value("stop-signal", None, Does::Nothing),
    value("stop-timeout", None, Does::Nothing),
    value("cidfile", None, Does::No("writes the id of a container, and there is none")),
    value("attach", Some('a'), Does::No("names the streams of a container one by one; -i gives it the input of the step")),
    value("detach-keys", None, Does::Nothing),
    value("health-cmd", None, Does::Nothing),
];

/// Flags that begin with one of these are accepted: they are about the health of a service, and about limits of a disk.
pub static ACCEPTED: [&str; 3] = ["health-", "blkio-", "device-read-"];

/// What a verb of the `docker` program does here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Run,
    /// The image is looked up: a name without tools is refused before the job goes on.
    Pull,
    /// `docker container run`, `docker image pull`: the next word is the verb.
    Next,
    /// It says what `docker` is here.
    Version,
    /// It succeeds and does nothing.
    Nothing,
    /// It asks for a container by its name, and no container goes on beside a step.
    Container,
    No(&'static str),
}

static PUBLISHES: &str = "sends an image to a registry, and azci publishes no images";
static BUILDS: &str = "builds an image, which is not here yet";
static UNKNOWN: &str = "is not one of the commands that are here: run and pull are";

pub static VERBS: [(&str, Verb); 46] = [
    ("run", Verb::Run),
    ("pull", Verb::Pull),
    ("container", Verb::Next),
    ("image", Verb::Next),
    ("version", Verb::Version),
    ("--version", Verb::Version),
    ("-v", Verb::Version),
    ("info", Verb::Version),
    ("ps", Verb::Nothing),
    ("ls", Verb::Nothing),
    ("images", Verb::Nothing),
    ("rmi", Verb::Nothing),
    ("login", Verb::Nothing),
    ("logout", Verb::Nothing),
    ("network", Verb::Nothing),
    ("volume", Verb::Nothing),
    ("system", Verb::Nothing),
    ("prune", Verb::Nothing),
    ("context", Verb::Nothing),
    ("stop", Verb::Container),
    ("kill", Verb::Container),
    ("rm", Verb::Container),
    ("logs", Verb::Container),
    ("exec", Verb::Container),
    ("inspect", Verb::Container),
    ("wait", Verb::Container),
    ("start", Verb::Container),
    ("restart", Verb::Container),
    ("port", Verb::Container),
    ("top", Verb::Container),
    ("cp", Verb::Container),
    ("create", Verb::No(BESIDE)),
    ("push", Verb::No(PUBLISHES)),
    ("manifest", Verb::No(PUBLISHES)),
    ("build", Verb::No(BUILDS)),
    ("buildx", Verb::No(BUILDS)),
    ("builder", Verb::No(BUILDS)),
    ("tag", Verb::No(BUILDS)),
    ("commit", Verb::No(BUILDS)),
    ("save", Verb::No(BUILDS)),
    ("load", Verb::No(BUILDS)),
    ("import", Verb::No(BUILDS)),
    ("export", Verb::No(BUILDS)),
    ("compose", Verb::No("starts the services of a compose file, which is not here yet")),
    ("swarm", Verb::No("runs a cluster of machines")),
    ("service", Verb::No("runs a cluster of machines")),
];

pub fn verb(word: &str) -> Verb {
    VERBS.iter().find(|(name, _)| *name == word).map_or(Verb::No(UNKNOWN), |(_, verb)| *verb)
}

pub fn flag(long: &str) -> Result<Flag, String> {
    let known = FLAGS.iter().find(|flag| flag.long == long).copied();
    let accepted = || ACCEPTED.iter().any(|start| long.starts_with(start)).then_some(Flag { long: "", short: None, takes: true, does: Does::Nothing });
    known.or_else(accepted).ok_or_else(|| format!("--{long} is not a flag of docker run that is known here"))
}

fn letter(short: char) -> Result<Flag, String> {
    FLAGS.iter().find(|flag| flag.short == Some(short)).copied().ok_or_else(|| format!("-{short} is not a flag of docker run that is known here"))
}

/// The words of a `docker run`, taken apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub image: String,
    /// `--entrypoint`; an empty one takes the program of the image away.
    pub entry: Option<String>,
    pub volumes: Vec<String>,
    pub mounts: Vec<String>,
    pub env: Vec<String>,
    pub env_files: Vec<String>,
    pub folder: String,
    pub input: bool,
    /// The command and its arguments, as written.
    pub words: Vec<String>,
}

fn on(given: Option<&str>, name: &str) -> Result<bool, String> {
    match given {
        None | Some("" | "1" | "t" | "T" | "true" | "TRUE" | "True") => Ok(true),
        Some("0" | "f" | "F" | "false" | "FALSE" | "False") => Ok(false),
        Some(other) => Err(format!("--{name}={other}: true or false")),
    }
}

impl Run {
    fn put(&mut self, flag: Flag, name: &str, value: &str) -> Result<(), String> {
        match flag.does {
            Does::Volume => self.volumes.push(value.to_string()),
            Does::Mount => self.mounts.push(value.to_string()),
            Does::Env => self.env.push(value.to_string()),
            Does::EnvFile => self.env_files.push(value.to_string()),
            Does::Folder => self.folder = value.to_string(),
            Does::Entry => self.entry = Some(value.to_string()),
            Does::Input => self.input = true,
            Does::Nothing => {}
            Does::Space if value == "host" || value.starts_with("container:") => return Err(format!("--{name} {value} {KERNEL}")),
            Does::Space => {}
            Does::No(why) => return Err(format!("--{name} {why}")),
        }
        Ok(())
    }

    /// Reads the words behind `docker run`: the flags, the image, the command. `image`: a `docker run` has one, the options of a job do not.
    pub fn read(words: &[String], image: bool) -> Result<Run, String> {
        let mut run = Run::default();
        let mut rest = words.iter();
        let missing = |name: &str| format!("{name} needs a value");
        while let Some(word) = rest.clone().next().map(|word| unquote(word)) {
            if word == "--" {
                rest.next();
                break;
            }
            if let Some(long) = word.strip_prefix("--") {
                rest.next();
                let (name, given) = long.split_once('=').map_or((long, None), |(name, value)| (name, Some(value)));
                let flag = flag(name)?;
                if flag.takes {
                    let value = match given {
                        Some(value) => value.to_string(),
                        None => rest.next().map(|word| unquote(word).to_string()).ok_or_else(|| missing(word))?,
                    };
                    run.put(flag, name, &value)?;
                } else if on(given, name)? {
                    run.put(flag, name, "")?;
                }
                continue;
            }
            let Some(mut letters) = word.strip_prefix('-').filter(|letters| !letters.is_empty()) else { break };
            rest.next();
            while let Some(short) = letters.chars().next() {
                letters = &letters[short.len_utf8()..];
                let flag = letter(short)?;
                if flag.takes {
                    let value = if letters.is_empty() { rest.next().map(|word| unquote(word).to_string()).ok_or_else(|| missing(&format!("-{short}")))? } else { letters.strip_prefix('=').unwrap_or(letters).to_string() };
                    run.put(flag, flag.long, &value)?;
                    break;
                }
                run.put(flag, flag.long, "")?;
            }
        }
        if image {
            run.image = rest.next().map(|word| unquote(word).to_string()).ok_or("docker run needs the name of an image")?;
            run.words = rest.cloned().collect();
        } else if let Some(word) = rest.next() {
            return Err(format!("{word} is not a flag"));
        }
        Ok(run)
    }
}

/// What a `docker` command of a script is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Run(Box<Run>),
    Pull(String),
    /// It is answered without an image.
    Nothing,
}

/// Reads the words behind `docker`, as a script has them. The error is the line of the refusal.
pub fn read(words: &[String]) -> Result<Asked, String> {
    let Some(first) = words.first().map(|word| unquote(word)) else { return Ok(Asked::Nothing) };
    match verb(first) {
        Verb::Run => Run::read(&words[1..], true).map(|run| Asked::Run(Box::new(run))),
        Verb::Pull => {
            let mut rest = words[1..].iter();
            while let Some(word) = rest.next().map(|word| unquote(word)) {
                if word == PULL_VALUE {
                    rest.next();
                } else if !word.starts_with('-') {
                    return Ok(Asked::Pull(word.to_string()));
                }
            }
            Err("docker pull needs the name of an image".to_string())
        }
        Verb::Next if words.len() > 1 && verb(unquote(&words[1])) != Verb::Next => read(&words[1..]),
        Verb::Next | Verb::Version | Verb::Nothing | Verb::Container => Ok(Asked::Nothing),
        Verb::No(why) => Err(format!("docker {first} {why}")),
    }
}

/// The flag of `docker pull` that takes the next word (`--platform linux/amd64`).
static PULL_VALUE: &str = "--platform";

#[cfg(test)]
#[path = "docker_cli_test.rs"]
mod tests;
