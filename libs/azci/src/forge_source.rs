//! The server that holds a repository, seen as four questions: who owns it, who opened a pull request, what stands at a commit, and may this
//! status stand there too. GitHub, GitLab and Forgejo (and Gitea) answer them over REST; plain git answers none of them.
//!
//! The token comes from the secret store of this machine and needs the right to set a commit status and nothing more: `Commit statuses: read and
//! write` for a fine-grained token of GitHub, `write:repository` on Forgejo, `api` with the role Developer on GitLab. Without a token GitHub is
//! asked through the `gh` that the person is logged in with. A token is in a header only: never in an argument, an address or a message.
//!
//! A server is found by its name (github.com, gitlab.com, codeberg.org) or by a table of `ci.toml` in the azci folder:
//!
//! ```toml
//! [forge."git.example.org"]
//! kind = "forgejo"     # github, gitlab or forgejo
//! classical = true     # it takes no hybrid key exchange yet: allow the older one for this host
//! logs = "https://ci.example.org/{run}"   # where a person can read the logs of a run; without it a status has no link
//! ```

use std::cell::RefCell;

use azlin_secrets::Zeroizing;
use serde_json::{json, Value};

use crate::{
    ci_watch::{account_is_fine, Account, Author},
    https::{Call, Client, Reply},
    loopback,
};

/// An answer larger than this is not read.
const MOST_ANSWER: u64 = 8 << 20;
const SECONDS: u64 = 30;
/// The names of the servers whose kind is known.
static KNOWN: [(&str, Kind); 4] = [("github.com", Kind::GitHub), ("gitlab.com", Kind::GitLab), ("codeberg.org", Kind::Forgejo), ("gitea.com", Kind::Forgejo)];
/// GitHub's servers offer no hybrid key exchange (looked at on 22 December 2026).
static CLASSICAL: [&str; 1] = ["github.com"];
static CLASSICAL_REASON: &str = "the server of the repository offers no hybrid key exchange";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    GitHub,
    GitLab,
    Forgejo,
}

impl Kind {
    pub fn parse(word: &str) -> Option<Kind> {
        match word.to_ascii_lowercase().as_str() {
            "github" => Some(Kind::GitHub),
            "gitlab" => Some(Kind::GitLab),
            "forgejo" | "gitea" => Some(Kind::Forgejo),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::GitHub => "GitHub",
            Kind::GitLab => "GitLab",
            Kind::Forgejo => "Forgejo",
        }
    }

    /// The refs of the pull requests, for `git ls-remote`.
    pub fn pull_refs(self) -> &'static str {
        match self {
            Kind::GitLab => "refs/merge-requests/*/head",
            Kind::GitHub | Kind::Forgejo => "refs/pull/*/head",
        }
    }

    /// The longest description the server keeps.
    fn longest_text(self) -> usize {
        match self {
            Kind::GitHub => 140,
            Kind::GitLab | Kind::Forgejo => 255,
        }
    }
}

/// The host and the path (`owner/name`, on GitLab also `group/subgroup/name`) from the address of a repository. A name or a token in front of
/// the host is dropped.
pub fn place_of(url: &str) -> Option<(String, String)> {
    let (scheme, address) = url.split_once("://").map_or((None, url), |(scheme, rest)| (Some(scheme), rest));
    if scheme.is_some_and(|scheme| !["https", "http", "ssh", "git"].contains(&scheme)) {
        return None;
    }
    let (server, path) = match scheme {
        Some(_) => address.split_once('/')?,
        // `git@host:owner/name`
        None => address.split_once(':')?,
    };
    let host = server.rsplit_once('@').map_or(server, |(_, host)| host).to_ascii_lowercase();
    // the port of ssh is not one of the pages
    let host = if scheme == Some("ssh") { host.split(':').next().unwrap_or("").to_string() } else { host };
    let host_fits = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || "-.:".contains(c)) && !host.starts_with(['-', '.', ':']);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let part_fits = |part: &str| !part.is_empty() && !part.starts_with(['-', '.']) && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let path_fits = path.contains('/') && path.split('/').all(part_fits);
    (host_fits && path_fits).then(|| (host, path.to_string()))
}

