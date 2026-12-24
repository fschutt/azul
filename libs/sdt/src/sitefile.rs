//! `azproxy.json`, the file a person writes for a site.
//!
//! [`parse`] reads its text. The names come from the table of `sitekeys.rs`; the values become the same tree that `tomlite.rs` makes of an
//! `sdt.toml`, and the checks of `sitemeta.rs` run over that tree. So there is one set of rules. A refusal names the line and the path of the key
//! (`azproxy.json line 14, pages[2].render: ...`).
//!
//! [`Site::signed`] is the text that goes into the package: the tree written in one fixed way, as the entry `sdt.toml` of the package always
//! was. A site that uses no new key gives a text that every proxy reads; one that does says so in `min_azproxy`.
//!
//! A folder that has only an `sdt.toml` is read too: [`read`] makes the `azproxy.json` of it, and the packager writes that file once
//! ([`keep`]). The old file stays and is not read again.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    jsontree::{self, line_column, Member, Node, Spot},
    limits::Limits,
    partfile::PartFile,
    rd::distance,
    sitekeys::{Key, Shape, FORMAT, KINDS, ROOT},
    sitemeta::{self, version_of, Mode, Options, SiteMeta},
    sitemeta_web::{WEB_KEYS, WEB_SINCE},
    source::read_plain_file,
    tomlite::{self, Table, Value},
};

/// The name of the file.
pub const FILE: &str = "azproxy.json";
/// The name of the file of before.
pub const OLD_FILE: &str = "sdt.toml";
/// The schema that a person may keep beside the file, for the help of an editor. It is no file of the site.
pub const SCHEMA_FILE: &str = "azproxy.schema.json";

/// The keys that need a newer azproxy than 0.2.0, by their place in the signed text, and the version that reads them. [`parse`] raises
/// `min_azproxy` by it, so a person never has to know.
static SINCE: [(&[&str], &str); 13] = [(&["access"], "0.3.2"), (&["site", "web"], WEB_SINCE), (&["site", "web", "databases"], "0.3.2"), (&["relay"], "0.3.0"), (&["deploy", "go_back"], "0.3.0"), (&["deploy", "go_back_requests"], "0.3.0"), (&["deploy", "go_back_percent"], "0.3.0"), (&["run", "mount", "on_every_server"], "0.3.1"), (&["run", "ask_ahead"], "0.3.2"), (&["run", "cookies"], "0.3.2"), (&["run", "processes"], "0.3.2"), (&["run", "reach"], "0.3.2"), (&["run", "limits", "site_memory_mb"], "0.3.2")];

/// A site file that was read and checked.
#[derive(Clone, Debug)]
pub struct Site {
    /// The text for the package, without the tables of the build.
    pub signed: String,
    pub meta: SiteMeta,
    /// The text of the `azproxy.json` that was made of an `sdt.toml`: the folder has none yet.
    pub made: Option<String>,
    /// An `sdt.toml` lies beside the `azproxy.json` and is not read.
    pub old_beside: bool,
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// JSON to the tree
// ---------------------------------------------------------------------------------------------------------------------------------------

#[derive(Debug)]
enum Name {
    Key(String),
    Item(usize),
}

/// Where a value stands in the file. The tree has a number for each table and key, which is a line for `sdt.toml` and the place of one of
/// these for `azproxy.json`; 0 is the file itself.
#[derive(Debug)]
struct Place {
    parent: u32,
    name: Name,
    at: usize,
}

/// The places of a tree and the text they stand in.
struct Places<'a> {
    text: &'a str,
    list: Vec<Place>,
    /// The file says `"kind": "php"`, which the checks know as `wasix`.
    php: bool,
}

