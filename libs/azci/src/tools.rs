//! The tools of the tool store, and whether one is patched. Patching is never silent: a
//! patched tool is marked, with a line for each patch that says why.
//!
//! A store is a database as libs/azci-tools/upload.py fills it: a libsql server or a
//! local file. Its column `provenance` holds
//! `{"base":{...},"patches":[{"file","sha384","upstream","why"}],"added":[{"file","sha384","to","why"}]}`. The files of `added` are files of
//! this project that go into a package; only `patches` make a tool patched.

use std::path::PathBuf;

use azlin_secrets::{HttpRequest, Transport, Zeroizing};
use serde_json::{json, Value};

use crate::{bundled::Bundled, location::Location, replicate};

/// A longer text from the store is cut off.
const LONGEST: usize = 300;
/// More patches of one tool than this are counted, not listed.
const MOST_PATCHES: usize = 50;

/// A tool store in a database.
pub enum Database {
    File(PathBuf),
    /// `token`: empty when the server asks for none.
    Server { url: String, token: Zeroizing<String> },
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The variables that name a tool store of the user's own: a file, and a database server.
pub static OWN_FILE: &str = "AZCI_SQLITE";
pub static OWN_SERVER: &str = "AZCI_TURSO_URL";

impl Database {
    /// `libsql://...` or `https://...` is a server, anything else a file.
    pub fn at(address: &str, token: Option<String>) -> Database {
        if address.contains("://") {
            Database::Server {
                url: address.to_string(),
                token: Zeroizing::new(token.unwrap_or_default()),
            }
        } else {
            Database::File(PathBuf::from(address))
        }
    }

    /// The store the user set up: `AZCI_SQLITE`, or `AZCI_TURSO_URL` with
    /// `AZCI_TURSO_TOKEN`. `None` without one.
    pub fn own() -> Result<Option<Database>, String> {
        let database = if let Some(file) = variable(OWN_FILE) {
            Database::File(PathBuf::from(file))
        } else if let Some(url) = variable(OWN_SERVER) {
            Database::at(&url, variable("AZCI_TURSO_TOKEN"))
        } else {
            return Ok(None);
        };
        database.must_exist()?;
        Ok(Some(database))
    }

    /// A file that is read must be there: `sqlite3` would make an empty one.
    pub fn must_exist(&self) -> Result<(), String> {
        match self {
            Database::File(file) if !file.is_file() => {
                Err(format!("there is no tool store at {}", file.display()))
            }
            _ => Ok(()),
        }
    }

    /// Makes the folder of a file that is to be written.
    pub fn make_room(&self) -> Result<(), String> {
        let Database::File(file) = self else {
            return Ok(());
        };
        match file.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(folder) => crate::private::make_folder(folder)
                .map_err(|e| format!("{}: {e}", folder.display())),
            None => Ok(()),
        }
    }

    pub fn same_as(&self, other: &Database) -> bool {
        match (self, other) {
            (Database::File(a), Database::File(b)) => {
                a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
            }
            (Database::Server { url: a, .. }, Database::Server { url: b, .. }) => {
                a.trim_end_matches('/') == b.trim_end_matches('/')
            }
            _ => false,
        }
    }