/// The number of the pull request that a ref is the head of.
pub fn number_of(reference: &str) -> Option<u64> {
    let rest = reference.strip_prefix("refs/pull/").or_else(|| reference.strip_prefix("refs/merge-requests/"))?;
    rest.strip_suffix("/head").filter(|number| number.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

/// The repository on its server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub kind: Kind,
    /// With the port, when the address names one.
    pub host: String,
    /// `owner/name`; on GitLab also `group/subgroup/name`.
    pub path: String,
    /// `http://` is for this machine only.
    plain: bool,
    classical: bool,
    /// Where the logs of a run can be looked at: `https://ci.example.org/{run}`.
    pub logs: Option<String>,
}

impl Place {
    /// The place that the address of a remote names. `Err` says why there is none: then nothing is reported.
    pub fn of(address: &str, settings: &str) -> Result<Place, String> {
        let shown = crate::ci_watch::without_login(address);
        let (host, path) = place_of(address).ok_or_else(|| format!("{shown} is no repository on a server"))?;
        let plain = address.starts_with("http://");
        if plain && !loopback::this_machine(&format!("http://{host}/")) {
            return Err(format!("{shown}: a server is asked over https only"));
        }
        let table = settings.parse::<toml::Table>().unwrap_or_default();
        let named = table.get("forge").and_then(toml::Value::as_table).and_then(|forges| forges.get(&host)).and_then(toml::Value::as_table);
        let kind = match named.and_then(|row| row.get("kind")).and_then(toml::Value::as_str) {
            Some(word) => Some(Kind::parse(word).ok_or_else(|| format!("ci.toml [forge.\"{host}\"] kind = {word:?}: github, gitlab or forgejo"))?),
            None => KNOWN.iter().find(|(name, _)| *name == host).map(|(_, kind)| *kind),
        };
        let kind = kind.ok_or_else(|| format!("what kind of server {host} is, is not known: name it in ci.toml, [forge.\"{host}\"] kind = \"forgejo\""))?;
        let classical = CLASSICAL.contains(&host.as_str()) || named.and_then(|row| row.get("classical")).and_then(toml::Value::as_bool) == Some(true);
        let logs = named.and_then(|row| row.get("logs")).and_then(toml::Value::as_str).map(str::to_string);
        Ok(Place { kind, host, path, plain, classical, logs })
    }

    /// The top of the API, without a slash at its end.
    pub fn api(&self) -> String {
        let scheme = if self.plain { "http" } else { "https" };
        match self.kind {
            Kind::GitHub if self.host == "github.com" => "https://api.github.com".to_string(),
            Kind::GitHub => format!("{scheme}://{}/api/v3", self.host),
            Kind::GitLab => format!("{scheme}://{}/api/v4", self.host),
            Kind::Forgejo => format!("{scheme}://{}/api/v1", self.host),
        }
    }

    fn api_host(&self) -> String {
        let api = self.api();
        let rest = api.split_once("://").map_or(api.as_str(), |(_, rest)| rest);
        rest.split(['/', ':']).next().unwrap_or("").to_string()
    }

    /// The path of the repository in the API.
    fn base(&self) -> String {
        match self.kind {
            Kind::GitLab => format!("projects/{}", self.path.replace('/', "%2F")),
            Kind::GitHub | Kind::Forgejo => format!("repos/{}", self.path),
        }
    }
}

/// Why a question has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The server asks for a pause of this many seconds.
    Wait(u64),
    /// The server refuses, and will refuse again: the token, its rights, the commit.
    Refused(String),
    /// No answer, or one that is about the server: later it may be another.
    Down(String),
}

impl Trouble {
    pub fn text(&self) -> String {
        match self {
            Trouble::Wait(seconds) => format!("the server asks for a pause of {seconds} s"),
            Trouble::Refused(why) | Trouble::Down(why) => why.clone(),
        }
    }
}