impl Places<'_> {
    fn add(&mut self, parent: u32, name: Name, at: usize) -> u32 {
        self.list.push(Place { parent, name, at });
        u32::try_from(self.list.len()).unwrap_or(0)
    }

    fn get(&self, place: u32) -> Option<&Place> {
        self.list.get(usize::try_from(place).ok()?.checked_sub(1)?)
    }

    /// `pages[2].render`
    fn path(&self, place: u32) -> String {
        let mut names = Vec::new();
        let mut next = place;
        while let Some(place) = self.get(next) {
            names.push(&place.name);
            next = place.parent;
        }
        let mut out = String::new();
        for name in names.into_iter().rev() {
            match name {
                Name::Item(at) => out.push_str(&format!("[{at}]")),
                Name::Key(key) => {
                    if !out.is_empty() {
                        out.push('.');
                    }
                    out.push_str(&shown_key(key));
                }
            }
        }
        out
    }

    fn fail(&self, code: &'static str, place: u32, message: impl AsRef<str>) -> SdtError {
        let head = match self.get(place) {
            None => FILE.to_string(),
            Some(found) => format!("{FILE} line {}, {}", line_column(self.text, found.at).0, self.path(place)),
        };
        SdtError::input(code, format!("{head}: {}", message.as_ref()))
    }

    /// An error of the checks, which name a table and a number, as one that names a line and a path.
    fn placed(&self, error: SdtError) -> SdtError {
        let Some(rest) = error.detail.strip_prefix(OLD_FILE) else { return SdtError { detail: reword(&error.detail), ..error } };
        let (head, message) = rest.split_once(": ").unwrap_or(("", rest));
        let place = head.rsplit_once("line ").and_then(|(_, number)| number.parse::<u32>().ok()).unwrap_or(0);
        let mut message = reword(message);
        if self.php {
            message = message.replace("\"kind\": \"wasix\"", "\"kind\": \"php\"");
        }
        // `mount is a list` starts with the name of the key in the tree.
        if let Some(Name::Key(name)) = self.get(place).map(|place| &place.name) {
            let rest = message.split_once(' ').filter(|(old, _)| old != name && renamed(old) == Some(name.as_str())).map(|(_, rest)| rest.to_string());
            if let Some(rest) = rest {
                message = format!("{name} {rest}");
            }
        }
        if place == 0 && !head.trim().is_empty() {
            return SdtError { detail: format!("{FILE} {}: {message}", reword(head.trim())), ..error };
        }
        self.fail(error.code, place, message)
    }
}

/// A key as a path shows it: a long one or one with odd characters is cut and quoted.
fn shown_key(key: &str) -> String {
    if !key.is_empty() && key.len() <= 80 && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'$')) {
        return key.to_string();
    }
    let cut: String = key.chars().take(60).collect();
    format!("{cut:?}")
}

struct Lift<'a> {
    places: Places<'a>,
    /// The keys that go into `[site.web]`.
    web: Vec<(String, u32, Value)>,
    /// `kind` is `php`: the place of the key.
    php: Option<u32>,
}

impl Lift<'_> {
    fn unknown(&self, keys: &[Key], key: &str, place: u32) -> SdtError {
        let shown = shown_key(key);
        if let Some(now) = keys.iter().find(|known| known.old == key) {
            return self.places.fail("sdt-toml-key", place, format!("the key {shown} is written {} here (example: {})", now.name, now.example()));
        }
        // A key of thousands of characters is no typing error, and to compare it costs time.
        let near = if key.len() > 64 { None } else { keys.iter().map(|known| (distance(key, known.name), known)).filter(|(d, known)| *d <= 2 || (!key.is_empty() && known.name.starts_with(key)) || key.starts_with(known.name)).min_by_key(|(d, known)| (*d, known.name)) };
        let message = match near {
            Some((_, known)) => format!("the key {shown} is not known here; the nearest is {} (example: {})", known.name, known.example()),
            None => format!("the key {shown} is not known here; the keys are {}", keys.iter().map(|known| known.name).collect::<Vec<_>>().join(", ")),
        };
        self.places.fail("sdt-toml-key", place, message)
    }

    /// The members of an object as a table. `keys` are the ones it may have; `None`: free names, or a value that is no object by its shape (the
    /// checks say so).
    fn table(&mut self, members: Vec<Member>, keys: Option<&'static [Key]>, line: u32) -> Result<Table> {
        let mut table = Table::at(line);
        for member in members {
            let place = self.places.add(line, Name::Key(member.key.clone()), member.at);
            let known = match keys {
                None => None,
                Some(keys) => Some(keys.iter().find(|known| known.name == member.key).ok_or_else(|| self.unknown(keys, &member.key, place))?),
            };
            let value = self.value(member.value, known.map(|known| &known.shape), place)?;
            match known {
                Some(known) if known.web => self.web.push((known.old.to_string(), place, value)),
                _ => table.put(known.map_or(member.key, |known| known.old.to_string()), place, value).map_err(|error| self.places.fail("sdt-toml-key", place, error.what))?,
            }
        }
        Ok(table)
    }

    fn value(&mut self, spot: Spot, shape: Option<&'static Shape>, place: u32) -> Result<Value> {
        Ok(match spot.node {
            Node::Bool(flag) => Value::Bool(flag),
            Node::Int(number) => Value::Int(number),
            Node::Str(text) => Value::Str(text),
            Node::Obj(members) => Value::Table(self.table(members, shape.and_then(Shape::table), place)?),
            Node::Arr(items) => {
                let rows = shape.and_then(Shape::rows);
                let mut out = Vec::with_capacity(items.len());
                for (at, item) in items.into_iter().enumerate() {
                    out.push(match item.node {
                        Node::Obj(members) => {
                            let row = self.places.add(place, Name::Item(at), item.at);
                            Value::Table(self.table(members, rows, row)?)
                        }
                        _ => self.value(item, None, place)?,
                    });
                }
                Value::Arr(out)
            }
        })
    }

    /// The word of `site.kind` as the signed text has it.
    fn kind(&mut self, table: &mut Table) -> Result<()> {
        let Some(entry) = table.entry("kind") else { return Ok(()) };
        let (place, word) = (entry.line, match &entry.value {
            Value::Str(word) => word.clone(),
            _ => return Ok(()),
        });
        let old = match word.as_str() {
            "php" => {
                self.php = Some(place);
                "wasix"
            }
            "app" => "client-run",
            "static" | "wasix" => return Ok(()),
            "client-run" => return Err(self.places.fail("sdt-toml-value", place, "the kind client-run is written \"app\" here")),
            _ => return Err(self.places.fail("sdt-toml-value", place, format!("{word:?} is none of {}", KINDS.join(", ")))),
        };
        table.set("kind", Value::Str(old.to_string()));
        Ok(())
    }
}

