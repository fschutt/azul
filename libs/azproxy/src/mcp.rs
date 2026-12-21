//! `azproxy mcp`: the sites and the servers for an AI agent, over stdin and stdout (the Model Context Protocol, JSON-RPC 2.0, one message
//! a line). The protocol, the caps on every size and the count of the tokens are in `azlin-agent-kit`, the same for every program; what
//! is azproxy's is the table of tools here.
//!
//! **A tool is a command line.** Each tool makes the words of one verb and runs them in this program ([`crate::cli::run`]), so an agent
//! gets what a person gets, with the same checks, the same keys and the same refusals. No word of a call is ever read as a flag that the
//! tool does not have: a value stands behind its own flag, and a path that begins with `-` or is a link is refused.
//!
//! **What changes something says what it would do first.** Deploy, rollout and rollback answer a call without `confirm` with one sentence
//! that names the effect, and change nothing. A host key is never confirmed by a call, and no tool installs, removes, or signs a server in:
//! those are a person's steps at a terminal.
//!
//! **No secret.** The tools are verbs that print none: no tool gives a preview link (whoever has one sees the page), a key or a token, and
//! the program that runs a tool has no standard input, so nothing can ask for one through it.

use std::io::{BufRead, Write};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_agent_kit::rpc::{self, whole, Handler, Reply, Spec, Tool};
use serde_json::Value;

use crate::{
    cli::{self, Env},
    home::Home,
};

/// The most bytes of one word of a call.
const MOST_WORD_BYTES: usize = 4096;
/// The last bytes of the error output that are shown when a command fails: the reason stands at its end.
const MOST_WHY_BYTES: usize = 3000;

pub const INSTRUCTIONS: &str = "azproxy serves sites from your servers. on names a network or a server; left out, the site's own. A change needs confirm: true; without it the call says what it would do.";

static TOOLS: [Tool; 6] = [
    Tool { name: "azproxy_sites", description: "Lists the sites on each server: live version, share, certificate.", schema: r#"{"type":"object","properties":{"on":{"type":"string"}}}"# },
    Tool { name: "azproxy_status", description: "Shows whether each server answers and what is wrong.", schema: r#"{"type":"object","properties":{"on":{"type":"string"}}}"# },
    Tool {
        name: "azproxy_versions",
        description: "Shows the versions of a site on each server.",
        schema: r#"{"type":"object","properties":{"site":{"type":"string"},"on":{"type":"string"}},"required":["site"]}"#,
    },
    Tool {
        name: "azproxy_deploy",
        description: "Puts a folder or .sdt file on the servers as a staged version.",
        schema: r#"{"type":"object","properties":{"path":{"type":"string"},"site":{"type":"string"},"on":{"type":"string"},"confirm":{"type":"boolean"}},"required":["path"]}"#,
    },
    Tool {
        name: "azproxy_rollout",
        description: "Gives a version (default: the staged one) to percent of the visitors.",
        schema: r#"{"type":"object","properties":{"site":{"type":"string"},"percent":{"type":"integer"},"version":{"type":"integer"},"on":{"type":"string"},"confirm":{"type":"boolean"}},"required":["site","percent"]}"#,
    },
    Tool {
        name: "azproxy_rollback",
        description: "Sends all visitors of a site back to the version before.",
        schema: r#"{"type":"object","properties":{"site":{"type":"string"},"on":{"type":"string"},"confirm":{"type":"boolean"}},"required":["site"]}"#,
    },
];

/// What the kit tells a client about azproxy.
pub static SPEC: Spec = Spec { name: "azproxy", version: env!("CARGO_PKG_VERSION"), instructions: INSTRUCTIONS, tools: &TOOLS, cut_note: "azproxy site list --json in a shell has the whole of it" };

/// What a command of azproxy said.
#[derive(Clone, Debug, Default)]
pub struct Ended {
    pub exit: i32,
    pub out: String,
    pub err: String,
}

/// Runs a command line of azproxy at the time `now` (seconds since 1970). A test writes down the words.
pub trait Program {
    fn run(&self, words: &[String], now: u64) -> Ended;
    /// Whether a network, and whether a server, of this name is known.
    fn known(&self, name: &str) -> (bool, bool);
}

/// This program itself, in the same process.
pub struct Here<'a> {
    pub env: &'a Env,
}

impl Program for Here<'_> {
    fn run(&self, words: &[String], now: u64) -> Ended {
        // The standard input is the client's: no command may read it.
        let env = Env { stdin: None, now, ..self.env.clone() };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = cli::run(words, &env, &mut out, &mut err);
        Ended { exit, out: String::from_utf8_lossy(&out).into_owned(), err: String::from_utf8_lossy(&err).into_owned() }
    }

    fn known(&self, name: &str) -> (bool, bool) {
        let Some(home) = self.env.home.as_ref().map(Home::new) else { return (false, false) };
        (home.network_names().iter().any(|have| have == name), home.record(name).is_ok())
    }
}

