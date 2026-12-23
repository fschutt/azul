//! An `azproxy.json` that is filled in: what the person wrote stays, in its order and with its values, and what is missing comes from a
//! program. A desktop app that packs itself as a site calls [`fill_from_app`] with what it knows of itself; [`fill`] is the general form.
//!
//! What counts as missing: a key that an object does not have. In a list of rules that have a name of their own (a page, a rewrite, a
//! header rule, a runtime) a rule whose name is not there is added; any other list stays as the person wrote it.

use crate::{
    error::{Result, SdtError},
    jsontree::{self, line_column, Member, Node, Spot},
    sitefile::{self, FILE},
    sitemeta::Redirect,
    templates::{self, Template},
};

/// What an app says about itself.
#[derive(Clone, Debug, Default)]
pub struct AppFacts<'a> {
    pub name: &'a str,
    /// The title of the start page; `None` when it is the name.
    pub title: Option<&'a str>,
    /// The hosts to write when the file of the person names none.
    pub hosts: &'a [String],
    /// The path of the icon among the files of the site.
    pub icon: Option<&'a str>,
    pub languages: &'a [String],
    /// The patterns of the routes in the order they were registered. Without one the app has the page `/`.
    pub routes: &'a [String],
    /// The controls that do nothing in the browser yet.
    pub idle_controls: u64,
}

/// What [`fill`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filled {
    pub text: String,
    /// The patterns of `pages` that the file of the person did not have: the caller prints them.
    pub added: Vec<String>,
}

fn text(text: &str) -> Node {
    Node::Str(text.to_string())
}

fn texts(list: &[String]) -> Node {
    Node::Arr(list.iter().map(|one| Spot { at: 0, node: text(one) }).collect())
}

fn member(key: &str, node: Node) -> Member {
    Member { key: key.to_string(), at: 0, value: Spot { at: 0, node } }
}

/// The lists whose rows have a name: the list, the key of the name, whether a row that is there is filled in, and whether new rows go first
/// (a later header rule replaces what an earlier one set, so what a program adds stands before what the person wrote).
static NAMED: [(&str, &str, bool, bool); 5] = [("pages", "match", false, false), ("redirects", "from", false, false), ("rewrites", "from", false, false), ("headers", "match", true, true), ("runtimes", "id", true, false)];

fn name_of<'a>(row: &'a Spot, key: &str) -> Option<&'a str> {
    let Node::Obj(members) = &row.node else { return None };
    members.iter().find(|member| member.key == key).and_then(|member| if let Node::Str(name) = &member.value.node { Some(name.as_str()) } else { None })
}

fn fill_members(have: &mut Vec<Member>, from: Vec<Member>, added: &mut Vec<String>) {
    for new in from {
        let Some(old) = have.iter_mut().find(|member| member.key == new.key) else {
            if let (true, Node::Arr(rows)) = (new.key == "pages", &new.value.node) {
                added.extend(rows.iter().filter_map(|row| name_of(row, "match")).map(str::to_string));
            }
            have.push(new);
            continue;
        };
        match (&mut old.value.node, new.value.node) {
            (Node::Obj(have), Node::Obj(from)) => fill_members(have, from, added),
            (Node::Arr(have), Node::Arr(from)) => {
                let Some((list, key, fill_rows, first)) = NAMED.iter().find(|(list, ..)| *list == new.key) else { continue };
                let mut missing = Vec::new();
                for row in from {
                    let Some(name) = name_of(&row, key).map(str::to_string) else { continue };
                    match have.iter_mut().find(|old| name_of(old, key) == Some(name.as_str())) {
                        None => {
                            if *list == "pages" {
                                added.push(name);
                            }
                            missing.push(row);
                        }
                        Some(old) if *fill_rows => {
                            if let (Node::Obj(have), Node::Obj(from)) = (&mut old.node, row.node) {
                                fill_members(have, from, added);
                            }
                        }
                        Some(_) => {}
                    }
                }
                if *first {
                    missing.append(have);
                    *have = missing;
                } else {
                    have.append(&mut missing);
                }
            }
            _ => {}
        }
    }
}

