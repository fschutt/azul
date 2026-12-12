//! A JMAP account's sync and actions, against a JMAP server in memory: mailboxes, emails with keywords, a log of
//! changes with state strings, blobs, a submission. It answers the methods the source uses and keeps what it was
//! asked.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use azul_storage::{HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use super::*;
use crate::{
    folders,
    imap_actions::{run_with, ImapAction},
    store::{index_key, index_to_jsonl},
    sync::{read_index, sync_account, SyncOptions},
    testutil::{MailFolder, TempDir},
};
use azmail_core::jmap::Credentials;

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn message(n: u32) -> Vec<u8> {
    format!(
        "Message-ID: <m{n}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\n\
         From: Ada <ada@example.org>\r\nTo: ben@example.org\r\nSubject: Message {n}\r\n\r\nBody {n}\r\n"
    )
    .into_bytes()
}

#[derive(Debug, Clone)]
struct Box_ {
    id: String,
    name: String,
    parent: Option<String>,
    role: Option<String>,
}

#[derive(Debug, Clone)]
struct Mail {
    blob: Vec<u8>,
    mailboxes: BTreeSet<String>,
    keywords: BTreeSet<String>,
    received: i64,
}

/// What happened to an email, and at which version of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Created,
    Updated,
    Destroyed,
}

#[derive(Default)]
struct Server {
    boxes: Vec<Box_>,
    mails: BTreeMap<String, Mail>,
    version: u64,
    log: Vec<(u64, String, Change)>,
    next: u32,
    /// States older than this are forgotten: `cannotCalculateChanges`.
    forgotten_before: u64,
    /// The names of the methods called, in order.
    methods: Vec<String>,
    /// (from, recipients, raw) of what was submitted.
    submitted: Vec<(String, Vec<String>, Vec<u8>)>,
    uploads: BTreeMap<String, Vec<u8>>,
    /// Refuse the credentials.
    refuse_sign_in: bool,
}

