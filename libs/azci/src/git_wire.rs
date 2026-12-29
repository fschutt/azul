//! Fetches commits from a git server over https, without the `git` program: the second version of git's protocol (`gitprotocol-v2`), through the
//! same way to the internet that the door of a job has (`door_out.rs`).
//!
//! What a server sends is hostile until it is checked. The pack goes into a folder of its own beside the objects, is measured there against [`Limits`]
//! (bytes, count and size of the objects, length of a chain of differences, time), gets its index from `gix-pack`, which computes the name of each object
//! from its content, and only a pack that has every commit that was asked for is moved to the objects. Example: a server that is asked for the commit
//! `09723a51…` and sends another one gets [`Fault::Lacks`], and the repository stays as it was.
//!
//! A login goes to the host that it is for and to no other: when the server sends azci on to another host, azci asks there without it, and only if the
//! rules of the caller open that host.

use azlin_secrets::Zeroizing;
use std::{
    collections::HashMap,
    fmt, fs,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use gix_pack::data::{entry::Header, input};

/// The kind of names that objects have here.
pub const KIND: gix::hash::Kind = gix::hash::Kind::Sha1;

/// The name of a commit, a folder or a file in a repository: 40 signs, `09723a514ca0a1908283d5c160e6d0596942d8c2`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(gix::ObjectId);

/// Why a text is no [`Id`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoId {
    /// The name of an object in a repository of the newer kind, with 64 signs.
    Sha256,
    Other(String),
}

impl fmt::Display for NoId {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoId::Sha256 => write!(to, "this repository names its commits with SHA-256, and azci reads SHA-1 repositories only"),
            NoId::Other(text) => write!(to, "{:?} is not the whole name of a commit (40 signs, 0-9 and a-f)", plain_text(text.as_bytes(), 80)),
        }
    }
}

impl Id {
    /// 40 zeros: no object has this name.
    pub const NONE: Id = Id(gix::ObjectId::null(KIND));

    pub fn read(text: &str) -> Result<Id, NoId> {
        let is_hex = text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        match text.len() {
            40 if is_hex => gix::ObjectId::from_hex(text.as_bytes()).map(Id).map_err(|_| NoId::Other(text.to_string())),
            64 if is_hex => Err(NoId::Sha256),
            _ => Err(NoId::Other(text.to_string())),
        }
    }

    pub fn of(id: gix::ObjectId) -> Id {
        Id(id)
    }

    pub fn raw(&self) -> &gix::hash::oid {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}", self.0.to_hex())
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{self}")
    }
}

/// What one fetch may take.
#[derive(Clone, Debug)]
pub struct Limits {
    /// The bytes of the pack, as they are sent.
    pub pack: u64,
    /// The objects of the pack.
    pub objects: u32,
    /// The bytes of one object, unpacked.
    pub object: u64,
    /// The bytes of all objects of the pack, unpacked one by one. A pack can be a small file that unpacks to terabytes.
    pub unpacked: u64,
    /// How many differences are laid over each other to get one object. git itself writes 50.
    pub chain: u32,
    /// The whole fetch.
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { pack: 2 << 30, objects: 5_000_000, object: 512 << 20, unpacked: 32 << 30, chain: 4_096, time: Duration::from_secs(900) }
    }
}

/// The limit that was reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Pack,
    Objects,
    Object,
    Unpacked,
    Chain,
}

/// Why nothing was fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The address is none that azci fetches from.
    Address(String),
    /// The rules of the repository (azci.json) do not open this host.
    Closed(String),
    /// The server wants a login, or the one it got does not open the repository.
    Login(String),
    /// The server says that it has no such repository. GitHub says the same of a private one.
    Missing(String),
    /// The server answered with this status.
    Status(u16),
    NoAnswer(String),
    /// The server sent azci on too often, or to an address that is no address.
    Redirect(String),
    /// The server speaks only the first version of the protocol, or something that is no git.
    Protocol,
    Sha256,
    /// The server refused the question, in its words.
    Said(String),
    /// The answer breaks the rules of the protocol or of a pack.
    Garbled(String),
    Over { limit: Limit, most: u64 },
    TooLate(Duration),
    /// The pack came without this commit.
    Lacks(Id),
    Disk { at: PathBuf, why: String },
}