fn members_of(text: &str) -> Result<Vec<Member>> {
    let top = jsontree::parse(text).map_err(|error| {
        let (line, column) = line_column(text, error.at);
        SdtError::input("sdt-toml-syntax", format!("{FILE} line {line}, column {column}: {}", error.what))
    })?;
    match top.node {
        Node::Obj(members) => Ok(members),
        _ => Err(SdtError::input("sdt-toml-syntax", format!("{FILE}: the file is one object: it starts with {{ and ends with }}"))),
    }
}

/// An error about the filled text with the line of the person's file, when the key stands there.
fn relocated(error: SdtError, base: Option<&str>, program_version: &str) -> SdtError {
    let Some(base) = base else { return error };
    let Some((line, rest)) = error.detail.strip_prefix(&format!("{FILE} line ")).and_then(|rest| rest.split_once(", ")) else { return error };
    let Some((path, message)) = rest.split_once(": ").filter(|_| line.parse::<usize>().is_ok()) else { return error };
    match sitefile::line_of(base, path, program_version) {
        Some(line) => SdtError { detail: format!("{FILE} line {line}, {path}: {message}"), ..error },
        None => SdtError { detail: format!("{FILE}, {path}: {message}"), ..error },
    }
}

/// Fills the `azproxy.json` of a person (`base`, `None` when there is none) with the keys of `made`, the text of another `azproxy.json`, and
/// checks the result.
///
/// # Errors
///
/// What [`sitefile::parse`] says about the person's file or about the result; the line is the one of the person's file.
pub fn fill(base: Option<&str>, made: &str, program_version: &str) -> Result<Filled> {
    fill_with(base, None, made, program_version)
}

/// [`fill`], with the count of the idle controls, which is a fact of this run and no word of the person: it replaces the one of a run before.
fn fill_with(base: Option<&str>, idle_controls: Option<u64>, made: &str, program_version: &str) -> Result<Filled> {
    let mut have = match base {
        Some(base) => {
            sitefile::check_names(base, program_version)?;
            members_of(base)?
        }
        None => Vec::new(),
    };
    match idle_controls {
        Some(0) => have.retain(|member| member.key != "idle_controls"),
        Some(count) => {
            if let Some(member) = have.iter_mut().find(|member| member.key == "idle_controls") {
                member.value.node = Node::Int(i64::try_from(count).unwrap_or(i64::MAX));
            }
        }
        None => {}
    }
    let mut added = Vec::new();
    fill_members(&mut have, members_of(made)?, &mut added);
    let text = jsontree::pretty(&Node::Obj(have));
    sitefile::parse(&text, program_version).map_err(|error| relocated(error, base, program_version))?;
    Ok(Filled { text, added })
}

/// The `azproxy.json` of a person with `paths` named in `package.allow`, after the ones that stand there.
///
/// # Errors
///
/// What [`sitefile::parse`] says about the file.
pub fn allow(base: &str, paths: &[String], program_version: &str) -> Result<String> {
    sitefile::check_names(base, program_version)?;
    let mut members = members_of(base)?;
    if !members.iter().any(|member| member.key == "package") {
        members.push(member("package", Node::Obj(Vec::new())));
    }
    for package in members.iter_mut().filter(|member| member.key == "package") {
        let Node::Obj(package) = &mut package.value.node else { continue };
        match package.iter_mut().find(|member| member.key == "allow").map(|member| &mut member.value.node) {
            Some(Node::Arr(have)) => have.extend(paths.iter().map(|path| Spot { at: 0, node: text(path) })),
            _ => package.push(member("allow", texts(paths))),
        }
    }
    let text = jsontree::pretty(&Node::Obj(members));
    sitefile::parse(&text, program_version).map_err(|error| relocated(error, Some(base), program_version))?;
    Ok(text)
}

