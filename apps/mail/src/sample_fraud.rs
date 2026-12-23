//! The sample account with mail that is a fraud, and honest mail that looks alike: a test build only (`--sample` with
//! `AZMAIL_SAMPLE_FRAUD=1`), for the scenes `e2e_sample/fraud*.json`. Made-up mail: reserved names, or a listed company's name in a
//! broken form.

use crate::{
    account, fraud_run,
    sample::{self, SAMPLE_EMAIL},
    store::MailStore,
};

/// The variable that asks for it.
#[cfg(feature = "test-hooks")]
const VAR: &str = "AZMAIL_SAMPLE_FRAUD";

/// Fills the sample account, when the run asks for it, and shows it.
#[cfg(feature = "test-hooks")]
pub(crate) fn fill(s: &mut crate::MailApp) {
    let Some(at) = s.accounts.iter().position(|account| account.id == SAMPLE_EMAIL).filter(|_| std::env::var(VAR).is_ok_and(|v| v == "1")) else {
        return;
    };
    match install(&s.root, crate::now_unix()) {
        Ok(()) => s.show_account(at),
        Err(e) => eprintln!("[azmail] no sample mail about frauds: {e}"),
    }
}

fn mail(from: &str, subject: &str, now: i64, minutes: i64, body: &str) -> Vec<u8> {
    let date = chrono::DateTime::from_timestamp(now - minutes * 60, 0).unwrap_or_default().to_rfc2822();
    format!(
        "From: {from}\r\nTo: Ada Lovelace <{SAMPLE_EMAIL}>\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <fraud-{minutes}@example.org>\r\n\
         MIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body>{body}</body></html>\r\n"
    )
    .into_bytes()
}

/// Puts the messages into the sample account.
pub(crate) fn install(root: &crate::store::DriveFolder, now: i64) -> std::io::Result<()> {
    let bill = mail("Dora Lind <dora@example.net>", "Bill for September", now, 40, "<p>Hello Ada,</p><p>please pay to our new account: DE89 3704 0044 0532 0130 00.</p><p>Dora</p>");
    let attached = String::from_utf8_lossy(&mail("Scan <scan@mailer.example>", "Your scan", now, 50, "")).split("Content-Type:").next().unwrap_or_default().to_string()
        + "Content-Type: multipart/mixed; boundary=\"cut\"\r\n\r\n--cut\r\nContent-Type: text/plain\r\n\r\nYour scan is attached.\r\n--cut\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"Scan.pdf.exe\"\r\n\r\nx\r\n--cut--\r\n";
    let messages = [
        mail("PayPal Service <service@mailer.example>", "Your account", now, 10, "<p>Example: please verify your account within 24 hours.</p><p><a href=\"https://account.mailer.example/verify?id=1\">Verify now</a></p>"),
        mail("Service <service@paypa1.test>", "Receipt", now, 20, "<p>Example: here is your receipt.</p>"),
        mail("Office <office@mailer.example>", "New folder", now, 30, "<p>Example: see <a href=\"https://files.mailer.example/a\">https://www.example.org/plan</a> for the plan.</p>"),
        bill.clone(),
        attached.into_bytes(),
        mail("Garden News <news@garden.example>", "Spring", now, 60, "<h2>Spring</h2><p>Example: what to plant in March.</p><p><a href=\"https://t.sender.example/1\">Read more</a> &#8226; <a href=\"https://garden.example/roses\">Roses</a></p>"),
    ];
    let store = MailStore::new(account::mail_root(root, &sample::sample_account()));
    let filed: Vec<sample::Filed<'_>> = messages.iter().map(|bytes| (bytes.as_slice(), &sample::NO_FLAGS[..])).collect();
    sample::file_folder(&store, "inbox", "INBOX", "Inbox", &filed)?;
    // what the pass behind a Send/Receive writes about the bill: the sender used another account before
    fraud_run::mark_for_sample(root, SAMPLE_EMAIL, &store, &bill).map_err(std::io::Error::other)
}