    /// The rows of a query that selects one column.
    pub fn query(&self, transport: &dyn Transport, sql: &str) -> Result<Vec<String>, String> {
        let (url, token) = match self {
            Database::File(file) => return transport.sqlite(file, &[sql.to_string()]),
            Database::Server { url, token } => (url, token),
        };
        let url = url.replacen("libsql://", "https://", 1);
        let url = url.trim_end_matches('/');
        if !crate::loopback::reachable(url) {
            return Err("a tool store's address starts with libsql:// or https://".to_string());
        }
        let body = json!({
            "requests": [{ "type": "execute", "stmt": { "sql": sql } }, { "type": "close" }]
        });
        let mut headers = vec![("Content-Type", "application/json".to_string())];
        if !token.is_empty() {
            headers.push(("Authorization", format!("Bearer {}", token.as_str())));
        }
        let answer = transport
            .http(&HttpRequest {
                method: "POST",
                url: format!("{url}/v2/pipeline"),
                headers,
                body: Some(body.to_string()),
            })
            .map_err(|why| crate::location::hidden(&why, url))?;
        if answer.status != 200 {
            return Err(format!("the tool store answered HTTP {}", answer.status));
        }
        let answer: Value = serde_json::from_str(&answer.body)
            .map_err(|e| format!("the answer of the tool store cannot be read: {e}; it begins with {:?}", answer.body.chars().take(80).collect::<String>()))?;
        let first = &answer["results"][0];
        if first["type"] != "ok" {
            let why = first["error"]["message"].as_str().unwrap_or("no reason given");
            return Err(format!("the tool store refused: {why}"));
        }
        Ok(first["response"]["result"]["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row[0]["value"].as_str().map(str::to_string))
            .collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub file: String,
    pub why: String,
    /// The sha384 of the patch, 96 hex digits, or empty when the record has none.
    pub sha384: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Provenance {
    NotRecorded,
    Original,
    Patched(Vec<Patch>),
    /// There is a record and it cannot be read: the tool may be patched.
    Unreadable,
}

/// A text of the store on one line, and not too long.
fn text(of: &Value, key: &str) -> String {
    of[key]
        .as_str()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LONGEST)
        .collect()
}

impl Provenance {
    /// `None`: the column is NULL.
    pub fn parse(record: Option<&str>) -> Provenance {
        let Some(record) = record else {
            return Provenance::NotRecorded;
        };
        let record: Value = serde_json::from_str(record).unwrap_or(Value::Null);
        match record["patches"].as_array() {
            None => Provenance::Unreadable,
            Some(patches) if patches.is_empty() => Provenance::Original,
            Some(patches) => Provenance::Patched(
                patches
                    .iter()
                    .map(|p| Patch { file: text(p, "file"), why: text(p, "why"), sha384: text(p, "sha384") })
                    .collect(),
            ),
        }
    }

    /// The patch set of the artifacts: the sha384 of the text that holds the sha384 of each patch, in the order of the record,
    /// each followed by a newline. A tool with no patch has the digest of the empty text. `None` when the record says
    /// nothing, cannot be read, or has a patch without its digest: then the engine cannot be told from another.
    pub fn patch_set(&self) -> Option<String> {
        let patches: &[Patch] = match self {
            Provenance::Original => &[],
            Provenance::Patched(patches) => patches,
            Provenance::NotRecorded | Provenance::Unreadable => return None,
        };
        let mut lines = String::new();
        for patch in patches {
            let whole = patch.sha384.len() == 96 && patch.sha384.chars().all(|c| c.is_ascii_hexdigit());
            if !whole {
                return None;
            }
            lines.push_str(&patch.sha384.to_ascii_lowercase());
            lines.push('\n');
        }
        crate::replicate::sha384(|out| std::io::Write::write_all(out, lines.as_bytes()).map_err(|e| e.to_string())).ok()
    }

    /// For the list of tools.
    pub fn mark(&self) -> &'static str {
        match self {
            Provenance::NotRecorded => "not recorded",
            Provenance::Original => "original",
            Provenance::Patched(_) => "patched",
            Provenance::Unreadable => "record unreadable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub version: String,
    pub target: String,
    pub bytes: u64,
    pub provenance: Provenance,
    /// The variables it reads (the column `env`). A run with a secret store attached gets
    /// those of them that the store has.
    pub variables: Vec<String>,
}

impl Tool {
    /// What to say about the tool before anyone uses it: a line for each patch.
    pub fn warnings(&self) -> Vec<String> {
        let tool = format!("{} {}", self.name, self.version);
        match &self.provenance {
            Provenance::Patched(patches) => {
                // the engine has a patch for each fault of it: those without a word of their own are counted
                let told = patches.iter().filter(|patch| !patch.why.is_empty()).take(MOST_PATCHES);
                let mut lines: Vec<String> = told.map(|patch| format!("warning: {tool} is patched ({}): {}", patch.file, patch.why)).collect();
                let more = patches.len() - lines.len();
                if more > 0 {
                    let (more, plural) = (if lines.is_empty() { more.to_string() } else { format!("{more} more") }, if more == 1 { "patch" } else { "patches" });
                    lines.push(format!("warning: {tool} has {more} {plural}"));
                }
                lines
            }
            Provenance::Unreadable => vec![format!(
                "warning: the record of {tool} cannot be read: it may be patched"
            )],
            Provenance::NotRecorded | Provenance::Original => Vec::new(),
        }
    }
}

/// More variables than this for one tool are not taken.
const MOST_VARIABLES: usize = 32;

pub(crate) fn is_variable(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The column `env`: a JSON list of variable names. What is not recorded, or is not a
/// name, gives nothing.
pub(crate) fn variables(record: &Value) -> Vec<String> {
    let list = match record {
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        other => other.clone(),
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| is_variable(name))
        .take(MOST_VARIABLES)
        .map(str::to_string)
        .collect()
}

/// A tool from what a store says about it.
pub fn tool_of(row: &Value) -> Tool {
    Tool {
        name: text(row, "name"),
        version: text(row, "version"),
        target: text(row, "target"),
        bytes: row["size"].as_u64().unwrap_or(0),
        provenance: Provenance::parse(row["provenance"].as_str()),
        variables: variables(&row["env"]),
    }
}

/// The tools of the store, by name.
pub fn list(source: &Database, transport: &dyn Transport) -> Result<Vec<Tool>, String> {
    // a store filled before tools had a record, or variables, has no such column
    let columns = source.query(transport, "SELECT name FROM pragma_table_info('tools')")?;
    if columns.is_empty() {
        return Err("the tool store has no table of tools".to_string());
    }
    let column = |name: &'static str| {
        if columns.iter().any(|c| c == name) {
            name
        } else {
            "NULL"
        }
    };
    let sql = format!(
        "SELECT json_object('name', name, 'version', version, 'target', target, \
         'size', size, 'provenance', {}, 'env', {}) FROM tools ORDER BY name, version, target",
        column("provenance"),
        column("env")
    );
    let rows = source.query(transport, &sql)?;
    Ok(rows
        .iter()
        .filter_map(|row| serde_json::from_str::<Value>(row).ok())
        .map(|row| tool_of(&row))
        .collect())
}

/// A line for each tool, and under a patched one a line for each patch.
pub fn table(tools: &[Tool]) -> Vec<String> {
    let mut lines = Vec::new();
    for tool in tools {
        lines.push(format!(
            "{:<20}  {:<10}  {:<14}  {:>11}  {}",
            tool.name,
            tool.version,
            tool.target,
            crate::textfmt::size(tool.bytes),
            tool.provenance.mark()
        ));
        lines.extend(tool.warnings().into_iter().map(|w| format!("    {w}")));
    }
    lines
}

/// `ls`: the tools of the user's own store, or else of the local cache.
fn show() -> Result<(), String> {
    let setup = replicate::Setup::from_env()?;
    let store = match setup.own {
        Some(own) => own,
        None if setup.cache.is_file() => Location::Database(Database::File(setup.cache)),
        None => {
            crate::say("no tools yet: they are copied here when they are first needed");
            return Ok(());
        }
    };
    let tools = replicate::tools_of(&store, &Bundled, setup.scratch.join("own"))?;
    if tools.is_empty() {
        crate::say("the tool store is empty");
    }
    for line in table(&tools) {
        crate::say(&line);
    }
    Ok(())
}

/// The line that names the help of `azci tool`; the verbs are listed there.
const USAGE: &str = "usage: azci tool VERB (`azci tool --help` lists the verbs)";

/// `azci tool ...`
pub fn command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("ls") if args.len() == 1 => show(),
        Some("replicate") => replicate::command(&args[1..]),
        Some("fetch") => replicate::fetch(&args[1..]),
        Some("pack") => crate::pack::command(&args[1..]),
        Some("artifact") => replicate::artifact_command(&args[1..]),
        Some("list-text") => replicate::list_text_command(&args[1..]),
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "tools_test.rs"]
mod tests;
