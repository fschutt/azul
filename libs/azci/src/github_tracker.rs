//! Pull requests and issues of a repository as this machine knows them (`github_api.rs`): the one that the event of the run is about, and those that
//! a job has made here. A pull request that is made here is a line in a file; no branch is pushed and nobody is told.
//!
//! The REST calls and the questions of `gh` in GraphQL (`github_graphql.rs`) read the same records.

use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    rc::Rc,
};

use serde_json::{json, Map, Value};

use crate::{
    door::{Asked, Provided},
    door_http::Answer,
    github_api::{but, good, label_names, make_room, missing, number_of, paged_as, question, unknown, wrote, Local, Said, ALLOWED, LONGEST_COMMENT},
    github_graphql::{self, connection, nothing, page, Root},
    github_kept::{SetHere, ITEMS},
    github_more::MAY_APPROVE,
    github_rights::{May, UNSAID},
    github_search,
};

/// Numbers of what is made here begin behind every number that GitHub gives.
const FIRST: u64 = 1_000_001;
const MOST: usize = 5_000;
/// So many of them one run makes.
const MOST_OF_A_RUN: usize = 200;
static FILE: &str = "tracker.json";
/// What a job can change about a pull request or an issue.
static CHANGES: [&str; 5] = ["title", "body", "base", "state", "draft"];
/// Fields that GitHub fills from what this machine does not have.
static UNSURE: [&str; 21] = [
    "reviews", "latestReviews", "reviewRequests", "reviewDecision", "statusCheckRollup", "mergeable", "mergeStateStatus", "autoMergeRequest", "assignees", "assignedActors", "milestone", "projectCards", "projectItems", "comments",
    "reactionGroups", "closingIssuesReferences", "mergeCommit", "mergedAt", "mergedBy", "maintainerCanModify", "stateReason",
];
/// Fields of a repository that its owner sets at GitHub.
static SETTINGS: [&str; 15] = [
    "description", "parent", "isFork", "isArchived", "isPrivate", "visibility", "viewerPermission", "viewerCanAdminister", "hasIssuesEnabled", "hasWikiEnabled", "hasProjectsEnabled", "mergeCommitAllowed", "rebaseMergeAllowed", "squashMergeAllowed",
    "deleteBranchOnMerge",
];
/// What one question in GraphQL may cost: a look at the records of this machine, or a few programs of git.
const MOST_WORK: usize = 6_000;
const LOOK: usize = 1;
const GIT: usize = 20;
static REFUSED: &str = "Resource not accessible by integration";
static NOT_IN_CLONE: &str = "the commits of the pull request are not in this clone";
static MAY_MAKE_PULLS: &str = "no word on the setting that lets a workflow make pull requests";

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| text.len() <= LONGEST_COMMENT)
}

/// The number in `PR_7` or `I_7`.
fn number_in(id: &Value) -> Option<u64> {
    id.as_str()?.rsplit_once('_')?.1.parse().ok()
}

/// What a request says that is not kept here, for the report.
fn not_kept(given: &Value, kept: &[&str]) -> Vec<String> {
    let says = |value: &Value| match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(list) => !list.is_empty(),
        _ => true,
    };
    given.as_object().into_iter().flatten().filter(|(name, value)| !kept.contains(&name.as_str()) && says(value)).take(10).map(|(name, _)| format!("{} is not kept here", crate::textfmt::cut(name, 40))).collect()
}

fn noted(said: Said, notes: &[String]) -> Said {
    if notes.is_empty() { said } else { but(said, &notes.join("; ")) }
}

/// `OPEN`, `CLOSED`, `MERGED`.
fn state_of(one: &Value) -> &'static str {
    match (one["state"] == "open", one["merged"] == true) {
        (true, _) => "OPEN",
        (_, true) => "MERGED",
        _ => "CLOSED",
    }
}

/// What a pull request or an issue is made of.
struct New<'a> {
    pull: bool,
    title: &'a str,
    body: &'a str,
    /// `branch` or `owner:branch`
    head: &'a str,
    base: &'a str,
    draft: bool,
}

impl Local {
    /// The pull request and the issue of the event.
    fn of_event(&self) -> Vec<Value> {
        let record = |key: &str, pull: bool| {
            let one = self.facts.event.as_ref().map(|event| &event[key]).filter(|one| one["number"].is_u64())?;
            Some(json!({
                "number": one["number"], "pull": pull, "title": one["title"], "body": one["body"], "state": one["state"].as_str().unwrap_or("open"), "merged": one["merged"] == true || one["merged_at"].is_string(), "draft": one["draft"] == true,
                "head": one["head"]["ref"], "base": one["base"]["ref"], "head_sha": one["head"]["sha"], "base_sha": one["base"]["sha"], "author": one["user"]["login"], "at": one["created_at"], "here": false,
                "fork": one["head"]["repo"]["full_name"].as_str().is_some_and(|name| !name.eq_ignore_ascii_case(&self.repository)), "updated": one["updated_at"],
            }))
        };
        // the issue of a comment on a pull request is that pull request
        let commented = self.facts.event.as_ref().is_some_and(|event| event["issue"]["pull_request"].is_object());
        [record("pull_request", true), record("issue", commented)].into_iter().flatten().collect()
    }

    fn made_here(&self) -> Result<Vec<Value>, Answer> {
        Ok(self.record(&self.folder().join(FILE), json!([]))?.as_array().cloned().unwrap_or_default())
    }

    /// What is known, the newest first. A record: `number`, `pull`, `title`, `body`, `state` (`open`, `closed`), `merged`, `draft`, `head`, `base`, `author`,
    /// `at`, `here`.
    pub fn items(&self) -> Result<Vec<Value>, Answer> {
        let mut list = self.made_here()?;
        list.reverse();
        let kept = self.kept(ITEMS)?;
        list.extend(self.of_event().into_iter().map(|mut one| {
            // what a job has changed about it here counts until something happens to it at GitHub
            let own = self.own_set(&kept, one["number"].as_u64().unwrap_or(0));
            for key in CHANGES.iter().chain(&["updated"]) {
                if !own[*key].is_null() {
                    one[*key] = own[*key].clone();
                }
            }
            one
        }));
        Ok(list)
    }

    pub fn item(&self, number: u64) -> Result<Value, Answer> {
        self.items()?.into_iter().find(|one| one["number"].as_u64() == Some(number)).ok_or_else(missing)
    }

