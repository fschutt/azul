//! The signed list of the tools and the compiled modules of the tool store.
//!
//! The release key signs one text (the same signer and domain as the pool list, `azlin-install-manifest v1`, suite 3). Its first
//! line is the label `azlin-tools-list 1`, which is part of the signed bytes: a node checks the label first, so
//! an install manifest or a pool list is read as the kind it is.
//!
//! ```text
//! azlin-tools-list 1
//! namespace azlin-tools
//! serial 7
//! issued 1781234567
//! tool NAME VERSION TARGET DIGEST ENV
//! module MODULE ENGINE PATCHSET COMPILER SETTINGS TARGET CPU ARTIFACT_DIGEST
//! ```
//!
//! ENV is the list of the variables a tool reads, separated by commas, and `-` for an empty set. An empty field is written `-`.
//! A tool of the master is taken when a `tool` line names its name, version, target and digest, and the variables of the line are
//! the ones a job hands to it. A compiled module of the master is placed in the cache of Wasmer when a `module` line names the
//! key of its row and the digest of the artifact; every other module is compiled here.
//!
//! A node keeps the list beside its tool database (`tools-list`, `tools-list.sig`, `tools-list.serial`, `tools-list.checked`) and
//! asks the master for a newer one when the last look is [`POLL_S`] seconds old. The serial only goes up: a list with a lower serial
//! than the highest seen is refused, an equal one is accepted. A list that was issued longer ago than `[tools] list_days` of
//! `ci.toml` (30 by default) keeps its tool lines and gives its modules up; the modules are compiled here until a newer list arrives.
//! The pins of `tools.json` for bash, coreutils and Wasmer stay in the binary and hold on their own.
//!
//! A tool that is withdrawn loses its line. A node judges a tool at every use, the ones it has cached as well, so the tool stops running
//! when the newer list is there. The list may say why: a line `tool NAME VERSION withdrawn/TARGET/REASON DIGEST -`, with the words of
//! the reason joined by dashes. It has the form of a tool for a machine that does not exist, because a reader from before refuses a list
//! with a kind of line it does not know. A tool that another machine hands over is judged by the list of the machine that runs it.
//!
//! A machine that reached no fresh list for [`WARN_DAYS`] days says so at each run; how old a list may be is the choice of the user.
//!
//! A tool of the store is taken only when a signed list that verified here names it (`[tools] require_list` of `ci.toml`, on by
//! default). The refusal names the setting and the reason: the list is absent, another key signed it, or it was issued more than
//! `tool_days` ago. With `require_list = false` a machine whose list did not verify takes the rows of the store on their own digests,
//! and a row of the store hands its tool an empty list of variables: only a line of a verified list says which variables a tool reads.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::sig::VerifyKeys;

use crate::{
    cache_trust,
    release_files,
    replicate::{field, Row},
    tools,
};

/// The first line of the text: the label and the version of the format.
pub const FIRST_LINE: &str = "azlin-tools-list 1";
/// The name of the rows that hold the list in the store: (`azlin-tools-list`, serial, `list` or `list.sig`).
pub const LIST_NAME: &str = "azlin-tools-list";
/// The namespace line of the text.
const NAMESPACE: &str = "azlin-tools";
/// The largest list read, in bytes.
pub const MOST_LIST_BYTES: usize = 1 << 20;
/// The most `tool` lines of a list.
pub const MOST_TOOLS: usize = 4096;
/// The most `module` lines of a list.
pub const MOST_MODULES: usize = 16384;
/// The most variables of one `tool` line.
const MOST_VARIABLES: usize = 32;
/// The longest field of a line.
const MOST_FIELD: usize = 200;
/// How long a node keeps its look at the master, in seconds: it asks again after this long.
pub const POLL_S: u64 = 900;
/// After how many days without a fresh look at the list of the store a run says so.
pub const WARN_DAYS: u64 = 7;
/// What the target of the line of a withdrawn tool begins with.
pub const WITHDRAWN: &str = "withdrawn/";
/// How many days a list is used for modules by default.
pub const LIST_DAYS: u64 = 30;
/// The most days a setting may name.
pub const MOST_LIST_DAYS: u64 = 365;
const DAY_S: u64 = 86_400;