/// `format`, `min_azproxy` and `$schema`, which are looked at before the names of the other keys: a file for a newer program may have keys
/// that this one does not know, and "update" is the sentence that helps then.
fn check_head(members: &[Member], places: &mut Places<'_>, program_version: &str) -> Result<()> {
    let mut format = None;
    for member in members {
        let mut fail = |code: &'static str, message: String| {
            let place = places.add(0, Name::Key(member.key.clone()), member.at);
            Err(places.fail(code, place, message))
        };
        match (member.key.as_str(), &member.value.node) {
            ("format", Node::Int(number)) if *number == FORMAT => format = Some(()),
            ("format", Node::Int(number)) if *number > FORMAT => return fail("sdt-toml-version", format!("this azproxy reads format {FORMAT}, and the file has {number}: azproxy update")),
            ("format", _) => return fail("sdt-toml-version", format!("write \"format\": {FORMAT}")),
            ("min_azproxy", Node::Str(text)) => {
                if version_of(text).is_some_and(|wanted| wanted > version_of(program_version).unwrap_or((0, 0, 0))) {
                    return fail("sdt-toml-version", format!("the file asks for azproxy {text}, and this one is {program_version}: azproxy update"));
                }
            }
            ("$schema", node) if !matches!(node, Node::Str(_)) => return fail("sdt-toml-type", "$schema is the address or the path of the schema, as text".to_string()),
            _ => {}
        }
    }
    format.ok_or_else(|| places.fail("sdt-toml-missing", 0, format!("format is missing (write \"format\": {FORMAT} first)")))
}

/// Raises `min_azproxy` to what the keys of the file need.
fn raise(root: &mut Table) {
    /// Whether the key is there; in a list, whether one of its tables has it.
    fn there(table: &Table, path: &[&str]) -> bool {
        let Some((name, rest)) = path.split_first() else { return true };
        match table.get(name) {
            Some(Value::Table(inner)) => there(inner, rest),
            Some(Value::Arr(rows)) if !rest.is_empty() => rows.iter().any(|row| matches!(row, Value::Table(row) if there(row, rest))),
            Some(_) => rest.is_empty(),
            None => false,
        }
    }
    let Some(needed) = SINCE.iter().filter(|(path, _)| there(root, path)).map(|(_, version)| *version).max_by_key(|version| version_of(version)) else { return };
    match root.get("min_azproxy") {
        // What is no version is refused by the checks.
        Some(Value::Str(text)) if version_of(text).is_none_or(|have| Some(have) >= version_of(needed)) => {}
        Some(Value::Str(_)) => root.set("min_azproxy", Value::Str(needed.to_string())),
        Some(_) => {}
        None => {
            let _ = root.put("min_azproxy".to_string(), 0, Value::Str(needed.to_string()));
        }
    }
}