    /// Writes a pull request or an issue down. The second part is for the report.
    fn make(&self, new: &New<'_>) -> Result<(Value, Vec<String>), Answer> {
        let invalid = |why: &str| Answer::error(422, &format!("Validation Failed: {why}"));
        let mut notes = Vec::new();
        let (mut sides, mut head) = ((None, None), "");
        if new.pull {
            let (owner, branch) = new.head.split_once(':').map_or((None, new.head), |(owner, branch)| (Some(owner), branch));
            if owner.is_some_and(|owner| self.repository.split('/').next().is_none_or(|own| !own.eq_ignore_ascii_case(owner))) {
                return Err(Answer::error(501, "azci makes no pull request from another repository: nothing was done"));
            }
            head = branch;
            let (Some((from, known)), Some((to, _))) = (self.branch(head), self.branch(new.base)) else { return Err(invalid("the head or the base is no branch of this clone")) };
            if self.ahead(&to, &from) == Some(0) {
                return Err(invalid(&format!("No commits between {} and {head}", new.base)));
            }
            if !known {
                notes.push(format!("the branch {head} is not at the origin"));
            }
            sides = (Some(from), Some(to));
        }
        let run = self.facts.field("run_id").unwrap_or("");
        self.locked(|folder| {
            let mut list = self.made_here()?;
            if list.iter().filter(|one| one["run"] == run).count() >= MOST_OF_A_RUN {
                return Err(Answer::error(403, &format!("azci: one run makes at most {MOST_OF_A_RUN} pull requests and issues")));
            }
            if new.pull && list.iter().chain(&self.of_event()).any(|one| one["pull"] == true && one["fork"] != true && one["state"] == "open" && one["head"] == head && one["base"] == new.base) {
                return Err(invalid(&format!("a pull request already exists for {head}")));
            }
            let number = list.iter().filter_map(|one| one["number"].as_u64()).max().map_or(FIRST, |last| last + 1);
            let one = json!({
                "number": number, "pull": new.pull, "title": new.title, "body": new.body, "state": "open", "draft": new.draft, "head": head, "base": new.base, "head_sha": sides.0, "base_sha": sides.1,
                "author": "github-actions[bot]", "at": crate::clock::iso_time(crate::clock::now_ms()), "here": true, "fork": false, "run": run,
            });
            // the oldest that is closed goes first
            if list.len() >= MOST {
                list.remove(list.iter().position(|one| one["state"] != "open").unwrap_or(0));
            }
            make_room(&mut list, MOST);
            list.push(one.clone());
            self.keep(&folder.join(FILE), &json!(list))?;
            Ok((one, notes))
        })
    }

    /// Changes a pull request or an issue on this machine: one that was made here, or the one of the event, which stays as it is at GitHub.
    fn change_item(&self, number: u64, pull: Option<bool>, asked: &Value) -> Result<Value, Answer> {
        if let Some(base) = asked["base"].as_str() {
            self.branch(base).ok_or_else(|| Answer::error(422, "Validation Failed: the base is no branch of this clone"))?;
        }
        let fits = |one: &Value| one["number"].as_u64() == Some(number) && pull.is_none_or(|pull| (one["pull"] == true) == pull);
        let take = |one: &mut Value| {
            for key in ["title", "body", "base"] {
                if let Some(value) = text(&asked[key]) {
                    one[key] = json!(value);
                }
            }
            if let Some(state) = asked["state"].as_str().filter(|state| ["open", "closed"].contains(state)) {
                one["state"] = json!(state);
            }
            if let Some(draft) = asked["draft"].as_bool() {
                one["draft"] = json!(draft);
            }
            one["updated"] = json!(crate::clock::iso_time(crate::clock::now_ms()));
        };
        if self.of_event().iter().any(fits) {
            self.change_number(number, |one| {
                take(one);
                Ok(())
            })?;
            return self.item(number);
        }
        self.locked(|folder| {
            let mut list = self.made_here()?;
            let Some(one) = list.iter_mut().find(|one| fits(one)) else {
                return Err(Answer::error(501, &format!("azci knows no #{number} on this machine: nothing was done, and GitHub was not asked")));
            };
            take(one);
            let one = one.clone();
            self.keep(&folder.join(FILE), &json!(list))?;
            Ok(one)
        })
    }

    fn page_of(&self, one: &Value) -> String {
        self.page(&format!("/{}/{}", if one["pull"] == true { "pull" } else { "issues" }, one["number"]))
    }

    /// A record as the REST calls give it; the one of the event as GitHub sent it. `pulls`: for a call under `pulls`, and else under `issues`.
    pub fn rest_json(&self, one: &Value, here: &SetHere, pulls: bool) -> Value {
        let is_pull = one["pull"] == true;
        let number = one["number"].as_u64().unwrap_or(0);
        let set = self.own_set(&here.items, number);
        let mut out = if one["here"] == false {
            let event = self.facts.event.as_ref();
            let mut out = event.map(|event| if is_pull && event["pull_request"]["number"] == one["number"] { event["pull_request"].clone() } else { event["issue"].clone() }).unwrap_or_default();
            if out.is_object() {
                for key in ["title", "body", "state", "draft"] {
                    if one[key] != out[key] && !one[key].is_null() {
                        out[key] = one[key].clone();
                    }
                }
                if out["base"].is_object() {
                    out["base"]["ref"] = one["base"].clone();
                }
                if self.has_own_labels(&here.labels, number) {
                    out["labels"] = json!(self.labels_in(&here.labels, number).iter().map(|name| json!({"name": name})).collect::<Vec<_>>());
                }
            }
            out
        } else {
            let mut out = json!({
                "id": number, "node_id": id_of(one), "number": number, "title": one["title"], "body": one["body"], "state": one["state"], "draft": one["draft"], "user": {"login": one["author"]}, "created_at": one["at"], "updated_at": if one["updated"].is_null() { &one["at"] } else { &one["updated"] }, "html_url": self.page_of(one),
                "url": self.url(&format!("/{}/{number}", if pulls { "pulls" } else { "issues" })), "labels": self.labels_in(&here.labels, number).iter().map(|name| json!({"name": name})).collect::<Vec<_>>(),
            });
            if is_pull {
                for side in ["head", "base"] {
                    out[side] = json!({"ref": one[side], "sha": one[format!("{side}_sha")], "repo": {"full_name": self.repository}});
                }
            }
            for (key, list) in [("assignees", "assignees"), ("requested_reviewers", "reviewers")] {
                out[key] = json!(label_names(set[list].clone()).iter().map(|name| json!({"login": name})).collect::<Vec<_>>());
            }
            out["locked"] = json!(set["locked"] == true);
            out
        };
        if one["here"] == false && out.is_object() {
            for (key, list) in [("assignees", "assignees"), ("requested_reviewers", "reviewers")] {
                if set[list].is_array() {
                    out[key] = json!(label_names(set[list].clone()).iter().map(|name| json!({"login": name})).collect::<Vec<_>>());
                }
            }
        }
        // that is how a client sees that an issue is a pull request
        if is_pull && !pulls && out.is_object() {
            out["pull_request"] = json!({"url": self.url(&format!("/pulls/{}", one["number"])), "html_url": self.page_of(one)});
        }
        out
    }