/// A `tool` line.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ToolLine {
    pub name: String,
    pub version: String,
    pub target: String,
    pub digest: String,
    pub variables: Vec<String>,
}

/// A `module` line: the key of a row of the table `artifacts`, and the digest of its artifact.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModuleLine {
    pub module: String,
    pub engine: String,
    pub patch_set: String,
    pub compiler: String,
    pub settings: String,
    pub target: String,
    pub cpu: String,
    pub artifact: String,
}

/// What a list says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub serial: u64,
    pub issued_s: u64,
    pub tools: Vec<ToolLine>,
    pub modules: Vec<ModuleLine>,
}

fn token_ok(token: &str) -> bool {
    !token.is_empty() && token.len() <= MOST_FIELD && token.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:+=/;,-".contains(&b))
}

/// A field as the line writes it: `-` for an empty one.
fn written(value: &str) -> Result<&str, String> {
    match value {
        "" => Ok("-"),
        "-" => Err("a field that is a single - reads as an empty one".to_string()),
        other if token_ok(other) => Ok(other),
        other => Err(format!("{:?} has a character outside what a line of the list carries", other.chars().take(60).collect::<String>())),
    }
}

fn read(value: &str) -> String {
    if value == "-" {
        String::new()
    } else {
        value.to_string()
    }
}

impl List {
    /// The text of the list, unsigned: the lines in order, each once.
    pub fn text(&self) -> Result<String, String> {
        let mut out = format!("{FIRST_LINE}\nnamespace {NAMESPACE}\nserial {}\nissued {}\n", self.serial, self.issued_s);
        let mut tools: BTreeSet<String> = BTreeSet::new();
        for t in &self.tools {
            let variables = t.variables.join(",");
            let line = [written(&t.name)?, written(&t.version)?, written(&t.target)?, written(&t.digest)?, written(&variables)?].join(" ");
            if !tools.insert(line.clone()) {
                return Err(format!("the tool line `{line}` stands twice"));
            }
        }
        let mut modules: BTreeSet<String> = BTreeSet::new();
        for m in &self.modules {
            let fields = [&m.module, &m.engine, &m.patch_set, &m.compiler, &m.settings, &m.target, &m.cpu, &m.artifact];
            let mut words = Vec::new();
            for value in fields {
                words.push(written(value)?);
            }
            let line = words.join(" ");
            if !modules.insert(line.clone()) {
                return Err(format!("the module line `{line}` stands twice"));
            }
        }
        for line in &tools {
            out.push_str(&format!("tool {line}\n"));
        }
        for line in &modules {
            out.push_str(&format!("module {line}\n"));
        }
        if out.len() > MOST_LIST_BYTES {
            return Err(format!("the list is {} bytes (at most {MOST_LIST_BYTES})", out.len()));
        }
        Ok(out)
    }

    /// Why the file with this digest was withdrawn, when a line of the list says so.
    fn withdrawn(&self, digest: &str) -> Option<String> {
        let line = self.tools.iter().find(|t| t.digest == digest && t.target.starts_with(WITHDRAWN))?;
        let reason = line.target.rsplit('/').next().unwrap_or("").replace('-', " ");
        Some(format!("withdrawn by the signed list (serial {}): {reason}", self.serial))
    }

    fn tool_line(&self, name: &str, version: &str, target: &str) -> Option<&ToolLine> {
        self.tools.iter().find(|t| t.name == name && t.version == version && t.target == target)
    }
}

