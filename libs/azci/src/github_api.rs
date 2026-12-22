//! GitHub without GitHub: the calls of a workflow to the API of GitHub, answered from this machine (`door.rs`).
//!
//! The runs are the runs of azci, the artifacts are their folders, a release is a folder of the store, a comment is a line in a file. What a call
//! writes stays on this machine and is told in the report of the step. A call that is not known gets status 501 with its name, and the report
//! names it too: there is no answer that is made up.
//!
//! `github_runs.rs` has the runs and what they made, `github_releases.rs` the releases.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azul_crypto::{ct::ct_eq, hash::sha256_parts, vectors::encode_hex};
use serde_json::{json, Value};

use crate::{
    door::{Asked, Provided, Provider, Reply},
    door_http::Answer,
    github::Facts,
    github_releases,
    github_rights::{self, Rights},
    github_runs,
    job::Store,
};

/// The most of a request that is read into memory: a question in JSON.
const LARGEST_QUESTION: u64 = 256 << 10;
/// A few bytes of JSON become a hundred times as many in memory: so many values one question has.
const MOST_VALUES: usize = 10_000;
/// The longest comment, as at GitHub, and the largest record of a repository. Both are far below what is read back.
const LONGEST_COMMENT: usize = 65_536;
const LARGEST_RECORD: usize = 32 << 20;
/// The most of a file that is given out in an answer.
const LARGEST_FILE: usize = 32 << 20;
/// What git calls the tree without a file: the parent of the first commit.
static EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const MOST_COMMENTS: usize = 10_000;
/// What a request without a page size gets, and the most.
const PAGE: usize = 30;
const LARGEST_PAGE: usize = 100;

/// The answers for one job.
pub struct Local {
    pub store: Store,
    /// The checkout on this machine.
    pub root: PathBuf,
    /// `owner/name`
    pub repository: String,
    pub facts: Facts,
    /// The origin of the checkout, `github.com/owner/name`: the runs of this repository say the same.
    pub origin: Option<String>,
    /// What the workflow lets the token do.
    pub rights: Rights,
    /// The word that counts as the token of the job.
    pub token: String,
    /// The run is one of a pull request: it reads, and writes comments and labels.
    pub pull: bool,
    /// Starts a run of a workflow file: the file, the ref, the inputs.
    pub dispatch: Box<dyn Fn(&str, &str, &[(String, String)]) -> Result<String, String> + Send + Sync>,
}

/// An answer that a function gives: `Err` is an answer too.
pub type Said = Result<Provided, Answer>;

pub fn good(value: &Value) -> Said {
    Ok(Provided::whole(Answer::json(200, value)))
}

pub fn wrote(answer: Answer, what: String) -> Said {
    Ok(Provided { reply: Reply::Whole(answer), wrote: Some(what), unknown: None })
}

pub fn missing() -> Answer {
    Answer::error(404, "Not Found")
}

/// Something on this machine went wrong; the text is for a person.
pub fn broken(why: impl std::fmt::Display) -> Answer {
    Answer::error(500, &format!("azci: {why}"))
}

/// A number for something that has none here: the same for the same words, below 2^53 so that JavaScript reads it, above every code of a run.
pub fn number_of(words: &[&str]) -> u64 {
    let parts: Vec<&[u8]> = words.iter().flat_map(|word| [word.as_bytes(), &[0u8][..]]).collect();
    let digest = sha256_parts(&parts);
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    (1 << 51) | (u64::from_be_bytes(bytes) >> 13)
}

/// The page that a request asks for, with the links to the others.
pub fn paged(asked: &Asked<'_>, list: Vec<Value>, wrap: Option<&str>) -> Said {
    let number = |name: &str, other: usize| asked.asks(name).and_then(|text| text.parse::<usize>().ok()).unwrap_or(other);
    let size = number("per_page", PAGE).clamp(1, LARGEST_PAGE);
    let page = number("page", 1).max(1);
    let total = list.len();
    let last = total.div_ceil(size).max(1);
    let some: Vec<Value> = list.into_iter().skip((page - 1).saturating_mul(size)).take(size).collect();
    let value = match wrap {
        Some(name) => json!({"total_count": total, name: some}),
        None => json!(some),
    };
    let mut answer = Answer::json(200, &value);
    let others: Vec<String> = asked.query.iter().filter(|(name, _)| name != "page").map(|(name, value)| format!("{}={}", encoded(name), encoded(value))).collect();
    let link = |page: usize, rel: &str| {
        let query = others.iter().cloned().chain([format!("page={page}")]).collect::<Vec<_>>().join("&");
        format!("<https://{}{}?{query}>; rel=\"{rel}\"", asked.host, asked.head.path())
    };
    let mut links = Vec::new();
    if page > 1 {
        links.extend([link(page - 1, "prev"), link(1, "first")]);
    }
    if page < last {
        links.extend([link(page + 1, "next"), link(last, "last")]);
    }
    if !links.is_empty() {
        answer = answer.with("Link", links.join(", "));
    }
    Ok(Provided::whole(answer))
}

