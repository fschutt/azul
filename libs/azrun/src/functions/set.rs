//! The server functions of one version of a site, as the proxy announces them: which functions there are, what each may use, and what the
//! program in the sandbox needs to load them. The proxy has read them from the signed file; every name and number is looked at again here,
//! because this is where text from outside the program becomes a path and a limit.

use std::path::{Component, Path, PathBuf};

use azlin_sdt::sitemeta_web::DATABASE_NAMES;
use serde_json::{json, Map, Value};

use crate::plan::{expand, host_ok, plain_absolute, RelayLink};

/// The most functions of a version.
pub const MOST_FUNCTIONS: usize = 256;
/// The most hosts one function may reach.
pub const MOST_REACH: usize = 32;
/// The port at which the program in a sandbox finds the database of the site; the address is 127.0.0.1, as it is for an app.
pub const DATABASE_PORT: u16 = 3306;
/// The file of the version that loads the code of its functions; the packager writes it. The folder belongs to the proxy, which gives nothing
/// of it out.
pub static BOOT_FILE: &str = "_azl/server/azl-boot.php";
/// The folder of the version that belongs to the proxy: nobody can download a file of it.
static OWN_FOLDER: &str = "_azl/server/";

/// What a function runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Code {
    /// A method of a class of the site's PHP.
    Method { class: String, method: String },
    /// A function of the site's PHP.
    Function(String),
    /// A function of the program that the site brings.
    Module(String),
}

/// The program that has the functions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runtime {
    /// A program of the tools folder, which only the owner of the server fills. One host serves all sites that use it.
    FromTools {
        /// The package by its digest, and the program in it.
        sha256: String,
        program: String,
        /// The words of a program that speaks the frames itself; empty for PHP, which `azl-fn.php` starts.
        command: Vec<String>,
    },
    /// The program that the site brings: a stranger wrote it, so this version has a host for itself.
    OfTheSite {
        /// The file, as a path in the tree.
        module: String,
        /// What the site calls the file (`server/pay.wasm`), for the log.
        called: String,
    },
}

/// One function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub code: Code,
    /// A webhook: it gets the raw body and the headers it named.
    pub hook: bool,
    /// The hosts it may connect to, by name and port.
    pub reach: Vec<(String, u16)>,
    pub time_ms: u64,
    pub memory_bytes: u64,
    pub output_bytes: usize,
    /// The variables of this function, for one of the site's own program. The values may name secrets (`${secret:NAME}`), and only the sandbox that
    /// gets a call of this function sees them. The functions of PHP have the ones of [`FunctionSet::env`].
    pub env: Vec<(String, String)>,
}

/// The functions of a version.
#[derive(Clone, PartialEq, Eq)]
pub struct FunctionSet {
    pub site: String,
    pub version: u64,
    /// The files of the version. A sandbox reads them and cannot change them.
    pub tree: PathBuf,
    /// The folder at which the program finds them (`/app`).
    pub guest: String,
    pub runtime: Runtime,
    /// The variables of all functions, for PHP.
    pub env: Vec<(String, String)>,
    /// The secrets that a value of [`FunctionSet::env`] or of [`Function::env`] may name.
    pub secrets: Vec<(String, String)>,
    pub relay: Option<RelayLink>,
    /// The socket of the proxy through which a function reaches the hosts of its list.
    pub reach_socket: Option<PathBuf>,
    pub functions: Vec<Function>,
    /// The version that visitors get now. Another one is there for the pages that are still open.
    pub live: bool,
}

impl std::fmt::Debug for FunctionSet {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("FunctionSet").field("site", &self.site).field("version", &self.version).field("functions", &self.functions.len()).field("live", &self.live).finish_non_exhaustive()
    }
}

fn digest_ok(text: &str) -> bool {
    text.strip_prefix("sha256-").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A name of a function: `checkout.begin`.
#[must_use]
pub fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_'))
}

/// A name of PHP, with its namespace: `Shop\Checkout`.
fn php_name_ok(name: &str) -> bool {
    name.len() <= 256 && name.split('\\').all(|part| part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()) && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii()))
}