/// A row that holds a signed text of its own: the manifest and its signature of a program (`<program>-install`), the tools list and its
/// signature. The text carries its own signature, so the list leaves the row out and the guard leaves it to that signature.
pub fn is_signed_text(row: &Row) -> bool {
    let (name, target) = (field(row, "name"), field(row, "target"));
    (name.ends_with("-install") && matches!(target, "manifest" | "manifest.sig")) || (name == LIST_NAME && matches!(target, "list" | "list.sig"))
}

/// The list of what a store holds: a `tool` line for each row of `tools` and a `module` line for each row of `artifacts`. A row that a line
/// fails to carry is an error that names it.
///
/// Two kinds of rows are covered by another signature and get no line: a signed text such as `azci-install manifest`, and the files in
/// `released`, for example the programs of azci 2026122801, which their signed manifest names (`release_files::signed_by_their_release`).
pub fn build(tool_rows: &[Row], artifact_rows: &[Row], released: &BTreeSet<release_files::Key>, serial: u64, issued_s: u64) -> Result<List, String> {
    if serial == 0 {
        return Err("the serial of a tools list starts at 1".to_string());
    }
    let mut list = List { serial, issued_s, tools: Vec::new(), modules: Vec::new() };
    let null = serde_json::Value::Null;
    for row in tool_rows.iter().filter(|row| !is_signed_text(row) && !released.contains(&release_files::key(row))) {
        let line = ToolLine {
            name: field(row, "name").to_string(),
            version: field(row, "version").to_string(),
            target: field(row, "target").to_string(),
            digest: field(row, "digest").to_string(),
            variables: tools::variables(row.get("env").unwrap_or(&null)),
        };
        let label = format!("tool {} {} ({})", line.name, line.version, line.target);
        for value in [&line.name, &line.version, &line.target, &line.digest] {
            written(value).map_err(|why| format!("{label}: {why}"))?;
        }
        if line.name.is_empty() || line.version.is_empty() || line.digest.is_empty() {
            return Err(format!("{label}: the name, the version and the digest each hold a word"));
        }
        list.tools.push(line);
    }
    for row in artifact_rows {
        let line = ModuleLine {
            module: field(row, "module").to_string(),
            engine: field(row, "engine").to_string(),
            patch_set: field(row, "patch_set").to_string(),
            compiler: field(row, "compiler").to_string(),
            settings: field(row, "settings").to_string(),
            target: field(row, "target").to_string(),
            cpu: field(row, "cpu").to_string(),
            artifact: field(row, "digest").to_string(),
        };
        let label = format!("module {} ({}, {})", line.module, line.target, line.cpu);
        for value in [&line.module, &line.engine, &line.patch_set, &line.compiler, &line.settings, &line.target, &line.cpu, &line.artifact] {
            written(value).map_err(|why| format!("{label}: {why}"))?;
        }
        if line.module.is_empty() || line.artifact.is_empty() {
            return Err(format!("{label}: the module and the artifact digest each hold a word"));
        }
        list.modules.push(line);
    }
    list.tools.sort();
    list.modules.sort();
    list.text()?;
    Ok(list)
}

fn line_of<'a>(lines: &mut std::str::Lines<'a>, word: &str) -> Result<&'a str, String> {
    let line = lines.next().ok_or_else(|| format!("the tools list stops where the line `{word}` belongs"))?;
    line.strip_prefix(word)
        .and_then(|rest| rest.strip_prefix(' '))
        .ok_or_else(|| format!("the tools list has `{}` where the line `{word}` belongs", line.chars().take(60).collect::<String>()))
}

fn number(text: &str, word: &str) -> Result<u64, String> {
    text.parse::<u64>().map_err(|_| format!("the tools list has `{text}` for {word}, which is a word where a number belongs"))
}

