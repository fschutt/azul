//! Which files `actions/upload-artifact` takes, and their names in the artifact. The lines of `path` are read as its library `@actions/glob` does:
//! `*`, `?` and `[a-z]` in every part, `**` for any number of folders, a folder with all that is in it, `!` for what stays out, and the last line that
//! fits a file decides. The names begin at the last folder that all lines share, up to their first pattern.
//!
//! A link is the file or the folder that it names, for the steps of the job: in a guest `/work` is the folder of the job. One thing is stricter
//! here: a link that leads out of that folder is not followed, because it can name any file of this machine.

use std::{
    collections::{BTreeSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::step_place;

/// The most links that lead on to the next one; Linux takes as many.
const MOST_HOPS: usize = 40;
/// The most names that are looked at: folders that link to each other have more ways through them than anybody waits for.
const MOST_NAMES: usize = 2_000_000;
/// Folders of a system: in a guest and in a box they hold what came with it. What a step puts into a system goes to `/opt` and [`LOCAL`].
static SYSTEM: [&str; 9] = ["/bin", "/dev", "/etc", "/lib", "/lib64", "/proc", "/sbin", "/sys", "/usr"];
const LOCAL: &str = "/usr/local";

/// How the steps of a job see its folder: a link that one of them made can begin with that name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seen {
    /// At its place on this machine.
    Here,
    /// Under this name, beside files that are not the ones of this machine.
    At(PathBuf),
}

/// What becomes of names that begin with a dot (`include-hidden-files`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hidden {
    LeftOut,
    Taken,
}

/// The files of an artifact: each with its real place, which has no link on its way, and its name there.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub files: Vec<(PathBuf, String)>,
    /// Names with a dot that a line fits, and that stay out as on GitHub.
    pub hidden: usize,
    /// Links that a line fits and that name nothing: they stay out as on GitHub.
    pub broken: usize,
    /// Links to a folder out of the job's folder, where a line could take something. GitHub goes into them; here nobody does.
    pub outside: Vec<PathBuf>,
    /// Links on the way of a line to what came with the system of a guest or a box: nobody looks there either.
    pub system: usize,
}

/// Where a path leads, with every link on its way followed as a step of the job would.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Leads {
    /// To this place in the folder of the job. It has no link in it.
    To(Vec<String>),
    /// To nothing.
    Nowhere,
    /// Out of the folder of the job, or to what azci keeps there.
    Out(Outside),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outside {
    /// To a folder, or to a place that is not one of this machine: nobody looks at it.
    Folder,
    /// To what came with the system of a guest or a box: a program, or a folder of it.
    System,
    /// To a file of this machine: nothing is behind it.
    File,
}

/// Why nothing is taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotBelow(String),
    OfAzci(String),
    Link { line: String, link: PathBuf },
    Unreadable(String),
}

impl Refused {
    pub fn text(&self) -> String {
        match self {
            Refused::NotBelow(line) => format!("the path {line:?} is not a path below the job's folder"),
            Refused::OfAzci(line) => format!("the path {line:?} is in the folder that azci uses for the home and the temporary files of the job: it is outside of the workspace on GitHub"),
            Refused::Link { line, link } => format!("the path {line:?} goes through the link {}, which leads out of the job's folder: only files of the job are copied, so let a step copy them into it", link.display()),
            Refused::Unreadable(why) => why.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Takes,
    LeavesOut,
}

/// One line of `path`.
#[derive(Clone, Debug)]
struct Pattern {
    kind: Kind,
    line: String,
    parts: Vec<String>,
}

/// How a pattern fits a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    No,
    /// Something below this folder can fit.
    Below,
    /// The path or a folder that it is in.
    Whole,
}

/// One sign of a part of a pattern.
enum Sign {
    Any,
    One,
    Is(char),
    /// `[a-z]`, and with `true` `[!a-z]`.
    Of(bool, Vec<(char, char)>),
}

fn signs(part: &str) -> Vec<Sign> {
    let text: Vec<char> = part.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            '*' => out.push(Sign::Any),
            '?' => out.push(Sign::One),
            '\\' if at + 1 < text.len() => {
                at += 1;
                out.push(Sign::Is(text[at]));
            }
            '[' => {
                let not = matches!(text.get(at + 1), Some('!' | '^'));
                let first = at + 1 + usize::from(not);
                // a `]` in the first place is one of the letters; without an end the bracket is a letter itself
                match text.iter().enumerate().skip(first + 1).find(|(_, sign)| **sign == ']') {
                    None => out.push(Sign::Is('[')),
                    Some((end, _)) => {
                        let mut ranges = Vec::new();
                        let mut from = first;
                        while from < end {
                            if from + 2 < end && text[from + 1] == '-' {
                                ranges.push((text[from], text[from + 2]));
                                from += 3;
                            } else {
                                ranges.push((text[from], text[from]));
                                from += 1;
                            }
                        }
                        out.push(Sign::Of(not, ranges));
                        at = end;
                    }
                }
            }
            sign => out.push(Sign::Is(sign)),
        }
        at += 1;
    }
    out
}

