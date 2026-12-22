//! The sample account with signed and encrypted mail: a test build only (`--sample` with
//! `AZMAIL_SAMPLE_CRYPT=1`), for the scenes `e2e_sample/crypt*.json`.
//!
//! Every key is made at the start of the run; Ada's own is in the run's keyring. The Inbox then holds one message
//! for each thing the bar can say, and one that tries to send an opened text away.

use azmail_crypt::{
    armor::{self, Kind},
    autocrypt,
    engine::{Engine, NewKey},
    keybook::Source,
    write::Writer,
    Cert, Error, Limits, OsRng, SecretKey,
};

use crate::{
    account,
    crypt::{self, Desk, KeyWork, ENGINE},
    sample::{self, SAMPLE_EMAIL},
    store::{self, MailStore},
    vouch::Vouch,
};

/// The variable that asks for it.
#[cfg(feature = "test-hooks")]
const VAR: &str = "AZMAIL_SAMPLE_CRYPT";

/// What the person of the message is called.
const BEN: &str = "Ben Okafor <ben@example.org>";
const CLEO: &str = "Cleo Winter <cleo@example.org>";
const DORA: &str = "Dora Lind <dora@example.net>";

/// Fills the sample account, when the run asks for it, and shows it.
#[cfg(feature = "test-hooks")]
pub(crate) fn fill(s: &mut crate::MailApp) {
    let Some(at) = s.accounts.iter().position(|account| account.id == SAMPLE_EMAIL).filter(|_| std::env::var(VAR).is_ok_and(|v| v == "1")) else {
        return;
    };
    match install(&crate::ui_crypt::desk(s, SAMPLE_EMAIL), crate::now_unix()) {
        Ok(()) => s.show_account(at),
        Err(e) => eprintln!("[azmail] no signed and encrypted sample mail: {e}"),
    }
}

struct Nobody;

impl azmail_crypt::wkd::Fetch for Nobody {
    fn get(&mut self, _: &azmail_crypt::wkd::Url, _: usize) -> azmail_crypt::wkd::Answer {
        azmail_crypt::wkd::Answer::Failed
    }
}

fn mail(from: &str, subject: &str, now: i64, minutes: i64, text: &str) -> Vec<u8> {
    let date = chrono::DateTime::from_timestamp(now - minutes * 60, 0).unwrap_or_default().to_rfc2822();
    format!(
        "From: {from}\r\nTo: Ada Lovelace <{SAMPLE_EMAIL}>\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <crypt-{minutes}@example.org>\r\n\
         MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n",
        text.replace('\n', "\r\n")
    )
    .into_bytes()
}

