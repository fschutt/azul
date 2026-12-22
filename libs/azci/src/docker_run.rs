//! `docker run IMAGE COMMAND` in a step, without Docker: the job finds a program `docker` (a function of its shell, which the shells it starts
//! have too) that runs the command on the tools of the store. The text of that function is written here from the tables of `docker_cli.rs`
//! and `docker_image.rs`, which the check of a workflow reads as well.
//!
//! The command runs in the guest of the step and gives no more rights than the step has. It gets the variables that the flags name and no
//! others, the folder of `-w`, and each `-v` as a link to the folder of the job or to a named volume, which is a folder that the steps of the
//! job share. What the guest cannot do is refused with one line and exit code 125, as Docker ends when it cannot start a container.

use std::{collections::BTreeSet, fmt::Write as _, fs, path::Path};

use crate::{
    docker_cli::{self, Asked, Does, Run, Verb},
    docker_image::{self, Image, Row, Table},
    job_run::plain_relative,
    shell::{self, Command, Shell},
};

/// Below the folder of the job: the text of the functions, the folders of the named volumes, and what is to be told of a run.
pub static FILE: &str = ".azci-job/docker.sh";
static VOLUMES: &str = ".azci-job/volumes";
pub static NOTES: &str = ".azci-job/docker.notes";
/// What was refused in a step, one line for each.
pub static REFUSED: &str = ".azci-job/docker.refused";
/// The programs that the functions stand for.
static NAMES: [&str; 2] = ["docker", "podman"];
/// Every function of the text: the shells that a step starts get them, a command in a container does not.
static FUNCTIONS: [&str; 18] = [
    "docker",
    "podman",
    "azci_docker_no",
    "azci_docker_note",
    "azci_docker_what",
    "azci_docker_letter",
    "azci_docker_put",
    "azci_docker_flags",
    "azci_docker_volume",
    "azci_docker_mount",
    "azci_docker_env",
    "azci_docker_image",
    "azci_docker_run",
    "azci_docker_start",
    "azci_docker_pull",
    "azci_docker_idle",
    "azci_docker_none",
    "azci_docker_job",
];
const DEEPEST_SCRIPT: usize = 2;
const LARGEST_SCRIPT: u64 = 1 << 20;

/// Whether a command is `docker` or `podman`.
pub fn is_docker(command: &Command) -> bool {
    NAMES.contains(&shell::program_base(&command.program))
}

/// Whether a script, or a script of the checkout that it starts, calls `docker`.
pub fn calls_docker(root: &Path, script: &str, kind: Shell) -> bool {
    calls_at(root, script, kind, 0)
}

fn calls_at(root: &Path, script: &str, kind: Shell, depth: usize) -> bool {
    shell::commands(script, kind).iter().any(|command| {
        if is_docker(command) || command.wrappers.iter().any(|wrapper| NAMES.contains(&wrapper.as_str())) {
            return true;
        }
        let word = if matches!(command.program.as_str(), "bash" | "sh" | "source" | ".") { command.args.iter().find(|word| !word.starts_with('-')) } else { Some(&command.program) };
        let Some(file) = word.map(|word| shell::unquote(word)).filter(|word| depth < DEEPEST_SCRIPT && word.contains(['/', '.']) && plain_relative(word)) else { return false };
        crate::fsio::read_text_capped(&root.join(file), LARGEST_SCRIPT).is_ok_and(|text| calls_at(root, &text, kind, depth + 1))
    })
}

/// What a `docker` command of a script needs, before it runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// Tools of the store.
    pub tools: Vec<String>,
    /// The commands that run, with those inside a `bash -c`.
    pub commands: Vec<Command>,
    /// Another version than the image asks for.
    pub note: Option<String>,
    /// The name of the image is made up when the script runs.
    pub open: Option<String>,
}

fn is_open(word: &str) -> bool {
    word.contains(['$', '`'])
}

/// The program and the arguments that a run starts, as the function does it.
pub fn started(row: &Row, run: &Run) -> Vec<String> {
    let mut words = run.words.clone();
    match &run.entry {
        Some(entry) if entry.is_empty() => {}
        Some(entry) => words.insert(0, entry.clone()),
        None => {
            if words.is_empty() {
                words = row.command.clone();
            }
            if !row.first.is_empty() && (row.always || words.first().is_some_and(|word| word.starts_with('-'))) {
                words.insert(0, row.first.clone());
            }
        }
    }
    if let Some(name) = words.first().and_then(|first| row.alias.get(first)).cloned() {
        words[0] = name;
    }
    words
}