impl Server {
    fn new() -> Server {
        let mut server = Server { next: 100, ..Server::default() };
        for (id, name, role) in [
            ("mb-inbox", "Inbox", Some("inbox")),
            ("mb-sent", "Sent", Some("sent")),
            ("mb-drafts", "Drafts", Some("drafts")),
            ("mb-trash", "Trash", Some("trash")),
            ("mb-archive", "Archive", Some("archive")),
        ] {
            server.boxes.push(Box_ {
                id: id.to_string(),
                name: name.to_string(),
                parent: None,
                role: role.map(str::to_string),
            });
        }
        server
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    fn state(&self) -> String {
        format!("s{}", self.version)
    }

    fn touch(&mut self, id: &str, change: Change) {
        self.version += 1;
        self.log.push((self.version, id.to_string(), change));
    }

    /// An email arrives in the Inbox (or the mailboxes given).
    fn deliver(&mut self, n: u32, mailboxes: &[&str], keywords: &[&str]) -> String {
        let id = format!("e{n}");
        self.mails.insert(
            id.clone(),
            Mail {
                blob: message(n),
                mailboxes: mailboxes.iter().map(|m| m.to_string()).collect(),
                keywords: keywords.iter().map(|k| k.to_string()).collect(),
                received: SEP_30 + i64::from(n),
            },
        );
        self.touch(&id, Change::Created);
        id
    }

    fn email_json(&self, id: &str, mail: &Mail) -> Value {
        json!({
            "id": id, "blobId": format!("blob-{id}"), "threadId": format!("t-{id}"),
            "mailboxIds": mail.mailboxes.iter().map(|m| (m.clone(), json!(true))).collect::<serde_json::Map<_, _>>(),
            "keywords": mail.keywords.iter().map(|k| (k.clone(), json!(true))).collect::<serde_json::Map<_, _>>(),
            "receivedAt": chrono::DateTime::from_timestamp(mail.received, 0).unwrap().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            "size": mail.blob.len(),
        })
    }

    fn matches(&self, mail: &Mail, filter: &Value) -> bool {
        if let Some(mailbox) = filter.get("inMailbox").and_then(Value::as_str) {
            if !mail.mailboxes.contains(mailbox) {
                return false;
            }
        }
        if let Some(after) = filter.get("after").and_then(Value::as_str) {
            let after = chrono::DateTime::parse_from_rfc3339(after).unwrap().timestamp();
            if mail.received < after {
                return false;
            }
        }
        if let Some(text) = filter.get("text").and_then(Value::as_str) {
            if !String::from_utf8_lossy(&mail.blob).contains(text) {
                return false;
            }
        }
        if let Some(conditions) = filter.get("conditions").and_then(Value::as_array) {
            return conditions.iter().all(|c| self.matches(mail, c));
        }
        true
    }

    fn call(&mut self, name: &str, args: &Value, created: &mut BTreeMap<String, String>) -> Value {
        self.methods.push(name.to_string());
        let ids = |v: Option<&Value>| -> Vec<String> {
            v.and_then(Value::as_array)
                .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
        match name {
            "Mailbox/get" => {
                let list: Vec<Value> = self
                    .boxes
                    .iter()
                    .map(|b| {
                        let total = self.mails.values().filter(|m| m.mailboxes.contains(&b.id)).count();
                        json!({ "id": b.id, "name": b.name, "parentId": b.parent, "role": b.role,
                                "totalEmails": total, "unreadEmails": 0 })
                    })
                    .collect();
                json!({ "state": "m1", "list": list, "notFound": [] })
            }
            "Mailbox/set" => {
                let mut out = json!({ "created": {}, "updated": {}, "destroyed": [], "notCreated": {}, "notUpdated": {}, "notDestroyed": {} });
                if let Some(create) = args.get("create").and_then(Value::as_object) {
                    for (key, spec) in create {
                        let name = spec["name"].as_str().unwrap_or_default().to_string();
                        let parent = spec["parentId"].as_str().map(str::to_string);
                        if self.boxes.iter().any(|b| b.parent == parent && b.name == name) {
                            out["notCreated"][key] = json!({ "type": "invalidProperties", "description": "name taken" });
                            continue;
                        }
                        let id = self.id("mb");
                        self.boxes.push(Box_ { id: id.clone(), name, parent, role: None });
                        out["created"][key] = json!({ "id": id });
                    }
                }
                if let Some(update) = args.get("update").and_then(Value::as_object) {
                    for (id, patch) in update {
                        let Some(b) = self.boxes.iter_mut().find(|b| &b.id == id) else {
                            out["notUpdated"][id] = json!({ "type": "notFound" });
                            continue;
                        };
                        if let Some(name) = patch.get("name").and_then(Value::as_str) {
                            b.name = name.to_string();
                        }
                        if let Some(parent) = patch.get("parentId") {
                            b.parent = parent.as_str().map(str::to_string);
                        }
                        out["updated"][id] = Value::Null;
                    }
                }
                for id in ids(args.get("destroy")) {
                    let has_children = self.boxes.iter().any(|b| b.parent.as_deref() == Some(id.as_str()));
                    if has_children {
                        out["notDestroyed"][&id] = json!({ "type": "mailboxHasChild" });
                        continue;
                    }
                    self.boxes.retain(|b| b.id != id);
                    let gone: Vec<String> = self
                        .mails
                        .iter()
                        .filter(|(_, m)| m.mailboxes.contains(&id))
                        .map(|(k, _)| k.clone())
                        .collect();
                    for mail_id in gone {
                        if let Some(mail) = self.mails.get_mut(&mail_id) {
                            mail.mailboxes.remove(&id);
                            if mail.mailboxes.is_empty() {
                                self.mails.remove(&mail_id);
                                self.touch(&mail_id, Change::Destroyed);
                            } else {
                                self.touch(&mail_id, Change::Updated);
                            }
                        }
                    }
                    out["destroyed"].as_array_mut().unwrap().push(json!(id));
                }
                out
            }
            "Email/query" => {
                let filter = args.get("filter").cloned().unwrap_or(Value::Null);
                let ascending = args["sort"][0]["isAscending"].as_bool().unwrap_or(true);
                let mut found: Vec<(&String, &Mail)> =
                    self.mails.iter().filter(|(_, m)| self.matches(m, &filter)).collect();
                found.sort_by_key(|(id, m)| (m.received, (*id).clone()));
                if !ascending {
                    found.reverse();
                }
                let position = args.get("position").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(1000).min(3) as usize;
                let page: Vec<&String> = found.iter().skip(position).take(limit).map(|(id, _)| *id).collect();
                json!({ "ids": page, "position": position, "queryState": self.state() })
            }
            "Email/get" => {
                let wanted = ids(args.get("ids"));
                let (mut list, mut not_found) = (Vec::new(), Vec::new());
                for id in wanted {
                    match self.mails.get(&id) {
                        Some(mail) => list.push(self.email_json(&id, mail)),
                        None => not_found.push(id),
                    }
                }
                json!({ "state": self.state(), "list": list, "notFound": not_found })
            }
            "Email/changes" => {
                let since = args["sinceState"].as_str().unwrap_or_default().trim_start_matches('s').parse::<u64>();
                let Ok(since) = since else {
                    return json!({ "type": "invalidArguments", "__error": true });
                };
                if since < self.forgotten_before {
                    return json!({ "type": "cannotCalculateChanges", "__error": true });
                }
                let max = args["maxChanges"].as_u64().unwrap_or(500) as usize;
                let mut seen = BTreeSet::new();
                let mut picked: Vec<(u64, String, Change)> = Vec::new();
                for (version, id, change) in self.log.iter().filter(|(v, _, _)| *v > since) {
                    if seen.contains(id) {
                        continue;
                    }
                    let first_in_window = self.log.iter().find(|(v, i, _)| *v > since && i == id).map(|e| e.2);
                    let last = self.log.iter().rev().find(|(_, i, _)| i == id).map(|e| (e.0, e.2));
                    let _ = (version, change);
                    seen.insert(id.clone());
                    if let Some((last_version, last_change)) = last {
                        let kind = match (first_in_window, last_change) {
                            (_, Change::Destroyed) => Change::Destroyed,
                            (Some(Change::Created), _) => Change::Created,
                            _ => Change::Updated,
                        };
                        picked.push((last_version, id.clone(), kind));
                    }
                }
                picked.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
                let more = picked.len() > max;
                picked.truncate(max);
                let new_state = if more {
                    format!("s{}", picked.last().map_or(since, |p| p.0))
                } else {
                    self.state()
                };
                let of = |kind: Change| -> Vec<String> {
                    picked.iter().filter(|p| p.2 == kind).map(|p| p.1.clone()).collect()
                };
                json!({ "created": of(Change::Created), "updated": of(Change::Updated), "destroyed": of(Change::Destroyed),
                        "newState": new_state, "hasMoreChanges": more })
            }
            "Email/set" => {
                let mut out = json!({ "updated": {}, "destroyed": [], "notUpdated": {}, "notDestroyed": {}, "newState": "" });
                if let Some(update) = args.get("update").and_then(Value::as_object) {
                    for (id, patch) in update {
                        let Some(mail) = self.mails.get_mut(id) else {
                            out["notUpdated"][id] = json!({ "type": "notFound" });
                            continue;
                        };
                        for (path, value) in patch.as_object().unwrap() {
                            if let Some(keyword) = path.strip_prefix("keywords/") {
                                if value.is_null() {
                                    mail.keywords.remove(keyword);
                                } else {
                                    mail.keywords.insert(keyword.to_string());
                                }
                            } else if let Some(mailbox) = path.strip_prefix("mailboxIds/") {
                                if value.is_null() {
                                    mail.mailboxes.remove(mailbox);
                                } else {
                                    mail.mailboxes.insert(mailbox.to_string());
                                }
                            }
                        }
                        out["updated"][id] = Value::Null;
                        if self.mails[id].mailboxes.is_empty() {
                            self.mails.remove(id);
                            self.touch(id, Change::Destroyed);
                        } else {
                            self.touch(id, Change::Updated);
                        }
                    }
                }
                for id in ids(args.get("destroy")) {
                    if self.mails.remove(&id).is_some() {
                        self.touch(&id, Change::Destroyed);
                        out["destroyed"].as_array_mut().unwrap().push(json!(id));
                    } else {
                        out["notDestroyed"][&id] = json!({ "type": "notFound" });
                    }
                }
                out["newState"] = json!(self.state());
                out
            }
            "Email/import" => {
                let mut out = json!({ "created": {}, "notCreated": {} });
                for (key, spec) in args["emails"].as_object().unwrap() {
                    let blob = spec["blobId"].as_str().unwrap_or_default();
                    let Some(bytes) = self.uploads.get(blob).cloned() else {
                        out["notCreated"][key] = json!({ "type": "blobNotFound" });
                        continue;
                    };
                    let keys = |v: &Value| -> BTreeSet<String> {
                        v.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default()
                    };
                    self.next += 1;
                    let id = format!("imp{}", self.next);
                    self.mails.insert(
                        id.clone(),
                        Mail {
                            blob: bytes,
                            mailboxes: keys(&spec["mailboxIds"]),
                            keywords: keys(&spec["keywords"]),
                            received: spec["receivedAt"]
                                .as_str()
                                .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                                .map_or(SEP_30 + 500, |d| d.timestamp()),
                        },
                    );
                    self.touch(&id, Change::Created);
                    created.insert(key.clone(), id.clone());
                    out["created"][key] = json!({ "id": id });
                }
                out
            }
            "Identity/get" => json!({ "list": [{ "id": "id1", "name": "Ada", "email": "ada@example.org" }] }),
            "EmailSubmission/set" => {
                let mut out = json!({ "created": {}, "notCreated": {} });
                for (key, spec) in args["create"].as_object().unwrap() {
                    let email = spec["emailId"].as_str().unwrap_or_default();
                    let email = created.get(email.trim_start_matches('#')).cloned().unwrap_or_else(|| email.to_string());
                    let Some(mail) = self.mails.get(&email).cloned() else {
                        out["notCreated"][key] = json!({ "type": "invalidProperties", "description": "no such email" });
                        continue;
                    };
                    let from = spec["envelope"]["mailFrom"]["email"].as_str().unwrap_or_default().to_string();
                    let rcpt: Vec<String> = spec["envelope"]["rcptTo"]
                        .as_array()
                        .map(|l| l.iter().filter_map(|r| r["email"].as_str()).map(str::to_string).collect())
                        .unwrap_or_default();
                    if from != "ada@example.org" {
                        out["notCreated"][key] = json!({ "type": "forbiddenFrom", "description": "not your address" });
                        continue;
                    }
                    self.submitted.push((from, rcpt, mail.blob));
                    out["created"][key] = json!({ "id": "sub-1" });
                    created.insert(key.clone(), String::from("sub-1"));
                }
                out
            }
            other => json!({ "type": "unknownMethod", "description": other, "__error": true }),
        }
    }
}

/// The transport the client talks to.
struct Fake(Mutex<Server>);

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake(Mutex::new(Server::new())))
    }

    fn server(&self) -> std::sync::MutexGuard<'_, Server> {
        self.0.lock().unwrap()
    }
}

