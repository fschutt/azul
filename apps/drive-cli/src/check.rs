//! `azdrive sync check`: looks at the link and the credentials (and, with `--online`, at the storage)
//! and says whether the server is as the Workspace app wants it. The output is `KEY=value` lines
//! that end with `AZ-STATE=unchanged|needed|drift`.

use std::{fs, io::Read, path::Path};

use azlin_drop::handover::object_key;
use azul_storage::DriveError;

use crate::upload::{classify, reach, Failure, Kind, Opener, Paths, Reach};

/// What the check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Unchanged,
    /// The link is not there yet.
    Needed,
    /// A file is there and wrong, or the storage does not answer.
    Drift,
}

/// The result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    pub state: CheckState,
    pub info: Vec<String>,
    pub missing: Vec<String>,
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

/// Looks at the files, and at the storage when `online` holds an opener. With `key` the credentials of that
/// file are looked at and not those the link names: a new key is tried before it takes the place of the old.
#[must_use]
pub fn check(paths: &Paths, key: Option<&Path>, now: u64, online: Option<&dyn Opener>) -> CheckReport {
    let mut info = Vec::new();
    let mut missing = Vec::new();
    let mut drift = Vec::new();
    let mut found = None;
    match fs::File::open(&paths.link) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            missing.push("link-missing".to_string())
        }
        Err(_) => drift.push("link-bad:unreadable".to_string()),
        Ok(file) => {
            let mut bytes = Vec::new();
            let _ = file
                .take(crate::link::MAX_FILE_BYTES as u64 + 1)
                .read_to_end(&mut bytes);
            match crate::link::DriveLink::parse(&bytes) {
                Ok(mut link) => {
                    info.push(format!("DRIVE={}", link.drive));
                    if let Some(key) = key {
                        link.credentials = None;
                        link.credentials_expire = None;
                        link.credentials_file = Some(key.display().to_string());
                    }
                    match link.credentials(now) {
                        Ok((credentials, expire)) => {
                            if let Some(at) = expire {
                                info.push(format!("CREDENTIALS_EXPIRE={at}"));
                            }
                            found = Some((link, credentials));
                        }
                        Err(code) => drift.push(code),
                    }
                }
                Err(code) => drift.push(code),
            }
        }
    }
    if let (Some(opener), Some((link, credentials))) = (online, found) {
        match opener.open(&link, credentials, &paths.resume_dir()) {
            Err(code) => drift.push(code),
            Ok(handle) => {
                let probe = object_key(&"0".repeat(32)).unwrap_or_default();
                // The key has to add. A key that reads its own copies back needs no other proof; the answer
                // to a look at an object that is not there is "not found" for it.
                let answer = handle.may_add(&probe).map_err(|e| classify(&e)).and_then(|proves| {
                    match handle.drive().head(&probe) {
                        _ if proves => Ok(()),
                        Ok(_) | Err(DriveError::NotFound { .. }) => Ok(()),
                        Err(e) if classify(&e).code == "storage-denied" => Err(Failure { kind: Kind::Denied, code: "etag-unproven".to_string() }),
                        Err(e) => Err(classify(&e)),
                    }
                });
                match answer.and_then(|()| reach(handle.as_ref())) {
                    Ok(Reach::Drop) => info.push("KEY_REACH=drop".to_string()),
                    Ok(Reach::Wide) => info.push("KEY_REACH=wide".to_string()),
                    Err(failure) => drift.push(failure.code),
                }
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
