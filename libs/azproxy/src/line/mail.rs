//! `mail()` of the browser: a page gives a subject, a text and one of the receivers that the site named, and the server writes the mail.
//!
//! This must not become a way to send mail to strangers, so:
//! - A receiver is an address of `azproxy.json`, or the visitor's own address, which comes from the token and not from the page.
//! - The sender, the date, the id and every other header are ours ([`crate::visitor::letter`]). There are no attachments and no copies.
//! - It is counted for the visitor, the address, the site and the receiver.
//!
//! What a mail says is the visitor's: the receivers of the file get what any contact form would send them.

use serde_json::Value;

use crate::{
    relay::VisitorClaims,
    sqlgate::normalize::Value as Claim,
    visitor::letter::{is_address, Letter},
};

use super::{
    mux::Refusal,
    plan::{Mail, MailTo},
};

/// The most bytes of the JSON of one mail.
pub const MOST_MAIL: usize = 256 * 1024;
const MOST_SUBJECT: usize = 500;
/// The receivers of one mail.
const MOST_TO: usize = 5;

/// The visitor's own address, when the token has one.
fn own_address(visitor: &VisitorClaims) -> Option<String> {
    let Some(Claim::Bytes(bytes)) = visitor.claims.get("user.email").filter(|_| visitor.signed_in) else { return None };
    std::str::from_utf8(bytes).ok().map(str::to_ascii_lowercase).filter(|address| is_address(address))
}

fn bad(message: &str) -> Refusal {
    Refusal::new("AZ_BAD_REQUEST", message)
}

/// Reads what the page sent and puts the receivers in.
///
/// # Errors
///
/// `AZ_BAD_REQUEST` for a text that is no mail, `AZ_DENIED` for a receiver that the site did not name, whatever the reason.
pub fn read(input: &[u8], rules: &Mail, visitor: &VisitorClaims) -> Result<Letter, Refusal> {
    let value: Value = serde_json::from_slice(input).map_err(|_| bad("the mail is not JSON"))?;
    let fields = value.as_object().ok_or_else(|| bad("the mail is a JSON object"))?;
    if let Some(name) = fields.keys().find(|name| !["to", "subject", "text", "html", "reply_to"].contains(&name.as_str())) {
        return Err(bad(&format!("a mail has to, subject, text, html and reply_to, and no {}", azlin_sdt::text::plain_words(name, 40))));
    }
    let text = |name: &str| match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(bad(&format!("{name} is a text"))),
    };
    let wanted: Vec<&str> = match fields.get("to") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(all)) => all.iter().map(|one| one.as_str().ok_or_else(|| bad("to is a list of texts"))).collect::<Result<_, _>>()?,
        _ => return Err(bad("the mail needs to")),
    };
    if wanted.is_empty() || wanted.len() > MOST_TO {
        return Err(bad("a mail has 1 to 5 receivers"));
    }
    let own = own_address(visitor);
    let mut to: Vec<String> = Vec::new();
    for one in wanted {
        let one = one.trim().to_ascii_lowercase();
        // An address of the file goes out as the file has it. One that the page wrote is compared and used for nothing else.
        let found = rules.to.iter().find_map(|allowed| match allowed {
            MailTo::Address(address) if *address == one => Some(address.clone()),
            MailTo::Visitor => own.clone().filter(|own| one == "self" || one == *own),
            MailTo::Address(_) => None,
        });
        let found = found.ok_or_else(|| Refusal::new("AZ_DENIED", "this site sends no mail to this receiver"))?;
        if !to.contains(&found) {
            to.push(found);
        }
    }
    let (subject, plain, html) = (text("subject")?.unwrap_or_default(), text("text")?, text("html")?);
    if subject.len() > MOST_SUBJECT {
        return Err(bad("the subject is longer than 500 bytes"));
    }
    if plain.is_none() && html.is_none() {
        return Err(bad("the mail needs text or html"));
    }
    let reply_to = match text("reply_to")?.map(|address| address.trim().to_string()).filter(|address| !address.is_empty()) {
        Some(address) if !is_address(&address) => return Err(bad("reply_to is no plain address")),
        given => given.or(own),
    };
    Ok(Letter { to, subject, text: plain, html, reply_to })
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod tests;