/// The text as the tree of the checks.
fn lift<'a>(text: &'a str, program_version: &str) -> Result<(Table, Places<'a>)> {
    let top = jsontree::parse(text).map_err(|error| {
        let (line, column) = line_column(text, error.at);
        SdtError::input("sdt-toml-syntax", format!("{FILE} line {line}, column {column}: {}", error.what))
    })?;
    let mut lift = Lift { places: Places { text, list: Vec::new(), php: false }, web: Vec::new(), php: None };
    let Node::Obj(members) = top.node else { return Err(lift.places.fail("sdt-toml-syntax", 0, "the file is one object: it starts with { and ends with }")) };
    check_head(&members, &mut lift.places, program_version)?;
    let members: Vec<Member> = members.into_iter().filter(|member| member.key != "$schema").collect();
    let mut root = lift.table(members, Some(&ROOT), 0)?;
    root.set("format", Value::Int(i64::try_from(sitemeta::FORMAT).unwrap_or(2)));
    if let Some(Value::Table(site)) = root.get_mut("site") {
        lift.kind(site)?;
        let mut web = Table::at(0);
        let mut all = std::mem::take(&mut lift.web);
        all.sort_by_key(|(key, ..)| WEB_KEYS.iter().position(|(known, _)| known == key).unwrap_or(WEB_KEYS.len()));
        lift.places.php = lift.php.is_some();
        for (key, place, value) in all {
            web.put(key, place, value).map_err(|error| lift.places.fail("sdt-toml-key", place, error.what))?;
        }
        if let Some(place) = lift.php.filter(|_| web.get("php").is_none()) {
            let _ = web.put("php".to_string(), place, Value::Table(Table::at(place)));
        }
        if !web.entries.is_empty() {
            let _ = site.put("web".to_string(), 0, Value::Table(web));
        }
    }
    if let Some(entry) = root.entry("optimize").filter(|entry| matches!(entry.value, Value::Bool(false))) {
        let place = entry.line;
        let mut off = Table::at(place);
        for (key, value) in [("pictures", Value::Bool(false)), ("texts", Value::Bool(false)), ("variants", Value::Arr(Vec::new()))] {
            off.put(key.to_string(), place, value).map_err(|error| lift.places.fail("sdt-toml-key", place, error.what))?;
        }
        root.set("optimize", Value::Table(off));
    }
    raise(&mut root);
    Ok((root, lift.places))
}

/// Reads the text of an `azproxy.json`.
///
/// # Errors
///
/// `sdt-toml-syntax` with the line and the column for text that is no JSON, and `sdt-toml-*` with the line and the path of the key for the
/// first name or value that is wrong.
pub fn parse(text: &str, program_version: &str) -> Result<Site> {
    let (root, places) = lift(text, program_version)?;
    let meta = sitemeta::from_table(&root, 0, &Options { mode: Mode::Author, program_version: program_version.to_string() }).map_err(|error| places.placed(error))?;
    Ok(Site { signed: signed_text(&root), meta, made: None, old_beside: false })
}

/// Whether the text is an `azproxy.json` as far as its names go: the file of a person that is filled in may lack keys that have to be there.
///
/// # Errors
///
/// What [`parse`] says about the syntax, the format and a name that is not known.
pub fn check_names(text: &str, program_version: &str) -> Result<()> {
    lift(text, program_version).map(|_| ())
}

/// The line of the key with this path (`pages[2].render`); `None` when the text does not have it, or is refused by [`check_names`].
#[must_use]
pub fn line_of(text: &str, path: &str, program_version: &str) -> Option<usize> {
    let (_, places) = lift(text, program_version).ok()?;
    let at = (1..=places.list.len()).filter_map(|at| u32::try_from(at).ok()).find(|at| places.path(*at) == path)?;
    places.get(at).map(|place| line_column(text, place.at).0)
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The tree to the signed text
// ---------------------------------------------------------------------------------------------------------------------------------------

fn toml_text(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn toml_key(key: &str, out: &mut String) {
    if !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
        out.push_str(key);
    } else {
        toml_text(key, out);
    }
}

fn toml_value(value: &Value, out: &mut String) {
    match value {
        Value::Str(text) => toml_text(text, out),
        Value::Int(number) => out.push_str(&number.to_string()),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Arr(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                toml_value(item, out);
            }
            out.push(']');
        }
        Value::Table(table) => {
            out.push('{');
            for (at, entry) in table.entries.iter().enumerate() {
                out.push_str(if at > 0 { ", " } else { " " });
                toml_key(&entry.key, out);
                out.push_str(" = ");
                toml_value(&entry.value, out);
            }
            out.push_str(if table.entries.is_empty() { "}" } else { " }" });
        }
    }
}

fn toml_lines(table: &Table, out: &mut String) {
    for entry in &table.entries {
        toml_key(&entry.key, out);
        out.push_str(" = ");
        toml_value(&entry.value, out);
        out.push('\n');
    }
}