/// The `azproxy.json` of a site that still has the example address of its template, with `host` in its place.
///
/// # Errors
///
/// What [`sitefile::parse`] says about the file.
pub fn hosted(base: &str, host: &str, program_version: &str) -> Result<String> {
    sitefile::check_names(base, program_version)?;
    let mut members = members_of(base)?;
    for site in members.iter_mut().filter(|member| member.key == "site") {
        let Node::Obj(site) = &mut site.value.node else { continue };
        site.iter_mut().filter(|member| member.key == "hosts").for_each(|member| member.value.node = texts(&[host.to_string()]));
    }
    let text = jsontree::pretty(&Node::Obj(members));
    sitefile::parse(&text, program_version).map_err(|error| relocated(error, Some(base), program_version))?;
    Ok(text)
}

/// A part of what the packager makes smaller (`optimize`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// AVIF and WebP forms of the pictures.
    Pictures,
    /// Styles, scripts and SVG pictures without comments and spaces.
    Texts,
    /// The br and gzip copies.
    Copies,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Pictures, Part::Texts, Part::Copies];

    /// The word of the command line.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Part::Pictures => "pictures",
            Part::Texts => "texts",
            Part::Copies => "copies",
        }
    }

    /// Its key in `optimize`.
    const fn key(self) -> &'static str {
        match self {
            Part::Pictures => "pictures",
            Part::Texts => "texts",
            Part::Copies => "variants",
        }
    }

    /// Whether the value of its key turns it off.
    fn is_off(self, value: &Node) -> bool {
        match (self, value) {
            (Part::Pictures | Part::Texts, Node::Bool(on)) => !on,
            (Part::Copies, Node::Arr(list)) => list.is_empty(),
            (Part::Pictures | Part::Texts | Part::Copies, Node::Bool(_) | Node::Int(_) | Node::Str(_) | Node::Arr(_) | Node::Obj(_)) => false,
        }
    }
}

/// The parts that `azproxy.json` leaves on.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`.
pub fn optimized(base: &str, program_version: &str) -> Result<Vec<Part>> {
    sitefile::check_names(base, program_version)?;
    let members = members_of(base)?;
    let Some(optimize) = members.iter().find(|member| member.key == "optimize") else { return Ok(Part::ALL.to_vec()) };
    Ok(match &optimize.value.node {
        Node::Bool(false) => Vec::new(),
        Node::Obj(have) => Part::ALL.into_iter().filter(|part| !have.iter().any(|member| member.key == part.key() && part.is_off(&member.value.node))).collect(),
        Node::Bool(true) | Node::Int(_) | Node::Str(_) | Node::Arr(_) => Part::ALL.to_vec(),
    })
}

/// `azproxy.json` with the parts of `on` turned on and the others off. What else stands in `optimize` (the hashed names) stays, and a list of
/// copies that the person wrote stays while the copies are on. A file that says so already comes back as it is.
///
/// # Errors
///
/// The error of a file that is no `azproxy.json`, with the line in `base`.
pub fn optimize(base: &str, on: &[Part], program_version: &str) -> Result<String> {
    let now = optimized(base, program_version)?;
    if Part::ALL.iter().all(|part| now.contains(part) == on.contains(part)) {
        return Ok(base.to_string());
    }
    let mut members = members_of(base)?;
    let at = members.iter().position(|member| member.key == "optimize");
    let mut have = match at.map(|at| &members[at].value.node) {
        Some(Node::Obj(have)) => have.clone(),
        Some(Node::Bool(_) | Node::Int(_) | Node::Str(_) | Node::Arr(_)) | None => Vec::new(),
    };
    for part in Part::ALL {
        if on.contains(&part) {
            have.retain(|member| member.key != part.key() || !part.is_off(&member.value.node));
        } else {
            have.retain(|member| member.key != part.key());
            have.push(member(part.key(), if part == Part::Copies { Node::Arr(Vec::new()) } else { Node::Bool(false) }));
        }
    }
    let all_off = on.is_empty() && have.len() == Part::ALL.len();
    let value = if all_off { Node::Bool(false) } else { Node::Obj(have) };
    match (at, value) {
        (Some(at), Node::Obj(have)) if have.is_empty() => {
            members.remove(at);
        }
        (None, Node::Obj(have)) if have.is_empty() => {}
        (Some(at), value) => members[at].value.node = value,
        (None, value) => members.push(member("optimize", value)),
    }
    let text = jsontree::pretty(&Node::Obj(members));
    sitefile::parse(&text, program_version).map_err(|error| relocated(error, Some(base), program_version))?;
    Ok(text)
}