/// The ways a script names the folder of the job.
static HERE: [&str; 8] = [".", "./", "$PWD", "${PWD}", "$(pwd)", "`pwd`", "$GITHUB_WORKSPACE", "${GITHUB_WORKSPACE}"];

/// The words of a command with the paths of the container that are files of the checkout named as such: `/app/run.sh` is `run.sh` under
/// `-v $PWD:/app`.
fn in_checkout(run: &Run, words: Vec<String>) -> Vec<String> {
    let folders: Vec<(String, String)> = run
        .volumes
        .iter()
        .filter_map(|volume| {
            // the text `$(pwd)` holds no `:`
            let (from, to) = volume.split_once(':')?;
            let to = to.split(':').next()?.trim_end_matches('/');
            let from = shell::unquote(from);
            let here = HERE.iter().find(|here| from == **here || from.strip_prefix(**here).is_some_and(|rest| rest.starts_with('/') || here.ends_with('/')))?;
            let below = from[here.len()..].trim_matches('/');
            Some((format!("{to}/"), if below.is_empty() { "./".to_string() } else { format!("./{below}/") }))
        })
        .collect();
    words.into_iter().map(|word| folders.iter().find_map(|(to, from)| word.strip_prefix(to.as_str()).map(|rest| format!("{from}{rest}"))).unwrap_or(word)).collect()
}

/// What a `docker` command needs, or the line that refuses it. The words are those of the script, with their quotes.
pub fn needs(table: &Table, command: &Command) -> Result<Needs, String> {
    let (name, run) = match docker_cli::read(&command.args)? {
        Asked::Nothing => return Ok(Needs::default()),
        Asked::Pull(image) => (image, None),
        Asked::Run(run) => (run.image.clone(), Some(run)),
    };
    if is_open(&name) {
        return Ok(Needs { open: Some(name), ..Needs::default() });
    }
    let image = Image::parse(&name)?;
    let row = table.row(&image)?;
    let note = table.note(row, &image);
    if let Some(note) = note.as_ref().filter(|_| table.strict_tags) {
        return Err(format!("{note}, and strict_tags asks for the version of the tag"));
    }
    let mut commands = run.map(|run| shell::commands(&in_checkout(&run, started(row, &run)).join(" "), Shell::Bash)).unwrap_or_default();
    // `bash -c 'TEXT'`: what the text starts
    let inner: Vec<Command> = commands
        .iter()
        .filter(|command| matches!(shell::program_base(&command.program), "bash" | "sh"))
        .filter_map(|command| {
            let at = command.args.iter().position(|word| word.len() > 1 && word.starts_with('-') && !word.starts_with("--") && word.ends_with('c'))?;
            command.args.get(at + 1)
        })
        .flat_map(|text| shell::commands(shell::unquote(text), Shell::Bash))
        .collect();
    commands.extend(inner);
    Ok(Needs { tools: row.tools.clone(), commands, note, open: None })
}

/// The tools that stand in for the image of a job (`container:`), and the note about its version.
pub fn of_job(table: &Table, image: &str, options: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    Run::read(options, false).map_err(|why| format!("the options of the container: {why}"))?;
    let image = Image::parse(image)?;
    let row = table.row(&image)?;
    let note = table.note(row, &image);
    if let Some(note) = note.as_ref().filter(|_| table.strict_tags) {
        return Err(format!("{note}, and strict_tags asks for the version of the tag"));
    }
    Ok((row.tools.clone(), note))
}

/// Reads one of the two files that the runs of a step write ([`NOTES`], [`REFUSED`]), and empties it: each line once. A link in its place is a
/// line of its own: the step did that, and nothing is known of its runs.
pub fn take_lines(work: &Path, file: &str) -> Vec<String> {
    if crate::step_place::link_on_the_way(work, file).is_some() {
        return vec![format!("{file} is a link")];
    }
    let file = work.join(file);
    let text = crate::fsio::read_text_capped(&file, 64 << 10).unwrap_or_default();
    let _ = fs::remove_file(&file);
    let mut seen = BTreeSet::new();
    text.lines().filter(|line| !line.is_empty() && seen.insert(line.to_string())).take(8).map(|line| crate::textfmt::cut(line, 300)).collect()
}

fn word_of(does: Does) -> &'static str {
    match does {
        Does::Volume => "volume",
        Does::Mount => "mount",
        Does::Env => "env",
        Does::EnvFile => "file",
        Does::Folder => "folder",
        Does::Entry => "entry",
        Does::Input => "input",
        Does::Nothing => "nothing",
        Does::Space => "space",
        Does::No(_) => "no",
    }
}