/// Reads the text of a list (the signature is checked by [`verify`]). A serial under `least_serial` is refused. The first line is
/// checked first, so another kind of text is named as such.
pub fn parse(bytes: &[u8], least_serial: u64) -> Result<List, String> {
    if bytes.len() > MOST_LIST_BYTES {
        return Err(format!("the tools list is {} bytes (at most {MOST_LIST_BYTES})", bytes.len()));
    }
    let text = std::str::from_utf8(bytes).ok().filter(|t| t.is_ascii()).ok_or("the tools list holds a byte outside plain ASCII text")?;
    let first = text.lines().next().unwrap_or("");
    if first != FIRST_LINE {
        return Err(format!("the first line of the tools list is `{}`, and `{FIRST_LINE}` belongs there", first.chars().take(60).collect::<String>()));
    }
    if !text.ends_with('\n') {
        return Err("the last line of the tools list is cut: a line end belongs after it".to_string());
    }
    let mut lines = text.lines();
    lines.next();
    if line_of(&mut lines, "namespace")? != NAMESPACE {
        return Err(format!("the tools list is for another namespace than {NAMESPACE}"));
    }
    let serial = number(line_of(&mut lines, "serial")?, "serial")?;
    let issued_s = number(line_of(&mut lines, "issued")?, "issued")?;
    if serial < least_serial {
        return Err(format!("the tools list has serial {serial}, a lower one than the {least_serial} seen"));
    }
    let mut list = List { serial, issued_s, tools: Vec::new(), modules: Vec::new() };
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for line in lines {
        if !seen.insert(line) {
            return Err(format!("the tools list has the line `{}` twice", line.chars().take(60).collect::<String>()));
        }
        let mut words = line.split(' ');
        let kind = words.next().unwrap_or("");
        let fields: Vec<&str> = words.collect();
        if fields.iter().any(|f| !token_ok(f)) {
            return Err(format!("the tools list has a line with an empty or odd field: `{}`", line.chars().take(60).collect::<String>()));
        }
        match (kind, fields.as_slice()) {
            ("tool", &[name, version, target, digest, variables]) => {
                if list.tools.len() >= MOST_TOOLS {
                    return Err(format!("the tools list has more than {MOST_TOOLS} tool lines"));
                }
                let variables: Vec<String> = if variables == "-" { Vec::new() } else { variables.split(',').map(str::to_string).collect() };
                if variables.len() > MOST_VARIABLES || variables.iter().any(|v| !tools::is_variable(v)) {
                    return Err(format!("the tool line of {name} names variables outside the form of a variable name"));
                }
                list.tools.push(ToolLine { name: name.to_string(), version: version.to_string(), target: read(target), digest: digest.to_string(), variables });
            }
            ("module", &[module, engine, patch_set, compiler, settings, target, cpu, artifact]) => {
                if list.modules.len() >= MOST_MODULES {
                    return Err(format!("the tools list has more than {MOST_MODULES} module lines"));
                }
                list.modules.push(ModuleLine {
                    module: module.to_string(),
                    engine: read(engine),
                    patch_set: read(patch_set),
                    compiler: read(compiler),
                    settings: read(settings),
                    target: read(target),
                    cpu: read(cpu),
                    artifact: artifact.to_string(),
                });
            }
            _ => return Err(format!("the tools list has the line `{}` where a tool or module line belongs", line.chars().take(60).collect::<String>())),
        }
    }
    Ok(list)
}

/// Checks the list against the release key and then reads it: the label first, then the signature, then the lines. Fields are read
/// from a verified text only.
pub fn verify(text: &[u8], signature: &[u8], release: &VerifyKeys, least_serial: u64) -> Result<List, String> {
    let first = text.split(|b| *b == b'\n').next().unwrap_or(&[]);
    if first != FIRST_LINE.as_bytes() {
        let shown: String = String::from_utf8_lossy(first).chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(60).collect();
        return Err(format!("the first line of the tools list is `{shown}`, and `{FIRST_LINE}` belongs there"));
    }
    cache_trust::verify_release_text("tools list", text, signature, release, MOST_LIST_BYTES)?;
    parse(text, least_serial)
}

