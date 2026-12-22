//! Sending a mail that was encrypted (or signed) before it came here: its bytes are ready, and an encrypted one
//! has a copy for each Bcc recipient and one for the sender.
//!
//! Each copy is an entry of the Outbox like any other mail, so the retries, the refusals and Send Again work as
//! they do. The sender's own copy lies beside each entry as `<id>.own.eml` and is what goes into Sent: it opens
//! with the sender's key and names the Bcc recipients, inside. All copies have one Message-ID, and Sent
//! takes a Message-ID once, so it holds one mail however many copies went out.
//!
//! Nothing here can read the mail: the subject in the Outbox is the one outside.

use super::{
    attempt, finish, first_try_busy, hand_over, message, now_secs, outbox_dir, outbox_id, take_turn, write_entry, Again, DriveFolder, MailStore,
    Network, OutboxEntry, OutboxState, RecipientProgress, RecipientState, SendSettings, SendStatus, Transport, OUTBOX_FORMAT,
};

/// One copy as it goes out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedCopy {
    /// The addresses it is delivered to.
    pub recipients: Vec<String>,
    /// The RFC 5322 message.
    pub bytes: Vec<u8>,
}

/// A mail whose bytes are ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedMail {
    /// The sender (`Name <address>` or the address).
    pub from: String,
    pub copies: Vec<SealedCopy>,
    /// What Sent keeps.
    pub own: Vec<u8>,
}

/// The file of the sender's own copy beside the entry `id`.
fn own_key(id: &str) -> String {
    format!("{id}.own.eml")
}

/// What Sent keeps of the entry `id` when it is not the mail as it went out.
pub(super) fn own_copy(outbox: &MailStore, id: &str) -> Option<Vec<u8>> {
    outbox.get(&own_key(id)).ok()
}

/// Removes the sender's own copy of the entry `id`, when there is one.
pub(super) fn drop_own_copy(outbox: &MailStore, id: &str) {
    match outbox.delete(&own_key(id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => eprintln!("[azmail] an own copy in the Outbox could not be removed: {e}"),
        _ => {}
    }
}

/// [`super::send_again`] for a mail whose bytes are ready.
pub fn send_sealed(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &SealedMail,
    replaces: Option<&Again>,
    kept: &mut dyn FnMut(),
) -> SendStatus {
    let mut transport = Network { settings };
    send_sealed_with(root, account_id, settings, mail, replaces, kept, now_secs(), &mut transport)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn send_sealed_with(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &SealedMail,
    replaces: Option<&Again>,
    kept: &mut dyn FnMut(),
    now: i64,
    transport: &mut dyn Transport,
) -> SendStatus {
    let failed = |reason: &str| SendStatus::Failed { reason: reason.to_string() };
    let _turn = take_turn(root, account_id);
    let from = micromail::message::address_spec(&mail.from);
    if !from.contains('@') {
        return failed("There is no sender address.");
    }
    let mut entries: Vec<(OutboxEntry, &[u8])> = Vec::new();
    for copy in &mail.copies {
        let mut recipients: Vec<RecipientState> = Vec::new();
        for address in &copy.recipients {
            let address = micromail::message::address_spec(address);
            let known = |r: &RecipientState| r.address.eq_ignore_ascii_case(&address);
            if !address.is_empty() && !recipients.iter().any(known) && !entries.iter().any(|(e, _)| e.recipients.iter().any(known)) {
                recipients.push(RecipientState {
                    address,
                    state: RecipientProgress::Pending,
                    reason: String::new(),
                    code: None,
                    server: String::new(),
                });
            }
        }
        if recipients.is_empty() {
            continue;
        }
        // What the Outbox lists of the mail is what the servers see of it.
        let header = message::index_entry(0, &copy.bytes, &[], Some(now), "");
        let id = outbox_id(now, &header.message_id);
        entries.push((
            OutboxEntry {
                format: OUTBOX_FORMAT.to_string(),
                version: 1,
                id: if entries.is_empty() { id } else { format!("{id}-{}", entries.len()) },
                message_id: header.message_id,
                from: from.clone(),
                subject: header.subject,
                created: now,
                attempts: 0,
                last_attempt: 0,
                next_attempt: now,
                state: OutboxState::Queued,
                recipients,
                reported: false,
                replaces: replaces.filter(|_| entries.is_empty()).cloned(),
            },
            copy.bytes.as_slice(),
        ));
    }
    if entries.is_empty() {
        return failed("There is no recipient.");
    }
    let outbox = MailStore::new(outbox_dir(root, account_id));
    // All copies are in the Outbox before the first one goes: a stop in between loses no recipient.
    for at in 0..entries.len() {
        let written = entries.get(at).map_or(Ok(()), |(entry, bytes)| {
            outbox.put(&format!("{}.eml", entry.id), bytes)?;
            outbox.put(&own_key(&entry.id), &mail.own)?;
            write_entry(&outbox, entry)
        });
        if let Err(e) = written {
            for (entry, _) in entries.iter().take(at + 1) {
                // collapse-ok: nothing was sent; the entry goes first, an orphan file is garbage.
                let _ = outbox.delete(&format!("{}.json", entry.id));
                let _ = outbox.delete(&format!("{}.eml", entry.id));
                drop_own_copy(&outbox, &entry.id);
            }
            return failed(&format!("The outbox cannot be written: {e}"));
        }
    }
    kept();
    let mut worst = SendStatus::Sent { message_id: String::new() };
    for (entry, bytes) in &mut entries {
        let status = match hand_over(root, account_id, entry) {
            Err(e) => first_try_busy(&e),
            Ok(()) => {
                let attempted = attempt(root, account_id, settings, entry, bytes, now, transport);
                let sent = attempted.sent.as_deref().unwrap_or(bytes);
                finish(root, account_id, entry, sent, now, attempted.waiting)
            }
        };
        if rank(&status) >= rank(&worst) {
            worst = status;
        }
    }
    worst
}

/// The status of a mail is the worst one of its copies.
fn rank(status: &SendStatus) -> u8 {
    match status {
        SendStatus::Sent { .. } => 0,
        SendStatus::Queued { .. } => 1,
        SendStatus::Failed { .. } => 2,
        SendStatus::Undelivered(_) => 3,
    }
}

#[cfg(test)]
#[path = "send_sealed_test.rs"]
mod send_sealed_test;
