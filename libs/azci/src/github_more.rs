//! More of the calls under `repos/OWNER/NAME` (`github_api.rs`): commits, comparisons and refs from the clone, and the small things that a job
//! writes and reads again (`github_kept.rs`).

use std::io::Read;

use serde_json::{json, Value};

use crate::{
    door::Asked,
    door_http::Answer,
    github_api::{broken, but, encoded, good, missing, number_of, only_here, paged, paged_as, question, unknown, with_patch, wrote, Local, Said, LONGEST_COMMENT, NO_PATCHES},
    github_kept::{CHECKS, GONE, ITEMS, LABELS, MOST_OF_ONE, REACTIONS, REFS, REVIEWS},
};

/// So many commits and files has a comparison, as at GitHub.
const MOST_COMMITS: usize = 250;
const MOST_FILES: usize = 300;
/// So many commits of a history are looked at.
const MOST_OF_HISTORY: usize = 1_000;
static CONTENTS: [&str; 8] = ["+1", "-1", "laugh", "confused", "heart", "hooray", "rocket", "eyes"];
/// What git log prints of a commit.
static FORMAT: &str = "--format=%H%x00%T%x00%P%x00%an%x00%ae%x00%aI%x00%cn%x00%ce%x00%cI%x00%B";
/// The parts of [`FORMAT`]. No part can hold the zero byte between them.
const PARTS: usize = 10;
/// The most that git log prints for an answer.
const LONGEST_LOG: usize = 16 << 20;

fn invalid(why: &str) -> Answer {
    Answer::error(422, &format!("Validation Failed: {why}"))
}

fn there_already(resource: &str, field: &str) -> Answer {
    Answer::json(422, &json!({"message": "Validation Failed", "errors": [{"resource": resource, "field": field, "code": "already_exists"}], "status": "422"}))
}

fn empty() -> Answer {
    Answer { status: 204, headers: Vec::new(), body: Vec::new() }
}

/// A text of a question that is kept: one line of at most `most` letters.
fn line_of(value: &Value, most: usize) -> Result<String, Answer> {
    let text = value.as_str().unwrap_or("");
    if text.chars().count() > most || text.contains(['\n', '\0']) { Err(invalid("a text is too long")) } else { Ok(text.to_string()) }
}

pub fn is_ref(full: &str) -> bool {
    let name = full.strip_prefix("refs/heads/").or_else(|| full.strip_prefix("refs/tags/")).unwrap_or("");
    // a branch with the name of a commit would be taken for it, here as at GitHub
    let is_sha = matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit());
    let plain = |part: &str| !part.is_empty() && !part.starts_with(['.', '-']) && !part.ends_with('.') && !part.ends_with(".lock");
    !is_sha && name.len() <= 200 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/+@".contains(&b)) && name.split('/').all(plain) && !name.contains("..") && !name.contains("@{")
}

impl Local {
    /// Commits as the REST calls give them, in the order of `git log` with these words.
    pub fn commits_json(&self, words: &[&str]) -> Option<Vec<Value>> {
        let out = self.git_text(&[&["log", "-z", "--no-show-signature", "--no-color", FORMAT][..], words].concat(), LONGEST_LOG)?;
        let text = String::from_utf8_lossy(&out).into_owned();
        let one = |parts: &[&str]| {
            let [sha, tree, parents, author, author_mail, authored, committer, committer_mail, committed, message] = *parts else { return None };
            Some(json!({
                "sha": sha, "url": self.url(&format!("/commits/{sha}")), "html_url": self.page(&format!("/commit/{sha}")),
                "commit": {
                    "message": message.trim_end(), "tree": {"sha": tree, "url": self.url(&format!("/git/trees/{tree}"))},
                    "author": {"name": author, "email": author_mail, "date": authored}, "committer": {"name": committer, "email": committer_mail, "date": committed},
                },
                // whose account an address is knows GitHub
                "author": null, "committer": null,
                "parents": parents.split_whitespace().map(|sha| json!({"sha": sha, "url": self.url(&format!("/commits/{sha}"))})).collect::<Vec<_>>(),
            }))
        };
        let parts: Vec<&str> = text.split('\0').collect();
        Some(parts.chunks(PARTS).filter_map(one).collect())
    }

