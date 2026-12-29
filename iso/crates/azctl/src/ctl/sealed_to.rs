//! Who can open the files of the secrets repo, as this computer knows it.
//!
//! The repo names them in a list ([`LIST`]): each line holds the public keys of one computer, and
//! every file is sealed for all lines. Whoever can push to the repo's remote can also write into the
//! list. Example: he adds a line with his own key, the operator stores a new Cloudflare token with
//! `azctl secrets set`, and the token opens for him too. The daily exports of the control database
//! are sealed for the same list.
//!
//! So this computer keeps the list that counted here the last time, in a file of its configuration
//! folder ([`KEPT`]) that no push reaches. A list that differs from it seals no file until the
//! operator has looked at it: `azctl secrets recipients` shows it, and `azctl secrets
//! accept-recipients` takes the one whose fingerprint he names. What azctl itself changes here
//! (`add-recipient`, `remove-recipient`, `rotate identity`) counts at once. A computer that has kept
//! no list yet takes one that names its own key alone.
//!
//! [`Accepted`] is the only thing that seals a file, and only this module makes one.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use azlin_proto::sealed_file::Recipients;
use serde::{Deserialize, Serialize};

use super::config;
use super::look;
use super::out;
use super::secrets::{self, Identity};

/// The file of the list in the repo.
pub const LIST: &str = ".age-recipients";

/// The file in the configuration folder of this computer with the list that counts here.
const KEPT: &str = "secrets-recipients.json";

/// One computer of the list: the public keys of its line, sorted, with a space between two.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String")]
struct Member(String);

impl From<String> for Member {
    fn from(line: String) -> Member {
        Member::of(&line)
    }
}

impl Member {
    fn of(line: &str) -> Member {
        let keys: BTreeSet<&str> = line.split_whitespace().collect();
        Member(keys.into_iter().collect::<Vec<_>>().join(" "))
    }

    fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.split(' ')
    }

    fn has(&self, key: &str) -> bool {
        self.keys().any(|k| k == key)
    }

    /// Whether every key of the line is one of `own`. A line with a key of ours and a second key of
    /// somebody else is not ours.
    fn is(&self, own: &Identity) -> bool {
        self.keys().all(|k| own.has_public(k))
    }

    /// What a person compares: a strong key alone has more than 2000 characters.
    fn fingerprint(&self) -> String {
        fingerprint("azlin recipient v1", [self])
    }
}

fn fingerprint<'a>(what: &str, members: impl IntoIterator<Item = &'a Member>) -> String {
    let mut text = what.to_string();
    for m in members {
        text.push('\n');
        text.push_str(&m.0);
    }
    azlin_proto::hex(&azlin_proto::sha256(text.as_bytes()))
}

type Members = BTreeSet<Member>;

/// Whether a line of the list names computers; an empty line and a comment do not.
fn names_keys(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && !line.starts_with('#')
}

/// The list as it stands in the repo, whoever wrote it. It seals no file.
#[derive(Debug, Clone)]
pub struct Listed {
    text: String,
    members: Members,
    to: Recipients,
}

