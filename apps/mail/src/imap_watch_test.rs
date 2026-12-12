//! The watch loop against a server that says what a script says.

use std::collections::VecDeque;

use super::*;
use crate::{
    folders::ServerMailbox,
    sync::{MessageMeta, Selected},
};

/// A server that opens every folder and answers the waits in turn from its script.
#[derive(Default)]
struct Scripted {
    opened: Vec<String>,
    script: VecDeque<Result<IdleEvent, SyncError>>,
    waits: usize,
}

impl MailSource for Scripted {
    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
        Ok(Vec::new())
    }

    fn select(&mut self, name: &str) -> Result<Selected, SyncError> {
        self.opened.push(name.to_string());
        Ok(Selected {
            uidvalidity: 1,
            uid_next: Some(1),
            exists: 0,
        })
    }

    fn search_from(&mut self, _first: u32) -> Result<Vec<u32>, SyncError> {
        Ok(Vec::new())
    }

    fn fetch_meta(&mut self, _uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        Ok(Vec::new())
    }

    fn fetch_bodies(&mut self, _uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        Ok(Vec::new())
    }

    fn idle_wait(&mut self, _slice: Duration) -> Result<IdleEvent, SyncError> {
        self.waits += 1;
        self.script.pop_front().unwrap_or(Ok(IdleEvent::Quiet))
    }
}

fn server(script: Vec<Result<IdleEvent, SyncError>>) -> Scripted {
    Scripted {
        script: script.into(),
        ..Scripted::default()
    }
}

#[test]
fn every_change_is_told_and_the_watch_ends_when_it_is_stopped() {
    let mut source = server(vec![
        Ok(IdleEvent::Quiet),
        Ok(IdleEvent::Changed),
        Ok(IdleEvent::Quiet),
        Ok(IdleEvent::Changed),
    ]);
    let mut told = 0;
    let mut asked = 0;
    let ended = watch(
        &mut source,
        "INBOX",
        SLICE,
        &mut || {
            asked += 1;
            asked > 6
        },
        &mut || {
            told += 1;
            true
        },
    );
    assert_eq!(ended, Ok(Ended::Stopped));
    assert_eq!(told, 2);
    assert_eq!(source.opened, vec![String::from("INBOX")]);
    assert_eq!(source.waits, 6, "one wait before every stop question but the last");
}

#[test]
fn a_server_without_idle_ends_the_watch_at_once_so_that_the_window_polls() {
    let mut source = server(vec![Ok(IdleEvent::Unsupported)]);
    let ended = watch(&mut source, "INBOX", SLICE, &mut || false, &mut || true);
    assert_eq!(ended, Ok(Ended::Unsupported));
    assert_eq!(source.waits, 1);
}

#[test]
fn a_connection_that_breaks_is_an_error_for_the_caller_to_retry() {
    let mut source = server(vec![
        Ok(IdleEvent::Quiet),
        Err(SyncError::Connect(String::from("connection reset"))),
    ]);
    let ended = watch(&mut source, "INBOX", SLICE, &mut || false, &mut || true);
    assert_eq!(ended, Err(SyncError::Connect(String::from("connection reset"))));
}

#[test]
fn nobody_listening_ends_the_watch() {
    let mut source = server(vec![Ok(IdleEvent::Changed), Ok(IdleEvent::Changed)]);
    let mut told = 0;
    let ended = watch(
        &mut source,
        "INBOX",
        SLICE,
        &mut || false,
        &mut || {
            told += 1;
            false
        },
    );
    assert_eq!(ended, Ok(Ended::Stopped));
    assert_eq!(told, 1, "the second change is never waited for");
}