    /// `commits?sha=&since=&until=&path=`
    fn history(&self, asked: &Asked<'_>) -> Said {
        let given = |name: &str| asked.asks(name).filter(|value| !value.is_empty());
        if let Some(name) = ["author", "committer"].into_iter().find(|name| given(name).is_some()) {
            return Ok(unknown(&format!("a list of commits by {name}")));
        }
        let sha = self.commit_of(&given("sha").map_or_else(|| self.main_branch(), str::to_string)).ok_or_else(missing)?;
        let mut words = vec!["-n".to_string(), MOST_OF_HISTORY.to_string()];
        for name in ["since", "until"] {
            if let Some(value) = given(name) {
                if !value.bytes().all(|b| b.is_ascii_digit() || b"-:TZ+.".contains(&b)) {
                    return Err(invalid(name));
                }
                // git takes a day without a time for that day at this time of the day
                words.push(format!("--{name}={value}{}", if value.contains('T') { "" } else { "T00:00:00Z" }));
            }
        }
        words.extend(["--end-of-options".to_string(), sha]);
        if let Some(path) = given("path") {
            words.extend(["--".to_string(), format!(":(literal){path}")]);
        }
        let list = self.commits_json(&words.iter().map(String::as_str).collect::<Vec<_>>()).ok_or_else(|| broken("git log"))?;
        let cut = list.len() >= MOST_OF_HISTORY;
        let said = paged(asked, list, None);
        if cut { but(said, &format!("the first {MOST_OF_HISTORY} commits and no more")) } else { said }
    }

    /// One side of a comparison: a branch, a tag or a commit of this repository, `owner:branch` too.
    fn side(&self, name: &str) -> Option<Result<String, Answer>> {
        let own = self.repository.split('/').next().unwrap_or("");
        let name = match name.split_once(':') {
            Some((owner, branch)) if owner.eq_ignore_ascii_case(own) && !branch.contains(':') => branch,
            Some(_) => return None,
            None => name,
        };
        Some(self.commit_of(name).ok_or_else(missing))
    }

    /// The two commits of `BASE...HEAD`.
    fn sides(&self, span: &str) -> Result<Option<(String, String)>, Answer> {
        let (base, head) = span.split_once("...").ok_or_else(missing)?;
        let (Some(base), Some(head)) = (self.side(base), self.side(head)) else { return Ok(None) };
        Ok(Some((base?, head?)))
    }

    /// `compare/BASE...HEAD` as a diff or patches.
    pub fn comparison_as_text(&self, span: &str, patch: bool) -> Said {
        match self.sides(span)? {
            Some((base, head)) => self.text_of(&base, &head, patch),
            None => Ok(unknown("a comparison with another repository")),
        }
    }

    fn comparison(&self, asked: &Asked<'_>, span: &str) -> Said {
        let Some((base, head)) = self.sides(span)? else { return Ok(unknown("a comparison with another repository")) };
        let from = self.git_line(&["merge-base", &base, &head]).ok_or_else(|| Answer::error(404, "No common ancestor"))?;
        let (ahead, behind) = self.ahead(&base, &head).zip(self.ahead(&head, &base)).ok_or_else(|| broken("git rev-list"))?;
        let status = match (ahead, behind) {
            (0, 0) => "identical",
            (_, 0) => "ahead",
            (0, _) => "behind",
            _ => "diverged",
        };
        let commits = self.commits_json(&["--reverse", "-n", &MOST_COMMITS.to_string(), "--end-of-options", &format!("{base}..{head}")]).ok_or_else(|| broken("git log"))?;
        let one = |sha: &str| self.commits_json(&["-n", "1", "--end-of-options", sha]).and_then(|mut list| list.pop());
        let mut files = self.changed(&from, &head).ok_or_else(|| broken("git diff"))?;
        files.truncate(MOST_FILES);
        let patches = self.patches(&from, &head);
        let files: Vec<Value> = files.into_iter().map(|one| with_patch(one, patches.as_ref())).collect();
        let value = json!({
            "status": status, "ahead_by": ahead, "behind_by": behind, "total_commits": ahead, "commits": commits, "files": files, "base_commit": one(&base), "merge_base_commit": one(&from),
            "url": self.url(&format!("/compare/{span}")), "html_url": self.page(&format!("/compare/{span}")),
        });
        let many = asked.asks("page").is_some_and(|page| page != "1");
        if many || ahead > MOST_COMMITS as u64 {
            but(good(&value), &format!("the last {MOST_COMMITS} commits of a comparison, on one page"))
        } else if patches.is_none() {
            but(good(&value), NO_PATCHES)
        } else {
            good(&value)
        }
    }

    /// `git/commits/SHA`
    fn bare_commit(&self, sha: &str) -> Said {
        let whole = self.commit_of(sha).filter(|found| found == sha).and_then(|sha| self.commits_json(&["-n", "1", &sha])?.pop()).ok_or_else(missing)?;
        let inner = &whole["commit"];
        good(&json!({"sha": sha, "url": self.url(&format!("/git/commits/{sha}")), "html_url": whole["html_url"], "message": inner["message"], "tree": inner["tree"], "author": inner["author"], "committer": inner["committer"], "parents": whole["parents"]}))
    }

