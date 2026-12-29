//! What an open call may be asked for: the numbers and flags of its arguments, from `details.txt`. A value that does not stand there is refused, also one that
//! only a newer kernel knows.

use std::collections::{BTreeMap, BTreeSet};

use crate::{answer, argument, part_of, Step, Who, ABOVE, AND, ANY_BIT, EQUAL, JUMP, LOAD, NOT_ON_THIS_DISK, NO_SUCH_OPTION, NO_SUCH_REQUEST, NO_SUCH_SETTING, REFUSED};

static DETAILS: &str = include_str!("details.txt");
static KNOWN: &str = include_str!("kernel.txt");

/// The first and the last of a row of numbers.
type Row = (u32, u32);

/// What is asked of one argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Detail {
    /// It has one of these numbers. Example: the command of `fcntl`.
    Among(Vec<Row>),
    /// It has no other bit. Example: the flags of `accept4`.
    Bits(u32),
    /// The bits of the mask have one of these numbers. Example: the operation of `futex`, without its two flags.
    Field(u32, Vec<Row>),
    /// The argument has one of the first numbers, and the next argument one of those that belong to it. Example: the level and the name of `setsockopt`.
    Pairs(Vec<(u32, Vec<Row>)>),
    /// `lib.rs` looks at it.
    InCode,
    /// It stands in the memory of the program, where no filter can look. The list says what bounds the call instead.
    BehindAPointer,
}

/// Who hears of a value that is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    ByTheWatch,
    /// The programs ask for it by habit and go on without.
    ByNobody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) argument: u32,
    pub(crate) detail: Detail,
    heard: Heard,
}

fn number(word: &str) -> Option<u32> {
    word.strip_prefix("0x").map_or_else(|| word.parse(), |hex| u32::from_str_radix(hex, 16)).ok()
}

/// `0-17,36` as rows in rising order.
fn rows(words: &str) -> Option<Vec<Row>> {
    let row = |word: &str| match word.split_once('-') {
        Some((first, last)) => Some((number(first)?, number(last)?)).filter(|(first, last)| first < last),
        None => number(word).map(|one| (one, one)),
    };
    words.split(',').map(row).collect()
}

fn read(line: &str) -> Option<Line> {
    let mut words: Vec<&str> = line.split(' ').skip(1).collect();
    let heard = if words.last() == Some(&"quiet") {
        words.pop();
        Heard::ByNobody
    } else {
        Heard::ByTheWatch
    };
    let detail = match words.get(1..)? {
        ["among", values] => Detail::Among(rows(values)?),
        ["bits", mask] => Detail::Bits(number(mask)?),
        ["field", mask, values] => Detail::Field(number(mask)?, rows(values)?),
        ["pairs", pairs @ ..] => Detail::Pairs(pairs.iter().map(|pair| pair.split_once(':').and_then(|(level, names)| Some((number(level)?, rows(names)?)))).collect::<Option<_>>()?),
        ["code"] => Detail::InCode,
        ["pointer", _, ..] => Detail::BehindAPointer,
        _ => return None,
    };
    let first = match (words[0].split_once('+'), &detail) {
        (Some((first, second)), Detail::Pairs(_)) => number(first).filter(|first| number(second) == Some(first + 1))?,
        (Some(_), _) | (None, Detail::Pairs(_)) => return None,
        (None, _) => number(words[0])?,
    };
    (first < 6).then_some(Line { argument: first, detail, heard })
}

/// The lines of the list for one kind of process, read once for the whole filter.
pub(crate) struct Table {
    who: Who,
    /// By the name of the call. `None`: one of its lines cannot be read, and every value is refused.
    lines: BTreeMap<&'static str, Option<Vec<Line>>>,
    /// The arguments that the kernel reads with all their 64 bits, so that the upper half counts too (`!` in kernel.txt).
    wide: BTreeSet<(&'static str, u32)>,
}

/// The lines of one part, by the name of the call.
fn part(name: &str) -> BTreeMap<&'static str, Option<Vec<Line>>> {
    let mut out: BTreeMap<&'static str, Option<Vec<Line>>> = BTreeMap::new();
    for line in part_of(DETAILS, name) {
        let lines = out.entry(line.split(' ').next().unwrap_or(line)).or_insert_with(|| Some(Vec::new()));
        match (lines.as_mut(), read(line)) {
            (Some(there), Some(line)) => add(there, line),
            (_, None) | (None, _) => *lines = None,
        }
    }
    out
}

/// Two lines with numbers for one argument count together.
fn add(lines: &mut Vec<Line>, line: Line) {
    let there = lines.iter_mut().filter(|there| there.argument == line.argument).find_map(|there| match &mut there.detail {
        Detail::Among(rows) => Some(rows),
        _ => None,
    });
    match (there, line) {
        (Some(there), Line { detail: Detail::Among(more), .. }) => there.extend(more),
        (_, line) => lines.push(line),
    }
}

