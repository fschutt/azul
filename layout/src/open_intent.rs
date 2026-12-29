//! What an Android intent that reached the app asks for, decided without the platform.
//!
//! The shell reads a few strings off the `Intent` (its action, type, data, the URIs of `EXTRA_STREAM` and of its `ClipData`, the
//! text of `EXTRA_TEXT`, its flags) and [`classify`] turns them into the plan the worker carries out: which of them are files
//! to copy, which are links, which is a text, what the sender wants done, and whether it granted the app anything that outlives
//! the activity (a persistable grant) or a write. A launch from the launcher (`ACTION_MAIN`) is not an open request.
//!
//! The app opens the files with its own rights, so an address that another app could not open itself is refused: a path
//! (`file:///data/data/<our package>/files/keys`) and our own providers (`content://<our package>.azul.share/...`).

use alloc::{string::String, vec::Vec};

use azul_core::open_files::{OpenAction, MAX_ITEMS as MAX_ITEMS_PER_REQUEST};

use crate::managers::share_area::percent_decode;

/// `Intent.FLAG_GRANT_READ_URI_PERMISSION`.
pub const FLAG_GRANT_READ_URI_PERMISSION: i32 = 0x1;
/// `Intent.FLAG_GRANT_WRITE_URI_PERMISSION`.
pub const FLAG_GRANT_WRITE_URI_PERMISSION: i32 = 0x2;
/// `Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION`.
pub const FLAG_GRANT_PERSISTABLE_URI_PERMISSION: i32 = 0x40;

/// The fields of an `Intent` the classifier reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntentInfo {
    /// `getAction()`; empty when null.
    pub action: String,
    /// `getType()`; empty when null.
    pub mime: String,
    /// `getDataString()`.
    pub data: Option<String>,
    /// `EXTRA_STREAM`: the one URI of a `SEND`, the list of a `SEND_MULTIPLE`.
    pub streams: Vec<String>,
    /// The URIs of the intent's `ClipData`.
    pub clip_uris: Vec<String>,
    /// `EXTRA_TEXT`.
    pub text: Option<String>,
    /// `getFlags()`.
    pub flags: i32,
}

/// The package name of this app, never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnPackage(String);

impl OwnPackage {
    /// `None` for an empty name: without it our own providers could not be told from those of others.
    #[must_use]
    pub fn new(name: &str) -> Option<Self> {
        (!name.is_empty()).then(|| Self(name.to_string()))
    }

    /// Whether `authority` (as the system reads it) names a provider of this app: the package itself or `<package>.<more>`.
    fn has_provider(&self, authority: &str) -> bool {
        authority
            .strip_prefix(self.0.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }
}

/// Why a file of an intent is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedWhy {
    /// A path (`file:`): it would be opened with the rights of this app, not with those of the sender.
    Path,
    /// A provider of this app, which only this app may read.
    OwnProvider,
    /// A `content:` address whose provider cannot be read from it.
    NoProvider,
}

impl RefusedWhy {
    /// The reason as the item says it.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Path => "refused: the other app named a path instead of sharing the file",
            Self::OwnProvider => "refused: the file belongs to this app",
            Self::NoProvider => "refused: the address names no app that has the file",
        }
    }
}

/// A file of an intent that is not taken: an item of the request with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedFile {
    /// The address as the sender wrote it.
    pub uri: String,
    /// Why it is not taken.
    pub why: RefusedWhy,
}

/// What the worker carries out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPlan {
    /// What the sender wants done.
    pub action: OpenAction,
    /// The URIs of the files to copy, in order, without repeats.
    pub files: Vec<String>,
    /// The files that are not taken, in order, without repeats.
    pub refused: Vec<RefusedFile>,
    /// Links: a `mailto:`, a `geo:`, a link of an app's own scheme.
    pub links: Vec<String>,
    /// Shared texts.
    pub texts: Vec<String>,
    /// The sender granted the app to write the files back.
    pub write: bool,
    /// The sender offered a grant that outlives the activity: `takePersistableUriPermission` may be asked.
    pub persistable: bool,
    /// How many items beyond [`MAX_ITEMS_PER_REQUEST`] were cut.
    pub truncated: usize,
}

/// The scheme of `text` (`content`, `mailto`), lower case, or `None`.
#[must_use]
pub fn scheme_of(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once(':')?;
    let mut chars = scheme.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (valid && !rest.is_empty()).then(|| scheme.to_ascii_lowercase())
}

fn is_file_scheme(scheme: &str) -> bool {
    matches!(scheme, "content" | "file")
}

/// Whether the file `uri` (scheme `content` or `file`) may be opened with the rights of this app.
///
/// The provider is read from the address like Android reads it: up to the next `/`, `\`, `?` or `#`, percent-decoded, and
/// without the number of a user in front (`content://0@io.example.provider/x`).
fn may_open(uri: &str, scheme: &str, own: &OwnPackage) -> Result<(), RefusedWhy> {
    if scheme != "content" {
        return Err(RefusedWhy::Path);
    }
    let authority = uri
        .split_once(':')
        .and_then(|(_, rest)| rest.strip_prefix("//"))
        .and_then(|rest| rest.split(['/', '\\', '?', '#']).next())
        .and_then(percent_decode)
        .ok_or(RefusedWhy::NoProvider)?;
    let provider = authority.rsplit('@').next().unwrap_or_default();
    if provider.is_empty() {
        return Err(RefusedWhy::NoProvider);
    }
    if own.has_provider(provider) {
        return Err(RefusedWhy::OwnProvider);
    }
    Ok(())
}