    /// The branches or the tags, each with the object it points to: a tag with a message is an object of its own, and no commit.
    pub fn objects(&self, kind: &str) -> Vec<(String, String, String)> {
        let commits = if kind == "heads" { self.branches() } else { self.names("refs/tags") };
        let own: std::collections::HashMap<String, (String, String)> = if kind == "heads" {
            std::collections::HashMap::new()
        } else {
            let text = self.git_line(&["for-each-ref", "--format=%(refname:lstrip=2)%00%(objectname)%00%(objecttype)", "refs/tags"]).unwrap_or_default();
            text.lines().filter_map(|line| { let mut parts = line.split('\0'); Some((parts.next()?.to_string(), (parts.next()?.to_string(), parts.next()?.to_string()))) }).collect()
        };
        let here = self.refs_here();
        let object = |(name, commit): (String, String)| {
            // a tag with a message can have been pushed here, too
            let pushed = here.get(&format!("refs/{kind}/{name}")).and_then(|one| one["sha"].as_str()).filter(|id| **id != *commit && self.git_line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{id}^{{commit}}")]).as_deref() == Some(&commit));
            match (pushed, own.get(&name)) {
                (Some(id), _) => (name, id.to_string(), "tag".to_string()),
                (None, Some((sha, what))) if !here.contains_key(&format!("refs/tags/{name}")) => (name, sha.clone(), what.clone()),
                _ => (name, commit, "commit".to_string()),
            }
        };
        commits.into_iter().map(object).collect()
    }

    fn ref_json(&self, kind: &str, (name, sha, what): &(String, String, String)) -> Value {
        let of = if what == "tag" { "tags" } else { "commits" };
        json!({"ref": format!("refs/{kind}/{name}"), "node_id": format!("REF_{kind}/{name}"), "url": self.url(&format!("/git/refs/{kind}/{name}")), "object": {"type": what, "sha": sha, "url": self.url(&format!("/git/{of}/{sha}"))}})
    }

    /// `git/tags/SHA`: a tag with a message, by its own object.
    fn tag_object(&self, sha: &str) -> Said {
        let is_sha = sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit());
        let is_told = is_sha && self.git_line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{sha}^{{commit}}")]).is_some_and(|commit| self.is_told(&commit));
        let text = is_told.then(|| self.git_line(&["cat-file", "tag", sha])).flatten().ok_or_else(missing)?;
        let (head, message) = text.split_once("\n\n").unwrap_or((&text, ""));
        let field = |name: &str| head.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')).unwrap_or("");
        let tagger = field("tagger");
        good(&json!({
            "sha": sha, "tag": field("tag"), "message": message, "object": {"sha": field("object"), "type": field("type")}, "url": self.url(&format!("/git/tags/{sha}")),
            "tagger": {"name": tagger.split(" <").next(), "email": tagger.split_once('<').and_then(|(_, rest)| rest.split('>').next())},
        }))
    }

    /// A ref that a job makes, moves (`sha`) or deletes. It is a line in a file: the clone stays as it is, and nothing is pushed.
    fn write_ref(&self, full: &str, sha: Option<&str>, force: bool) -> Result<(), Answer> {
        let (kind, name) = full.strip_prefix("refs/").and_then(|rest| rest.split_once('/')).ok_or_else(missing)?;
        if !is_ref(full) {
            return Err(invalid("the ref is no refs/heads/NAME and no refs/tags/NAME"));
        }
        if let Some(sha) = sha {
            if self.commit_of(sha).as_deref() != Some(sha) {
                return Err(Answer::error(422, "Object does not exist"));
            }
        }
        let all = self.objects(kind);
        let below = |one: &str, other: &str| one.strip_prefix(other).is_some_and(|rest| rest.starts_with('/'));
        if let Some((there, ..)) = all.iter().find(|(there, ..)| sha.is_some() && (below(there, name) || below(name, there))) {
            return Err(Answer::error(422, &format!("{full} cannot be beside refs/{kind}/{there}")));
        }
        let now = all.into_iter().find(|(there, ..)| there == name).map(|(there, ..)| there).and_then(|_| self.commit_of(full));
        if let (Some(now), Some(sha), false) = (&now, sha, force) {
            if self.git(&["merge-base", "--is-ancestor", now, sha]).is_none() {
                return Err(Answer::error(422, "Update is not a fast forward"));
            }
        }
        let real = self.real_ref(full);
        self.change_kept(REFS, full, |one| {
            // back to what the clone says: nothing is kept
            *one = if sha.map(str::to_string) == real { Value::Null } else { self.moved(sha, real) };
            Ok(())
        })
    }