    fn list_of(&self, asked: &Asked<'_>, pulls: bool) -> Said {
        let given = |name: &str| asked.asks(name).filter(|value| !value.is_empty());
        // a filter that is not known here would give too much
        let filters: &[&str] = if pulls { &[] } else { &["assignee", "mentioned", "milestone", "type"] };
        let sort = given("sort").unwrap_or("created");
        if let Some(name) = filters.iter().copied().find(|name| given(name).is_some()).or((!["created", "updated"].contains(&sort)).then_some("sort")) {
            return Ok(unknown(&format!("a list of {} by {name}", if pulls { "pull requests" } else { "issues" })));
        }
        let state = given("state").unwrap_or("open").to_string();
        let head = given("head").filter(|_| pulls).map(|head| head.split_once(':').map_or((None, head), |(owner, branch)| (Some(owner), branch)));
        let own = self.repository.split('/').next().unwrap_or("");
        let fits_head = |one: &Value| head.is_none_or(|(owner, branch)| one["head"] == branch && owner.is_none_or(|owner| (one["fork"] == true) != owner.eq_ignore_ascii_case(own)));
        let here = self.set_here()?;
        let wanted: Vec<&str> = given("labels").filter(|_| !pulls).map(|names| names.split(',').map(str::trim).filter(|name| !name.is_empty()).collect()).unwrap_or_default();
        let has_labels = |one: &Value| wanted.is_empty() || { let there = self.labels_in(&here.labels, one["number"].as_u64().unwrap_or(0)); wanted.iter().all(|name| there.iter().any(|one| one.eq_ignore_ascii_case(name))) };
        let (by, since) = (given("creator").filter(|_| !pulls), given("since").filter(|_| !pulls));
        let mut list: Vec<Value> = self
            .items()?
            .into_iter()
            .filter(|one| (!pulls || one["pull"] == true) && (state == "all" || one["state"] == state) && fits_head(one) && given("base").filter(|_| pulls).is_none_or(|base| one["base"] == base) && by.is_none_or(|by| one["author"] == by) && since.is_none_or(|since| one["updated"].as_str().or(one["at"].as_str()).is_some_and(|at| at >= since)) && has_labels(one))
            .collect();
        if given("direction").unwrap_or(if pulls && sort == "updated" { "asc" } else { "desc" }) == "asc" {
            list.reverse();
        }
        but(paged_as(asked, list, None, |one| self.rest_json(&one, &here, pulls)), &format!("only the {} that this machine knows", if pulls { "pull requests" } else { "issues" }))
    }

    /// The diff or the patches of a pull request.
    pub fn pull_as_text(&self, number: &str, patch: bool) -> Said {
        let one = number.parse().map_err(|_| missing()).and_then(|number| self.item(number)).and_then(|one| if one["pull"] == true { Ok(one) } else { Err(missing()) });
        match one {
            Ok(one) => self.text_of(one["base_sha"].as_str().unwrap_or(""), one["head_sha"].as_str().unwrap_or(""), patch),
            Err(answer) => but(Err(answer), &format!("no word of the pull request {number} on this machine; GitHub was not asked")),
        }
    }

    /// The calls of REST under `pulls` and `issues` that make, list and change; `None`: the call is another one.
    pub fn tracked(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let pulls = match rest.first() {
            Some(&"pulls") => true,
            Some(&"issues") => false,
            _ => return None,
        };
        let kind = if pulls { "pull request" } else { "issue" };
        let shown = |one: &Value| self.set_here().map(|here| self.rest_json(one, &here, pulls));
        Some(match (asked.method, &rest[1..]) {
            ("GET", []) => self.list_of(asked, pulls),
            ("POST", []) => question(body).and_then(|value| {
                let title = text(&value["title"]).filter(|title| !title.trim().is_empty()).ok_or_else(|| Answer::error(422, "Validation Failed: title is missing"))?;
                let of = |key: &str| value[key].as_str().unwrap_or("");
                let (one, mut notes) = self.make(&New { pull: pulls, title, body: text(&value["body"]).unwrap_or(""), head: of("head"), base: of("base"), draft: value["draft"] == true })?;
                let kept: &[&str] = if pulls { &["title", "body", "head", "base", "draft", "maintainer_can_modify"] } else { &["title", "body", "labels", "assignees"] };
                notes.extend(not_kept(&value, kept));
                let labels = label_names(value["labels"].clone());
                if !pulls && !labels.is_empty() {
                    self.set_labels(one["number"].as_u64().unwrap_or(0), |list| { list.extend(labels); Ok(()) })?;
                }
                let people = label_names(value["assignees"].clone());
                if !pulls && !people.is_empty() {
                    self.change_people(one["number"].as_u64().unwrap_or(0), "assignees", |there| *there = people)?;
                }
                if pulls && !asked.person {
                    notes.push(MAY_MAKE_PULLS.to_string());
                }
                noted(wrote(Answer::json(201, &shown(&one)?), format!("the {kind} #{} \"{title}\", kept on this machine: nothing was pushed", one["number"])), &notes)
            }),
            ("GET", [number]) => {
                let one = number.parse().map_err(|_| missing()).and_then(|number| self.item(number)).and_then(|one| if !pulls || one["pull"] == true { Ok(one) } else { Err(missing()) });
                one.and_then(|one| good(&shown(&one)?)).or_else(|answer| but(Err(answer), &format!("no word of the {kind} {number} on this machine; GitHub was not asked")))
            }
            ("PATCH", [number]) => question(body).and_then(|value| {
                let number = number.parse().map_err(|_| missing())?;
                let one = self.change_item(number, pulls.then_some(true), &value)?;
                let labels = label_names(value["labels"].clone());
                if !pulls && value["labels"].is_array() {
                    self.set_labels(number, |list| { *list = labels; Ok(()) })?;
                }
                let kept: &[&str] = if pulls { &["title", "body", "state", "base", "maintainer_can_modify"] } else { &["title", "body", "state", "labels"] };
                noted(wrote(Answer::json(200, &shown(&one)?), format!("the {kind} #{number}, changed on this machine")), &not_kept(&value, kept))
            }),
            _ => return None,
        })
    }