/// Whether a name fits one part of a pattern.
fn part_fits(part: &str, name: &str) -> bool {
    let (signs, name) = (signs(part), name.chars().collect::<Vec<_>>());
    let (mut sign, mut letter) = (0, 0);
    // the last `*`, and the letter that it goes on from
    let mut star: Option<(usize, usize)> = None;
    while letter < name.len() {
        let fits = match signs.get(sign) {
            Some(Sign::Any) => {
                star = Some((sign, letter));
                sign += 1;
                continue;
            }
            Some(Sign::One) => true,
            Some(Sign::Is(one)) => *one == name[letter],
            Some(Sign::Of(not, ranges)) => ranges.iter().any(|(from, to)| (*from..=*to).contains(&name[letter])) != *not,
            None => false,
        };
        match (fits, star) {
            (true, _) => (sign, letter) = (sign + 1, letter + 1),
            (false, Some((at, from))) => {
                star = Some((at, from + 1));
                (sign, letter) = (at + 1, from + 1);
            }
            (false, None) => return false,
        }
    }
    signs[sign..].iter().all(|sign| matches!(sign, Sign::Any))
}

fn is_literal(part: &str) -> bool {
    !part.contains(['*', '?', '['])
}

/// The parts of a path, without `.` and empty ones.
fn parts_of(path: &str) -> Vec<String> {
    path.split('/').filter(|part| !part.is_empty() && *part != ".").map(str::to_string).collect()
}

impl Pattern {
    fn read(line: &str) -> Result<Pattern, Refused> {
        let (kind, path) = match line.strip_prefix('!') {
            Some(rest) => (Kind::LeavesOut, rest.trim_start()),
            None => (Kind::Takes, line),
        };
        if !crate::job_run::plain_relative(path) || path.starts_with('~') {
            return Err(Refused::NotBelow(line.to_string()));
        }
        let parts = parts_of(path);
        if kind == Kind::Takes && parts.iter().any(|part| step_place::is_ours(part)) {
            return Err(Refused::OfAzci(line.to_string()));
        }
        Ok(Pattern { kind, line: line.to_string(), parts })
    }

    /// The path before the first pattern: where the search begins.
    fn start(&self) -> Vec<String> {
        self.parts.iter().take_while(|part| is_literal(part)).cloned().collect()
    }

    fn fit(&self, path: &[String]) -> Fit {
        // the places in the pattern that the path can have come to
        let mut at = BTreeSet::from([0]);
        self.over_folders(&mut at);
        for name in path {
            if at.contains(&self.parts.len()) {
                return Fit::Whole;
            }
            let mut next = BTreeSet::new();
            for place in at {
                if self.parts[place] == "**" {
                    next.insert(place);
                } else if part_fits(&self.parts[place], name) {
                    next.insert(place + 1);
                }
            }
            at = next;
            self.over_folders(&mut at);
        }
        if at.contains(&self.parts.len()) {
            Fit::Whole
        } else if at.is_empty() {
            Fit::No
        } else {
            Fit::Below
        }
    }

    /// `**` is no folder too.
    fn over_folders(&self, at: &mut BTreeSet<usize>) {
        for place in 0..self.parts.len() {
            if at.contains(&place) && self.parts[place] == "**" {
                at.insert(place + 1);
            }
        }
    }
}

/// The lines of `path`.
struct Search<'a> {
    work: &'a Path,
    seen: Seen,
    /// The names of `work` for a step.
    roots: Vec<PathBuf>,
    patterns: Vec<Pattern>,
    hidden: Hidden,
    names: usize,
    chosen: Chosen,
}