/// Puts the keys and the messages into the sample account.
pub(crate) fn install(desk: &Desk, now: i64) -> Result<(), Error> {
    let limits = Limits::default();
    let made = now - 90 * 24 * 3600;
    let key = |user_id: &str| ENGINE.create(&NewKey { user_id: user_id.into(), created: made, expires: None }, &mut OsRng);
    let (ben, cleo, new_cleo, dora) = (key(BEN)?, key(CLEO)?, key(CLEO)?, key(DORA)?);
    let (done, known) = crypt::work(desk, SAMPLE_EMAIL, &KeyWork::Create { user_id: format!("Ada Lovelace <{SAMPLE_EMAIL}>") }, made, &mut Nobody);
    done?;
    let ada = known.own.first().ok_or(Error::KeyMissing)?.cert.clone();
    desk.change(|book| book.offer("cleo@example.org", &cleo.cert, Source::Import, made, &ENGINE, &limits))?;
    let field = |key: &SecretKey, address: Option<&str>| -> Result<Option<String>, Error> {
        address.map(|address| autocrypt::field(address, &ENGINE.only_address(&key.cert, address, &limits)?, true, &limits)).transpose()
    };
    let signed = |key: &SecretKey, address: Option<&str>, message: &[u8]| {
        Writer { engine: &ENGINE, signer: Some(key), autocrypt: field(key, address)?, gossip: Vec::new(), now: now - 60, limits: &limits }
            .signed(message, &mut OsRng)
    };
    let sealed =
        |key: &SecretKey, address: Option<&str>, to: &Cert, message: &[u8]| {
            Writer { engine: &ENGINE, signer: Some(key), autocrypt: field(key, address)?, gossip: Vec::new(), now: now - 60, limits: &limits }
                .encrypted(message, &[to, &key.cert], &mut OsRng)
        };
    let ben_mail = |subject: &str, minutes: i64, text: &str| mail(BEN, subject, now, minutes, text);
    let changed =
        signed(&ben, Some("ben@example.org"), &ben_mail("Rent for October", 30, "Hi Ada,\n\nplease send the rent to the usual account.\n\nBen"))?;
    let changed = String::from_utf8_lossy(&changed).replace("the usual account", "the new account").into_bytes();
    // A stolen encrypted text between the two halves of a picture's address (EFAIL).
    let stolen = ENGINE.seal(b"Content-Type: text/plain\r\n\r\nThe code of the safe is 4711.\r\n", &[&ada], None, now, &mut OsRng)?;
    let head = mail("Mallory <mallory@example.com>", "Your invoice", now, 50, "");
    let head = String::from_utf8_lossy(&head).split("Content-Type:").next().unwrap_or_default().to_string();
    let attack = format!(
        "{head}Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n--m\r\nContent-Type: text/html\r\n\r\n<p>Your invoice</p><img src=\"https://tracker.example.com/?\r\n\
         --m\r\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"e\"\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n\
         --e\r\nContent-Type: application/octet-stream\r\n\r\n{}\r\n--e--\r\n--m\r\nContent-Type: text/html\r\n\r\n\"><p>Thank you</p>\r\n--m--\r\n",
        armor::write(Kind::Message, &stolen)
    )
    .into_bytes();
    let messages = [
        sealed(
            &ben,
            Some("ben@example.org"),
            &ada,
            &ben_mail("The lab results", 10, "Hi Ada,\n\nthe results are good. Nobody else knows yet.\n\nBen"),
        )?,
        signed(&ben, Some("ben@example.org"), &ben_mail("Dinner on Friday", 20, "Hi Ada,\n\nis eight o'clock fine?\n\nBen"))?,
        changed,
        signed(&dora, None, &mail(DORA, "Minutes of the meeting", now, 35, "Hello,\n\nthe minutes are in the shared folder.\n\nDora"))?,
        signed(&new_cleo, Some("cleo@example.org"), &mail(CLEO, "A new phone", now, 40, "Hi,\n\nI have a new phone.\n\nCleo"))?,
        sealed(&ben, Some("ben@example.org"), &cleo.cert, &ben_mail("For Cleo only", 45, "Not for you."))?,
        attack,
        // Programs read two senders in this one, and the next is one whose domain says that it is false.
        [&b"Fr om: The Boss <boss@bank.example.com>\r\n"[..], &mail("News <news@shop.example.com>", "Pay today", now, 55, "Please pay today.")].concat(),
        mail("The Bank <service@bank.example.com>", "Your account", now, 60, "Your account is closed. Sign in now."),
    ];
    let store = MailStore::new(account::mail_root(&desk.root, &sample::sample_account()));
    let filed: Vec<sample::Filed<'_>> = messages.iter().map(|bytes| (bytes.as_slice(), &sample::NO_FLAGS[..])).collect();
    sample::file_folder(&store, "inbox", "INBOX", "Inbox", &filed)?;
    // What the look at the senders' domains found as these mails arrived.
    let key = store::index_key("inbox");
    let mut lines = store::index_from_jsonl(&String::from_utf8_lossy(&store.get(&key)?));
    for line in &mut lines {
        line.vouch = match line.subject.as_str() {
            "Dinner on Friday" => Some(Vouch::Sent(String::from("example.org"))),
            "Your account" => Some(Vouch::Denied(String::from("bank.example.com"))),
            _ => None,
        };
    }
    Ok(store.put(&key, store::index_to_jsonl(&lines).as_bytes())?)
}

#[cfg(test)]
#[path = "sample_crypt_test.rs"]
mod sample_crypt_test;
