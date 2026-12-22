//! A Stalwart stand-in for tests. [`Stand`] holds the accounts. [`FakeConnect`] gives the engine
//! the accounts directly, [`serve`] answers the real HTTP client on a loopback port, and both read
//! and change the same state. Tests only.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::{
    jmap::{
        Changes, Destroyed, EmailInfo, Folders, Jmap, JmapConnect, JmapError, NewEmail, QueryPage,
        When,
    },
    place,
    time::{format_utc, parse_utc},
};

/// One message on the stand-in server.
#[derive(Clone, Debug)]
pub struct Mail {
    pub id: String,
    pub blob_id: String,
    pub bytes: Vec<u8>,
    pub received: u64,
    pub keywords: Vec<String>,
    pub folders: Vec<String>,
}

/// One account.
#[derive(Debug, Default)]
pub struct Account {
    /// The id JMAP gives the account; a mailbox that is made again has another one.
    pub id: String,
    pub password: String,
    pub inbox: String,
    pub junk: String,
    /// The drafts: never read.
    pub other: String,
    /// The other folders: the id, the name, the role, the folder it is in.
    pub folders: Vec<(String, String, Option<String>, Option<String>)>,
    pub mails: Vec<Mail>,
    pub state: u64,
    /// `(state after, id)` for every message that was created.
    pub log: Vec<(u64, String)>,
    /// `(state after, id)` for every message that was moved.
    pub moves: Vec<(u64, String)>,
    /// A state older than this cannot be asked about (`cannotCalculateChanges`).
    pub oldest_valid: u64,
    next: u64,
}

/// What goes wrong on purpose.
#[derive(Debug, Default)]
pub struct Faults {
    /// Nothing answers.
    pub down: bool,
    /// The next this many downloads break half way.
    pub cut_downloads: u32,
    /// Every download answers with a protocol error.
    pub broken_downloads: bool,
    /// `Email/set` refuses every destroy.
    pub refuse_destroy: bool,
    /// The most bytes of one upload.
    pub max_upload: Option<u64>,
    /// How many uploads the server still takes in this hour (Stalwart: 1000, and 50 MB); `None`: no end.
    pub uploads_left: Option<u32>,
    pub downloads: u64,
    pub destroy_calls: u64,
    pub destroyed: Vec<String>,
}

/// The whole stand-in.
#[derive(Debug, Default)]
pub struct Server {
    pub accounts: BTreeMap<String, Account>,
    pub faults: Faults,
    made: u32,
    uploads: Vec<Vec<u8>>,
}

/// A handle that tests and the stand-in's threads share.
#[derive(Clone, Debug, Default)]
pub struct Stand(pub Arc<Mutex<Server>>);

/// Where a delivered message goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Inbox,
    Junk,
    Other,
    /// A folder of [`Account::folders`], by its id.
    In(&'static str),
}

impl Stand {
    #[must_use]
    pub fn new() -> Stand {
        Stand::default()
    }

    /// Runs `f` on the server.
    ///
    /// # Panics
    ///
    /// When another test thread panicked while it held the server.
    pub fn with<R>(&self, f: impl FnOnce(&mut Server) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }

    pub fn add_account(&self, login: &str, password: &str) {
        self.with(|s| {
            s.made += 1;
            s.accounts.insert(
                login.to_string(),
                Account {
                    id: format!("a{}", s.made),
                    password: password.to_string(),
                    inbox: "mb-inbox".to_string(),
                    junk: "mb-junk".to_string(),
                    other: "mb-other".to_string(),
                    ..Account::default()
                },
            );
        });
    }

    /// A message arrives. Returns its id.
    pub fn deliver(&self, login: &str, at: Where, bytes: &[u8], received: u64) -> String {
        self.with(|s| {
            let account = s.accounts.get_mut(login).unwrap();
            account.next += 1;
            account.state += 1;
            let id = format!("m{:04}", account.next);
            let folder = match at {
                Where::Inbox => account.inbox.clone(),
                Where::Junk => account.junk.clone(),
                Where::Other => account.other.clone(),
                Where::In(id) => id.to_string(),
            };
            account.mails.push(Mail {
                id: id.clone(),
                blob_id: format!("b{:04}", account.next),
                bytes: bytes.to_vec(),
                received,
                keywords: vec!["$seen".to_string()],
                folders: vec![folder],
            });
            account.log.push((account.state, id.clone()));
            id
        })
    }