/// The way to the API: with a token, or through `gh`.
pub trait Door {
    /// `path` is below the top of the API. The answer is JSON, or null for an empty one.
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Trouble>;
}

/// REST with a token, or without one for what a server shows everybody.
pub struct Rest {
    place: Place,
    token: Option<Zeroizing<String>>,
    /// The client, and when it was made: what it allows a server without a hybrid key exchange ends after some weeks, and the service of a
    /// person runs longer than that.
    client: RefCell<(u64, Client)>,
}

/// A client is made anew after this long.
const CLIENT_S: u64 = 24 * 3600;

impl Rest {
    pub fn new(place: &Place, token: Option<Zeroizing<String>>) -> Result<Rest, String> {
        Ok(Rest { place: place.clone(), token, client: RefCell::new((crate::clock::now_s(), Rest::client_for(place)?)) })
    }

    fn client_for(place: &Place) -> Result<Client, String> {
        let hosts: Vec<(String, &str)> = if place.classical { vec![(place.api_host(), CLASSICAL_REASON)] } else { Vec::new() };
        Client::allowing(&hosts)
    }

    fn renew(&self, now: u64) {
        if now.saturating_sub(self.client.borrow().0) > CLIENT_S {
            if let Ok(client) = Rest::client_for(&self.place) {
                *self.client.borrow_mut() = (now, client);
            }
        }
    }
}

impl Door for Rest {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Trouble> {
        let mut headers = vec![("User-Agent", "azci".to_string()), ("Accept", "application/json".to_string())];
        if let Some(token) = &self.token {
            headers.push(match self.place.kind {
                Kind::GitHub => ("Authorization", format!("Bearer {}", token.as_str())),
                Kind::GitLab => ("PRIVATE-TOKEN", token.to_string()),
                Kind::Forgejo => ("Authorization", format!("token {}", token.as_str())),
            });
        }
        let bytes = body.map(|body| body.to_string().into_bytes());
        if bytes.is_some() {
            headers.push(("Content-Type", "application/json".to_string()));
        }
        let url = format!("{}/{path}", self.place.api());
        let call = Call { method, url: &url, headers: &headers, body: bytes.as_deref(), seconds: SECONDS, most: MOST_ANSWER, redirects: 0 };
        self.renew(crate::clock::now_s());
        let reply = self.client.borrow().1.send(&call).map_err(|why| Trouble::Down(format!("{}: {why}", self.place.host)))?;
        judge(&self.place, &reply, crate::clock::now_s())
    }
}

/// What an answer means. The text of the server is shown in one line; it is data of another machine.
fn judge(place: &Place, reply: &Reply, now_s: u64) -> Result<Value, Trouble> {
    let body: Option<Value> = serde_json::from_slice(&reply.body).ok();
    if (200..300).contains(&reply.status) {
        return match body {
            Some(body) => Ok(body),
            None if reply.body.iter().all(u8::is_ascii_whitespace) => Ok(Value::Null),
            None => Err(Trouble::Down(format!("{} answered with something that is no JSON", place.host))),
        };
    }
    let said = body.as_ref().map(|body| match &body["message"] {
        Value::String(text) => text.clone(),
        Value::Null => body["error"].as_str().unwrap_or("").to_string(),
        other => other.to_string(),
    });
    let said = crate::textfmt::one_line(&said.unwrap_or_default(), 160);
    // a limit that is used up is said with the second in which it ends
    let used_up = reply.header("x-ratelimit-remaining") == Some("0") || reply.header("ratelimit-remaining") == Some("0");
    let until = reply.header("x-ratelimit-reset").or_else(|| reply.header("ratelimit-reset")).and_then(|text| text.trim().parse::<u64>().ok());
    if reply.status == 429 || (reply.status == 403 && (used_up || reply.retry_after.is_some() || said.contains("rate limit"))) {
        let pause = reply.retry_after.or(until.map(|until| until.saturating_sub(now_s))).unwrap_or(60);
        return Err(Trouble::Wait(pause.clamp(1, 3600)));
    }
    let tail = if said.is_empty() { String::new() } else { format!(" ({said})") };
    Err(match reply.status {
        401 => Trouble::Refused(format!("{} does not take the token{tail}", place.host)),
        403 => Trouble::Refused(format!("{}: the token may not do this{tail}", place.host)),
        404 => Trouble::Refused(format!("{}: {} is not there for this token{tail}", place.host, place.path)),
        // a move is not followed: the token goes to the server that was named and to no other
        300..=399 => Trouble::Refused(format!("{}: {} has moved: set the address of the remote anew", place.host, place.path)),
        400..=499 => Trouble::Refused(format!("{} answered HTTP {}{tail}", place.host, reply.status)),
        status => Trouble::Down(format!("{} answered HTTP {status}{tail}", place.host)),
    })
}