impl Listed {
    /// The list of `repo`; an empty one when the file is not there (a new repo).
    ///
    /// # Errors
    /// The file is there and does not read, or a line of it is no key. Read as empty, it would be
    /// written again with this computer's key alone, and every other computer locked out (K5-7).
    pub fn read(repo: &Path) -> anyhow::Result<Listed> {
        let path = repo.join(LIST);
        match std::fs::read_to_string(&path) {
            Ok(text) => Listed::parse(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Listed::parse(String::new()),
            Err(e) => Err(anyhow::anyhow!(
                "{}: {e}; nothing was changed",
                path.display()
            )),
        }
    }

    fn parse(text: String) -> anyhow::Result<Listed> {
        let to = Recipients::parse(text.lines())?;
        let lines = text.lines().filter(|l| names_keys(l));
        let members = lines.map(Member::of).collect();
        Ok(Listed { text, members, to })
    }

    /// How many computers it names.
    pub fn count(&self) -> usize {
        self.members.len()
    }

    /// What the operator compares between two computers. The order of the lines and the comments
    /// make no difference.
    pub fn fingerprint(&self) -> String {
        fingerprint("azlin recipients v1", &self.members)
    }

    /// Its lines without the empty ones and the comments, in their order.
    fn lines(&self) -> impl Iterator<Item = &str> {
        self.text.lines().filter(|l| names_keys(l)).map(str::trim)
    }

    /// The list with a line for `key`, unless a line names it already.
    fn with(&self, key: &str) -> anyhow::Result<Listed> {
        let named = Member::of(key);
        if self.members.contains(&named) || self.members.iter().any(|m| m.has(key)) {
            return Ok(self.clone());
        }
        let end = if self.text.is_empty() || self.text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        // a list no file can be sealed for is refused before the repo names it
        Listed::parse(format!("{}{end}{key}\n", self.text))
    }

    /// The list without the lines that name `key`.
    fn without(&self, key: &str) -> anyhow::Result<Listed> {
        let kept = self
            .text
            .lines()
            .filter(|l| !names_keys(l) || !Member::of(l).has(key));
        Listed::parse(kept.map(|l| format!("{l}\n")).collect())
    }

    /// How the list stands to the lines `counting` here.
    fn against(self, counting: &Members, since: Since) -> Standing {
        if self.members == *counting {
            return Standing::Counts(Accepted(self));
        }
        let of = |a: &Members, b: &Members| a.difference(b).cloned().collect();
        Standing::Differs(Differs {
            came: of(&self.members, counting),
            gone: of(counting, &self.members),
            listed: self,
            since,
        })
    }

    /// How the list stands to what this computer knows.
    fn standing(self, knows: &Knows) -> Standing {
        let counting = knows.counting(&self);
        self.against(&counting, knows.since())
    }
}

/// What this computer goes by when it looks at a list.
pub enum Knows {
    /// The list that counted here the last time.
    List(Kept),
    /// No list yet: this key of its own, which counts.
    Own(Identity),
    /// No list and no key.
    Neither,
}

/// The list this computer keeps ([`KEPT`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    computers: Members,
}

/// Whether this computer has a list to compare with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    FirstLook,
    Kept,
}

impl Knows {
    /// What this computer knows.
    ///
    /// # Errors
    /// The kept list or the keychain could not be read: who counts is not known then.
    pub fn here() -> anyhow::Result<Knows> {
        let path = kept_path();
        if let Some(bytes) = look::read_if_there(&path)? {
            let kept: Kept = serde_json::from_slice(&bytes).map_err(|e| {
                out::err(
                    out::FAILED,
                    format!(
                        "{}: {e}. The file says for whom this computer seals secrets. Put it back from a copy of the configuration folder; without the file, `azctl secrets accept-recipients` asks for the list again",
                        path.display()
                    ),
                )
            })?;
            return Ok(Knows::List(kept));
        }
        Ok(match secrets::stored_identity()? {
            Some(own) => Knows::Own(own),
            None => Knows::Neither,
        })
    }

    /// The members that count when the repo names `listed`.
    fn counting(&self, listed: &Listed) -> Members {
        match self {
            Knows::List(kept) => kept.computers.clone(),
            Knows::Own(own) => {
                let ours: Members = listed
                    .members
                    .iter()
                    .filter(|m| m.is(own))
                    .cloned()
                    .collect();
                // a list without this computer would seal files that it cannot open again
                if ours.is_empty() {
                    Members::from([Member::of(&own.public())])
                } else {
                    ours
                }
            }
            Knows::Neither => Members::new(),
        }
    }

    fn since(&self) -> Since {
        match self {
            Knows::List(_) => Since::Kept,
            Knows::Own(_) | Knows::Neither => Since::FirstLook,
        }
    }
}

fn kept_path() -> PathBuf {
    config::config_dir().join(KEPT)
}

fn keep(computers: &Members) -> anyhow::Result<()> {
    let kept = Kept {
        computers: computers.clone(),
    };
    config::write_private(&kept_path(), &serde_json::to_vec_pretty(&kept)?)
}

/// How a list stands to what this computer knows.
pub enum Standing {
    Counts(Accepted),
    Differs(Differs),
}

