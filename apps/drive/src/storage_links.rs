//! Share and "My links" on a drive that is a space on Azlin servers: what the dialog ([`crate::links`]) has a worker do.
//!
//! The dialog is the same as on the drives in a bucket. Behind it is another way: this computer draws the key of the link, seals the list of
//! the files with it and stores the list, and the servers say who may fetch the sealed pieces ([`azcloud_kit::devices::SpaceLinks`]). They can
//! read neither the list nor the title. So a link ends at once when the person stops it, and it can last as long as she wants.
//!
//! Example: Anna shares the folder "Offer" for seven days. The address is in her clipboard. Under "My links" stands "Offer · Until 7 January ·
//! 3 downloads", also on her other computer, and "Copy link" gives the same address there.
//!
//! The address names the storage behind its key (`&at=`), because no storage is built into AzDrive. With it AzDrive finds the way on the
//! computer of the visitor. A page of the storage's own opens the link in a browser too.
//!
//! What a link shows is the state in which the files were when it was made.

use std::sync::Arc;

use azcloud_kit::{
    devices::{Fault, LinkFault, MyLinks, NotChanged, Share, SpaceLinks, StorageAddress},
    space::not_done,
};
use azlin_linkkit::{
    list::{NotMade, SharedFile, FILES_MOST},
    make::NoLink,
    mine::{Keys, Mine},
    text::TITLE_MOST,
    LinkUrl, PublicLinkId,
};
use azlin_seams::Stamp;
use azlin_wire::{
    values::{Setting, Switch},
    verbs::{Audience, LinkEnded, LinkKind, LinkState, PausedBy, Rest},
};
use azul_appkit::l10n::{t, t_args, Arg, Phrase, Text};
use azul_storage::keyring::KeyringStore;
use zeroize::Zeroizing;

use crate::{
    accounts::{Accounts, NotOpen, SpacePlace},
    l10n::drive_error_text,
    storage_page,
};

/// Where the pieces of the files of a drive lie.
pub(crate) trait Files: Send {
    /// The files behind these paths, in the order in which the page shows them: a file itself, and for a folder, whose path ends in `/`, all
    /// files in it and below it. Their names begin at the folder in which the person has chosen them. Example: from "Work/" she shares
    /// "Work/Offer/", and the names are "Offer/plan.txt" and "Offer/2026/price.txt".
    fn behind(&self, paths: &[String]) -> Result<Vec<SharedFile>, Text>;
}

/// The page that opens the links of the person, and the storage in which they are.
#[derive(Clone, Debug)]
pub(crate) struct Page {
    /// [`crate::model::Settings::link_page`].
    pub address: String,
    pub storage: StorageAddress,
}

impl Page {
    fn text_of(&self, link: LinkUrl) -> Zeroizing<String> {
        link.at_storage(self.storage.clone()).to_text()
    }
}

/// What the dialog asks for.
pub(crate) enum Wanted {
    Make(New),
    List,
    /// Ends this link, or every one that the person may end.
    Stop(Option<PublicLinkId>),
    /// Opens a paused link again.
    Resume(PublicLinkId),
    /// Gives new addresses to the links of the drive, after somebody was taken out who could copy them.
    Renew,
}

impl Wanted {
    /// Whether a close that cut it off would leave a change half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        match self {
            Wanted::List => false,
            Wanted::Make(_) | Wanted::Stop(_) | Wanted::Resume(_) | Wanted::Renew => true,
        }
    }
}

/// The form for a new link.
pub(crate) struct New {
    pub paths: Vec<String>,
    /// What the visitor reads above the files: the name of the item, or of the folder in which several were chosen.
    pub title: String,
    /// How long it works, in seconds.
    pub lasts: u64,
    pub password: Option<Zeroizing<String>>,
}

/// What came of it.
pub(crate) enum Done {
    Made(Result<Shown, Text>),
    /// The links there are now. `failed`: what of the change did not work.
    Listed {
        links: Result<Vec<Shown>, Text>,
        failed: Option<Text>,
    },
}

/// A link as the dialog shows it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub id: PublicLinkId,
    /// `None`: this computer cannot read it.
    title: Option<String>,
    /// To copy it. `None`: [`Shown::note`] says why, or the link is somebody else's.
    pub address: Option<Zeroizing<String>>,
    /// Until when it works, in seconds since 1970.
    ends: Option<u64>,
    password: bool,
    downloads: u64,
    /// What the person has to know about it: a key of the resources.
    pub note: Option<&'static str>,
    /// Whether the person may stop it.
    pub may_stop: bool,
    /// Whether it is paused and the person may let it go on.
    pub may_resume: bool,
}

/// Not the address, which has the key in it.
impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Shown({}, {:?}, {:?})", self.id, self.title, self.note)
    }
}