/// `gh api`, with the login of the person: GitHub only.
pub struct Gh<'a> {
    /// The server that is asked: without it `gh` asks github.com for a repository of another one.
    pub host: String,
    /// Runs `gh` with these words; what it printed, or the last line of its errors.
    pub run: Box<dyn Fn(&[&str]) -> Result<String, String> + 'a>,
}

impl Door for Gh<'_> {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Trouble> {
        let mut words = vec!["api".to_string(), "--hostname".to_string(), self.host.clone(), "--method".to_string(), method.to_string(), path.to_string()];
        // the fields of a status and of a comment are no secrets
        for (name, value) in body.and_then(Value::as_object).into_iter().flatten() {
            words.extend(["--raw-field".to_string(), format!("{name}={}", value.as_str().map_or_else(|| value.to_string(), str::to_string))]);
        }
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match (self.run)(&words) {
            Ok(text) if text.trim().is_empty() => Ok(Value::Null),
            Ok(text) => serde_json::from_str(&text).map_err(|_| Trouble::Down("gh printed something that is no JSON".to_string())),
            Err(why) if why.contains("rate limit") || why.contains("(HTTP 429)") => Err(Trouble::Wait(60)),
            Err(why) if ["401", "403", "404", "422"].iter().any(|code| why.contains(&format!("(HTTP {code})"))) => Err(Trouble::Refused(why)),
            Err(why) => Err(Trouble::Down(why)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Runs, or waits.
    Pending,
    Success,
    /// A job failed.
    Failure,
    /// No verdict: lost, cancelled, refused, or run in part.
    Error,
}

impl Mark {
    pub fn word(self) -> &'static str {
        match self {
            Mark::Pending => "pending",
            Mark::Success => "success",
            Mark::Failure => "failure",
            Mark::Error => "error",
        }
    }

    pub fn parse(word: &str) -> Option<Mark> {
        [Mark::Pending, Mark::Success, Mark::Failure, Mark::Error].into_iter().find(|mark| mark.word() == word)
    }

    /// GitLab knows no `error`; `failed` blocks a merge as well.
    fn on(self, kind: Kind) -> &'static str {
        match (kind, self) {
            (Kind::GitLab, Mark::Failure | Mark::Error) => "failed",
            (_, mark) => mark.word(),
        }
    }
}

/// One line beside a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// `azci / Tests`: a line with the same name takes the place of the one before.
    pub context: String,
    pub mark: Mark,
    pub text: String,
    /// Where a click leads; none is better than a dead one.
    pub link: Option<String>,
}

/// A pull request: who opened it, whose repository its head is in, and what the server says of it, as the payload of an event has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pull {
    pub author: Author,
    pub head: String,
    pub payload: Value,
}

/// A line that stands beside a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct There {
    pub context: String,
    pub text: String,
    /// `None` for a word that is not one of ours.
    pub mark: Option<Mark>,
}

/// A text without the letters that GitHub refuses in a status (most emoji): the whole status would be refused with them.
pub fn plain_letters(text: &str) -> String {
    text.chars().map(|c| if u32::from(c) > 0xffff { '?' } else { c }).collect()
}