fn variable_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A name that every language can give to a function: letters, digits and `_`.
fn module_name_ok(name: &str) -> bool {
    name.len() <= 64 && variable_ok(name)
}

/// The file of a program that the site brings, as a path in the tree. It lies where nobody can download it.
fn module_ok(module: &str) -> bool {
    module.len() <= 1024 && module.starts_with(OWN_FOLDER) && !module.contains(['\\', '\0']) && Path::new(module).components().all(|part| matches!(part, Component::Normal(_)))
}

/// A folder of the sandbox for the files of the site: not the root, not the ones of the runner and of the system.
fn guest_ok(guest: &str) -> bool {
    let first = guest.strip_prefix('/').and_then(|rest| rest.split('/').next()).unwrap_or("");
    guest.len() <= 200
        && guest.starts_with('/')
        && !guest.ends_with('/')
        && !["", "azl", "tmp", "dev", "proc", "sys", "etc", "usr", "bin", "lib"].contains(&first)
        && guest.split('/').skip(1).all(|part| !part.is_empty() && part != "." && part != ".." && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("the call needs \"{key}\""))
}

fn number(value: &Value, key: &str, least: u64, most: u64) -> Result<u64, String> {
    value.get(key).and_then(Value::as_u64).filter(|number| (least..=most).contains(number)).ok_or_else(|| format!("\"{key}\" is a number from {least} to {most}"))
}

fn pairs(value: &Value, key: &str, most: usize) -> Result<Vec<(String, String)>, String> {
    let Some(found) = value.get(key) else { return Ok(Vec::new()) };
    let map = found.as_object().ok_or_else(|| format!("\"{key}\" is an object of names and values"))?;
    if map.len() > most {
        return Err(format!("\"{key}\" has {} entries and the most is {most}", map.len()));
    }
    map.iter()
        .map(|(name, value)| {
            let value = value.as_str().filter(|value| value.len() <= 4096 && !value.contains('\0')).ok_or_else(|| format!("{name} of \"{key}\" is text of at most 4096 bytes without a NUL"))?;
            if variable_ok(name) { Ok((name.clone(), value.to_string())) } else { Err(format!("{name:?} of \"{key}\" is no name of a variable")) }
        })
        .collect()
}

impl Function {
    fn from_json(value: &Value) -> Result<Function, String> {
        let name = text(value, "name")?;
        if !name_ok(name) {
            return Err(format!("{name:?} is no name of a function"));
        }
        let part = |key: &str| value.get(key).and_then(Value::as_str);
        let code = match (part("class"), part("method"), part("function"), part("module_function")) {
            (Some(class), Some(method), None, None) if php_name_ok(class) && php_name_ok(method) && !method.contains('\\') => Code::Method { class: class.to_string(), method: method.to_string() },
            (None, None, Some(function), None) if php_name_ok(function) => Code::Function(function.to_string()),
            (None, None, None, Some(function)) if module_name_ok(function) => Code::Module(function.to_string()),
            _ => return Err(format!("{name} needs \"class\" and \"method\", or \"function\", or \"module_function\"")),
        };
        let mut reach = Vec::new();
        for item in value.get("reach").and_then(Value::as_array).into_iter().flatten() {
            let host = item.get(0).and_then(Value::as_str).filter(|host| host_ok(host)).ok_or_else(|| format!("{name}: an entry of \"reach\" is [host, port]"))?;
            let port = item.get(1).and_then(Value::as_u64).and_then(|port| u16::try_from(port).ok()).filter(|port| *port != 0).ok_or_else(|| format!("{name}: an entry of \"reach\" is [host, port]"))?;
            reach.push((host.to_string(), port));
        }
        if reach.len() > MOST_REACH {
            return Err(format!("{name} reaches {} hosts and the most is {MOST_REACH}", reach.len()));
        }
        Ok(Function {
            name: name.to_string(),
            code,
            hook: value.get("hook").and_then(Value::as_bool).unwrap_or(false),
            reach,
            time_ms: number(value, "time_ms", 10, 300_000)?,
            memory_bytes: number(value, "memory_bytes", 1024 * 1024, 4 << 30)?,
            output_bytes: usize::try_from(number(value, "output_bytes", 2, 8 << 20)?).unwrap_or(usize::MAX),
            env: pairs(value, "env", 128)?,
        })
    }