impl fmt::Display for Fault {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Address(why) => write!(to, "{why}"),
            Fault::Closed(host) => write!(to, "{host} is closed for this repository: azci.json names no such host"),
            Fault::Login(host) => write!(to, "{host} asks for a login"),
            Fault::Missing(address) => write!(to, "the server has no repository at {address}, or it is a private one"),
            Fault::Status(status) => write!(to, "the server answered with the status {status}"),
            Fault::NoAnswer(why) => write!(to, "no answer: {why}"),
            Fault::Redirect(why) => write!(to, "the server sent azci on: {why}"),
            Fault::Protocol => write!(to, "the server does not speak the second version of git's protocol"),
            Fault::Sha256 => NoId::Sha256.fmt(to),
            Fault::Said(text) => write!(to, "the server says: {text}"),
            Fault::Garbled(why) => write!(to, "the answer of the server is damaged: {why}"),
            Fault::Over { limit, most } => match limit {
                Limit::Pack => write!(to, "the server sends more than {most} bytes"),
                Limit::Objects => write!(to, "the server sends more than {most} objects"),
                Limit::Object => write!(to, "one file of the repository is larger than {most} bytes"),
                Limit::Unpacked => write!(to, "what the server sends unpacks to more than {most} bytes"),
                Limit::Chain => write!(to, "an object is written as more than {most} differences over each other"),
            },
            Fault::TooLate(time) => write!(to, "the fetch did not end in {} s", time.as_secs()),
            Fault::Lacks(id) => write!(to, "the server did not send the commit {id}"),
            Fault::Disk { at, why } => write!(to, "{}: {why}", at.display()),
        }
    }
}

fn disk(at: &Path) -> impl Fn(io::Error) -> Fault + '_ {
    move |e| Fault::Disk { at: at.to_path_buf(), why: e.to_string() }
}

fn garbled(why: impl fmt::Display) -> Fault {
    Fault::Garbled(plain_text(why.to_string().as_bytes(), 300))
}

/// A text of a server for a log or a message: one line without control characters, so that it can neither move the cursor of a terminal nor add a line
/// that looks like one of azci.
pub fn plain_text(bytes: &[u8], most: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    // the signs that turn the direction of writing count too: `\u{202e}` shows `exe.txt` for `txt.exe`
    let is_hidden = |sign: char| sign.is_control() || matches!(sign, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    text.chars().map(|sign| if is_hidden(sign) { ' ' } else { sign }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the address, the rules and the login

/// Whether a host may be asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    Open,
    Closed,
}

/// The rules of the caller for hosts.
pub type Judge<'a> = &'a dyn Fn(&str) -> Door;

/// The address of a repository on a server: `https://github.com/owner/name`, without a login in it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Address {
    text: String,
    /// The end of the host in `text`, which begins behind `https://`.
    host_to: usize,
}

const HTTPS: &str = "https://";

impl Address {
    pub fn read(text: &str) -> Result<Address, Fault> {
        // the address itself is in no message: a person can have written a token into it
        let bad = |why: &str| Err(Fault::Address(format!("this address of a repository is not used: {why}")));
        let Some(rest) = text.strip_prefix(HTTPS) else { return bad("it does not begin with https://") };
        let host = rest.split('/').next().unwrap_or("");
        if host.contains('@') {
            return bad("a login stands in it");
        }
        let (name, port) = host.split_once(':').map_or((host, None), |(name, port)| (name, Some(port)));
        let is_name = !name.is_empty() && !name.starts_with(['-', '.']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b));
        if !is_name || port.is_some_and(|port| port.parse::<u16>().is_err()) {
            return bad("its host is no name of a host");
        }
        let path = rest[host.len()..].trim_end_matches('/');
        if path.len() < 2 || text.len() > 1000 {
            return bad("it names no repository");
        }
        if !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~%+=,!$&'()*:@".contains(&b)) || path.split('/').any(|part| [".", ".."].contains(&part)) {
            return bad("its path has signs that do not belong there");
        }
        Ok(Address { text: format!("{HTTPS}{host}{path}"), host_to: HTTPS.len() + host.len() })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The host with its port, in small letters: `github.com`, `git.example.org:8443`.
    pub fn host(&self) -> String {
        self.text[HTTPS.len()..self.host_to].to_ascii_lowercase()
    }

    /// The last part of the path, for the name of a folder: `wasmer` of `https://github.com/fschutt/wasmer.git`.
    pub fn name(&self) -> &str {
        let last = self.text.rsplit('/').next().unwrap_or("");
        last.strip_suffix(".git").unwrap_or(last)
    }

    /// Another address, written from this one: `../napi.git` is the neighbour of it, and `https://…` is itself.
    pub fn join(&self, other: &str) -> Result<Address, Fault> {
        if !other.starts_with("./") && !other.starts_with("../") {
            return Address::read(other);
        }
        let mut parts: Vec<&str> = self.text[self.host_to..].split('/').filter(|part| !part.is_empty()).collect();
        for part in other.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        return Err(Fault::Address(format!("{:?} leads out of {}", plain_text(other.as_bytes(), 100), self.host())));
                    }
                }
                part => parts.push(part),
            }
        }
        Address::read(&format!("{}/{}", &self.text[..self.host_to], parts.join("/")))
    }
}

