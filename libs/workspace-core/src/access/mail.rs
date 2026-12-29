//! Access at the mail server (Stalwart 1.3): what an account lets in, and locking it.
//!
//! The server is asked over ssh. A script sends one JMAP request to the server's own loopback
//! address with the administrator's password from its file; what is decided is decided here. No
//! secret is in an argument, and none comes back: the server blanks them.
//!
//! What was tested on a real 1.3.2 and what this file relies on:
//! - Replacing the whole `credentials` of an account ends its password, app passwords, API keys and
//!   passkeys, and closes open IMAP and JMAP sessions.
//! - The grants of OAuth apps (also those of the device sign-in) are deleted here one by one and read
//!   again: the server's own clean-up after a new password only logs a failure.
//! - Apps that registered themselves are not stored by the server: without a grant they are nothing.
//!   Apps an administrator registered are stored. Deleting one does NOT end the grants of other accounts on
//!   it: a token of it still opens their mailbox. They are deleted on every account, before the app (so that
//!   a try that is cut off starts over) and once more after it.
//! - App passwords and API keys on another account do not say who made them. They live on when
//!   their maker is locked.
//! - A push subscription belongs to the account, not to the sign-in that made it: it goes on sending mail
//!   to its address for up to a week. Only the account itself can list and delete it (an administrator
//!   is shown an empty list), so the script does it with the new password before that is forgotten.
//! - A forwarding rule works on without any sign-in: rules, the Sieve script and the vacation answer
//!   are switched off. They are kept, not deleted.
//!
//! - The ids of credentials are used again, so they do not tell a locked mailbox from an old copy of it. The
//!   lock writes a mark of its own into the description of the account ([`MARK`]).
//!
//! The mailbox stays with all its mail. The new password is made by the server and stays there; the
//! successor gets another one when an admin asks for it.

use std::{collections::BTreeSet, time::Duration};

use serde_json::{json, Map, Value};

use crate::{
    access::{
        model::{outside_name, Entry, Ref, RefKind, Seen, MAX_OUTSIDE, MAX_REFS},
        seam::{Off, Taken},
    },
    limits::Limits,
    mail_admin::{place_of_password, why, Place, LISTENS, PUT_PASSWORD},
    ssh::{SshTransport, Target},
    stalwart_plan::{sh_quote, Secret, ADMIN_LINE, ADMIN_URL, PASSWORD_PLACEHOLDER, PRELUDE},
    stalwart_ssh::last_line,
    timing::unix_from_iso,
    words::Words,
};

/// What a script waits for at most, in seconds.
const SECONDS: u64 = 120;
/// Accounts per page. The server gives at most 500 at once.
const PAGE: usize = 500;
/// The most changes in one call.
const CHUNK: usize = 200;
/// The most calls in one request. The server takes 16.
const CALLS: usize = 16;
/// The most requests in one sign-in.
const REQUESTS: usize = 20;
/// What a locked account's description starts with, before some random digits.
pub const MARK: &str = "azlin-locked-";
/// What stands where the server puts the password it makes.
const PASSWORD: &str = PASSWORD_PLACEHOLDER;

/// The script that sends JMAP requests one after the other and prints each answer on a line. With a
/// password in the request the server makes it, and `after` runs with it in `$PASSWORD` once the request
/// was answered with 200. `None`: a request has several places for the password.
fn jmap_script(bodies: &[Value], after: &str) -> Option<String> {
    let mut files = String::new();
    let mut puts = String::new();
    for (n, body) in bodies.iter().enumerate() {
        let body = match place_of_password(std::slice::from_ref(body)) {
            Place::Nowhere => format!("{body}\n"),
            Place::Once { text, mark } => {
                puts.push_str(&format!("put_password '{mark}' \"$TMP/body.{n:03}\"\n"));
                text
            }
            Place::Several => return None,
        };
        if body.lines().count() != 1 {
            return None;
        }
        files.push_str(&format!("cat > \"$TMP/body.{n:03}\" <<'AZBODY'\n{body}AZBODY\n"));
    }
    let make = if puts.is_empty() {
        String::new()
    } else {
        format!("PASSWORD=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \\n')\nif [ \"${{#PASSWORD}}\" -lt 48 ]; then echo 'AZ-ERROR=no-random' >&2; exit 1; fi\n{PUT_PASSWORD}{puts}")
    };
    Some(format!(
        r#"{PRELUDE}{LISTENS}TMP=$(mktemp -d)
trap 'rm -rf "${{TMP:?}}"' EXIT
{files}{make}$SUDO sh -c '. /etc/stalwart/cli.env && printf "user = \"%s:%s\"\n" "$STALWART_USER" "$STALWART_PASSWORD"' > "$TMP/auth"
for BODY in "$TMP"/body.*; do
  mail_server_listens
  CODE=$(curl -sS --noproxy '*' --max-time 90 -K "$TMP/auth" -H 'Content-Type: application/json' --data-binary @"$BODY" -o "$TMP/out" -w '%{{http_code}}' {ADMIN_URL}/jmap)
  echo "AZ-HTTP=$CODE"
  printf 'AZ-JMAP='
  tr -d '\r\n' < "$TMP/out"
  echo
done
if [ "$CODE" = 200 ]; then
:
{after}fi
"#
    ))
}