/// The repository on its server, through one door.
pub struct Host<'a> {
    pub place: Place,
    pub door: Box<dyn Door + 'a>,
}

/// An account in an answer: the id that stays when the account is renamed, and the name. GitHub's ids are the ones that `gh` prints too.
fn account(value: &Value, kind: Kind) -> Result<Account, Trouble> {
    let id = match kind {
        Kind::GitHub => value["node_id"].as_str().map(str::to_string),
        Kind::GitLab | Kind::Forgejo => value["id"].as_u64().map(|id| id.to_string()),
    };
    let login = value["login"].as_str().or_else(|| value["username"].as_str()).map(str::to_string);
    match (id, login) {
        (Some(id), Some(login)) if account_is_fine(&login) => Ok(Account { id, login }),
        _ => Err(Trouble::Down("the server named an account without an id or a name".to_string())),
    }
}

impl Host<'_> {
    fn get(&self, path: &str) -> Result<Value, Trouble> {
        self.door.call("GET", path, None)
    }

    /// The account that the repository belongs to.
    pub fn owner(&self) -> Result<Account, Trouble> {
        let repository = self.get(&self.place.base())?;
        self.owner_in(&repository)
    }

    fn owner_in(&self, repository: &Value) -> Result<Account, Trouble> {
        match self.place.kind {
            Kind::GitHub | Kind::Forgejo => account(&repository["owner"], self.place.kind),
            // a project of a person names its owner; one of a group belongs to the group
            Kind::GitLab if repository["owner"].is_object() => account(&repository["owner"], self.place.kind),
            // without a token the owner is not named, only his space
            Kind::GitLab if repository["namespace"]["kind"] == "user" => self.account(repository["namespace"]["path"].as_str().unwrap_or("")),
            Kind::GitLab => {
                let space = &repository["namespace"];
                let id = space["id"].as_u64().ok_or_else(|| Trouble::Down("the server named a project without a group".to_string()))?;
                Ok(Account { id: format!("group-{id}"), login: space["full_path"].as_str().unwrap_or("").to_string() })
            }
        }
    }

    /// The account of the token.
    pub fn me(&self) -> Result<Account, Trouble> {
        account(&self.get("user")?, self.place.kind)
    }

    pub fn account(&self, login: &str) -> Result<Account, Trouble> {
        if !account_is_fine(login) {
            return Err(Trouble::Refused(format!("{login:?} is not the name of an account")));
        }
        match self.place.kind {
            Kind::GitHub | Kind::Forgejo => account(&self.get(&format!("users/{login}"))?, self.place.kind),
            Kind::GitLab => {
                let found = self.get(&format!("users?username={login}"))?;
                account(found.get(0).ok_or_else(|| Trouble::Refused(format!("there is no account {login}")))?, self.place.kind)
            }
        }
    }

    pub fn pull(&self, number: u64) -> Result<Pull, Trouble> {
        let missing = |what: &str| Trouble::Down(format!("the server named pull request {number} without {what}"));
        if self.place.kind == Kind::GitLab {
            let request = self.get(&format!("{}/merge_requests/{number}", self.place.base()))?;
            let from = request["source_project_id"].as_u64().ok_or_else(|| missing("the project of its head"))?;
            let head = self.owner_in(&self.get(&format!("projects/{from}"))?)?;
            let sha = request["sha"].as_str().ok_or_else(|| missing("its head"))?.to_string();
            return Ok(Pull { author: Author { who: account(&request["author"], self.place.kind)?, head }, payload: event_of_merge_request(&request), head: sha });
        }
        let request = self.get(&format!("{}/pulls/{number}", self.place.base()))?;
        let sha = request["head"]["sha"].as_str().ok_or_else(|| missing("its head"))?.to_string();
        // the repository of the head is null when it was deleted: then nobody vouches for it
        let head = account(&request["head"]["repo"]["owner"], self.place.kind).map_err(|_| missing("the repository of its head"))?;
        let who = account(&request["user"], self.place.kind)?;
        let payload = json!({"action": "synchronize", "number": number, "sender": request["user"], "repository": request["base"]["repo"], "pull_request": request});
        Ok(Pull { author: Author { who, head }, payload, head: sha })
    }

    /// Puts the line beside the commit.
    pub fn send(&self, sha: &str, status: &Status) -> Result<(), Trouble> {
        let kind = self.place.kind;
        let text = crate::textfmt::cut(&crate::textfmt::one_line(&plain_letters(&status.text), 1_000), kind.longest_text());
        let mut body = json!({"state": status.mark.on(kind), "context": status.context, "description": text});
        if let Some(link) = &status.link {
            body["target_url"] = json!(link);
        }
        let path = format!("{}/statuses/{sha}", self.place.base());
        match self.door.call("POST", &path, Some(&body)) {
            Ok(_) => Ok(()),
            // GitLab refuses a line that says what stands there already
            Err(Trouble::Refused(why)) if kind == Kind::GitLab && why.contains("Cannot transition status") => Ok(()),
            Err(why) => Err(why),
        }
    }

    /// The lines beside the commit, the oldest first.
    pub fn sent(&self, sha: &str) -> Result<Vec<There>, Trouble> {
        let path = match self.place.kind {
            Kind::GitHub => format!("{}/commits/{sha}/statuses?per_page=100", self.place.base()),
            Kind::Forgejo => format!("{}/commits/{sha}/statuses?limit=50&sort=oldest", self.place.base()),
            Kind::GitLab => format!("{}/repository/commits/{sha}/statuses?all=true&per_page=100", self.place.base()),
        };
        let answer = self.get(&path)?;
        let mut rows: Vec<(u64, There)> = answer
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let context = row["context"].as_str().or_else(|| row["name"].as_str())?;
                let word = row["state"].as_str().or_else(|| row["status"].as_str()).unwrap_or("");
                let mark = [Mark::Pending, Mark::Success, Mark::Failure, Mark::Error].into_iter().find(|mark| mark.on(self.place.kind) == word);
                Some((row["id"].as_u64().unwrap_or(0), There { context: context.to_string(), text: row["description"].as_str().unwrap_or("").to_string(), mark }))
            })
            .collect();
        rows.sort_by_key(|(id, _)| *id);
        Ok(rows.into_iter().map(|(_, there)| there).collect())
    }

    /// Writes a comment under a pull request.
    pub fn comment(&self, number: u64, text: &str) -> Result<(), Trouble> {
        let path = match self.place.kind {
            Kind::GitHub | Kind::Forgejo => format!("{}/issues/{number}/comments", self.place.base()),
            Kind::GitLab => format!("{}/merge_requests/{number}/notes", self.place.base()),
        };
        self.door.call("POST", &path, Some(&json!({"body": text}))).map(|_| ())
    }
}

/// A merge request of GitLab in the shape in which a workflow reads a pull request: the parts that both have.
fn event_of_merge_request(request: &Value) -> Value {
    let labels: Vec<Value> = request["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|name| json!({"name": name})).collect();
    json!({
        "action": "synchronize",
        "number": request["iid"],
        "sender": {"login": request["author"]["username"]},
        "pull_request": {
            "number": request["iid"],
            "title": request["title"],
            "body": request["description"],
            "draft": request["draft"],
            "state": request["state"],
            "html_url": request["web_url"],
            "labels": labels,
            "user": {"login": request["author"]["username"], "id": request["author"]["id"]},
            "head": {"ref": request["source_branch"], "sha": request["sha"], "repo": {"id": request["source_project_id"], "fork": request["source_project_id"] != request["target_project_id"]}},
            "base": {"ref": request["target_branch"], "repo": {"id": request["target_project_id"]}},
        },
    })
}

#[cfg(test)]
#[path = "forge_source_test.rs"]
mod tests;
