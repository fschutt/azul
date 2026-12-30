//! The engine of a build with a root key: the signed list of azlin-app-release, over any transport.
//!
//! [`ListEngine`] has the three questions of [`UpdateEngine`](super::UpdateEngine) that need the
//! network or a signature: is there something newer, fetch it, is this file still it. Every answer
//! starts at the root key of the build and at what this computer has seen ([`Marks`]); an address, a
//! kept file and a kept record only say where to look. Every source is asked, and the newest list that
//! this computer believes counts, so a source that is away, stands still or is false does not stop the
//! updates.
//!
//! No azul types here: tested without a window, with a folder as the server.

use std::{cmp::Reverse, path::Path, sync::Mutex};

use azul_app_release::{
    bundle::{check_age, Ask, Bundle, Opened},
    fetch::{is_the_file, Fetcher},
    list::{AppRelease, Audience as Who, ReleaseFile},
    marks::{Marks, Place},
    pins::Trust,
    source::Source,
    Refusal, Why,
};
use azul_storage::Transport;

use super::{seen, Audience, Check, CheckRequest, Release, Verified};
use crate::anchors::{RootKeys, UPDATE_SOURCES};

/// How long a list that was fetched is used again, in seconds. AzWorkspace asks for every app in one
/// go, and all of them stand in one list.
const FRESH_SECS: u64 = 60;

/// The sentence of each reason (resources/en.ftl, de.ftl).
static SENTENCES: [(Why, &str); 20] = [
    (Why::NoKey, "kit-update-refused-no-key"),
    (Why::Unreadable, "kit-update-refused-unreadable"),
    (Why::Newer, "kit-update-refused-newer"),
    (Why::Unsigned, "kit-update-refused-unsigned"),
    (Why::RetiredKey, "kit-update-refused-retired-key"),
    (Why::RanOut, "kit-update-refused-ran-out"),
    (Why::Clock, "kit-update-refused-clock"),
    (Why::Older, "kit-update-refused-older"),
    (Why::WrongChannel, "kit-update-refused-wrong-channel"),
    (Why::NoBuild, "kit-update-refused-no-build"),
    (Why::Damaged, "kit-update-refused-damaged"),
    (Why::BadPackage, "kit-update-refused-bad-package"),
    (Why::Offline, "kit-update-refused-offline"),
    (Why::Record, "kit-update-refused-record"),
    (Why::Busy, "kit-update-refused-busy"),
    (Why::InUse, "kit-update-refused-in-use"),
    (Why::NotWritable, "kit-update-refused-not-writable"),
    (Why::DiskFull, "kit-update-refused-disk-full"),
    (Why::Changed, "kit-update-refused-changed"),
    (Why::NoPrevious, "kit-update-refused-no-previous"),
];

/// A refusal as the text that travels from a worker to the window: the key of its sentence and what
/// was wrong. The window says it ([`super::said`]), because only the window has the words.
pub(crate) fn refused(refusal: &Refusal) -> String {
    let found = SENTENCES.iter().find(|(why, _)| *why == refusal.why);
    let key = found.map_or(refusal.why.key(), |(_, key)| key);
    format!("{key}: {}", refusal.detail)
}

/// The key of the sentence in a text of a refusal; `None` for any other text.
#[must_use]
pub fn refusal_key(text: &str) -> Option<&'static str> {
    let key = text.split_once(": ").map_or(text, |(key, _)| key);
    SENTENCES
        .iter()
        .find(|(_, known)| *known == key)
        .map(|(_, key)| *key)
}

/// The list that a source sent, and when.
#[derive(Clone)]
struct Kept {
    url: String,
    at: u64,
    bytes: Vec<u8>,
}

/// The engine over `web`.
pub struct ListEngine<'a> {
    web: &'a dyn Transport,
    /// This computer (`linux-x86_64`).
    platform: String,
    /// The last list of each source. They are checked again each time they are used.
    kept: &'a Mutex<KeptLists>,
}

/// The lists kept for a minute ([`ListEngine`]). Opaque: they are only good for an engine.
#[derive(Default)]
pub struct KeptLists(Vec<Kept>);

