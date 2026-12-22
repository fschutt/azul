//! Records with a file each (an event, a contact) in a folder other devices write into: the merge of a
//! record's file, and what a scan or a save changes in the app's list of them.
//!
//! Where both sides changed one field, the version being saved keeps the record's file and the other one
//! becomes a record of its own ([`Record::as_other`]), next to it in the app: nothing is written over,
//! and the user drops what is not wanted. (A task keeps the other value inside: [`crate::task_sync`].)

use std::collections::HashMap;

use crate::{
    shared_files::{Change, Kind, Known, Merged},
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

/// What the file `key` is to a list of records of this kind.
#[must_use]
pub fn kind<T: Record>(key: &str, bytes: &[u8]) -> Kind {
    if T::read(key, bytes).is_some() {
        Kind::File
    } else {
        T::read_copy(key, bytes).map_or(Kind::Unreadable, |record| Kind::CopyOf(record.key()))
    }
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
    /// The records made of two versions on a device that does not have the one both came from: what one side took
    /// away may be back.
    pub unsure: Vec<String>,
}

impl News {
    /// Adds what `other` says.
    pub fn add(&mut self, other: News) {
        self.changed |= other.changed;
        self.arrived.extend(other.arrived);
        self.gone.extend(other.gone);
        self.both.extend(other.both);
        self.unsure.extend(other.unsure);
    }
}

/// Takes `changes` (of [`Known::take`] or [`Known::landed`]) into `records`; what has to be written for
/// it is queued. A change that is no record of this kind is left out. Called after every batch and scan,
/// also without a change: a sync tool's copy goes when the file it is a copy of holds it.
pub fn apply<T: Record>(records: &mut Vec<T>, queue: &mut WriteQueue, known: &mut Known, changes: &[Change]) -> News {
    let mut news = News::default();
    let mut places: HashMap<String, usize> = records.iter().enumerate().map(|(i, r)| (r.key(), i)).collect();
    for change in changes {
        let Some(now) = &change.now else {
            continue;
        };
        let theirs = match &change.copy_of {
            None => T::read(&change.key, now),
            Some(_) => T::read_copy(&change.key, now),
        };
        let Some(theirs) = theirs else {
            continue;
        };
        let key = theirs.key();
        let window = known.window_of(&key, &[]);
        let Some(&i) = places.get(&key) else {
            // New, or deleted here while it was edited there: the edit stays. What was merged into the one that went is
            // not in this one.
            known.starts_anew(&key);
            known.taken(&change.key);
            places.insert(key.clone(), records.len());
            news.arrived.push(key.clone());
            news.changed = true;
            if change.copy_of.is_some() {
                known.merged_in(&key, now);
                queue.put(key.clone(), theirs.bytes());
            } else {
                queue.forget(&key);
            }
            records.push(theirs);
            continue;
        };
        known.taken(&change.key);
        if change.old {
            // It has nothing to add. What is shown was made from it, and has its place again.
            if change.copy_of.is_none() {
                queue.put(key, records[i].bytes());
            }
            continue;
        }
        // A record the app made up until its file arrives (the default calendar): the file is it.
        if change.copy_of.is_none() && change.base.is_none() && known.is_new(&key) && queue.waiting(&key).is_none() {
            news.changed |= !same(&records[i], &theirs);
            records[i] = theirs;
            continue;
        }
        // As its file has it: what the file does not keep is no change of the user's.
        let mine = T::read(&key, &records[i].bytes()).unwrap_or_else(|| records[i].clone());
        let base = change.base.as_ref().and_then(|b| T::read(&key, b));
        let (one, conflict) = T::merge(base.as_ref(), &mine, &theirs);
        if conflict {
            news.both.push(key.clone());
            let other = theirs.as_other();
            // What the file says it holds has to be on the drive before.
            known.write_first(other.key(), &key);
            if !places.contains_key(&other.key()) {
                queue.put(other.key(), other.bytes());
                places.insert(other.key(), records.len());
                records.push(other.clone());
                news.changed = true;
            }
        } else if change.is_told(!same(&mine, &theirs)) {
            news.unsure.push(key.clone());
            news.changed = true;
        }
        news.changed |= !same(&one, &mine);
        known.shows(&key, &one.bytes());
        if let Some((_, line)) = window.filter(|(was, _)| !T::read(&key, was).is_some_and(|was| same(&was, &mine))) {
            known.name_edits(&key, &line, &mine.bytes(), &one.bytes());
        }
        if change.copy_of.is_some() {
            // Written in any case: the file says then that the copy is in it.
            known.merged_in(&key, now);
            queue.put(key, one.bytes());
        } else if same(&one, &theirs) && known.says_all(&key) {
            queue.forget(&key);
        } else {
            queue.put(key, one.bytes());
        }
        records[i] = one;
    }
    for change in changes.iter().filter(|c| c.now.is_none()) {
        let Some(&i) = places.get(&change.key) else {
            // Deleted here too, or a copy.
            queue.forget(&change.key);
            continue;
        };
        let base = change.base.as_ref().and_then(|b| T::read(&change.key, b));
        if base.is_some_and(|b| same(&b, &records[i])) && !known.has_copy(&change.key) {
            queue.forget(&change.key);
            news.gone.push(change.key.clone());
            news.changed = true;
        } else {
            // Edited here, deleted there: the edit stays. Or a sync tool put it aside, under another name,
            // for a version that did not come.
            queue.put(change.key.clone(), records[i].bytes());
        }
    }
    if !news.gone.is_empty() {
        records.retain(|r| !news.gone.contains(&r.key()));
        news.gone.iter().for_each(|key| known.let_go(key));
    }
    for key in known.silent(|key| records.iter().any(|r| r.key() == key)) {
        if let Some(record) = records.iter().find(|r| r.key() == key) {
            queue.put(key, record.bytes());
        }
    }
    for copy in known.finished_copies() {
        // Of this kind of record only: the folder may hold others.
        let ours = known.bytes(&copy).is_some_and(|bytes| T::read_copy(&copy, bytes).is_some());
        if ours && queue.waiting(&copy).is_none() {
            known.delete_copy(&copy);
            queue.delete(copy);
        }
    }
    news
}

#[cfg(test)]
#[path = "records_test.rs"]
mod records_test;

#[cfg(test)]
#[path = "records_many_test.rs"]
mod records_many_test;

#[cfg(test)]
#[path = "records_guard_test.rs"]
mod records_guard_test;

#[cfg(test)]
#[path = "records_wild_test.rs"]
mod records_wild_test;

#[cfg(test)]
#[path = "records_later_test.rs"]
mod records_later_test;