impl fmt::Display for Address {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.text)
    }
}

/// Who asks.
pub enum Login {
    Nobody,
    /// The value of the header `authorization`. It goes to the host of the address that is fetched from and to no other.
    Header(Zeroizing<String>),
}

impl fmt::Debug for Login {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(match self {
            Login::Nobody => "Nobody",
            Login::Header(_) => "Header(...)",
        })
    }
}

/// One request to a server.
pub struct Call<'a> {
    pub method: Method<'a>,
    pub url: &'a str,
    /// Names and values. A value can hold a login: it is in no message.
    pub headers: &'a [(&'a str, String)],
    /// From the connection to the last byte of the answer.
    pub time: Duration,
    /// The bytes of the answer. The reader ends with an error behind them.
    pub most: u64,
}

pub enum Method<'a> {
    Get,
    Post(&'a [u8]),
}

/// An answer whose body is still to be read: a pack is too large for the memory.
pub struct Opened {
    pub status: u16,
    /// Names in small letters.
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read>,
}

/// The way to the servers. [`crate::door_out::Web`] is the one of azci: it goes to public addresses only and follows no redirect by itself.
pub trait Web {
    fn open(&self, call: &Call<'_>) -> Result<Opened, String>;
}

// ---------------------------------------------------------------------------------------------------------------
// lines of the protocol

/// One piece of an answer: four signs with its length, and the bytes.
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    Data(Vec<u8>),
    /// `0000`: the end of an answer.
    Flush,
    /// `0001`: the end of a part of an answer.
    Part,
    /// `0002`: the end of the connection.
    End,
}

/// The longest piece of the protocol.
const LONGEST_PIECE: usize = 65_520;

fn piece(from: &mut dyn Read) -> Result<Piece, io::Error> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "a piece without a length");
    let mut length = [0u8; 4];
    from.read_exact(&mut length)?;
    if !length.iter().all(u8::is_ascii_hexdigit) {
        return Err(bad());
    }
    let length = std::str::from_utf8(&length).ok().and_then(|text| usize::from_str_radix(text, 16).ok()).ok_or_else(bad)?;
    match length {
        0 => Ok(Piece::Flush),
        1 => Ok(Piece::Part),
        2 => Ok(Piece::End),
        3 => Err(bad()),
        length if length > LONGEST_PIECE => Err(bad()),
        length => {
            let mut data = vec![0; length - 4];
            from.read_exact(&mut data)?;
            Ok(Piece::Data(data))
        }
    }
}

/// The next line of an answer, without its end; `Err` holds what stands there in its place.
fn text_of(piece: Piece) -> Result<String, Piece> {
    match piece {
        Piece::Data(data) => Ok(String::from_utf8_lossy(data.strip_suffix(b"\n").unwrap_or(&data)).into_owned()),
        other => Err(other),
    }
}