/// The sources of the list at `url`: the build's own when `url` is the first of them, else that one
/// place, with the files beside the list.
fn sources_of(url: &str, channel: &str) -> Vec<Source> {
    let ours: Vec<Source> = UPDATE_SOURCES
        .iter()
        .map(|s| Source::new(s.list, s.file))
        .collect();
    if ours[0].list_url("", channel) == url {
        ours
    } else {
        vec![Source::beside(url)]
    }
}

fn trust_of(roots: &RootKeys) -> Result<Trust, Refusal> {
    Trust::parse(&roots.as_text(), roots.key_floor()).map_err(|why| Refusal::new(Why::NoKey, why))
}

impl<'a> ListEngine<'a> {
    /// The engine of this computer. `kept` holds the last list between two questions.
    #[must_use]
    pub fn new(web: &'a dyn Transport, kept: &'a Mutex<KeptLists>) -> ListEngine<'a> {
        ListEngine {
            web,
            platform: azul_app_release::platform(),
            kept,
        }
    }

    /// The list at `url`, asked for at most once a minute.
    fn list(&self, url: &str, now: u64) -> Result<Vec<u8>, Refusal> {
        let fresh = |kept: &Kept| (kept.at..kept.at + FRESH_SECS).contains(&now);
        if let Ok(kept) = self.kept.lock() {
            if let Some(kept) = kept.0.iter().find(|kept| kept.url == url && fresh(kept)) {
                return Ok(kept.bytes.clone());
            }
        }
        let bytes = Fetcher::new(self.web).list(url)?;
        if let Ok(mut kept) = self.kept.lock() {
            kept.0.retain(|kept| kept.url != url && fresh(kept));
            kept.0.push(Kept {
                url: url.to_string(),
                at: now,
                bytes: bytes.clone(),
            });
        }
        Ok(bytes)
    }

    /// The newest list of `sources` that this computer believes. All of them are asked: one that stands
    /// still looks like one that has nothing new.
    fn open(
        &self,
        q: &CheckRequest<'_>,
        sources: &[Source],
        trust: &Trust,
        marks: &Marks,
        now: u64,
    ) -> Result<(Bundle, Opened), Refusal> {
        let channel = q.channel.name();
        let mut refusal = Refusal::new(Why::Offline, "there is no source");
        let mut found: Vec<(Bundle, Opened)> = Vec::new();
        for source in sources {
            let opened = self
                .list(&source.list_url(q.app, channel), now)
                .and_then(|bytes| Bundle::from_bytes(&bytes))
                .and_then(|bundle| {
                    let opened = bundle.open(trust, marks, channel, now)?;
                    check_age(&opened, marks, q.app)?;
                    Ok((bundle, opened))
                });
            match opened {
                Ok(opened) => found.push(opened),
                // What the first source sent says more than that the second one is away.
                Err(e) if refusal.why == Why::Offline => refusal = e,
                Err(_) => {}
            }
        }
        // of two that are equally new the first one
        found.sort_by_key(|(_, opened)| Reverse(opened.list.issued));
        found.into_iter().next().ok_or(refusal)
    }

    /// What the list says about an app, under the roots `roots`.
    pub fn check(&self, q: &CheckRequest<'_>, roots: &RootKeys, now: u64) -> Check {
        match self.look(q, roots, now) {
            Ok(Some(release)) => Check::Available(release),
            Ok(None) => Check::UpToDate,
            Err(refusal) => Check::Failed(refused(&refusal)),
        }
    }

    fn look(
        &self,
        q: &CheckRequest<'_>,
        roots: &RootKeys,
        now: u64,
    ) -> Result<Option<Release>, Refusal> {
        let trust = trust_of(roots)?;
        let marks = Marks::read(q.marks)?;
        let sources = sources_of(q.manifest_url, q.channel.name());
        let (bundle, opened) = self.open(q, &sources, &trust, &marks, now)?;
        // From now on an older list or key is refused, also when nothing is installed.
        opened.marks().raise(q.marks)?;
        seen::keep(&bundle, q.marks);
        let who = match q.audience {
            Audience::Gated => Who::Cohort(q.cohort),
            Audience::NotifyOnly => Who::Told,
            Audience::Tester => Who::All,
        };
        let offer = opened
            .list
            .offer(q.app, q.current_version, &self.platform, who, now)?;
        Ok(offer.and_then(|r| self.release_of(q, r, &sources, bundle)))
    }

    /// The release as it is kept: with the whole chain, so it can be checked again without a source.
    fn release_of(
        &self,
        q: &CheckRequest<'_>,
        listed: &AppRelease,
        sources: &[Source],
        bundle: Bundle,
    ) -> Option<Release> {
        let file = listed.file_for(&self.platform)?;
        let mut urls = sources
            .iter()
            .map(|s| s.file_url(q.channel.name(), listed, &file.name));
        Some(Release {
            version: listed.version.clone(),
            folder: listed.folder.clone(),
            download_url: urls.next().unwrap_or_default(),
            mirrors: urls.collect(),
            channel: q.channel.name().to_string(),
            digest: format!("sha384:{}", azul_app_release::text::hex(&file.sha384)),
            notes: listed.notes.clone(),
            proof: Some(bundle),
            ..Release::default()
        })
    }

    /// What the chain kept in `release` says about it, checked from the root on, and the marks once it
    /// is installed. The list has to be of the channel of `place`: a beta that was found before the
    /// person changed the channel is no stable version, and its number would end the stable updates.
    fn prove(
        &self,
        app: &str,
        release: &Release,
        roots: &RootKeys,
        place: &Place,
        now: u64,
    ) -> Result<(ReleaseFile, Marks), Refusal> {
        let proof = release
            .proof
            .as_ref()
            .ok_or_else(|| Refusal::new(Why::Unsigned, "the release has no signatures with it"))?;
        let marks = Marks::read(place)?;
        let ask = Ask {
            app,
            version: &release.version,
            channel: place.channel(),
        };
        let (listed, taken) = proof.release(&trust_of(roots)?, &marks, &ask, now)?;
        let file = listed.file_for(&self.platform).cloned().ok_or_else(|| {
            Refusal::new(
                Why::NoBuild,
                format!("{app} {} for {}", listed.version, self.platform),
            )
        })?;
        Ok((file, taken))
    }

    /// Fetches the file of `release` into `staging`.
    ///
    /// # Errors
    ///
    /// The text of a refusal ([`refusal_key`]).
    pub fn stage(
        &self,
        app: &str,
        release: &Release,
        staging: &Path,
        roots: &RootKeys,
        place: &Place,
        now: u64,
    ) -> Result<Verified, String> {
        let staged = || -> Result<Verified, Refusal> {
            let (file, taken) = self.prove(app, release, roots, place, now)?;
            let urls: Vec<String> = std::iter::once(&release.download_url)
                .chain(&release.mirrors)
                .filter(|url| !url.is_empty())
                .cloned()
                .collect();
            let path = Fetcher::new(self.web).file(&file, &urls, staging)?;
            // The marks before the file is handed out: what cannot be remembered is not installed.
            if let Err(refusal) = taken.raise(place) {
                // collapse-ok: the refusal is the news; the file is checked again before any use
                let _ = std::fs::remove_file(&path);
                return Err(refusal);
            }
            Ok(Verified::listed(path, file))
        };
        staged().map_err(|refusal| refused(&refusal))
    }

    /// Whether the kept file `path` is the one of `release`, now.
    ///
    /// # Errors
    ///
    /// The text of a refusal ([`refusal_key`]).
    pub fn verify(
        &self,
        app: &str,
        path: &Path,
        release: &Release,
        roots: &RootKeys,
        place: &Place,
        now: u64,
    ) -> Result<Verified, String> {
        let verified = || -> Result<Verified, Refusal> {
            let (file, taken) = self.prove(app, release, roots, place, now)?;
            if !is_the_file(path, &file) {
                return Err(Refusal::new(
                    Why::Damaged,
                    format!("{} is not the file that the list names", path.display()),
                ));
            }
            taken.raise(place)?;
            Ok(Verified::listed(path.to_path_buf(), file))
        };
        verified().map_err(|refusal| refused(&refusal))
    }
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod tests;