fn json_reply(status: u16, value: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: serde_json::to_vec(value).unwrap() })
}

impl Transport for Fake {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let mut server = self.server();
        let path = call.url.strip_prefix("https://mail.example.org").unwrap_or(&call.url).to_string();
        if server.refuse_sign_in {
            return json_reply(401, &json!({ "detail": "wrong password" }));
        }
        if path == "/.well-known/jmap" {
            return Ok(HttpReply {
                status: 307,
                headers: vec![(String::from("Location"), String::from("/jmap/session"))],
                body: Vec::new(),
            });
        }
        if path == "/jmap/session" {
            return json_reply(
                200,
                &json!({
                    "capabilities": { "urn:ietf:params:jmap:core": { "maxObjectsInGet": 4, "maxObjectsInSet": 4, "maxCallsInRequest": 8 },
                                      "urn:ietf:params:jmap:mail": {}, "urn:ietf:params:jmap:submission": {} },
                    "accounts": { "a1": { "accountCapabilities": { "urn:ietf:params:jmap:mail": {}, "urn:ietf:params:jmap:submission": {} } } },
                    "primaryAccounts": { "urn:ietf:params:jmap:mail": "a1", "urn:ietf:params:jmap:submission": "a1" },
                    "username": "ada@example.org",
                    "apiUrl": "https://mail.example.org/jmap/",
                    "downloadUrl": "https://mail.example.org/jmap/download/{accountId}/{blobId}/{name}?accept={type}",
                    "uploadUrl": "https://mail.example.org/jmap/upload/{accountId}/",
                    "state": "ss"
                }),
            );
        }
        if path.starts_with("/jmap/upload/") {
            server.next += 1;
            let blob = format!("up{}", server.next);
            server.uploads.insert(blob.clone(), call.body.clone());
            return json_reply(201, &json!({ "blobId": blob, "size": call.body.len() }));
        }
        if let Some(rest) = path.strip_prefix("/jmap/download/a1/") {
            let blob = rest.split('/').next().unwrap_or_default();
            let id = blob.strip_prefix("blob-").unwrap_or(blob);
            return match server.mails.get(id) {
                Some(mail) => Ok(HttpReply { status: 200, headers: Vec::new(), body: mail.blob.clone() }),
                None => json_reply(404, &json!({})),
            };
        }
        if path == "/jmap/" {
            let request: Value = serde_json::from_slice(&call.body).unwrap();
            let mut created = BTreeMap::new();
            let mut answers = Vec::new();
            for (i, method) in request["methodCalls"].as_array().unwrap().iter().enumerate() {
                let name = method[0].as_str().unwrap();
                let mut result = server.call(name, &method[1], &mut created);
                let is_error = result.get("__error").is_some();
                if is_error {
                    result.as_object_mut().unwrap().remove("__error");
                }
                answers.push(json!([if is_error { "error" } else { name }, result, format!("c{i}")]));
            }
            return json_reply(200, &json!({ "methodResponses": answers, "sessionState": "ss" }));
        }
        json_reply(404, &json!({}))
    }
}