/// A question, built piece by piece.
#[derive(Default)]
struct Question(Vec<u8>);

impl Question {
    fn line(&mut self, text: &str) {
        self.0.extend_from_slice(format!("{:04x}{text}\n", text.len() + 5).as_bytes());
    }

    fn part(&mut self) {
        self.0.extend_from_slice(b"0001");
    }

    fn sent(mut self) -> Vec<u8> {
        self.0.extend_from_slice(b"0000");
        self.0
    }

    /// The first lines of every question.
    fn of(command: &str) -> Question {
        let mut question = Question::default();
        question.line(&format!("command={command}"));
        question.line("agent=azci");
        question.line("object-format=sha1");
        question.part();
        question
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the server

/// A server that was met: it speaks the protocol.
pub struct Server<'a> {
    web: &'a dyn Web,
    /// Where it answers: another address than the one that was asked for when it sent azci on.
    at: Address,
    login: &'a Login,
    /// The host that the login is for.
    login_for: String,
    can_filter: bool,
    limits: Limits,
    until: Instant,
}

/// A name that a server has for a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// `refs/heads/main`, `HEAD`
    pub name: String,
    pub id: Id,
    /// The name that this one stands for: `HEAD` is mostly `refs/heads/main`.
    pub stands_for: Option<String>,
    /// For a tag with a text of its own: the commit it is on.
    pub commit: Option<Id>,
}

const MOST_REDIRECTS: usize = 3;
/// The most bytes of the greeting of a server, and of the list of its names.
const LONGEST_GREETING: u64 = 1 << 20;
const LONGEST_LIST: u64 = 64 << 20;
static SERVICE: &str = "/info/refs?service=git-upload-pack";