    fn to_json(&self) -> Value {
        let mut value = json!({
            "name": self.name, "hook": self.hook, "reach": self.reach.iter().map(|(host, port)| json!([host, port])).collect::<Vec<_>>(),
            "time_ms": self.time_ms, "memory_bytes": self.memory_bytes, "output_bytes": self.output_bytes,
        });
        if !self.env.is_empty() {
            value["env"] = Value::Object(object(&self.env));
        }
        match &self.code {
            Code::Method { class, method } => {
                value["class"] = json!(class);
                value["method"] = json!(method);
            }
            Code::Function(function) => value["function"] = json!(function),
            Code::Module(function) => value["module_function"] = json!(function),
        }
        value
    }

    /// Whether this function has a way to the database of the site. A function of PHP always does. One of the site's own program does when its
    /// variables have a name under which software finds its database: the packager and whoever approves the version see it there.
    #[must_use]
    pub fn uses_database(&self) -> bool {
        match &self.code {
            Code::Method { .. } | Code::Function(_) => true,
            Code::Module(_) => self.env.iter().any(|(name, _)| DATABASE_NAMES.contains(&name.as_str())),
        }
    }
}

fn object(list: &[(String, String)]) -> Map<String, Value> {
    list.iter().map(|(name, value)| (name.clone(), json!(value))).collect()
}

impl Runtime {
    fn from_json(value: &Value) -> Result<Runtime, String> {
        match (value.get("runtime").and_then(Value::as_str), value.get("module").and_then(Value::as_str)) {
            (Some(sha256), None) => {
                if !digest_ok(sha256) {
                    return Err("\"runtime\" is the digest of a package: sha256- and 64 hexadecimal digits".to_string());
                }
                let program = value.get("program").and_then(Value::as_str).unwrap_or("php");
                if program.is_empty() || program.len() > 64 || !program.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
                    return Err(format!("\"program\" {program:?} is no name of a program"));
                }
                let command: Vec<String> = value.get("command").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                if command.len() > 64 || command.iter().any(|word| word.len() > 4096 || word.contains('\0')) {
                    return Err("\"command\" is a list of at most 64 words".to_string());
                }
                Ok(Runtime::FromTools { sha256: sha256.to_string(), program: program.to_string(), command })
            }
            (None, Some(module)) => {
                if !module_ok(module) {
                    return Err(format!("\"module\" {module:?} is a file below {OWN_FOLDER} of the version, where nobody can download it"));
                }
                let called = text(value, "called")?;
                if called.is_empty() || called.len() > 2048 || called.chars().any(char::is_control) {
                    return Err("\"called\" is what the site calls its program".to_string());
                }
                Ok(Runtime::OfTheSite { module: module.to_string(), called: called.to_string() })
            }
            (Some(_), Some(_)) | (None, None) => Err("the call needs \"runtime\", a package of the tools folder, or \"module\", the program that the site brings".to_string()),
        }
    }

    /// Whether this program has such a function. A version has one program, so no function of another kind is ever asked of it.
    fn has(&self, code: &Code) -> bool {
        match (self, code) {
            (Runtime::FromTools { .. }, Code::Method { .. } | Code::Function(_)) | (Runtime::OfTheSite { .. }, Code::Module(_)) => true,
            (Runtime::FromTools { .. }, Code::Module(_)) | (Runtime::OfTheSite { .. }, Code::Method { .. } | Code::Function(_)) => false,
        }
    }
}

