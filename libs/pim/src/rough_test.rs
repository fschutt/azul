//! For tests: a folder on which writes fail and a sync tool works between two calls of a save.

use std::sync::Mutex;

use azul_storage::{BatchDelete, Drive, DriveError, LocalDrive, ObjectInfo, Precondition};

use crate::task_sync::sim::Rng;

/// A step of the sync tool: the file, what it has to be still, what it becomes.
pub(crate) type Step = (String, Option<Vec<u8>>, Option<Vec<u8>>);

pub(crate) struct State {
    pub(crate) rng: Rng,
    /// One write in so many fails; 0: none.
    pub(crate) fails: u64,
    /// The writes of these keys fail always.
    pub(crate) stuck: Vec<String>,
    pub(crate) steps: Vec<Step>,
    /// The steps that were done.
    pub(crate) done: Vec<Step>,
}

pub(crate) struct Rough {
    pub(crate) below: LocalDrive,
    pub(crate) state: Mutex<State>,
}

impl Rough {
    pub(crate) fn new(below: LocalDrive, seed: u64) -> Rough {
        let state = State { rng: Rng(seed), fails: 0, stuck: Vec::new(), steps: Vec::new(), done: Vec::new() };
        Rough { below, state: Mutex::new(state) }
    }
    /// The tool may do its next step before this call.
    fn tick(&self) {
        let mut s = self.state.lock().unwrap();
        while !s.steps.is_empty() && s.rng.roll(3) == 0 {
            let many = s.steps.len() as u64;
            let at = s.rng.roll(many) as usize;
            let (key, was, new) = s.steps.remove(at);
            if self.below.get(&key).ok() != was {
                continue;
            }
            match &new {
                Some(bytes) => self.below.put(&key, bytes).unwrap(),
                None => {
                    let _gone = self.below.delete(&key);
                }
            }
            s.done.push((key, was, new));
        }
    }
    fn fails(&self, key: &str) -> Result<(), DriveError> {
        let mut s = self.state.lock().unwrap();
        let fails = s.fails;
        if s.stuck.iter().any(|k| k == key) || fails > 0 && s.rng.roll(fails) == 0 {
            return Err(DriveError::Io(format!("{key}: no space")));
        }
        Ok(())
    }
}

impl azul_storage::DriveDelegate for Rough {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.tick();
        self.below.head(key)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.tick();
        self.below.get(key)
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        self.tick();
        self.fails(key)?;
        self.below.put_if(key, bytes, condition)
    }
    fn delete_many(&self, items: &[BatchDelete<'_>]) -> Vec<Result<(), DriveError>> {
        self.tick();
        if let Err(e) = self.fails(items[0].key) {
            return vec![Err(e)];
        }
        self.below.delete_many(items)
    }
}
azul_storage::delegate_drive!(Rough);