    /// A person moves a message into the folder with this id.
    pub fn move_to(&self, login: &str, email: &str, folder: &str) {
        self.with(|s| {
            let account = s.accounts.get_mut(login).unwrap();
            account.state += 1;
            account.moves.push((account.state, email.to_string()));
            account.mails.iter_mut().find(|m| m.id == email).unwrap().folders = vec![folder.to_string()];
        });
    }

    /// Makes a folder in the account.
    pub fn add_folder(&self, login: &str, id: &str, name: &str, role: Option<&str>, parent: Option<&str>) {
        self.with(|s| {
            let account = s.accounts.get_mut(login).unwrap();
            account.folders.push((
                id.to_string(),
                name.to_string(),
                role.map(str::to_string),
                parent.map(str::to_string),
            ));
        });
    }

    /// The mailbox is deleted.
    pub fn remove_account(&self, login: &str) {
        self.with(|s| s.accounts.remove(login));
    }

    /// How many messages the account has.
    #[must_use]
    pub fn count(&self, login: &str) -> usize {
        self.with(|s| s.accounts.get(login).map_or(0, |a| a.mails.len()))
    }

    /// Whether the message is still on the server.
    #[must_use]
    pub fn has(&self, login: &str, id: &str) -> bool {
        self.with(|s| {
            s.accounts
                .get(login)
                .is_some_and(|a| a.mails.iter().any(|m| m.id == id))
        })
    }

    /// From now on a state before this one cannot be asked about.
    pub fn forget_changes(&self, login: &str) {
        self.with(|s| {
            let account = s.accounts.get_mut(login).unwrap();
            account.oldest_valid = account.state;
        });
    }

    pub fn set_down(&self, down: bool) {
        self.with(|s| s.faults.down = down);
    }
}

fn parse_state(text: &str) -> Result<u64, JmapError> {
    text.strip_prefix('s')
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| JmapError::Protocol("bad-state".to_string()))
}

impl Account {
    fn folders(&self) -> Folders {
        let others = self
            .folders
            .iter()
            .filter_map(|(id, name, role, parent)| {
                let mut steps = vec![(role.as_deref().unwrap_or(""), name.as_str())];
                if let Some((_, name, role, _)) = parent
                    .as_ref()
                    .and_then(|p| self.folders.iter().find(|(id, ..)| id == p))
                {
                    steps.insert(0, (role.as_deref().unwrap_or(""), name.as_str()));
                }
                place::path_of(&steps).map(|path| (id.clone(), path))
            })
            .collect();
        Folders {
            inbox: Some(self.inbox.clone()),
            junk: Some(self.junk.clone()),
            others,
        }
    }

    fn make_folder(&mut self, name: &str, role: Option<&str>, parent: Option<&str>) -> String {
        let id = format!("made-{}", self.folders.len() + 1);
        self.folders.push((
            id.clone(),
            name.to_string(),
            role.map(str::to_string),
            parent.map(str::to_string),
        ));
        id
    }

    fn import(&mut self, bytes: &[u8], folder: &str, received: u64, keywords: &[String]) -> String {
        self.next += 1;
        self.state += 1;
        let id = format!("m{:04}", self.next);
        self.mails.push(Mail {
            id: id.clone(),
            blob_id: format!("b{:04}", self.next),
            bytes: bytes.to_vec(),
            received,
            keywords: keywords.to_vec(),
            folders: vec![folder.to_string()],
        });
        self.log.push((self.state, id.clone()));
        id
    }

    fn changes(&self, since: &str, max: usize) -> Result<Changes, JmapError> {
        let since = parse_state(since)?;
        if since < self.oldest_valid {
            return Err(JmapError::CannotCalculateChanges);
        }
        let newer: Vec<&(u64, String)> = self.log.iter().filter(|(s, _)| *s > since).collect();
        let taken: Vec<&&(u64, String)> = newer.iter().take(max.max(1)).collect();
        let has_more = newer.len() > taken.len();
        let new_state = if has_more {
            taken.last().map_or(self.state, |(s, _)| *s)
        } else {
            self.state
        };
        Ok(Changes {
            new_state: format!("s{new_state}"),
            created: taken.iter().map(|(_, id)| id.clone()).collect(),
            updated: self.moves.iter().filter(|(s, _)| *s > since).map(|(_, id)| id.clone()).collect(),
            has_more,
        })
    }

