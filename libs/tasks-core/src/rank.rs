//! The order that a team gives its tasks: the backlog, and the cards of a column.
//!
//! Every task has a place of its own, a text that sorts between its neighbours'. Moving a task writes this one field, so two people who move
//! two tasks at the same moment both keep what they did.

use serde::{Deserialize, Serialize};

use crate::ids::{BadId, Dice, Uid};

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// How many digits count the places at the two ends.
const HEAD: usize = 4;
/// The step at the two ends.
const STEP: u32 = 62;
/// All the numbers that [`HEAD`] digits have.
const HEADS: u32 = 62 * 62 * 62 * 62;
/// A place that would get longer than this has its neighbours placed anew with it.
const LONG: usize = 48;
/// The longest place that is read from a file.
const MAX_LEN: usize = 200;

/// Where a task stands among the others. The texts sort byte by byte.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Place(String);

impl From<Place> for String {
    fn from(place: Place) -> String {
        place.0
    }
}

impl TryFrom<String> for Place {
    type Error = BadId;

    fn try_from(text: String) -> Result<Place, BadId> {
        // A place that ends in 0 has nothing between itself and the same text without the 0.
        if text.is_empty() || text.len() > MAX_LEN || text.ends_with('0') || !text.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(BadId);
        }
        Ok(Place(text))
    }
}

/// What a digit is worth.
fn worth(digit: u8) -> u32 {
    DIGITS.iter().position(|d| *d == digit).and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

fn digit(worth: u32) -> char {
    usize::try_from(worth).ok().and_then(|n| DIGITS.get(n)).map_or('z', |d| char::from(*d))
}

/// Three digits by chance, so that two people who put two tasks into the same gap at the same moment get two places. The last one is no 0.
fn tail(dice: &mut dyn Dice) -> [char; 3] {
    let mut draw = |least: u32| digit(least + u32::try_from(dice.roll() % u64::from(62 - least)).unwrap_or(0));
    [draw(0), draw(0), draw(1)]
}

impl Place {
    /// The place as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The number of its first digits.
    fn head(&self) -> u32 {
        self.0.bytes().chain(std::iter::repeat(b'0')).take(HEAD).fold(0, |sum, d| sum * 62 + worth(d))
    }

    fn at_head(head: u32, dice: &mut dyn Dice) -> Place {
        let mut rest = head;
        let mut digits = [0u32; HEAD];
        for d in digits.iter_mut().rev() {
            *d = rest % 62;
            rest /= 62;
        }
        Place(digits.into_iter().map(digit).chain(tail(dice)).collect())
    }

    /// A place after `a` and before `b`; `None`: nothing stands on this side. `a` has to be before `b`: with places that are the other way round, or
    /// the same, the answer is a place after `a`.
    pub fn between(a: Option<&Place>, b: Option<&Place>, dice: &mut dyn Dice) -> Place {
        let up = |a: &Place| a.head().checked_add(STEP).filter(|head| *head < HEADS);
        let down = |b: &Place| b.head().checked_sub(STEP).filter(|head| *head > 0);
        let (low, high) = match (a, b) {
            (None, None) => return Place::at_head(HEADS / 2, dice),
            (Some(a), None) => match up(a) {
                Some(head) => return Place::at_head(head, dice),
                None => (a.0.as_str(), None),
            },
            (None, Some(b)) => match down(b) {
                Some(head) => return Place::at_head(head, dice),
                None => ("", Some(b.0.as_str())),
            },
            (Some(a), Some(b)) => (a.0.as_str(), Some(b.0.as_str()).filter(|b| *b > a.0.as_str())),
        };
        let mut text = middle(low, high);
        text.extend(tail(dice));
        Place(text)
    }

    /// `count` places in order after `a` and before `b`.
    pub fn spread(a: Option<&Place>, b: Option<&Place>, count: usize, dice: &mut dyn Dice) -> Vec<Place> {
        // At an open end the places go on in steps; between two tasks the middle one is drawn first, which keeps them short.
        if a.is_none() || b.is_none() {
            let mut places: Vec<Place> = Vec::with_capacity(count);
            for _ in 0..count {
                let next = match (places.last(), a, b) {
                    (Some(last), _, None) => Place::between(Some(last), None, dice),
                    (Some(last), _, Some(_)) => Place::between(None, Some(last), dice),
                    (None, a, b) => Place::between(a, b, dice),
                };
                places.push(next);
            }
            if b.is_some() {
                places.reverse();
            }
            return places;
        }
        if count == 0 {
            return Vec::new();
        }
        let before = count / 2;
        let mid = Place::between(a, b, dice);
        let mut places = Place::spread_in(a, &mid, before, dice);
        let after = Place::spread_in(Some(&mid), b.unwrap_or(&mid), count - before - 1, dice);
        places.push(mid);
        places.extend(after);
        places
    }

    fn spread_in(a: Option<&Place>, b: &Place, count: usize, dice: &mut dyn Dice) -> Vec<Place> {
        if count == 0 { Vec::new() } else { Place::spread(a, Some(b), count, dice) }
    }
}

/// A text between `low` and `high` that `high` does not begin with, so that whatever is added at its end still comes before `high`.
fn middle(low: &str, high: Option<&str>) -> String {
    let mut out = String::new();
    let mut low = low.bytes();
    let mut high = high.map(str::bytes);
    loop {
        let l = low.next().map_or(0, worth);
        let h = high.as_mut().map_or(62, |high| high.next().map_or(62, worth));
        if h > l + 1 {
            out.push(digit(u32::midpoint(l, h)));
            return out;
        }
        out.push(digit(l));
        if h > l {
            // From here on the text is before `high`, whatever follows.
            high = None;
        }
    }
}

/// The new places when `moving` is put before the task `before` (`None`: to the end) in `order`. Most of the time these are the places of the
/// moved tasks alone. Where two neighbours have the same place, or the places have become long, the tasks around get new ones too.
pub fn put(order: &[(Uid, Place)], moving: &[Uid], before: Option<Uid>, dice: &mut dyn Dice) -> Vec<(Uid, Place)> {
    let rest: Vec<&(Uid, Place)> = order.iter().filter(|(uid, _)| !moving.contains(uid)).collect();
    let at = before.and_then(|before| rest.iter().position(|(uid, _)| *uid == before)).unwrap_or(rest.len());
    // The tasks that `moving` comes between; both go outwards until there is room.
    let (mut first, mut last) = (at, at);
    loop {
        let a = first.checked_sub(1).and_then(|n| rest.get(n)).map(|(_, place)| place);
        let b = rest.get(last).map(|(_, place)| place);
        let mut uids: Vec<Uid> = rest.get(first..at).unwrap_or_default().iter().map(|(uid, _)| *uid).collect();
        uids.extend(moving);
        uids.extend(rest.get(at..last).unwrap_or_default().iter().map(|(uid, _)| *uid));
        let is_room = match (a, b) {
            (Some(a), Some(b)) => a < b,
            (None, _) | (_, None) => true,
        };
        if is_room {
            let places = Place::spread(a, b, uids.len(), dice);
            let is_short = places.iter().all(|place| place.0.len() <= LONG);
            if is_short || (a.is_none() && b.is_none()) {
                return uids.into_iter().zip(places).collect();
            }
        }
        let reach = (last - first).max(4);
        first = first.saturating_sub(reach);
        last = (last + reach).min(rest.len());
    }
}

#[cfg(test)]
#[path = "rank_test.rs"]
mod tests;
