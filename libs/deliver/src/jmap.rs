//! The part of JMAP (RFC 8620 and 8621) that `azdrive deliver` needs, behind a trait so the engine
//! runs against a stand-in. [`HttpJmap`] speaks it to Stalwart on this computer.
//!
//! Stalwart is the source of truth: the program reads, and only destroys a message when the rules
//! of the engine say so. Everything that comes back is untrusted: ids and sizes are capped, a page
//! is at most [`PAGE`] ids, a blob at most the caller's cap.

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::{
    http::{self, HttpError, Reply, Target},
    place,
    time::{format_utc, parse_utc},
};

/// Ids in one page of a query or a get.
pub const PAGE: usize = 50;
/// Ids in one page of a query that only lists ids.
pub const QUERY_PAGE: usize = 500;
/// The longest id or state that is accepted.
pub const MAX_ID_CHARS: usize = 255;
/// The most bytes of a JSON answer.
pub const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
/// How long one read or write of a request may take.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The most redirects one request follows.
const MAX_REDIRECTS: usize = 3;

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";

/// Why a call did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JmapError {
    /// Stalwart did not answer, or the connection broke.
    Down(String),
    /// The login or the password is not accepted.
    Denied,
    /// Stalwart cannot say what changed since this state: look at the mailbox again.
    CannotCalculateChanges,
    /// The mailbox changed since it was looked at: nothing was done.
    StateMismatch,
    /// Stalwart takes no more uploads of this account in this hour.
    Quota,
    /// An answer that is not what JMAP says (the reason).
    Protocol(String),
    /// A blob or an answer over its cap.
    TooLarge,
}

impl JmapError {
    /// A stable code.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            JmapError::Down(_) => "jmap-down".to_string(),
            JmapError::Denied => "jmap-denied".to_string(),
            JmapError::CannotCalculateChanges => "jmap-cannot-calculate-changes".to_string(),
            JmapError::StateMismatch => "jmap-state-mismatch".to_string(),
            JmapError::Quota => "jmap-quota".to_string(),
            JmapError::Protocol(why) => format!("jmap-protocol:{why}"),
            JmapError::TooLarge => "jmap-too-large".to_string(),
        }
    }
}

impl From<HttpError> for JmapError {
    fn from(e: HttpError) -> JmapError {
        match e {
            HttpError::TooLarge(_) => JmapError::TooLarge,
            HttpError::Protocol(why) => JmapError::Protocol(why.to_string()),
            other => JmapError::Down(other.code()),
        }
    }
}

/// The most folders of an account that are read.
pub const MAX_FOLDERS: usize = 1000;

/// The folders of an account that are read: all but the drafts and the trash (and what is inside them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folders {
    pub inbox: Option<String>,
    pub junk: Option<String>,
    /// The other folders: the id and the path as [`crate::place`] writes it (`Sent`, `Projects/2026`).
    pub others: Vec<(String, String)>,
}

impl Folders {
    /// Every folder that is read, the Inbox first.
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.inbox
            .iter()
            .chain(self.junk.iter())
            .chain(self.others.iter().map(|(id, _)| id))
    }

    /// Whether a message in these folders is in the Inbox or the Junk folder: the two the rule deletes from.
    #[must_use]
    pub fn is_incoming(&self, ids: &[String]) -> bool {
        self.inbox
            .iter()
            .chain(self.junk.iter())
            .any(|f| ids.contains(f))
    }

    /// Whether it is in those two and in no other folder: only then the rule deletes it. A person who files a
    /// message, or throws it away, has decided about it.
    #[must_use]
    pub fn is_only_incoming(&self, ids: &[String]) -> bool {
        !ids.is_empty() && ids.iter().all(|id| self.is_incoming(std::slice::from_ref(id)))
    }

    /// The path of the first other folder among `ids`.
    #[must_use]
    pub fn place_of(&self, ids: &[String]) -> Option<&str> {
        self.others
            .iter()
            .find(|(id, _)| ids.contains(id))
            .map(|(_, place)| place.as_str())
    }
}

/// A message that is put back into an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEmail<'a> {
    pub bytes: &'a [u8],
    /// The id of the folder it goes to.
    pub folder: &'a str,
    pub received_at: u64,
    pub keywords: &'a [String],
}