    fn query(&self, folder: &str, when: When, position: usize, limit: usize) -> QueryPage {
        let mut hits: Vec<&Mail> = self
            .mails
            .iter()
            .filter(|m| m.folders.iter().any(|f| f == folder))
            .filter(|m| when.after.is_none_or(|a| m.received >= a))
            .filter(|m| when.before.is_none_or(|b| m.received < b))
            .collect();
        hits.sort_by(|a, b| b.received.cmp(&a.received).then(b.id.cmp(&a.id)));
        QueryPage {
            ids: hits
                .into_iter()
                .skip(position)
                .take(limit)
                .map(|m| m.id.clone())
                .collect(),
        }
    }

    fn get(&self, ids: &[String]) -> Vec<EmailInfo> {
        ids.iter()
            .filter_map(|id| self.mails.iter().find(|m| &m.id == id))
            .map(|m| EmailInfo {
                id: m.id.clone(),
                blob_id: m.blob_id.clone(),
                size: m.bytes.len() as u64,
                received_at: m.received,
                keywords: m.keywords.clone(),
                mailbox_ids: m.folders.clone(),
            })
            .collect()
    }

    fn destroy(&mut self, ids: &[String], refuse: bool) -> (Destroyed, Vec<String>) {
        let mut out = Destroyed::default();
        let mut gone_now = Vec::new();
        for id in ids {
            if refuse {
                out.refused.push((id.clone(), "forbidden".to_string()));
            } else {
                if self.mails.iter().any(|m| &m.id == id) {
                    gone_now.push(id.clone());
                }
                self.mails.retain(|m| &m.id != id);
                out.gone.push(id.clone());
            }
        }
        (out, gone_now)
    }
}

/// An account of the stand-in as the engine sees it.
pub struct FakeJmap {
    stand: Stand,
    login: String,
}

impl FakeJmap {
    fn on<R>(
        &self,
        f: impl FnOnce(&mut Account, &mut Faults) -> Result<R, JmapError>,
    ) -> Result<R, JmapError> {
        self.stand.with(|s| {
            if s.faults.down {
                return Err(JmapError::Down("down".to_string()));
            }
            let account = s.accounts.get_mut(&self.login).ok_or(JmapError::Denied)?;
            f(account, &mut s.faults)
        })
    }
}

impl Jmap for FakeJmap {
    fn max_upload(&self) -> Option<u64> {
        self.stand.with(|s| s.faults.max_upload)
    }

    fn account(&self) -> String {
        self.stand
            .with(|s| s.accounts.get(&self.login).map(|a| a.id.clone()))
            .unwrap_or_default()
    }

    fn folder_for(&mut self, place: &str) -> Result<String, JmapError> {
        self.on(|a, _| {
            let folders = a.folders();
            match place {
                "Inbox" => return Ok(a.inbox.clone()),
                "Spam" => return Ok(a.junk.clone()),
                _ => {}
            }
            if let Some((id, _)) = folders.others.iter().find(|(_, p)| p == place) {
                return Ok(id.clone());
            }
            let mut parent: Option<String> = None;
            for (role, name) in place::steps_of(place).ok_or_else(|| JmapError::Protocol("place".to_string()))? {
                let found = a
                    .folders
                    .iter()
                    .find(|(_, n, r, p)| role.map_or(*n == name && *p == parent, |role| r.as_deref() == Some(role)))
                    .map(|(id, ..)| id.clone());
                parent = Some(found.unwrap_or_else(|| a.make_folder(&name, role, parent.as_deref())));
            }
            parent.ok_or_else(|| JmapError::Protocol("place".to_string()))
        })
    }

    fn import(&mut self, email: &NewEmail) -> Result<String, JmapError> {
        self.on(|a, faults| {
            if faults.uploads_left == Some(0) {
                return Err(JmapError::Quota);
            }
            faults.uploads_left = faults.uploads_left.map(|n| n - 1);
            Ok(a.import(email.bytes, email.folder, email.received_at, email.keywords))
        })
    }

    fn folders(&mut self) -> Result<Folders, JmapError> {
        self.on(|a, _| Ok(a.folders()))
    }