fn no_answer(detail: &str) -> Off {
    Off::unreachable(Words::new("azworkspace-access-mail-answer").arg("detail", detail))
}

/// The lines of the script that delete the push subscriptions of the account, signed in as the account
/// with the new password, and print what is left. The address is one [`mailbox_secret_snippet`] took.
///
/// [`mailbox_secret_snippet`]: crate::server_files::mailbox_secret_snippet
fn push_snippet(address: &str) -> String {
    let body = json!({
        "using": ["urn:ietf:params:jmap:core"],
        "methodCalls": [
            ["PushSubscription/get", {"ids": null}, "p"],
            ["PushSubscription/set", {"#destroy": {"resultOf": "p", "name": "PushSubscription/get", "path": "/list/*/id"}}, "d"],
            ["PushSubscription/get", {"ids": null}, "l"],
        ],
    });
    format!(
        "printf 'user = \"%s:%s\"\\n' {who} \"$PASSWORD\" > \"$TMP/own\"\nprintf '%s' {body} > \"$TMP/push\"\nprintf 'AZ-PUSH='\nif mail_server_listens; then curl -sS --noproxy '*' --max-time 60 -K \"$TMP/own\" -H 'Content-Type: application/json' --data-binary @\"$TMP/push\" {ADMIN_URL}/jmap | tr -d '\\r\\n'; fi\necho\n",
        who = sh_quote(address),
        body = sh_quote(&body.to_string()),
    )
}

/// The answers of one request, by call id.
struct Answers {
    calls: Vec<(String, Value, String)>,
    /// What the account itself said about its push subscriptions, when it was asked.
    push: Option<Value>,
    /// Everything the script printed, when it did more than ask. A new password can be in it.
    said: Secret,
}

fn calls_of(value: &Value) -> Vec<(String, Value, String)> {
    value
        .get("methodResponses")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r.get(0)?.as_str()?.to_string(), r.get(1)?.clone(), r.get(2)?.as_str()?.to_string())))
        .collect()
}

impl Answers {
    /// The answer of a call. An error of the server is an error here: an empty list is never read
    /// out of a refusal.
    fn get(&self, id: &str, method: &str) -> Result<&Value, Off> {
        let (name, value, _) = self.calls.iter().find(|(_, _, i)| i == id).ok_or_else(|| no_answer(method))?;
        if name == method {
            Ok(value)
        } else {
            let kind = value.get("type").and_then(Value::as_str).unwrap_or(name.as_str());
            Err(no_answer(&format!("{method}: {kind}")))
        }
    }

    fn list(&self, id: &str, method: &str) -> Result<&Vec<Value>, Off> {
        self.get(id, method)?.get("list").and_then(Value::as_array).ok_or_else(|| no_answer(method))
    }

    /// Every change of a `set` was made.
    fn all_set(&self, id: &str, method: &str) -> Result<(), Off> {
        let value = self.get(id, method)?;
        for key in ["notUpdated", "notDestroyed", "notCreated"] {
            for (item, why) in value.get(key).and_then(Value::as_object).into_iter().flatten() {
                let kind = why.get("type").and_then(Value::as_str).unwrap_or("");
                // it is gone already: that is what was wanted
                if key == "notDestroyed" && kind == "notFound" {
                    continue;
                }
                return Err(no_answer(&format!("{method} {item}: {kind}")));
            }
        }
        Ok(())
    }
}

/// The mail server of one ssh target.
pub struct MailAccess<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    pub limits: &'a Limits,
}

/// One account as the server lists it.
#[derive(Clone, Debug)]
struct Account {
    id: String,
    address: String,
    description: String,
    credentials: Map<String, Value>,
}

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// An id of the server that is safe to send back to it and to show.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