/// The `azproxy.json` that says only what the app knows of itself: the site and one entry of `pages` for each route.
#[must_use]
pub fn of_app(facts: &AppFacts<'_>) -> String {
    let mut site = vec![member("name", text(facts.name)), member("hosts", texts(facts.hosts)), member("kind", text("app"))];
    if let Some(title) = facts.title.filter(|title| *title != facts.name) {
        site.push(member("title", text(title)));
    }
    if let Some(icon) = facts.icon {
        site.push(member("icon", text(icon)));
    }
    if !facts.languages.is_empty() {
        site.push(member("languages", texts(facts.languages)));
    }
    let front = [String::from("/")];
    let routes = if facts.routes.is_empty() { &front[..] } else { facts.routes };
    let pages = routes.iter().map(|route| Spot { at: 0, node: Node::Obj(vec![member("match", text(route)), member("render", text("deploy"))]) }).collect();
    let mut root = vec![member("format", Node::Int(crate::sitekeys::FORMAT)), member("site", Node::Obj(site)), member("pages", Node::Arr(pages))];
    if facts.idle_controls > 0 {
        root.push(member("idle_controls", Node::Int(i64::try_from(facts.idle_controls).unwrap_or(i64::MAX))));
    }
    jsontree::pretty(&Node::Obj(root))
}

/// What is known of the finished folder of a project, besides the template of its framework.
#[derive(Clone, Debug, Default)]
pub struct ProjectFacts<'a> {
    pub name: &'a str,
    pub host: &'a str,
    /// `package.root`: the folder of the finished pages, from the folder of the `azproxy.json`.
    pub root: &'a str,
    pub exclude: &'a [String],
    /// `routes.not_found`; `None` leaves the one of the template.
    pub not_found: Option<&'a str>,
    pub redirects: &'a [Redirect],
    /// Rules that answer with another file when none is there, from and to.
    pub rewrites: &'a [(String, String)],
    /// A pattern and the headers it sets.
    pub headers: &'a [(String, Vec<(String, String)>)],
}

/// Changes the object `key` of `members`, which is made when it is not there.
fn in_object(members: &mut Vec<Member>, key: &str, change: impl FnOnce(&mut Vec<Member>)) {
    if let Some(Member { value: Spot { node: Node::Obj(inner), .. }, .. }) = members.iter_mut().find(|member| member.key == key) {
        change(inner);
        return;
    }
    let mut inner = Vec::new();
    change(&mut inner);
    set(members, key, Node::Obj(inner));
}

fn set(members: &mut Vec<Member>, key: &str, node: Node) {
    match members.iter_mut().find(|member| member.key == key) {
        Some(old) => old.value.node = node,
        None => members.push(member(key, node)),
    }
}