/// The files of a node that hold the list, beside its tool database `cache`.
pub struct Kept {
    pub list: PathBuf,
    pub signature: PathBuf,
    /// The highest serial of a list that verified here.
    pub serial: PathBuf,
    /// The second of the last look at the master.
    pub checked: PathBuf,
    /// The second of the last look that brought a list that verified.
    pub fresh: PathBuf,
}

impl Kept {
    pub fn beside(cache: &Path) -> Kept {
        Kept {
            list: cache.with_file_name("tools-list"),
            signature: cache.with_file_name("tools-list.sig"),
            serial: cache.with_file_name("tools-list.serial"),
            checked: cache.with_file_name("tools-list.checked"),
            fresh: cache.with_file_name("tools-list.fresh"),
        }
    }

    fn seen(&self) -> u64 {
        read_number(&self.serial).unwrap_or(0)
    }
}

fn read_number(file: &Path) -> Option<u64> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

/// What a node knows of the list.
#[derive(Debug)]
enum State {
    /// Tools and modules pass whole (a store of the user's own, a test).
    Off,
    /// A list that verified. `stale` is said when its modules wait for a newer list, `tools_stale` when its tool lines are too old
    /// for a machine that requires a list.
    Verified { list: Box<List>, stale: Option<String>, tools_stale: Option<String> },
    /// The reason that a list is unverified here.
    Unverified(String),
}

/// How strictly a node reads the signed list: the `[tools]` table of `ci.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// Days after its issue that the modules of a list are used.
    pub list_days: u64,
    /// Days after its issue that the tool lines of a list are used when `require` is set; an empty value lets a list of any age stand.
    pub tool_days: Option<u64>,
    /// A tool of the store is taken only when a signed list that is in date names it.
    pub require: bool,
}

impl Rules {
    /// The rules of a node that sets the days of the modules only: a tool of the store needs a signed list.
    pub fn with_days(list_days: u64) -> Rules {
        Rules { list_days, tool_days: None, require: true }
    }

    /// The rules of the settings of a node.
    pub fn of(chosen: &crate::mesh::settings::Settings) -> Rules {
        Rules { list_days: chosen.tools_list_days.unwrap_or(LIST_DAYS), tool_days: chosen.tools_tool_days, require: chosen.tools_require_list != Some(false) }
    }
}

/// The judge of the rows of the master: [`Guard::tool`] and [`Guard::module`] answer with the reason when a row is refused.
#[derive(Debug)]
pub struct Guard {
    state: State,
    /// `[tools] require_list`: a tool is taken only on a list that verified and is in date.
    require: bool,
}

impl Guard {
    /// A guard that lets every row pass.
    pub fn off() -> Guard {
        Guard { state: State::Off, require: false }
    }

    /// The guard of the list kept beside `cache`. `release` is the key that signed it; `list_days` is how long the modules of a list
    /// are used.
    pub fn kept(cache: &Path, release: Result<VerifyKeys, String>, now_s: u64, list_days: u64) -> Guard {
        Guard::kept_by(cache, release, now_s, Rules::with_days(list_days))
    }

    /// [`Guard::kept`] with the rules of the node.
    pub fn kept_by(cache: &Path, release: Result<VerifyKeys, String>, now_s: u64, rules: Rules) -> Guard {
        let require = rules.require;
        let kept = Kept::beside(cache);
        let (Ok(text), Ok(signature)) = (fs::read(&kept.list), fs::read(&kept.signature)) else {
            // without the key the store is never asked for a list, so none is ever here
            let why = match &release {
                Ok(_) => "the signed list of the tool store is absent from this machine".to_string(),
                Err(why) => format!("this AzCI cannot check the signed list of the tool store ({why}; the AzCI of a release has the key)"),
            };
            return Guard { state: State::Unverified(why), require };
        };
        let verified = release.and_then(|key| verify(&text, &signature, &key, kept.seen()));
        match verified {
            Err(why) => Guard { state: State::Unverified(format!("the kept list is refused: {why}")), require },
            Ok(list) => {
                let age_days = now_s.saturating_sub(list.issued_s) / DAY_S;
                let list_days = rules.list_days;
                let stale = (age_days > list_days)
                    .then(|| format!("the signed list (serial {}) was issued {age_days} days ago, and a list of {list_days} days is used for modules", list.serial));
                let tools_stale = rules
                    .tool_days
                    .filter(|tool_days| age_days > *tool_days)
                    .map(|tool_days| format!("the signed list (serial {}) was issued {age_days} days ago, and a list of {tool_days} days is used for tools", list.serial));
                Guard { state: State::Verified { list: Box::new(list), stale, tools_stale }, require }
            }
        }
    }

