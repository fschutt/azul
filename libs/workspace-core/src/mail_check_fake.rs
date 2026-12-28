//! A mail server that answers the scripts of [`crate::mail_check`] without a server: for the tests and the pictures of the window.

use crate::mail_check::{Names, Signature};

/// What does not work on the stand-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sick {
    #[default]
    Nothing,
    /// The certificate is not the right one.
    Certificate,
    /// The second test mailbox cannot sign in.
    SignIn,
    /// Nobody answers on the ports for mail programs.
    Closed,
    /// A stranger may send.
    Stranger,
    /// No mail arrives.
    Arrival,
}

/// The answer to a script of the check; `None` when `script` is none of them.
#[must_use]
pub fn answer(script: &str, sick: Sick) -> Option<String> {
    let tag = script.lines().next()?.strip_prefix("# azlin-mail-check:")?;
    Some(match tag {
        "begin" => "AZ-SECRET=0123456789abcdef0123456789abcdef\nAZ-STATE=changed\n".to_string(),
        "end" => "AZ-LEFT=0\n".to_string(),
        _ => ask(script, sick),
    })
}

fn ask(script: &str, sick: Sick) -> String {
    let count = script.lines().filter(|line| line.starts_with("one ")).count();
    let nonce = script.lines().find_map(|line| line.strip_prefix("LEFT='")).and_then(|waits| waits.split(' ').next_back()).and_then(|last| last.rsplit(':').next()).and_then(|last| last.strip_suffix("xin'")).unwrap_or("");
    let mut text = String::new();
    for n in 0..count {
        let code = match sick {
            Sick::Certificate => 60,
            Sick::Closed => 7,
            Sick::SignIn if n == 1 => 67,
            Sick::SignIn | Sick::Nothing | Sick::Stranger | Sick::Arrival => 0,
        };
        text.push_str(&format!("AZ-IMAP={n} {code}\nAZ-SMTP={n} {code}\n"));
        if count > 1 {
            text.push_str(&format!("AZ-SENT={n} {code}\n"));
            let read = match sick {
                Sick::Certificate | Sick::Closed | Sick::Arrival => false,
                // the mail of the first mailbox goes to the second one, which cannot read it
                Sick::SignIn => n != 0 && n != 1,
                Sick::Nothing | Sick::Stranger => true,
            };
            if read {
                text.push_str(&format!("AZ-GOT={n} {nonce}x{n}x 1\n"));
                if n == 0 {
                    text.push_str("AZ-RAW=RnJvbTogYQ0KDQp4DQo=\n");
                }
            }
        }
    }
    let up = !matches!(sick, Sick::Certificate | Sick::Closed);
    if count > 0 {
        let code = if up { 207 } else { 0 };
        text.push_str(&format!("AZ-DAV=cal {code:03}\nAZ-DAV=card {code:03}\nAZ-IN=0\n"));
        if up && sick != Sick::Arrival {
            text.push_str(&format!("AZ-GOT=in {nonce}xin 2\n"));
        }
    }
    text.push_str(if sick == Sick::Stranger { "AZ-STRANGER=250\n" } else { "AZ-STRANGER=550\n" });
    text.push_str("AZ-ASKED=1\n");
    text
}

/// A DNS that has every record of a domain, and signatures that are good.
#[derive(Clone, Copy, Debug, Default)]
pub struct GoodNames;

impl Names for GoodNames {
    fn signature(&self, _bytes: &[u8], _domain: &str) -> Signature {
        Signature::Good
    }

    fn txt(&self, name: &str) -> Option<Vec<String>> {
        Some(vec![if name.starts_with("_dmarc.") { "v=DMARC1; p=quarantine".to_string() } else { "v=spf1 mx -all".to_string() }])
    }
}