/// The tools of azproxy.
pub struct Server<'a> {
    pub program: &'a dyn Program,
    /// The state folder of a proxy of this computer (`--root`): the tools are for that proxy and no other.
    pub root: Option<String>,
}

/// The text of `name` in a call: `None` when it is missing or empty.
fn word(args: &Value, name: &str) -> Result<Option<String>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
        Some(Value::String(text)) if text.len() > MOST_WORD_BYTES || text.chars().any(char::is_control) => Err(format!("{name} is one line of at most {MOST_WORD_BYTES} bytes")),
        Some(Value::String(text)) => Ok(Some(text.trim().to_string())),
        Some(_) => Err(format!("{name} is a string")),
    }
}

/// The host of a call.
fn site(args: &Value) -> Result<Option<String>, String> {
    match word(args, "site")? {
        Some(site) if !crate::store::valid_site_name(&site) => Err(format!("site {site:?} is not a host name, like pages.example.org")),
        site => Ok(site),
    }
}

fn needed_site(args: &Value) -> Result<String, String> {
    site(args)?.ok_or_else(|| "site is needed: the host, like pages.example.org (azproxy_sites lists them)".to_string())
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_string()).collect()
}

/// The end of a text, at a character.
fn tail(text: &str, most: usize) -> &str {
    let mut start = text.len().saturating_sub(most);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

impl Server<'_> {
    /// Reads messages from `input` until it ends, and writes one line for each that asks for an answer. `clock` gives milliseconds.
    ///
    /// # Errors
    ///
    /// The IO error of `input` or `output`.
    pub fn serve(&self, input: &mut dyn BufRead, output: &mut dyn Write, clock: &dyn Fn() -> u64) -> std::io::Result<()> {
        rpc::serve(&SPEC, self, input, output, clock)
    }

    /// The flag that says which servers: `on` of the call (a network, else a server), the proxy of `--root`, or none.
    fn servers(&self, args: &Value) -> Result<Vec<String>, String> {
        let on = word(args, "on")?;
        if let Some(root) = &self.root {
            return match on {
                None => Ok(words(&["--root", root])),
                Some(_) => Err("on: these tools are for the one proxy of this computer; leave it out".to_string()),
            };
        }
        let Some(on) = on else { return Ok(Vec::new()) };
        let (kind, name) = match on.split_once(':') {
            Some((kind @ ("network" | "server"), name)) => (Some(kind), name),
            _ => (None, on.as_str()),
        };
        let (network, server) = self.program.known(name);
        match kind {
            Some("network") if network => Ok(words(&["--network", name])),
            Some("server") if server => Ok(words(&["--proxy", name])),
            None if network && server => Err(format!("on {name:?} is a network and a server: say network:{name} or server:{name}")),
            None if network => Ok(words(&["--network", name])),
            None if server => Ok(words(&["--proxy", name])),
            _ => Err(format!("on {name:?} is no network and no server of this computer (azproxy_status lists them)")),
        }
    }

    /// Runs the words and gives what the command said; a command that failed is a failed call, with the reason.
    fn run(&self, words: &[String], now: u64) -> Reply {
        let ended = self.program.run(words, now);
        let out = ended.out.trim_end();
        if ended.exit == exit::OK {
            return Reply::Text(if out.is_empty() { "done".to_string() } else { out.to_string() });
        }
        let why = tail(ended.err.trim_end(), MOST_WHY_BYTES);
        Reply::Failed([why, out].iter().filter(|text| !text.is_empty()).copied().collect::<Vec<_>>().join("\n"))
    }

    /// A change: with `confirm` it is made, without it the answer says what it would be.
    fn change(&self, args: &Value, effect: &str, words: &[String], now: u64) -> Result<Reply, String> {
        match args.get("confirm") {
            Some(Value::Bool(true)) => Ok(self.run(words, now)),
            None | Some(Value::Null | Value::Bool(false)) => Ok(Reply::Text(format!("Nothing was changed. This call {effect}. To do it, call again with confirm: true."))),
            Some(_) => Err("confirm is true or false".to_string()),
        }
    }

    fn deploy(&self, args: &Value, now: u64) -> Result<Reply, String> {
        let path = word(args, "path")?.ok_or("path is needed: the folder of the site, or its .sdt file")?;
        if path.starts_with('-') || path.contains("://") {
            return Err(format!("path {path:?} is not a folder or a .sdt file"));
        }
        let mut line = words(&["deploy", &path, "--percent", "0"]);
        let mut place = "the site it names".to_string();
        if let Some(site) = site(args)? {
            line.extend(words(&["--site", &site]));
            place = site;
        }
        let on = self.servers(args)?;
        let effect = format!("puts {path} on {} as a new version of {place} that no visitor sees yet (the very first version of a site goes live for everybody at once)", servers_words(&on));
        line.extend(on);
        self.change(args, &effect, &line, now)
    }

    fn rollout(&self, args: &Value, now: u64) -> Result<Reply, String> {
        let site = needed_site(args)?;
        let percent = whole(args.get("percent")).map_err(|why| format!("percent: {why}"))?.filter(|percent| *percent <= 100).ok_or("percent is a whole number from 0 to 100")?;
        let version = whole(args.get("version")).map_err(|why| format!("version: {why}"))?;
        let share = percent.to_string();
        let mut line = words(&["deploy", "--percent", &share, "--site", &site]);
        let name = match version {
            Some(version) => {
                line.extend(words(&["--version", &version.to_string()]));
                format!("version {version}")
            }
            None => "the version that is staged".to_string(),
        };
        let on = self.servers(args)?;
        let who = match percent {
            100 => "every visitor".to_string(),
            0 => "no visitor".to_string(),
            _ => format!("{percent} of every 100 visitors"),
        };
        let effect = format!("gives {name} of {site} to {who}, on {}", servers_words(&on));
        line.extend(on);
        self.change(args, &effect, &line, now)
    }

    fn rollback(&self, args: &Value, now: u64) -> Result<Reply, String> {
        let site = needed_site(args)?;
        let on = self.servers(args)?;
        let effect = format!("sends every visitor of {site} back to the version before, on {}; the newer version stays there and nobody sees it", servers_words(&on));
        let mut line = words(&["rollback", "--site", &site]);
        line.extend(on);
        self.change(args, &effect, &line, now)
    }

    fn answer(&self, tool: &str, args: &Value, now: u64) -> Result<Reply, String> {
        let read = |mut line: Vec<String>| -> Result<Reply, String> {
            line.extend(self.servers(args)?);
            Ok(self.run(&line, now))
        };
        match tool {
            "azproxy_sites" => read(words(&["site", "list"])),
            "azproxy_status" => read(words(&["status"])),
            "azproxy_versions" => read(words(&["site", "show", &needed_site(args)?])),
            "azproxy_deploy" => self.deploy(args, now),
            "azproxy_rollout" => self.rollout(args, now),
            "azproxy_rollback" => self.rollback(args, now),
            other => Err(format!("no tool {other}")),
        }
    }
}