impl Search<'_> {
    /// The line that takes the path, by its place in the list, and whether something below the path can be taken.
    fn of(&self, path: &[String]) -> (Option<usize>, bool) {
        let mut taken = None;
        let mut below = false;
        for (at, pattern) in self.patterns.iter().enumerate() {
            match (pattern.kind, pattern.fit(path)) {
                (Kind::Takes, Fit::Whole) => (taken, below) = (Some(at), true),
                (Kind::Takes, Fit::Below) => below = true,
                (Kind::LeavesOut, Fit::Whole) => taken = None,
                (Kind::Takes, Fit::No) | (Kind::LeavesOut, Fit::No | Fit::Below) => {}
            }
        }
        (taken, below)
    }

    /// The line that spells out this path before its first pattern.
    fn naming(&self, path: &[String]) -> Option<&Pattern> {
        self.patterns.iter().find(|pattern| pattern.kind == Kind::Takes && pattern.start().starts_with(path))
    }

    fn at(&self, path: &[String]) -> PathBuf {
        path.iter().fold(self.work.to_path_buf(), |at, name| at.join(name))
    }

    /// What stands at the end of a path that leads out. `target`: the full path that a link on its way names; `None` when it climbs out.
    fn outside(&self, path: &[String], target: Option<&Path>) -> Outside {
        // the python of a venv is a link to a program: one that is installed is no folder whose files are missing
        let program = |target: &Path| target.parent().is_some_and(|folder| folder.ends_with("bin") || folder.ends_with("sbin"));
        let installed = |target: &Path| target.starts_with(LOCAL) || target.starts_with("/opt");
        let of_system = |target: &Path| if installed(target) { program(target) } else { SYSTEM.iter().any(|folder| target.starts_with(folder)) };
        match &self.seen {
            Seen::Here if self.at(path).is_dir() => Outside::Folder,
            Seen::Here => Outside::File,
            Seen::At(_) if target.is_some_and(of_system) => Outside::System,
            Seen::At(_) => Outside::Folder,
        }
    }

    /// Follows the path from the folder of the job.
    fn leads(&self, path: &[String]) -> Result<Leads, Refused> {
        let mut ahead: VecDeque<String> = path.iter().cloned().collect();
        let mut done: Vec<String> = Vec::new();
        let mut hops = 0;
        while let Some(name) = ahead.pop_front() {
            if name == ".." {
                if done.pop().is_none() {
                    return Ok(Leads::Out(self.outside(path, None)));
                }
                continue;
            }
            done.push(name);
            let place = self.at(&done);
            let failed = |why: io::Error| Refused::Unreadable(crate::fsio::io_error(&place, &why));
            match fs::symlink_metadata(&place) {
                Ok(meta) if meta.file_type().is_symlink() => {}
                Ok(_) => continue,
                Err(why) if matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(Leads::Nowhere),
                Err(why) => return Err(failed(why)),
            }
            hops += 1;
            if hops > MOST_HOPS {
                return Err(Refused::Unreadable(format!("{}: a link that leads back to itself", self.at(path).display())));
            }
            let target = fs::read_link(&place).map_err(failed)?;
            done.pop();
            let rest = if target.is_absolute() {
                let Some(rest) = self.roots.iter().find_map(|root| target.strip_prefix(root).ok()) else {
                    return Ok(Leads::Out(self.outside(path, Some(&target))));
                };
                done.clear();
                rest
            } else {
                &target
            };
            let Some(rest) = rest.to_str() else {
                return Err(Refused::Unreadable(format!("{}: a link to a name that is no UTF-8", place.display())));
            };
            for part in parts_of(rest).into_iter().rev() {
                ahead.push_front(part);
            }
        }
        if done.iter().any(|name| step_place::is_ours(name)) {
            return Ok(Leads::Out(Outside::Folder));
        }
        Ok(Leads::To(done))
    }

    /// Looks at `path`, which is at the real place `real`. `above`: the real places of the folders that it is in, so that a link to one of them ends
    /// the way, as on GitHub.
    fn walk(&mut self, path: &mut Vec<String>, mut real: Vec<String>, above: &mut Vec<Vec<String>>) -> Result<(), Refused> {
        let (taken, below) = self.of(path);
        if taken.is_none() && !below {
            return Ok(());
        }
        self.names += 1;
        if self.names > MOST_NAMES {
            return Err(Refused::Unreadable(format!("the lines of `path` lead through more than {MOST_NAMES} names")));
        }
        let mut place = self.at(&real);
        let look = |place: &Path| match fs::symlink_metadata(place) {
            Ok(meta) => Ok(Some(meta)),
            // a line that names a file which nobody made
            Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(why) => Err(Refused::Unreadable(crate::fsio::io_error(place, &why))),
        };
        let Some(mut meta) = look(&place)? else { return Ok(()) };
        if path.last().is_some_and(|name| name.starts_with('.')) && self.hidden == Hidden::LeftOut {
            self.chosen.hidden += usize::from(taken.is_some());
            return Ok(());
        }
        if meta.file_type().is_symlink() {
            match (self.leads(&real)?, taken) {
                (Leads::To(there), _) => {
                    (real, place) = (there.clone(), self.at(&there));
                    let Some(there) = look(&place)? else { return Ok(()) };
                    meta = there;
                }
                (Leads::Nowhere, _) => {
                    self.chosen.broken += usize::from(taken.is_some());
                    return Ok(());
                }
                (Leads::Out(_), Some(at)) => return Err(Refused::Link { line: self.patterns[at].line.clone(), link: self.at(path) }),
                (Leads::Out(outside), None) => {
                    // `link/*` goes through the link as `link/file` does
                    if let Some(pattern) = self.naming(path) {
                        return Err(Refused::Link { line: pattern.line.clone(), link: self.at(path) });
                    }
                    match outside {
                        Outside::Folder => self.chosen.outside.push(self.at(path)),
                        Outside::System => self.chosen.system += 1,
                        Outside::File => {}
                    }
                    return Ok(());
                }
            }
        }
        if meta.is_dir() {
            if above.contains(&real) {
                return Ok(());
            }
            let unreadable = |why: io::Error| Refused::Unreadable(crate::fsio::io_error(&place, &why));
            let mut names = Vec::new();
            for entry in fs::read_dir(&place).map_err(unreadable)? {
                let name = entry.map_err(unreadable)?.file_name();
                let name = name.into_string().map_err(|name| Refused::Unreadable(format!("{}: a name that is no UTF-8: {}", place.display(), name.to_string_lossy())))?;
                if !step_place::is_ours(&name) {
                    names.push(name);
                }
            }
            names.sort_unstable();
            above.push(real);
            for name in names {
                let inner = above.last().into_iter().flatten().chain([&name]).cloned().collect();
                path.push(name);
                self.walk(path, inner, above)?;
                path.pop();
            }
            above.pop();
            return Ok(());
        }
        if taken.is_some() {
            self.chosen.files.push((place, path.join("/")));
        }
        Ok(())
    }
}