/// What one message is, without its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailInfo {
    pub id: String,
    pub blob_id: String,
    pub size: u64,
    /// Seconds since 1970.
    pub received_at: u64,
    pub keywords: Vec<String>,
    pub mailbox_ids: Vec<String>,
}

/// What `Email/changes` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes {
    pub new_state: String,
    pub created: Vec<String>,
    /// Moved, or with other flags.
    pub updated: Vec<String>,
    pub has_more: bool,
}

/// A time window of a query, in seconds since 1970: `after` is the first second that counts,
/// `before` the first that does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct When {
    pub after: Option<u64>,
    pub before: Option<u64>,
}

/// A page of ids of a query, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryPage {
    pub ids: Vec<String>,
}

/// What `Email/set` did with a list of ids to destroy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Destroyed {
    /// Gone (destroyed now, or not found: it was gone already).
    pub gone: Vec<String>,
    /// Refused, with the type Stalwart named.
    pub refused: Vec<(String, String)>,
}

/// One logged-in account.
pub trait Jmap {
    /// The id Stalwart gives the account. A mailbox that was deleted and made again is another account.
    fn account(&self) -> String;

    /// The most bytes of one upload, as the server says; `None` when it does not say.
    fn max_upload(&self) -> Option<u64>;

    /// The folders of the account that are read.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    fn folders(&mut self) -> Result<Folders, JmapError>;

    /// The state of the account's messages now.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    fn email_state(&mut self) -> Result<String, JmapError>;

    /// The messages created since `since`, at most `max` of them.
    ///
    /// # Errors
    ///
    /// [`JmapError::CannotCalculateChanges`] when `since` is too old, otherwise [`JmapError`].
    fn changes(&mut self, since: &str, max: usize) -> Result<Changes, JmapError>;

    /// Ids of the messages in `folder` that arrived in the window `when`, newest first, `limit`
    /// of them from `position`.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    fn query(
        &mut self,
        folder: &str,
        when: When,
        position: usize,
        limit: usize,
    ) -> Result<QueryPage, JmapError>;

    /// The messages with these ids (at most [`PAGE`]); one that does not exist is left out.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    fn get(&mut self, ids: &[String]) -> Result<Vec<EmailInfo>, JmapError>;

    /// The bytes of a message, at most `max`.
    ///
    /// # Errors
    ///
    /// [`JmapError::TooLarge`] over the cap, otherwise [`JmapError`].
    fn download(&mut self, blob_id: &str, max: usize) -> Result<Vec<u8>, JmapError>;

    /// Destroys these messages (at most [`PAGE`]), only when nothing changed since the state `seen`.
    ///
    /// # Errors
    ///
    /// [`JmapError::StateMismatch`] when something did, otherwise [`JmapError`].
    fn destroy(&mut self, ids: &[String], seen: &str) -> Result<Destroyed, JmapError>;

    /// The id of the folder `place` (a path as [`crate::place`] writes it), made if it is not there.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    fn folder_for(&mut self, place: &str) -> Result<String, JmapError>;

    /// Puts a message into the account as it is, with its time and its keywords. Returns its id.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    fn import(&mut self, email: &NewEmail) -> Result<String, JmapError>;
}

/// Makes a [`Jmap`] for one mailbox of the rule file.
pub trait JmapConnect {
    /// `base` is the `jmap` address of the rule file.
    ///
    /// # Errors
    ///
    /// [`JmapError::Down`] when Stalwart is not there, [`JmapError::Denied`] for a wrong password.
    fn connect(&self, base: &str, login: &str, password: &str) -> Result<Box<dyn Jmap>, JmapError>;
}

/// The real thing: JMAP over HTTP to a loopback address.
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpConnect;

impl JmapConnect for HttpConnect {
    fn connect(&self, base: &str, login: &str, password: &str) -> Result<Box<dyn Jmap>, JmapError> {
        let mut jmap = HttpJmap::new(base, login, password)?;
        jmap.open_session()?;
        Ok(Box::new(jmap))
    }
}

/// A logged-in session at Stalwart.
#[derive(Debug)]
pub struct HttpJmap {
    base: Target,
    base_text: String,
    auth: String,
    account_id: String,
    api_path: String,
    download_template: String,
    upload_template: String,
    max_get: usize,
    max_upload: Option<u64>,
}