    /// One question to this machine. `person`: it shows the token of a person.
    fn asks(&self, person: bool) -> Asks<'_> {
        Asks { local: self, person, unsure: BTreeSet::new(), notes: BTreeSet::new(), wrote: Vec::new(), left: MOST_WORK, items: None, labels: None, comments: None, set: None, changed: HashMap::new() }
    }

    /// `search/issues?q=`
    pub fn search_issues(&self, asked: &Asked<'_>) -> Said {
        let found = match self.asks(asked.person).found(asked.asks("q").unwrap_or("")) {
            Ok(found) => found,
            Err(why) => return Ok(unknown(&format!("a search: {why}"))),
        };
        let here = self.set_here()?;
        but(paged_as(asked, found, Some("items"), |one| self.rest_json(&one, &here, false)), "only the pull requests and issues that this machine knows")
    }

    /// A question in GraphQL. `person`: it shows the token of a person.
    pub fn graphql(&self, body: &mut dyn Read, person: bool) -> Said {
        let value = question(body)?;
        let query = value["query"].as_str().ok_or_else(|| Answer::error(400, "A query attribute must be specified and must be a string."))?;
        let mut asks = self.asks(person);
        let said = github_graphql::answer(query, &value["variables"], &mut asks);
        let mut notes: Vec<String> = Vec::new();
        if !asks.unsure.is_empty() {
            notes.push(format!("only what this machine knows of: {}", asks.unsure.into_iter().collect::<Vec<_>>().join(", ")));
        }
        notes.extend(asks.notes);
        let answer = match said {
            Ok(data) => json!({"data": data}),
            Err(why) if why == REFUSED => json!({"data": null, "errors": [{"type": "FORBIDDEN", "message": REFUSED}]}),
            Err(why) => {
                notes.insert(0, format!("no answer in GraphQL: {why}"));
                json!({"data": null, "errors": [{"type": "AZCI", "message": format!("azci: {why}")}]})
            }
        };
        // what was done before an error was done
        Ok(Provided { wrote: (!asks.wrote.is_empty()).then(|| asks.wrote.join("; ")), unknown: (!notes.is_empty()).then(|| notes.join("; ")), ..Provided::whole(Answer::json(200, &answer)) })
    }
}

fn id_of(one: &Value) -> String {
    format!("{}_{}", if one["pull"] == true { "PR" } else { "I" }, one["number"])
}

/// One question in GraphQL. What it reads of this machine it reads once.
struct Asks<'a> {
    local: &'a Local,
    person: bool,
    /// Names of what GitHub knows better.
    unsure: BTreeSet<String>,
    notes: BTreeSet<String>,
    wrote: Vec<String>,
    /// What is left of [`MOST_WORK`].
    left: usize,
    items: Option<Rc<Vec<Value>>>,
    labels: Option<Rc<Value>>,
    comments: Option<Rc<Vec<Value>>>,
    /// What [`ITEMS`] has.
    set: Option<Rc<Value>>,
    /// The files of a pull request by its two commits; `None`: they are not in this clone.
    changed: HashMap<(String, String), Option<Rc<Vec<Value>>>>,
}

/// The words of an answer that is an error.
fn why_of(answer: Answer) -> String {
    serde_json::from_slice::<Value>(&answer.body).ok().and_then(|value| value["message"].as_str().map(str::to_string)).unwrap_or_else(|| "it is not there".to_string())
}

/// An argument that is not known here would give too much.
fn only(args: &Map<String, Value>, known: &[&str]) -> Result<(), String> {
    let other = args.iter().find(|(name, value)| !value.is_null() && !known.contains(&name.as_str()));
    other.map_or(Ok(()), |(name, _)| Err(format!("the argument {} is not known here", crate::textfmt::cut(name, 60))))
}

/// `list` has the newest first; GitHub gives the oldest first when the question does not say it.
fn ordered(mut list: Vec<Value>, args: &Map<String, Value>) -> Vec<Value> {
    if args.get("orderBy").is_none_or(|order| order["direction"] != "DESC") {
        list.reverse();
    }
    list
}

fn label(name: &str) -> Value {
    label_of(&json!({"name": name, "color": "ededed", "description": ""}))
}

fn label_of(one: &Value) -> Value {
    json!({"__typename": "Label", "id": format!("L_{}", one["name"].as_str().unwrap_or("")), "name": one["name"], "description": one["description"], "color": one["color"], "isDefault": false, "createdAt": "", "updatedAt": "", "url": ""})
}

fn person(login: &str) -> Value {
    json!({"__typename": "User", "id": format!("U_{login}"), "databaseId": 0, "login": login, "name": ""})
}

/// `in_progress` as GraphQL writes it.
fn loud(value: &Value) -> String {
    value.as_str().unwrap_or("").to_uppercase()
}