impl FunctionSet {
    /// Reads the JSON of the call `POST /v1/functions`.
    ///
    /// # Errors
    ///
    /// A sentence for the first thing that is not as it has to be.
    pub fn from_json(source: &str) -> Result<FunctionSet, String> {
        let value: Value = serde_json::from_str(source).map_err(|error| format!("the call is not JSON: {error}"))?;
        let site = text(&value, "site")?;
        if !host_ok(site) {
            return Err(format!("site {site:?} is a host name of lower-case letters, digits, - and ."));
        }
        let path = |key: &str| -> Result<PathBuf, String> {
            let path = PathBuf::from(text(&value, key)?);
            if plain_absolute(&path) && path.as_os_str().len() <= 1024 { Ok(path) } else { Err(format!("\"{key}\" is an absolute path without . and .. parts")) }
        };
        let runtime = Runtime::from_json(&value)?;
        let rows = value.get("functions").and_then(Value::as_array).ok_or("the call needs \"functions\"")?;
        if rows.is_empty() || rows.len() > MOST_FUNCTIONS {
            return Err(format!("\"functions\" has {} entries, and a version has 1 to {MOST_FUNCTIONS}", rows.len()));
        }
        let functions = rows.iter().map(Function::from_json).collect::<Result<Vec<_>, _>>()?;
        if functions.iter().enumerate().any(|(at, function)| functions[..at].iter().any(|before| before.name == function.name)) {
            return Err("two functions have the same name".to_string());
        }
        if let Some(function) = functions.iter().find(|function| !runtime.has(&function.code)) {
            return Err(format!("{} is no function of the program of this version: PHP and a program of the site are never mixed", function.name));
        }
        let set = FunctionSet {
            site: site.to_string(),
            version: value.get("version").and_then(Value::as_u64).ok_or("the call needs \"version\"")?,
            tree: path("tree")?,
            guest: match value.get("guest").and_then(Value::as_str) {
                None => super::GUEST_TREE.to_string(),
                Some(guest) if guest_ok(guest) => guest.to_string(),
                Some(guest) => return Err(format!("\"guest\" {guest:?} is a folder of the sandbox, like /app")),
            },
            runtime,
            env: pairs(&value, "env", 128)?,
            secrets: pairs(&value, "secrets", 64)?,
            relay: match value.get("relay") {
                None | Some(Value::Null) => None,
                Some(relay) => Some(RelayLink::from_json(relay)?),
            },
            reach_socket: match value.get("reach_socket") {
                None | Some(Value::Null) => None,
                Some(_) => Some(path("reach_socket")?),
            },
            functions,
            live: value.get("live").and_then(Value::as_bool).unwrap_or(false),
        };
        // A variable whose secret is not set is said now, and not at the first call of a visitor.
        match &set.runtime {
            Runtime::FromTools { .. } => {
                if let Some(function) = set.functions.iter().find(|function| !function.env.is_empty()) {
                    return Err(format!("{} has variables of its own, and the functions of PHP share the ones of the version", function.name));
                }
                set.variables()?;
            }
            Runtime::OfTheSite { .. } => {
                if !set.env.is_empty() {
                    return Err("the variables of a site's own program belong to its functions, each to one".to_string());
                }
                for function in &set.functions {
                    set.variables_of(function)?;
                }
            }
        }
        Ok(set)
    }

