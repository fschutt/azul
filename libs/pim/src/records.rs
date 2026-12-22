//! Records with a file each (an event, a contact) in a folder other devices write into: the merge of a
//! record's file, and what a scan or a save changes in the app's list of them.
//!
//! Where both sides changed one field, the version being saved keeps the record's file and the other one
//! becomes a record of its own ([`Record::as_other`]), next to it in the app: nothing is written over,
//! and the user drops what is not wanted. (A task keeps the other value inside: [`crate::task_sync`].)

use std::collections::HashMap;

use crate::{
    shared_files::{Change, Known, Merged},
    write_queue::WriteQueue,
};

/// A record that is a file.
pub trait Record: Clone + PartialEq {
    /// The key of its file.
    fn key(&self) -> String;
    fn bytes(&self) -> Vec<u8>;
    /// The record of the file `key`; `None` for a file that is none, or not of this name.
    fn read(key: &str, bytes: &[u8]) -> Option<Self>;
    /// The record a sync tool's copy of its file holds ([`crate::shared_files::is_copy_name`]).
    fn read_copy(key: &str, bytes: &[u8]) -> Option<Self>;
    /// Why a file that does not read must not be written over (a newer app's); `None`: it may.
    fn refuses(_bytes: &[u8]) -> Option<String> {
        None
    }
    /// The versions `a` and `b` as one, and whether both changed a field (that is `a`'s then).
    fn merge(base: Option<&Self>, a: &Self, b: &Self) -> (Self, bool);
    /// The version that lost a conflict as a record of its own: under an id made of its contents
    /// ([`crate::shared_files::derived_id`]), so that two devices make one and not two.
    #[must_use]
    fn as_other(&self) -> Self;
}

/// [`crate::shared_files::MergeFn`] of a record's file.
#[must_use]
pub fn merge_file<T: Record>(key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    let Some(mine_read) = T::read(key, mine) else {
        return Merged::One(mine.to_vec());
    };
    let Some(theirs) = T::read(key, theirs) else {
        return match T::refuses(theirs) {
            Some(why) => Merged::Refused(why),
            None => Merged::Unreadable,
        };
    };
    let base = base.and_then(|b| T::read(key, b));
    let (one, conflict) = T::merge(base.as_ref(), &mine_read, &theirs);
    if conflict {
        let other = theirs.as_other();
        Merged::Two {
            bytes: one.bytes(),
            other_key: other.key(),
            other: other.bytes(),
        }
    } else {
        Merged::One(one.bytes())
    }
}

/// Whether two records are one in their files (what a form leaves behind, a space at an end, is none).
fn same<T: Record>(x: &T, y: &T) -> bool {
    x == y || x.bytes() == y.bytes()
}

/// What changed in the app's list of records, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct News {
    pub changed: bool,
    pub arrived: Vec<String>,
    pub gone: Vec<String>,
    /// The records both sides changed one field of: the other version is a record of its own.
    pub both: Vec<String>,
}

impl News {
    /// Adds what `other` says.
    pub fn add(&mut self, other: News) {
        self.changed |= other.changed;
        self.arrived.extend(other.arrived);
        self.gone.extend(other.gone);
        self.both.extend(other.both);
    }
}

/// Takes `changes` (of [`Known::take`] or [`Known::landed`]) into `records`; what has to be written for
/// it is queued. A change that is no record of this kind is left out.
pub fn apply<T: Record>(records: &mut Vec<T>, queue: &mut WriteQueue, known: &mut Known, changes: &[Change]) -> News {
    let mut news = News::default();
    if changes.is_empty() {
        return news;
    }
    let mut places: HashMap<String, usize> = records.iter().enumerate().map(|(i, r)| (r.key(), i)).collect();
    let mut gone = Vec::new();
    for change in changes {
        let Some(now) = &change.now else {
            gone.push(change);
            continue;
        };
        let main = T::read(&change.key, now);
        let is_copy = main.is_none();
        let Some(theirs) = main.or_else(|| T::read_copy(&change.key, now)) else {
            continue;
        };
        let key = theirs.key();
        let base = change.base.as_ref().filter(|_| !is_copy).and_then(|b| T::read(&change.key, b));
        // A record the app made up until its file arrives (the default calendar): the file is it.
        let made_up = !is_copy && change.base.is_none() && queue.waiting(&key).is_none();
        let write = match places.get(&key) {
            Some(&i) if made_up => {
                news.changed |= !same(&records[i], &theirs);
                records[i] = theirs;
                None
            }
            Some(&i) => {
                // As its file has it: what the file does not keep is no change of the user's.
                let mine = T::read(&key, &records[i].bytes()).unwrap_or_else(|| records[i].clone());
                let (one, conflict) = T::merge(base.as_ref(), &mine, &theirs);
                if conflict {
                    news.both.push(key.clone());
                    let other = theirs.as_other();
                    if !places.contains_key(&other.key()) {
                        queue.put(other.key(), other.bytes());
                        places.insert(other.key(), records.len());
                        records.push(other);
                        news.changed = true;
                    }
                }
                let write = !same(&one, if is_copy { &mine } else { &theirs });
                news.changed |= !same(&one, &mine);
                records[i] = one;
                write.then_some(i)
            }
            None => {
                // New, or deleted here while it was edited there: the edit stays.
                places.insert(key.clone(), records.len());
                records.push(theirs);
                news.arrived.push(key.clone());
                news.changed = true;
                is_copy.then(|| records.len() - 1)
            }
        };
        match write {
            Some(i) => queue.put(key.clone(), records[i].bytes()),
            None if !is_copy => {
                queue.forget(&key);
            }
            None => {}
        }
        if is_copy {
            if write.is_some() {
                known.delete_after(change.key.clone(), key);
            }
            queue.delete(change.key.clone());
        }
    }
    for change in gone {
        let Some(&i) = places.get(&change.key) else {
            // Deleted here too, or a copy.
            queue.forget(&change.key);
            continue;
        };
        let base = change.base.as_ref().and_then(|b| T::read(&change.key, b));
        if base.is_some_and(|b| same(&b, &records[i])) {
            queue.forget(&change.key);
            news.gone.push(change.key.clone());
            news.changed = true;
        } else {
            // Edited here, deleted there: the edit stays.
            queue.put(change.key.clone(), records[i].bytes());
        }
    }
    if !news.gone.is_empty() {
        records.retain(|r| !news.gone.contains(&r.key()));
    }
    news
}

#[cfg(test)]
#[path = "records_test.rs"]
mod records_test;
