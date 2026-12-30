//! The step after `secrets init` made a new age identity: its private key, shown once in a
//! window of its own to copy or save, until the person says it is stored safely - plain Rust; of azul
//! only the answer of the clipboard.
//!
//! The key never reaches the progress panel, the outcome or a log: the typed call answers it as
//! data ([`azctl::api::SecretsInit::recovery`]), and a CLI document (what the E2E's fake prints)
//! gives it up here before the page reads the document ([`RecoveryStep::take_from`]).

use azctl::api::RecoveryKey;
use azul::dom::CopyAnswer;
use serde_json::Value;

use crate::model::{Body, Parsed};
use crate::runner::Answer;

/// The name Save to file suggests.
pub const FILE_NAME: &str = "azlin-secrets-recovery-key.txt";

/// The recovery key's step while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryStep {
    /// The private key; its memory is wiped when the step closes.
    pub key: RecoveryKey,
    /// The identity's public key, shown beside it so two backups can be told apart.
    pub public_key: String,
    /// The person ticked "I stored it somewhere safe": Close acts only then.
    pub stored: bool,
    /// What the clipboard answered to the last copy of the key; `None`: not copied, or no answer yet.
    pub copied: Option<CopyAnswer>,
}

impl RecoveryStep {
    /// The step a finished `secrets init` opens: only for a new identity, whose key the answer
    /// carries.
    #[must_use]
    pub fn of_answer(answer: Option<&Result<Answer, azctl::api::Failure>>) -> Option<RecoveryStep> {
        match answer? {
            Ok(Answer::SecretsInit(d)) => d.recovery.clone().map(|key| RecoveryStep {
                key,
                public_key: d.public_key.clone(),
                stored: false,
                copied: None,
            }),
            _ => None,
        }
    }

    /// The step of a `secrets init` document (`result.recovery_key`), the key taken out of the
    /// document so nothing that shows it later can show the key.
    pub fn take_from(parsed: &mut Parsed) -> Option<RecoveryStep> {
        let Parsed::Doc(d) = parsed else { return None };
        let Body::Action(a) = &mut d.body else { return None };
        let result = a.result.as_object_mut()?;
        let key = match result.remove("recovery_key")? {
            Value::String(k) => k,
            _ => return None,
        };
        let public_key = result
            .get("public_key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some(RecoveryStep {
            key: RecoveryKey::new(key),
            public_key,
            stored: false,
            copied: None,
        })
    }

    /// Whether Close may end the step.
    #[must_use]
    pub fn can_close(&self) -> bool {
        self.stored
    }

    /// What Save to file writes: an age identity file (comments, then the key on a line of its
    /// own), so `age -d -i <file>` opens the secrets with it.
    #[must_use]
    pub fn file_text(&self) -> String {
        format!(
            "# The recovery key of the Azlin secrets store. Keep it on a USB stick or on paper,\n\
             # not on this computer and not in the secrets store.\n\
             # public key: {}\n{}\n",
            self.public_key,
            self.key.expose()
        )
    }
}

#[cfg(test)]
#[path = "tests/recovery_tests.rs"]
mod tests;