/// A word of an address.
pub fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The question of a request, an object.
pub fn question(body: &mut dyn Read) -> Result<Value, Answer> {
    let mut bytes = Vec::new();
    body.take(LARGEST_QUESTION + 1).read_to_end(&mut bytes).map_err(|_| Answer::error(400, "azci: the request was cut"))?;
    if bytes.len() as u64 > LARGEST_QUESTION {
        return Err(Answer::error(413, "azci: the request is too large"));
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    small_json(&bytes).filter(Value::is_object).ok_or_else(|| Answer::error(400, "Problems parsing JSON"))
}

/// JSON of a guest, when it is not made to fill the memory.
pub fn small_json(bytes: &[u8]) -> Option<Value> {
    if bytes.iter().filter(|byte| matches!(byte, b'{' | b'[' | b',')).count() > MOST_VALUES {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

/// A call that azci has no answer for.
pub fn unknown(what: &str) -> Provided {
    Provided { reply: Reply::Whole(Answer::error(501, &format!("azci does not answer {what}: nothing was done. GitHub was not asked"))), wrote: None, unknown: Some(format!("no answer for {what}")) }
}

/// An answer that is right for this machine and that GitHub may give in another way: the report says what is not known here.
pub fn but(said: Said, what: &str) -> Said {
    let mut provided = said.unwrap_or_else(Provided::whole);
    provided.unknown = Some(what.to_string());
    Ok(provided)
}

/// [`but`] for a question that found nothing here: a list without an entry, a name that is not there.
pub fn only_here(said: Said, what: &str) -> Said {
    let nothing = match &said {
        Err(answer) => answer.status == 404,
        Ok(Provided { reply: Reply::Whole(answer), .. }) => answer.status == 200 && (answer.body == b"[]" || answer.body.starts_with(b"{\"total_count\":0")),
        Ok(_) => false,
    };
    if nothing { but(said, what) } else { said }
}

/// Names a call without the names in it: `GET repos/{repo}/issues/{n}/events`.
fn shape(method: &str, parts: &[&str]) -> String {
    let shown: Vec<String> = parts.iter().map(|part| if part.bytes().all(|b| b.is_ascii_digit()) && !part.is_empty() { "{n}".to_string() } else { crate::textfmt::cut(part, 40) }).collect();
    format!("{method} {}", shown.join("/"))
}

impl Local {
    /// The folder of what this repository has here.
    pub fn folder(&self) -> PathBuf {
        let safe = |part: &str| part.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect::<String>();
        let (owner, name) = self.repository.split_once('/').unwrap_or(("", &self.repository));
        // two names that become one text by this have another end
        self.store.root.join("github").join(format!("{}-{}-{}", safe(owner), safe(name), &encode_hex(&sha256_parts(&[self.repository.to_ascii_lowercase().as_bytes()]))[..8]))
    }

    pub fn locked<T>(&self, work: impl FnOnce(&Path) -> Result<T, Answer>) -> Result<T, Answer> {
        let folder = self.folder();
        crate::private::make_folder(&folder).map_err(|e| broken(crate::fsio::io_error(&folder, &e)))?;
        let mut said = None;
        crate::fsio::locked(&folder.join("lock"), || {
            said = Some(work(&folder));
            Ok(())
        })
        .map_err(broken)?;
        said.unwrap_or_else(|| Err(broken("nothing was done")))
    }

    /// The address of something of the repository in the API.
    pub fn url(&self, rest: &str) -> String {
        format!("https://api.github.com/repos/{}{rest}", self.repository)
    }

    pub fn page(&self, rest: &str) -> String {
        format!("https://github.com/{}{rest}", self.repository)
    }

    /// A record of the store; the empty value `other` when there is none.
    pub fn record(&self, file: &Path, other: Value) -> Result<Value, Answer> {
        if !file.exists() {
            return Ok(other);
        }
        let text = crate::fsio::read_text_capped(file, 64 << 20).map_err(broken)?;
        serde_json::from_str(&text).map_err(|_| broken(format!("{} is no record", file.display())))
    }

    pub fn keep(&self, file: &Path, value: &Value) -> Result<(), Answer> {
        let text = value.to_string();
        if text.len() > LARGEST_RECORD {
            return Err(Answer::error(403, "azci: this machine keeps no more of these for the repository"));
        }
        crate::fsio::write_private(file, text).map_err(broken)
    }

    fn git(&self, args: &[&str]) -> Option<Vec<u8>> {
        let out = Command::new("git").arg("-C").arg(&self.root).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then_some(out.stdout)
    }

    fn git_line(&self, args: &[&str]) -> Option<String> {
        self.git(args).map(|out| String::from_utf8_lossy(&out).trim().to_string())
    }

    /// The commit that a name means: a branch of the remote or of this clone, a tag, a commit.
    pub fn commit_of(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.starts_with('-') || name.len() > 256 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/+@".contains(&b)) || name.contains("..") || name.contains("@{") {
            return None;
        }
        let bare = name.strip_prefix("refs/heads/").or_else(|| name.strip_prefix("heads/")).unwrap_or(name);
        [format!("refs/remotes/origin/{bare}"), format!("refs/heads/{bare}"), format!("refs/tags/{}", name.strip_prefix("refs/tags/").or_else(|| name.strip_prefix("tags/")).unwrap_or(name)), name.to_string()]
            .iter()
            .find_map(|full| self.git_line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{full}^{{commit}}")]))
    }

    /// A branch or a tag as a run may start on it, in full: a branch of the origin, the branch that this very run is on, a tag. A bare commit is none, and
    /// neither is a branch that only this clone has: the changes of a stranger lie there when somebody looked at a pull request.
    pub fn runs_on(&self, name: &str) -> Option<String> {
        self.commit_of(name)?;
        let has = |full: String| self.git(&["show-ref", "--verify", "--quiet", &full]).is_some().then_some(full);
        let tag = name.strip_prefix("refs/tags/");
        let branch = name.strip_prefix("refs/heads/").or_else(|| tag.is_none().then_some(name));
        if let Some(branch) = branch {
            let own = format!("refs/heads/{branch}");
            if !self.pull && self.facts.field("ref") == Some(&own) {
                return has(own);
            }
            let far = has(format!("refs/remotes/origin/{branch}"));
            if far.is_some() {
                return far;
            }
            if self.names("refs/remotes/origin").is_empty() && has(own.clone()).is_some() {
                return Some(own);
            }
        }
        if name.starts_with("refs/heads/") { None } else { has(format!("refs/tags/{}", tag.unwrap_or(name))) }
    }

    /// A file of a commit as text.
    pub fn file_at(&self, commit: &str, path: &str) -> Option<String> {
        let object = format!("{commit}:{path}");
        let size = self.git_line(&["cat-file", "-s", &object])?.parse::<u64>().ok()?;
        (size <= LARGEST_QUESTION * 4).then(|| self.git(&["cat-file", "blob", &object]).and_then(|bytes| String::from_utf8(bytes).ok())).flatten()
    }

    fn commit(&self, name: &str) -> Said {
        let sha = self.commit_of(name).ok_or_else(missing)?;
        let text = self.git_line(&["show", "-s", "--format=%T%x00%P%x00%an%x00%ae%x00%aI%x00%cn%x00%ce%x00%cI%x00%B", &sha]).ok_or_else(missing)?;
        let parts: Vec<&str> = text.splitn(9, '\0').collect();
        let [tree, parents, author, author_mail, authored, committer, committer_mail, committed, message] = parts[..] else { return Err(broken("git show")) };
        good(&json!({
            "sha": sha, "url": self.url(&format!("/commits/{sha}")), "html_url": self.page(&format!("/commit/{sha}")),
            "commit": {
                "message": message, "tree": {"sha": tree},
                "author": {"name": author, "email": author_mail, "date": authored}, "committer": {"name": committer, "email": committer_mail, "date": committed},
            },
            "parents": parents.split_whitespace().map(|sha| json!({"sha": sha})).collect::<Vec<_>>(),
            "files": self.changed(parents.split_whitespace().next().unwrap_or(EMPTY_TREE), &sha).unwrap_or_default(),
        }))
    }

    fn names(&self, folder: &str) -> Vec<(String, String)> {
        let text = self.git_line(&["for-each-ref", "--format=%(refname)%00%(objectname)%00%(*objectname)", folder]).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split('\0');
                let (name, own, inner) = (parts.next()?, parts.next()?, parts.next()?);
                Some((name.strip_prefix(folder)?.trim_start_matches('/').to_string(), if inner.is_empty() { own } else { inner }.to_string()))
            })
            .collect()
    }

    fn branches(&self) -> Vec<(String, String)> {
        let far: Vec<(String, String)> = self.names("refs/remotes/origin").into_iter().filter(|(name, _)| name != "HEAD").collect();
        if far.is_empty() { self.names("refs/heads") } else { far }
    }

    fn main_branch(&self) -> String {
        let of_origin = self.git_line(&["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]).and_then(|full| full.strip_prefix("refs/remotes/origin/").map(str::to_string));
        of_origin.unwrap_or_else(|| ["main", "master"].iter().find(|name| self.commit_of(name).is_some()).unwrap_or(&"main").to_string())
    }

    pub fn repository_json(&self) -> Value {
        let (owner, name) = self.repository.split_once('/').unwrap_or(("", &self.repository));
        json!({
            "id": number_of(&["repository", &self.repository]), "name": name, "full_name": self.repository, "owner": {"login": owner},
            "html_url": self.page(""), "url": self.url(""), "default_branch": self.main_branch(), "clone_url": self.page(".git"),
        })
    }

    /// A file of a commit, as `contents/PATH` gives it.
    fn contents(&self, asked: &Asked<'_>, path: &[&str]) -> Said {
        let sha = match asked.asks("ref") {
            Some(name) => self.commit_of(name),
            None => self.commit_of(&self.main_branch()),
        }
        .ok_or_else(missing)?;
        let path = path.join("/");
        if path.is_empty() || path.split('/').any(|part| matches!(part, "" | "." | "..")) || path.contains(['\0', '\n']) {
            return Ok(unknown("the list of a folder (contents)"));
        }
        let object = format!("{sha}:{path}");
        match self.git_line(&["cat-file", "-t", &object]).as_deref() {
            Some("blob") => {}
            Some(_) => return Ok(unknown("the list of a folder (contents)")),
            None => return Err(missing()),
        }
        let size = self.git_line(&["cat-file", "-s", &object]).and_then(|size| size.parse::<usize>().ok()).unwrap_or(usize::MAX);
        if size > LARGEST_FILE {
            return Err(Answer::error(403, "azci: the file is too large for this call"));
        }
        let bytes = self.git(&["cat-file", "blob", &object]).ok_or_else(missing)?;
        if asked.head.header("accept").is_some_and(|accept| accept.contains("raw")) {
            return Ok(Provided::whole(Answer { status: 200, headers: vec![("Content-Type".to_string(), "application/vnd.github.raw; charset=utf-8".to_string())], body: bytes }));
        }
        good(&json!({
            "type": "file", "encoding": "base64", "size": bytes.len(), "name": path.rsplit('/').next(), "path": path, "content": crate::cache_goprog::base64_encode(&bytes),
            "sha": self.git_line(&["rev-parse", &object]), "url": self.url(&format!("/contents/{path}?ref={sha}")),
        }))
    }

    /// The pull request of the run, as its event says it.
    fn pull_of_event(&self, number: u64) -> Option<&Value> {
        self.facts.event.as_ref().map(|event| &event["pull_request"]).filter(|pull| pull["number"].as_u64() == Some(number))
    }

    fn files_of_pull(&self, asked: &Asked<'_>, pull: &Value) -> Said {
        let side = |name: &str| pull[name]["sha"].as_str().and_then(|sha| self.commit_of(sha));
        let (Some(base), Some(head)) = (side("base"), side("head")) else { return Ok(unknown("the files of a pull request whose commits are not in this clone")) };
        let from = self.git_line(&["merge-base", &base, &head]).ok_or_else(|| broken("git merge-base"))?;
        paged(asked, self.changed(&from, &head).ok_or_else(|| broken("git diff"))?, None)
    }

    /// The files that changed between two commits.
    fn changed(&self, from: &str, to: &str) -> Option<Vec<Value>> {
        let counted = self.git(&["diff", "--no-renames", "--numstat", "-z", from, to])?;
        let stated = self.git(&["diff", "--no-renames", "--name-status", "-z", from, to])?;
        let stated = String::from_utf8_lossy(&stated).into_owned();
        let mut words = stated.split('\0');
        let mut states = std::collections::HashMap::new();
        while let (Some(state), Some(name)) = (words.next(), words.next()) {
            states.insert(name.to_string(), match state { "A" => "added", "D" => "removed", _ => "modified" });
        }
        Some(String::from_utf8_lossy(&counted)
            .split('\0')
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let (more, less, name) = (parts.next()?, parts.next()?, parts.next()?);
                let (more, less) = (more.parse::<u64>().unwrap_or(0), less.parse::<u64>().unwrap_or(0));
                Some(json!({"filename": name, "status": states.get(name).copied().unwrap_or("modified"), "additions": more, "deletions": less, "changes": more + less}))
            })
            .collect())
    }

    /// The comments that were written here. Each has the number of its issue.
    fn comments(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let file = self.folder().join("comments.json");
        let load = || self.record(&file, json!([])).map(|value| value.as_array().cloned().unwrap_or_default());
        let text_of = |body: &mut dyn Read| question(body)?["body"].as_str().filter(|text| !text.is_empty() && text.len() <= LONGEST_COMMENT).map(str::to_string).ok_or_else(|| Answer::error(422, "Validation Failed: body is missing or too long"));
        let now = crate::clock::iso_time(crate::clock::now_ms());
        Some(match (asked.method, rest) {
            ("GET", ["issues", number, "comments"]) => but(
                load().and_then(|list| paged(asked, list.into_iter().filter(|one| one["issue"].as_u64().is_some_and(|there| there.to_string() == *number)).collect(), None)),
                "the comments that were written here and no others",
            ),
            ("POST", ["issues", number, "comments"]) => {
                let Ok(issue) = number.parse::<u64>() else { return Some(Err(missing())) };
                let text = match text_of(body) {
                    Ok(text) => text,
                    Err(answer) => return Some(Err(answer)),
                };
                self.locked(|_| {
                    let mut list = load()?;
                    if list.len() >= MOST_COMMENTS {
                        return Err(broken("too many comments are kept"));
                    }
                    let id = number_of(&["comment", number, &now, &list.len().to_string()]);
                    let one = json!({
                        "id": id, "issue": issue, "body": text, "user": {"login": "github-actions[bot]", "type": "Bot"}, "created_at": now, "updated_at": now,
                        "html_url": self.page(&format!("/issues/{issue}#issuecomment-{id}")), "url": self.url(&format!("/issues/comments/{id}")), "issue_url": self.url(&format!("/issues/{issue}")),
                    });
                    list.push(one.clone());
                    self.keep(&file, &json!(list))?;
                    Ok(one)
                })
                .and_then(|one| wrote(Answer::json(201, &one), format!("a comment on #{issue}, kept on this machine")))
            }
            (method, ["issues", "comments", id]) => {
                let at = |list: &[Value]| list.iter().position(|one| one["id"].as_u64().is_some_and(|there| there.to_string() == *id)).ok_or_else(missing);
                match method {
                    "GET" => load().and_then(|list| good(&list[at(&list)?])),
                    "PATCH" => text_of(body).and_then(|text| {
                        self.locked(|_| {
                            let mut list = load()?;
                            let at = at(&list)?;
                            (list[at]["body"], list[at]["updated_at"]) = (json!(text), json!(now));
                            self.keep(&file, &json!(list))?;
                            wrote(Answer::json(200, &list[at]), format!("the comment {id}, kept on this machine"))
                        })
                    }),
                    "DELETE" => self.locked(|_| {
                        let mut list = load()?;
                        list.remove(at(&list)?);
                        self.keep(&file, &json!(list))?;
                        wrote(Answer { status: 204, headers: Vec::new(), body: Vec::new() }, format!("the comment {id} is gone, on this machine"))
                    }),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    /// The labels of an issue: those that its event brought, and what was changed here.
    fn labels(&self, asked: &Asked<'_>, number: &str, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let issue = number.parse::<u64>().ok()?;
        let file = self.folder().join("labels.json");
        let of_event = || self.facts.event.as_ref().map(|event| [&event["pull_request"], &event["issue"]]).into_iter().flatten().find(|one| one["number"].as_u64() == Some(issue)).and_then(|one| one["labels"].as_array().cloned()).unwrap_or_default();
        let names = |list: &Value| list.as_array().into_iter().flatten().filter_map(|one| one.as_str().or_else(|| one["name"].as_str()).map(str::to_string)).collect::<Vec<_>>();
        let load = || {
            let all = self.record(&file, json!({}))?;
            let list = if all[number].is_array() { names(&all[number]) } else { names(&json!(of_event())) };
            Ok::<_, Answer>((all, list))
        };
        let shown = |list: &[String]| list.iter().map(|name| json!({"id": number_of(&["label", name]), "name": name})).collect::<Vec<_>>();
        if asked.method == "GET" && rest.is_empty() {
            let said = load().and_then(|(_, list)| paged(asked, shown(&list), None));
            let known = self.facts.event.as_ref().is_some_and(|event| [&event["pull_request"], &event["issue"]].iter().any(|one| one["number"].as_u64() == Some(issue)));
            return Some(if known { said } else { but(said, "the labels that were set here and no others") });
        }
        let given = match (asked.method, rest) {
            ("POST" | "PUT", []) => match question(body) {
                // `{"labels": [...]}`; the octokit of today sends an object, older ones the list itself
                Ok(value) => names(&value["labels"]),
                Err(answer) => return Some(Err(answer)),
            },
            ("DELETE", _) => Vec::new(),
            _ => return None,
        };
        Some(self.locked(|_| {
            let (mut all, mut list) = load()?;
            match (asked.method, rest) {
                ("POST", _) => list.extend(given.iter().cloned()),
                ("PUT", _) => list = given.clone(),
                (_, [name]) => {
                    let before = list.len();
                    list.retain(|there| !there.eq_ignore_ascii_case(name));
                    if list.len() == before {
                        return Err(missing());
                    }
                }
                _ => list.clear(),
            }
            list.sort();
            list.dedup();
            all[number] = json!(list);
            self.keep(&file, &all)?;
            wrote(Answer::json(200, &json!(shown(&list))), format!("the labels of #{issue}: {}, kept on this machine", if list.is_empty() { "none".to_string() } else { list.join(", ") }))
        }))
    }

    fn statuses(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let file = self.folder().join("statuses.json");
        let of = |sha: &str| self.record(&file, json!({})).map(|all| all[sha].as_array().cloned().unwrap_or_default());
        match (asked.method, rest) {
            ("GET", ["commits", name, "statuses"]) => Some(self.commit_of(name).ok_or_else(missing).and_then(|sha| of(&sha)).and_then(|list| paged(asked, list, None))).map(|said| but(said, "the statuses that were set here and no others")),
            ("POST", ["statuses", sha]) => Some(question(body).and_then(|value| {
                let sha = self.commit_of(sha).ok_or_else(missing)?;
                let state = value["state"].as_str().filter(|state| ["error", "failure", "pending", "success"].contains(state)).ok_or_else(|| Answer::error(422, "Validation Failed: state"))?;
                let context = value["context"].as_str().unwrap_or("default");
                self.locked(|_| {
                    let mut all = self.record(&file, json!({}))?;
                    let mut list = all[&sha].as_array().cloned().unwrap_or_default();
                    let now = crate::clock::iso_time(crate::clock::now_ms());
                    let one = json!({"id": number_of(&["status", &sha, context, &now, &list.len().to_string()]), "state": state, "context": context, "description": value["description"], "target_url": value["target_url"], "created_at": now});
                    list.insert(0, one.clone());
                    list.truncate(1000);
                    all[&sha] = json!(list);
                    self.keep(&file, &all)?;
                    wrote(Answer::json(201, &one), format!("the status {context}: {state}, kept on this machine"))
                })
            })),
            _ => None,
        }
    }

    /// A call about the repository of the job; `rest` is what follows `repos/OWNER/NAME`.
    fn about_the_repository(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Said {
        if let Some(said) = github_releases::answer(self, asked, rest, body) {
            return said;
        }
        if let Some(said) = github_runs::answer(self, asked, rest, body) {
            return said;
        }
        if let Some(said) = self.comments(asked, rest, body).or_else(|| self.statuses(asked, rest, body)) {
            return said;
        }
        match (asked.method, rest) {
            (_, ["issues", number, "labels", more @ ..]) => {
                if let Some(said) = self.labels(asked, number, more, body) {
                    return said;
                }
            }
            ("GET", []) => return but(good(&self.repository_json()), "no word on who may read the repository"),
            ("GET", ["pulls", number, more @ ..]) => {
                if let Some(pull) = number.parse().ok().and_then(|number| self.pull_of_event(number)) {
                    match more {
                        [] => return good(pull),
                        ["files"] => return self.files_of_pull(asked, pull),
                        _ => {}
                    }
                }
            }
            ("GET", ["issues", number]) => {
                let number = number.parse::<u64>().ok();
                if let Some(issue) = self.facts.event.as_ref().map(|event| &event["issue"]).filter(|issue| number.is_some() && issue["number"].as_u64() == number) {
                    return good(issue);
                }
            }
            ("GET", ["commits", name @ ..]) if !name.is_empty() && !matches!(name.last(), Some(&("status" | "check-runs" | "check-suites" | "pulls" | "comments"))) => return self.commit(&name.join("/")),
            ("GET", ["git", "ref" | "refs", kind @ ("heads" | "tags"), name @ ..]) if !name.is_empty() => {
                let name = name.join("/");
                let list = if *kind == "heads" { self.branches() } else { self.names("refs/tags") };
                let (_, sha) = list.iter().find(|(there, _)| *there == name).ok_or_else(missing)?;
                return good(&json!({"ref": format!("refs/{kind}/{name}"), "object": {"type": "commit", "sha": sha}, "url": self.url(&format!("/git/refs/{kind}/{name}"))}));
            }
            ("GET", ["branches"]) => return paged(asked, self.branches().into_iter().map(|(name, sha)| json!({"name": name, "commit": {"sha": sha}})).collect(), None),
            ("GET", ["branches", name @ ..]) => {
                let name = name.join("/");
                let (_, sha) = self.branches().into_iter().find(|(there, _)| *there == name).ok_or_else(missing)?;
                return good(&json!({"name": name, "commit": {"sha": sha}}));
            }
            ("GET", ["tags"]) => return paged(asked, self.names("refs/tags").into_iter().rev().map(|(name, sha)| json!({"name": name, "commit": {"sha": sha}})).collect(), None),
            ("GET", ["contents", path @ ..]) => return self.contents(asked, path),
            _ => {}
        }
        let mut whole = vec!["repos", "{repo}"];
        whole.extend(rest);
        Ok(unknown(&shape(asked.method, &whole)))
    }

    /// `Some(true)`: the token of the job. `Some(false)`: another one. `None`: no token.
    fn token(&self, asked: &Asked<'_>) -> Option<bool> {
        let value = asked.head.header("authorization")?;
        let (kind, word) = value.split_once(' ')?;
        let word = if kind.eq_ignore_ascii_case("basic") {
            let text = crate::cache_goprog::base64_decode(word.trim()).and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
            text.split_once(':').map_or(String::new(), |(name, word)| if word.is_empty() || word == "x-oauth-basic" { name.to_string() } else { word.to_string() })
        } else {
            word.trim().to_string()
        };
        Some(ct_eq(word.as_bytes(), self.token.as_bytes()))
    }

    fn api(&self, asked: &Asked<'_>, body: &mut dyn Read) -> Option<Provided> {
        let parts: Vec<&str> = asked.parts.iter().map(String::as_str).collect();
        let reads = asked.method == "GET";
        if !self.takes(asked) {
            return None;
        }
        let own = matches!(parts[..], ["repos", owner, name, ..] if format!("{owner}/{name}").eq_ignore_ascii_case(&self.repository));
        let token = self.token(asked);
        let said = match (token, &parts[..]) {
            (Some(false), _) => Err(Answer::error(401, "Bad credentials")),
            (None, _) if !reads => Err(Answer::error(401, "Requires authentication")),
            (_, ["repos", _, _, rest @ ..]) if own => {
                let of_a_pull = matches!(rest, ["issues", ..] | ["statuses", ..]);
                let refused = || Err(Answer::error(403, "Resource not accessible by integration"));
                let may = if reads { Some(true) } else { self.rights.may_write(github_rights::scopes(rest)) };
                if self.pull && !reads && !of_a_pull {
                    // GitHub refuses it too when the pull request comes from somebody else
                    but(refused(), &format!("no right for {} in the run of a pull request", shape(asked.method, &parts)))
                } else if may == Some(false) {
                    refused()
                } else {
                    let said = self.about_the_repository(asked, rest, body);
                    match (may, &said) {
                        (None, Ok(Provided { unknown: None, .. })) => but(said, "the workflow names no permissions, and the call was allowed"),
                        _ => said,
                    }
                }
            }
            (_, ["rate_limit"]) => good(&json!({"resources": {"core": {"limit": 5000, "remaining": 5000, "reset": reset(), "used": 0}}, "rate": {"limit": 5000, "remaining": 5000, "reset": reset(), "used": 0}})),
            // as the token of a workflow gets it
            (_, ["user"]) => Err(Answer::error(403, "Resource not accessible by integration")),
            _ => Ok(unknown(&shape(asked.method, &parts))),
        };
        Some(finished(asked, said.unwrap_or_else(Provided::whole)))
    }
}

fn reset() -> u64 {
    crate::clock::now_s() / 3600 * 3600 + 3600
}

/// What the clients of GitHub look for in every answer: how many calls are left, and a mark by which they ask again.
fn finished(asked: &Asked<'_>, provided: Provided) -> Provided {
    let Reply::Whole(mut answer) = provided.reply else { return provided };
    if answer.status == 200 && asked.method == "GET" {
        let mark = format!("\"{}\"", &encode_hex(&sha256_parts(&[&answer.body]))[..32]);
        if asked.head.header("if-none-match").is_some_and(|marks| marks.split(',').any(|there| there.trim().trim_start_matches("W/") == mark)) {
            answer = Answer { status: 304, headers: Vec::new(), body: Vec::new() };
        }
        answer = answer.with("ETag", mark);
    }
    answer = answer.with("X-RateLimit-Limit", "5000").with("X-RateLimit-Remaining", "5000").with("X-RateLimit-Used", "0").with("X-RateLimit-Reset", reset().to_string()).with("X-GitHub-Media-Type", "github.v3; format=json");
    Provided { reply: Reply::Whole(answer), ..provided }
}

impl Provider for Local {
    fn takes(&self, asked: &Asked<'_>) -> bool {
        let parts: Vec<&str> = asked.parts.iter().map(String::as_str).collect();
        let own = |owner: &str, name: &str| format!("{owner}/{name}").eq_ignore_ascii_case(&self.repository);
        match (asked.host, &parts[..]) {
            // another repository is read from GitHub, when azci.json opens that
            ("api.github.com" | "uploads.github.com", ["repos", owner, name, ..]) => own(owner, name) || asked.method != "GET",
            ("api.github.com" | "uploads.github.com", _) => true,
            ("objects.githubusercontent.com", ["azci", ..]) => true,
            ("github.com", [owner, name, ..]) => own(owner, name.trim_end_matches(".git")),
            _ => false,
        }
    }

    fn answer(&self, asked: &Asked<'_>, body: &mut dyn Read) -> Option<Provided> {
        match asked.host {
            "api.github.com" | "uploads.github.com" => self.api(asked, body),
            // where the answers above lead to
            "objects.githubusercontent.com" if asked.parts.first().is_some_and(|first| first == "azci") => {
                let parts: Vec<&str> = asked.parts[1..].iter().map(String::as_str).collect();
                let said = github_runs::file(self, &parts).or_else(|| github_releases::file(self, &parts)).unwrap_or_else(|| Err(missing()));
                Some(said.unwrap_or_else(Provided::whole))
            }
            "github.com" => {
                let parts: Vec<&str> = asked.parts.iter().map(String::as_str).collect();
                let [owner, name, rest @ ..] = &parts[..] else { return None };
                if !format!("{owner}/{}", name.trim_end_matches(".git")).eq_ignore_ascii_case(&self.repository) {
                    return None;
                }
                Some(match (asked.method, rest) {
                    ("GET", ["releases", "latest", "download", file]) => github_releases::found(self, None, file),
                    ("GET", ["releases", "download", tag @ .., file]) if !tag.is_empty() => github_releases::found(self, Some(&tag.join("/")), file),
                    (_, ["info", "refs"] | ["git-upload-pack"] | ["git-receive-pack"]) => unknown("git over https to the repository of the job (its files are in the job already)"),
                    _ => unknown(&format!("{} github.com/{{repo}}/{}", asked.method, crate::textfmt::cut(&rest.join("/"), 60))),
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "github_api_test.rs"]
pub(crate) mod tests;