    /// The guard of this node: the kept list, the release key of this build and the days of the setting.
    pub fn of_node(cache: &Path, list_days: u64) -> Guard {
        Guard::of_node_by(cache, Rules::with_days(list_days))
    }

    /// The guard of this node with the rules of its settings.
    pub fn of_node_by(cache: &Path, rules: Rules) -> Guard {
        Guard::kept_by(cache, cache_trust::release_key(), crate::clock::now_s(), rules)
    }

    /// The list, when one verified.
    #[cfg(test)]
    pub fn list(&self) -> Option<&List> {
        match &self.state {
            State::Verified { list, .. } => Some(&**list),
            _ => None,
        }
    }

    /// The reason the modules of the master are compiled here, or `None` when the list allows modules.
    pub fn modules_off(&self) -> Option<String> {
        match &self.state {
            State::Off => None,
            State::Unverified(why) => Some(why.clone()),
            State::Verified { stale, .. } => stale.clone(),
        }
    }

    /// Whether a row of `tools` may be taken. Until a list verifies, the pins of the binary are the floor and every row passes; on a
    /// machine that requires a list (`[tools] require_list`), a row of the store passes only with a list that verified and is in date.
    pub fn tool(&self, row: &Row) -> Result<(), String> {
        if is_signed_text(row) {
            return Ok(());
        }
        let (name, version, target, digest) = (field(row, "name"), field(row, "version"), field(row, "target"), field(row, "digest"));
        let list = match &self.state {
            State::Off => return Ok(()),
            State::Unverified(why) if self.require => {
                return Err(format!("{name} {version} ({target}): [tools] require_list is on and {why}: refused before the download; require_list = false in ci.toml takes the rows on their own digests and gives them an empty list of variables"));
            }
            State::Unverified(_) => return Ok(()),
            State::Verified { tools_stale: Some(why), .. } if self.require => {
                return Err(format!("{name} {version} ({target}): [tools] require_list is on and {why}: refused before the download; require_list = false in ci.toml takes the rows on their own digests and gives them an empty list of variables"));
            }
            State::Verified { list, .. } => list,
        };
        if let Some(why) = list.withdrawn(digest) {
            return Err(format!("{name} {version} ({target}): {why}"));
        }
        match list.tool_line(name, version, target) {
            Some(line) if line.digest == digest => Ok(()),
            Some(_) => Err(format!(
                "{name} {version} ({target}): the store row {} differs from the signed list (serial {}): refused before the download",
                short(digest),
                list.serial
            )),
            None => Err(format!("{name} {version} ({target}): the signed list (serial {}) lacks this tool: refused before the download", list.serial)),
        }
    }

    /// Whether a tool that another machine hands over with a job may run here: the list of this machine names its file. The word of the
    /// sender counts for nothing. A machine with `require_list = false`, or with a store of its own, takes it on its digest.
    pub fn handed(&self, name: &str, digest: &str) -> Result<(), String> {
        if !self.require {
            return Ok(());
        }
        let refused = |why: &str| Err(format!("{name} ({}): {why}: this machine does not run it", short(digest)));
        match &self.state {
            State::Off => Ok(()),
            State::Unverified(why) | State::Verified { tools_stale: Some(why), .. } => refused(&format!("[tools] require_list is on and {why}")),
            State::Verified { list, .. } => match list.withdrawn(digest) {
                Some(why) => refused(&why),
                None if list.tools.iter().any(|line| line.digest == digest) => Ok(()),
                None => refused(&format!("the signed list (serial {}) lacks this tool", list.serial)),
            },
        }
    }