impl Asks<'_> {
    fn work(&mut self, much: usize) -> Result<(), String> {
        self.left = self.left.checked_sub(much).ok_or("the question asks for too much of this machine")?;
        Ok(())
    }

    fn items(&mut self) -> Result<Rc<Vec<Value>>, String> {
        if let Some(items) = &self.items {
            return Ok(items.clone());
        }
        let items = Rc::new(self.local.items().map_err(why_of)?);
        self.items = Some(items.clone());
        Ok(items)
    }

    fn labels_of(&mut self, number: u64) -> Result<Vec<String>, String> {
        self.work(LOOK)?;
        let all = match &self.labels {
            Some(all) => all.clone(),
            None => Rc::new(self.local.kept_labels().map_err(why_of)?),
        };
        self.labels = Some(all.clone());
        Ok(self.local.labels_in(&all, number))
    }

    fn comments_of(&mut self, number: u64) -> Result<Vec<Value>, String> {
        self.work(LOOK)?;
        let all = match &self.comments {
            Some(all) => all.clone(),
            None => Rc::new(self.local.all_comments().map_err(why_of)?),
        };
        self.comments = Some(all.clone());
        Ok(all.iter().filter(|one| one["issue"].as_u64() == Some(number)).map(|one| json!({
            "__typename": "IssueComment", "id": format!("IC_{}", one["id"]), "databaseId": one["id"], "author": {"__typename": "Bot", "login": "github-actions", "name": "", "id": ""}, "authorAssociation": "NONE", "body": one["body"], "createdAt": one["created_at"],
            "includesCreatedEdit": false, "isMinimized": one["folded"].is_string(), "minimizedReason": one["folded"].as_str().unwrap_or(""), "reactionGroups": [], "url": one["html_url"], "viewerDidAuthor": true,
        })).collect())
    }

    /// What was set here for a number: people, a lock, a wish to merge.
    fn set_of(&mut self, number: u64) -> Result<Value, String> {
        self.work(LOOK)?;
        let all = match &self.set {
            Some(all) => all.clone(),
            None => Rc::new(self.local.kept(ITEMS).map_err(why_of)?),
        };
        self.set = Some(all.clone());
        Ok(self.local.own_set(&all, number))
    }

    fn people(&mut self, number: u64, list: &str) -> Result<Vec<String>, String> {
        let own = self.set_of(number)?;
        Ok(self.local.people_in(&own, number, list))
    }

    fn reviews(&mut self, number: u64) -> Result<Vec<Value>, String> {
        self.work(GIT)?;
        Ok(self.local.reviews_of(number).map_err(why_of)?.iter().map(|one| json!({
            "__typename": "PullRequestReview", "id": one["node_id"], "author": {"__typename": "Bot", "login": "github-actions", "name": "", "id": ""}, "authorAssociation": "NONE", "submittedAt": one["submitted_at"], "body": one["body"], "state": one["state"], "commit": {"oid": one["commit_id"]}, "reactionGroups": [], "url": one["html_url"],
        })).collect())
    }

    /// The checks of a commit in one list, as `gh pr checks` reads it.
    fn rollup(&mut self, sha: &str) -> Result<Value, String> {
        self.work(GIT)?;
        self.notes.insert("only the checks of this machine".to_string());
        let checks = self.local.checks_of(sha).map_err(why_of)?.into_iter().map(|one| json!({
            "__typename": "CheckRun", "name": one["name"], "status": loud(&one["status"]), "conclusion": loud(&one["conclusion"]), "startedAt": one["started_at"], "completedAt": one["completed_at"], "detailsUrl": one["details_url"], "title": one["output"]["title"], "isRequired": false,
            "checkSuite": {"workflowRun": {"event": one["event"], "workflow": {"name": one["workflow"]}}},
        }));
        let statuses = self.local.statuses_of(sha).map_err(why_of)?.into_iter().map(|one| json!({"__typename": "StatusContext", "context": one["context"], "state": loud(&one["state"]), "targetUrl": one["target_url"], "createdAt": one["created_at"], "description": one["description"], "isRequired": false}));
        let mut all: Vec<Value> = checks.chain(statuses).collect();
        all.truncate(100);
        Ok(if all.is_empty() { Value::Null } else { json!({"contexts": connection(all, &Map::new())?}) })
    }

    /// The files that a pull request changes; `None`: its commits are not in this clone.
    fn files_of(&mut self, base: &str, head: &str) -> Result<Option<Rc<Vec<Value>>>, String> {
        let key = (base.to_string(), head.to_string());
        if let Some(known) = self.changed.get(&key) {
            return Ok(known.clone());
        }
        self.work(GIT)?;
        let files = self.local.changed_by(base, head).map(Rc::new);
        self.changed.insert(key, files.clone());
        Ok(files)
    }

    /// A pull request or an issue with what its record says. What costs more comes when it is asked for ([`Asks::of_item`]).
    fn item(&self, one: &Value) -> Value {
        let number = &one["number"];
        let state = state_of(one);
        let mut out = json!({
            "__typename": if one["pull"] == true { "PullRequest" } else { "Issue" }, "id": id_of(one), "number": number, "title": one["title"], "body": one["body"].as_str().unwrap_or(""), "state": state, "stateReason": "", "closed": state != "OPEN", "closedAt": null, "url": self.local.page_of(one),
            "author": {"__typename": "User", "login": one["author"].as_str().unwrap_or("").trim_end_matches("[bot]"), "name": "", "id": ""}, "createdAt": one["at"], "updatedAt": if one["updated"].is_null() { &one["at"] } else { &one["updated"] }, "isPinned": false, "projectCards": nothing(), "projectItems": nothing(),
            "milestone": null, "reactionGroups": [], "fullDatabaseId": number.to_string(),
        });
        if one["pull"] == true {
            let (owner, name) = self.local.repository.split_once('/').unwrap_or(("", &self.local.repository));
            let more = json!({
                "isDraft": one["draft"], "headRefName": one["head"], "baseRefName": one["base"], "headRefOid": one["head_sha"], "baseRefOid": one["base_sha"], "isCrossRepository": one["fork"], "headRepository": {"id": "", "name": name, "nameWithOwner": self.local.repository, "owner": {"id": "", "login": owner}},
                "headRepositoryOwner": {"id": "", "login": owner, "name": ""}, "maintainerCanModify": false, "mergeable": "UNKNOWN", "mergeStateStatus": "UNKNOWN", "mergeCommit": null, "potentialMergeCommit": null, "mergedAt": null, "mergedBy": null, "reviewDecision": "",
                "closingIssuesReferences": nothing(), "isInMergeQueue": false, "isMergeQueueEnabled": false,
            });
            for (key, value) in more.as_object().into_iter().flatten() {
                out[key] = value.clone();
            }
        }
        out
    }

    /// A field of a pull request or an issue that is not in its record.
    fn of_item(&mut self, object: &Value, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>> {
        let (number, pull) = (object["number"].as_u64()?, object["__typename"] == "PullRequest");
        if UNSURE.contains(&name) {
            self.unsure.insert(name.to_string());
        }
        let side = |name: &str| object[name].as_str().unwrap_or("");
        let (base, head) = (side("baseRefOid"), side("headRefOid"));
        Some(match name {
            "labels" => self.labels_of(number).and_then(|list| connection(list.iter().map(|name| label(name)).collect(), args)),
            "comments" => self.comments_of(number).and_then(|list| connection(list, args)),
            "assignees" | "assignedActors" => self.people(number, "assignees").and_then(|list| connection(list.iter().map(|name| person(name)).collect(), args)),
            "reviewRequests" if pull => self.people(number, "reviewers").and_then(|list| connection(list.iter().map(|name| json!({"requestedReviewer": person(name)})).collect(), args)),
            "autoMergeRequest" if pull => self.set_of(number).map(|set| set["auto_merge"].clone()),
            "locked" => self.set_of(number).map(|set| json!(set["locked"] == true)),
            "activeLockReason" => self.set_of(number).map(|set| set["lock_reason"].clone()),
            "reviews" | "latestReviews" if pull => self.reviews(number).and_then(|list| connection(list, args)),
            "files" if pull => self.files_of(base, head).and_then(|files| {
                let files = files.ok_or(NOT_IN_CLONE)?;
                connection(files.iter().map(|file| json!({"path": file["filename"], "additions": file["additions"], "deletions": file["deletions"], "changeType": file["status"].as_str().unwrap_or("").to_uppercase()})).collect(), args)
            }),
            "additions" | "deletions" | "changedFiles" if pull => self.files_of(base, head).map(|files| match files {
                Some(files) if name == "changedFiles" => json!(files.len()),
                Some(files) => json!(files.iter().filter_map(|file| file[name].as_u64()).sum::<u64>()),
                None => {
                    self.notes.insert(NOT_IN_CLONE.to_string());
                    Value::Null
                }
            }),
            "commits" if pull => self.work(GIT).and_then(|()| match self.local.commits_between(base, head) {
                Some(list) => connection(list, args),
                // how many there are is not known, and to name them is an error
                None => {
                    self.notes.insert(NOT_IN_CLONE.to_string());
                    Ok(json!({"totalCount": null}))
                }
            }),
            _ => return None,
        })
    }

    fn repository(&mut self) -> Result<Value, String> {
        self.work(GIT)?;
        let known = self.local.repository_json();
        Ok(json!({
            "__typename": "Repository", "id": "R_1", "databaseId": known["id"], "sshUrl": format!("git@github.com:{}.git", self.local.repository), "name": known["name"], "nameWithOwner": known["full_name"], "owner": {"__typename": "User", "id": "", "login": known["owner"]["login"]}, "url": known["html_url"], "description": "", "parent": null, "isFork": false,
            "isArchived": false, "isPrivate": false, "visibility": "", "defaultBranchRef": {"name": known["default_branch"]}, "viewerPermission": "WRITE", "viewerCanAdminister": false, "hasIssuesEnabled": true, "hasWikiEnabled": false, "hasProjectsEnabled": false,
            "hasDiscussionsEnabled": false, "mergeCommitAllowed": true, "rebaseMergeAllowed": true, "squashMergeAllowed": true, "deleteBranchOnMerge": false,
        }))
    }

    fn listed(&mut self, pull: bool, args: &Map<String, Value>) -> Result<Value, String> {
        self.work(LOOK)?;
        self.unsure.insert(if pull { "pull requests" } else { "issues" }.to_string());
        only(args, if pull { &["first", "last", "after", "before", "orderBy", "states", "labels", "headRefName", "baseRefName"] } else { &["first", "last", "after", "before", "orderBy", "states", "labels", "filterBy"] })?;
        let mut filter = args.get("filterBy").and_then(Value::as_object).cloned().unwrap_or_default();
        only(&filter, &["createdBy", "states", "labels"]).map_err(|why| why.replace("argument ", "argument filterBy."))?;
        for (name, value) in args {
            filter.entry(name.clone()).or_insert_with(|| value.clone());
        }
        let list_of = |name: &str| -> Vec<String> {
            match filter.get(name) {
                Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                Some(Value::String(one)) => vec![one.clone()],
                _ => Vec::new(),
            }
        };
        let (states, labels) = (list_of("states"), list_of("labels"));
        let is = |key: &str, one: &Value, field: &str| filter.get(key).filter(|value| value.is_string()).is_none_or(|value| one[field] == *value);
        let mut found = Vec::new();
        for one in self.items()?.iter() {
            let fits = (one["pull"] == true) == pull && is("headRefName", one, "head") && is("baseRefName", one, "base") && is("createdBy", one, "author") && (states.is_empty() || states.iter().any(|state| state == state_of(one)));
            if fits && (labels.is_empty() || self.labels_of(one["number"].as_u64().unwrap_or(0))?.iter().any(|name| labels.contains(name))) {
                found.push(one.clone());
            }
        }
        let found = ordered(found, args);
        // only what is on the page is made
        let (some, info) = page(found.len(), args)?;
        let nodes: Vec<Value> = found[some].iter().map(|one| self.item(one)).collect();
        Ok(json!({"nodes": nodes, "totalCount": found.len(), "pageInfo": info}))
    }

    /// `search(type: ISSUE, query: "repo:... is:pr ...")`
    fn search(&mut self, args: &Map<String, Value>) -> Result<Value, String> {
        only(args, &["type", "query", "first", "last", "after", "before"])?;
        if !matches!(args.get("type").and_then(Value::as_str), Some("ISSUE" | "ISSUE_ADVANCED")) {
            return Err("a search for something else than issues and pull requests is not known here".to_string());
        }
        self.unsure.insert("pull requests and issues".to_string());
        let found = self.found(args.get("query").and_then(Value::as_str).unwrap_or(""))?;
        // gh asks for the last ones of a list that has the best first
        let mut args = args.clone();
        if let Some(last) = args.remove("last").filter(|last| !last.is_null()) {
            args.insert("first".to_string(), last);
        }
        let (some, info) = page(found.len(), &args)?;
        let nodes: Vec<Value> = found[some].iter().map(|one| self.item(one)).collect();
        Ok(json!({"issueCount": found.len(), "nodes": nodes, "pageInfo": info}))
    }

    /// The records that a search asks for.
    fn found(&mut self, query: &str) -> Result<Vec<Value>, String> {
        let search = github_search::read(query, &self.local.repository)?;
        let mut found = Vec::new();
        for one in self.items()?.iter() {
            let number = one["number"].as_u64().unwrap_or(0);
            let labels = if search.asks_for_labels() { self.labels_of(number)? } else { Vec::new() };
            let assignees = if search.asks_for_people() { self.people(number, "assignees")? } else { Vec::new() };
            if search.fits(one, state_of(one), &labels, &assignees) {
                found.push(one.clone());
            }
        }
        if !search.newest_first {
            found.reverse();
        }
        Ok(found)
    }

    fn one(&mut self, number: Option<u64>, pull: Option<bool>) -> Result<Value, String> {
        self.work(LOOK)?;
        let number = number.ok_or("a number is missing")?;
        let items = self.items()?;
        match items.iter().find(|one| one["number"].as_u64() == Some(number)).filter(|one| pull.is_none_or(|pull| (one["pull"] == true) == pull)) {
            Some(one) => Ok(self.item(one)),
            None => {
                self.unsure.insert(format!("#{number}"));
                Err(format!("Could not resolve to an issue or pull request with the number of {number} on this machine; GitHub was not asked."))
            }
        }
    }

    fn releases(&mut self) -> Result<Vec<Value>, String> {
        self.work(GIT)?;
        self.local.releases_of_graphql().map_err(why_of)
    }

    /// Whether the token may do it, as for the REST calls: GitHub refuses what the workflow has no right for.
    fn allowed(&mut self, name: &str) -> Result<(), String> {
        let scopes: &[&str] = match name {
            "addComment" | "addLabelsToLabelable" | "removeLabelsFromLabelable" | "replaceActorsForAssignable" | "lockLockable" | "unlockLockable" | "minimizeComment" | "unminimizeComment" | "updateIssueComment" | "deleteIssueComment" => &["issues", "pull-requests"],
            "addPullRequestReview" | "requestReviewsByLogin" | "enablePullRequestAutoMerge" | "disablePullRequestAutoMerge" | "createPullRequest" | "updatePullRequest" | "closePullRequest" | "reopenPullRequest" | "markPullRequestReadyForReview" | "convertPullRequestToDraft" => &["pull-requests"],
            "createIssue" | "updateIssue" | "closeIssue" | "reopenIssue" => &["issues"],
            "mergePullRequest" => return Err("no pull request is merged here: azci moves no branch".to_string()),
            other => return Err(format!("the change {} is not known here", crate::textfmt::cut(other, 60))),
        };
        if self.local.pull && !matches!(name, "addComment" | "addLabelsToLabelable" | "removeLabelsFromLabelable") {
            self.notes.insert(format!("no right for {name} in the run of a pull request"));
            return Err(REFUSED.to_string());
        }
        match if self.person { May::OfAPerson } else { self.local.rights.may_write(scopes) } {
            May::No => return Err(REFUSED.to_string()),
            May::Unsaid => {
                self.notes.insert(UNSAID.to_string());
                return Err(REFUSED.to_string());
            }
            May::OfAPerson => _ = self.notes.insert(ALLOWED.to_string()),
            May::Yes => {}
        }
        Ok(())
    }

    /// Labels by the ids that [`label`] gives them.
    fn relabel(&mut self, number: u64, ids: &Value, change: impl FnOnce(&mut Vec<String>, Vec<String>)) -> Result<Vec<String>, String> {
        let names: Vec<String> = ids.as_array().into_iter().flatten().filter_map(|id| id.as_str()?.strip_prefix("L_").map(str::to_string)).collect();
        self.labels = None;
        self.local.set_labels(number, |list| { change(list, names); Ok(()) }).map_err(why_of)
    }

    /// One change of a mutation: what it answers, without the type of the answer.
    fn change(&mut self, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
        self.allowed(name)?;
        (self.items, self.set) = (None, None);
        let local = self.local;
        let input = args.get("input").cloned().unwrap_or_default();
        let subject = ["subjectId", "pullRequestId", "issueId", "labelableId", "assignableId", "lockableId", "id"].iter().find_map(|key| number_in(&input[*key]));
        let wanted = || subject.ok_or("the object of the change is not known here");
        // the ids of the repository and of the object, and what gh always sends
        let mut kept = vec!["clientMutationId", "repositoryId", "headRepositoryId", "subjectId", "pullRequestId", "issueId", "labelableId", "assignableId", "lockableId", "id", "title", "body", "maintainerCanModify", "labelIds"];
        let said = match name {
            "addComment" => {
                let (number, body) = (wanted()?, text(&input["body"]).filter(|body| !body.is_empty()).ok_or("the comment is empty or too long")?);
                self.comments = None;
                let one = local.add_comment(number, body).map_err(why_of)?;
                self.wrote.push(format!("a comment on #{number}, kept on this machine"));
                json!({"commentEdge": {"node": {"__typename": "IssueComment", "id": format!("IC_{}", one["id"]), "url": one["html_url"], "body": body}}, "subject": {"id": input["subjectId"]}})
            }
            "createPullRequest" | "createIssue" => {
                let pull = name == "createPullRequest";
                let title = text(&input["title"]).filter(|title| !title.trim().is_empty()).ok_or("a title is missing")?;
                let of = |key: &str| input[key].as_str().unwrap_or("");
                let (one, notes) = local.make(&New { pull, title, body: text(&input["body"]).unwrap_or(""), head: of("headRefName"), base: of("baseRefName"), draft: input["draft"] == true }).map_err(why_of)?;
                self.wrote.push(format!("the {} #{} \"{title}\", kept on this machine: nothing was pushed", if pull { "pull request" } else { "issue" }, one["number"]));
                self.notes.extend(notes);
                if input["labelIds"].is_array() {
                    self.relabel(one["number"].as_u64().unwrap_or(0), &input["labelIds"], |list, names| *list = names)?;
                }
                if pull {
                    kept.extend(["headRefName", "baseRefName", "draft"]);
                    if !self.person {
                        self.notes.insert(MAY_MAKE_PULLS.to_string());
                    }
                }
                let item = self.item(&one);
                if pull { json!({"pullRequest": item}) } else { json!({"issue": item}) }
            }
            "addPullRequestReview" => {
                kept.extend(["event", "commitOID"]);
                let (number, event) = (wanted()?, input["event"].as_str().unwrap_or(""));
                let one = local.add_review(number, event, input["body"].as_str().unwrap_or(""), input["commitOID"].as_str()).map_err(why_of)?;
                self.wrote.push(format!("a review of #{number}, {}, kept on this machine", one["state"].as_str().unwrap_or("")));
                if event == "APPROVE" && !self.person {
                    self.notes.insert(MAY_APPROVE.to_string());
                }
                json!({"pullRequestReview": {"id": one["node_id"], "state": one["state"], "url": one["html_url"]}})
            }
            // `gh pr comment --edit-last`
            "updateIssueComment" => {
                let (id, body) = (wanted()?, text(&input["body"]).filter(|body| !body.is_empty()).ok_or("the comment is empty or too long")?);
                self.comments = None;
                let one = local.change_comment(id, |one| one["body"] = json!(body)).map_err(why_of)?;
                self.wrote.push(format!("a comment on #{}, changed on this machine", one["issue"]));
                json!({"issueComment": {"__typename": "IssueComment", "id": one["node_id"], "url": one["html_url"], "body": body}})
            }
            "deleteIssueComment" => {
                let id = wanted()?;
                self.comments = None;
                local.change_comment(id, |one| *one = Value::Null).map_err(why_of)?;
                self.wrote.push("a comment is gone, on this machine".to_string());
                json!({})
            }
            "minimizeComment" | "unminimizeComment" => {
                kept.push("classifier");
                let (id, on) = (wanted()?, name == "minimizeComment");
                let reason = input["classifier"].as_str().filter(|reason| reason.len() <= 40).unwrap_or("OUTDATED").to_lowercase();
                self.comments = None;
                local.change_comment(id, |one| one["folded"] = json!(on.then_some(&reason))).map_err(why_of)?;
                self.wrote.push(format!("a comment is {}, on this machine", if on { "folded" } else { "open again" }));
                let comment = json!({"isMinimized": on, "minimizedReason": if on { json!(reason) } else { Value::Null }});
                json!({"minimizedComment": comment, "unminimizedComment": comment})
            }
            "replaceActorsForAssignable" | "requestReviewsByLogin" => {
                let number = wanted()?;
                let (list, keys): (&str, &[&str]) = if name == "requestReviewsByLogin" { ("reviewers", &["userLogins", "botLogins", "teamSlugs"]) } else { ("assignees", &["actorLogins"]) };
                kept.extend(keys);
                kept.push("union");
                let names: Vec<String> = keys.iter().flat_map(|key| label_names(input[*key].clone())).collect();
                let now = local.change_people(number, list, |there| if input["union"] == true { there.extend(names) } else { *there = names }).map_err(why_of)?;
                self.wrote.push(format!("the {list} of #{number}: {}, kept on this machine", if now.is_empty() { "none".to_string() } else { now.join(", ") }));
                json!({})
            }
            "lockLockable" | "unlockLockable" | "enablePullRequestAutoMerge" | "disablePullRequestAutoMerge" => {
                let number = wanted()?;
                let lock = name.ends_with("Lockable");
                let on = name == "lockLockable" || name == "enablePullRequestAutoMerge";
                kept.extend(["lockReason", "mergeMethod", "commitHeadline", "commitBody", "authorEmail", "expectedHeadOid"]);
                let small = |key: &str| text(&input[key]).map(str::to_string);
                local.change_number(number, |one| {
                    if lock {
                        (one["locked"], one["lock_reason"]) = (json!(on), if on { input["lockReason"].as_str().map_or(Value::Null, |reason| json!(crate::textfmt::cut(reason, 40))) } else { Value::Null });
                    } else {
                        let method = input["mergeMethod"].as_str().filter(|method| ["MERGE", "SQUASH", "REBASE"].contains(method)).unwrap_or("MERGE");
                        one["auto_merge"] = if on { json!({"mergeMethod": method, "commitHeadline": small("commitHeadline"), "commitBody": small("commitBody"), "authorEmail": small("authorEmail"), "enabledAt": crate::clock::iso_time(crate::clock::now_ms()), "enabledBy": {"login": "github-actions"}}) } else { Value::Null };
                    }
                    Ok(())
                }).map_err(why_of)?;
                self.wrote.push(match (lock, on) {
                    (true, _) => format!("#{number} is {}, on this machine", if on { "locked" } else { "open for comments" }),
                    (_, true) => format!("the wish to merge #{number} when its checks pass, kept on this machine: nothing is merged"),
                    _ => format!("the wish to merge #{number} is gone, on this machine"),
                });
                let record = json!({"locked": on, "activeLockReason": input["lockReason"]});
                if lock { json!({"lockedRecord": record, "unlockedRecord": record}) } else { json!({}) }
            }
            "addLabelsToLabelable" | "removeLabelsFromLabelable" => {
                let number = wanted()?;
                let list = self.relabel(number, &input["labelIds"], |list, names| if name == "addLabelsToLabelable" { list.extend(names) } else { list.retain(|there| !names.contains(there)) })?;
                self.wrote.push(format!("the labels of #{number}: {}, kept on this machine", if list.is_empty() { "none".to_string() } else { list.join(", ") }));
                json!({})
            }
            _ => {
                let number = wanted()?;
                let change = match name {
                    "closePullRequest" | "closeIssue" => json!({"state": "closed"}),
                    "reopenPullRequest" | "reopenIssue" => json!({"state": "open"}),
                    "markPullRequestReadyForReview" => json!({"draft": false}),
                    "convertPullRequestToDraft" => json!({"draft": true}),
                    _ => json!({"title": input["title"], "body": input["body"], "base": input["baseRefName"], "state": input["state"].as_str().map(str::to_lowercase)}),
                };
                if name.starts_with("update") {
                    kept.extend(["baseRefName", "state"]);
                }
                let one = local.change_item(number, Some(name.contains("PullRequest")), &change).map_err(why_of)?;
                if input["labelIds"].is_array() {
                    self.relabel(number, &input["labelIds"], |list, names| *list = names)?;
                }
                self.wrote.push(format!("#{number}, changed on this machine"));
                let item = self.item(&one);
                json!({"pullRequest": item, "issue": item})
            }
        };
        self.notes.extend(not_kept(&input, &kept));
        Ok(said)
    }
}

