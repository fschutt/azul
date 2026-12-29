//! What an open call may be asked for: the numbers and flags of its arguments, read from a line of a list. A value that does not stand there is refused, also
//! one that only a newer kernel knows. Example: `fcntl both 1 among 0-7` opens the commands 0 to 7 and no other.

use crate::{answer, argument, Step, ABOVE, AND, ANY_BIT, EQUAL, JUMP, LOAD};

/// The first and the last of a row of numbers.
pub(crate) type Row = (u32, u32);

/// A socket: its family, its type and the protocols that go with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kind {
    pub(crate) family: u32,
    pub(crate) of: u32,
    pub(crate) protocols: Vec<Row>,
}

/// What is asked of one argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Detail {
    /// `among 0-7,36`: it has one of these numbers.
    Among(Vec<Row>),
    /// `bits 0x80800`: it has no other bit.
    Bits(u32),
    /// `with 0x10000`: it has all of these bits.
    With(u32),
    /// `field 0x7F 0,1,9`: the bits of the mask have one of these numbers.
    Field(u32, Vec<Row>),
    /// `pairs 1:2,4 6:1`: the argument has one of the first numbers, and the next argument one of those that belong to it.
    Pairs(Vec<(u32, Vec<Row>)>),
    /// `kinds 2:1:0,6`: family, type and protocol of a socket, in three arguments. The two flags of the type are open with each.
    Kinds(Vec<Kind>),
    /// `pointer WHY`: it stands in the memory of the program, where no filter can look. The list says what bounds the call instead.
    BehindAPointer,
}

/// Whether a value that is refused is said in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    Said,
    /// `quiet`: the program asks for it by habit and goes on without.
    Quiet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) argument: u32,
    pub(crate) detail: Detail,
    pub(crate) heard: Heard,
}

/// The bits of the second argument of `socket` that are its type; and `SOCK_CLOEXEC` with `SOCK_NONBLOCK`.
const TYPE: u32 = 0xF;
const FLAGS_OF_A_TYPE: u32 = 0x8_0800;

pub(crate) fn number(word: &str) -> Option<u32> {
    word.strip_prefix("0x").map_or_else(|| word.parse(), |hex| u32::from_str_radix(hex, 16)).ok()
}

/// `0-17,36` as rows.
fn rows(words: &str) -> Option<Vec<Row>> {
    let row = |word: &str| match word.split_once('-') {
        Some((first, last)) => Some((number(first)?, number(last)?)).filter(|(first, last)| first < last),
        None => number(word).map(|one| (one, one)),
    };
    words.split(',').map(row).collect()
}

fn kind(word: &str) -> Option<Kind> {
    let mut parts = word.splitn(3, ':');
    Some(Kind { family: number(parts.next()?)?, of: number(parts.next()?).filter(|of| of & !TYPE == 0)?, protocols: rows(parts.next()?)? })
}

/// Reads what stands behind the name of a call, for example `3 bits 0x80800`. `None` for words that this program does not know.
pub(crate) fn read(words: &[&str]) -> Option<Line> {
    let (words, heard) = match words {
        [words @ .., "quiet"] => (words, Heard::Quiet),
        words => (words, Heard::Said),
    };
    let (at, rule) = words.split_first()?;
    let (detail, arguments) = match rule {
        ["among", values] => (Detail::Among(rows(values)?), 1),
        ["bits", mask] => (Detail::Bits(number(mask)?), 1),
        ["with", mask] => (Detail::With(number(mask)?), 1),
        ["field", mask, values] => (Detail::Field(number(mask)?, rows(values)?), 1),
        ["pairs", pairs @ ..] if !pairs.is_empty() => {
            let pair = |pair: &&str| pair.split_once(':').and_then(|(first, names)| Some((number(first)?, rows(names)?)));
            (Detail::Pairs(pairs.iter().map(pair).collect::<Option<_>>()?), 2)
        }
        ["kinds", kinds @ ..] if !kinds.is_empty() => (Detail::Kinds(kinds.iter().map(|word| kind(word)).collect::<Option<_>>()?), 3),
        ["pointer", _, ..] => (Detail::BehindAPointer, 1),
        _ => return None,
    };
    let argument = number(at)?;
    (argument + arguments <= 6).then_some(Line { argument, detail, heard })
}

