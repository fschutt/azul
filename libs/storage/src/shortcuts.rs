//! Shortcut files that name another computer.
//!
//! The Explorer of Windows draws the icons of a folder that somebody looks at. When the icon or the target of a shortcut is on another computer
//! (`\\files\team\a.ico`), Windows signs in there by itself, and that computer gets what it needs to guess the password. Everybody who writes to a shared
//! drive could put such a file on the computers of the others. So whatever brings a file of a drive to this computer looks into a shortcut first: the sync, a
//! copy, `azdrive get`.

use std::{fmt, io::Read, net::Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::names;

/// The most bytes of a shortcut that are looked at. A real one has a few kB.
pub const LOOK_BYTES: u64 = 256 * 1024;

/// The most characters that the name of a computer has.
const NAME_CHARS: usize = 253;

const SEPARATORS: [char; 2] = ['\\', '/'];

/// What ends the name of a computer, besides a separator. Every other sign belongs to it, because Windows reads on. Example:
/// `localhost\u{3002}evil.example` is a computer of `evil.example`: this full stop of Japanese texts counts as a dot in the name of a computer.
const ENDS: [char; 4] = ['\0', '"', '<', '>'];
/// The end of a line ends a name as well, but for `.library-ms`: an address there goes on in the next line.
const LINE_ENDS: [char; 2] = ['\r', '\n'];

/// How a shortcut is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `.lnk`: binary, with texts of one or two bytes for each character.
    Link,
    /// `.url`, `.website` and `.scf`: lines with a key and a value.
    Lines,
    /// `.library-ms` and `.searchConnector-ms`.
    Xml,
}

impl Kind {
    /// The kind of a file with this name, when Windows loads an icon or a target for it by itself.
    #[must_use]
    pub fn of(name: &str) -> Option<Kind> {
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "lnk" => Some(Kind::Link),
            "url" | "website" | "scf" => Some(Kind::Lines),
            "library-ms" | "searchconnector-ms" => Some(Kind::Xml),
            _ => None,
        }
    }
}

/// Where a shortcut leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leads {
    /// To this computer, to a server of the team, or to a page in the web.
    Here,
    /// To this computer in the network.
    To(String),
    /// It is too large, or written in a way that this look does not read.
    Unclear,
}

impl Leads {
    /// Why the file is not written, as a sentence.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        match self {
            Leads::Here => None,
            Leads::To(host) => Some(format!("this shortcut leads to the computer \"{}\", and Windows would sign in there by itself", names::escaped(host))),
            Leads::Unclear => Some(String::from("nobody can say where this shortcut leads, and Windows could sign in there by itself")),
        }
    }
}

/// The name of a file server, in lower case.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerName(String);

/// Why a text is no name of a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoServer {
    Empty,
    TooLong,
    /// It has this character.
    Character(char),
}

impl fmt::Display for NoServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoServer::Empty => f.write_str("the name of the server is empty"),
            NoServer::TooLong => write!(f, "the name of a server has at most {NAME_CHARS} characters"),
            NoServer::Character(c) => write!(f, "the name of a server has no {c:?}"),
        }
    }
}

impl ServerName {
    /// `files`, `files.example.org` or `192.168.1.5`, also as `\\files`.
    ///
    /// # Errors
    ///
    /// [`NoServer`], for example for `files/team`.
    pub fn parse(text: &str) -> Result<ServerName, NoServer> {
        let text = text.trim();
        let name = text.strip_prefix("\\\\").unwrap_or(text).trim_end_matches('.').to_lowercase();
        if name.is_empty() {
            return Err(NoServer::Empty);
        }
        if name.chars().count() > NAME_CHARS {
            return Err(NoServer::TooLong);
        }
        match name.chars().find(|c| !c.is_alphanumeric() && !matches!(c, '-' | '.' | '_')) {
            Some(c) => Err(NoServer::Character(c)),
            None => Ok(ServerName(name)),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ServerName {
    type Error = String;

    fn try_from(text: String) -> Result<ServerName, String> {
        ServerName::parse(&text).map_err(|why| why.to_string())
    }
}

impl From<ServerName> for String {
    fn from(name: ServerName) -> String {
        name.0
    }
}

/// The file servers of the team: a shortcut to one of them is written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileServers(pub Vec<ServerName>);

impl fmt::Display for FileServers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, server) in self.0.iter().enumerate() {
            write!(f, "{}{}", if at == 0 { "" } else { ", " }, server.as_str())?;
        }
        Ok(())
    }
}