    /// The JSON of the call, as the proxy writes it.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut value = json!({
            "site": self.site, "version": self.version, "tree": self.tree.display().to_string(), "guest": self.guest,
            "env": object(&self.env), "secrets": object(&self.secrets), "functions": self.functions.iter().map(Function::to_json).collect::<Vec<_>>(), "live": self.live,
        });
        match &self.runtime {
            Runtime::FromTools { sha256, program, command } => {
                value["runtime"] = json!(sha256);
                value["program"] = json!(program);
                value["command"] = json!(command);
            }
            Runtime::OfTheSite { module, called } => {
                value["module"] = json!(module);
                value["called"] = json!(called);
            }
        }
        if let Some(relay) = &self.relay {
            value["relay"] = relay.to_json();
        }
        if let Some(socket) = &self.reach_socket {
            value["reach_socket"] = json!(socket.display().to_string());
        }
        value.to_string()
    }

    /// A short name for everything a sandbox is made from: when it changes, the sandboxes that wait are of no use any more. It tells
    /// nothing of the secrets.
    #[must_use]
    pub fn id(&self) -> String {
        let mut same = self.clone();
        same.live = false;
        azlin_sdt::text::hex(&azlin_sdt::suite::Suite::V3.digest(&[same.to_json().as_bytes()])[..8])
    }

    #[must_use]
    pub fn function(&self, name: &str) -> Option<&Function> {
        self.functions.iter().find(|function| function.name == name)
    }

    /// `env` with the name of the site and the secrets filled in.
    fn filled(&self, env: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
        let mut found = Vec::new();
        for (name, value) in env {
            // The address of a server of the site has no meaning here: a sandbox has no port.
            if value.contains("${PORT}") {
                continue;
            }
            found.push((name.clone(), expand(value, &self.site, None, &self.secrets)?));
        }
        Ok(found)
    }

    /// The variables of the program, with the secrets filled in, and the way to the database under the names that software reads.
    ///
    /// # Errors
    ///
    /// A sentence for a variable whose secret is not set.
    pub fn variables(&self) -> Result<Vec<(String, String)>, String> {
        let mut found = self.filled(&self.env)?;
        if let Some(relay) = &self.relay {
            let mut hidden = Vec::new();
            crate::engine::database_names(&mut found, &mut hidden, relay, DATABASE_PORT);
            found.append(&mut hidden);
        }
        Ok(found)
    }

    /// The variables of one function of the site's own program, with the secrets filled in: the names that it wrote down, and no other. The ones of the
    /// database get the values of the site's database.
    ///
    /// # Errors
    ///
    /// A sentence for a variable whose secret is not set.
    pub fn variables_of(&self, function: &Function) -> Result<Vec<(String, String)>, String> {
        let mut found = self.filled(&function.env)?;
        if let Some(relay) = self.relay.as_ref().filter(|_| function.uses_database()) {
            let mut hidden = Vec::new();
            crate::engine::database_names(&mut found, &mut hidden, relay, DATABASE_PORT);
            found.append(&mut hidden);
            found.retain(|(name, _)| function.env.iter().any(|(own, _)| own == name));
        }
        Ok(found)
    }

    /// The first frame of a sandbox: what the program loads before it knows its call. A program of the site gets no variable and no secret with it: which
    /// ones it may see depends on the function, and that comes with the call ([`FunctionSet::variables_of`]).
    ///
    /// # Errors
    ///
    /// As [`FunctionSet::variables`].
    pub fn init(&self) -> Result<Vec<u8>, String> {
        match &self.runtime {
            Runtime::FromTools { .. } => self.init_of_php(),
            Runtime::OfTheSite { .. } => Ok(json!({ "site": self.site, "version": self.version, "functions": self.codes() }).to_string().into_bytes()),
        }
    }

    /// The code of each function, by its name.
    fn codes(&self) -> Map<String, Value> {
        self.functions
            .iter()
            .map(|function| {
                let code = match &function.code {
                    Code::Method { class, method } => json!({ "class": class, "method": method }),
                    Code::Function(name) | Code::Module(name) => json!({ "function": name }),
                };
                (function.name.clone(), code)
            })
            .collect()
    }

    fn init_of_php(&self) -> Result<Vec<u8>, String> {
        let mut env = Map::new();
        for (name, value) in self.variables()? {
            env.insert(name, json!(value));
        }
        let mut secrets = object(&self.secrets);
        if let Some(relay) = &self.relay {
            secrets.insert(crate::engine::DB_PASSWORD_ENV.to_string(), json!(relay.password));
        }
        Ok(json!({ "site": self.site, "version": self.version, "env": env, "secrets": secrets, "functions": self.codes(), "root": self.guest, "boot": BOOT_FILE }).to_string().into_bytes())
    }

    /// The values that may be in no line of a log and in no answer.
    #[must_use]
    pub fn secret_values(&self) -> Vec<String> {
        self.secrets.iter().map(|(_, value)| value.clone()).chain(self.relay.as_ref().map(|relay| relay.password.clone())).collect()
    }

    /// The most memory that one of the functions may use.
    #[must_use]
    pub fn most_memory(&self) -> u64 {
        self.functions.iter().map(|function| function.memory_bytes).max().unwrap_or(0)
    }
}

#[cfg(test)]
#[path = "set_test.rs"]
mod tests;
