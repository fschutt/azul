//! `azdrive sync check`: looks at the link and the credentials (and, with `--online`, at the storage)
//! and says whether the server is as the Workspace app wants it. The output is `KEY=value` lines
//! that end with `AZ-STATE=unchanged|needed|drift`.

use std::{fs, io::Read};

use azlin_drop::handover::object_key;
use azul_storage::DriveError;

use crate::upload::{classify, Opener, Paths};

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

/// Looks at the files, and at the storage when `online` holds an opener.
#[must_use]
pub fn check(paths: &Paths, now: u64, online: Option<&dyn Opener>) -> CheckReport {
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
                Ok(link) => {
                    info.push(format!("DRIVE={}", link.drive));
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
                // A key that is not there: "not found" says the storage answered and let this
                // server in.
                let probe = object_key(&"0".repeat(32)).unwrap_or_default();
                match handle.drive().head(&probe) {
                    Ok(_) | Err(DriveError::NotFound { .. }) => {}
                    Err(e) => drift.push(classify(&e).code),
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
