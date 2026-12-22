//! Header protection: the header fields inside the signed or encrypted part (RFC 9788), and the older
//! form Thunderbird reads and writes (`protected-headers="v1"`).
//!
//! An encrypted message shows `Subject: ...` to the servers. The real subject, and a copy of every
//! other field, is in the encrypted part. What stands outside is written down inside too
//! (`HP-Outer`), so a reader can tell which fields the servers saw.

use crate::{
    error::Error,
    limits::Limits,
    mime::{Entity, Field},
};

/// The subject an encrypted message shows outside.
pub const OUTER_SUBJECT: &str = "...";

/// The fields that stay readable outside an encrypted message: what delivery and threads need. Every
/// other field (the mail program, notes of the app) is inside only.
static OUTSIDE: [&str; 9] = ["from", "sender", "reply-to", "to", "cc", "date", "message-id", "in-reply-to", "references"];

/// The fields a reader takes from inside. `From` is not among them: the sender shown is always the one
/// outside, which the signature is compared with, and another one inside is a warning.
static FROM_INSIDE: [&str; 9] = ["subject", "reply-to", "to", "cc", "bcc", "date", "message-id", "in-reply-to", "references"];

/// What the protected part is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Signed, readable by all: nothing is hidden.
    Clear,
    /// Encrypted for its recipients: the subject is hidden.
    Cipher,
    /// Encrypted for the own key and kept (a draft, a copy): who it is for is hidden as well.
    Kept,
}

/// A message cut into what goes inside and what stays outside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protected {
    /// The part to sign or encrypt.
    pub payload: Vec<u8>,
    /// The header fields outside, each with its line end; none of MIME's.
    pub outside: Vec<u8>,
}

/// Whether the field says how the body is written (it moves with the body).
fn is_structure(name: &str) -> bool {
    name.starts_with("content-") || name == "mime-version"
}

/// Whether `text` can stand in a header field as it is.
#[must_use]
pub fn is_field_text(text: &str) -> bool {
    !text.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0))
}

/// Cuts a finished message (as the app's builder made it) into payload and outside. `inside_only` are
/// more fields for the payload, complete lines (`Autocrypt-Gossip`, a draft's `Bcc`).
///
/// # Errors
///
/// `Malformed` for a message whose header does not read, or for a field in `inside_only` that breaks
/// its line.
pub fn protect(message: &[u8], mode: Mode, inside_only: &[String], limits: &Limits) -> Result<Protected, Error> {
    let entity = Entity::parse(message, limits)?;
    let mut outside = Vec::new();
    let mut copy = |field: &Field<'_>| outside.extend_from_slice(field.raw);
    for field in entity.fields.iter().filter(|f| !is_structure(&f.name) && f.name != "bcc") {
        match (mode, field.name.as_str()) {
            (Mode::Clear, _) => copy(field),
            (Mode::Cipher, name) if OUTSIDE.contains(&name) => copy(field),
            (Mode::Kept, "from" | "date" | "message-id") => copy(field),
            _ => {}
        }
    }
    if mode != Mode::Clear {
        outside.extend_from_slice(format!("Subject: {OUTER_SUBJECT}\r\n").as_bytes());
    }
    let mut payload = Vec::with_capacity(message.len() + outside.len() + 512);
    for field in entity.fields.iter().filter(|f| !is_structure(&f.name) && (mode == Mode::Kept || f.name != "bcc")) {
        payload.extend_from_slice(field.raw);
    }
    for field in inside_only {
        if !is_field_text(field) || !field.contains(": ") {
            return Err(Error::Malformed("field"));
        }
        payload.extend_from_slice(field.as_bytes());
        payload.extend_from_slice(b"\r\n");
    }
    if mode != Mode::Clear {
        for field in Entity::parse(&outside, limits)?.fields {
            payload.extend_from_slice(b"HP-Outer: ");
            payload.extend_from_slice(field.raw);
        }
    }
    let hp = if mode == Mode::Clear { "clear" } else { "cipher" };
    let marks = format!(";\r\n protected-headers=\"v1\"; hp=\"{hp}\"\r\n");
    let mut has_type = false;
    for field in entity.fields.iter().filter(|f| f.name.starts_with("content-")) {
        if field.name == "content-type" {
            has_type = true;
            let bare = field.raw.trim_ascii_end();
            payload.extend_from_slice(bare.strip_suffix(b";").unwrap_or(bare));
            payload.extend_from_slice(marks.as_bytes());
        } else {
            payload.extend_from_slice(field.raw);
        }
    }
    if !has_type {
        payload.extend_from_slice(b"Content-Type: text/plain; charset=us-ascii");
        payload.extend_from_slice(marks.as_bytes());
    }
    payload.extend_from_slice(b"\r\n");
    payload.extend_from_slice(entity.body);
    Ok(Protected { payload, outside })
}

/// Whether the part says that its header fields belong to the message.
#[must_use]
pub fn has_protected_fields(part: &Entity<'_>) -> bool {
    part.content_type().is_ok_and(|ct| ct.param_is("hp", "cipher") || ct.param_is("hp", "clear") || ct.param_is("protected-headers", "v1"))
}

/// The part as a message of its own, for the app's reader: the fields of the message outside, replaced
/// by the protected ones when `inside` says the part has them, then the part's MIME fields and body.
///
/// A field outside whose name programs read differently is left out ([`Field::is_well_named`]): the app's reader could
/// take it for one that says how the signed text is written. `HP-Outer`, `Autocrypt` and `Autocrypt-Gossip` are left out. The subject outside of an encrypted
/// message is never taken for the real one: without a protected subject the outer one stays.
#[must_use]
pub fn as_message(outer: &Entity<'_>, part: &Entity<'_>, inside: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(part.raw.len() + 1024);
    let from_inside = |name: &str| inside && FROM_INSIDE.contains(&name) && part.all(name).next().is_some();
    for field in &outer.fields {
        if field.is_well_named() && !is_structure(&field.name) && !field.name.starts_with("autocrypt") && !from_inside(&field.name) {
            push_field(&mut out, field);
        }
    }
    if inside {
        for field in part.fields.iter().filter(|f| from_inside(&f.name)) {
            push_field(&mut out, field);
        }
    }
    out.extend_from_slice(b"MIME-Version: 1.0\r\n");
    for field in part.fields.iter().filter(|f| f.name.starts_with("content-")) {
        push_field(&mut out, field);
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(part.body);
    out
}

/// The address lines of `outer` that `inside`, the part with the message's own fields, does not have.
#[must_use]
pub fn only_outside(outer: &Entity<'_>, inside: Option<&Entity<'_>>) -> Vec<&'static str> {
    let has = |entity: &Entity<'_>, name: &str| entity.all(name).next().is_some();
    ["reply-to", "to", "cc", "bcc"].into_iter().filter(|name| has(outer, name) && !inside.is_some_and(|part| has(part, name))).collect()
}

/// The field with a line end, which the last field of a cut-off header may lack.
fn push_field(out: &mut Vec<u8>, field: &Field<'_>) {
    out.extend_from_slice(field.raw);
    if !field.raw.ends_with(b"\n") {
        out.extend_from_slice(b"\r\n");
    }
}

/// The subject of an answer to an encrypted message, for the outside: always [`OUTER_SUBJECT`] while the
/// answer is encrypted. An answer that is not encrypted must not carry the real subject outside
/// without a question: the app asks when this says so.
#[must_use]
pub fn subject_would_leak(original_was_protected: bool, answer_is_encrypted: bool) -> bool {
    original_was_protected && !answer_is_encrypted
}

#[cfg(test)]
#[path = "protect_test.rs"]
mod protect_test;