impl MailAccess<'_> {
    fn ask(&self, calls: Vec<Value>, after: &str) -> Result<Answers, Off> {
        self.ask_all(vec![calls], after)?.pop().ok_or_else(|| no_answer("JSON"))
    }

    /// Sends several requests in one sign-in. Every one of them has to be answered.
    fn ask_all(&self, requests: Vec<Vec<Value>>, after: &str) -> Result<Vec<Answers>, Off> {
        let count = requests.len();
        // what follows a new password asks the server once more, with a time of its own
        let seconds = if after.is_empty() { SECONDS } else { SECONDS + 60 };
        let using = ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail", "urn:ietf:params:jmap:sieve", "urn:ietf:params:jmap:vacationresponse", "urn:stalwart:jmap"];
        let bodies: Vec<Value> = requests.into_iter().map(|calls| json!({"using": using, "methodCalls": calls})).collect();
        let script = jmap_script(&bodies, after).ok_or_else(|| Off::refused(Words::new("azworkspace-install-script-unsafe")))?;
        let output = self.ssh.run(self.target, &script, Duration::from_secs(seconds.min(self.limits.command_seconds.max(1)))).map_err(Off::unreachable)?;
        if output.truncated {
            return Err(no_answer("size"));
        }
        let lines = |name: &'static str| output.stdout.lines().filter_map(move |l| l.strip_prefix(name)).collect::<Vec<&str>>();
        let codes = lines("AZ-HTTP=");
        if output.code != 0 || codes.len() != count || codes.iter().any(|c| *c != "200") {
            let detail = codes.iter().find(|c| **c != "200").map_or_else(|| last_line(&output.stderr, &[]), |code| format!("HTTP {code}"));
            return Err(Off::unreachable(why(&output, || no_answer(&detail).why)));
        }
        let push: Option<Value> = lines("AZ-PUSH=").first().and_then(|text| serde_json::from_str(text).ok());
        let said = if after.is_empty() { "" } else { output.stdout.as_str() };
        lines("AZ-JMAP=").into_iter().map(|text| serde_json::from_str::<Value>(text).map(|value| Answers { calls: calls_of(&value), push: push.clone(), said: Secret::new(said) }).map_err(|_| no_answer("JSON"))).collect()
    }

    /// The grants on each of the accounts, as `(account id, grant)`.
    fn grants(&self, accounts: &[Account]) -> Result<Vec<(String, Value)>, Off> {
        self.each(accounts, "x:OAuthGrant/get")
    }

    /// What `method` lists for each of the accounts. The server lists grants and rules per account only.
    fn each(&self, accounts: &[Account], method: &str) -> Result<Vec<(String, Value)>, Off> {
        let ids: Vec<&str> = accounts.iter().filter(|a| !a.credentials.is_empty()).map(|a| a.id.as_str()).collect();
        let mut out = Vec::new();
        for round in ids.chunks(CALLS * REQUESTS) {
            let requests = round.chunks(CALLS).map(|ids| ids.iter().map(|id| json!([method, {"accountId": id, "ids": null}, id])).collect()).collect();
            let answers = self.ask_all(requests, "")?;
            for (ids, answers) in round.chunks(CALLS).zip(answers) {
                for id in ids {
                    out.extend(answers.list(id, method)?.iter().map(|g| ((*id).to_string(), g.clone())));
                }
            }
        }
        Ok(out)
    }

    /// Deletes these grants, given as `(account id, grant id)`.
    fn end_grants(&self, grants: &[(&str, &str)]) -> Result<(), Off> {
        let accounts: BTreeSet<&str> = grants.iter().map(|(a, _)| *a).collect();
        let mut calls = Vec::new();
        for account in accounts {
            let ids: Vec<&str> = grants.iter().filter(|(a, _)| *a == account).map(|(_, g)| *g).collect();
            calls.extend(ids.chunks(CHUNK).map(|ids| (account, ids.to_vec())));
        }
        for (first, chunk) in calls.chunks(CALLS).enumerate() {
            let named = |n: usize| format!("g{first}-{n}");
            let asked = chunk.iter().enumerate().map(|(n, (account, ids))| json!(["x:OAuthGrant/set", {"accountId": account, "destroy": ids}, named(n)])).collect();
            let answers = self.ask(asked, "")?;
            for n in 0..chunk.len() {
                answers.all_set(&named(n), "x:OAuthGrant/set")?;
            }
        }
        Ok(())
    }

    /// Every account with its address and its credentials (blanked), and the registered apps.
    fn everything(&self) -> Result<(Vec<Account>, Vec<Value>, bool), Off> {
        let mut accounts = Vec::new();
        let mut apps = Vec::new();
        let mut domains: Vec<(String, String)> = Vec::new();
        let pages = self.limits.users.max(MAX_REFS) / PAGE + 1;
        for page in 0..pages {
            let mut calls = vec![
                json!(["x:Account/query", {"position": page * PAGE, "limit": PAGE}, "q"]),
                json!(["x:Account/get", {"#ids": {"resultOf": "q", "name": "x:Account/query", "path": "/ids"}, "properties": ["name", "domainId", "description", "credentials"]}, "a"]),
            ];
            if page == 0 {
                calls.push(json!(["x:Domain/get", {"ids": null, "properties": ["name"]}, "d"]));
                calls.push(json!(["x:OAuthClient/get", {"ids": null}, "c"]));
            }
            let answers = self.ask(calls, "")?;
            if page == 0 {
                domains = answers.list("d", "x:Domain/get")?.iter().map(|d| (text(d, "id").to_string(), text(d, "name").to_ascii_lowercase())).collect();
                apps = answers.list("c", "x:OAuthClient/get")?.clone();
            }
            let asked = answers.get("q", "x:Account/query")?.get("ids").and_then(Value::as_array).map_or(0, Vec::len);
            let got = answers.list("a", "x:Account/get")?;
            if got.len() != asked {
                return Err(no_answer("x:Account/get"));
            }
            for account in got {
                let domain = domains.iter().find(|(id, _)| id == text(account, "domainId")).map_or("", |(_, name)| name.as_str());
                let credentials = account.get("credentials").and_then(Value::as_object).cloned().unwrap_or_default();
                accounts.push(Account { id: text(account, "id").to_string(), address: format!("{}@{domain}", text(account, "name").to_ascii_lowercase()), description: text(account, "description").to_string(), credentials });
            }
            if asked < PAGE {
                return Ok((accounts, apps, false));
            }
        }
        Ok((accounts, apps, true))
    }

    /// What lets people in at this mail server: the mailboxes, the app passwords and API keys on them,
    /// the registered apps.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or does not answer the questions.
    pub fn look(&self) -> Result<Seen, Off> {
        let (accounts, apps, cut) = self.everything()?;
        let grants = self.grants(&accounts)?;
        Ok(Seen { outside: self.outside(&accounts)?, ..seen_of(&accounts, &apps, &grants, cut) })
    }

    /// What sends mail to other domains or to other programs, by name: forwarding rules of every account,
    /// mailing lists, hooks, server scripts. Who set them up is not known, so a person looks at them. What the
    /// server does not list is named too.
    fn outside(&self, accounts: &[Account]) -> Result<Vec<String>, Off> {
        let domains: BTreeSet<&str> = accounts.iter().filter_map(|a| a.address.rsplit_once('@')).map(|(_, d)| d).collect();
        let away = |address: &str| address.rsplit_once('@').is_none_or(|(_, d)| !domains.contains(d.to_ascii_lowercase().as_str()));
        let keys = |value: &Value| value.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let mut out = Vec::new();
        for (id, rule) in self.each(accounts, "x:MailRule/get")? {
            let to: Vec<String> = keys(&rule["actions"]["redirect"]["addresses"]).into_iter().filter(|a| away(a)).collect();
            if !to.is_empty() && rule["isEnabled"] != Value::Bool(false) {
                let whose = accounts.iter().find(|a| a.id == id).map_or("", |a| a.address.as_str());
                out.push(format!("{whose} \u{2192} {}", to.join(", ")));
            }
        }
        for (id, script) in self.each(accounts, "SieveScript/get")? {
            if script["isActive"] == Value::Bool(true) {
                let whose = accounts.iter().find(|a| a.id == id).map_or("", |a| a.address.as_str());
                out.push(format!("{whose}: Sieve {}", text(&script, "name")));
            }
        }
        let caught = self.ask(vec![json!(["x:Domain/get", {"ids": null}, "d"])], "")?;
        for domain in caught.list("d", "x:Domain/get")? {
            let to = text(domain, "catchAllAddress");
            if !to.is_empty() {
                out.push(format!("*@{} \u{2192} {to}", text(domain, "name")));
            }
        }
        let kinds = ["MailingList", "MtaHook", "MtaMilter", "WebHook", "SieveSystemScript"];
        let answers = self.ask(kinds.iter().map(|k| json!([format!("x:{k}/get"), {"ids": null}, k])).collect(), "")?;
        for kind in kinds {
            let Ok(list) = answers.list(kind, &format!("x:{kind}/get")) else {
                out.push(format!("{kind}?"));
                continue;
            };
            for item in list {
                let name = ["emailAddress", "name", "description", "id"].iter().map(|k| text(item, k)).find(|t| !t.is_empty()).unwrap_or("");
                let to: Vec<String> = match kind {
                    "MailingList" => keys(&item["recipients"]).into_iter().filter(|a| away(a)).collect(),
                    _ => ["url", "hostname"].iter().map(|k| text(item, k).to_string()).filter(|t| !t.is_empty()).collect(),
                };
                if kind != "MailingList" || !to.is_empty() {
                    out.push(format!("{kind} {name} \u{2192} {}", to.join(", ")).trim_end_matches([' ', '\u{2192}']).to_string());
                }
            }
        }
        if out.len() > MAX_OUTSIDE {
            let more = out.len() - MAX_OUTSIDE;
            out.truncate(MAX_OUTSIDE);
            out.push(format!("+{more}"));
        }
        Ok(out.iter().map(|line| outside_name(line)).collect())
    }

    /// Locks the mailboxes among `items` (with `whole` also the one of `address`, for a person who has one), takes the other
    /// `items` away, and looks again.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, or a change was refused.
    pub fn take(&self, address: Option<&str>, items: &[Ref], whole: bool) -> Result<Taken, Off> {
        let (accounts, apps, _) = self.everything()?;
        // the same name at another domain is another person: an account is found by both
        let to_lock = |a: &&Account| (whole && address.is_some_and(|own| a.address.eq_ignore_ascii_case(own))) || items.iter().any(|i| i.kind == RefKind::Mailbox && a.address.eq_ignore_ascii_case(&i.id));
        let locked: Vec<&Account> = accounts.iter().filter(to_lock).collect();
        for account in &locked {
            self.lock(account)?;
        }
        let ids: Vec<&str> = locked.iter().map(|a| a.id.as_str()).collect();
        self.take_foreign(items, &ids)?;
        let grants: Vec<(&str, &str)> = items.iter().filter(|i| i.kind == RefKind::MailGrant).filter_map(|i| i.id.split_once('/')).filter(|(a, g)| safe_id(a) && safe_id(g) && !ids.contains(a)).collect();
        self.end_grants(&grants)?;
        self.take_apps(items, &apps, &accounts, address, whole)?;
        // the proof: everything is asked again
        let (after, apps, cut) = self.everything()?;
        if cut {
            return Err(no_answer("size"));
        }
        let now = seen_of(&after, &apps, &self.grants(&after)?, false);
        let mut taken = Taken::default();
        for item in items.iter().filter(|i| i.kind != RefKind::Mailbox) {
            let there = now.entries.iter().any(|e| e.item.same(item));
            (if there { &mut taken.left } else { &mut taken.gone }).push(item.clone());
        }
        for account in locked {
            let found = after.iter().find(|a| a.id == account.id);
            let open = self.still_open(&account.id)?;
            let alone = found.is_none_or(|a| a.credentials.len() == 1 && a.credentials.values().all(|c| text(c, "@type") == "Password"));
            taken.marks.extend(found.map(|a| (a.address.clone(), mark_of(a))));
            (if open || !alone { &mut taken.left } else { &mut taken.gone }).push(Ref::new(RefKind::Mailbox, account.address.as_str(), ""));
        }
        Ok(taken)
    }

    /// Replaces every sign-in of the account by one password that only the server knows, deletes the
    /// grants of its apps and switches off what sends its mail elsewhere.
    fn lock(&self, account: &Account) -> Result<(), Off> {
        let address = account.address.as_str();
        if !safe_id(&account.id) {
            return Err(no_answer("id"));
        }
        // the copy of the mail to the drive reads the password from this file: it goes on
        let keep = crate::server_files::mailbox_secret_snippet(address).ok_or_else(|| Off::refused(Words::new("azworkspace-install-script-unsafe")))?;
        let id = &account.id;
        // what stood there stays behind the mark, without the mark of an earlier lock
        let rest = account.description.strip_prefix(mark_of(account).as_str()).unwrap_or("").trim().to_string();
        let description = format!("{} {rest}", new_mark().ok_or_else(|| no_answer("random"))?).trim().to_string();
        let changed = self.ask(
            vec![json!(["x:Account/set", {"update": {id: {"description": description, "credentials": {"0": {"@type": "Password", "secret": PASSWORD}}}}}, "s"])],
            &format!("if ! grep -q '\"notUpdated\"' \"$TMP/out\"; then\n{}{keep}fi\n", push_snippet(address)),
        )?;
        changed.all_set("s", "x:Account/set")?;
        let push = Answers { calls: changed.push.as_ref().map(calls_of).unwrap_or_default(), push: None, said: Secret::new("") };
        if !push.list("l", "PushSubscription/get")?.is_empty() {
            return Err(no_answer("PushSubscription"));
        }
        let open = self.ask(self.open_calls(id), "")?;
        let mut calls = Vec::new();
        let grants: Vec<&str> = open.list("g", "x:OAuthGrant/get")?.iter().map(|g| text(g, "id")).collect();
        for (n, chunk) in grants.chunks(CHUNK).enumerate() {
            calls.push(json!(["x:OAuthGrant/set", {"accountId": id, "destroy": chunk}, format!("g{n}")]));
        }
        let rules: Map<String, Value> = open.list("r", "x:MailRule/get")?.iter().filter(|r| r.get("isEnabled").and_then(Value::as_bool) != Some(false)).map(|r| (text(r, "id").to_string(), json!({"isEnabled": false}))).collect();
        if !rules.is_empty() {
            calls.push(json!(["x:MailRule/set", {"accountId": id, "update": rules}, "r"]));
        }
        if open.list("s", "SieveScript/get")?.iter().any(|s| s.get("isActive").and_then(Value::as_bool) == Some(true)) {
            calls.push(json!(["SieveScript/set", {"accountId": id, "onSuccessDeactivateScript": true}, "s"]));
        }
        if open.list("v", "VacationResponse/get")?.iter().any(|v| v.get("isEnabled").and_then(Value::as_bool) == Some(true)) {
            calls.push(json!(["VacationResponse/set", {"accountId": id, "update": {"singleton": {"isEnabled": false}}}, "v"]));
        }
        for chunk in calls.chunks(8) {
            let answers = self.ask(chunk.to_vec(), "")?;
            for call in chunk {
                if let (Some(method), Some(id)) = (call.get(0).and_then(Value::as_str), call.get(2).and_then(Value::as_str)) {
                    answers.all_set(id, method)?;
                }
            }
        }
        Ok(())
    }

    /// The questions about what is open on one account besides its credentials. The grants are asked
    /// with the account: without it the server answers an empty list.
    fn open_calls(&self, id: &str) -> Vec<Value> {
        vec![
            json!(["x:OAuthGrant/get", {"accountId": id, "ids": null}, "g"]),
            json!(["x:MailRule/get", {"accountId": id, "ids": null}, "r"]),
            json!(["SieveScript/get", {"accountId": id, "ids": null}, "s"]),
            json!(["VacationResponse/get", {"accountId": id, "ids": null}, "v"]),
        ]
    }

    fn still_open(&self, id: &str) -> Result<bool, Off> {
        let answers = self.ask(self.open_calls(id), "")?;
        let on = |list: &[Value], key: &str| list.iter().any(|v| v.get(key).and_then(Value::as_bool) == Some(true));
        Ok(!answers.list("g", "x:OAuthGrant/get")?.is_empty()
            || on(answers.list("r", "x:MailRule/get")?, "isEnabled")
            || on(answers.list("s", "SieveScript/get")?, "isActive")
            || on(answers.list("v", "VacationResponse/get")?, "isEnabled"))
    }

    /// Deletes app passwords and API keys on other accounts, each by its id (its place in the list
    /// moves when another one goes).
    fn take_foreign(&self, items: &[Ref], locked: &[&str]) -> Result<(), Off> {
        for (kind, method) in [(RefKind::AppPassword, "x:AppPassword/set"), (RefKind::ApiKey, "x:ApiKey/set")] {
            let pairs: Vec<(&str, &str)> = items.iter().filter(|i| i.kind == kind).filter_map(|i| i.id.split_once('/')).filter(|(a, c)| safe_id(a) && safe_id(c) && !locked.contains(a)).collect();
            let accounts: BTreeSet<&str> = pairs.iter().map(|(a, _)| *a).collect();
            let calls: Vec<Value> = accounts
                .into_iter()
                .enumerate()
                .map(|(n, account)| {
                    let ids: Vec<&str> = pairs.iter().filter(|(a, _)| *a == account).map(|(_, c)| *c).collect();
                    json!([method, {"accountId": account, "destroy": ids}, format!("k{n}")])
                })
                .collect();
            for chunk in calls.chunks(8) {
                let answers = self.ask(chunk.to_vec(), "")?;
                for call in chunk {
                    answers.all_set(call.get(2).and_then(Value::as_str).unwrap_or(""), method)?;
                }
            }
        }
        Ok(())
    }

    /// Deletes registered apps and every grant any account gave them. With `whole` also the apps that name
    /// the person as their contact.
    fn take_apps(&self, items: &[Ref], apps: &[Value], accounts: &[Account], address: Option<&str>, whole: bool) -> Result<(), Off> {
        let theirs = |app: &&Value| items.iter().any(|i| i.kind == RefKind::MailApp && i.id == text(app, "id")) || (whole && contact_of(app).is_some_and(|c| address.is_some_and(|own| c.eq_ignore_ascii_case(own))));
        let gone: Vec<&Value> = apps.iter().filter(theirs).filter(|app| safe_id(text(app, "id"))).collect();
        if gone.is_empty() {
            return Ok(());
        }
        let end = || -> Result<(), Off> {
            let grants = self.grants(accounts)?;
            let on_them: Vec<(&str, &str)> = grants.iter().filter(|(_, g)| gone.iter().any(|app| text(app, "clientId") == text(g, "clientId"))).map(|(a, g)| (a.as_str(), text(g, "id"))).collect();
            self.end_grants(&on_them)
        };
        end()?;
        let ids: Vec<&str> = gone.iter().map(|app| text(app, "id")).collect();
        self.ask(vec![json!(["x:OAuthClient/set", {"destroy": ids}, "c"])], "")?.all_set("c", "x:OAuthClient/set")?;
        // one that came in between
        end()
    }
}