/// The rows of a list of tables, `None` for any other value and for an empty list.
fn rows_of(value: &Value) -> Option<Vec<&Table>> {
    match value {
        Value::Arr(items) if !items.is_empty() => items.iter().map(|item| if let Value::Table(table) = item { Some(table) } else { None }).collect(),
        _ => None,
    }
}

/// The tree in the one way it is signed: the plain keys first, then the tables, both in the order of [`ROOT`], with one line for each key.
fn signed_text(root: &Table) -> String {
    let rank = |key: &str| ROOT.iter().position(|known| known.old == key).unwrap_or(ROOT.len());
    let mut order: Vec<&tomlite::Entry> = root.entries.iter().collect();
    order.sort_by_key(|entry| rank(&entry.key));
    let mut out = String::new();
    for entry in order.iter().filter(|entry| !matches!(entry.value, Value::Table(_)) && rows_of(&entry.value).is_none()) {
        toml_key(&entry.key, &mut out);
        out.push_str(" = ");
        toml_value(&entry.value, &mut out);
        out.push('\n');
    }
    for entry in order {
        if let Value::Table(table) = &entry.value {
            out.push_str("\n[");
            toml_key(&entry.key, &mut out);
            out.push_str("]\n");
            toml_lines(table, &mut out);
        }
        for table in rows_of(&entry.value).unwrap_or_default() {
            out.push_str("\n[[");
            toml_key(&entry.key, &mut out);
            out.push_str("]]\n");
            toml_lines(table, &mut out);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The tree to JSON
// ---------------------------------------------------------------------------------------------------------------------------------------

fn spot(node: Node) -> Spot {
    Spot { at: 0, node }
}

fn node_of(value: &Value, shape: Option<&'static Shape>) -> Node {
    match value {
        Value::Str(text) => Node::Str(text.clone()),
        Value::Int(number) => Node::Int(*number),
        Value::Bool(flag) => Node::Bool(*flag),
        Value::Table(table) => Node::Obj(members_of(table, shape.and_then(Shape::table))),
        Value::Arr(items) => {
            let rows = shape.and_then(Shape::rows);
            Node::Arr(items.iter().map(|item| spot(if let Value::Table(table) = item { Node::Obj(members_of(table, rows)) } else { node_of(item, None) })).collect())
        }
    }
}

fn members_of(table: &Table, keys: Option<&'static [Key]>) -> Vec<Member> {
    table
        .entries
        .iter()
        .map(|entry| {
            let known = keys.and_then(|keys| keys.iter().find(|known| known.old == entry.key));
            Member { key: known.map_or_else(|| entry.key.clone(), |known| known.name.to_string()), at: 0, value: spot(node_of(&entry.value, known.map(|known| &known.shape))) }
        })
        .collect()
}

/// The `azproxy.json` that says what `table` says: the tree of an `sdt.toml`, or of the signed text of a package.
fn json_text(table: &Table) -> String {
    let mut root: Vec<Member> = Vec::new();
    let site_keys = ROOT.iter().find(|key| key.name == "site").and_then(|key| key.shape.table()).unwrap_or(&[]);
    for entry in table.entries.iter().filter(|entry| !["build", "sign", "files"].contains(&entry.key.as_str())) {
        let known = ROOT.iter().find(|known| known.old == entry.key);
        let mut node = node_of(&entry.value, known.map(|known| &known.shape));
        if entry.key == "format" {
            node = Node::Int(FORMAT);
        }
        if let (true, Node::Obj(members)) = (entry.key == "site", &mut node) {
            let web = members.iter().position(|member| member.key == "web").map(|at| members.remove(at));
            let mut php = false;
            if let (Some(_), Some(Value::Table(site))) = (&web, table.get("site")) {
                if let Some(Value::Table(web)) = site.get("web") {
                    for entry in &web.entries {
                        php |= entry.key == "php";
                        let own = site_keys.iter().find(|key| key.web && key.old == entry.key);
                        let known = own.or_else(|| ROOT.iter().find(|key| key.web && key.old == entry.key));
                        let member = Member { key: known.map_or_else(|| entry.key.clone(), |known| known.name.to_string()), at: 0, value: spot(node_of(&entry.value, known.map(|known| &known.shape))) };
                        if matches!(&member.value.node, Node::Obj(inner) if inner.is_empty()) && entry.key == "php" {
                            continue;
                        }
                        if own.is_some() {
                            members.push(member);
                        } else {
                            root.push(member);
                        }
                    }
                }
            }
            if let Some(kind) = members.iter_mut().find(|member| member.key == "kind") {
                let word = match &kind.value.node {
                    Node::Str(word) if word == "client-run" => Some("app"),
                    Node::Str(word) if word == "wasix" && php => Some("php"),
                    _ => None,
                };
                if let Some(word) = word {
                    kind.value.node = Node::Str(word.to_string());
                }
            }
        }
        root.push(Member { key: known.map_or_else(|| entry.key.clone(), |known| known.name.to_string()), at: 0, value: spot(node) });
    }
    root.sort_by_key(|member| ROOT.iter().position(|key| key.name == member.key).unwrap_or(ROOT.len()));
    jsontree::pretty(&Node::Obj(root))
}

/// The `azproxy.json` of an `sdt.toml`: the same site in the new form. Comments are not taken over, JSON has none.
///
/// # Errors
///
/// What the checks say about the text of the `sdt.toml`, with its lines, and `sdt-site-convert` when the two forms do not say the same (a
/// fault of this program: nothing is written then).
pub fn from_toml(text: &str, program_version: &str, limits: &Limits) -> Result<Site> {
    let options = Options { mode: Mode::Author, program_version: program_version.to_string() };
    let meta = sitemeta::parse(text, &options, limits)?;
    let table = tomlite::parse(text).map_err(|error| SdtError::input("sdt-toml-syntax", format!("{OLD_FILE} line {}: {}", error.line, error.what)))?;
    let json = json_text(&table);
    let mut site = parse(&json, program_version).map_err(|error| SdtError::input("sdt-site-convert", format!("{OLD_FILE} could not be written as {FILE} ({}): write {FILE} by hand", error.detail)))?;
    site.meta.min_azproxy.clone_from(&meta.min_azproxy);
    if site.meta != meta {
        return Err(SdtError::input("sdt-site-convert", format!("{OLD_FILE} could not be written as {FILE} (the two do not say the same): write {FILE} by hand")));
    }
    let mut site = parse(&json, program_version)?;
    site.made = Some(json);
    Ok(site)
}

/// The `azproxy.json` of the signed text of a package (`sdt.toml` with the tables of the build).
///
/// # Errors
///
/// `sdt-toml-syntax` for a text that is no such file.
pub fn json_of_signed(text: &str) -> Result<String> {
    let table = tomlite::parse(text).map_err(|error| SdtError::input("sdt-toml-syntax", format!("{OLD_FILE} line {}: {}", error.line, error.what)))?;
    Ok(json_text(&table))
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The folder
// ---------------------------------------------------------------------------------------------------------------------------------------

/// Whether the folder has a site file, of the new or of the old name.
#[must_use]
pub fn present(folder: &Path) -> bool {
    [FILE, OLD_FILE].iter().any(|name| fs::symlink_metadata(folder.join(name)).is_ok())
}

fn text_of(path: &Path, name: &str, cap: u64) -> Result<String> {
    let bytes = read_plain_file(path, None, cap)?;
    String::from_utf8(bytes).map_err(|_| SdtError::input("sdt-toml-syntax", format!("{name} is not UTF-8 text: save it as UTF-8")))
}

/// Reads the site file of `folder` and checks it: `azproxy.json`, or the `sdt.toml` of a folder that has no `azproxy.json`. It writes nothing.
///
/// # Errors
///
/// `sdt-pack-folder` when the folder or the file is not there, `sdt-too-large` for a file over its cap, `sdt-two-files` when an `sdt.toml`
/// was changed after the `azproxy.json` and says something else, and what [`parse`] and [`from_toml`] return.
pub fn read(folder: &Path, program_version: &str, limits: &Limits) -> Result<Site> {
    let shown = folder.display();
    let name = folder.file_name().map_or_else(|| "site".to_string(), |name| name.to_string_lossy().to_string());
    let make = format!("azproxy template init static {name}");
    match fs::metadata(folder) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(SdtError::input("sdt-pack-folder", format!("{shown} is not a folder: give the folder that holds {FILE}, or make one: {make}"))),
        Err(_) => return Err(SdtError::input("sdt-pack-folder", format!("{shown} is not a folder that can be read: give the folder that holds {FILE}, or make one: {make}"))),
    }
    let there = |name: &str| fs::symlink_metadata(folder.join(name)).ok();
    let (file, meta) = match (there(FILE), there(OLD_FILE)) {
        (Some(meta), _) => (FILE, meta),
        (None, Some(meta)) => (OLD_FILE, meta),
        (None, None) => return Err(SdtError::input("sdt-pack-folder", format!("{shown} has no {FILE}: {make} writes one"))),
    };
    let path = folder.join(file);
    if !meta.is_file() {
        return Err(SdtError::input("sdt-pack-folder", format!("{} is a link or a folder: {file} is a plain file", path.display())));
    }
    let cap = if file == FILE { jsontree::MAX_FILE_BYTES } else { limits.meta_bytes.min(jsontree::MAX_FILE_BYTES) } as u64;
    if meta.len() > cap {
        return Err(SdtError::input("sdt-too-large", format!("{} is {}, and a site file is at most {}", path.display(), crate::limits::bytes_text(meta.len()), crate::limits::bytes_text(cap))));
    }
    let text = text_of(&path, file, cap)?;
    if file == OLD_FILE {
        return from_toml(&text, program_version, limits);
    }
    let mut site = parse(&text, program_version)?;
    if let Some(old) = there(OLD_FILE) {
        nothing_lost(folder, &old, &meta, &site, program_version, limits)?;
        site.old_beside = true;
    }
    Ok(site)
}

/// Refuses a folder whose `sdt.toml` was changed after its `azproxy.json` and says something else: a rule that somebody wrote into the file
/// that is not read any more (a path below `deny`) would be missing on the site without a word. An older `sdt.toml` is only named.
fn nothing_lost(folder: &Path, old: &fs::Metadata, new: &fs::Metadata, site: &Site, program_version: &str, limits: &Limits) -> Result<()> {
    let is_later = matches!((old.modified(), new.modified()), (Ok(old), Ok(new)) if old > new);
    if !is_later || !old.is_file() {
        return Ok(());
    }
    let path = folder.join(OLD_FILE);
    let what = match text_of(&path, OLD_FILE, limits.meta_bytes.min(jsontree::MAX_FILE_BYTES) as u64).and_then(|text| from_toml(&text, program_version, limits)) {
        Ok(other) => match first_difference(&other.signed, &site.signed) {
            Some(line) => format!("says something else than {FILE}: {line}"),
            None => return Ok(()),
        },
        Err(error) => format!("cannot be read ({})", error.detail),
    };
    Err(SdtError::input("sdt-two-files", format!("{} was changed after {FILE} and {what}. {FILE} is the file of the site: write the change there and remove {OLD_FILE}", path.display())))
}

/// The first line of one signed text that the other has not, with the file that has it. `None` when the two say the same.
fn first_difference(old: &str, new: &str) -> Option<String> {
    if old == new {
        return None;
    }
    let missing = |from: &str, there: &str| from.lines().find(|line| !there.lines().any(|other| other == *line)).map(|line| line.chars().take(200).collect::<String>());
    let only = |file: &str, line: String| format!("only {file} has `{line}`");
    let found = missing(old, new).map(|line| only(OLD_FILE, line)).or_else(|| missing(new, old).map(|line| only(FILE, line)));
    Some(found.unwrap_or_else(|| "the same lines stand in another place".to_string()))
}

/// Writes the `azproxy.json` that was made of an `sdt.toml`. A file that is there already is never replaced.
///
/// # Errors
///
/// `sdt-out-*` and `sdt-io` when the folder cannot be written.
pub fn keep(folder: &Path, text: &str, rng: &mut dyn Rng) -> Result<PathBuf> {
    let path = folder.join(FILE);
    if fs::symlink_metadata(&path).is_ok() {
        return Err(SdtError::input("sdt-out-kind", format!("{} is there already", path.display())));
    }
    let mut part = PartFile::create(&path, rng)?;
    part.write_all(text.as_bytes()).map_err(|error| SdtError::io(format!("{} cannot be written: {error}", path.display())))?;
    part.commit_new()?;
    Ok(path)
}

/// The sentence for a folder whose `azproxy.json` was just made.
#[must_use]
pub fn made_text(path: &Path) -> String {
    format!("{} is new: it says what {OLD_FILE} says, and it is the file that is read from now on. {OLD_FILE} stays as it is", path.display())
}

/// The sentence for a folder that has both files.
#[must_use]
pub fn beside_text(folder: &Path) -> String {
    format!("{} is not read: {FILE} beside it is the file of the site. Remove {OLD_FILE} when you do not need it", folder.join(OLD_FILE).display())
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The words of a sentence
// ---------------------------------------------------------------------------------------------------------------------------------------

/// The path and the keys of a table that a sentence names as `[run.limits]` or `[[redirect]]`.
fn header(name: &str) -> Option<(String, Option<&'static [Key]>)> {
    let mut path = String::new();
    let mut keys: Option<&'static [Key]> = Some(&ROOT);
    for part in name.split('.') {
        let known = keys?.iter().find(|key| key.old == part && !key.web)?;
        if !path.is_empty() {
            path.push('.');
        }
        path.push_str(known.name);
        keys = known.shape.table().or_else(|| known.shape.rows());
    }
    Some((path, keys))
}

/// The name of a key wherever it stands: `mount` is `mounts`.
fn renamed(old: &str) -> Option<&'static str> {
    fn find(keys: &'static [Key], old: &str) -> Option<&'static str> {
        keys.iter().find(|key| key.old == old).map(|key| key.name).or_else(|| keys.iter().find_map(|key| key.shape.table().or_else(|| key.shape.rows()).and_then(|inner| find(inner, old))))
    }
    find(&ROOT, old)
}

/// A value of a sentence in JSON, and how long it is in `text`. `key` is the key it belongs to.
fn value_at(key: &str, text: &str) -> Option<(String, usize)> {
    let (value, len) = tomlite::value_at(text)?;
    let value = match value {
        Value::Str(word) if key == "kind" && word == "client-run" => Value::Str("app".to_string()),
        other => other,
    };
    Some((jsontree::inline(&node_of(&value, None)), len))
}

/// A sentence that was written for `sdt.toml` in the words of `azproxy.json`: `[package] exclude = ["*.map"]` is `package.exclude: ["*.map"]`, `ttl = "1h"` is
/// `"ttl": "1h"`. What is no known key or no value stays as it is.
#[must_use]
pub fn reword(sentence: &str) -> String {
    let word_byte = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let sentence = sentence.replace("a list of tables ([[name]] lines)", "a list of objects").replace("the table [", "[").replace("] table", "]");
    let text = sentence.as_str();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    while at < bytes.len() {
        let rest = &text[at..];
        let starts = at == 0 || !(word_byte(bytes[at - 1]) || matches!(bytes[at - 1], b'.' | b'/' | b'"' | b'$'));
        if starts {
            if let Some(after) = rest.strip_prefix(OLD_FILE).filter(|after| !after.bytes().next().is_some_and(word_byte)) {
                out.push_str(FILE);
                at = text.len() - after.len();
                continue;
            }
            if rest.starts_with('[') {
                let open = if rest.starts_with("[[") { 2 } else { 1 };
                let name_len = rest[open..].bytes().take_while(|b| b.is_ascii_lowercase() || matches!(b, b'_' | b'.')).count();
                let close = &rest[open + name_len..];
                if let Some((path, keys)) = close.starts_with(&"]]"[..open]).then(|| header(&rest[open..open + name_len])).flatten() {
                    at += open + name_len + open;
                    out.push_str(&path);
                    let rest = &text[at..];
                    // `[[limit]] 3` is limits[2]; `[package] exclude` is package.exclude.
                    let digits = rest.strip_prefix(' ').map_or(0, |rest| rest.bytes().take_while(u8::is_ascii_digit).count());
                    if let Some(row) = (open == 2 && digits > 0).then(|| rest[1..=digits].parse::<usize>().ok()).flatten().filter(|row| *row > 0) {
                        out.push_str(&format!("[{}]", row - 1));
                        at += 1 + digits;
                        continue;
                    }
                    if let Some(key_text) = rest.strip_prefix(' ') {
                        let len = key_text.bytes().take_while(|b| word_byte(*b)).count();
                        if let Some(key) = keys.and_then(|keys| keys.iter().find(|key| key.old == &key_text[..len])) {
                            out.push('.');
                            out.push_str(key.name);
                            at += 1 + len;
                            if let Some((value, used)) = text[at..].strip_prefix(" = ").and_then(|rest| value_at(key.old, rest)) {
                                out.push_str(": ");
                                out.push_str(&value);
                                at += 3 + used;
                            }
                        }
                    }
                    continue;
                }
            }
            let len = rest.bytes().take_while(|b| word_byte(*b)).count();
            if len > 0 {
                let word = &rest[..len];
                if let Some((name, (value, used))) = rest[len..].strip_prefix(" = ").and_then(|after| Some((renamed(word)?, value_at(word, after)?))) {
                    out.push_str(&format!("\"{name}\": {value}"));
                    at += len + 3 + used;
                    continue;
                }
                if word == "a" && rest[1..].starts_with(" table") && !rest[7..].bytes().next().is_some_and(word_byte) {
                    out.push_str("an object");
                    at += 7;
                    continue;
                }
                out.push_str(word);
                at += len;
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else { break };
        out.push(ch);
        at += ch.len_utf8();
    }
    out
}

#[cfg(test)]
#[path = "sitefile_test.rs"]
mod tests;