    fn change_ref(&self, method: &str, rest: &[&str], body: &mut dyn Read) -> Said {
        let shown = |full: &str| full.replacen("refs/heads/", "the branch ", 1).replacen("refs/tags/", "the tag ", 1);
        if method == "POST" {
            let value = question(body)?;
            let (full, sha) = (value["ref"].as_str().unwrap_or(""), value["sha"].as_str().unwrap_or(""));
            if is_ref(full) && self.has_ref(full) {
                return Err(Answer::error(422, "Reference already exists"));
            }
            self.write_ref(full, Some(sha), true)?;
            let (kind, name) = full[5..].split_once('/').unwrap_or(("heads", full));
            return wrote(Answer::json(201, &self.ref_json(kind, &(name.to_string(), sha.to_string(), "commit".to_string()))), format!("{} at {sha}, kept on this machine: nothing was pushed", shown(full)));
        }
        let full = format!("refs/{}", rest.join("/"));
        if !is_ref(&full) || !self.has_ref(&full) {
            return Err(Answer::error(422, "Reference does not exist"));
        }
        if method == "DELETE" {
            self.write_ref(&full, None, true)?;
            return wrote(empty(), format!("{} is gone, on this machine: nothing was pushed", shown(&full)));
        }
        let value = question(body)?;
        let sha = value["sha"].as_str().unwrap_or("");
        self.write_ref(&full, Some(sha), value["force"] == true)?;
        wrote(Answer::json(200, &json!({"ref": full, "object": {"type": "commit", "sha": sha}})), format!("{} at {sha}, kept on this machine: nothing was pushed", shown(&full)))
    }

    fn has_ref(&self, full: &str) -> bool {
        let Some((kind, name)) = full.strip_prefix("refs/").and_then(|rest| rest.split_once('/')) else { return false };
        self.objects(kind).iter().any(|(there, ..)| there == name)
    }

    fn label_json(&self, one: &Value) -> Value {
        let name = one["name"].as_str().unwrap_or("");
        json!({"id": number_of(&["label", name]), "node_id": format!("L_{name}"), "name": name, "color": one["color"], "description": one["description"], "default": false, "url": self.url(&format!("/labels/{}", encoded(name)))})
    }