impl FileServers {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The names in a line that somebody typed, with commas or spaces between them.
    ///
    /// # Errors
    ///
    /// [`NoServer`] for the first that is no name of a server.
    pub fn parse(line: &str) -> Result<FileServers, NoServer> {
        line.split([',', ';', ' ']).filter(|name| !name.is_empty()).map(ServerName::parse).collect::<Result<_, _>>().map(FileServers)
    }

    /// Whether `host` is one of them, also over WebDAV (`files@SSL`, `files@8443`).
    fn has(&self, host: &str) -> bool {
        let host = host.to_lowercase();
        let (name, web) = host.split_once('@').unwrap_or((&host, ""));
        let is_web = web.split('@').all(|part| part == "ssl" || part.bytes().all(|b| b.is_ascii_digit()));
        is_web && self.0.iter().any(|server| server.0 == name.trim_end_matches('.'))
    }
}

/// Where the shortcut `bytes` leads.
#[must_use]
pub fn leads(kind: Kind, bytes: &[u8], ours: &FileServers) -> Leads {
    if bytes.len() as u64 > LOOK_BYTES || !is_readable(kind, bytes) {
        return Leads::Unclear;
    }
    // A text of two bytes for each character can begin at each byte of a `.lnk`
    let texts = [narrow(bytes), wide(bytes), wide(bytes.get(1..).unwrap_or_default())];
    let found = texts.iter().find_map(|text| match kind {
        Kind::Link | Kind::Xml => first_host(kind, text, ours),
        // A page in the web is opened by a browser, and its address may have `//` anywhere. Nobody knows which control characters end a line for
        // Windows, so each line is looked at as a whole, and what comes after such a character once more.
        Kind::Lines => {
            let lines = text.split(['\0', '\r', '\n']).chain(text.split(char::is_control));
            lines.filter(|line| !is_web_address(line)).find_map(|line| first_host(kind, line, ours))
        }
    });
    found.map_or(Leads::Here, Leads::To)
}

/// Whether the file `body` of a drive may get the name `name` on this computer, asked right before it gets it.
///
/// # Errors
///
/// Why it stays on the drive, as a sentence.
pub fn can_come(name: &str, body: &mut dyn Read, ours: &FileServers) -> Result<(), String> {
    let Some(kind) = Kind::of(name) else { return Ok(()) };
    let mut bytes = Vec::new();
    let found = match body.take(LOOK_BYTES + 1).read_to_end(&mut bytes) {
        Ok(_) => leads(kind, &bytes, ours),
        Err(_) => Leads::Unclear,
    };
    found.refusal().map_or(Ok(()), |why| Err(format!("{why}. It stays on the drive")))
}

/// Whether this look sees every name that Windows sees in the file.
fn is_readable(kind: Kind, bytes: &[u8]) -> bool {
    match kind {
        Kind::Link => true,
        // The section `InternetShortcut.W` has its values in UTF-7: `+AFwAXA-files` for `\\files`
        Kind::Lines => {
            !bytes.starts_with(&[0xFE, 0xFF])
                && ![narrow(bytes), wide(bytes)].iter().any(|text| text.to_ascii_lowercase().contains("internetshortcut.w"))
        }
        // `&#92;`, a comment or an own entity can stand between the two `\`
        Kind::Xml => std::str::from_utf8(bytes).is_ok_and(|text| {
            let text = text.to_ascii_lowercase();
            let encoding = text.split_once("encoding").map_or("utf-8", |(_, after)| after.trim_start_matches(['=', '"', '\'', ' ']));
            !["\0", "&#", "<!"].iter().any(|sign| text.contains(sign)) && encoding.starts_with("utf-8")
        }),
    }
}

fn narrow(bytes: &[u8]) -> String {
    std::str::from_utf8(bytes).map_or_else(|_| bytes.iter().map(|byte| char::from(*byte)).collect(), str::to_string)
}