/// Goes over the next steps, as many as `over`.
pub(crate) fn jump(over: usize) -> Step {
    // a filter has at most 4096 steps, so the length always fits; one that does not is refused by the kernel
    Step { code: JUMP, yes: 0, no: 0, k: u32::try_from(over).unwrap_or(u32::MAX) }
}

/// Goes on behind these steps when the number that is held is in one of the rows, and answers `refused` otherwise.
fn among(rows: &[Row], refused: u32) -> Vec<Step> {
    let one = |(first, last): &Row| match last.checked_add(1) {
        _ if first == last => vec![Step { code: EQUAL, yes: 0, no: 1, k: *first }],
        Some(behind) => vec![Step { code: ABOVE, yes: 0, no: 2, k: *first }, Step { code: ABOVE, yes: 1, no: 0, k: behind }],
        None => vec![Step { code: ABOVE, yes: 0, no: 1, k: *first }],
    };
    joined(rows.iter().map(one).collect(), refused)
}

/// One try after the other: each passes over the jump behind it when it does not fit, and that jump leads behind all of them. After the last one stands the
/// refusal.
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

/// The steps that look at the arguments of one call: they answer a value that the list does not have, and go on behind themselves otherwise. `wide` are the
/// arguments that the kernel reads with all their 64 bits. `said` and `quiet` are the two answers to a value that is refused.
pub(crate) fn steps(lines: &[Line], wide: &[u32], said: u32, quiet: u32) -> Vec<Step> {
    let mut out = Vec::new();
    for Line { argument: at, detail, heard } in lines {
        let at = *at;
        let word = match heard {
            Heard::Said => said,
            Heard::Quiet => quiet,
        };
        if wide.contains(&at) && *detail != Detail::BehindAPointer {
            // the upper half of the argument
            out.extend([Step { code: LOAD, yes: 0, no: 0, k: 20 + 8 * at }, Step { code: EQUAL, yes: 1, no: 0, k: 0 }, answer(word)]);
        }
        match detail {
            Detail::Among(rows) => {
                out.push(argument(at));
                out.extend(among(rows, word));
            }
            Detail::Bits(mask) => out.extend([argument(at), Step { code: ANY_BIT, yes: 0, no: 1, k: !*mask }, answer(word)]),
            Detail::With(mask) => out.extend([argument(at), Step { code: AND, yes: 0, no: 0, k: *mask }, Step { code: EQUAL, yes: 1, no: 0, k: *mask }, answer(word)]),
            Detail::Field(mask, rows) => {
                out.extend([argument(at), Step { code: AND, yes: 0, no: 0, k: *mask }]);
                out.extend(among(rows, word));
            }
            Detail::Pairs(pairs) => {
                let of = |(first, names): &(u32, Vec<Row>)| {
                    let mut names_of = vec![argument(at + 1)];
                    names_of.extend(among(names, word));
                    behind(at, u32::MAX, *first, names_of)
                };
                out.extend(joined(pairs.iter().map(of).collect(), word));
            }
            Detail::Kinds(kinds) => {
                out.extend([argument(at + 1), Step { code: ANY_BIT, yes: 0, no: 1, k: !(TYPE | FLAGS_OF_A_TYPE) }, answer(word)]);
                // a kind that does not fit goes on to the next one, so its protocol is only looked at when family and type are right
                let of = |kind: &Kind| {
                    let mut protocols = vec![argument(at + 2)];
                    protocols.extend(among(&kind.protocols, word));
                    let of_type = behind(at + 1, TYPE, kind.of, protocols);
                    behind(at, u32::MAX, kind.family, of_type)
                };
                out.extend(joined(kinds.iter().map(of).collect(), word));
            }
            Detail::BehindAPointer => {}
        }
    }
    out
}

/// `then`, when the bits `mask` of the argument `at` are `value`. Otherwise it goes past `then` and past the jump that [`joined`] puts behind it.
fn behind(at: u32, mask: u32, value: u32, then: Vec<Step>) -> Vec<Step> {
    let mut out = vec![argument(at)];
    if mask != u32::MAX {
        out.push(Step { code: AND, yes: 0, no: 0, k: mask });
    }
    out.extend([Step { code: EQUAL, yes: 1, no: 0, k: value }, jump(then.len() + 1)]);
    out.extend(then);
    out
}