/// The files that these lines take out of the folder `work`.
pub fn choose(work: &Path, lines: &[String], hidden: Hidden, seen: Seen) -> Result<Chosen, Refused> {
    let lines = lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty() && !line.starts_with('#'));
    let patterns = lines.map(Pattern::read).collect::<Result<Vec<_>, _>>()?;
    let mut starts: BTreeSet<Vec<String>> = patterns.iter().filter(|pattern| pattern.kind == Kind::Takes).map(Pattern::start).collect();
    // a place inside another one is searched with that one
    let all = starts.clone();
    starts.retain(|start| !(0..start.len()).any(|most| all.contains(&start[..most])));
    let roots = match &seen {
        Seen::At(name) => vec![name.clone()],
        Seen::Here => vec![work.to_path_buf(), work.canonicalize().map_err(|why| Refused::Unreadable(crate::fsio::io_error(work, &why)))?],
    };
    let mut search = Search { work, seen, roots, patterns, hidden, names: 0, chosen: Chosen::default() };
    for start in &starts {
        // the last part is looked at by the walk
        let (before, last) = start.split_last().map_or((&[][..], None), |(last, before)| (before, Some(last.clone())));
        let real: Vec<String> = match search.leads(before)? {
            Leads::To(there) => there.into_iter().chain(last).collect(),
            Leads::Nowhere => continue,
            Leads::Out(_) => {
                let line = search.patterns.iter().find(|pattern| pattern.kind == Kind::Takes && pattern.start() == *start).map(|pattern| pattern.line.clone()).unwrap_or_default();
                let link = step_place::link_on_the_way(work, &before.join("/")).unwrap_or_else(|| search.at(before));
                return Err(Refused::Link { line, link });
            }
        };
        search.walk(&mut start.clone(), real, &mut Vec::new())?;
    }
    let mut chosen = search.chosen;
    let mut shared: Vec<String> = starts.iter().cloned().reduce(|a, b| a.iter().zip(&b).take_while(|(a, b)| a == b).map(|(a, _)| a.clone()).collect()).unwrap_or_default();
    if let [(_, name)] = &chosen.files[..] {
        if parts_of(name) == shared {
            // the one file that the one line names: its name alone
            shared.pop();
        }
    }
    for (_, name) in &mut chosen.files {
        *name = parts_of(name)[shared.len()..].join("/");
    }
    Ok(chosen)
}

#[cfg(test)]
#[path = "upload_paths_test.rs"]
mod tests;
