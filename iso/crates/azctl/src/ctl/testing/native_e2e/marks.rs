//! What the clients of the test have in the head of their space, and how they know its history.
//!
//! Each move of the head adds one number, its mark: `[1]`, then `[1,2]`, then `[1,2,3]`. So a head says by
//! itself which moves came before it, and a test sees at once when one is missing. The newest state of a
//! device lies in a file and is written before it is sent, as an app does it.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use azlin_client::{Contains, History};
use azlin_known::{Read, Why};
use azlin_sync_node::HeadValue;

use super::orders::Head;
use crate::ctl::config::write_private;
use crate::ctl::look;

/// The marks of a head, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marks(pub Vec<u32>);

impl Marks {
    /// These marks and one more; the same when it is there already.
    pub fn with(&self, mark: u32) -> Marks {
        let mut marks = self.0.clone();
        if !marks.contains(&mark) {
            marks.push(mark);
        }
        Marks(marks)
    }

    /// These marks, and those of `other` that are missing here.
    pub fn and(&self, other: &Marks) -> Marks {
        other
            .0
            .iter()
            .fold(self.clone(), |all, mark| all.with(*mark))
    }

    pub fn value(&self) -> HeadValue {
        let words: Vec<String> = self.0.iter().map(u32::to_string).collect();
        HeadValue::new(words.join(",").into_bytes())
    }

    /// Reads [`Marks::value`]; none for anything else.
    pub fn read(bytes: &[u8]) -> Option<Marks> {
        let text = std::str::from_utf8(bytes).ok()?;
        let marks: Option<Vec<u32>> = text.split(',').map(|word| word.parse().ok()).collect();
        marks.map(Marks)
    }

    /// The head as the test writes it down.
    pub fn head(&self) -> Head {
        Head {
            number: u64::try_from(self.0.len()).unwrap_or(u64::MAX),
            hash: blake3::hash(self.value().as_bytes()).to_hex().to_string(),
        }
    }
}

/// The history of one device: its newest marks, in memory and in a file of its folder.
pub struct Newest {
    file: PathBuf,
    ours: Mutex<Option<Marks>>,
}

impl Newest {
    /// Opens what the last process of this device has left.
    ///
    /// # Errors
    /// The file is there and cannot be read.
    pub fn open(file: PathBuf) -> Result<Newest, String> {
        let there = look::present(&file).map_err(|e| format!("{}: {e:#}", file.display()))?;
        let ours = if there {
            let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let marks = Marks::read(&bytes);
            Some(marks.ok_or_else(|| format!("{}: these are no marks", file.display()))?)
        } else {
            None
        };
        Ok(Newest {
            file,
            ours: Mutex::new(ours),
        })
    }

    pub fn marks(&self) -> Option<Marks> {
        self.ours
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Writes down the newest state of this device, before anybody is asked to take it.
    ///
    /// # Errors
    /// The disk.
    pub fn is_now(&self, marks: &Marks) -> Result<(), String> {
        write_private(&self.file, marks.value().as_bytes()).map_err(|e| format!("{e:#}"))?;
        *self.ours.lock().unwrap_or_else(PoisonError::into_inner) = Some(marks.clone());
        Ok(())
    }
}

impl History for Newest {
    type Commit = Marks;

    async fn ours(&self) -> Read<Marks> {
        match self.marks() {
            Some(marks) => Read::Known(marks),
            None => Read::NotThere,
        }
    }

    async fn commit_of(&self, head: &HeadValue) -> Read<Marks> {
        match Marks::read(head.as_bytes()) {
            Some(marks) => Read::Known(marks),
            None => Read::NotKnown(Why::Unreadable),
        }
    }

    async fn contains(&self, newer: &Marks, older: &Marks) -> Read<Contains> {
        Read::Known(if newer.0.starts_with(&older.0) {
            Contains::Yes
        } else {
            Contains::No
        })
    }
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