fn client(fake: &Arc<Fake>) -> Jmap {
    Jmap::connect(
        fake.clone(),
        "https://mail.example.org/.well-known/jmap",
        &Credentials::basic("ada@example.org", Secret::new(String::from("pw"))),
    )
    .unwrap()
}

fn source(fake: &Arc<Fake>, store: &MailStore) -> JmapSource {
    JmapSource::from_session(client(fake), store.clone(), SEP_30).unwrap()
}

fn options() -> SyncOptions {
    SyncOptions { now: SEP_30, ..SyncOptions::default() }
}

fn subjects(store: &MailStore, folder: &str) -> Vec<String> {
    read_index(store, folder).unwrap().values().map(|e| e.subject.clone()).collect()
}

fn sync(fake: &Arc<Fake>, store: &MailStore) -> crate::sync::SyncReport {
    let mut pop = source(fake, store);
    let report = sync_account(&mut pop, store, &options(), &mut |_| true).unwrap();
    pop.close();
    report
}

fn setup(name: &str, inbox: &[u32]) -> (TempDir, MailStore, Arc<Fake>) {
    let dir = TempDir::new(name);
    let store = MailStore::new(dir.folder());
    let fake = Fake::new();
    for n in inbox {
        fake.server().deliver(*n, &["mb-inbox"], if *n == 1 { &["$seen"] } else { &[] });
    }
    (dir, store, fake)
}