/// A new mark. `None`: this computer gives no random numbers.
fn new_mark() -> Option<String> {
    let mut bytes = [0u8; 8];
    getrandom::getrandom(&mut bytes).ok()?;
    Some(bytes.iter().fold(MARK.to_string(), |mark, b| format!("{mark}{b:02x}")))
}

/// The mark the lock wrote into the description of an account. Empty: it was not locked, or it is an old
/// copy from before.
fn mark_of(account: &Account) -> String {
    account.description.split_whitespace().next().filter(|w| w.starts_with(MARK)).unwrap_or("").to_string()
}

/// The address a registered app names as its contact.
fn contact_of(app: &Value) -> Option<String> {
    app.get("contacts").and_then(Value::as_object).and_then(|c| c.keys().next().cloned())
}

/// When the server says a thing was made.
fn made(value: &Value) -> Option<u64> {
    unix_from_iso(text(value, "createdAt")).and_then(|at| u64::try_from(at).ok())
}

fn seen_of(accounts: &[Account], apps: &[Value], grants: &[(String, Value)], cut: bool) -> Seen {
    let mut entries = Vec::new();
    for account in accounts {
        entries.push(Entry { item: Ref::new(RefKind::Mailbox, account.address.as_str(), mark_of(account)), person: Some(account.address.clone()), made_at: None });
        for credential in account.credentials.values() {
            let kind = match text(credential, "@type") {
                "AppPassword" => RefKind::AppPassword,
                "ApiKey" => RefKind::ApiKey,
                _ => continue,
            };
            entries.push(Entry {
                item: Ref::new(kind, format!("{}/{}", account.id, text(credential, "credentialId")), format!("{} ({})", text(credential, "description"), account.address)),
                // on whose mailbox it is, which is not who made it
                person: Some(account.address.clone()),
                made_at: made(credential),
            });
        }
    }
    for (id, grant) in grants {
        let Some(account) = accounts.iter().find(|a| a.id == *id) else { continue };
        let name = if text(grant, "clientName").is_empty() { text(grant, "clientId") } else { text(grant, "clientName") };
        entries.push(Entry { item: Ref::new(RefKind::MailGrant, format!("{id}/{}", text(grant, "id")), format!("{name} ({})", account.address)), person: Some(account.address.clone()), made_at: made(grant) });
    }
    for app in apps {
        let name = if text(app, "description").is_empty() { text(app, "clientId") } else { text(app, "description") };
        entries.push(Entry { item: Ref::new(RefKind::MailApp, text(app, "id"), name), person: contact_of(app), made_at: made(app) });
    }
    let cut = cut || entries.len() > MAX_REFS;
    entries.truncate(MAX_REFS);
    Seen { entries, cut, ..Seen::default() }
}