/// A list that does not count here, and what is different in it.
pub struct Differs {
    listed: Listed,
    since: Since,
    came: Vec<Member>,
    gone: Vec<Member>,
}

impl Differs {
    /// What the operator reads instead of a sealed file.
    fn refusal(&self) -> anyhow::Error {
        let list = self.listed.fingerprint();
        let some = |members: &[Member]| {
            let each: Vec<String> = members.iter().map(Member::fingerprint).collect();
            if each.is_empty() {
                "none".to_string()
            } else {
                each.join(", ")
            }
        };
        let (came, gone) = (some(&self.came), some(&self.gone));
        let compare = format!(
            "`azctl secrets recipients` on a computer that made this list shows the fingerprint {list} and says that it counts there. Then, here: `azctl secrets accept-recipients {list}`"
        );
        out::err(
            out::REFUSED,
            match self.since {
                Since::FirstLook => format!(
                    "the secrets repo is sealed for computers that this one has not accepted yet (fingerprints: {came}; missing: {gone}). {compare}. No file was sealed"
                ),
                Since::Kept => format!(
                    "the list of the computers that open the secrets repo was changed, and not by azctl on this computer (new, by fingerprint: {came}; gone: {gone}). If you did it on another computer: {compare}. If you did not, somebody else can write to the repo: take that access away and undo his commit. No file was sealed"
                ),
            },
        )
    }
}

/// A list that counts on this computer: files are sealed for it.
#[derive(Debug, Clone)]
pub struct Accepted(Listed);

impl Accepted {
    /// The list of `repo`, if it counts for a computer that `knows` this.
    ///
    /// # Errors
    /// It does not (`refused`), it names nobody, or it does not read.
    pub fn of(repo: &Path, knows: &Knows) -> anyhow::Result<Accepted> {
        Accepted::taken(Listed::read(repo)?.standing(knows))
    }

    fn taken(standing: Standing) -> anyhow::Result<Accepted> {
        match standing {
            Standing::Counts(list) if list.0.members.is_empty() => Err(out::err(
                out::REFUSED,
                "the secrets repo names no recipient: its files and the servers' exports would open for nobody",
            )),
            Standing::Counts(list) => Ok(list),
            Standing::Differs(differs) => Err(differs.refusal()),
        }
    }

    /// The list of `repo` with `key`, which the operator named; [`Accepted::keep`] writes it. Another
    /// key that somebody added is refused with it.
    ///
    /// # Errors
    /// As for [`Accepted::of`]; the list would hold keys that no file can be sealed for together.
    pub fn adding(repo: &Path, key: &str) -> anyhow::Result<Accepted> {
        let knows = Knows::here()?;
        let listed = Listed::read(repo)?;
        let mut counting = knows.counting(&listed);
        if !counting.iter().any(|m| m.has(key)) {
            counting.insert(Member::of(key));
        }
        Accepted::taken(listed.with(key)?.against(&counting, knows.since()))
    }

    /// The list of `repo` without `key`; [`Accepted::keep`] writes it.
    ///
    /// # Errors
    /// `not_found` for a key that is not on it; `refused` for the last one and for this computer's
    /// own; else as for [`Accepted::of`].
    pub fn removing(repo: &Path, key: &str) -> anyhow::Result<Accepted> {
        let knows = Knows::here()?;
        let listed = Listed::read(repo)?;
        let rest = listed.without(key)?;
        if rest.members == listed.members {
            return Err(out::err(
                out::NOT_FOUND,
                format!("{key} is not a recipient of this secrets repo; nothing was changed"),
            ));
        }
        if rest.members.is_empty() {
            return Err(out::err(
                out::REFUSED,
                "it is the last recipient: the files would open for nobody; add the key that takes its place first (`azctl secrets add-recipient`). Nothing was changed",
            ));
        }
        let own = secrets::identity()?;
        let gone = listed.members.difference(&rest.members);
        if gone.flat_map(Member::keys).any(|k| own.has_public(k)) {
            return Err(out::err(
                out::REFUSED,
                "that is this computer's own key: the files would no longer open here. Remove it from a computer whose key stays (`azctl secrets remove-recipient`). Nothing was changed",
            ));
        }
        let mut counting = knows.counting(&listed);
        counting.retain(|m| !m.has(key));
        Accepted::taken(rest.against(&counting, knows.since()))
    }

