//! A recovery request: what the officers are asked to release their shares for.
//!
//! The request names the escrow key, the generation of the shares, a ticket (why the request is
//! made) and one task. Its id is a SHA-384 over all of these. An officer signs a release for ONE
//! request id, so a release cannot be used for another key, another generation, another ticket or
//! another task.
//!
//! The ticket is printable ASCII (graphic characters and the space) of 1 to [`MAX_TICKET`] bytes. It
//! goes into the audit record as one line, so it can hold no line break.

use azul_crypto::hash::{hash_role, HashRole};
use azul_crypto::kem::KemPublic;
use azul_crypto::limits::cap;
use azul_crypto::KeyId;

use crate::error::EscrowError;
use crate::rotate::{Handover, MemberWrap, MAX_ROTATION_WRAPS};
use crate::wrap::{check_member, check_new_key, wrap_key_id, MAX_WRAP};

/// The label of the request id.
pub const REQUEST_LABEL: &[u8] = b"azlin-escrow/v1/request";

/// The longest ticket, in bytes.
pub const MAX_TICKET: usize = 200;

/// What the agent does once it holds the escrow key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Open the wrap of one member key and seal the key to the member's NEW key.
    Recover {
        /// The member the wrap belongs to.
        member_id: Vec<u8>,
        /// The wrap (an AZX envelope of suite 4 sealed to the escrow public record).
        wrap: Vec<u8>,
        /// The member's new key (suite 3 or stronger).
        new_key: KemPublic,
    },
    /// Split the same seed again to new officers, under the next generation of shares. The key
    /// and every wrap stay as they are.
    Reshare {
        /// The custody and the officers the new shares go to.
        handover: Handover,
    },
    /// Make a new seed and a new key pair, seal every member key again to the new public key and
    /// hand out new shares. The old key is retired.
    Rotate {
        /// The custody and the officers the new shares go to.
        handover: Handover,
        /// Every wrap of the old key. A wrap that is left out stays under the old key.
        wraps: Vec<MemberWrap>,
    },
}

/// Appends `part` with its length (4 bytes, big endian).
pub(crate) fn put(out: &mut Vec<u8>, part: &[u8]) {
    out.extend_from_slice(&u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(part);
}

impl Task {
    /// A short name of the task for the audit record.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Task::Recover { .. } => "recover",
            Task::Reshare { .. } => "reshare",
            Task::Rotate { .. } => "rotate",
        }
    }

    fn check(&self) -> Result<(), EscrowError> {
        match self {
            Task::Recover { member_id, wrap, new_key } => {
                check_member(member_id)?;
                cap("escrow-wrap", wrap.len(), MAX_WRAP)?;
                wrap_key_id(wrap)?;
                check_new_key(new_key)
            }
            Task::Reshare { .. } => Ok(()),
            Task::Rotate { wraps, .. } => {
                cap("escrow-rotation-wraps", wraps.len(), MAX_ROTATION_WRAPS)?;
                for item in wraps {
                    check_member(&item.member_id)?;
                    cap("escrow-wrap", item.wrap.len(), MAX_WRAP)?;
                    wrap_key_id(&item.wrap)?;
                }
                Ok(())
            }
        }
    }

    fn absorb(&self, out: &mut Vec<u8>) {
        match self {
            Task::Recover { member_id, wrap, new_key } => {
                out.push(1);
                put(out, member_id);
                put(out, &hash_role(HashRole::Content, wrap).bytes);
                put(out, &new_key.suite.0.to_be_bytes());
                put(out, &new_key.key_id().0);
            }
            Task::Reshare { handover } => {
                out.push(2);
                handover.absorb(out);
            }
            Task::Rotate { handover, wraps } => {
                out.push(3);
                handover.absorb(out);
                put(out, &u32::try_from(wraps.len()).unwrap_or(u32::MAX).to_be_bytes());
                for item in wraps {
                    put(out, &item.member_id);
                    put(out, &hash_role(HashRole::Content, &item.wrap).bytes);
                }
            }
        }
    }
}

/// The ticket of a request is printable ASCII of 1 to [`MAX_TICKET`] bytes.
///
/// # Errors
///
/// `Malformed("escrow-ticket")` for an empty ticket or a byte that is not printable ASCII,
/// `TooLarge` over [`MAX_TICKET`].
pub fn check_ticket(ticket: &str) -> Result<(), EscrowError> {
    if ticket.is_empty() || !ticket.bytes().all(|byte| byte == b' ' || byte.is_ascii_graphic()) {
        return Err(EscrowError::Malformed("escrow-ticket"));
    }
    if ticket.len() > MAX_TICKET {
        return Err(EscrowError::TooLarge { what: "escrow-ticket", len: ticket.len(), max: MAX_TICKET });
    }
    Ok(())
}

/// A request to recover: the escrow key, the generation of its shares, a ticket and a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRequest {
    escrow_key_id: KeyId,
    generation: u32,
    ticket: String,
    task: Task,
}

impl RecoveryRequest {
    /// Makes a request. The ticket and the task are checked.
    ///
    /// # Errors
    ///
    /// The errors of [`check_ticket`] and, for a recover task, `Malformed` or `TooLarge` for the
    /// member id or the wrap, `SuiteTooWeak` for a new key below suite 3.
    pub fn new(escrow_key_id: KeyId, generation: u32, ticket: &str, task: Task) -> Result<RecoveryRequest, EscrowError> {
        check_ticket(ticket)?;
        task.check()?;
        Ok(RecoveryRequest { escrow_key_id, generation, ticket: ticket.to_owned(), task })
    }

    /// The escrow key the shares belong to.
    #[must_use]
    pub fn escrow_key_id(&self) -> &KeyId {
        &self.escrow_key_id
    }

    /// The generation of the shares.
    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// The ticket.
    #[must_use]
    pub fn ticket(&self) -> &str {
        &self.ticket
    }

    /// The task.
    #[must_use]
    pub fn task(&self) -> &Task {
        &self.task
    }

    /// The id of the request: SHA-384 over the label, the escrow key id, the generation, the ticket
    /// and the task, each part with its length.
    #[must_use]
    pub fn id(&self) -> Vec<u8> {
        let mut message = Vec::with_capacity(REQUEST_LABEL.len() + 1 + 16 + 4 + 4 + self.ticket.len() + 128);
        message.extend_from_slice(REQUEST_LABEL);
        message.push(0);
        message.extend_from_slice(&self.escrow_key_id.0);
        message.extend_from_slice(&self.generation.to_be_bytes());
        put(&mut message, self.ticket.as_bytes());
        self.task.absorb(&mut message);
        hash_role(HashRole::Transcript, &message).bytes
    }
}

#[cfg(test)]
#[path = "request_test.rs"]
mod request_test;
