//! Which files `actions/upload-artifact` takes, and their names in the artifact. The lines of `path` are read as its library `@actions/glob` does:
//! `*`, `?` and `[a-z]` in every part, `**` for any number of folders, a folder with all that is in it, `!` for what stays out, and the last line that
//! fits a file decides. The names begin at the last folder that all lines share, up to their first pattern.
//!
//! One thing is stricter here: a link that leads out of the folder of the job is refused, because it names any file of this machine.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use crate::step_place;

/// What becomes of names that begin with a dot (`include-hidden-files`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    LeftOut,
    Taken,
}

/// The files of an artifact: each with its place and its name there.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub files: Vec<(PathBuf, String)>,
    /// Names with a dot that a line fits, and that stay out as on GitHub.
    pub hidden: usize,
    /// Links to folders of the job. GitHub goes into them; here nobody does.
    pub links: usize,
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
            Refused::Link { line, link } => format!("the path {line:?} goes through the link {}, which leads out of the job's folder or to a folder: only files and folders of the job are copied, so name the file itself", link.display()),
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
    /// The real place of `work`.
    inside: PathBuf,
    patterns: Vec<Pattern>,
    hidden: Hidden,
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

    fn walk(&mut self, path: &mut Vec<String>) -> Result<(), Refused> {
        let place = if path.is_empty() { self.work.to_path_buf() } else { self.work.join(path.join("/")) };
        let unreadable = |why: io::Error| Refused::Unreadable(crate::fsio::io_error(&place, &why));
        let meta = match fs::symlink_metadata(&place) {
            Ok(meta) => meta,
            // a line that names a file which nobody made
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(why) => return Err(unreadable(why)),
        };
        let (taken, below) = self.of(path);
        if taken.is_none() && !below {
            return Ok(());
        }
        if path.last().is_some_and(|name| name.starts_with('.')) && self.hidden == Hidden::LeftOut {
            self.chosen.hidden += usize::from(taken.is_some());
            return Ok(());
        }
        if meta.is_dir() {
            let mut names = Vec::new();
            for entry in fs::read_dir(&place).map_err(unreadable)? {
                let name = entry.map_err(unreadable)?.file_name();
                let name = name.into_string().map_err(|name| Refused::Unreadable(format!("{}: a name that is no UTF-8: {}", place.display(), name.to_string_lossy())))?;
                if !step_place::is_ours(&name) {
                    names.push(name);
                }
            }
            names.sort_unstable();
            for name in names {
                path.push(name);
                self.walk(path)?;
                path.pop();
            }
            return Ok(());
        }
        if meta.file_type().is_symlink() {
            let real = place.canonicalize();
            let within = real.as_ref().is_ok_and(|real| real.starts_with(&self.inside));
            let folder = real.as_ref().is_ok_and(|real| real.is_dir());
            match taken {
                // on the way to something: GitHub looks into the folder
                None => {
                    self.chosen.links += usize::from(folder);
                    return Ok(());
                }
                Some(_) if within && !folder => {}
                Some(at) => return Err(Refused::Link { line: self.patterns[at].line.clone(), link: place }),
            }
        }
        if taken.is_some() {
            self.chosen.files.push((place, path.join("/")));
        }
        Ok(())
    }
}

/// The files that these lines take out of the folder `work`.
pub fn choose(work: &Path, lines: &[String], hidden: Hidden) -> Result<Chosen, Refused> {
    let lines = lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty() && !line.starts_with('#'));
    let patterns = lines.map(Pattern::read).collect::<Result<Vec<_>, _>>()?;
    let mut starts: Vec<(Vec<String>, &str)> = patterns.iter().filter(|pattern| pattern.kind == Kind::Takes).map(|pattern| (pattern.start(), pattern.line.as_str())).collect();
    for (start, line) in &starts {
        // the last part is looked at by the walk: a link to a file of the job is that file
        let before = start.split_last().map_or(&[][..], |(_, before)| before);
        if let Some(link) = step_place::link_on_the_way(work, &before.join("/")) {
            return Err(Refused::Link { line: line.to_string(), link });
        }
    }
    // a place inside another one is searched with that one
    let all: BTreeSet<Vec<String>> = starts.iter().map(|(start, _)| start.clone()).collect();
    starts.retain(|(start, _)| !(0..start.len()).any(|most| all.contains(&start[..most])));
    let starts: BTreeSet<Vec<String>> = starts.into_iter().map(|(start, _)| start).collect();
    let inside = work.canonicalize().map_err(|why| Refused::Unreadable(crate::fsio::io_error(work, &why)))?;
    let mut search = Search { work, inside, patterns, hidden, chosen: Chosen::default() };
    // a pattern behind a link to a folder: the search would begin outside
    for start in &starts {
        let place = work.join(start.join("/"));
        let link = !start.is_empty() && fs::symlink_metadata(&place).is_ok_and(|meta| meta.file_type().is_symlink()) && place.is_dir();
        if let Some(pattern) = search.patterns.iter().find(|pattern| link && pattern.kind == Kind::Takes && pattern.start() == *start) {
            return Err(Refused::Link { line: pattern.line.clone(), link: place });
        }
        search.walk(&mut start.clone())?;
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
