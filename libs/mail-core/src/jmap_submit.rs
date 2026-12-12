//! Sending a message through a JMAP account's own server (RFC 8621 §7): the mail of a JMAP account that names no
//! SMTP server leaves this way. The message is uploaded, filed as a draft, submitted with the envelope the
//! outbox knows (Bcc included), and moved to Sent by the server when it went.
//!
//! The HTTP client is the program's ([`JmapLink`]): AzMail hands in the one it uses everywhere, the Azlin
//! Bridge has none (a JMAP account's mail waits there for an SMTP server in the account's settings).

use std::sync::Arc;

use azul_storage::Transport;
use micromail::{RecipientOutcome, RecipientStatus, Reply};

use crate::{
    account::{Account, AuthKind, Protocol, Secret, Security},
    jmap::{well_known_url, Credentials, Jmap, JmapError},
    submit::SubmitFailure,
};

/// The HTTP client a program sends JMAP mail with.
#[derive(Clone)]
pub struct JmapLink(pub Arc<dyn Transport>);

impl std::fmt::Debug for JmapLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JmapLink")
    }
}

impl PartialEq for JmapLink {
    fn eq(&self, other: &JmapLink) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for JmapLink {}

/// Whether the account sends by JMAP: a JMAP account that names no outgoing (SMTP) server.
pub fn sends_by_jmap(account: &Account) -> bool {
    matches!(account.protocol, Protocol::Jmap { .. }) && account.smtp.host.trim().is_empty()
}

/// Hands `message` to the account's JMAP server for `recipients`, from the envelope sender `from`.
///
/// # Errors
///
/// [`SubmitFailure::Waits`] when the mail waits for the user (no secret yet, a refused sign-in, a server that
/// does not send); [`SubmitFailure::Unreachable`] when the server could not be reached or is busy. A refusal of
/// the message itself is no failure but every recipient's outcome.
pub fn submit(
    account: &Account,
    link: Option<&JmapLink>,
    secret: Option<&Secret>,
    from: &str,
    recipients: &[String],
    message: &[u8],
) -> Result<Vec<RecipientOutcome>, SubmitFailure> {
    let Some(link) = link else {
        return Err(SubmitFailure::Waits(String::from(
            "this program cannot send by JMAP: enter an outgoing (SMTP) server under Account Settings",
        )));
    };
    let host = account.imap.host.trim();
    let Some(secret) = secret.filter(|s| !s.is_empty()) else {
        return Err(SubmitFailure::Waits(format!(
            "waiting for the password to sign in to {host} (the system keyring's entry {} is read at the next \
             Send / Receive)",
            crate::account::keyring_key(&account.id)
        )));
    };
    let url = match &account.protocol {
        Protocol::Jmap { session_url } if !session_url.trim().is_empty() => session_url.trim().to_string(),
        _ => well_known_url(host, account.imap.port, account.security != Security::Plain),
    };
    let credentials = match account.auth {
        AuthKind::Xoauth2 => Credentials::bearer(Secret::new(crate::oauth::access_token(secret.expose()))),
        AuthKind::Password => Credentials::basic(
            if account.username.trim().is_empty() { &account.email } else { &account.username },
            secret.clone(),
        ),
    };
    let waits = |why: JmapError| match why {
        JmapError::Http(why) => SubmitFailure::Unreachable(format!("{host}: {why}")),
        other => SubmitFailure::Waits(format!("{host}: {other}")),
    };
    let jmap = Jmap::connect(link.0.clone(), &url, &credentials).map_err(waits)?;
    let sender = micromail::message::address_spec(from);
    let identities = jmap.identities().map_err(waits)?;
    let identity = identities
        .iter()
        .find(|i| i.email.eq_ignore_ascii_case(&sender))
        .or_else(|| identities.first())
        .ok_or_else(|| SubmitFailure::Waits(format!("{host} has no sender identity for {sender}")))?;
    let (boxes, _) = jmap.mailboxes().map_err(waits)?;
    let with_role = |role: &str| boxes.iter().find(|m| m.role.as_deref() == Some(role)).map(|m| m.id.clone());
    let drafts = with_role("drafts")
        .or_else(|| with_role("inbox"))
        .ok_or_else(|| SubmitFailure::Waits(format!("{host} has no Drafts mailbox to file the message in")))?;
    let everyone = |status: RecipientStatus| {
        recipients
            .iter()
            .map(|address| RecipientOutcome {
                address: address.clone(),
                status: status.clone(),
            })
            .collect::<Vec<_>>()
    };
    match jmap.send_message(message, &identity.id, &sender, recipients, &drafts, with_role("sent").as_deref()) {
        Ok(_) => Ok(everyone(RecipientStatus::Accepted {
            server: host.to_string(),
        })),
        Err(JmapError::Http(why)) => Err(SubmitFailure::Unreachable(format!("{host}: {why}"))),
        Err(JmapError::Auth(why)) => Err(SubmitFailure::Waits(format!("{host} refused the sign-in: {why}"))),
        Err(JmapError::Method { kind, description })
            if matches!(kind.as_str(), "serverUnavailable" | "serverFail" | "rateLimit" | "overQuota") =>
        {
            Err(SubmitFailure::Unreachable(format!("{host}: {kind} {description}")))
        }
        Err(JmapError::Status(code, why)) if code >= 500 => {
            Err(SubmitFailure::Unreachable(format!("{host} answered HTTP {code} {why}")))
        }
        // The server read the message and said no: for good.
        Err(refusal) => Ok(everyone(RecipientStatus::Rejected {
            reply: Reply::local(554, "5.7.1", &refusal.to_string()),
            server: host.to_string(),
        })),
    }
}