fn act(fake: &Arc<Fake>, store: &MailStore, action: ImapAction) -> u64 {
    let mut source = source(fake, store);
    let done = run_with(&mut source, store, &action, &options()).unwrap();
    source.close();
    done
}

#[test]
fn the_mailboxes_are_the_folders_with_their_roles_and_the_inbox_is_inbox() {
    let (_dir, store, fake) = setup("jmap-boxes", &[]);
    fake.server().boxes.push(Box_ {
        id: String::from("mb-p"),
        name: String::from("Projects"),
        parent: None,
        role: None,
    });
    fake.server().boxes.push(Box_ {
        id: String::from("mb-p26"),
        name: String::from("2026"),
        parent: Some(String::from("mb-p")),
        role: None,
    });
    let mut jmap = source(&fake, &store);
    let listed = jmap.list().unwrap();
    let find = |name: &str| listed.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name}: {listed:?}"));
    assert_eq!(find("INBOX").attributes, Vec::<String>::new());
    assert_eq!(find("Sent").attributes, vec![String::from("\\Sent")]);
    assert_eq!(find("Trash").attributes, vec![String::from("\\Trash")]);
    assert_eq!(find("Projects/2026").delimiter.as_deref(), Some("/"));
    // The sync's own rules make folders of them.
    let keys: Vec<String> = folders::local_mailboxes(&listed).into_iter().map(|m| m.key).collect();
    assert!(keys.contains(&String::from("inbox")) && keys.contains(&String::from("sent")), "{keys:?}");
    assert!(keys.contains(&String::from("Projects.2026")), "{keys:?}");
}

#[test]
fn the_first_sync_downloads_the_mail_with_its_flags_and_the_next_one_only_asks_what_changed() {
    let (_dir, store, fake) = setup("jmap-first", &[1, 2, 3, 4, 5]);
    let report = sync(&fake, &store);
    let inbox = &report.folders[0];
    assert_eq!(inbox.key, "inbox");
    assert_eq!(inbox.fetched, 5);
    let index = read_index(&store, "inbox").unwrap();
    assert_eq!(index.len(), 5);
    assert_eq!(subjects(&store, "inbox"), (1..=5).map(|n| format!("Message {n}")).collect::<Vec<_>>());
    assert_eq!(index.values().next().unwrap().flags, vec![String::from("\\Seen")], "$seen is \\Seen");
    assert!(store.get(MIRROR_FILE).is_ok(), "the mirror is kept");
    // Everything was read by queries; nothing is renumbered, nothing is downloaded again, and the question the
    // next session asks is the changes since the last state.
    fake.server().methods.clear();
    let again = sync(&fake, &store);
    assert_eq!(again.folders[0].fetched, 0);
    let methods = fake.server().methods.clone();
    assert!(methods.contains(&String::from("Email/changes")), "{methods:?}");
    assert!(!methods.contains(&String::from("Email/query")), "{methods:?}");
    assert!(!methods.contains(&String::from("Email/get")), "nothing changed, nothing is read: {methods:?}");
}

