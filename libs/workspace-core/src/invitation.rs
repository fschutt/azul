//! An invitation into a workspace that several people share: what is in the link that somebody copies, sends or shows as a picture to scan.
//!
//! ```text
//! azlin://join/<the invitation>~
//! ```
//!
//! It says who invites whom into which workspace, where the shared list is, until when it works, and it carries the **key**: the bytes of the join code of the
//! space (`azlin_space_kit::Service::code_bytes`), which works once. Everything but the key is there to be read by the person who was invited, before the
//! yes: nobody has signed it, and it opens nothing.
//!
//! **No key of a storage is in it.** For a bucket it has the address of one sealed box there, which only the key opens. The address ends after seven days at
//! most, and the box is deleted when somebody has joined, when the invitation is taken back, and when it has ended. So a link that is found later opens
//! nothing.
//!
//! A link is mostly a part of a text ("Anna invites you ..."), and a mail program breaks long lines and puts a mark in front of them. So
//! [`Invitation::find`] takes the whole text, and the link says where it ends.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{admin_model::Role, words::Words};

/// What a link begins with, and the sign that it ends with.
pub static LINK: &str = "azlin://join/";
const END: char = '~';
/// The host part of the address: the app registers `azlin://join`.
pub static LINK_HOST: &str = "join";
/// How many bytes the key has.
pub const KEY_BYTES: usize = 48;
/// The longest text that is looked through for a link, and the longest link.
const TEXT_MAX: usize = 64 << 10;
const LINK_MAX: usize = 8 << 10;
/// The longest name, and the longest path or address, that is taken out of a link.
const NAME_MAX: usize = 120;
const PLACE_MAX: usize = 4 << 10;
const VERSION: u32 = 1;

/// Where the shared list is, for somebody who was not there yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meeting {
    /// A folder of a file server, as the computer of the inviting person names it.
    Folder(String),
    /// A bucket whose keys lie sealed at `box_url`, a drive called `name`.
    Bucket { name: String, box_url: String },
    /// A drive called `name` that the invited person has to have already.
    Drive { name: String },
}

/// See the head of the module.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    /// The name of the workspace; it can be empty.
    pub team: String,
    /// Who invites, and who is invited.
    pub by: String,
    pub name: String,
    pub role: Role,
    pub meeting: Meeting,
    /// The last second in which it works, since 1970.
    pub until: u64,
    pub key: Zeroizing<[u8; KEY_BYTES]>,
}

impl std::fmt::Debug for Invitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invitation").field("name", &self.name).field("role", &self.role).field("until", &self.until).finish_non_exhaustive()
    }
}

/// Why a text is no invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoInvitation {
    /// There is no link in it.
    NoLink,
    /// The link is not whole.
    Cut,
    /// It was made by a newer version of the app.
    Newer,
}

impl NoInvitation {
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            NoInvitation::NoLink => "azworkspace-invitation-no-link",
            NoInvitation::Cut => "azworkspace-invitation-cut",
            NoInvitation::Newer => "azworkspace-invitation-newer",
        })
    }
}

/// Whether an invitation still works, by the clock of this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lasts {
    Yes,
    Ended,
}

/// The invitation in the link. The names are short: a picture to scan has room for some six hundred signs.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    v: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    t: String,
    b: String,
    n: String,
    r: Role,
    u: u64,
    k: String,
    /// The folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    f: Option<String>,
    /// The name of the drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    d: Option<String>,
    /// The address of the sealed box, packed ([`pack`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x: Option<String>,
}

/// The parts that every signed address has, each as one sign. An address has none of these signs itself.
static PARTS: [(&str, &str); 9] = [
    ("https://", "\u{1}"),
    ("X-Amz-Algorithm=AWS4-HMAC-SHA256", "\u{2}"),
    ("&X-Amz-Credential=", "\u{3}"),
    ("%2Fs3%2Faws4_request", "\u{4}"),
    ("&X-Amz-Date=", "\u{5}"),
    ("&X-Amz-Expires=", "\u{6}"),
    ("&X-Amz-SignedHeaders=host", "\u{7}"),
    ("&X-Amz-Signature=", "\u{8}"),
    ("/AzWorkspace/", "\u{b}"),
];

fn pack(url: &str) -> String {
    PARTS.iter().fold(url.to_string(), |text, (part, sign)| text.replace(part, sign))
}

fn unpack(text: &str) -> String {
    PARTS.iter().fold(text.to_string(), |text, (part, sign)| text.replace(sign, part))
}

