//! The two questions of [`crate::mail_check`] that need DNS, asked with the code that checks the mail AzMail receives
//! (`azmail_core::vouch`): is a mail signed by its domain, and what do the records of the domain say?

use std::sync::Mutex;

use azmail_core::vouch::{check, Dns, NoAnswer, Txt, Vouch};

use crate::mail_check::{KeptRecords, Names, Signature};

/// The selectors of the signatures of `domain` in the head of the mail.
fn selectors(bytes: &[u8], domain: &str) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let head = text.split("\r\n\r\n").next().unwrap_or("").replace("\r\n\t", " ").replace("\r\n ", " ");
    let tag = |line: &str, name: &str| line.split(';').filter_map(|part| part.trim().split_once('=')).find(|(key, _)| key.trim() == name).map(|(_, value)| value.trim().to_string());
    head.lines()
        .filter_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("dkim-signature")).map(|(_, rest)| rest))
        .filter(|rest| tag(rest, "d").is_some_and(|d| d.eq_ignore_ascii_case(domain)))
        .filter_map(|rest| tag(rest, "s"))
        .collect()
}

/// The signature of `domain` over the mail, with the keys `dns` has. A mail without one is bad; a domain without a key in DNS is not
/// known: it is still being set up.
pub fn signature(bytes: &[u8], domain: &str, now: i64, dns: &mut dyn Txt) -> Signature {
    let selectors = selectors(bytes, domain);
    if selectors.is_empty() {
        return Signature::Bad;
    }
    let published = selectors.iter().any(|selector| dns.txt(&format!("{selector}._domainkey.{domain}")).is_ok_and(|records| !records.is_empty()));
    if !published {
        return Signature::Unknown;
    }
    match check(bytes, true, "", now, dns) {
        Vouch::Sent(_) => Signature::Good,
        Vouch::Denied(_) | Vouch::Nothing => Signature::Bad,
    }
}

/// The DNS of this computer. An answer is not kept: a check after an update asks again.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemNames;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()).unwrap_or(0)
}

impl Names for SystemNames {
    fn signature(&self, bytes: &[u8], domain: &str) -> Signature {
        signature(bytes, domain, now(), &mut Dns::new(None))
    }

    fn txt(&self, name: &str) -> Option<Vec<String>> {
        Dns::new(None).txt(name).ok()
    }
}

struct Kept<'a>(&'a KeptRecords);

impl Txt for Kept<'_> {
    fn txt(&mut self, name: &str) -> Result<Vec<String>, NoAnswer> {
        Ok(self.0.get(name).cloned().unwrap_or_default())
    }
}

/// The signature of `domain` over the mail, with records that were asked earlier. A domain whose key is not among them is [`Signature::Unknown`].
#[must_use]
pub fn signed_with(bytes: &[u8], domain: &str, records: &KeptRecords) -> Signature {
    signature(bytes, domain, now(), &mut Kept(records))
}

/// Records that are handed in: the keys of a server that no DNS knows (a test bed).
pub struct GivenNames<T>(pub Mutex<T>);

impl<T: Txt + Send> Names for GivenNames<T> {
    fn signature(&self, bytes: &[u8], domain: &str) -> Signature {
        self.0.lock().map_or(Signature::Unknown, |mut dns| signature(bytes, domain, now(), &mut *dns))
    }

    fn txt(&self, name: &str) -> Option<Vec<String>> {
        self.0.lock().ok()?.txt(name).ok()
    }
}