impl<'a> Server<'a> {
    /// Asks the server at `address` for its greeting.
    pub fn meet(web: &'a dyn Web, address: &Address, login: &'a Login, hosts: Judge, limits: &Limits) -> Result<Server<'a>, Fault> {
        let mut server = Server { web, at: address.clone(), login, login_for: address.host(), can_filter: false, limits: limits.clone(), until: Instant::now() + limits.time };
        for _ in 0..=MOST_REDIRECTS {
            if hosts(&server.at.host()) == Door::Closed {
                return Err(Fault::Closed(server.at.host()));
            }
            let opened = server.call(Method::Get, SERVICE, LONGEST_GREETING)?;
            if [301, 302, 303, 307, 308].contains(&opened.status) {
                let to = opened.headers.iter().find(|(name, _)| name == "location").map(|(_, value)| value.as_str()).unwrap_or("");
                let whole = if to.starts_with('/') && !to.starts_with("//") { format!("{}{to}", &server.at.text[..server.at.host_to]) } else { to.to_string() };
                let base = whole.strip_suffix(SERVICE).ok_or_else(|| Fault::Redirect("to a page that is no repository".to_string()))?;
                server.at = Address::read(base).map_err(|why| Fault::Redirect(why.to_string()))?;
                continue;
            }
            server.refused(opened.status)?;
            server.can_filter = server.greeting(opened)?;
            return Ok(server);
        }
        Err(Fault::Redirect(format!("more than {MOST_REDIRECTS} times")))
    }

    fn left(&self) -> Result<Duration, Fault> {
        self.until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or(Fault::TooLate(self.limits.time))
    }

    fn call(&self, method: Method<'_>, path: &str, most: u64) -> Result<Opened, Fault> {
        let mut headers = vec![("git-protocol", "version=2".to_string()), ("user-agent", "git/azci".to_string())];
        if matches!(method, Method::Post(_)) {
            headers.push(("content-type", "application/x-git-upload-pack-request".to_string()));
            headers.push(("accept", "application/x-git-upload-pack-result".to_string()));
        }
        match self.login {
            Login::Header(value) if self.at.host() == self.login_for => headers.push(("authorization", value.to_string())),
            Login::Header(_) | Login::Nobody => {}
        }
        let url = format!("{}{path}", self.at);
        let call = Call { method, url: &url, headers: &headers, time: self.left()?, most };
        self.web.open(&call).map_err(|why| if self.left().is_err() { Fault::TooLate(self.limits.time) } else { Fault::NoAnswer(plain_text(why.as_bytes(), 300)) })
    }

    fn refused(&self, status: u16) -> Result<(), Fault> {
        match status {
            200 => Ok(()),
            401 | 403 => Err(Fault::Login(self.at.host())),
            404 | 410 => Err(Fault::Missing(self.at.to_string())),
            other => Err(Fault::Status(other)),
        }
    }

    /// What went wrong while an answer was read: also the end of the time and of the bytes show as an error of the reader.
    fn broke(&self, e: &io::Error, read: u64, most: u64) -> Fault {
        if self.left().is_err() {
            Fault::TooLate(self.limits.time)
        } else if read >= most {
            Fault::Over { limit: Limit::Pack, most }
        } else {
            garbled(e)
        }
    }

    /// Whether the server can leave files out, from its greeting.
    fn greeting(&self, mut opened: Opened) -> Result<bool, Fault> {
        let kind = opened.headers.iter().find(|(name, _)| name == "content-type").map(|(_, value)| value.as_str());
        if kind != Some("application/x-git-upload-pack-advertisement") {
            return Err(Fault::Protocol);
        }
        let mut lines = Vec::new();
        // the first part names the service and may be missing; the second one is the greeting
        loop {
            match text_of(piece(&mut opened.body).map_err(|e| self.broke(&e, 0, LONGEST_GREETING))?) {
                Ok(line) => lines.push(line),
                Err(Piece::Flush) if lines.iter().all(|line| line.starts_with('#')) && !lines.is_empty() => lines.clear(),
                Err(_) => break,
            }
        }
        if lines.first().map(String::as_str) != Some("version 2") {
            return Err(Fault::Protocol);
        }
        let of = |name: &str| lines.iter().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
        if of("object-format").is_some_and(|format| format != "sha1") {
            return Err(Fault::Sha256);
        }
        Ok(of("fetch").is_some_and(|words| words.split(' ').any(|word| word == "filter")))
    }

    /// The names of the server that begin with one of `starts`: `["HEAD", "refs/heads/"]`.
    pub fn names(&self, starts: &[&str]) -> Result<Vec<Named>, Fault> {
        let mut question = Question::of("ls-refs");
        question.line("peel");
        question.line("symrefs");
        starts.iter().for_each(|start| question.line(&format!("ref-prefix {start}")));
        let opened = self.call(Method::Post(&question.sent()), "/git-upload-pack", LONGEST_LIST)?;
        self.refused(opened.status)?;
        let mut body = BufReader::new(opened.body);
        let mut found = Vec::new();
        loop {
            let line = match text_of(piece(&mut body).map_err(|e| self.broke(&e, 0, LONGEST_LIST))?) {
                Ok(line) => line,
                Err(_) => return Ok(found),
            };
            if let Some(why) = line.strip_prefix("ERR ") {
                return Err(Fault::Said(plain_text(why.as_bytes(), 300)));
            }
            let mut words = line.split(' ');
            let (id, name) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            // `unborn HEAD`: a repository without a commit
            if id == "unborn" {
                continue;
            }
            let id = Id::read(id).map_err(garbled)?;
            // a server sends more than was asked for if it likes
            if !starts.iter().any(|start| name.starts_with(start)) {
                continue;
            }
            let (mut stands_for, mut commit) = (None, None);
            for word in words {
                if let Some(target) = word.strip_prefix("symref-target:") {
                    stands_for = Some(target.to_string());
                } else if let Some(peeled) = word.strip_prefix("peeled:") {
                    commit = Some(Id::read(peeled).map_err(garbled)?);
                }
            }
            found.push(Named { name: name.to_string(), id, stands_for, commit });
        }
    }

    /// The commit or the tag that a name means there: a whole one (`refs/pull/7/head`), a tag before a branch of the same name, or `HEAD`.
    pub fn find(&self, name: &str) -> Result<Option<Named>, Fault> {
        let places = [name.to_string(), format!("refs/{name}"), format!("refs/tags/{name}"), format!("refs/heads/{name}")];
        let there = self.names(&places.each_ref().map(String::as_str))?;
        Ok(places.iter().find_map(|place| there.iter().find(|named| named.name == *place)).cloned())
    }

    /// Fetches into the repository `into` (the folder with `objects`). Its refs stay as they are: whoever asked sets one when what came is judged.
    pub fn fetch(&self, ask: &Ask, into: &Path) -> Result<Got, Fault> {
        let incoming = Incoming::below(&into.join("objects"))?;
        let pack = incoming.0.join("sent");
        let (shallow, whole) = self.pack(ask, &pack)?;
        measured(&pack, &self.limits, self.until)?;
        let made = indexed(&pack, &incoming.0, &self.limits, self.until)?;
        let index = gix_pack::index::File::at(&made.1, KIND).map_err(garbled)?;
        if let Some(id) = ask.wants.iter().find(|id| index.lookup(id.raw()).is_none()) {
            return Err(Fault::Lacks(*id));
        }
        let objects = index.num_objects();
        drop(index);
        // the list of commits without their history first: a reader that sees the new commits has to know where they end
        shallow_with(into, &shallow, &whole)?;
        placed(&made, into, ask.files)?;
        Ok(Got { objects })
    }

    /// Asks for the pack and writes it to `to`. The answer names the commits that came without the ones before them, and those that have them now.
    fn pack(&self, ask: &Ask, to: &Path) -> Result<(Vec<Id>, Vec<Id>), Fault> {
        let mut question = Question::of("fetch");
        for word in ["ofs-delta", "no-progress"] {
            question.line(word);
        }
        ask.wants.iter().for_each(|id| question.line(&format!("want {id}")));
        ask.shallow.iter().for_each(|id| question.line(&format!("shallow {id}")));
        if ask.depth == Depth::One {
            question.line("deepen 1");
        }
        if ask.files == Files::None {
            if !self.can_filter {
                return Err(Fault::Said("it does not leave files out (uploadpack.allowFilter)".to_string()));
            }
            question.line("filter blob:none");
        }
        ask.haves.iter().for_each(|id| question.line(&format!("have {id}")));
        question.line("done");
        // what the pieces themselves take is small beside the bytes in them
        let most = self.limits.pack + self.limits.pack / 1000 + (1 << 20);
        let opened = self.call(Method::Post(&question.sent()), "/git-upload-pack", most)?;
        self.refused(opened.status)?;
        let mut body = BufReader::with_capacity(LONGEST_PIECE, opened.body);
        let (mut shallow, mut whole, mut read) = (Vec::new(), Vec::new(), 0);
        let mut next = |body: &mut dyn Read, read: &mut u64| {
            self.left()?;
            let piece = piece(body).map_err(|e| self.broke(&e, *read, self.limits.pack))?;
            if let Piece::Data(data) = &piece {
                *read += data.len() as u64;
            }
            Ok::<Piece, Fault>(piece)
        };
        // the parts before the pack: each begins with its name and ends with `0001`
        loop {
            let head = text_of(next(&mut body, &mut read)?).map_err(|_| garbled("it has no pack"))?;
            if let Some(why) = head.strip_prefix("ERR ") {
                return Err(Fault::Said(plain_text(why.as_bytes(), 300)));
            }
            if head == "packfile" {
                break;
            }
            loop {
                match text_of(next(&mut body, &mut read)?) {
                    Ok(line) if head == "shallow-info" => match line.split_once(' ') {
                        Some(("shallow", id)) => shallow.push(Id::read(id).map_err(garbled)?),
                        Some(("unshallow", id)) => whole.push(Id::read(id).map_err(garbled)?),
                        _ => return Err(garbled("a line of shallow-info that is none")),
                    },
                    Ok(_) => {}
                    Err(Piece::Part) => break,
                    Err(_) => return Err(garbled("it ends before the pack")),
                }
            }
        }
        let mut file = fs::File::create_new(to).map_err(disk(to))?;
        let mut written = 0u64;
        loop {
            match next(&mut body, &mut read)? {
                Piece::Data(data) => match data.split_first() {
                    Some((1, bytes)) => {
                        written += bytes.len() as u64;
                        if written > self.limits.pack {
                            return Err(Fault::Over { limit: Limit::Pack, most: self.limits.pack });
                        }
                        file.write_all(bytes).map_err(disk(to))?;
                    }
                    // what git shows as `remote: Counting objects`
                    Some((2, _)) => {}
                    Some((3, why)) => return Err(Fault::Said(plain_text(why, 300))),
                    _ => return Err(garbled("a piece of the pack without its channel")),
                },
                Piece::Flush | Piece::End => return Ok((shallow, whole)),
                Piece::Part => return Err(garbled("the pack ends in its middle")),
            }
        }
    }

}