    /// This list with the strong key of `own`, this computer's identity, on its line. Once every line has a
    /// strong key the age keys leave the list. [`Accepted::keep`] writes it.
    ///
    /// # Errors
    /// The list does not name this computer.
    pub fn with_strong(&self, own: &Identity) -> anyhow::Result<Accepted> {
        let strong = own.public();
        let mut lines: Vec<String> = Vec::new();
        let mut named = false;
        for line in self.0.text.lines() {
            let ours = names_keys(line) && line.split_whitespace().any(|k| own.has_public(k));
            named |= ours;
            lines.push(if ours && !Member::of(line).has(&strong) {
                format!("{} {strong}", line.trim())
            } else {
                line.to_string()
            });
        }
        anyhow::ensure!(
            named,
            "this computer is no recipient of the secrets repo: another one adds {strong} with `azctl secrets add-recipient`"
        );
        let text = |lines: &[String]| lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        let next = Listed::parse(text(&lines))?;
        if !matches!(next.to, Recipients::Strong(_)) {
            return Ok(Accepted(next));
        }
        for line in lines.iter_mut().filter(|l| names_keys(l)) {
            let strong = line
                .split_whitespace()
                .filter(|k| azlin_proto::keys::is_strong(k));
            *line = strong.collect::<Vec<_>>().join(" ");
        }
        Ok(Accepted(Listed::parse(text(&lines))?))
    }

    /// From now on this list counts here, and `repo` names it. The computer's own list comes first: a
    /// run that stops between the two is finished by the same command again.
    pub fn keep(&self, repo: &Path) -> anyhow::Result<()> {
        keep(&self.0.members)?;
        self.0.write(repo)
    }

    /// `plain` for every key of the list: a sealed file, or an armored age file while one computer has
    /// only an age key.
    pub fn seal(&self, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
        let sealed = self.0.to.seal(plain)?;
        if self.is_strong() {
            return Ok(sealed);
        }
        let mut out = Vec::new();
        let mut armored =
            age::armor::ArmoredWriter::wrap_output(&mut out, age::armor::Format::AsciiArmor)?;
        armored.write_all(&sealed)?;
        armored.finish()?;
        Ok(out)
    }

    /// Whether every computer of the list has a strong key.
    pub fn is_strong(&self) -> bool {
        matches!(self.0.to, Recipients::Strong(_))
    }

    /// Its lines: what a server seals its daily export for (node.toml's `[offsite] recipients`).
    pub fn lines(&self) -> Vec<String> {
        self.0.lines().map(String::from).collect()
    }

    /// How many computers besides that of `own` have only an age key.
    pub fn others_without_strong(&self, own: &Identity) -> usize {
        let others = self.0.members.iter().filter(|m| {
            !m.keys()
                .any(|k| own.has_public(k) || azlin_proto::keys::is_strong(k))
        });
        others.count()
    }

    pub fn fingerprint(&self) -> String {
        self.0.fingerprint()
    }
}

impl Listed {
    fn write(&self, repo: &Path) -> anyhow::Result<()> {
        let path = repo.join(LIST);
        if look::read_if_there(&path)?.as_deref() == Some(self.text.as_bytes()) {
            return Ok(());
        }
        secrets::replace(&path, self.text.as_bytes())
    }
}

/// `secrets init` on a computer with the public key `key`: puts it on the list of `repo`. The list
/// counts here when the key is the only one on it. In a repo of other computers the line asks for the access,
/// and the list waits for `accept-recipients`.
///
/// # Errors
/// The list is another one than the one that counted here: the key is not written into it.
pub fn join(repo: &Path, key: &str, knows: &Knows) -> anyhow::Result<Standing> {
    let listed = Listed::read(repo)?.with(key)?;
    let standing = listed.clone().standing(knows);
    match &standing {
        Standing::Differs(differs) if differs.since == Since::Kept => Err(differs.refusal()),
        Standing::Counts(_) | Standing::Differs(_) => {
            listed.write(repo)?;
            Ok(standing)
        }
    }
}

