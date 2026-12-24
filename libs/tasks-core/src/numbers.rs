//! Where the numbers of the tasks come from, so that no two devices ever have the same one.
//!
//! A project has a log on the drive that only grows. A device that wants numbers adds a line "twenty, and this is my word for it". Everybody
//! who reads the lines in their order counts the same way: the first line has 1 to 20, the second one 21 to 40. So a device knows
//! which numbers are its own as soon as it has read its line, and can give them to tasks later, without a connection.
//!
//! What this device was given lies in one file of its folder, and a number is crossed out in it before anybody sees it. The file also says
//! which folder it was written in: numbers that came along with a copy, or from a backup, are thrown away, because the original has them too.

use serde::{Deserialize, Serialize};

use crate::{
    ground::{Ground, Line, Noted, Shelf, ShelfTrouble, Trouble},
    ids::{DeviceTag, Dice, ProjectId, Uid, MAX_NUMBER},
};

/// How many numbers a device asks for.
pub const BLOCK: u64 = 20;
/// With fewer than this in hand it asks again.
pub const LOW: u64 = 10;
/// The most that one line can ask for: a line with more counts for nothing.
const MOST: u64 = 10_000;
/// The most that one line can skip.
const JUMP: u64 = 1_000_000;
/// The most questions without an answer that are remembered.
const ASKED: usize = 50;
const VERSION: u32 = 1;

/// A line of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Say {
    /// Somebody takes the next `count` numbers.
    Take {
        count: u64,
        /// His word for it, drawn by chance.
        word: Uid,
    },
    /// The next number is `at` at least: the ones before it are taken, although the log does not say by whom.
    From { at: u64 },
}

/// Numbers that this device was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Block {
    word: Uid,
    from: u64,
    /// The first one after it.
    end: u64,
    /// The first one that was not used yet.
    next: u64,
}

/// The numbers of this device in one project, as they lie in their file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Numbers {
    version: u32,
    /// The folder that this was written in.
    place: String,
    /// This device in the stamps.
    device: DeviceTag,
    /// The last line of the log that was counted: its number and its mark.
    read: Option<(u64, String)>,
    /// The next number that the log gives out.
    next: u64,
    /// The words of lines that were sent and not yet found in the log.
    asked: Vec<Uid>,
    blocks: Vec<Block>,
}

/// What came of asking for a number.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    /// This one. It is crossed out on the disk already.
    Number(u64),
    /// There is none in hand: the drive has to be reached first.
    NoneLeft,
    /// The number could not be crossed out, so nobody gets it.
    NotSaved(ShelfTrouble),
}

/// Lines of the log that were read.
enum Tail {
    /// They follow the last one that was counted.
    More(Vec<Line>),
    /// The log is not the one that was counted: it was set back. These are all of its lines.
    Anew(Vec<Line>),
}

/// The file of a project's numbers in the folder of this computer. Nothing of it is kept in memory: every process that has the folder open
/// asks the file.
pub struct Desk<'a> {
    name: String,
    log: String,
    shelf: &'a dyn Shelf,
}