/// Reads the pack to its end, checks each object of it and writes its index: the pack and its index, in `folder`.
pub(crate) fn indexed(pack: &Path, folder: &Path, limits: &Limits, until: Instant) -> Result<(PathBuf, PathBuf), Fault> {
    let mut from = BufReader::new(fs::File::open(pack).map_err(disk(pack))?);
    let stop = AtomicBool::new(false);
    let options = gix_pack::bundle::write::Options { alloc_limit_bytes: Some(usize::try_from(limits.object).unwrap_or(usize::MAX)), ..Default::default() };
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Fault::TooLate(limits.time));
    }
    let done = std::thread::scope(|scope| {
        let (ended, waits) = std::sync::mpsc::channel::<()>();
        let stop = &stop;
        scope.spawn(move || {
            if waits.recv_timeout(left) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                stop.store(true, Ordering::Relaxed);
            }
        });
        // the thread above ends with this closure, because `ended` goes with it
        let _ended = ended;
        gix_pack::Bundle::write_to_directory(&mut from, Some(folder), &mut gix::progress::Discard, stop, None::<gix::odb::Handle>, KIND, options)
    });
    let done = done.map_err(|e| if stop.load(Ordering::Relaxed) { Fault::TooLate(limits.time) } else { garbled(e) })?;
    done.data_path.zip(done.index_path).ok_or_else(|| garbled("the pack is empty"))
}

