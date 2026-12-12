//! Helpers the tests of the metrics share: a fake SSH, a fake reach, keys and filled stores.

use std::{path::PathBuf, sync::Mutex, time::Duration};

use azlin_metrics::{Key, Kind, Limits, Store};

use crate::{
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_ssh::Reach,
    words::{Outcome, Words},
};

/// The start of 2027-01-16, a day boundary, so that tests read in whole days.
pub const NOW: u64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 86_400;

/// The answer of the fake: the script goes in, the output comes out.
type Answer = Box<dyn Fn(&str) -> Outcome<Output> + Send + Sync>;

pub struct FakeSsh {
    answer: Answer,
    calls: Mutex<Vec<String>>,
}

impl FakeSsh {
    pub fn new(answer: impl Fn(&str) -> Outcome<Output> + Send + Sync + 'static) -> FakeSsh {
        FakeSsh { answer: Box::new(answer), calls: Mutex::new(Vec::new()) }
    }

    pub fn says(text: &str) -> FakeSsh {
        let text = text.to_string();
        FakeSsh::new(move |_| Ok(ok(&text)))
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

impl SshTransport for FakeSsh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-failed"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(script.to_string());
        }
        (self.answer)(script)
    }
}

pub fn ok(stdout: &str) -> Output {
    Output { code: 0, stdout: stdout.to_string(), ..Output::default() }
}

pub fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/k"), known_hosts: PathBuf::from("/h") }
}

pub struct Ports(pub Vec<u16>);

impl Reach for Ports {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        self.0.contains(&port)
    }
}

pub fn key(name: &str, labels: &[(&str, &str)]) -> Key {
    Key::new(name, labels, &Limits::default()).unwrap()
}

/// `minutes` points ending one minute before `end`, the value from `f(minute)`.
pub fn fill(store: &mut Store, key: &Key, kind: Kind, end: u64, minutes: u64, f: impl Fn(u64) -> f64) {
    for m in 0..minutes {
        store.push(key, kind, end - (minutes - m) * 60, f(m)).unwrap();
    }
}