    fn email_state(&mut self) -> Result<String, JmapError> {
        self.on(|a, _| Ok(format!("s{}", a.state)))
    }

    fn changes(&mut self, since: &str, max: usize) -> Result<Changes, JmapError> {
        self.on(|a, _| a.changes(since, max))
    }

    fn query(
        &mut self,
        folder: &str,
        when: When,
        position: usize,
        limit: usize,
    ) -> Result<QueryPage, JmapError> {
        self.on(|a, _| Ok(a.query(folder, when, position, limit)))
    }

    fn get(&mut self, ids: &[String]) -> Result<Vec<EmailInfo>, JmapError> {
        self.on(|a, _| Ok(a.get(ids)))
    }

    fn download(&mut self, blob_id: &str, max: usize) -> Result<Vec<u8>, JmapError> {
        self.on(|a, faults| {
            faults.downloads += 1;
            if faults.broken_downloads {
                return Err(JmapError::Protocol("download-status-500".to_string()));
            }
            if faults.cut_downloads > 0 {
                faults.cut_downloads -= 1;
                return Err(JmapError::Down("io".to_string()));
            }
            let mail = a
                .mails
                .iter()
                .find(|m| m.blob_id == blob_id)
                .ok_or_else(|| JmapError::Protocol("download-status-404".to_string()))?;
            if mail.bytes.len() > max {
                return Err(JmapError::TooLarge);
            }
            Ok(mail.bytes.clone())
        })
    }

    fn destroy(&mut self, ids: &[String], seen: &str) -> Result<Destroyed, JmapError> {
        self.on(|a, faults| {
            faults.destroy_calls += 1;
            if seen != format!("s{}", a.state) {
                return Err(JmapError::StateMismatch);
            }
            let (out, gone) = a.destroy(ids, faults.refuse_destroy);
            faults.destroyed.extend(gone);
            Ok(out)
        })
    }
}

/// Connects the engine to the stand-in without HTTP.
pub struct FakeConnect {
    pub stand: Stand,
}

impl JmapConnect for FakeConnect {
    fn connect(
        &self,
        _base: &str,
        login: &str,
        password: &str,
    ) -> Result<Box<dyn Jmap>, JmapError> {
        self.stand.with(|s| {
            if s.faults.down {
                return Err(JmapError::Down("down".to_string()));
            }
            match s.accounts.get(login) {
                Some(account) if account.password == password => Ok(()),
                _ => Err(JmapError::Denied),
            }
        })?;
        Ok(Box::new(FakeJmap {
            stand: self.stand.clone(),
            login: login.to_string(),
        }))
    }
}

// ---- the same state over HTTP ----

/// One request read off the socket: the method, the path, the headers and the body.
type Request = (String, String, Vec<(String, String)>, Vec<u8>);

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    let (head_end, length) = loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (end + 4, length);
        }
    };
    while data.len() < head_end + length {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
    }
    let head = String::from_utf8_lossy(&data[..head_end - 4]).to_string();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split(' ');
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Some((
        method,
        path,
        headers,
        data[head_end..head_end + length].to_vec(),
    ))
}