/// Gives a pack and its index their place in the repository `into`.
pub(crate) fn placed(made: &(PathBuf, PathBuf), into: &Path, files: Files) -> Result<(), Fault> {
    let place = into.join("objects/pack");
    fs::create_dir_all(&place).map_err(disk(&place))?;
    let name = made.0.file_stem().unwrap_or_default().to_os_string();
    let to = |ending: &str| place.join(&name).with_extension(ending);
    if files == Files::None {
        // git leaves this mark at a pack from which files were left out: without it `git fsck` calls the repository damaged
        fs::write(to("promisor"), "").map_err(disk(&place))?;
    }
    // the pack before its index: git looks for the index and then opens the pack
    for (from, ending) in [(&made.0, "pack"), (&made.1, "idx")] {
        let to = to(ending);
        if !to.is_file() {
            fs::rename(from, &to).map_err(disk(&to))?;
        }
    }
    Ok(())
}

/// How much of the history comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// The commits that are named, without the ones before them.
    One,
    /// Everything that is not here.
    Whole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    All,
    /// The commits and the folders, without the content of the files.
    None,
}

/// What is asked for.
#[derive(Clone, Debug)]
pub struct Ask {
    /// One or more commits.
    pub wants: Vec<Id>,
    /// Commits that are here with all that belongs to them. The server leaves out what they have.
    pub haves: Vec<Id>,
    /// Those of the commits here whose history is cut ([`shallow_of`]).
    pub shallow: Vec<Id>,
    pub depth: Depth,
    pub files: Files,
}

/// What came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Got {
    pub objects: u32,
}

// ---------------------------------------------------------------------------------------------------------------
// what came, before it counts

/// A folder beside the objects for what is not judged yet. It goes with this value.
pub(crate) struct Incoming(pub(crate) PathBuf);

