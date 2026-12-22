//! A new password for a mailbox that is there: what ends with it, and what stays.
//!
//! What was seen on a real 1.3.2 and what this file relies on (besides the list in [`super`]):
//! - A change of `credentials/N/secret` alone leaves the other credentials as they are. Sessions that were opened
//!   with the old password are closed, those of an app password go on.
//! - The server numbers the credentials anew after a change. It refuses a secret for an app password or for a place
//!   that is not there, and a second password: a place that moved in the meantime is an error, nothing is changed.
//! - A group has no credentials: the server refuses them.
//! - Push subscriptions stay after every change of the credentials.
//!
//! The rules of the mailbox, its Sieve script and its vacation answer stay as they are: this is a new password,
//! not a lock.

use super::{calls_of, json, no_answer, push_snippet, safe_id, text, Answers, Map, MailAccess, Off, Value, Words, PASSWORD, Secret};
use crate::{server_files::mailbox_secret_snippet, stalwart_plan::parse_secret};

/// The key of the words that say that the server has no such mailbox.
pub const GONE: &str = "azworkspace-password-no-mailbox";
/// The key of the words that say that the change was sent and no answer came: the old password may be gone.
pub const UNSURE: &str = "azworkspace-password-unsure";

/// What ended with a new password.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Ended {
    pub app_passwords: usize,
    pub api_keys: usize,
    pub passkeys: usize,
    /// Programs that were signed in without a password of their own (OAuth grants).
    pub programs: usize,
    /// Addresses the server told about new mail (push subscriptions).
    pub notices: usize,
    /// App passwords, API keys and passkeys that stay, because the admin wants it so.
    pub kept: usize,
    /// The second look did not find what it should: nobody can say that the old sign-ins ended.
    pub unsure: bool,
    /// What could not be ended or not be proven, in the words for the admin. The new password is set all the same.
    pub open: Vec<Words>,
}