/// A folder as `Mailbox/get` lists it.
struct Listed {
    id: String,
    role: String,
    name: String,
    parent: Option<String>,
}

fn string_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.chars().count() <= MAX_ID_CHARS)
}

fn strings_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty() && s.chars().count() <= MAX_ID_CHARS)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The path and query of an absolute URL (or of a path), so a name Stalwart knows itself by
/// (`https://mail.example.org/jmap/`) is reached at the loopback address instead.
fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, after)| after);
    let start = if url.contains("://") {
        rest.find('/').unwrap_or(rest.len())
    } else {
        0
    };
    let tail = rest.get(start..).unwrap_or("");
    if tail.is_empty() {
        "/".to_string()
    } else {
        tail.to_string()
    }
}

impl HttpJmap {
    /// A session object for `base`; nothing is sent yet.
    ///
    /// # Errors
    ///
    /// [`JmapError::Protocol`] when `base` is not a loopback address.
    pub fn new(base: &str, login: &str, password: &str) -> Result<HttpJmap, JmapError> {
        let target =
            http::parse_url(base).map_err(|_| JmapError::Protocol("not-loopback".to_string()))?;
        Ok(HttpJmap {
            base: target,
            base_text: base.trim_end_matches('/').to_string(),
            auth: format!("Basic {}", STANDARD.encode(format!("{login}:{password}"))),
            account_id: String::new(),
            api_path: String::new(),
            download_template: String::new(),
            upload_template: String::new(),
            max_get: PAGE,
            max_upload: None,
        })
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        max_body: usize,
    ) -> Result<Reply, JmapError> {
        self.send_as(method, path, "application/json", body, max_body)
    }

    fn send_as(
        &self,
        method: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
        max_body: usize,
    ) -> Result<Reply, JmapError> {
        let mut path = path.to_string();
        for _ in 0..=MAX_REDIRECTS {
            let target = Target {
                addr: self.base.addr,
                host: self.base.host.clone(),
                path: path.clone(),
            };
            let mut headers = vec![("Authorization".to_string(), self.auth.clone())];
            if method == "POST" {
                headers.push(("Content-Type".to_string(), content_type.to_string()));
            }
            let reply = http::send(&target, method, &headers, body, max_body, REQUEST_TIMEOUT)?;
            match reply.status {
                301 | 302 | 303 | 307 | 308 => {
                    let Some(location) = reply.header("location") else {
                        return Err(JmapError::Protocol("redirect".to_string()));
                    };
                    path = path_of(location);
                }
                401 | 403 => return Err(JmapError::Denied),
                _ => return Ok(reply),
            }
        }
        Err(JmapError::Protocol("redirects".to_string()))
    }

    /// Reads the session resource: the account, the API address and the download address.
    ///
    /// # Errors
    ///
    /// [`JmapError`].
    pub fn open_session(&mut self) -> Result<(), JmapError> {
        let reply = self.send("GET", "/.well-known/jmap", &[], MAX_JSON_BYTES)?;
        if reply.status != 200 {
            return Err(JmapError::Protocol(format!(
                "session-status-{}",
                reply.status
            )));
        }
        let session: Value = serde_json::from_slice(&reply.body)
            .map_err(|_| JmapError::Protocol("session-json".to_string()))?;
        let account = session
            .get("primaryAccounts")
            .and_then(|a| string_at(a, MAIL))
            .ok_or_else(|| JmapError::Protocol("no-mail-account".to_string()))?;
        self.account_id = account.to_string();
        self.api_path = path_of(
            string_at(&session, "apiUrl")
                .ok_or_else(|| JmapError::Protocol("no-api-url".to_string()))?,
        );
        self.download_template = path_of(
            string_at(&session, "downloadUrl")
                .ok_or_else(|| JmapError::Protocol("no-download-url".to_string()))?,
        );
        self.upload_template = string_at(&session, "uploadUrl")
            .map(path_of)
            .unwrap_or_default();
        let limit = |name: &str| {
            session
                .get("capabilities")
                .and_then(|c| c.get(CORE))
                .and_then(|c| c.get(name))
                .and_then(Value::as_u64)
        };
        self.max_upload = limit("maxSizeUpload");
        self.max_get = limit("maxObjectsInGet")
            .map_or(PAGE, |n| usize::try_from(n).unwrap_or(PAGE).clamp(1, PAGE));
        Ok(())
    }