#[test]
fn a_new_email_comes_with_the_next_uid_and_nothing_else_is_downloaded() {
    let (_dir, store, fake) = setup("jmap-new", &[1, 2]);
    sync(&fake, &store);
    fake.server().deliver(3, &["mb-inbox"], &[]);
    let report = sync(&fake, &store);
    assert_eq!(report.folders[0].fetched, 1);
    assert_eq!(read_index(&store, "inbox").unwrap().keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
}

#[test]
fn a_flag_set_elsewhere_reaches_the_index_and_a_message_deleted_elsewhere_leaves_the_folder() {
    let (_dir, store, fake) = setup("jmap-elsewhere", &[1, 2, 3]);
    sync(&fake, &store);
    {
        let mut server = fake.server();
        server.mails.get_mut("e2").unwrap().keywords.insert(String::from("$flagged"));
        server.touch("e2", Change::Updated);
        server.mails.remove("e3");
        server.touch("e3", Change::Destroyed);
    }
    let report = sync(&fake, &store);
    assert_eq!(report.folders[0].flags_updated, 1);
    let index = read_index(&store, "inbox").unwrap();
    assert_eq!(index.len(), 2, "the deleted message left the folder");
    assert!(index[&2].flags.iter().any(|f| f == "\\Flagged"));
}

#[test]
fn a_server_that_forgot_the_state_is_read_whole_and_nothing_is_renumbered() {
    let (_dir, store, fake) = setup("jmap-forgot", &[1, 2]);
    sync(&fake, &store);
    {
        let mut server = fake.server();
        server.deliver(3, &["mb-inbox"], &[]);
        server.forgotten_before = server.version + 1;
    }
    let report = sync(&fake, &store);
    assert_eq!(report.folders[0].fetched, 1);
    assert_eq!(report.folders[0].renumbered, None);
    assert_eq!(read_index(&store, "inbox").unwrap().keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
}

#[test]
fn many_changes_are_read_in_pages() {
    let (_dir, store, fake) = setup("jmap-pages", &[1]);
    sync(&fake, &store);
    for n in 2..=8 {
        fake.server().deliver(n, &["mb-inbox"], &[]);
    }
    // The fake's session takes 4 objects in a get, the changes come 500 at a time: all seven in one go.
    let report = sync(&fake, &store);
    assert_eq!(report.folders[0].fetched, 7);
}

#[test]
fn a_lost_mirror_renumbers_the_folders_like_a_server_that_renumbered() {
    let (_dir, store, fake) = setup("jmap-lost", &[1, 2]);
    sync(&fake, &store);
    store.delete(MIRROR_FILE).unwrap();
    // Another moment: another UIDVALIDITY.
    let mut again = JmapSource::from_session(client(&fake), store.clone(), SEP_30 + 1000).unwrap();
    let report = sync_account(&mut again, &store, &options(), &mut |_| true).unwrap();
    assert!(report.folders[0].renumbered.is_some(), "{:?}", report.folders[0]);
    assert_eq!(subjects(&store, "inbox").len(), 2);
}

#[test]
fn a_mirror_that_cannot_be_read_is_an_error_and_is_left_alone() {
    let (_dir, store, fake) = setup("jmap-bad-mirror", &[1]);
    store.put(MIRROR_FILE, b"{ nope").unwrap();
    let Err(refused) = JmapSource::from_session(client(&fake), store.clone(), SEP_30) else {
        panic!("a mirror that cannot be read is no empty mirror");
    };
    assert!(matches!(refused, SyncError::Storage(_)), "{refused}");
    assert_eq!(store.get(MIRROR_FILE).unwrap(), b"{ nope");
}

#[test]
fn marks_are_set_on_the_server_as_keywords() {
    let (_dir, store, fake) = setup("jmap-marks", &[1, 2]);
    sync(&fake, &store);
    let mut marks = crate::listing::LocalFlags::create();
    marks.read.insert(2, true);
    marks.read.insert(1, false);
    marks.flagged.insert(2, true);
    store.put(&crate::listing::flags_key("inbox"), marks.to_json().as_bytes()).unwrap();
    assert_eq!(act(&fake, &store, ImapAction::PushMarks { folder: String::from("inbox") }), 3);
    let server = fake.server();
    assert!(server.mails["e2"].keywords.contains("$seen") && server.mails["e2"].keywords.contains("$flagged"));
    assert!(!server.mails["e1"].keywords.contains("$seen"), "marked unread");
    drop(server);
    let index = read_index(&store, "inbox").unwrap();
    assert!(index[&2].flags.iter().any(|f| f == "\\Seen"));
}

#[test]
fn a_move_goes_to_the_other_mailbox_and_shows_there_at_once() {
    let (_dir, store, fake) = setup("jmap-move", &[1, 2]);
    sync(&fake, &store);
    let moved = act(
        &fake,
        &store,
        ImapAction::Move { from: String::from("inbox"), uids: vec![2], to: String::from("archive") },
    );
    assert_eq!(moved, 1);
    assert_eq!(fake.server().mails["e2"].mailboxes, BTreeSet::from([String::from("mb-archive")]));
    assert_eq!(subjects(&store, "inbox"), vec![String::from("Message 1")]);
    assert_eq!(subjects(&store, "archive"), vec![String::from("Message 2")]);
}

#[test]
fn delete_files_in_the_trash_and_delete_in_the_trash_deletes_for_good() {
    let (_dir, store, fake) = setup("jmap-delete", &[1, 2]);
    sync(&fake, &store);
    act(&fake, &store, ImapAction::Delete { folder: String::from("inbox"), uids: vec![1] });
    assert_eq!(fake.server().mails["e1"].mailboxes, BTreeSet::from([String::from("mb-trash")]));
    assert_eq!(subjects(&store, "trash"), vec![String::from("Message 1")]);
    let in_trash: Vec<u32> = read_index(&store, "trash").unwrap().keys().copied().collect();
    act(&fake, &store, ImapAction::Delete { folder: String::from("trash"), uids: in_trash });
    assert!(!fake.server().mails.contains_key("e1"), "the server deleted it");
    assert!(subjects(&store, "trash").is_empty());
}

#[test]
fn a_copy_puts_the_email_in_both_mailboxes_and_a_delete_from_one_leaves_the_other() {
    let (_dir, store, fake) = setup("jmap-copy", &[1]);
    sync(&fake, &store);
    act(
        &fake,
        &store,
        ImapAction::CopyTo { from: String::from("inbox"), uids: vec![1], to: String::from("archive") },
    );
    assert_eq!(fake.server().mails["e1"].mailboxes.len(), 2);
    assert_eq!(subjects(&store, "archive"), vec![String::from("Message 1")]);
    assert_eq!(subjects(&store, "inbox"), vec![String::from("Message 1")]);
    let archived: Vec<u32> = read_index(&store, "archive").unwrap().keys().copied().collect();
    // Delete in the Trash would delete for good; from the Archive the email would go to the Trash.
    let mut source = source(&fake, &store);
    source.select_rw("Archive").unwrap();
    source.delete_messages(&archived).unwrap();
    source.close();
    assert_eq!(fake.server().mails["e1"].mailboxes, BTreeSet::from([String::from("mb-inbox")]));
}

#[test]
fn folders_are_made_renamed_and_deleted_on_the_server() {
    let (_dir, store, fake) = setup("jmap-folders", &[1]);
    sync(&fake, &store);
    act(&fake, &store, ImapAction::CreateFolder { name: String::from("Projects/2026") });
    let names: Vec<String> = fake.server().boxes.iter().map(|b| b.name.clone()).collect();
    assert!(names.contains(&String::from("Projects")) && names.contains(&String::from("2026")), "{names:?}");
    assert!(store.folders().contains(&String::from("Projects.2026")), "{:?}", store.folders());
    act(
        &fake,
        &store,
        ImapAction::RenameFolder { folder: String::from("Projects.2026"), name: String::from("Projects/Old") },
    );
    assert!(fake.server().boxes.iter().any(|b| b.name == "Old"));
    assert!(!fake.server().boxes.iter().any(|b| b.name == "2026"));
    act(&fake, &store, ImapAction::DeleteFolder { folder: String::from("Projects.Old") });
    assert!(!fake.server().boxes.iter().any(|b| b.name == "Old"));
}

#[test]
fn a_draft_is_filed_on_the_server_with_its_keywords_and_comes_back_as_the_servers_copy() {
    let (dir, store, fake) = setup("jmap-draft", &[1]);
    sync(&fake, &store);
    crate::send::file_message(&dir.folder(), "drafts", &message(9), &[String::from("\\Draft"), String::from("\\Seen")], SEP_30)
        .unwrap();
    let mut pop = source(&fake, &store);
    assert_eq!(crate::imap_actions::upload_local_drafts(&mut pop, &store).unwrap(), 1);
    {
        let server = fake.server();
        let draft = server.mails.values().find(|m| m.mailboxes.contains("mb-drafts")).expect("filed in Drafts");
        assert!(draft.keywords.contains("$draft") && draft.keywords.contains("$seen"));
        assert_eq!(draft.blob, message(9));
    }
    // The server's copy is found by the next look, and is the only one.
    let report = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
    pop.close();
    assert!(report.fetched() >= 1);
    assert_eq!(subjects(&store, "drafts"), vec![String::from("Message 9")]);
}

#[test]
fn search_asks_the_server_in_the_open_mailbox() {
    let (_dir, store, fake) = setup("jmap-search", &[1, 2, 3]);
    sync(&fake, &store);
    let mut pop = source(&fake, &store);
    pop.select("INBOX").unwrap();
    assert_eq!(pop.search_text(&["Message 2"]).unwrap(), Some(vec![2]));
    assert_eq!(pop.search_text(&["Message", "Body 3"]).unwrap(), Some(vec![3]));
    assert_eq!(pop.search_text(&[]).unwrap(), Some(vec![]));
    // The window: mail of the 1st of October on is no mail of Sept 30 (the fake's mail is of Sept 30).
    assert_eq!(pop.search_since("1-Oct-2026").unwrap(), Some(vec![]));
    assert_eq!(pop.search_since("30-Sep-2026").unwrap().map(|u| u.len()), Some(3));
    assert_eq!(pop.search_since("not a date").unwrap(), None);
}

#[test]
fn the_first_sync_window_applies_to_a_jmap_account_too() {
    let (_dir, store, fake) = setup("jmap-window", &[1, 2, 3, 4, 5]);
    let mut pop = source(&fake, &store);
    let window = SyncOptions {
        window: Some(crate::sync::Window { months: 0, max_messages: 2 }),
        ..options()
    };
    let report = sync_account(&mut pop, &store, &window, &mut |_| true).unwrap();
    pop.close();
    assert_eq!(report.folders[0].fetched, 2);
    assert_eq!(report.folders[0].not_downloaded, 3);
    // Load older mail brings the next ones.
    let older = SyncOptions { older: Some(10), ..options() };
    let mut pop = source(&fake, &store);
    let mailbox = folders::local_mailboxes(&pop.list().unwrap()).into_iter().find(|m| m.key == "inbox").unwrap();
    let report = crate::sync::sync_folder(&mut pop, &store, &mailbox, &older, &mut |_| true).unwrap();
    assert_eq!(report.fetched, 3);
    assert_eq!(read_index(&store, "inbox").unwrap().len(), 5);
}

#[test]
fn a_refused_sign_in_is_an_auth_error_and_a_wrong_account_kind_is_refused() {
    let fake = Fake::new();
    fake.server().refuse_sign_in = true;
    let transport: Arc<dyn Transport> = fake.clone();
    let account = Account {
        id: String::from("ada@example.org"),
        email: String::from("ada@example.org"),
        name: String::new(),
        username: String::from("ada@example.org"),
        imap: crate::account::Server { host: String::from("mail.example.org"), port: 443 },
        smtp: crate::account::Server { host: String::new(), port: 0 },
        security: Security::Tls,
        auth: AuthKind::Password,
        folder: None,
        azlin: None,
        protocol: Protocol::Jmap { session_url: String::new() },
    };
    let dir = TempDir::new("jmap-auth");
    let store = MailStore::new(dir.folder());
    let Err(refused) = JmapSource::connect(&account, &Secret::new(String::from("pw")), transport.clone(), store.clone(), SEP_30) else {
        panic!("the sign-in was refused");
    };
    assert!(matches!(refused, SyncError::Auth(ref why) if why.contains("wrong password")), "{refused}");
    let imap = Account { protocol: Protocol::Imap, ..account };
    let Err(wrong) = JmapSource::connect(&imap, &Secret::new(String::from("pw")), transport, store, SEP_30) else {
        panic!("an IMAP account is no JMAP account");
    };
    assert!(matches!(wrong, SyncError::Protocol(_)), "{wrong}");
}

#[test]
fn an_index_line_without_a_mirror_line_is_no_reason_for_a_download() {
    // The index of the folder is the sync's; the mirror is the source's. A message deleted here stays deleted.
    let (_dir, store, fake) = setup("jmap-deleted-here", &[1, 2]);
    sync(&fake, &store);
    let mut index = read_index(&store, "inbox").unwrap();
    let gone = index.remove(&1).unwrap();
    store.delete(&gone.path).unwrap();
    store
        .put(&index_key("inbox"), index_to_jsonl(&index.values().cloned().collect::<Vec<_>>()).as_bytes())
        .unwrap();
    // The server still has it: the sync takes it for gone here and does not fetch it (its UID is below the last).
    let report = sync(&fake, &store);
    assert_eq!(report.folders[0].fetched, 0);
}