/// The servers of a flag in words.
fn servers_words(on: &[String]) -> String {
    match on {
        [flag, name] if flag == "--network" => format!("every server of the network {name}"),
        [flag, name] if flag == "--proxy" => format!("the server {name}"),
        [flag, _] if flag == "--root" => "the proxy of this computer".to_string(),
        _ => "the servers of the site".to_string(),
    }
}

impl Handler for Server<'_> {
    fn call(&self, tool: &str, args: &Value, now: u64) -> Reply {
        self.answer(tool, args, now / 1000).unwrap_or_else(Reply::Failed)
    }
}

/// `azproxy mcp`: serves until the standard input ends. `tools` prints the tools and what they cost a session instead.
///
/// # Errors
///
/// An IO failure (74).
pub fn command(env: &Env, root: Option<&str>, tools: bool, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<i32, Failure> {
    let failed = |error: &std::io::Error| Failure::io("the standard input or output", error);
    if tools {
        for line in rpc::tool_lines(&SPEC) {
            writeln!(out, "{line}").map_err(|error| failed(&error))?;
        }
        return Ok(exit::OK);
    }
    let root = root.map(|root| std::path::absolute(root).map(|path| path.display().to_string()).map_err(|error| Failure::io(root, &error))).transpose()?;
    let program = Here { env };
    let clock = || crate::clock::now().saturating_mul(1000);
    Server { program: &program, root }.serve(input, out, &clock).map_err(|error| failed(&error))?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "mcp_test.rs"]
mod tests;