impl Shown {
    fn of(link: &Mine, page: &Page) -> Shown {
        let (mut note, may_stop) = match &link.keys {
            Keys::Here(_) => (None, true),
            Keys::NotYet { .. } => (Some("azdrive-weblink-key-later"), true),
            Keys::Broken => (Some("azdrive-weblink-no-copy"), true),
            // The servers give the key only to whoever may change the link.
            Keys::NotGiven => (None, false),
        };
        let mut may_resume = false;
        if let LinkState::Paused { by } = &link.row.state {
            let by = by.as_slice();
            note = Some(if by.contains(&PausedBy::Reports) {
                "azdrive-weblink-reported"
            } else if by.contains(&PausedBy::Operator) {
                "azdrive-weblink-paused-operator"
            } else {
                may_resume = may_stop;
                "azdrive-weblink-paused"
            });
        }
        Shown {
            id: link.row.link,
            title: link.title.clone(),
            address: link.address(&page.address).ok().map(|link| page.text_of(link)),
            ends: match link.row.options.expires {
                Setting::Is(time) => Some(time.as_secs()),
                Setting::Unset => None,
            },
            password: link.row.password == Switch::On,
            downloads: link.row.used.downloads.get(),
            note,
            may_stop,
            may_resume,
        }
    }

    /// What it is called. The window calls this, because a worker does not know the language.
    pub(crate) fn name(&self) -> String {
        match &self.title {
            Some(title) => title.clone(),
            None => t_args("azdrive-weblink-no-name", &[("id", Arg::from(self.id.to_string()))]),
        }
    }

    /// Until when, whether there is a password, and how often it was downloaded.
    pub(crate) fn facts(&self) -> Text {
        let mut words = Vec::new();
        if let Some(ends) = self.ends {
            let day = crate::browse::format_modified(Some(ends), &chrono::Local);
            words.push(t_args("azdrive-weblink-until", &[("date", Arg::from(day))]));
        }
        if self.password {
            words.push(t("azdrive-weblink-with-password"));
        }
        if self.downloads > 0 {
            words.push(t_args("azdrive-weblink-downloads", &[("count", Arg::from(self.downloads))]));
        }
        Text::from(words.join(" · "))
    }
}

/// The work for a dialog.
pub(crate) struct SpaceJob {
    /// The number of the dialog that asked.
    pub dialog: u64,
    pub drive_id: String,
    pub place: SpacePlace,
    /// [`crate::model::Settings::link_page`].
    pub page: String,
    pub files: Box<dyn Files>,
    pub wanted: Wanted,
}

/// What came of it, for the window.
pub(crate) struct SpaceOutcome {
    pub dialog: u64,
    pub drive_id: String,
    pub done: Done,
}