fn reply(stream: &mut TcpStream, status: u16, extra: &str, body: &[u8]) {
    let text = match status {
        200 => "OK",
        201 => "Created",
        302 => "Found",
        401 => "Unauthorized",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {text}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn method_call(
    account: &mut Account,
    faults: &mut Faults,
    uploads: &[Vec<u8>],
    name: &str,
    args: &Value,
) -> Value {
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let ids = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let answer = match name {
        "Mailbox/get" => {
            let mut list = vec![
                json!({ "id": account.inbox, "role": "inbox", "name": "Inbox", "parentId": null }),
                json!({ "id": account.junk, "role": "junk", "name": "Junk Mail", "parentId": null }),
                json!({ "id": account.other, "role": "drafts", "name": "Drafts", "parentId": null }),
            ];
            for (id, name, role, parent) in &account.folders {
                list.push(json!({ "id": id, "name": name, "role": role, "parentId": parent }));
            }
            json!({ "list": list })
        }
        "Mailbox/set" => {
            let new = args.get("create").and_then(|c| c.get("r1")).cloned().unwrap_or(Value::Null);
            let part = |key: &str| new.get(key).and_then(Value::as_str).map(str::to_string);
            let id = account.make_folder(&part("name").unwrap_or_default(), part("role").as_deref(), part("parentId").as_deref());
            json!({ "created": { "r1": { "id": id } } })
        }
        "Email/import" => {
            let new = args.get("emails").and_then(|c| c.get("r1")).cloned().unwrap_or(Value::Null);
            let keys = |key: &str| -> Vec<String> {
                new.get(key).and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default()
            };
            let blob = new.get("blobId").and_then(Value::as_str).unwrap_or("");
            let bytes = blob.strip_prefix("up").and_then(|n| n.parse::<usize>().ok()).and_then(|n| uploads.get(n).cloned());
            let received = new.get("receivedAt").and_then(Value::as_str).and_then(parse_utc).unwrap_or(0);
            match (bytes, keys("mailboxIds").first()) {
                (Some(bytes), Some(folder)) => {
                    let id = account.import(&bytes, folder, received, &keys("keywords"));
                    json!({ "created": { "r1": { "id": id } } })
                }
                _ => json!({ "notCreated": { "r1": { "type": "invalidProperties" } } }),
            }
        }
        "Email/get" => {
            let wanted = ids(args.get("ids"));
            let list: Vec<Value> = account
                .get(&wanted)
                .iter()
                .map(|m| {
                    let keywords: serde_json::Map<String, Value> = m.keywords.iter().map(|k| (k.clone(), Value::Bool(true))).collect();
                    let boxes: serde_json::Map<String, Value> = m.mailbox_ids.iter().map(|k| (k.clone(), Value::Bool(true))).collect();
                    json!({ "id": m.id, "blobId": m.blob_id, "size": m.size, "receivedAt": format_utc(m.received_at), "keywords": keywords, "mailboxIds": boxes })
                })
                .collect();
            json!({ "state": format!("s{}", account.state), "list": list, "notFound": [] })
        }
        "Email/changes" => match account.changes(
            &text("sinceState"),
            args.get("maxChanges")
                .and_then(Value::as_u64)
                .map_or(50, |n| usize::try_from(n).unwrap_or(50)),
        ) {
            Ok(c) => {
                json!({ "oldState": text("sinceState"), "newState": c.new_state, "hasMoreChanges": c.has_more, "created": c.created, "updated": c.updated, "destroyed": [] })
            }
            Err(_) => return json!(["error", { "type": "cannotCalculateChanges" }, "c1"]),
        },
        "Email/query" => {
            let filter = args.get("filter").cloned().unwrap_or(Value::Null);
            let when = When {
                after: filter
                    .get("after")
                    .and_then(Value::as_str)
                    .and_then(parse_utc),
                before: filter
                    .get("before")
                    .and_then(Value::as_str)
                    .and_then(parse_utc),
            };
            let folder = filter
                .get("inMailbox")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let position = args
                .get("position")
                .and_then(Value::as_u64)
                .map_or(0, |n| usize::try_from(n).unwrap_or(0));
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .map_or(50, |n| usize::try_from(n).unwrap_or(50));
            json!({ "ids": account.query(&folder, when, position, limit).ids })
        }
        "Email/set" => {
            faults.destroy_calls += 1;
            if text("ifInState") != format!("s{}", account.state) {
                return json!(["error", { "type": "stateMismatch" }, "c1"]);
            }
            let wanted = ids(args.get("destroy"));
            let (out, gone) = account.destroy(&wanted, faults.refuse_destroy);
            faults.destroyed.extend(gone);
            let refused: serde_json::Map<String, Value> = out
                .refused
                .iter()
                .map(|(id, kind)| (id.clone(), json!({ "type": kind })))
                .collect();
            json!({ "destroyed": out.gone, "notDestroyed": refused })
        }
        _ => return json!(["error", { "type": "unknownMethod" }, "c1"]),
    };
    json!([name, answer, "c1"])
}

fn handle(stand: &Stand, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Some((method, path, headers, body)) = read_request(&mut stream) else {
        return;
    };
    let auth = headers
        .iter()
        .find(|(k, _)| k == "authorization")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let Some(credentials) = auth
        .strip_prefix("Basic ")
        .and_then(|b| STANDARD.decode(b).ok())
        .and_then(|b| String::from_utf8(b).ok())
    else {
        return reply(&mut stream, 401, "", b"");
    };
    let (login, password) = credentials.split_once(':').unwrap_or(("", ""));
    let allowed = stand.with(|s| {
        s.accounts
            .get(login)
            .is_some_and(|a| a.password == password)
    });
    if !allowed {
        return reply(&mut stream, 401, "", b"");
    }
    let login = login.to_string();
    if stand.with(|s| s.faults.down) {
        return;
    }
    if method == "GET" && path == "/.well-known/jmap" {
        reply(
            &mut stream,
            302,
            "Location: http://stalwart.example/jmap/session\r\n",
            b"",
        );
    } else if method == "GET" && path == "/jmap/session" {
        let account = stand.with(|s| s.accounts.get(&login).map(|a| a.id.clone()).unwrap_or_default());
        let session = json!({
            "capabilities": { "urn:ietf:params:jmap:core": { "maxObjectsInGet": 50, "maxSizeUpload": 50_000_000 } },
            "primaryAccounts": { "urn:ietf:params:jmap:mail": account },
            "apiUrl": "http://stalwart.example/jmap/api",
            "downloadUrl": "http://stalwart.example/jmap/download/{accountId}/{blobId}/{name}?accept={type}",
            "uploadUrl": "http://stalwart.example/jmap/upload/{accountId}/",
        });
        reply(
            &mut stream,
            200,
            "Content-Type: application/json\r\n",
            session.to_string().as_bytes(),
        );
    } else if method == "POST" && path == "/jmap/api" {
        let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let call = request
            .get("methodCalls")
            .and_then(|c| c.get(0))
            .cloned()
            .unwrap_or(Value::Null);
        let name = call
            .get(0)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let args = call.get(1).cloned().unwrap_or(Value::Null);
        let answer = stand.with(|s| {
            let faults = &mut s.faults;
            let uploads = &s.uploads;
            s.accounts
                .get_mut(&login)
                .map(|a| method_call(a, faults, uploads, &name, &args))
        });
        let answer = answer.unwrap_or(Value::Null);
        reply(
            &mut stream,
            200,
            "Content-Type: application/json\r\n",
            json!({ "methodResponses": [answer], "sessionState": "x" })
                .to_string()
                .as_bytes(),
        );
    } else if method == "POST" && path.starts_with("/jmap/upload/") {
        let blob = stand.with(|s| {
            if s.faults.uploads_left == Some(0) {
                return None;
            }
            s.faults.uploads_left = s.faults.uploads_left.map(|n| n - 1);
            s.uploads.push(body.clone());
            Some(format!("up{}", s.uploads.len() - 1))
        });
        let Some(blob) = blob else {
            return reply(&mut stream, 429, "", b"");
        };
        reply(
            &mut stream,
            201,
            "Content-Type: application/json\r\n",
            json!({ "blobId": blob, "size": body.len() }).to_string().as_bytes(),
        );
    } else if method == "GET" && path.starts_with("/jmap/download/a") {
        let blob = path
            .trim_start_matches("/jmap/download/")
            .split('/')
            .nth(1)
            .unwrap_or("")
            .to_string();
        let found = stand.with(|s| {
            s.faults.downloads += 1;
            if s.faults.broken_downloads {
                return Err(500u16);
            }
            if s.faults.cut_downloads > 0 {
                s.faults.cut_downloads -= 1;
                return Err(0);
            }
            s.accounts
                .get(&login)
                .and_then(|a| a.mails.iter().find(|m| m.blob_id == blob))
                .map(|m| m.bytes.clone())
                .ok_or(404u16)
        });
        match found {
            Ok(bytes) => reply(&mut stream, 200, "Content-Type: message/rfc822\r\n", &bytes),
            // A cut download: the head promises more than the body holds.
            Err(0) => {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\nhalf",
                );
            }
            Err(code) => reply(&mut stream, code, "", b""),
        }
    } else {
        reply(&mut stream, 404, "", b"");
    }
}

/// Answers the real HTTP client for the rest of the test process. Returns the base address.
///
/// # Panics
///
/// When no loopback port can be bound.
#[must_use]
pub fn serve(stand: &Stand) -> (String, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stand = stand.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            handle(&stand, stream);
        }
    });
    (format!("http://{addr}"), addr)
}