fn wide(bytes: &[u8]) -> String {
    let units = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

fn is_web_address(line: &str) -> bool {
    let value = line.split_once('=').map_or("", |(_, value)| value).trim_start().to_ascii_lowercase();
    value.starts_with("http://") || value.starts_with("https://")
}

/// The first computer in `text` that is neither this one nor one of `ours`.
fn first_host(kind: Kind, text: &str, ours: &FileServers) -> Option<String> {
    // `file:%5C%5Cfiles` is `file:\\files`
    let text = text.replace("%5C", "\\").replace("%5c", "\\").replace("%2F", "/").replace("%2f", "/");
    let mut rest = text.as_str();
    while let Some(at) = rest.find(SEPARATORS) {
        let (before, from) = rest.split_at(at);
        let after = from.trim_start_matches(SEPARATORS);
        let run = &from[..from.len() - after.len()];
        let host = host_at(kind, before, run, after).filter(|host| !is_this_computer(host) && !ours.has(host));
        if let Some(host) = host {
            return Some(host.chars().take(NAME_CHARS).collect());
        }
        rest = after;
    }
    None
}

fn is_this_computer(host: &str) -> bool {
    // `127.example.org` is a name, and whoever owns it says which computer it is
    host.eq_ignore_ascii_case("localhost") || host.parse::<Ipv4Addr>().is_ok_and(|address| address.is_loopback())
}

/// The computer that a way names where the separators `run` stand between `before` and `after`.
fn host_at<'a>(kind: Kind, before: &str, run: &str, after: &'a str) -> Option<&'a str> {
    let ends = |c: char| SEPARATORS.contains(&c) || ENDS.contains(&c) || kind != Kind::Xml && LINE_ENDS.contains(&c);
    let (host, then) = after.split_at(after.find(ends).unwrap_or(after.len()));
    // The space in front of `</url>` is the layout of the file.
    let host = if then.starts_with('<') { host.trim_ascii_end() } else { host };
    // Windows writes `㎎㏌` as `mgin` before it asks for the computer, so each sign that is not of ASCII counts as a letter.
    let is_name = host.contains(|c: char| c.is_ascii_alphanumeric() || !c.is_ascii());
    let two = run.len() >= 2;
    // `\\?\UNC\files\team`
    if before.eq_ignore_ascii_case("unc") {
        return Some(host).filter(|_| is_name);
    }
    // `\\?\C:\a`, `\??\C:\a`, `\\.\pipe\a`: a name of the system, and only a disk is known to be here
    let device = if before.ends_with("??") {
        Some(after)
    } else {
        after.strip_prefix(['?', '.']).filter(|way| two && way.starts_with(SEPARATORS)).map(|way| way.trim_start_matches(SEPARATORS))
    };
    if let Some(way) = device {
        let first = way.split(SEPARATORS).next().unwrap_or_default();
        let is_disk = first.ends_with(':') || first.to_ascii_lowercase().starts_with("volume{");
        // The computer after `UNC` is looked at next
        return Some(first).filter(|first| !is_disk && !first.eq_ignore_ascii_case("unc"));
    }
    let is_file = before.len() >= 5 && before.get(before.len() - 5..).is_some_and(|end| end.eq_ignore_ascii_case("file:"));
    let scheme = before.strip_suffix(':').map(|name| name.chars().rev().take_while(char::is_ascii_alphanumeric).count());
    let leads_out = if is_file {
        // `file:///C:/a` is on this computer, `file:////files/team` is not
        run.len() == 2 || run.len() > 3
    } else {
        match scheme {
            // `C:\\a`
            Some(1) => false,
            // `https://example.org` signs in nowhere
            Some(_) => two && run.contains('\\'),
            // `docs\\a` is a way below a folder. In a `.lnk` the byte before a text is its length.
            None if kind != Kind::Link && before.ends_with(char::is_alphanumeric) => false,
            // `//nologo C:\a.vbs` is an option of a program, which only a `.lnk` has, and `//files/team` a way
            None => two && (run.contains('\\') || then.starts_with(SEPARATORS) && !(kind == Kind::Link && host.contains(' '))),
        }
    };
    let is_drive = matches!(host.as_bytes(), [_, b':' | b'|']) && then.starts_with(SEPARATORS);
    Some(host).filter(|_| leads_out && is_name && !is_drive)
}

#[cfg(test)]
#[path = "shortcuts_test.rs"]
mod tests;