impl Table {
    pub(crate) fn of(who: Who) -> Table {
        let mut lines = part("all");
        lines.extend(part(match who {
            Who::Job { .. } => "job",
            Who::Engine | Who::Host | Who::CiEngine(_) => "engine",
        }));
        let arguments = |line: &'static str| {
            let name = line.split(' ').next().unwrap_or(line);
            line.split(' ').filter_map(move |word| Some((name, word.strip_suffix('!')?.split(':').next()?.parse().ok()?)))
        };
        Table { who, lines, wide: part_of(KNOWN, "details").flat_map(arguments).collect() }
    }

    /// The lines of one call; `None` when they cannot be read.
    pub(crate) fn lines(&self, name: &str) -> Option<&[Line]> {
        self.lines.get(name).map_or(Some(&[]), |lines| lines.as_deref())
    }
}

/// The error of a value that the list does not have: what a kernel says that does not know it.
fn error_of(name: &str, who: Who) -> u32 {
    match (name, who) {
        ("ioctl", _) => NO_SUCH_REQUEST,
        ("getsockopt" | "setsockopt", _) => NO_SUCH_OPTION,
        // programs know this answer; only old ones such as `telnet` send urgent data
        ("sendto" | "sendmsg" | "sendmmsg", Who::Job { .. }) => NOT_ON_THIS_DISK,
        ("sendto" | "sendmsg" | "sendmmsg" | "personality", _) => REFUSED,
        _ => NO_SUCH_SETTING,
    }
}

fn jump(over: usize) -> Step {
    // a filter has at most 4096 steps, so the length always fits
    Step { code: JUMP, yes: 0, no: 0, k: u32::try_from(over).unwrap_or(u32::MAX) }
}

/// Goes on behind these steps when the number that is held is in one of the rows, and answers `refused` otherwise.
fn among(rows: &[Row], refused: u32) -> Vec<Step> {
    let mut tries: Vec<Vec<Step>> = Vec::new();
    for (first, last) in rows {
        // each try passes over the jump behind it when the number does not fit
        tries.push(match last.checked_add(1) {
            _ if first == last => vec![Step { code: EQUAL, yes: 0, no: 1, k: *first }],
            Some(behind) => vec![Step { code: ABOVE, yes: 0, no: 2, k: *first }, Step { code: ABOVE, yes: 1, no: 0, k: behind }],
            None => vec![Step { code: ABOVE, yes: 0, no: 1, k: *first }],
        });
    }
    joined(tries, refused)
}

/// One try after the other, each followed by a jump behind all of them; and the refusal when none fits.
fn joined(tries: Vec<Vec<Step>>, refused: u32) -> Vec<Step> {
    let mut left: usize = tries.iter().map(|steps| steps.len() + 1).sum::<usize>() + 1;
    let mut out = Vec::with_capacity(left);
    for steps in tries {
        left -= steps.len() + 1;
        out.extend(steps);
        out.push(jump(left));
    }
    out.push(answer(refused));
    out
}

/// The steps that look at the arguments of the call `name`: they answer a value that the list does not have, and go on behind themselves otherwise. `refused`
/// turns an error into "tell the watch" where there is one.
pub(crate) fn steps(table: &Table, name: &str, refused: impl Fn(u32) -> u32) -> Vec<Step> {
    let error = error_of(name, table.who);
    let Some(lines) = table.lines(name) else { return vec![answer(refused(error))] };
    let mut out = Vec::new();
    for Line { argument: at, detail, heard } in lines {
        let at = *at;
        let word = match heard {
            Heard::ByTheWatch => refused(error),
            Heard::ByNobody => error,
        };
        if table.wide.iter().any(|wide| *wide == (name, at)) && !matches!(detail, Detail::InCode | Detail::BehindAPointer) {
            // the upper half of the argument
            out.extend([Step { code: LOAD, yes: 0, no: 0, k: 20 + 8 * at }, Step { code: EQUAL, yes: 1, no: 0, k: 0 }, answer(word)]);
        }
        match detail {
            Detail::Among(rows) => {
                out.push(argument(at));
                out.extend(among(rows, word));
            }
            Detail::Bits(mask) => out.extend([argument(at), Step { code: ANY_BIT, yes: 0, no: 1, k: !*mask }, answer(word)]),
            Detail::Field(mask, rows) => {
                out.extend([argument(at), Step { code: AND, yes: 0, no: 0, k: *mask }]);
                out.extend(among(rows, word));
            }
            Detail::Pairs(pairs) => {
                let of = |(level, names): &(u32, Vec<Row>)| {
                    let mut names_of = vec![argument(at + 1)];
                    names_of.extend(among(names, word));
                    // past the names, and past the jump that `joined` puts behind them
                    let mut steps = vec![argument(at), Step { code: EQUAL, yes: 1, no: 0, k: *level }, jump(names_of.len() + 1)];
                    steps.extend(names_of);
                    steps
                };
                out.extend(joined(pairs.iter().map(of).collect(), word));
            }
            Detail::InCode | Detail::BehindAPointer => {}
        }
    }
    out
}

/// The arguments of the call `name` that say what it does, as `kernel.py` read them from the source of the kernel: the number of the argument, and whether the
/// choice stands behind a pointer. `None`: nobody has read this call.
#[cfg(test)]
pub(crate) fn choices(name: &str) -> Option<Vec<(u32, bool)>> {
    let line = part_of(KNOWN, "details").find(|line| line.split(' ').next() == Some(name))?;
    line.split(' ').skip(1).filter(|word| *word != "-").map(|word| Some((word.split(':').next()?.parse().ok()?, word.ends_with('*')))).collect()
}

#[cfg(test)]
#[path = "details_test.rs"]
mod tests;
