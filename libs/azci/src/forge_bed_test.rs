//! A stand-in for the API of GitHub, GitLab and Forgejo on this machine: it keeps the statuses of a commit as each of them does, and answers with what a
//! test tells it.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
};

use serde_json::{json, Value};

/// One request as it came in.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Asked {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str())
    }
}

#[derive(Default)]
pub struct Inside {
    pub asked: Vec<Asked>,
    /// The statuses in the order they came: the commit, the name, the state, the text, the link.
    pub statuses: Vec<(String, String, String, String, Option<String>)>,
    pub comments: Vec<String>,
    /// What the next requests are answered with, in place of the usual: a status line, headers, a body.
    pub next: Vec<(u16, Vec<(&'static str, &'static str)>, String)>,
    /// Answers by the end of their path.
    pub pages: Vec<(&'static str, Value)>,
    /// GitLab: a state that stands there already is refused.
    pub strict: bool,
}

#[derive(Clone)]
pub struct Bed {
    pub address: String,
    pub inside: Arc<Mutex<Inside>>,
}

impl Bed {
    pub fn start() -> Bed {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let inside = Arc::new(Mutex::new(Inside::default()));
        let shared = inside.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream.unwrap(), &shared);
                });
            }
        });
        Bed { address, inside }
    }

    pub fn with<T>(&self, look: impl FnOnce(&mut Inside) -> T) -> T {
        look(&mut self.inside.lock().unwrap())
    }

    /// The last state of each name beside a commit.
    pub fn last(&self, sha: &str) -> Vec<(String, String)> {
        self.with(|inside| {
            let mut out: Vec<(String, String)> = Vec::new();
            for (commit, name, state, _, _) in &inside.statuses {
                if commit == sha {
                    out.retain(|(there, _)| there != name);
                    out.push((name.clone(), state.clone()));
                }
            }
            out.sort();
            out
        })
    }

    /// Every state of a commit, in order.
    pub fn all(&self, sha: &str) -> Vec<String> {
        self.with(|inside| inside.statuses.iter().filter(|(commit, ..)| commit == sha).map(|(_, _, state, _, _)| state.clone()).collect())
    }
}

fn serve(stream: TcpStream, inside: &Mutex<Inside>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let (method, path) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("").to_string());
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let Some((name, value)) = line.trim_end().split_once(':') else { break };
            headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
        }
        let length = headers.iter().find(|(name, _)| name == "content-length").and_then(|(_, value)| value.parse().ok()).unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let asked = Asked { method, path, headers, body: serde_json::from_slice(&body).unwrap_or(Value::Null) };
        let (status, more, text) = answer(&mut inside.lock().unwrap(), &asked);
        let more: String = more.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
        stream.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{more}\r\n{text}", text.len()).as_bytes())?;
    }
}

type Reply = (u16, Vec<(&'static str, &'static str)>, String);

fn answer(inside: &mut Inside, asked: &Asked) -> Reply {
    inside.asked.push(asked.clone());
    if !inside.next.is_empty() {
        return inside.next.remove(0);
    }
    let path = asked.path.split('?').next().unwrap_or("").to_string();
    if asked.method == "POST" && path.contains("/statuses/") {
        let sha = path.rsplit('/').next().unwrap_or("").to_string();
        let text = |name: &str| asked.body[name].as_str().map(str::to_string);
        let (name, state) = (text("context").unwrap_or_default(), text("state").unwrap_or_default());
        let last = inside.statuses.iter().rev().find(|(commit, there, ..)| *commit == sha && *there == name).map(|(_, _, state, ..)| state.clone());
        if inside.strict && last.as_deref() == Some(state.as_str()) {
            return (400, Vec::new(), json!({"message": "Cannot transition status via :enqueue from :pending"}).to_string());
        }
        inside.statuses.push((sha, name, state, text("description").unwrap_or_default(), text("target_url")));
        return (201, Vec::new(), "{}".to_string());
    }
    if asked.method == "POST" {
        inside.comments.push(asked.body["body"].as_str().unwrap_or("").to_string());
        return (201, Vec::new(), "{}".to_string());
    }
    if path.ends_with("/statuses") {
        let sha = path.trim_end_matches("/statuses").rsplit('/').next().unwrap_or("").to_string();
        // GitHub lists the newest first
        let rows: Vec<Value> = inside.statuses.iter().enumerate().filter(|(_, (commit, ..))| *commit == sha).map(|(id, (_, name, state, text, _))| json!({"id": id + 1, "context": name, "state": state, "description": text})).rev().collect();
        return (200, Vec::new(), json!(rows).to_string());
    }
    match inside.pages.iter().find(|(end, _)| asked.path.ends_with(end)) {
        Some((_, page)) => (200, Vec::new(), page.to_string()),
        None => (404, Vec::new(), json!({"message": "Not Found"}).to_string()),
    }
}
