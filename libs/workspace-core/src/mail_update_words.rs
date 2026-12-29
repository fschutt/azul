//! The English sentences of the mail server's update, for a log and for the command line on a server, where no window is there to look them up.
//!
//! The window has them in the language of the person (`apps/workspace/resources`), and the English ones are the same text: a test compares them.

use azlin_update_flow::said::Said;

use crate::words::Words;

/// The key and the sentence, in the order of the keys. A value stands in it as `{ $name }`, as in the resources of the window.
static ENGLISH: [(&str, &str); 83] = [
    ("azworkspace-dns-name-invalid", "“{ $name }” is not a valid name. Allowed are letters, digits, hyphens and dots."),
    ("azworkspace-install-archive", "The downloaded file did not hold the mail server."),
    ("azworkspace-install-checksum", "The file { $file } does not match its checksum. It was not used."),
    ("azworkspace-install-cpu", "This server has a { $cpu } processor. The mail server runs on x86_64 and aarch64."),
    ("azworkspace-install-download", "The file { $file } could not be downloaded. Try again later."),
    ("azworkspace-install-failed", "The step “{ $step }” failed (code { $code }). { $detail }"),
    ("azworkspace-install-not-checked", "Azlin has not checked version { $version } yet and does not install it."),
    ("azworkspace-install-other-release", "The files of version { $version } on the server were changed. Azlin did not overwrite them."),
    ("azworkspace-install-program-newer", "azdrive { $version } on the server is newer than the version in AzWorkspace. Update AzWorkspace first."),
    ("azworkspace-install-recovery", "The mail server did not start in setup mode. Check the server's log."),
    ("azworkspace-install-script-unsafe", "A name or address has characters that cannot be sent to the server."),
    ("azworkspace-install-tools-missing", "These programs are missing on the server, and could not be installed: { $tools }."),
    ("azworkspace-install-version", "{ $version } is not a version number such as v1.3.2."),
    ("azworkspace-limit-name", "The name was cut to { $max } characters."),
    ("azworkspace-machine-ended", "A command on the server ended early: { $how }"),
    ("azworkspace-machine-late", "A step took longer than { $seconds } seconds and was stopped."),
    ("azworkspace-machine-no-shell", "The server cannot run commands: { $detail }"),
    ("azworkspace-mail-no-domain", "The server does not know the domain { $domain }."),
    ("azworkspace-mailcheck-cert-bad", "The certificate of { $host } is not valid."),
    ("azworkspace-mailcheck-cert-ok", "The certificate of { $host } is valid."),
    ("azworkspace-mailcheck-cert-unknown", "Certificate not tested: { $host } was not reached."),
    ("azworkspace-mailcheck-dav-bad", "{ $what } does not answer (code { $code })."),
    ("azworkspace-mailcheck-dav-ok", "{ $what } works."),
    ("azworkspace-mailcheck-incoming-bad", "Mail from other servers does not arrive."),
    ("azworkspace-mailcheck-incoming-ok", "Mail from other servers is accepted and delivered."),
    ("azworkspace-mailcheck-mail-late", "Mail from { $from } to { $to } did not arrive."),
    ("azworkspace-mailcheck-mail-not-sent", "{ $from } cannot send mail."),
    ("azworkspace-mailcheck-mail-ok", "Mail from { $from } to { $to } arrived."),
    ("azworkspace-mailcheck-no-answer", "The mail test did not finish."),
    ("azworkspace-mailcheck-no-tester", "The server did not make the test mailbox."),
    ("azworkspace-mailcheck-others", "Not tested: { $count } other mailboxes."),
    ("azworkspace-mailcheck-outside", "Not tested: a mail from the internet."),
    ("azworkspace-mailcheck-port-25", "Port { $port } not tested: this network lets nobody out to it."),
    ("azworkspace-mailcheck-port-bad", "Port { $port } does not answer from here."),
    ("azworkspace-mailcheck-port-ok", "Port { $port } answers from here."),
    ("azworkspace-mailcheck-record-changed", "The { $what } record changed during the update."),
    ("azworkspace-mailcheck-record-none", "{ $domain } has no { $what } record."),
    ("azworkspace-mailcheck-record-ok", "{ $what } record of { $domain } found."),
    ("azworkspace-mailcheck-record-unknown", "{ $what } record not tested: DNS does not answer."),
    ("azworkspace-mailcheck-sign-certificate", "{ $address } cannot sign in ({ $way }): the certificate is not valid."),
    ("azworkspace-mailcheck-sign-closed", "{ $address } cannot sign in ({ $way }): the mail server does not answer."),
    ("azworkspace-mailcheck-sign-failed", "{ $address } cannot sign in ({ $way }, code { $code })."),
    ("azworkspace-mailcheck-sign-ok", "{ $address } can sign in ({ $way })."),
    ("azworkspace-mailcheck-sign-refused", "{ $address } cannot sign in ({ $way }): the password is refused."),
    ("azworkspace-mailcheck-signature-bad", "The signature of sent mail is wrong or missing (DKIM, { $domain })."),
    ("azworkspace-mailcheck-signature-ok", "Sent mail carries the valid signature of { $domain } (DKIM)."),
    ("azworkspace-mailcheck-signature-unknown", "Signature not tested: the DKIM key of { $domain } was not found in DNS."),
    ("azworkspace-mailcheck-stranger-bad", "Strangers can send mail through the server."),
    ("azworkspace-mailcheck-stranger-ok", "Strangers cannot send through the server."),
    ("azworkspace-mailcheck-stranger-unknown", "Not tested: whether strangers can send through the server."),
    ("azworkspace-mailcheck-tester-left", "These test mailboxes may still be on the server: { $name }"),
    ("azworkspace-mailcheck-update-runs", "An upgrade of this server is not finished. Test mail after it."),
    ("azworkspace-ssh-random-failed", "Could not generate random bytes for a key."),
    ("azworkspace-ssh-unreachable", "{ $host } did not answer."),
    ("azworkspace-upgrade-admin-port", "Another program listens on port 8080 of the server, where the mail server is administered. The administrator password was not sent there."),
    ("azworkspace-upgrade-backup-count", "The backup of your mail is not complete."),
    ("azworkspace-upgrade-cannot-hold", "This server cannot keep others out while the new version is tested. Nothing was changed."),
    ("azworkspace-upgrade-differs-key", "The signing key { $selector } is gone or has changed."),
    ("azworkspace-upgrade-differs-port", "The mail server does not answer on port { $port } any more."),
    ("azworkspace-upgrade-differs-ready", "The mail server runs, but it is not ready (code { $code })."),
    ("azworkspace-upgrade-differs-version", "The mail server runs { $have }. It should run { $want }."),
    ("azworkspace-upgrade-door-shut", "Only the server itself reaches the mail server."),
    ("azworkspace-upgrade-door-stopped", "The mail server is stopped."),
    ("azworkspace-upgrade-door-unknown", "It is not known whether others reach the mail server ({ $what })."),
    ("azworkspace-upgrade-look-unreadable", "The answer of the server is not complete ({ $what })."),
    ("azworkspace-upgrade-mail-since", "If you go back, mail since { $time } is no longer in the mailboxes, only in a folder on the server."),
    ("azworkspace-upgrade-mail-since-copy", "If you go back, mail since the backup is no longer in the mailboxes, only in a folder on the server."),
    ("azworkspace-upgrade-marker-unreadable", "The saved state of the unfinished upgrade cannot be read."),
    ("azworkspace-upgrade-no-copy", "The backup is no longer in { $backup }. Nothing was changed."),
    ("azworkspace-upgrade-no-install", "Could not determine which mail server version is running."),
    ("azworkspace-upgrade-no-old-program", "The old version is no longer on the server and must be copied there by hand. The backup is kept."),
    ("azworkspace-upgrade-not-closed", "Others could reach the new version during the test ({ $at })."),
    ("azworkspace-upgrade-not-held", "The mail server was started again during the upgrade. Nothing was replaced."),
    ("azworkspace-upgrade-not-running", "The mail server does not run ({ $state })."),
    ("azworkspace-upgrade-old-not-ready", "The mail server was started and is not ready ({ $state })."),
    ("azworkspace-upgrade-place", "The mail data is not in the usual folder but at { $what }: a link, another disk or another folder. Azlin cannot copy it safely and changes nothing."),
    ("azworkspace-upgrade-same", "The mail server already runs { $version }."),
    ("azworkspace-upgrade-service-not-known", "The server does not say whether the mail server runs."),
    ("azworkspace-upgrade-space", "There is not enough space on the server: { $need_mb } MB are needed, { $free_mb } MB are free."),
    ("azworkspace-upgrade-step-failed", "The step “{ $step }” failed (code { $code }). { $detail }"),
    ("azworkspace-upgrade-still-closed", "The new version runs, but nobody reaches it."),
    ("azworkspace-upgrade-stop", "The mail server could not be stopped."),
    ("azworkspace-upgrade-too-much", "The server has too many domains for this upgrade. Nothing was changed."),
];

/// `words` as a sentence for the record of an update: a window looks up its key, a command line prints the English text.
#[must_use]
pub fn said_of(words: &Words) -> Said {
    words.args.iter().fold(Said::key(&words.key, &english(words)), |said, (name, value)| said.with(name, value))
}

/// The English sentence with its values. A key that is not in the list is shown as it is, with its values behind it.
#[must_use]
pub fn english(words: &Words) -> String {
    let Ok(at) = ENGLISH.binary_search_by(|(key, _)| (*key).cmp(words.key.as_str())) else {
        let values: String = words.args.iter().map(|(name, value)| format!(", {name}: {value}")).collect();
        return format!("{}{values}", words.key);
    };
    // one pass over the text, so a value that looks like a place of its own stays as it is
    let mut out = String::new();
    let mut rest = ENGLISH[at].1;
    while let Some((before, after)) = rest.split_once("{ $") {
        out.push_str(before);
        let Some((name, behind)) = after.split_once(" }") else { break };
        out.push_str(words.get(name).unwrap_or("?"));
        rest = behind;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "mail_update_words_test.rs"]
mod tests;