/// `secrets accept-recipients`: the list of `repo` counts here from now on, if it still has the
/// `fingerprint` that the operator compared.
///
/// # Errors
/// `refused` when the list is another one, and when it does not name this computer: it could not open
/// again what it seals.
pub fn accept(repo: &Path, fingerprint: &str) -> anyhow::Result<()> {
    let listed = Listed::read(repo)?;
    let is = listed.fingerprint();
    if is != fingerprint.trim() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the list in the secrets repo has the fingerprint {is}, not the one you named: look at it again with `azctl secrets recipients`. Nothing was accepted"
            ),
        ));
    }
    let own = secrets::identity()?;
    if !listed.members.iter().any(|m| m.is(&own)) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the list has no line for this computer, so it could not open again what it seals. On a computer of the list: `azctl secrets add-recipient {}`. Nothing was accepted",
                own.public()
            ),
        ));
    }
    keep(&listed.members)
}

/// What a line of the list is for this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Line {
    /// Its own.
    ThisComputer,
    /// It counts here.
    Accepted,
    /// It does not count here.
    New,
    /// It counted here, and the list does not have it any more.
    Gone,
}

/// Whether files are sealed for the list here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Accepted,
    /// This computer has not accepted a list yet.
    Waiting,
    /// It is another list than the one that was accepted here.
    Changed,
}

/// One line in the answer of `azctl secrets recipients`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub fingerprint: String,
    pub line: Line,
}

/// The answer of `azctl secrets recipients`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    pub fingerprint: String,
    pub state: State,
    pub computers: Vec<Shown>,
}

/// The list of `repo` as it stands to what this computer knows.
///
/// # Errors
/// The list, the kept one or the keychain could not be read.
pub fn show(repo: &Path) -> anyhow::Result<Answer> {
    let knows = Knows::here()?;
    let own = secrets::stored_identity()?;
    let listed = Listed::read(repo)?;
    let is_own = |m: &Member| own.as_ref().is_some_and(|own| m.is(own));
    let mut computers: Vec<Shown> = Vec::new();
    let mut add = |members: &mut dyn Iterator<Item = &Member>, line: &dyn Fn(&Member) -> Line| {
        computers.extend(members.map(|m| Shown {
            fingerprint: m.fingerprint(),
            line: line(m),
        }));
    };
    let fingerprint = listed.fingerprint();
    let state = match listed.standing(&knows) {
        Standing::Counts(list) => {
            add(&mut list.0.members.iter(), &|m| {
                if is_own(m) {
                    Line::ThisComputer
                } else {
                    Line::Accepted
                }
            });
            State::Accepted
        }
        Standing::Differs(d) => {
            add(&mut d.listed.members.iter(), &|m| {
                if d.came.contains(m) {
                    Line::New
                } else if is_own(m) {
                    Line::ThisComputer
                } else {
                    Line::Accepted
                }
            });
            add(&mut d.gone.iter(), &|_| Line::Gone);
            match d.since {
                Since::FirstLook => State::Waiting,
                Since::Kept => State::Changed,
            }
        }
    };
    Ok(Answer {
        fingerprint,
        state,
        computers,
    })
}

impl Answer {
    /// The answer as text.
    #[must_use]
    pub fn text(&self) -> String {
        let list = &self.fingerprint;
        let state = match self.state {
            State::Accepted => "it counts on this computer".to_string(),
            State::Waiting => format!(
                "not accepted on this computer yet: compare the fingerprint with a computer where it counts, then `azctl secrets accept-recipients {list}`"
            ),
            State::Changed => format!(
                "CHANGED, and not by azctl on this computer: no file is sealed for it. If a computer of yours shows the same fingerprint and says that it counts there: `azctl secrets accept-recipients {list}`"
            ),
        };
        let mut text = format!("list {list}\n{state}\n");
        for c in &self.computers {
            let line = match c.line {
                Line::ThisComputer => "this computer",
                Line::Accepted => "accepted",
                Line::New => "new, not accepted here",
                Line::Gone => "accepted here, and gone from the list",
            };
            text.push_str(&format!("  {}  {line}\n", c.fingerprint));
        }
        text
    }
}

#[cfg(test)]
#[path = "sealed_to_tests.rs"]
mod tests;