impl SpaceJob {
    /// Does it. Blocking.
    pub(crate) fn run(self, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> SpaceOutcome {
        let made = matches!(self.wanted, Wanted::Make(_));
        let done = self.reach(accounts, keys).map_or_else(
            |why| {
                let why = storage_page::says(&why);
                if made {
                    Done::Made(Err(why))
                } else {
                    Done::Listed { links: Err(why), failed: None }
                }
            },
            |(links, page)| run(&links, &page, self.files.as_ref(), self.wanted, crate::actions::now_secs()),
        );
        SpaceOutcome { dialog: self.dialog, drive_id: self.drive_id, done }
    }

    /// The links of the space, with the account opened first.
    fn reach(&self, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> Result<(SpaceLinks, Page), NotOpen> {
        let space = self.place.space.parse().map_err(|_| NotOpen::Stays(Text::key("azdrive-account-gone")))?;
        let (device, _turn) = accounts.device(&self.place.account, keys)?;
        device.ready()?;
        let page = Page { address: self.page.clone(), storage: device.address().storage.clone() };
        Ok((device.links(space), page))
    }
}

/// Does what the dialog wants, on a worker thread. `now`: seconds since 1970.
fn run(links: &SpaceLinks, page: &Page, files: &dyn Files, wanted: Wanted, now: u64) -> Done {
    match wanted {
        Wanted::Make(new) => Done::Made(make(links, page, files, &new, now)),
        Wanted::List => after(links, page, None),
        Wanted::Stop(link) => after(links, page, stop(links, link).err()),
        Wanted::Resume(link) => after(links, page, resume(links, link).err()),
        Wanted::Renew => after(links, page, renew(links).err()),
    }
}

/// The links as they are now, the newest first. `failed` is what the person reads above them.
fn after(links: &SpaceLinks, page: &Page, failed: Option<Text>) -> Done {
    let (links, more) = match links.mine() {
        Ok(mine) => {
            let more = mine.rest == Rest::More;
            (Ok(rows(mine, page)), more)
        }
        Err(why) => (Err(says(&LinkFault::Storage(why))), false),
    };
    let more = more.then(|| Text::key("azdrive-weblink-more"));
    Done::Listed { links, failed: failed.or(more) }
}

fn rows(mine: MyLinks, page: &Page) -> Vec<Shown> {
    let mut alive: Vec<Mine> = mine.alive().collect();
    alive.sort_by(|one, next| next.row.made.cmp(&one.row.made));
    alive.iter().map(|link| Shown::of(link, page)).collect()
}

fn make(links: &SpaceLinks, page: &Page, files: &dyn Files, new: &New, now: u64) -> Result<Shown, Text> {
    let kind = match &new.paths[..] {
        [one] if one.ends_with('/') => LinkKind::FolderSnapshot,
        [_] => LinkKind::File,
        _ => LinkKind::Selection,
    };
    let mut share = Share::new(kind, Audience::Anyone);
    share.files = files.behind(&new.paths)?;
    share.title = Some(cut(&new.title, TITLE_MOST));
    share.password = new.password.as_ref().map(|password| password.as_str());
    let ends = now.saturating_add(new.lasts);
    share.options.expires = Setting::Is(Stamp::from_secs(ends));
    if kind == LinkKind::FolderSnapshot {
        share.options.subfolders = Switch::On;
    }
    let made = links.make(share).map_err(|why| says(&why))?;
    // The rules of the account can have made it stricter, for example with an earlier end. The person reads what counts.
    if let Ok(Some(link)) = links.one(made.link) {
        return Ok(Shown::of(&link, page));
    }
    let address = made.address(&page.address).map_err(|why| not_made(&why.to_string()))?;
    Ok(Shown {
        id: made.link,
        title: Some(new.title.clone()),
        address: Some(page.text_of(address)),
        ends: Some(ends),
        password: new.password.is_some(),
        downloads: 0,
        note: None,
        may_stop: true,
        may_resume: false,
    })
}

/// The beginning of `text` that has at most `most` bytes. A file name can be longer than a title.
fn cut(text: &str, most: usize) -> &str {
    let end = (0..=most.min(text.len())).rev().find(|end| text.is_char_boundary(*end));
    text.get(..end.unwrap_or(0)).unwrap_or_default()
}

fn stop(links: &SpaceLinks, link: Option<PublicLinkId>) -> Result<(), Text> {
    let failed = |why: Fault| says(&LinkFault::Storage(why));
    let ids: Vec<PublicLinkId> = match link {
        Some(link) => vec![link],
        None => {
            let alive = links.mine().map_err(failed)?.alive();
            // The others belong to people whose links this one may only see.
            alive.filter(|link| !matches!(link.keys, Keys::NotGiven)).map(|link| link.row.link).collect()
        }
    };
    let ended = links.end(&ids).map_err(failed)?;
    if ended.contains(&LinkEnded::NotAllowed) {
        return Err(Text::key("azdrive-weblink-err-others"));
    }
    Ok(())
}

fn resume(links: &SpaceLinks, link: PublicLinkId) -> Result<(), Text> {
    let found = links.one(link).map_err(|why| says(&LinkFault::Storage(why)))?;
    let found = found.ok_or_else(|| says(&LinkFault::Over))?;
    links.go_on(&found).map_err(|why| says(&why))
}

fn renew(links: &SpaceLinks) -> Result<(), Text> {
    let renewed = links.renew_all().map_err(|why| says(&why))?;
    // The person stops these by hand and makes new ones: what a server keeps to check a password belongs to the old address.
    let mut old: Vec<&Mine> = renewed.need_password.iter().collect();
    old.extend(renewed.failed.iter().map(|(link, _why)| link));
    if old.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = old.iter().map(|link| link.title.clone().unwrap_or_else(|| link.row.link.to_string())).collect();
    Err(Phrase::new("azdrive-weblink-err-old-address").arg("names", names.join(", ")).into())
}

fn not_made(why: &str) -> Text {
    Phrase::new("azdrive-weblink-err-other").arg("why", why).into()
}

/// What the person reads when it did not work.
fn says(why: &LinkFault) -> Text {
    match why {
        LinkFault::Storage(Fault::NoAnswer(why)) => drive_error_text(&not_done("link", why.clone())),
        LinkFault::Storage(why) => storage_page::says(&NotOpen::from(why.clone())),
        LinkFault::NoRequest(NotChanged::Fault(why)) => says(&LinkFault::Storage(why.clone())),
        LinkFault::NotSealed(NoLink::List(NotMade::Empty)) => Text::key("azdrive-weblink-err-empty"),
        LinkFault::NotSealed(NoLink::List(NotMade::TooMuch)) => Phrase::new("azdrive-weblink-err-files").arg("count", FILES_MOST).into(),
        LinkFault::NotAllowed(_) => Text::key("azdrive-weblink-err-rules"),
        LinkFault::KeyDue => Text::key("azdrive-weblink-err-key-due"),
        LinkFault::TooFewServers(_) => Text::key("azdrive-weblink-err-few"),
        LinkFault::ChangedMeanwhile => Text::key("azdrive-weblink-err-changed"),
        LinkFault::Over => Text::key("azdrive-weblink-err-over"),
        LinkFault::NotSealed(_)
        | LinkFault::NameTaken
        | LinkFault::Contradicts(_)
        | LinkFault::NeedsNewAddress(_)
        | LinkFault::Frozen(_)
        | LinkFault::NotLive
        | LinkFault::HasOne
        | LinkFault::NoKeys(_)
        | LinkFault::NeedsPassword
        | LinkFault::NamedPeople
        | LinkFault::NoRequest(NotChanged::Refused(_) | NotChanged::NoKey(_))
        | LinkFault::NoList => not_made(&why.to_string()),
    }
}

#[cfg(test)]
#[path = "storage_links_test.rs"]
mod tests;