impl MailAccess<'_> {
    /// Gives the mailbox a new password that the server makes, and ends what was signed in with the old one: open
    /// sessions, programs, push subscriptions, and without `keep` also the app passwords, API keys and passkeys.
    /// The password comes back once: show it, keep nothing.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, has no such mailbox ([`GONE`]) or refuses: then the old password is still good.
    /// [`UNSURE`]: no answer came to the change, and nobody has the new password if it was made.
    pub fn new_password(&self, address: &str, keep: bool) -> Result<(Secret, Ended), Off> {
        // the copy of the mail to the drive reads the password from this file
        let store = mailbox_secret_snippet(address).ok_or_else(|| Off::refused(Words::new("azworkspace-install-script-unsafe")))?;
        let (id, credentials) = self.mailbox(address)?;
        let password = json!({"@type": "Password", "secret": PASSWORD});
        let change = match (keep, place(&credentials)) {
            (false, _) => json!({"credentials": {"0": password}}),
            // an end date of the old password is not one of the new one
            (true, Ok(at)) => json!({ format!("credentials/{at}/secret"): PASSWORD, format!("credentials/{at}/expiresAt"): null }),
            (true, Err(free)) => json!({ format!("credentials/{free}"): password }),
        };
        let before = self.programs(&id);
        // the password is told first: what fails after it must not lose it
        let after = format!(
            "if grep -q '\"updated\"' \"$TMP/out\" && ! grep -q '\"notUpdated\"' \"$TMP/out\"; then\nprintf 'AZ-SECRET=%s\\n' \"$PASSWORD\"\n(\n{store}) || echo 'AZ-STORED=no'\n(\n{push}) || true\nfi\n",
            push = push_snippet(address)
        );
        let set = self.ask(vec![json!(["x:Account/set", {"update": {&id: change}}, "s"])], &after).map_err(|_| unsure(address))?;
        set.all_set("s", "x:Account/set")?;
        let secret = parse_secret(set.said.expose(), self.limits).ok_or_else(|| unsure(address))?;

        let count = |all: &Map<String, Value>, kind: &str| all.values().filter(|c| text(c, "@type") == kind).count();
        let mut ended = Ended::default();
        // the proof: the credentials are read again
        match self.mailbox(address) {
            Ok((_, now)) if count(&now, "Password") == 1 && (keep || now.len() == 1) => {
                let gone = |kind: &str| count(&credentials, kind).saturating_sub(count(&now, kind));
                ended = Ended { app_passwords: gone("AppPassword"), api_keys: gone("ApiKey"), passkeys: gone("Passkey"), kept: now.len() - 1, ..ended };
            }
            _ => {
                ended.unsure = true;
                ended.open.push(Words::new("azworkspace-password-keys-open").arg("address", address));
            }
        }
        if set.said.expose().lines().any(|line| line == "AZ-STORED=no") {
            ended.open.push(Words::new("azworkspace-password-not-stored").arg("address", address));
        }
        let push = Answers { calls: set.push.as_ref().map(calls_of).unwrap_or_default(), push: None, said: Secret::new("") };
        match (push.list("p", "PushSubscription/get"), push.list("l", "PushSubscription/get")) {
            (Ok(had), Ok(left)) if left.is_empty() => ended.notices = had.len(),
            _ => ended.open.push(Words::new("azworkspace-password-notices-open").arg("address", address)),
        }
        match self.end_programs(&id) {
            Ok(late) => ended.programs = before.map_or(late, |had| had.len().max(late)),
            Err(_) => ended.open.push(Words::new("azworkspace-password-programs-open").arg("address", address)),
        }
        // a rule that sends the mail elsewhere needs no sign-in
        match self.rules_on(&id) {
            Ok(0) => {}
            Ok(on) => ended.open.push(Words::new("azworkspace-password-rules-on").arg("address", address).arg("count", on)),
            Err(_) => ended.open.push(Words::new("azworkspace-password-rules-unknown").arg("address", address)),
        }
        Ok((secret, ended))
    }

    /// The id and the credentials (blanked by the server) of the mailbox. The same name at another domain is
    /// another mailbox.
    fn mailbox(&self, address: &str) -> Result<(String, Map<String, Value>), Off> {
        let (local, domain) = address.rsplit_once('@').ok_or_else(|| gone(address))?;
        let calls = vec![
            json!(["x:Domain/get", {"ids": null, "properties": ["name"]}, "d"]),
            json!(["x:Account/query", {"filter": {"name": local.to_ascii_lowercase()}}, "q"]),
            json!(["x:Account/get", {"#ids": {"resultOf": "q", "name": "x:Account/query", "path": "/ids"}, "properties": ["name", "domainId", "credentials", "@type"]}, "a"]),
        ];
        let answers = self.ask(calls, "")?;
        let at = answers.list("d", "x:Domain/get")?.iter().find(|d| text(d, "name").eq_ignore_ascii_case(domain)).map(|d| text(d, "id"));
        let account = answers.list("a", "x:Account/get")?.iter().find(|a| text(a, "name").eq_ignore_ascii_case(local) && Some(text(a, "domainId")) == at).ok_or_else(|| gone(address))?;
        if text(account, "@type") != "User" {
            return Err(Off::refused(Words::new("azworkspace-password-not-a-mailbox").arg("address", address)));
        }
        let id = text(account, "id");
        if !safe_id(id) {
            return Err(no_answer("id"));
        }
        Ok((id.to_string(), account.get("credentials").and_then(Value::as_object).cloned().unwrap_or_default()))
    }

    /// How many rules and scripts of the mailbox are on.
    fn rules_on(&self, id: &str) -> Result<usize, Off> {
        let answers = self.ask(self.open_calls(id), "")?;
        let on = |list: &[Value], key: &str| list.iter().filter(|v| v.get(key).and_then(Value::as_bool) == Some(true)).count();
        Ok(on(answers.list("r", "x:MailRule/get")?, "isEnabled") + on(answers.list("s", "SieveScript/get")?, "isActive"))
    }

    /// The ids of the grants on one account.
    fn programs(&self, id: &str) -> Result<Vec<String>, Off> {
        let answers = self.ask(vec![json!(["x:OAuthGrant/get", {"accountId": id, "ids": null}, "g"])], "")?;
        Ok(answers.list("g", "x:OAuthGrant/get")?.iter().map(|g| text(g, "id").to_string()).collect())
    }

    /// Ends the grants that are still there after the server's own clean-up, and proves it. Returns how many
    /// were left to end.
    fn end_programs(&self, id: &str) -> Result<usize, Off> {
        let left = self.programs(id)?;
        if left.is_empty() {
            return Ok(0);
        }
        let grants: Vec<(&str, &str)> = left.iter().map(|grant| (id, grant.as_str())).collect();
        self.end_grants(&grants)?;
        if self.programs(id)?.is_empty() {
            Ok(left.len())
        } else {
            Err(no_answer("x:OAuthGrant"))
        }
    }
}

fn gone(address: &str) -> Off {
    Off::refused(Words::new(GONE).arg("address", address))
}

fn unsure(address: &str) -> Off {
    Off::unreachable(Words::new(UNSURE).arg("address", address))
}

/// Where the password stands among the credentials, or as the error a free place when there is none.
fn place(credentials: &Map<String, Value>) -> Result<usize, usize> {
    let at = credentials.iter().find(|(_, c)| text(c, "@type") == "Password").and_then(|(key, _)| key.parse().ok());
    at.ok_or_else(|| credentials.keys().filter_map(|key| key.parse::<usize>().ok()).max().map_or(0, |last| last.saturating_add(1)))
}

#[cfg(test)]
#[path = "password_test.rs"]
mod password_test;