/// The `azproxy.json` of a project: the one of its template, with the host, the folder and the rules of the project.
///
/// The rules of the project stand before the ones of the template, but a rewrite for the whole site (`/*`, the start page of an app) stands
/// behind them: it would answer every address.
///
/// # Errors
///
/// What [`sitefile::parse`] says about the result.
pub fn of_project(template: &Template, facts: &ProjectFacts<'_>, program_version: &str) -> Result<String> {
    let site = template.files.iter().find(|file| file.path == FILE).ok_or_else(|| SdtError::input("sdt-pack-folder", format!("the template {} has no {FILE}", template.name)))?;
    let mut members = members_of(&templates::fill(site.text, facts.name, facts.name))?;
    in_object(&mut members, "site", |site| set(site, "hosts", texts(&[facts.host.to_string()])));
    in_object(&mut members, "package", |package| {
        set(package, "root", text(facts.root));
        let mut left_out = match package.iter().find(|member| member.key == "exclude").map(|member| member.value.node.clone()) {
            Some(Node::Arr(rows)) => rows,
            Some(_) | None => Vec::new(),
        };
        left_out.extend(facts.exclude.iter().map(|path| Spot { at: 0, node: text(path) }));
        if !left_out.is_empty() {
            set(package, "exclude", Node::Arr(left_out));
        }
    });
    if let Some(page) = facts.not_found {
        in_object(&mut members, "routes", |routes| set(routes, "not_found", text(page)));
    }
    if !facts.redirects.is_empty() {
        let rows = facts.redirects.iter().map(|rule| Spot { at: 0, node: Node::Obj(vec![member("from", text(&rule.from)), member("to", text(&rule.to)), member("status", Node::Int(i64::from(rule.status)))]) });
        set(&mut members, "redirects", Node::Arr(rows.collect()));
    }
    if !facts.rewrites.is_empty() {
        let row = |(from, to): &(String, String)| Spot { at: 0, node: Node::Obj(vec![member("from", text(from)), member("to", text(to))]) };
        let (whole, parts): (Vec<_>, Vec<_>) = facts.rewrites.iter().partition(|(from, _)| from == "/*");
        let mut rows: Vec<Spot> = parts.into_iter().map(row).collect();
        if let Some(Node::Arr(own)) = members.iter().find(|member| member.key == "rewrites").map(|member| member.value.node.clone()) {
            rows.extend(own);
        }
        rows.extend(whole.into_iter().map(row));
        set(&mut members, "rewrites", Node::Arr(rows));
    }
    if !facts.headers.is_empty() {
        let rows = facts.headers.iter().map(|(pattern, pairs)| Spot { at: 0, node: Node::Obj(vec![member("match", text(pattern)), member("set", Node::Obj(pairs.iter().map(|(name, value)| member(name, text(value))).collect()))]) });
        set(&mut members, "headers", Node::Arr(rows.collect()));
    }
    let made = jsontree::pretty(&Node::Obj(members));
    sitefile::parse(&made, program_version)?;
    Ok(made)
}

/// [`fill`] with [`of_app`] and with `more`, the text of an `azproxy.json` with the parts that the packer of the app makes (`client`,
/// `rewrites`, `headers`). The count of the idle controls is always the one of this run.
///
/// # Errors
///
/// What [`fill`] returns. A time in `render` is refused: the pages of an app are rendered when it is packed.
pub fn fill_from_app(base: Option<&str>, facts: &AppFacts<'_>, more: Option<&str>, program_version: &str) -> Result<Filled> {
    let mut made = members_of(&of_app(facts))?;
    if let Some(more) = more {
        fill_members(&mut made, members_of(more)?, &mut Vec::new());
    }
    let made = jsontree::pretty(&Node::Obj(made));
    fill_with(base, Some(facts.idle_controls), &made, program_version)
}

/// The `paths` that the person's file lists for a pattern of `pages`: the pages of `/user/:id` that the app renders while it packs. Empty when
/// there is no file, no such entry or no list.
///
/// # Errors
///
/// What the reader says about a file that is no `azproxy.json`.
pub fn paths_of(base: Option<&str>, pattern: &str, program_version: &str) -> Result<Vec<String>> {
    let Some(base) = base else { return Ok(Vec::new()) };
    sitefile::check_names(base, program_version)?;
    let members = members_of(base)?;
    let Some(Node::Arr(rows)) = members.iter().find(|member| member.key == "pages").map(|member| &member.value.node) else { return Ok(Vec::new()) };
    let Some(Node::Obj(row)) = rows.iter().find(|row| name_of(row, "match") == Some(pattern)).map(|row| &row.node) else { return Ok(Vec::new()) };
    let Some(Node::Arr(paths)) = row.iter().find(|member| member.key == "paths").map(|member| &member.value.node) else { return Ok(Vec::new()) };
    Ok(paths.iter().filter_map(|path| if let Node::Str(path) = &path.node { Some(path.clone()) } else { None }).collect())
}

#[cfg(test)]
#[path = "sitefill_test.rs"]
mod tests;