/// The arms of a `case` that say of a long flag whether it takes a word and what it does.
fn flag_arms() -> String {
    let mut out = String::new();
    for flag in &docker_cli::FLAGS {
        let why = match flag.does {
            Does::No(why) => format!(" azci_why={}", shell::quote(why)),
            _ => String::new(),
        };
        let _ = writeln!(out, "    {}) azci_takes={} azci_does={}{why} ;;", flag.long, u8::from(flag.takes), word_of(flag.does));
    }
    let accepted: Vec<String> = docker_cli::ACCEPTED.iter().map(|start| format!("{start}*")).collect();
    let _ = writeln!(out, "    {}) azci_takes=1 azci_does=nothing ;;", accepted.join("|"));
    out
}

fn letter_arms() -> String {
    docker_cli::FLAGS.iter().filter_map(|flag| Some(format!("    {}) azci_flag={} ;;\n", flag.short?, flag.long))).collect()
}

fn verb_arms() -> String {
    let mut out = String::new();
    for (name, verb) in &docker_cli::VERBS {
        let act = match verb {
            Verb::Run => "azci_docker_run \"$@\"".to_string(),
            Verb::Pull => "azci_docker_pull \"$@\"".to_string(),
            Verb::Next => "docker \"$@\"".to_string(),
            Verb::Version => "echo 'docker of azci: runs commands on the tools of the store'".to_string(),
            Verb::Nothing => "azci_docker_idle \"$azci_verb\" \"$@\"".to_string(),
            Verb::Container => "azci_docker_none \"$azci_verb\" \"$@\"".to_string(),
            Verb::No(why) => format!("azci_docker_no {}", shell::quote(&format!("docker {name} {why}"))),
        };
        let _ = writeln!(out, "    {name}) {act} ;;");
    }
    out
}

/// The arms that say what stands in for an image. The names hold letters, digits, `._-/` and `*` only.
fn image_arms(table: &Table) -> String {
    let list = |words: &[String]| words.iter().map(|word| shell::quote(word)).collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for row in &table.rows {
        // the shell looks a name up together with its tag, `node:20`
        let names = row.names.iter().map(|name| format!("{name}:{}", if row.tag.is_empty() { "*" } else { &row.tag })).collect::<Vec<_>>().join("|");
        if !row.refused.is_empty() {
            let _ = writeln!(out, "    {names}) azci_docker_no \"the image $1 is not run: \"{}; return ;;", shell::quote(&row.refused));
            continue;
        }
        let env: Vec<String> = row.env.iter().map(|(name, value)| format!("{name}={value}")).collect();
        let alias: Vec<String> = row.alias.iter().map(|(from, to)| format!("{from}={to}")).collect();
        let _ = writeln!(
            out,
            "    {names}) azci_tools={} azci_have={} azci_first={} azci_always={} azci_base={} azci_alias={} azci_default=({}) azci_own=({}) ;;",
            shell::quote(&row.tools.join(" and ")),
            shell::quote(&row.version),
            shell::quote(&row.first),
            if row.always { "1" } else { "''" },
            shell::quote(if row.folder.is_empty() { "/" } else { &row.folder }),
            shell::quote(&alias.join(" ")),
            list(&row.command),
            list(&env),
        );
    }
    out
}

/// The functions. Their variables begin with `azci_`, they work under `set -eu` of the script that calls them, and they print to the errors.
static TEXT: &str = include_str!("docker_run.sh");

/// The text that a step sources before its script.
pub fn functions(table: &Table) -> String {
    let registries: Vec<String> = docker_image::registries().iter().map(|registry| shell::quote(registry)).collect();
    TEXT.replace("@FLAGS@\n", &flag_arms())
        .replace("@LETTERS@\n", &letter_arms())
        .replace("@VERBS@\n", &verb_arms())
        .replace("@IMAGES@\n", &image_arms(table))
        .replace("@REGISTRIES@", &registries.join(" "))
        .replace("@STRICT@", if table.strict_tags { "1" } else { "''" })
        .replace("@OWN@", docker_image::OWN)
        .replace("@KERNEL@", docker_cli::KERNEL)
        .replace("@VOLUMES@", VOLUMES)
        .replace("@NOTES@", NOTES)
        .replace("@REFUSED@", REFUSED)
        .replace("@PATH@", crate::action_live::GUEST_PATH)
        .replace("@FUNCTIONS@", &FUNCTIONS.join(" "))
}

#[cfg(test)]
#[path = "docker_run_test.rs"]
mod tests;