impl Root for Asks<'_> {
    fn top(&mut self, mutation: bool, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
        if !mutation {
            return match name {
                "repository" => {
                    let asked = format!("{}/{}", args.get("owner").and_then(Value::as_str).unwrap_or(""), args.get("name").and_then(Value::as_str).unwrap_or(""));
                    if asked.eq_ignore_ascii_case(&self.local.repository) { self.repository() } else { Err(format!("another repository ({}) is not answered here", crate::textfmt::cut(&asked, 80))) }
                }
                "search" => self.search(args),
                "node" => self.one(args.get("id").and_then(number_in), None),
                "viewer" => {
                    if self.person {
                        self.unsure.insert("viewer".to_string());
                    }
                    Ok(json!({"__typename": "User", "login": "github-actions[bot]", "id": "", "name": ""}))
                }
                // what the server can do beyond the fields that are known to every version
                "__type" => Ok(json!({"name": args.get("name"), "fields": [], "enumValues": [], "inputFields": []})),
                "rateLimit" => Ok(json!({"limit": 5000, "remaining": 5000, "cost": 1, "used": 0, "resetAt": ""})),
                other => Err(format!("{} is not known here", crate::textfmt::cut(other, 60))),
            };
        }
        let mut said = self.change(name, args)?;
        // every change answers with its own type: "UpdatePullRequestPayload"
        said["__typename"] = json!(format!("{}{}Payload", name[..1].to_uppercase(), &name[1..]));
        said["clientMutationId"] = args.get("input").map_or(Value::Null, |input| input["clientMutationId"].clone());
        Ok(said)
    }

    fn field(&mut self, object: &Value, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>> {
        match object["__typename"].as_str()? {
            "PullRequest" | "Issue" => return self.of_item(object, name, args),
            "Commit" if name == "statusCheckRollup" => return Some(self.rollup(object["oid"].as_str().unwrap_or(""))),
            "Repository" => {}
            _ => return None,
        }
        if SETTINGS.contains(&name) {
            self.unsure.insert("the settings of the repository".to_string());
        }
        let number = args.get("number").and_then(Value::as_u64);
        Some(match name {
            "pullRequest" => self.one(number, Some(true)),
            "issue" => self.one(number, Some(false)),
            "issueOrPullRequest" => self.one(number, None),
            "pullRequests" => self.listed(true, args),
            "issues" => self.listed(false, args),
            "labels" => {
                self.unsure.insert("labels".to_string());
                let asked = args.get("query").and_then(Value::as_str).unwrap_or("").to_lowercase();
                self.work(GIT).and_then(|()| only(args, &["first", "last", "after", "before", "orderBy", "query"])).and_then(|()| self.local.labels_here().map_err(why_of)).and_then(|list| connection(list.iter().filter(|one| one["name"].as_str().unwrap_or("").to_lowercase().contains(&asked)).map(label_of).collect(), args))
            }
            "milestones" | "assignableUsers" | "projects" | "projectsV2" => {
                self.unsure.insert(name.to_string());
                Ok(nothing())
            }
            "release" | "latestRelease" => {
                let tag = args.get("tagName").and_then(Value::as_str);
                let found = self.releases().map(|list| list.into_iter().find(|one| if name == "release" { one["tagName"].as_str() == tag } else { one["isLatest"] == true }));
                if matches!(found, Ok(None)) {
                    self.unsure.insert("releases".to_string());
                }
                found.map(Option::unwrap_or_default)
            }
            "releases" => {
                self.unsure.insert("releases".to_string());
                self.releases().and_then(|list| connection(ordered(list, args), args))
            }
            "ref" => {
                let asked = args.get("qualifiedName").and_then(Value::as_str).unwrap_or("");
                self.work(GIT).map(|()| self.local.commit_of(asked).map_or(Value::Null, |sha| json!({"name": asked.rsplit('/').next(), "target": {"oid": sha}, "id": number_of(&["ref", asked]).to_string()})))
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
#[path = "github_tracker_test.rs"]
mod tests;