    /// One method call; the answer is its arguments.
    fn call(&self, name: &str, args: Value) -> Result<Value, JmapError> {
        let body = json!({ "using": [CORE, MAIL], "methodCalls": [[name, args, "c1"]] });
        let bytes =
            serde_json::to_vec(&body).map_err(|_| JmapError::Protocol("request".to_string()))?;
        let reply = self.send("POST", &self.api_path, &bytes, MAX_JSON_BYTES)?;
        if reply.status != 200 {
            return Err(JmapError::Protocol(format!("status-{}", reply.status)));
        }
        let answer: Value = serde_json::from_slice(&reply.body)
            .map_err(|_| JmapError::Protocol("json".to_string()))?;
        let first = answer
            .get("methodResponses")
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .and_then(Value::as_array)
            .ok_or_else(|| JmapError::Protocol("no-response".to_string()))?;
        let kind = first.first().and_then(Value::as_str).unwrap_or("");
        let arguments = first.get(1).cloned().unwrap_or(Value::Null);
        if kind == "error" {
            return Err(match arguments.get("type").and_then(Value::as_str) {
                Some("cannotCalculateChanges") => JmapError::CannotCalculateChanges,
                Some("stateMismatch") => JmapError::StateMismatch,
                Some("forbidden" | "unauthorized") => JmapError::Denied,
                Some(other) => JmapError::Protocol(format!(
                    "error:{}",
                    other.chars().take(40).collect::<String>()
                )),
                None => JmapError::Protocol("error".to_string()),
            });
        }
        if kind != name {
            return Err(JmapError::Protocol("wrong-method".to_string()));
        }
        Ok(arguments)
    }

    fn listed(&self) -> Result<Vec<Listed>, JmapError> {
        let answer = self.call(
            "Mailbox/get",
            json!({ "accountId": self.account_id, "properties": ["id", "role", "name", "parentId"] }),
        )?;
        Ok(answer
            .get("list")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .take(MAX_FOLDERS)
            .filter_map(|mailbox| {
                Some(Listed {
                    id: string_at(mailbox, "id")?.to_string(),
                    role: string_at(mailbox, "role").unwrap_or("").to_string(),
                    name: string_at(mailbox, "name").unwrap_or("").to_string(),
                    parent: string_at(mailbox, "parentId").map(str::to_string),
                })
            })
            .collect())
    }

    /// What a `/set` or `/import` answered for the object it was asked to create as `r1`.
    fn created(answer: &Value) -> Result<String, JmapError> {
        if let Some(id) = answer
            .get("created")
            .and_then(|c| c.get("r1"))
            .and_then(|r| string_at(r, "id"))
        {
            return Ok(id.to_string());
        }
        let refused = answer.get("notCreated").and_then(|c| c.get("r1"));
        if let Some(id) = refused.and_then(|r| string_at(r, "existingId")) {
            return Ok(id.to_string());
        }
        let kind = refused.and_then(|r| string_at(r, "type")).unwrap_or("none");
        Err(JmapError::Protocol(format!(
            "not-created:{}",
            kind.chars().take(40).collect::<String>()
        )))
    }
}

/// The paths of the folders that are read, from what the server listed.
fn folders_of(listed: &[Listed]) -> Folders {
    let by_id: std::collections::HashMap<&str, &Listed> =
        listed.iter().map(|l| (l.id.as_str(), l)).collect();
    let mut folders = Folders::default();
    for folder in listed {
        match folder.role.as_str() {
            "inbox" => folders.inbox = Some(folder.id.clone()),
            "junk" => folders.junk = Some(folder.id.clone()),
            _ => {
                // the folder and the ones it is in, the outermost last
                let mut chain = vec![folder];
                while let Some(parent) = chain
                    .last()
                    .and_then(|l| l.parent.as_deref())
                    .and_then(|id| by_id.get(id))
                {
                    if chain.len() >= place::MAX_DEPTH {
                        break;
                    }
                    chain.push(parent);
                }
                if chain.iter().any(|l| matches!(l.role.as_str(), "drafts" | "trash")) {
                    continue;
                }
                let names: Vec<(&str, &str)> = chain
                    .iter()
                    .rev()
                    .map(|l| (l.role.as_str(), l.name.as_str()))
                    .collect();
                if let Some(path) = place::path_of(&names) {
                    folders.others.push((folder.id.clone(), path));
                }
            }
        }
    }
    folders.others.sort_by(|a, b| a.1.cmp(&b.1));
    folders
}

