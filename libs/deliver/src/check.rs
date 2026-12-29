//! `azdrive deliver check`: looks at the files (and, with `--online`, at Stalwart) and says whether
//! the server is as the Workspace app wants it. The output is `KEY=value` lines that end with
//! `AZ-STATE=unchanged|needed|drift`.

use std::path::Path;

use crate::{
    engine::{read_password, Paths},
    jmap::JmapConnect,
    dropfile,
    rules::{self, mailbox_id, Rules},
    spool::{Spool, Usage},
};

/// What the check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    /// Everything is as wanted.
    Unchanged,
    /// A file is not there yet.
    Needed,
    /// A file is there and wrong, or something does not answer.
    Drift,
}

/// The result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    pub state: CheckState,
    /// The lines before the verdict.
    pub info: Vec<String>,
    /// Files that are not there (`rules-missing`, `drop-file-missing`).
    pub missing: Vec<String>,
    /// Every problem, as a stable code.
    pub drift: Vec<String>,
}

impl CheckReport {
    /// The text on stdout.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.info {
            out.push_str(line);
            out.push('\n');
        }
        for code in &self.missing {
            out.push_str(&format!("AZ-MISSING={code}\n"));
        }
        match self.state {
            CheckState::Unchanged => out.push_str("AZ-STATE=unchanged\n"),
            CheckState::Needed => out.push_str("AZ-STATE=needed\n"),
            CheckState::Drift => {
                out.push_str("AZ-STATE=drift\n");
                for code in &self.drift {
                    out.push_str(&format!("AZ-DRIFT={code}\n"));
                }
            }
        }
        out
    }

    /// The exit code: 0 for `unchanged`, 2 otherwise.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        if self.state == CheckState::Unchanged {
            0
        } else {
            2
        }
    }
}

fn read(path: &Path, max: usize) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("too-large".to_string());
    }
    Ok(Some(bytes))
}

/// Looks at the files, and at Stalwart when `online` holds a connector. `free` is the free space
/// of the disk the spool lies on.
#[must_use]
pub fn check(paths: &Paths, online: Option<&dyn JmapConnect>, free: Option<u64>) -> CheckReport {
    let mut info = Vec::new();
    let mut missing = Vec::new();
    let mut drift = Vec::new();
    let mut rules: Option<Rules> = None;
    match read(&paths.rules, rules::MAX_FILE_BYTES) {
        Ok(None) => missing.push("rules-missing".to_string()),
        Err(e) if e == "too-large" => drift.push("rules-too-big".to_string()),
        Err(_) => drift.push("rules-bad:unreadable".to_string()),
        Ok(Some(bytes)) => match Rules::parse(&bytes) {
            Ok(loaded) => {
                for note in &loaded.notes {
                    info.push(format!("NOTE={note}"));
                }
                drift.extend(loaded.drift.iter().cloned());
                info.push(format!("MAILBOXES={}", loaded.rules.mailboxes.len()));
                rules = Some(loaded.rules);
            }
            Err(code) => drift.push(code),
        },
    }
    match read(&paths.drop_file, dropfile::MAX_FILE_BYTES) {
        Ok(None) => missing.push("drop-file-missing".to_string()),
        Err(e) if e == "too-large" => drift.push("drop-file-bad:size".to_string()),
        Err(_) => drift.push("drop-file-bad:unreadable".to_string()),
        Ok(Some(bytes)) => match dropfile::load_drop(&bytes) {
            Ok(drop) => {
                info.push(format!("DROP_SUITE={}", drop.key.suite()));
                info.push(format!("DROP_KEY_ID={}", drop.key.key_id_hex()));
            }
            Err(code) => drift.push(code),
        },
    }
    if let Some(rules) = &rules {
        // a folder that is not there holds nothing
        let usage = Spool::open(&paths.spool).map_or_else(|_| Usage::default(), |spool| spool.usage());
        if usage.bytes >= rules.spool_max_bytes {
            drift.push("spool-full".to_string());
        }
        if free.is_some_and(|f| f < rules.min_free_bytes) {
            drift.push("disk-low".to_string());
        }
        for rule in &rules.mailboxes {
            let id = mailbox_id(&rule.address);
            let password = match read_password(&rule.password_file) {
                Ok(password) => password,
                Err(code) => {
                    drift.push(format!("{code}:{id}"));
                    continue;
                }
            };
            let Some(connect) = online else { continue };
            match connect.connect(&rules.jmap, &rule.login, &password) {
                Err(crate::jmap::JmapError::Denied) => drift.push(format!("jmap-denied:{id}")),
                Err(crate::jmap::JmapError::Down(_)) => drift.push(format!("jmap-down:{id}")),
                Err(other) => drift.push(format!("{}:{id}", other.code())),
                Ok(mut jmap) => match jmap.folders() {
                    Ok(folders) if folders.inbox.is_none() && folders.junk.is_none() => {
                        drift.push(format!("jmap-protocol:no-folders:{id}"))
                    }
                    Ok(_) => {}
                    Err(crate::jmap::JmapError::Denied) => drift.push(format!("jmap-denied:{id}")),
                    Err(crate::jmap::JmapError::Down(_)) => drift.push(format!("jmap-down:{id}")),
                    Err(other) => drift.push(format!("{}:{id}", other.code())),
                },
            }
        }
    }
    let state = if !drift.is_empty() {
        CheckState::Drift
    } else if !missing.is_empty() {
        CheckState::Needed
    } else {
        CheckState::Unchanged
    };
    CheckReport {
        state,
        info,
        missing,
        drift,
    }
}