/// A text that somebody else wrote, for the eye: without signs that nobody sees or that turn the rest round, and no longer than `max`.
fn clean(text: &str, max: usize) -> String {
    let is_hidden = |c: char| c.is_control() || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    text.chars().filter(|c| !is_hidden(*c)).take(max).collect::<String>().trim().to_string()
}

impl Invitation {
    /// The link. It is a secret as long as the invitation works: it is shown, copied and handed on, and written into no log and no file.
    #[must_use]
    pub fn link(&self) -> Zeroizing<String> {
        let (f, d, x) = match &self.meeting {
            Meeting::Folder(path) => (Some(path.clone()), None, None),
            Meeting::Bucket { name, box_url } => (None, Some(name.clone()), Some(pack(box_url))),
            Meeting::Drive { name } => (None, Some(name.clone()), None),
        };
        let short = |name: &str| name.chars().take(NAME_MAX).collect::<String>();
        let wire = Wire { v: VERSION, t: short(&self.team), b: short(&self.by), n: short(&self.name), r: self.role, u: self.until, k: URL_SAFE_NO_PAD.encode(self.key.as_slice()), f, d, x };
        // drop: a struct of texts and numbers is written without an error
        let json = Zeroizing::new(serde_json::to_vec(&wire).unwrap_or_default());
        Zeroizing::new(format!("{LINK}{}{END}", URL_SAFE_NO_PAD.encode(json.as_slice())))
    }

    /// The invitation in `text`: a link, or a message with one in it.
    ///
    /// # Errors
    ///
    /// Why there is none.
    pub fn find(text: &str) -> Result<Invitation, NoInvitation> {
        let text = text.get(..TEXT_MAX).unwrap_or(text);
        let start = find_link(text).ok_or(NoInvitation::NoLink)?;
        let rest = text.get(start + LINK.len()..).unwrap_or_default();
        let is_letter = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        // whole up to its end sign, whatever a mail program put between; without the sign as far as it goes in one piece
        let body: Zeroizing<String> = Zeroizing::new(match rest.split_once(END) {
            Some((body, _)) if body.len() <= LINK_MAX => body.chars().filter(|c| !c.is_whitespace() && *c != '>').collect(),
            _ => rest.chars().take_while(is_letter).take(LINK_MAX).collect(),
        });
        let json = Zeroizing::new(URL_SAFE_NO_PAD.decode(body.as_bytes()).map_err(|_| NoInvitation::Cut)?);
        let version = serde_json::from_slice::<serde_json::Value>(&json).ok().and_then(|value| value.get("v")?.as_u64());
        if version.is_some_and(|version| version > u64::from(VERSION)) {
            return Err(NoInvitation::Newer);
        }
        let mut wire: Wire = serde_json::from_slice(&json).map_err(|_| NoInvitation::Cut)?;
        let letters = Zeroizing::new(std::mem::take(&mut wire.k));
        let bytes = Zeroizing::new(URL_SAFE_NO_PAD.decode(letters.as_bytes()).map_err(|_| NoInvitation::Cut)?);
        let key: [u8; KEY_BYTES] = bytes.as_slice().try_into().map_err(|_| NoInvitation::Cut)?;
        let meeting = match (wire.f, wire.d, wire.x) {
            (Some(path), None, None) => Meeting::Folder(clean(&path, PLACE_MAX)),
            (None, Some(name), None) => Meeting::Drive { name: clean(&name, NAME_MAX) },
            (None, Some(name), Some(packed)) => {
                let box_url = unpack(packed.get(..PLACE_MAX).unwrap_or(&packed));
                // the box is asked for with an address that somebody else wrote: nothing but a web server that proves who it is
                if !box_url.starts_with("https://") || box_url.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err(NoInvitation::Cut);
                }
                Meeting::Bucket { name: clean(&name, NAME_MAX), box_url }
            }
            _ => return Err(NoInvitation::Cut),
        };
        Ok(Invitation { team: clean(&wire.t, NAME_MAX), by: clean(&wire.b, NAME_MAX), name: clean(&wire.n, NAME_MAX), role: wire.r, meeting, until: wire.u, key: Zeroizing::new(key) })
    }

    /// Whether it still works at `now`. The list of the space decides; this only spares somebody the way there.
    #[must_use]
    pub fn lasts(&self, now: u64) -> Lasts {
        if now > self.until { Lasts::Ended } else { Lasts::Yes }
    }
}

/// Where the link begins in `text`. The scheme may be in capitals, as an address may.
fn find_link(text: &str) -> Option<usize> {
    text.to_ascii_lowercase().find(LINK)
}

#[cfg(test)]
#[path = "invitation_test.rs"]
mod invitation_test;