    /// The versions of a tool for `target` that a verified list names, the highest first. None without a list, or with one that is too old
    /// for a machine that requires it.
    pub fn versions(&self, name: &str, target: &str) -> Vec<String> {
        let State::Verified { list, tools_stale, .. } = &self.state else { return Vec::new() };
        if self.require && tools_stale.is_some() {
            return Vec::new();
        }
        let mut found: Vec<String> =
            list.tools.iter().filter(|line| line.name == name && line.target == target && list.withdrawn(&line.digest).is_none()).map(|line| line.version.clone()).collect();
        found.sort_by_key(|version| std::cmp::Reverse(crate::replicate::order(version)));
        found
    }

    /// Why a file was withdrawn, when the verified list says so. A list of any age counts: a withdrawal is never taken back.
    pub fn withdrawn(&self, digest: &str) -> Option<String> {
        match &self.state {
            State::Verified { list, .. } => list.withdrawn(digest),
            _ => None,
        }
    }

    /// Why the list that this machine keeps refuses a row; nothing without a list that verified. For a report on what can run.
    pub fn refusal(&self, row: &Row) -> Option<String> {
        matches!(self.state, State::Verified { .. }).then(|| self.tool(row).err()).flatten()
    }

    /// The variables a tool of the list reads (the row of the store says them too, and the list is the one that counts).
    pub fn variables(&self, row: &Row) -> Option<Vec<String>> {
        let State::Verified { list, .. } = &self.state else { return None };
        list.tool_line(field(row, "name"), field(row, "version"), field(row, "target")).map(|line| line.variables.clone())
    }