/// The script that gives the administration of the mail server a new password, and the server a new key for
/// its tokens. The password alone is not enough: a token an administrator took before it stays good for an
/// hour, whatever the password is, and the server cannot take back a single one. The key comes second, when the
/// password was taken: a try that goes back to the old password signs nobody out. With another key and the
/// start that follows no token of before is good any more: every app that signed in with one signs in again.
/// The server makes both; both files that hold it are written beside the old ones and swapped, then the server starts again
/// and must answer to the new password. When it does not, the old files come back.
#[must_use]
pub fn rotate_admin_script() -> String {
    format!(
        r#"{PRELUDE}{LISTENS}D=/etc/stalwart
SECRET=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
if [ "${{#SECRET}}" -lt 48 ]; then echo 'AZ-ERROR=no-random' >&2; exit 1; fi
TMP=$(mktemp -d)
trap 'rm -rf "${{TMP:?}}"' EXIT
$SUDO cat $D/stalwart.env > "$TMP/env.old"
$SUDO cat $D/cli.env > "$TMP/cli.old"
grep -q '^STALWART_RECOVERY_ADMIN=admin:' "$TMP/env.old"
grep -q '^STALWART_PASSWORD=' "$TMP/cli.old"
{ADMIN_LINE}
admin_line "$SECRET" > "$TMP/env.new"
sed '/^STALWART_RECOVERY_ADMIN=/d' "$TMP/env.old" >> "$TMP/env.new"
sed '/^STALWART_PASSWORD=/d' "$TMP/cli.old" > "$TMP/cli.new"
printf 'STALWART_PASSWORD=%s\n' "$SECRET" >> "$TMP/cli.new"
swap() {{
  for pair in env:stalwart.env cli:cli.env; do
    F="$D/${{pair#*:}}"
    $SUDO cp -p "$F" "$F.azlin-new"
    $SUDO sh -c 'cat > "$1"' sh "$F.azlin-new" < "$TMP/${{pair%%:*}}.$1"
    $SUDO mv -f "$F.azlin-new" "$F"
  done
  $SUDO systemctl restart stalwart.service
}}
auth() {{ $SUDO sh -c '. /etc/stalwart/cli.env && printf "user = \"%s:%s\"\n" "$STALWART_USER" "$STALWART_PASSWORD"' > "$TMP/auth"; }}
answers() {{
  auth
  for _ in $(seq 1 60); do
    # the server starts again: until it listens itself, anybody can listen in its place
    [ "$(admin_port)" = own ] && [ "$(curl -s --noproxy '*' --max-time 5 -K "$TMP/auth" -o /dev/null -w '%{{http_code}}' {ADMIN_URL}/jmap/session)" = 200 ] && return 0
    sleep 1
  done
  return 1
}}
swap new
if ! answers; then
  swap old
  if answers; then echo 'the new password was not taken' >&2; elif mail_server_listens; then echo 'the server does not answer' >&2; fi
  exit 1
fi
KEY=$(head -c 32 /dev/urandom | base64 | tr -d '\n')
if [ "${{#KEY}}" -lt 43 ]; then echo 'AZ-ERROR=no-random' >&2; exit 1; fi
auth
printf '{{"using":["urn:ietf:params:jmap:core","urn:stalwart:jmap"],"methodCalls":[["x:OidcProvider/set",{{"update":{{"singleton":{{"encryptionKey":{{"@type":"Value","secret":"%s"}}}}}}}},"k"]]}}' "$KEY" > "$TMP/key"
mail_server_listens
curl -sS --noproxy '*' --max-time 60 -K "$TMP/auth" -H 'Content-Type: application/json' --data-binary @"$TMP/key" -o "$TMP/keyed" {ADMIN_URL}/jmap
if ! grep -q '"updated":{{"singleton"' "$TMP/keyed"; then echo 'the server took no new key for its tokens' >&2; exit 1; fi
$SUDO systemctl restart stalwart.service
if answers; then echo 'AZ-ADMIN=new'; exit 0; fi
# mail_server_listens says by itself when another program or none listens
if mail_server_listens; then echo 'the server does not answer' >&2; fi
exit 1
"#
    )
}

/// Gives the administration a new password and proves that the server takes it.
///
/// # Errors
///
/// The server cannot be reached, or it went back to the old password.
pub fn rotate_admin(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Result<Taken, Off> {
    let output = ssh.run(target, &rotate_admin_script(), Duration::from_secs(300u64.min(limits.command_seconds.max(1)))).map_err(Off::unreachable)?;
    if output.code == 0 && output.stdout.lines().any(|l| l == "AZ-ADMIN=new") {
        Ok(Taken { gone: vec![Ref::new(RefKind::AdminPassword, "", "")], ..Taken::default() })
    } else {
        Err(Off::unreachable(why(&output, || Words::new("azworkspace-access-mail-admin").arg("detail", last_line(&output.stderr, &[])))))
    }
}

#[path = "password.rs"]
mod password;
pub use password::{Ended, GONE, UNSURE};

#[cfg(test)]
#[path = "mail_test.rs"]
mod mail_test;
