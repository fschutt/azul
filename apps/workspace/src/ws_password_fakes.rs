//! The mailboxes of the sample server: anna@ and ben@example.org are there, each with a password, two app passwords, two signed-in programs and one
//! device that gets notices. A new password ends them.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use azworkspace_core::{
    server_orders::mail::{EndedSignIns, Got, Made, Others, GONE},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{ws_fakes::SAMPLE_PASSWORD, ws_password::Asked};

/// What signs in at a mailbox beside its password.
#[derive(Clone, Copy, Debug, Default)]
struct Ways {
    app_passwords: usize,
    programs: usize,
    notices: usize,
}

/// The mailboxes by their addresses.
#[derive(Debug)]
pub(crate) struct SampleMailboxes(Mutex<BTreeMap<String, Ways>>);

impl Default for SampleMailboxes {
    fn default() -> SampleMailboxes {
        let used = Ways { app_passwords: 2, programs: 2, notices: 1 };
        SampleMailboxes(Mutex::new(["anna@example.org", "ben@example.org"].map(|address| (address.to_string(), used)).into()))
    }
}

impl SampleMailboxes {
    pub(crate) fn give(&self, address: &str, asked: Asked) -> Outcome<Got> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ways) = all.get_mut(address) {
            let kept = match asked {
                Asked::Mailbox | Asked::NewPassword(Others::End) => 0,
                Asked::NewPassword(Others::Keep) => ways.app_passwords,
            };
            let was = std::mem::replace(ways, Ways { app_passwords: kept, ..Ways::default() });
            let ended = EndedSignIns { app_passwords: was.app_passwords - kept, kept, programs: was.programs, notices: was.notices, ..EndedSignIns::default() };
            return Ok(Got::NewPassword { password: Secret::new(SAMPLE_PASSWORD), ended: Box::new(ended) });
        }
        match asked {
            Asked::Mailbox => {
                all.insert(address.to_string(), Ways::default());
                Ok(Got::Mailbox(Made::ByTheServer(Secret::new(SAMPLE_PASSWORD))))
            }
            Asked::NewPassword(_) => Err(Words::new(GONE).arg("address", address)),
        }
    }
}