impl<'a> Desk<'a> {
    /// The numbers of `project` in the folder `shelf`.
    #[must_use]
    pub fn new(project: ProjectId, shelf: &'a dyn Shelf) -> Desk<'a> {
        Desk { name: format!("{project}/numbers.json"), log: crate::file::log_name(project), shelf }
    }

    /// Changes the file. What comes from another folder (a copy, a backup) is thrown away first.
    fn change<T>(&self, dice: &mut dyn Dice, change: impl FnOnce(&mut Numbers) -> T) -> Result<T, ShelfTrouble> {
        let place = self.shelf.place()?;
        let mut change = Some(change);
        let mut answer = None;
        self.shelf.change(&self.name, &mut |bytes| {
            // Numbers that cannot be read are lost numbers, and nothing worse: new ones are asked for.
            let old = bytes.and_then(|bytes| serde_json::from_slice::<Numbers>(&bytes).ok());
            let mut numbers = old.filter(|old| old.version == VERSION && old.place == place).unwrap_or_else(|| Numbers {
                version: VERSION,
                place: place.clone(),
                device: DeviceTag::draw(dice),
                read: None,
                next: 1,
                asked: Vec::new(),
                blocks: Vec::new(),
            });
            answer = change.take().map(|change| change(&mut numbers));
            serde_json::to_vec(&numbers).map_err(|why| ShelfTrouble::Other(why.to_string()))
        })?;
        answer.ok_or_else(|| ShelfTrouble::Other("the file of the numbers was not changed".to_owned()))
    }

    /// This device in the stamps of its changes. Another one after the folder was copied.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written.
    pub fn device(&self, dice: &mut dyn Dice) -> Result<DeviceTag, ShelfTrouble> {
        self.change(dice, |numbers| numbers.device)
    }

    /// The next number. `is_taken`: a task is known to have it already.
    pub fn give(&self, dice: &mut dyn Dice, is_taken: impl Fn(u64) -> bool) -> Given {
        match self.change(dice, |numbers| numbers.give(is_taken)) {
            Ok(Some(number)) => Given::Number(number),
            Ok(None) => Given::NoneLeft,
            Err(why) => Given::NotSaved(why),
        }
    }

    /// Reads what is new in the log, and answers the next number that it gives out.
    fn catch_up(&self, ground: &dyn Ground, dice: &mut dyn Dice) -> Result<u64, Trouble> {
        let read = self.change(dice, |numbers| numbers.read.clone())?;
        let tail = match &read {
            None => Tail::Anew(lines(ground, &self.log, 1)?),
            Some((number, mark)) => {
                let mut found = lines(ground, &self.log, *number)?;
                if found.first().is_some_and(|line| line.number == *number && line.mark == *mark) {
                    found.remove(0);
                    Tail::More(found)
                } else {
                    Tail::Anew(lines(ground, &self.log, 1)?)
                }
            }
        };
        let next = self.change(dice, |numbers| {
            // Another process of this computer may have counted the same lines in the meantime. Then nothing is lost: the next look finds
            // what is new.
            if numbers.read == read {
                numbers.count_all(&tail);
            }
            numbers.next
        })?;
        Ok(next)
    }

    /// Reads the log, and asks for more numbers when few are left. `highest`: the highest number that a task is known to have.
    ///
    /// # Errors
    ///
    /// The drive or the folder did not do it. Numbers that were in hand still are.
    pub fn settle(&self, highest: u64, ground: &dyn Ground, dice: &mut dyn Dice) -> Result<(), Trouble> {
        let mut next = self.catch_up(ground, dice)?;
        // A task has a number that the log has not given out yet: the log was set back. The numbers go on after it.
        for _ in 0..MAX_NUMBER.div_ceil(JUMP) {
            if highest < next {
                break;
            }
            next = self.say(&Say::From { at: (highest + 1).min(next + JUMP) }, ground, dice)?;
        }
        for _ in 0..3 {
            let word = Uid::draw(dice);
            // The word is on the disk before the line is sent: whatever becomes of the answer, the numbers are found later.
            let is_enough = self.change(dice, |numbers| {
                let is_enough = numbers.in_hand() >= LOW;
                if !is_enough {
                    numbers.asked.push(word);
                    let many = numbers.asked.len().saturating_sub(ASKED);
                    numbers.asked.drain(..many);
                }
                is_enough
            })?;
            if is_enough {
                break;
            }
            self.say(&Say::Take { count: BLOCK, word }, ground, dice)?;
        }
        Ok(())
    }

    fn say(&self, say: &Say, ground: &dyn Ground, dice: &mut dyn Dice) -> Result<u64, Trouble> {
        let text = serde_json::to_string(say).map_err(|why| Trouble::Drive(why.to_string()))?;
        match ground.note(&self.log, &text) {
            Noted::Done | Noted::Theirs => {}
            Noted::Unsure(why) | Noted::Not(why) => return Err(why),
        }
        self.catch_up(ground, dice)
    }
}

/// All the lines of a log from a number on.
fn lines(ground: &dyn Ground, log: &str, from: u64) -> Result<Vec<Line>, Trouble> {
    let mut lines = Vec::new();
    let mut from = from;
    loop {
        let page = ground.lines(log, from)?;
        lines.extend(page.lines);
        match page.next {
            // A page has to go on after the last one, or this would never end.
            Some(next) if next > from => from = next,
            Some(_) | None => return Ok(lines),
        }
    }
}

impl Numbers {
    fn in_hand(&self) -> u64 {
        self.blocks.iter().map(|block| block.end.saturating_sub(block.next)).sum()
    }

    fn give(&mut self, is_taken: impl Fn(u64) -> bool) -> Option<u64> {
        let number = self.blocks.iter_mut().find_map(|block| {
            let number = (block.next..block.end).find(|number| !is_taken(*number));
            block.next = number.map_or(block.end, |number| number + 1);
            number
        });
        self.blocks.retain(|block| block.next < block.end);
        number
    }

    fn count_all(&mut self, tail: &Tail) {
        let (lines, old) = match tail {
            Tail::More(lines) => (lines, Vec::new()),
            Tail::Anew(lines) => {
                self.read = None;
                self.next = 1;
                (lines, std::mem::take(&mut self.blocks))
            }
        };
        for line in lines {
            self.count(line, &old);
        }
    }

    /// Counts one more line. `old`: the numbers that this device had from lines that are being counted again.
    fn count(&mut self, line: &Line, old: &[Block]) {
        self.read = Some((line.number, line.mark.clone()));
        // A line that says something else counts for nothing, for everybody alike.
        let Ok(say) = serde_json::from_str::<Say>(&line.text) else { return };
        match say {
            Say::Take { count, word } => {
                let end = self.next.saturating_add(count);
                if count == 0 || count > MOST || end > MAX_NUMBER + 1 {
                    return;
                }
                let from = self.next;
                self.next = end;
                if let Some(at) = self.asked.iter().position(|asked| *asked == word) {
                    self.asked.remove(at);
                    self.blocks.push(Block { word, from, end, next: from });
                } else if let Some(block) = old.iter().find(|block| block.word == word && block.from == from) {
                    self.blocks.push(block.clone());
                }
            }
            Say::From { at } => {
                if at > self.next && at - self.next <= JUMP && at <= MAX_NUMBER {
                    self.next = at;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "numbers_test.rs"]
mod tests;