/// The files of a request, each once: those to copy and those that are refused.
#[derive(Default)]
struct Files {
    taken: Vec<String>,
    refused: Vec<RefusedFile>,
}

impl Files {
    fn add(&mut self, uri: &str, scheme: &str, own: &OwnPackage) {
        if self.taken.iter().any(|known| known == uri) || self.refused.iter().any(|known| known.uri == uri) {
            return;
        }
        match may_open(uri, scheme, own) {
            Ok(()) => self.taken.push(uri.to_string()),
            Err(why) => self.refused.push(RefusedFile { uri: uri.to_string(), why }),
        }
    }
}

/// The plan of `info`, or `None` when it asks nothing of the app (a launch, an action this app does not take, an intent with
/// nothing in it).
#[must_use]
pub fn classify(info: &IntentInfo, own: &OwnPackage) -> Option<OpenPlan> {
    const ACTION_VIEW: &str = "android.intent.action.VIEW";
    const ACTION_EDIT: &str = "android.intent.action.EDIT";
    const ACTION_SEND: &str = "android.intent.action.SEND";
    const ACTION_SEND_MULTIPLE: &str = "android.intent.action.SEND_MULTIPLE";
    const ACTION_SENDTO: &str = "android.intent.action.SENDTO";

    let action = match info.action.as_str() {
        ACTION_VIEW => OpenAction::View,
        ACTION_EDIT => OpenAction::Edit,
        ACTION_SEND | ACTION_SEND_MULTIPLE => OpenAction::Send,
        // a `mailto:` link of a mail app's "write to": a link like any other
        ACTION_SENDTO => OpenAction::View,
        _ => return None,
    };
    let mut files = Files::default();
    let mut links: Vec<String> = Vec::new();
    let mut texts: Vec<String> = Vec::new();

    if let Some(data) = info.data.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        match scheme_of(data) {
            Some(scheme) if is_file_scheme(&scheme) => files.add(data, &scheme, own),
            Some(_) => links.push(data.to_string()),
            None => {}
        }
    }
    for uri in info.streams.iter().chain(&info.clip_uris) {
        // a clip may carry a link (a place shared as geo:...): only content and file URIs are files
        match scheme_of(uri.trim()) {
            Some(scheme) if is_file_scheme(&scheme) => files.add(uri.trim(), &scheme, own),
            Some(_) if info.data.is_none()
                && !links.iter().any(|l| l == uri.trim()) => {
                    links.push(uri.trim().to_string());
                }
            _ => {}
        }
    }
    if matches!(action, OpenAction::Send) {
        if let Some(text) = info.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            texts.push(text.to_string());
        }
    }

    let Files { taken: mut files, mut refused } = files;
    let total = files.len() + refused.len() + links.len() + texts.len();
    if total == 0 {
        return None;
    }
    // at most MAX_ITEMS_PER_REQUEST items: refused files, then texts, then links, then files are cut from the end
    let mut truncated = 0;
    if total > MAX_ITEMS_PER_REQUEST {
        truncated = total - MAX_ITEMS_PER_REQUEST;
        let mut excess = truncated;
        let cut = excess.min(refused.len());
        refused.truncate(refused.len() - cut);
        excess -= cut;
        for list in [&mut texts, &mut links, &mut files] {
            let cut = excess.min(list.len());
            list.truncate(list.len() - cut);
            excess -= cut;
        }
    }
    Some(OpenPlan {
        action,
        files,
        refused,
        links,
        texts,
        write: info.flags & FLAG_GRANT_WRITE_URI_PERMISSION != 0,
        persistable: info.flags & FLAG_GRANT_PERSISTABLE_URI_PERMISSION != 0,
        truncated,
    })
}

/// What a picker answered (the result intent of `ACTION_OPEN_DOCUMENT`: one URI in the data, several in the clip data).
///
/// These are the files to take, in order, without repeats, at most [`MAX_ITEMS_PER_REQUEST`] (`truncated` counts the rest). `None`
/// when the intent holds no file (a result the picker cancelled). A URI of another scheme is not a file the person picked and is
/// left out. The answer comes from another program, so the same addresses are refused as in [`classify`].
#[must_use]
pub fn classify_pick(info: &IntentInfo, own: &OwnPackage) -> Option<OpenPlan> {
    let mut picked = Files::default();
    for uri in info.data.iter().chain(&info.clip_uris) {
        let uri = uri.trim();
        if let Some(scheme) = scheme_of(uri).filter(|scheme| is_file_scheme(scheme)) {
            picked.add(uri, &scheme, own);
        }
    }
    let Files { taken: mut files, mut refused } = picked;
    let total = files.len() + refused.len();
    if total == 0 {
        return None;
    }
    let truncated = total.saturating_sub(MAX_ITEMS_PER_REQUEST);
    files.truncate(MAX_ITEMS_PER_REQUEST);
    refused.truncate(MAX_ITEMS_PER_REQUEST - files.len());
    Some(OpenPlan {
        action: OpenAction::View,
        files,
        refused,
        links: Vec::new(),
        texts: Vec::new(),
        write: info.flags & FLAG_GRANT_WRITE_URI_PERMISSION != 0,
        persistable: info.flags & FLAG_GRANT_PERSISTABLE_URI_PERMISSION != 0,
        truncated,
    })
}

#[cfg(test)]
#[path = "open_intent_test.rs"]
mod open_intent_test;
