//! What a person does at the keyboard: bursts of words, pauses, corrections, new and joined paragraphs, formats, a
//! pasted page now and then, undo. Every character that is typed is another one (they are taken from the planes for
//! private use), so that it can be found again wherever it ends up; the log says what was typed, deleted and taken back.

use std::{
    fs::File,
    io::{BufWriter, Write as _},
    path::Path,
};

use azlin_together::{
    doc_sync::{Attrs, Cursor, Kind, Owner, Place, Replica, Spot, Value},
    Together,
};

use crate::net::random;

/// The characters: two planes of 65,534.
pub const ALL: u32 = 131_068;

pub fn code(n: u32) -> char {
    char::from_u32(if n < 65_534 { 0xF_0000 + n } else { 0x10_0000 + n - 65_534 }).expect("a character")
}

pub fn number(c: char) -> Option<u32> {
    match c as u32 {
        c @ 0xF_0000..=0xF_FFFD => Some(c - 0xF_0000),
        c @ 0x10_0000..=0x10_FFFD => Some(c - 0x10_0000 + 65_534),
        _ => None,
    }
}

pub fn body() -> Place {
    Place::new(Owner::Root, Kind::Text, "body")
}

/// The characters and the marks of paragraphs (`None`) in order, as the places are counted.
pub fn elements(doc: &Replica) -> Vec<Option<char>> {
    let node = doc.read();
    let mut out = Vec::new();
    for block in node.texts.get("body").into_iter().flatten() {
        if block.id.is_some() {
            out.push(None);
        }
        out.extend(block.pieces.iter().flat_map(|p| p.text.chars().map(Some)));
    }
    out
}

pub struct Hands {
    rng: u64,
    next: u32,
    last: u32,
    at: u64,
    /// Letters left in the word, words left in the burst.
    word: u64,
    words: u64,
    pastes: u32,
    ops: Vec<u64>,
    undone: Vec<u64>,
    op: u64,
    fresh: bool,
    seen: Vec<bool>,
    log: BufWriter<File>,
    lines: Vec<String>,
    /// The character in front of the caret, when it is one.
    pub before: Option<char>,
    pub wrong: u64,
    pub typed: u64,
}

