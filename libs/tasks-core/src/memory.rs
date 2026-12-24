//! A drive and a folder that are only in memory: for a sample project, and for the tests of a window. Nothing of them stays.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::ground::{Changing, ChangingOwn, Etag, Ground, Line, Noted, Own, Page, Put, Right, Shelf, ShelfTrouble, Trouble, When};

/// A place in memory. One of them is a drive OR a folder, never both.
#[derive(Debug, Default)]
pub struct Memory(Mutex<Held>);

#[derive(Debug, Default)]
struct Held {
    files: BTreeMap<String, (Vec<u8>, u64)>,
    logs: BTreeMap<String, Vec<String>>,
    /// No version is given twice.
    versions: u64,
}

impl Held {
    fn put(&mut self, name: &str, bytes: Vec<u8>) -> Etag {
        self.versions += 1;
        self.files.insert(name.to_owned(), (bytes, self.versions));
        Etag(self.versions.to_string())
    }
}

impl Memory {
    /// Every change of it is whole, so it can be used after a thread that had it ended badly.
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Ground for Memory {
    fn right(&self) -> Right {
        Right::Write
    }

    fn list(&self, below: &str) -> Result<Vec<(String, Etag)>, Trouble> {
        let held = self.held();
        let files = held.files.iter().filter(|(name, _)| name.starts_with(below));
        Ok(files.map(|(name, (_, version))| (name.clone(), Etag(version.to_string()))).collect())
    }

    fn read(&self, name: &str) -> Result<Option<(Vec<u8>, Etag)>, Trouble> {
        Ok(self.held().files.get(name).map(|(bytes, version)| (bytes.clone(), Etag(version.to_string()))))
    }

    fn write(&self, name: &str, bytes: &[u8], when: &When) -> Result<Put, Trouble> {
        let mut held = self.held();
        let there = held.files.get(name).map(|(_, version)| Etag(version.to_string()));
        let can = match when {
            When::New => there.is_none(),
            When::Still(etag) => there.as_ref() == Some(etag),
        };
        Ok(if can { Put::Done(held.put(name, bytes.to_vec())) } else { Put::Theirs })
    }

    fn note(&self, log: &str, text: &str) -> Noted {
        self.held().logs.entry(log.to_owned()).or_default().push(text.to_owned());
        Noted::Done
    }

    fn lines(&self, log: &str, from: u64) -> Result<Page, Trouble> {
        let held = self.held();
        let lines = held.logs.get(log).into_iter().flatten().zip(1u64..);
        let lines = lines.filter(|(_, number)| *number >= from);
        let line = |(text, number): (&String, u64)| Line { number, text: text.clone(), mark: number.to_string() };
        Ok(Page { lines: lines.map(line).collect(), next: None })
    }
}

impl Shelf for Memory {
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, ShelfTrouble> {
        Ok(self.held().files.get(name).map(|(bytes, _)| bytes.clone()))
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<(), ShelfTrouble> {
        let mut held = self.held();
        let (bytes, _care) = change(held.files.get(name).map(|(bytes, _)| bytes.clone()))?;
        held.put(name, bytes);
        Ok(())
    }

    fn change_own(&self, name: &str, change: &mut ChangingOwn<'_>) -> Result<(), ShelfTrouble> {
        let mut held = self.held();
        let bytes = change(held.files.get(name).map_or(Own::Nothing, |(bytes, _)| Own::Ours(bytes.clone())))?;
        held.put(name, bytes);
        Ok(())
    }

    fn forget(&self, name: &str, can_go: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), ShelfTrouble> {
        let mut held = self.held();
        if held.files.get(name).is_some_and(|(bytes, _)| can_go(bytes)) {
            held.files.remove(name);
        }
        Ok(())
    }

    fn names(&self, below: &str) -> Result<Vec<String>, ShelfTrouble> {
        Ok(self.held().files.keys().filter(|name| name.starts_with(below)).cloned().collect())
    }
}