    /// `labels` and `labels/NAME` of the repository.
    fn label(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Said {
        static ONLY: &str = "only the labels that this machine knows";
        let find = |name: &str| Ok(self.labels_here()?.into_iter().find(|one| one["name"].as_str().is_some_and(|there| there.eq_ignore_ascii_case(name))));
        let write = |old: Option<&Value>, value: &Value| -> Result<Value, Answer> {
            let name = line_of(value.get("new_name").unwrap_or(&value["name"]), 50)?;
            let name = if name.is_empty() { old.and_then(|one| one["name"].as_str()).unwrap_or("").to_string() } else { name };
            if name.is_empty() {
                return Err(invalid("name is missing"));
            }
            let given = |key: &str, other: &str| if value[key].is_null() { old.and_then(|one| one[key].as_str()).unwrap_or(other).to_string() } else { value[key].as_str().unwrap_or(other).trim_start_matches('#').to_string() };
            let one = json!({"name": name, "color": line_of(&json!(given("color", "ededed")), 6)?, "description": line_of(&json!(given("description", "")), 100)?});
            if let Some(before) = old.and_then(|one| one["name"].as_str()).filter(|before| !before.eq_ignore_ascii_case(&name)) {
                self.change_kept(LABELS, &before.to_lowercase(), |there| { *there = json!({"gone": true}); Ok(()) })?;
            }
            self.change_kept(LABELS, &name.to_lowercase(), |there| { *there = one.clone(); Ok(()) })?;
            Ok(one)
        };
        match (asked.method, rest) {
            ("GET", []) => but(paged_as(asked, self.labels_here()?, None, |one| self.label_json(&one)), ONLY),
            ("GET", [name]) => find(name)?.map_or_else(|| but(Err(missing()), ONLY), |one| good(&self.label_json(&one))),
            ("POST", []) => {
                let value = question(body)?;
                let name = value["name"].as_str().unwrap_or("");
                // a label that only a workflow names is made for the first time now
                let kept = self.kept(LABELS)?[name.to_lowercase()].clone();
                if kept.is_object() && kept["gone"] != true {
                    return Err(there_already("Label", "name"));
                }
                let one = write(None, &value)?;
                wrote(Answer::json(201, &self.label_json(&one)), format!("the label {}, kept on this machine", one["name"].as_str().unwrap_or("")))
            }
            ("PATCH", [name]) => {
                let old = find(name)?.ok_or_else(missing)?;
                let one = write(Some(&old), &question(body)?)?;
                wrote(Answer::json(200, &self.label_json(&one)), format!("the label {}, kept on this machine", one["name"].as_str().unwrap_or("")))
            }
            ("DELETE", [name]) => {
                find(name)?.ok_or_else(missing)?;
                self.change_kept(LABELS, &name.to_lowercase(), |there| { *there = json!({"gone": true}); Ok(()) })?;
                wrote(empty(), format!("the label {name} is gone, on this machine"))
            }
            _ => Ok(unknown(&format!("{} repos/{{repo}}/labels", asked.method))),
        }
    }

    /// The reactions to a comment, an issue or a release: `at` names it.
    fn reactions(&self, asked: &Asked<'_>, at: &str, rest: &[&str], body: &mut dyn Read) -> Said {
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        match (asked.method, rest) {
            ("GET", []) => {
                let kept = list(&self.kept(REACTIONS)?[at]);
                but(paged(asked, kept.into_iter().filter(|one| asked.asks("content").is_none_or(|content| one["content"] == content)).collect(), None), "only the reactions that were set here")
            }
            ("POST", []) => {
                let value = question(body)?;
                let content = value["content"].as_str().filter(|content| CONTENTS.contains(content)).ok_or_else(|| invalid("content"))?;
                let one = json!({"id": number_of(&["reaction", at, content]), "content": content, "user": {"login": "github-actions[bot]", "type": "Bot"}, "created_at": crate::clock::iso_time(crate::clock::now_ms())});
                let new = self.change_kept(REACTIONS, at, |there| {
                    let mut kept = list(there);
                    let new = !kept.iter().any(|other| other["id"] == one["id"]);
                    if new {
                        kept.push(one.clone());
                    }
                    *there = json!(kept);
                    Ok(new)
                })?;
                wrote(Answer::json(if new { 201 } else { 200 }, &one), format!("the reaction {content}, kept on this machine"))
            }
            ("DELETE", [id]) => self.change_kept(REACTIONS, at, |there| {
                let mut kept = list(there);
                let before = kept.len();
                kept.retain(|one| one["id"].to_string() != *id);
                if kept.len() == before {
                    return Err(missing());
                }
                *there = json!(kept);
                wrote(empty(), "a reaction is gone, on this machine".to_string())
            }),
            _ => Ok(unknown(&format!("{} of a reaction", asked.method))),
        }
    }

    /// Writes a review down, and gives it as the REST calls do.
    pub fn add_review(&self, number: u64, event: &str, text: &str, commit: Option<&str>) -> Result<Value, Answer> {
        let state = match event {
            "APPROVE" => "APPROVED",
            "REQUEST_CHANGES" => "CHANGES_REQUESTED",
            "COMMENT" => "COMMENTED",
            "" => "PENDING",
            _ => return Err(invalid("event")),
        };
        if text.len() > LONGEST_COMMENT || (text.trim().is_empty() && matches!(event, "REQUEST_CHANGES" | "COMMENT")) {
            return Err(invalid("the text of the review is missing or too long"));
        }
        self.change_kept(REVIEWS, &number.to_string(), |there| {
            let mut kept = there.as_array().cloned().unwrap_or_default();
            if kept.len() >= MOST_OF_ONE {
                kept.remove(0);
            }
            let at = crate::clock::iso_time(crate::clock::now_ms());
            let id = number_of(&["review", &number.to_string(), &at, &kept.last().map_or(0, |one| one["id"].as_u64().unwrap_or(0)).to_string()]);
            let one = json!({"id": id, "node_id": format!("PRR_{id}"), "state": state, "body": text, "commit_id": commit, "submitted_at": at, "user": {"login": "github-actions[bot]", "type": "Bot"}, "author_association": "NONE", "html_url": self.page(&format!("/pull/{number}#pullrequestreview-{id}"))});
            kept.push(one.clone());
            *there = json!(kept);
            Ok(one)
        })
    }

    pub fn reviews_of(&self, number: u64) -> Result<Vec<Value>, Answer> {
        Ok(self.kept(REVIEWS)?[number.to_string()].as_array().cloned().unwrap_or_default())
    }

    fn review(&self, asked: &Asked<'_>, number: &str, rest: &[&str], body: &mut dyn Read) -> Said {
        let number = number.parse::<u64>().map_err(|_| missing())?;
        match (asked.method, rest) {
            ("GET", []) => but(paged(asked, self.reviews_of(number)?, None), "only the reviews that were written here"),
            ("POST", []) => {
                let value = question(body)?;
                if value["comments"].as_array().is_some_and(|list| !list.is_empty()) {
                    return Ok(unknown("a review with comments on lines"));
                }
                let one = self.add_review(number, value["event"].as_str().unwrap_or(""), value["body"].as_str().unwrap_or(""), value["commit_id"].as_str())?;
                let said = wrote(Answer::json(200, &one), format!("a review of #{number}, {}, kept on this machine", one["state"].as_str().unwrap_or("")));
                if one["state"] == "APPROVED" && !asked.person { but(said, MAY_APPROVE) } else { said }
            }
            ("PUT", [id, "dismissals"]) => {
                let one = self.change_kept(REVIEWS, &number.to_string(), |there| {
                    let one = there.as_array_mut().into_iter().flatten().find(|one| one["id"].to_string() == *id).ok_or_else(missing)?;
                    one["state"] = json!("DISMISSED");
                    Ok(one.clone())
                })?;
                wrote(Answer::json(200, &one), format!("a review of #{number} counts no more, on this machine"))
            }
            _ => Ok(unknown(&format!("{} of a review", asked.method))),
        }
    }

    /// The checks of a commit: those that a job has written, and the jobs of the runs of this machine.
    pub fn checks_of(&self, sha: &str) -> Result<Vec<Value>, Answer> {
        let mut found = self.kept(CHECKS)?[sha].as_array().cloned().unwrap_or_default();
        found.reverse();
        found.extend(self.jobs_at(sha));
        Ok(found)
    }

    fn write_check(&self, id: Option<&str>, body: &mut dyn Read) -> Said {
        let value = question(body)?;
        let now = crate::clock::iso_time(crate::clock::now_ms());
        let take = |one: &mut Value| -> Result<(), Answer> {
            for key in ["name", "status", "conclusion", "started_at", "completed_at", "details_url", "external_id", "output"] {
                if !value[key].is_null() {
                    one[key] = value[key].clone();
                }
            }
            if !one["conclusion"].is_null() {
                one["status"] = json!("completed");
                if one["completed_at"].is_null() {
                    one["completed_at"] = json!(now);
                }
            }
            if one.to_string().len() > 2 * LONGEST_COMMENT { Err(invalid("the check is too long")) } else { Ok(()) }
        };
        let (status, one) = match id {
            None => {
                let name = line_of(&value["name"], 200)?;
                let sha = value["head_sha"].as_str().and_then(|sha| self.commit_of(sha)).ok_or_else(|| invalid("head_sha is no commit of this clone"))?;
                if name.is_empty() {
                    return Err(invalid("name is missing"));
                }
                let one = self.change_kept(CHECKS, &sha, |there| {
                    let mut kept = there.as_array().cloned().unwrap_or_default();
                    if kept.len() >= MOST_OF_ONE {
                        kept.remove(0);
                    }
                    let id = number_of(&["check", &sha, &name, &now, &kept.last().map_or(0, |one| one["id"].as_u64().unwrap_or(0)).to_string()]);
                    let mut one = json!({"id": id, "name": name, "head_sha": sha, "status": "queued", "conclusion": null, "started_at": now, "completed_at": null, "html_url": self.page(&format!("/runs/{id}")), "url": self.url(&format!("/check-runs/{id}")), "app": {"slug": "github-actions", "name": "GitHub Actions"}, "output": {"title": null, "summary": null, "text": null}});
                    take(&mut one)?;
                    kept.push(one.clone());
                    *there = json!(kept);
                    Ok(one)
                })?;
                (201, one)
            }
            Some(id) => {
                let all = self.kept(CHECKS)?;
                let sha = all.as_object().into_iter().flatten().find(|(_, list)| list.as_array().into_iter().flatten().any(|one| one["id"].to_string() == id)).map(|(sha, _)| sha.clone()).ok_or_else(missing)?;
                let one = self.change_kept(CHECKS, &sha, |there| {
                    let one = there.as_array_mut().into_iter().flatten().find(|one| one["id"].to_string() == id).ok_or_else(missing)?;
                    take(one)?;
                    Ok(one.clone())
                })?;
                (200, one)
            }
        };
        wrote(Answer::json(status, &one), format!("the check {}: {}, kept on this machine", one["name"].as_str().unwrap_or(""), one["conclusion"].as_str().or(one["status"].as_str()).unwrap_or("")))
    }

    /// `commits/REF/status`: the newest status of each context, and what they come to.
    fn combined(&self, name: &str) -> Said {
        let sha = self.commit_of(name).ok_or_else(missing)?;
        let mut seen = std::collections::BTreeSet::new();
        let list: Vec<Value> = self.statuses_of(&sha)?.into_iter().filter(|one| seen.insert(one["context"].to_string())).collect();
        let any = |states: &[&str]| list.iter().any(|one| one["state"].as_str().is_some_and(|state| states.contains(&state)));
        let state = if any(&["error", "failure"]) { "failure" } else if list.is_empty() || any(&["pending"]) { "pending" } else { "success" };
        but(good(&json!({"state": state, "sha": sha, "total_count": list.len(), "statuses": list, "repository": self.repository_json(), "url": self.url(&format!("/commits/{sha}/status"))})), "the statuses that were set here and no others")
    }

    /// What `gh release create --generate-notes` writes: the commits since the release before.
    pub fn notes_for(&self, tag: &str, since: Option<&str>, target: Option<&str>) -> Result<Value, Answer> {
        let at = self.commit_of(&format!("refs/tags/{tag}")).or_else(|| self.commit_of(target.unwrap_or(""))).or_else(|| self.commit_of(&self.main_branch())).ok_or_else(|| invalid("the target is no commit of this clone"))?;
        let before = match since {
            Some(name) => Some(self.commit_of(name).map(|_| name.to_string()).ok_or_else(|| invalid("previous_tag_name"))?),
            None => self.git_line(&["describe", "--tags", "--abbrev=0", &format!("--exclude={tag}"), &at]),
        };
        let from = before.as_ref().and_then(|before| self.commit_of(&format!("refs/tags/{before}")).or_else(|| self.commit_of(before)));
        let span = from.map_or_else(|| at.clone(), |from| format!("{from}..{at}"));
        let commits = self.commits_json(&["--no-merges", "-n", &MOST_COMMITS.to_string(), "--end-of-options", &span]).ok_or_else(|| broken("git log"))?;
        let mut text = String::from("## What's Changed\n");
        for one in &commits {
            let subject = one["commit"]["message"].as_str().unwrap_or("").lines().next().unwrap_or("");
            text.push_str(&format!("* {subject} by {} in {}\n", one["commit"]["author"]["name"].as_str().unwrap_or(""), one["html_url"].as_str().unwrap_or("")));
        }
        let from = before.map_or_else(|| self.page(&format!("/commits/{tag}")), |before| self.page(&format!("/compare/{before}...{tag}")));
        text.push_str(&format!("\n\n**Full Changelog**: {from}"));
        Ok(json!({"name": tag, "body": text}))
    }

    /// Whether somebody may write here. Who pushed or started this run does: GitHub lets nobody else.
    fn permission(&self, person: &str) -> Said {
        let own = self.facts.field("actor").is_some_and(|actor| actor.eq_ignore_ascii_case(person));
        if own && !self.pull && matches!(self.facts.field("event_name"), Some("push" | "workflow_dispatch")) {
            return but(good(&json!({"permission": "write", "role_name": "write", "user": {"login": person}})), "whether this person may do more than write");
        }
        Ok(unknown("the rights of a person: only GitHub knows them"))
    }

    /// The commits of a pull request, and the pull requests of a commit.
    fn commits_of_pull(&self, asked: &Asked<'_>, number: &str) -> Said {
        let one = number.parse().map_err(|_| missing()).and_then(|number| self.item(number)).and_then(|one| if one["pull"] == true { Ok(one) } else { Err(missing()) });
        let one = match one {
            Ok(one) => one,
            Err(answer) => return only_here(Err(answer), &format!("no word of the pull request {number} on this machine; GitHub was not asked")),
        };
        let side = |key: &str| one[key].as_str().and_then(|sha| self.commit_of(sha));
        let (Some(base), Some(head)) = (side("base_sha"), side("head_sha")) else { return Ok(unknown("the commits of a pull request that are not in this clone")) };
        paged(asked, self.commits_json(&["--reverse", "-n", &MOST_COMMITS.to_string(), "--end-of-options", &format!("{base}..{head}")]).ok_or_else(|| broken("git log"))?, None)
    }

    fn pulls_of_commit(&self, asked: &Asked<'_>, name: &str) -> Said {
        let sha = self.commit_of(name).ok_or_else(missing)?;
        let holds = |one: &Value| {
            let (Some(base), Some(head)) = (one["base_sha"].as_str(), one["head_sha"].as_str()) else { return false };
            one["pull"] == true && (head == sha || (self.git(&["merge-base", "--is-ancestor", &sha, head]).is_some() && self.git(&["merge-base", "--is-ancestor", &sha, base]).is_none()))
        };
        let found: Vec<Value> = self.items()?.into_iter().take(MOST_OF_ONE).filter(holds).collect();
        let kept = self.set_here()?;
        but(paged_as(asked, found, None, |one| self.rest_json(&one, &kept, true)), "only the pull requests that this machine knows")
    }

    /// `None`: the call is another one. `rest` is what follows `repos/OWNER/NAME`.
    pub fn more(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        Some(match (asked.method, rest) {
            ("GET", ["commits"]) => self.history(asked),
            ("GET", ["compare", span @ ..]) if !span.is_empty() => self.comparison(asked, &span.join("/")),
            ("GET", ["commits", name @ .., "pulls"]) if !name.is_empty() => self.pulls_of_commit(asked, &name.join("/")),
            ("GET", ["commits", name @ .., "status"]) if !name.is_empty() => self.combined(&name.join("/")),
            ("GET", ["commits", name @ .., "check-runs"]) if !name.is_empty() => {
                let fits = |one: &Value| ["check_name", "status"].iter().zip(["name", "status"]).all(|(asks, key)| asked.asks(asks).is_none_or(|value| one[key] == value));
                but(self.commit_of(&name.join("/")).ok_or_else(missing).and_then(|sha| self.checks_of(&sha)).and_then(|list| paged(asked, list.into_iter().filter(fits).collect(), Some("check_runs"))), "only the checks of this machine")
            }
            ("POST", ["check-runs"]) => self.write_check(None, body),
            ("PATCH", ["check-runs", id]) => self.write_check(Some(id), body),
            ("GET", ["pulls", number, "commits"]) => self.commits_of_pull(asked, number),
            (_, ["pulls", number, "reviews", more @ ..]) => self.review(asked, number, more, body),
            ("GET", ["pulls", number, "requested_reviewers"]) => but(self.kept(ITEMS).and_then(|all| {
                let number = number.parse().map_err(|_| missing())?;
                let users: Vec<Value> = self.people_in(&self.own_set(&all, number), number, "reviewers").iter().map(|name| json!({"login": name})).collect();
                good(&json!({"users": users, "teams": []}))
            }), "only the reviewers that were asked here"),
            (method @ ("POST" | "DELETE"), ["pulls" | "issues", number, list @ ("requested_reviewers" | "assignees")]) => {
                let Ok(number) = number.parse::<u64>() else { return Some(Err(missing())) };
                question(body).and_then(|value| {
                    let keys: &[&str] = if *list == "assignees" { &["assignees"] } else { &["reviewers", "team_reviewers"] };
                    let names: Vec<String> = keys.iter().flat_map(|key| crate::github_api::label_names(value[*key].clone())).collect();
                    let kind = keys[0];
                    let now = self.change_people(number, kind, |there| if method == "POST" { there.extend(names) } else { there.retain(|one| !names.contains(one)) })?;
                    let one = self.item(number).and_then(|one| Ok(self.rest_json(&one, &self.set_here()?, rest[0] == "pulls"))).unwrap_or_else(|_| json!({"number": number}));
                    wrote(Answer::json(201, &one), format!("the {kind} of #{number}: {}, kept on this machine", if now.is_empty() { "none".to_string() } else { now.join(", ") }))
                })
            }
            (_, ["issues", "comments", id, "reactions", more @ ..]) => self.reactions(asked, &format!("comment/{id}"), more, body),
            (_, ["pulls", "comments", id, "reactions", more @ ..]) => self.reactions(asked, &format!("line/{id}"), more, body),
            (_, ["issues", id, "reactions", more @ ..]) => self.reactions(asked, &format!("issue/{id}"), more, body),
            (_, ["releases", id, "reactions", more @ ..]) => self.reactions(asked, &format!("release/{id}"), more, body),
            (_, ["labels", more @ ..]) => self.label(asked, more, body),
            ("GET", ["git", "commits", sha]) => self.bare_commit(sha),
            ("GET", ["git", "tags", sha]) => self.tag_object(sha),
            ("GET", ["git", "matching-refs", front @ ..]) => {
                let front = front.join("/");
                let all = ["heads", "tags"].into_iter().flat_map(|kind| self.objects(kind).into_iter().filter(|(name, ..)| format!("{kind}/{name}").starts_with(&front)).map(|one| self.ref_json(kind, &one)).collect::<Vec<_>>()).collect();
                paged(asked, all, None)
            }
            ("GET", ["git", "ref" | "refs", kind @ ("heads" | "tags"), name @ ..]) if !name.is_empty() => {
                let name = name.join("/");
                self.objects(kind).iter().find(|(there, ..)| *there == name).map_or_else(|| Err(missing()), |one| good(&self.ref_json(kind, one)))
            }
            // the name of a branch without its kind is no ref at GitHub either
            ("GET", ["git", "ref", _]) => Err(missing()),
            ("POST", ["git", "refs"]) => self.change_ref("POST", &[], body),
            (method @ ("PATCH" | "DELETE"), ["git", "refs", name @ ..]) if !name.is_empty() => self.change_ref(method, name, body),
            ("GET", ["collaborators", person, "permission"]) => self.permission(person),
            // the cache of azci has other keys: a job can neither see nor clear it
            ("GET", ["actions", "caches"]) => but(good(&json!({"total_count": 0, "actions_caches": []})), "the cache of azci is not in this list"),
            ("DELETE", ["actions", "caches", ..]) => only_here(Err(missing()), "the cache of azci is not in this list"),
            ("DELETE", ["actions", "artifacts", id]) => self.artifact_gone(id),
            // no job waits for a person here
            ("GET", ["actions", "runs", _, "pending_deployments"]) => but(good(&json!([])), "the environments of the repository"),
            ("POST", ["actions", "runs" | "jobs", _, "rerun" | "rerun-failed-jobs"]) => Ok(unknown("a second start of a run: azci run starts it again")),
            ("POST", ["releases", "generate-notes"]) => question(body).and_then(|value| {
                let tag = value["tag_name"].as_str().ok_or_else(|| invalid("tag_name"))?;
                but(good(&self.notes_for(tag, value["previous_tag_name"].as_str(), value["target_commitish"].as_str())?), "release notes from the commits, without pull requests")
            }),
            ("PUT", ["pulls", _, "merge"]) => Ok(unknown("a merge: azci moves no branch")),
            _ => return None,
        })
    }

    /// A job deletes an artifact: it is told no more, and its files stay with the run.
    fn artifact_gone(&self, id: &str) -> Said {
        if !self.has_artifact(id) {
            return Err(missing());
        }
        self.change_kept(GONE, id, |one| { *one = json!(crate::clock::now_ms()); Ok(()) })?;
        wrote(empty(), format!("the artifact {id} is told no more; its files stay with the run"))
    }
}

/// What a report says of an approval by the token of a job.
pub static MAY_APPROVE: &str = "no word on the setting that lets a workflow approve pull requests";

#[cfg(test)]
#[path = "github_more_test.rs"]
mod tests;