    /// Whether the variables of a store row are held back: only a guard that judges rows (not the guard of a store of the user's own)
    /// does, and only a line of a verified list says which variables a tool reads.
    pub fn holds_back_row_variables(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    /// Whether the list names no compiled module for the file `digest`, whatever the engine and the machine: no row of the store can pass
    /// [`Guard::module`] then, and nobody has to be asked for one. A package can hold a hundred programs.
    pub fn names_no_module_of(&self, digest: &str) -> bool {
        match &self.state {
            State::Off | State::Unverified(_) => false,
            State::Verified { list, .. } => !list.modules.iter().any(|m| m.module == digest),
        }
    }

    /// Whether a row of `artifacts` may be placed: a line of the list names its key and its digest.
    pub fn module(&self, row: &Row) -> Result<(), String> {
        let list = match &self.state {
            State::Off => return Ok(()),
            State::Unverified(why) => return Err(why.clone()),
            State::Verified { stale: Some(why), .. } => return Err(why.clone()),
            State::Verified { list, .. } => list,
        };
        let key = |m: &ModuleLine| {
            m.module == field(row, "module")
                && m.engine == field(row, "engine")
                && m.patch_set == field(row, "patch_set")
                && m.compiler == field(row, "compiler")
                && m.settings == field(row, "settings")
                && m.target == field(row, "target")
                && m.cpu == field(row, "cpu")
        };
        let digest = field(row, "digest");
        let mut same_key = false;
        for line in list.modules.iter().filter(|m| key(m)) {
            same_key = true;
            if line.artifact == digest {
                return Ok(());
            }
        }
        if same_key {
            Err(format!("the store row {} is absent from the signed list (serial {})", short(digest), list.serial))
        } else {
            Err(format!(
                "the signed list (serial {}) lacks a compiled module for {}, cpu {}",
                list.serial,
                field(row, "target"),
                field(row, "cpu")
            ))
        }
    }
}

/// The first digits of a digest, for a line.
fn short(digest: &str) -> String {
    match digest.split_once(':') {
        Some((kind, hex)) => format!("{kind}:{}", crate::textfmt::id8(hex)),
        None => crate::textfmt::id8(digest).to_string(),
    }
}

/// Asks the master for a newer list when the last look is [`POLL_S`] seconds old. `base` is the address of the store (`.../v1`) and
/// `fetch` reads one address. A list that verifies replaces the kept one (the signature first, then the text, each whole), the
/// serial file follows. The line to say is returned for a list that was refused; a master that fails to answer or answers 404
/// leaves the kept files as they are. A machine that keeps no list asks at every run until it has one, and says what went wrong:
/// it can take no tool before.
pub fn refresh(cache: &Path, base: &str, fetch: &dyn Fn(&str) -> Result<Vec<u8>, String>, release: &VerifyKeys, now_s: u64) -> Option<String> {
    let kept = Kept::beside(cache);
    let has_one = kept.list.is_file() && kept.signature.is_file();
    if has_one && read_number(&kept.checked).is_some_and(|at| now_s < at.saturating_add(POLL_S)) {
        return None;
    }
    let _ = crate::fsio::write_private(&kept.checked, now_s.to_string().as_bytes());
    let sent = fetch(&format!("{base}/tools-list")).and_then(|text| Ok((text, fetch(&format!("{base}/tools-list.sig"))?)));
    let (text, signature) = match sent {
        Ok(sent) => sent,
        Err(_) if has_one => return None,
        Err(why) => return Some(format!("the signed list of the tools did not arrive from {base}: {why}")),
    };
    let seen = kept.seen();
    match verify(&text, &signature, release, seen) {
        Err(why) => Some(format!("the tools list that the store sent is refused: {why}")),
        Ok(list) => {
            if crate::fsio::write_private(&kept.signature, &signature).and_then(|()| crate::fsio::write_private(&kept.list, &text)).is_err() {
                return Some(format!("the tools list (serial {}) could not be kept beside {}", list.serial, cache.display()));
            }
            let _ = crate::fsio::write_private(&kept.fresh, now_s.to_string().as_bytes());
            if list.serial > seen {
                let _ = crate::fsio::write_private(&kept.serial, list.serial.to_string().as_bytes());
            }
            None
        }
    }
}

/// The warning of a machine that has had no fresh look at the list for more than [`WARN_DAYS`] days: a tool that was withdrawn since then
/// still runs here. A list from before the look was written down counts from its issue.
pub fn old_look(cache: &Path, now_s: u64) -> Option<String> {
    let kept = Kept::beside(cache);
    let since = read_number(&kept.fresh).or_else(|| {
        let text = fs::read(&kept.list).ok()?;
        parse(&text, 0).ok().map(|list| list.issued_s)
    })?;
    let days = now_s.saturating_sub(since) / DAY_S;
    (days >= WARN_DAYS).then(|| format!("the signed list of the tools was last fetched {days} days ago: a tool that was withdrawn since then still runs here. Connect to the internet; [tools] tool_days in ci.toml sets a limit"))
}

/// A list signed by `release` and kept beside `cache`, as a node holds it after a refresh. For tests of other modules.
#[cfg(test)]
pub fn keep_signed(cache: &Path, release: &cache_trust::Signing, list: &List) -> Result<(), String> {
    let text = list.text()?;
    let signature = cache_trust::seal_pool_list(release.signing_keys(), text.as_bytes())?;
    let kept = Kept::beside(cache);
    crate::fsio::write_private(&kept.signature, &signature)?;
    crate::fsio::write_private(&kept.list, text.as_bytes())?;
    crate::fsio::write_private(&kept.serial, list.serial.to_string().as_bytes())
}

#[cfg(test)]
#[path = "tools_list_test.rs"]
mod tests;