impl Incoming {
    pub(crate) fn below(objects: &Path) -> Result<Incoming, Fault> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |at| at.as_nanos());
        for number in 0..100 {
            // git takes a folder of this name away when it is old (`git gc`)
            let folder = objects.join(format!("tmp_objdir-incoming-azci-{}-{nanos}-{number}", std::process::id()));
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Incoming(folder)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(disk(&folder)(e)),
            }
        }
        Err(Fault::Disk { at: objects.to_path_buf(), why: "no free name for a folder".to_string() })
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        // drop: the way out after an error that the caller hears of, or a folder with the copy of a pack that has its place
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A file that cannot be read any more when the time is over: one small entry of a pack can unpack for hours.
struct Timed {
    file: fs::File,
    until: Instant,
}

impl Read for Timed {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if Instant::now() > self.until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.file.read(to)
    }
}

/// Goes through a pack once and unpacks each entry without keeping it, before anything takes memory for an object of it.
fn measured(pack: &Path, limits: &Limits, until: Instant) -> Result<(), Fault> {
    let from = BufReader::new(Timed { file: fs::File::open(pack).map_err(disk(pack))?, until });
    let broke = |e: gix::Error| if Instant::now() > until { Fault::TooLate(limits.time) } else { garbled(e) };
    let entries = input::BytesToEntriesIter::new_from_header(from, input::Mode::Verify, input::EntryDataMode::Ignore, KIND).map_err(broke)?;
    let count = entries.size_hint().0;
    if count > limits.objects as usize {
        return Err(Fault::Over { limit: Limit::Objects, most: u64::from(limits.objects) });
    }
    // where an entry begins, and how many differences lie under it
    let mut chains: HashMap<u64, u32> = HashMap::new();
    let mut unpacked = 0u64;
    for entry in entries {
        let entry = entry.map_err(broke)?;
        if entry.decompressed_size > limits.object {
            return Err(Fault::Over { limit: Limit::Object, most: limits.object });
        }
        unpacked = unpacked.saturating_add(entry.decompressed_size);
        if unpacked > limits.unpacked {
            return Err(Fault::Over { limit: Limit::Unpacked, most: limits.unpacked });
        }
        let chain = match entry.header {
            Header::Commit | Header::Tree | Header::Blob | Header::Tag => 0,
            Header::OfsDelta { base_distance } => {
                let base = Header::verified_base_pack_offset(entry.pack_offset, base_distance).and_then(|at| chains.get(&at));
                base.ok_or_else(|| garbled("a difference to an object that is not there"))? + 1
            }
            // azci asks for the other kind, and says that it has no pack in parts
            Header::RefDelta { .. } => return Err(garbled("a difference to an object that is named and not in the pack")),
        };
        if chain > limits.chain {
            return Err(Fault::Over { limit: Limit::Chain, most: u64::from(limits.chain) });
        }
        chains.insert(entry.pack_offset, chain);
    }
    Ok(())
}

/// The commits of a repository whose history is cut.
pub fn shallow_of(repository: &Path) -> Result<Vec<Id>, Fault> {
    let file = repository.join("shallow");
    match fs::read_to_string(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(disk(&file)(e)),
        Ok(text) => text.lines().map(|line| Id::read(line).map_err(|why| Fault::Disk { at: file.clone(), why: why.to_string() })).collect(),
    }
}

/// Adds the commits `more` to that list and takes `whole` from it.
pub(crate) fn shallow_with(repository: &Path, more: &[Id], whole: &[Id]) -> Result<(), Fault> {
    if more.is_empty() && whole.is_empty() {
        return Ok(());
    }
    let mut all = shallow_of(repository)?;
    all.extend(more);
    all.retain(|id| !whole.contains(id));
    all.sort();
    all.dedup();
    let (file, lock) = (repository.join("shallow"), repository.join("shallow.lock"));
    // the lock of git: its name is the one of the new file until that is whole
    let mut new = fs::File::create_new(&lock).map_err(disk(&lock))?;
    let text: String = all.iter().map(|id| format!("{id}\n")).collect();
    let placed = new.write_all(text.as_bytes()).and_then(|()| new.sync_all()).and_then(|()| {
        drop(new);
        fs::rename(&lock, &file)
    });
    placed.map_err(|e| {
        // drop: the caller hears of the first error
        let _ = fs::remove_file(&lock);
        disk(&file)(e)
    })
}

#[cfg(test)]
#[path = "git_wire_test.rs"]
pub(crate) mod tests;