impl Hands {
    pub fn new(seed: u64, index: u32, of: u32, dir: &Path) -> Hands {
        let size = ALL / of;
        let first = index * size;
        let at = dir.join("events");
        // A program that was killed goes on behind what it used.
        let old = std::fs::read_to_string(&at).unwrap_or_default();
        let used = old.lines().filter_map(|l| l.strip_prefix("t ")?.split(' ').next()?.parse::<u32>().ok()).max();
        let op = old.lines().filter_map(|l| l.split(' ').nth(if l.starts_with("t ") { 2 } else { 1 })?.parse::<u64>().ok()).max();
        let mut seen = vec![false; ALL as usize];
        for n in old.lines().filter_map(|l| l.strip_prefix("s ")?.split(' ').next()?.parse::<usize>().ok()) {
            seen[n] = true;
        }
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&at).expect("the log");
        Hands {
            rng: seed ^ (u64::from(index) << 32) ^ used.map_or(0, u64::from),
            next: used.map_or(first, |u| u + 50),
            last: first + size,
            at: 0,
            word: 0,
            words: 0,
            pastes: 2,
            ops: Vec::new(),
            undone: Vec::new(),
            op: op.map_or(u64::from(index) * 1_000_000 + 1, |o| o + 1),
            fresh: true,
            seen,
            log: BufWriter::new(file),
            lines: Vec::new(),
            before: None,
            wrong: 0,
            typed: 0,
        }
    }

    fn below(&mut self, n: u64) -> u64 {
        random(&mut self.rng) % n.max(1)
    }

    pub fn say(&mut self, line: String) {
        self.lines.push(line);
    }

    /// What was done is in the device's own copy now: it counts.
    pub fn saved(&mut self) {
        for line in self.lines.drain(..) {
            let _ = writeln!(self.log, "{line}");
        }
        let _ = self.log.flush();
    }

    fn letters(&mut self, n: u32) -> String {
        let n = n.min(self.last - self.next);
        let out = (self.next..self.next + n).map(code).collect();
        self.next += n;
        out
    }

    /// The step of the undo list the next edit belongs to; `goes_on`: the same as the last one.
    fn step(&mut self, goes_on: bool) -> u64 {
        self.undone.clear();
        if !goes_on || self.fresh || self.ops.is_empty() {
            self.op += 1;
            self.ops.push(self.op);
        }
        self.fresh = false;
        *self.ops.last().expect("a step")
    }

    pub fn is_due(&self, now: u64) -> bool {
        now >= self.at
    }

    pub fn wait_until(&self) -> u64 {
        self.at
    }

    /// Does the next thing. `false`: nothing was changed.
    pub fn act(&mut self, it: &mut Together, now: u64) -> bool {
        let spot = it.spot().cloned().unwrap_or(Spot::Nowhere);
        let Some(doc) = it.replica() else { return false };
        let place = body();
        let all = elements(doc);
        let len = all.len() as u64;
        // The steps were done again under another session, or the program was started again: the list of what can be
        // taken back begins anew.
        while self.ops.len() > doc.history().0 {
            self.ops.remove(0);
        }
        let caret = match doc.find(&spot) {
            Cursor::Text { caret, .. } => caret.min(len),
            _ => 0,
        };
        let mut to = caret;
        let mut typing = false;
        let ok = if self.word > 0 {
            self.word -= 1;
            let going_on = self.words != u64::MAX;
            if self.word == 0 && self.words > 0 {
                self.words -= 1;
                self.word = if self.words > 0 { 2 + self.below(8) } else { 0 };
            }
            self.at = now + 70 + self.below(180);
            if self.word == 0 {
                self.at += 400 + self.below(5_000);
            }
            typing = true;
            to = caret + 1;
            self.type_in(doc, caret, 1, going_on, now)
        } else {
            self.at = now + 300 + self.below(4_000);
            match self.below(100) {
                0..=57 => {
                    (self.words, self.word) = (1 + self.below(7), 2 + self.below(8));
                    self.at = now;
                    return false;
                }
                58..=65 => {
                    // Letters just typed were wrong.
                    let n = (1 + self.below(6)).min(caret);
                    to = caret - n;
                    n > 0 && self.delete(doc, &all, to, n, now)
                }
                66..=73 => {
                    let op = self.step(false);
                    self.say(format!("n {op}"));
                    to = caret + 1;
                    let kind = Value::text(["p", "h1", "li"][self.below(3) as usize]);
                    doc.edit(now, false, |e| {
                        let id = e.items(&place, caret, 1)?;
                        e.set_light(Owner::Item(id), "kind", kind)
                    })
                    .is_ok()
                }
                74..=77 => match all.iter().take(caret as usize).rposition(Option::is_none) {
                    // Two paragraphs become one.
                    Some(at) => {
                        to = caret - 1;
                        self.delete(doc, &all, at as u64, 1, now)
                    }
                    None => false,
                },
                78..=83 if len > 4 => {
                    let from = self.below(len - 2);
                    let n = 1 + self.below(30.min(len - from));
                    let key = ["bold", "italic", "color"][self.below(3) as usize];
                    let value = if key == "color" { Value::Int(self.below(9) as i64) } else { Value::Bool(self.below(4) > 0) };
                    let op = self.step(false);
                    self.say(format!("f {op}"));
                    doc.edit(now, false, |e| e.format(&place, from, n, key, value)).is_ok()
                }
                84..=86 if len > 60 => {
                    // Somebody's text goes, whoever wrote it.
                    let n = 1 + self.below(25);
                    to = self.below(len - n);
                    self.delete(doc, &all, to, n, now)
                }
                87..=92 => {
                    for _ in 0..1 + self.below(2) {
                        if let Some(op) = self.ops.pop() {
                            if doc.undo(now) {
                                self.say(format!("u {op}"));
                                self.undone.push(op);
                            } else {
                                self.say(format!("x {op}"));
                            }
                            self.fresh = true;
                        }
                    }
                    true
                }
                93..=94 => match self.undone.pop() {
                    Some(op) if doc.redo(now) => {
                        self.say(format!("r {op}"));
                        self.ops.push(op);
                        self.fresh = true;
                        true
                    }
                    _ => false,
                },
                95 if self.pastes > 0 => {
                    self.pastes -= 1;
                    let mut at = caret;
                    let mut ok = true;
                    for n in 0..12 {
                        ok &= self.type_in(doc, at, 120, n > 0, now);
                        at += 120.min(u64::from(self.last - self.next));
                    }
                    to = at.min(caret + 12 * 120);
                    ok
                }
                _ => {
                    to = self.below(len + 1);
                    true
                }
            }
        };
        let doc = it.replica().expect("it is open");
        let all = elements(doc);
        let to = to.min(all.len() as u64);
        let spot = doc.spot(&body(), to, to);
        self.before = to.checked_sub(1).and_then(|at| all[at as usize]);
        it.set_spot(spot, typing);
        ok
    }

    fn type_in(&mut self, doc: &mut Replica, at: u64, n: u32, goes_on: bool, now: u64) -> bool {
        let text = self.letters(n);
        if text.is_empty() {
            return false;
        }
        let fresh = self.fresh;
        let op = self.step(goes_on);
        let done = doc.edit(now, goes_on && !fresh, |e| e.text(&body(), at, &text, &Attrs::default()));
        if done.is_ok() {
            self.typed += text.chars().count() as u64;
            for n in text.chars().filter_map(number) {
                self.say(format!("t {n} {op} {now}"));
            }
        } else {
            self.ops.pop();
            self.fresh = true;
        }
        done.is_ok()
    }

    fn delete(&mut self, doc: &mut Replica, all: &[Option<char>], at: u64, n: u64, now: u64) -> bool {
        let n = n.min(all.len() as u64 - at);
        if n == 0 || doc.edit(now, false, |e| e.delete(&body(), at, n)).is_err() {
            return false;
        }
        let op = self.step(false);
        let gone = all[at as usize..(at + n) as usize].iter().flatten().filter_map(|c| number(*c)).map(|n| n.to_string());
        let gone = gone.collect::<Vec<_>>().join(" ");
        self.say(format!("d {op} {gone}"));
        true
    }

    /// The document changed: notes what is new on this screen, and looks whether the caret stayed at its character.
    pub fn look(&mut self, it: &Together, now: u64) {
        let Some(doc) = it.document() else { return };
        let all = elements(doc);
        for c in all.iter().flatten() {
            if let Some(n) = number(*c) {
                if !std::mem::replace(&mut self.seen[n as usize], true) {
                    self.lines.push(format!("s {n} {now}"));
                }
            }
        }
        if let (Some(before), Some(Cursor::Text { caret, .. })) = (self.before, it.spot().map(|s| doc.find(s))) {
            let there = caret.checked_sub(1).and_then(|at| all.get(at as usize).copied().flatten());
            if there != Some(before) && all.contains(&Some(before)) {
                self.wrong += 1;
                self.lines.push(format!("w {} {now}", number(before).unwrap_or(0)));
            }
        }
    }
}
