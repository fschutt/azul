//! The measured set (`testdata/fraud_mails.json`): how many frauds the rules find, and that no honest mail is warned about.

use base64::Engine;
use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
struct Set {
    mails: Vec<Made>,
}

#[derive(Deserialize)]
pub(super) struct Made {
    pub id: String,
    pub lang: String,
    pub fraud: u32,
    want: String,
    name: String,
    from: String,
    #[serde(default)]
    reply_to: String,
    subject: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    html: String,
    links: Vec<(String, String)>,
    #[serde(default)]
    files: Vec<(String, String)>,
    #[serde(default)]
    pub codes: Vec<String>,
    #[serde(default)]
    headers: Vec<(String, String)>,
}

fn word(text: &str) -> String {
    format!(
        "=?utf-8?B?{}?=",
        base64::engine::general_purpose::STANDARD.encode(text)
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Made {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = format!(
            "From: {} <{}>\r\nTo: me@musterbau.example\r\nSubject: {}\r\n",
            word(&self.name),
            self.from,
            word(&self.subject)
        );
        if !self.reply_to.is_empty() {
            out.push_str(&format!("Reply-To: <{}>\r\n", self.reply_to));
        }
        for (name, value) in &self.headers {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
        out.push_str(
            "MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"cut\"\r\n\r\n--cut\r\n",
        );
        if self.links.is_empty() && self.html.is_empty() {
            out.push_str(&format!(
                "Content-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n",
                self.text
            ));
        } else {
            let body = if self.html.is_empty() {
                format!("<p>{}</p>", escaped(&self.text))
            } else {
                self.html.clone()
            };
            out.push_str(&format!(
                "Content-Type: text/html; charset=utf-8\r\n\r\n<html><body>{body}"
            ));
            for (text, href) in &self.links {
                out.push_str(&format!(
                    "<p><a href=\"{}\">{}</a></p>",
                    escaped(href),
                    escaped(text)
                ));
            }
            out.push_str("</body></html>\r\n");
        }
        for (name, contents) in &self.files {
            // the letters of the set stand for bytes
            let bytes: Vec<u8> = contents
                .chars()
                .map(|c| u8::try_from(u32::from(c)).unwrap())
                .collect();
            out.push_str(&format!(
                "--cut\r\nContent-Type: application/octet-stream; name=\"{name}\"\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            ));
        }
        out.push_str("--cut--\r\n");
        out.into_bytes()
    }
}

pub(super) fn set() -> Vec<Made> {
    serde_json::from_str::<Set>(include_str!("../../testdata/fraud_mails.json"))
        .unwrap()
        .mails
}

/// The person the set is written for.
pub(super) fn person() -> Surroundings {
    let mut around = Surroundings::new();
    around.add_own("me@musterbau.example");
    around.add_person("Anna Beispiel", "anna@hoffmann.example");
    around.add_person("Dr. Bernd Muster", "b.muster@kanzlei-beispiel.example");
    around
}

#[test]
fn every_fraud_is_seen_as_it_should_and_no_honest_mail_is_warned_about() {
    let around = person();
    let mut wrong = Vec::new();
    let mut asking = Vec::new();
    let (mut found, mut warned, mut frauds, mut honest, mut links, mut asked) = (0, 0, 0, 0, 0, 0);
    let mut accused = Vec::new();
    for mail in set() {
        let look = look(&mail.bytes(), &around, &mail.codes);
        let is_right = match mail.want.as_str() {
            "strip" => look.warning.is_some(),
            "points" => look.warning.is_none() && look.points >= SUSPICIOUS,
            "seen" => !look.is_suspicious() && !look.signs.is_empty(),
            "none" => !look.is_suspicious() && look.signs.is_empty(),
            other => panic!("{other}"),
        };
        if !is_right {
            wrong.push(format!(
                "{}: wanted {}, got {:?} {:?} {}",
                mail.id, mail.want, look.warning, look.signs, look.points
            ));
        }
        if mail.fraud > 0 {
            frauds += 1;
            found += usize::from(look.is_suspicious());
            warned += usize::from(look.warning.is_some());
        } else {
            honest += 1;
            assert!(
                look.warning.is_none(),
                "a bar over an honest mail: {}",
                mail.id
            );
            if look.is_suspicious() {
                accused.push(mail.id.clone());
            }
            for (text, href) in &mail.links {
                links += 1;
                let asks = usize::from(question(text, href, &look, &around) != Question::No);
                asked += asks;
                if asks > 0 {
                    asking.push(mail.id.clone());
                }
            }
        }
    }
    for lang in ["de", "en"] {
        let of: Vec<Made> = set()
            .into_iter()
            .filter(|m| m.fraud > 0 && m.lang == lang)
            .collect();
        let found = of
            .iter()
            .filter(|m| super::look(&m.bytes(), &around, &m.codes).is_suspicious())
            .count();
        println!("{lang}: {found} of {}", of.len());
    }
    println!("rules alone: {found} of {frauds} frauds suspicious, {warned} with a warning; {honest} honest mails, {} of them suspicious, {asked} of their {links} links ask", accused.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
    // the set is made of mails that are hard on purpose: here every honest link that asks has a name
    assert_eq!(
        asking,
        ["h-sales-tool", "h-rev-hr-ready"],
        "a counter of a sales program under an address that shows a company; a stranger's mail in the name of the firm"
    );
    assert_eq!(
        accused,
        ["h-rev-hr-ready"],
        "nothing tells it from the fraud but that it is true"
    );
}