impl Jmap for HttpJmap {
    fn max_upload(&self) -> Option<u64> {
        self.max_upload
    }

    fn account(&self) -> String {
        self.account_id.clone()
    }

    fn folders(&mut self) -> Result<Folders, JmapError> {
        Ok(folders_of(&self.listed()?))
    }

    fn email_state(&mut self) -> Result<String, JmapError> {
        let answer = self.call(
            "Email/get",
            json!({ "accountId": self.account_id, "ids": [], "properties": ["id"] }),
        )?;
        string_at(&answer, "state")
            .map(str::to_string)
            .ok_or_else(|| JmapError::Protocol("no-state".to_string()))
    }

    fn changes(&mut self, since: &str, max: usize) -> Result<Changes, JmapError> {
        let answer = self.call(
            "Email/changes",
            json!({ "accountId": self.account_id, "sinceState": since, "maxChanges": max.max(1) }),
        )?;
        Ok(Changes {
            new_state: string_at(&answer, "newState")
                .ok_or_else(|| JmapError::Protocol("no-new-state".to_string()))?
                .to_string(),
            created: answer.get("created").map(strings_of).unwrap_or_default(),
            updated: answer.get("updated").map(strings_of).unwrap_or_default(),
            has_more: answer
                .get("hasMoreChanges")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    fn query(
        &mut self,
        folder: &str,
        when: When,
        position: usize,
        limit: usize,
    ) -> Result<QueryPage, JmapError> {
        let mut filter = json!({ "inMailbox": folder });
        if let Some(map) = filter.as_object_mut() {
            if let Some(at) = when.before {
                map.insert("before".to_string(), Value::String(format_utc(at)));
            }
            if let Some(at) = when.after {
                map.insert("after".to_string(), Value::String(format_utc(at)));
            }
        }
        let answer = self.call(
            "Email/query",
            json!({
                "accountId": self.account_id,
                "filter": filter,
                "sort": [{ "property": "receivedAt", "isAscending": false }],
                "position": position,
                "limit": limit.clamp(1, QUERY_PAGE),
            }),
        )?;
        Ok(QueryPage {
            ids: answer.get("ids").map(strings_of).unwrap_or_default(),
        })
    }

    fn get(&mut self, ids: &[String]) -> Result<Vec<EmailInfo>, JmapError> {
        let mut items = Vec::new();
        // a server that gives fewer at once is asked more often: an id that is left out counts as gone
        for ids in ids.chunks(self.max_get.max(1)) {
            let answer = self.call(
                "Email/get",
                json!({
                    "accountId": self.account_id,
                    "ids": ids,
                    "properties": ["id", "blobId", "size", "receivedAt", "keywords", "mailboxIds"],
                }),
            )?;
            items.extend(answer.get("list").and_then(Value::as_array).cloned().unwrap_or_default());
        }
        let mut out = Vec::new();
        for item in &items {
            let (Some(id), Some(blob_id)) = (string_at(item, "id"), string_at(item, "blobId"))
            else {
                continue;
            };
            let received_at = item
                .get("receivedAt")
                .and_then(Value::as_str)
                .and_then(parse_utc)
                .unwrap_or(0);
            let keywords = item
                .get("keywords")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter(|(_, v)| v.as_bool() == Some(true))
                        .map(|(k, _)| k.clone())
                        .collect()
                })
                .unwrap_or_default();
            let mailbox_ids = item
                .get("mailboxIds")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter(|(_, v)| v.as_bool() == Some(true))
                        .map(|(k, _)| k.clone())
                        .collect()
                })
                .unwrap_or_default();
            out.push(EmailInfo {
                id: id.to_string(),
                blob_id: blob_id.to_string(),
                size: item.get("size").and_then(Value::as_u64).unwrap_or(0),
                received_at,
                keywords,
                mailbox_ids,
            });
        }
        Ok(out)
    }

    fn download(&mut self, blob_id: &str, max: usize) -> Result<Vec<u8>, JmapError> {
        if blob_id.is_empty()
            || blob_id
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        {
            return Err(JmapError::Protocol("blob-id".to_string()));
        }
        let path = self
            .download_template
            .replace("{accountId}", &self.account_id)
            .replace("{blobId}", blob_id)
            .replace("{type}", "message%2Frfc822")
            .replace("{name}", "message.eml");
        let reply = self.send("GET", &path, &[], max)?;
        if reply.status == 429 {
            return Err(JmapError::Down("download-status-429".to_string()));
        }
        if reply.status != 200 {
            return Err(JmapError::Protocol(format!(
                "download-status-{}",
                reply.status
            )));
        }
        Ok(reply.body)
    }

    fn destroy(&mut self, ids: &[String], seen: &str) -> Result<Destroyed, JmapError> {
        let ids: Vec<&String> = ids.iter().take(PAGE).collect();
        if ids.is_empty() {
            return Ok(Destroyed::default());
        }
        let answer = self.call(
            "Email/set",
            json!({ "accountId": self.account_id, "ifInState": seen, "destroy": ids }),
        )?;
        let mut out = Destroyed {
            gone: answer.get("destroyed").map(strings_of).unwrap_or_default(),
            refused: Vec::new(),
        };
        if let Some(map) = answer.get("notDestroyed").and_then(Value::as_object) {
            for (id, why) in map {
                let kind = why
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                if kind == "notFound" {
                    out.gone.push(id.clone());
                } else {
                    out.refused.push((id.clone(), kind));
                }
            }
        }
        Ok(out)
    }

    fn folder_for(&mut self, place: &str) -> Result<String, JmapError> {
        let steps = place::steps_of(place).ok_or_else(|| JmapError::Protocol("place".to_string()))?;
        let mut parent: Option<String> = None;
        for (role, name) in steps {
            let listed = self.listed()?;
            let found = listed.iter().find(|l| {
                role.map_or(l.name == name && l.parent == parent, |role| l.role == role)
            });
            let id = match found {
                Some(folder) => folder.id.clone(),
                None => {
                    let answer = self.call(
                        "Mailbox/set",
                        json!({ "accountId": self.account_id, "create": { "r1": { "name": name, "parentId": parent, "role": role } } }),
                    )?;
                    Self::created(&answer)?
                }
            };
            parent = Some(id);
        }
        parent.ok_or_else(|| JmapError::Protocol("place".to_string()))
    }

    fn import(&mut self, email: &NewEmail) -> Result<String, JmapError> {
        if self.upload_template.is_empty() {
            return Err(JmapError::Protocol("no-upload-url".to_string()));
        }
        let path = self
            .upload_template
            .replace("{accountId}", &self.account_id);
        let reply = self.send_as("POST", &path, "message/rfc822", email.bytes, MAX_JSON_BYTES)?;
        if reply.status == 429 {
            return Err(JmapError::Quota);
        }
        if reply.status >= 500 {
            return Err(JmapError::Down(format!("upload-status-{}", reply.status)));
        }
        if !matches!(reply.status, 200 | 201) {
            return Err(JmapError::Protocol(format!("upload-status-{}", reply.status)));
        }
        let uploaded: Value = serde_json::from_slice(&reply.body)
            .map_err(|_| JmapError::Protocol("upload-json".to_string()))?;
        let blob = string_at(&uploaded, "blobId")
            .ok_or_else(|| JmapError::Protocol("no-blob-id".to_string()))?;
        let keywords: serde_json::Map<String, Value> = email
            .keywords
            .iter()
            .filter(|k| valid_keyword(k))
            .map(|k| (k.to_ascii_lowercase(), Value::Bool(true)))
            .collect();
        let answer = self.call(
            "Email/import",
            json!({
                "accountId": self.account_id,
                "emails": { "r1": {
                    "blobId": blob,
                    "mailboxIds": { email.folder: true },
                    "keywords": keywords,
                    "receivedAt": format_utc(email.received_at),
                } },
            }),
        )?;
        Self::created(&answer)
    }
}

/// Whether RFC 8621 takes `text` as a keyword (section 4.1.1).
fn valid_keyword(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 255
        && text.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(b, b'(' | b')' | b'{' | b']' | b'%' | b'*' | b'"' | b'\\')
        })
}

impl HttpJmap {
    /// The loopback address this session talks to, for a message.
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base_text
    }
}
