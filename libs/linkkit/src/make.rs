//! Making a link.
//!
//! ```text
//! let link = NewLink::draw(&policy, &options.audience, Some("apple tree"), &mut entropy)?;    // a second, 128 MiB
//! let list = link.own().seal_list(&files, &mut entropy)?;
//! client.store(space, list).await?;                       // the sealed list, as every other pack
//! let (ask, parts) = link.create(&wish, list_id, &files, &space_key, &mut entropy)?;
//! match client.link_create(ask, parts).await? {
//!     Now { .. } => link.own().address("https://drive.azlin.io", link.id())?,
//!     IdTaken => { link.another_id(&mut entropy)?; ... }  // and `create` once more
//!     ...
//! }
//! ```
//!
//! When the answer is lost, the same question is asked again: with the same id there is one link and not two.
//!
//! Which options go together is not decided here. The rules stand in `azlin-links`, the servers keep to them, and
//! `LinkMade::Contradicts` names the options that do not fit.
//!
//! A link that is there is changed with [`changes`]: the storage reads the new title, the new message and the new file
//! request no more than the first ones, so [`Own`] seals them.

use azlin_content::{pack::SealKey, PackId};
use azlin_keys::{Entropy, SpaceId};
use azlin_linkpass::{register, PassError, Record, COST_LINK};
use azlin_links::{new_id, PublicLinkId};
use azlin_wire::{
    body::Body as _,
    ids::{LogName, ObjectName},
    values::{List, PasswordRecord, SealedMessage, SealedTitle, Setting, Switch},
    verbs::{
        Audience, LinkChange, LinkChanges, LinkCreate, LinkGrants, LinkKind, LinkOptions,
        LinkParts, LinkRequest, LinkUpdating, LinkWrap, Notify, Rights,
    },
};
use azul_crypto::{pwhash::KdfCost, Policy, Rng, RngError};
use zeroize::Zeroizing;

use crate::{
    list::{NotMade, SharedList},
    own::Own,
    request::SendTo,
    sealed::NotSealed,
    text::{seal_message, seal_title, NoText},
};

/// Why a link was not made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoLink {
    /// The list of the files.
    #[error(transparent)]
    List(#[from] NotMade),
    /// The title or the message.
    #[error(transparent)]
    Text(#[from] NoText),
    /// The password.
    #[error(transparent)]
    Password(#[from] PassError),
    /// More people than a link can be for.
    #[error("these are more people than one link can be for")]
    TooManyPeople,
    /// The computer gave no random bytes, or a cipher refused.
    #[error("the link could not be sealed")]
    Crypto,
}

/// The two questions that put a link in the place of an older one.
#[derive(Clone, Debug)]
pub struct Instead {
    /// The first `link_update`, for the older link.
    pub change: LinkUpdating,
    /// Its body.
    pub parts: LinkParts,
    /// The body of the second one, for the new link (`LinkUpdating::Options`). The title and the message are sealed with the
    /// older key until then, and nobody who opens the link sees them.
    pub texts: LinkChanges,
}

impl From<NotSealed> for NoLink {
    fn from(_: NotSealed) -> NoLink {
        NoLink::Crypto
    }
}

/// The options of a link for `audience` with everything else off: no end, no limit, files can be saved.
#[must_use]
pub fn plain(audience: Audience) -> LinkOptions {
    LinkOptions {
        audience,
        app_only: Switch::Off,
        subfolders: Switch::Off,
        not_before: Setting::Unset,
        expires: Setting::Unset,
        expires_after_open: Setting::Unset,
        idle_expiry: Setting::Unset,
        one_time: Switch::Off,
        most_downloads: Setting::Unset,
        most_bytes: Setting::Unset,
        most_devices: Setting::Unset,
        rights: Rights::Download,
        upload: Switch::Off,
        edit: Switch::Off,
        comment: Switch::Off,
        reshare: Switch::Off,
        watermark: Switch::Off,
        notify: Notify::Never,
        open_log: Switch::Off,
        title: Setting::Unset,
        message: Setting::Unset,
        slug: Setting::Unset,
    }
}

/// What the person wants.
#[derive(Clone, Debug)]
pub struct Wish<'a> {
    /// The space in which the files are.
    pub space: SpaceId,
    /// What the link shows.
    pub kind: LinkKind,
    /// The options, see [`plain`]. The title and the message in them are not looked at: the two below are sealed.
    pub options: LinkOptions,
    /// The title.
    pub title: Option<&'a str>,
    /// A message for whoever opens it.
    pub message: Option<&'a str>,
    /// Where a visitor can put files, or ask to be let in.
    pub request: Option<&'a SendTo>,
    /// Where he can write comments.
    pub comments: Option<LogName>,
    /// For named people: [`Own::for_people`], in an envelope for each of them, in the order of their ids.
    pub wraps: Vec<LinkWrap>,
}

/// A link before the storage knows it: its id and its keys. They are drawn here and nowhere else.
#[derive(Debug)]
pub struct NewLink {
    id: PublicLinkId,
    own: Own,
    password: Option<Record>,
}

/// The random bytes of this crate for a function of azlin-crypto.
struct ForCrypto<'a>(&'a mut dyn Entropy);

impl Rng for ForCrypto<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.0.fill(out).map_err(|_| RngError)
    }
}

fn draw_key(entropy: &mut dyn Entropy) -> Result<Zeroizing<[u8; 32]>, NoLink> {
    let mut key = Zeroizing::new([0u8; 32]);
    entropy
        .fill(key.as_mut_slice())
        .map_err(|_| NoLink::Crypto)?;
    Ok(key)
}

impl NewLink {
    /// Draws the id and the keys. With a password this takes about a second and 128 MiB of memory, so not on the thread
    /// that draws the window.
    ///
    /// # Errors
    ///
    /// [`NoLink::Password`], [`NoLink::Crypto`].
    pub fn draw(
        policy: &Policy,
        audience: &Audience,
        password: Option<&str>,
        entropy: &mut dyn Entropy,
    ) -> Result<NewLink, NoLink> {
        NewLink::draw_at(COST_LINK, policy, audience, password, entropy)
    }

    /// `cost`: how hard it is to try passwords. The tests take a cheap one.
    fn draw_at(
        cost: KdfCost,
        policy: &Policy,
        audience: &Audience,
        password: Option<&str>,
        entropy: &mut dyn Entropy,
    ) -> Result<NewLink, NoLink> {
        let id = new_id(entropy).map_err(|_| NoLink::Crypto)?;
        let address = draw_key(entropy)?;
        let people = match audience {
            // The address alone opens nothing. The key goes to each person in an envelope.
            Audience::People { .. } | Audience::Approval => Some(draw_key(entropy)?),
            Audience::Anyone | Audience::SignedIn | Audience::Members | Audience::Groups { .. } => {
                None
            }
        };
        let made = password
            .map(|typed| register(policy, typed, &address, cost, &mut ForCrypto(entropy)))
            .transpose()?;
        let (record, password) = made
            .map(|(record, answer)| (record, answer.open_key))
            .unzip();
        Ok(NewLink {
            id,
            own: Own {
                address,
                password,
                people,
            },
            password: record,
        })
    }

    /// The id. It is not in the storage yet.
    #[must_use]
    pub const fn id(&self) -> PublicLinkId {
        self.id
    }

    /// The keys: for the address, for the envelopes of named people, and for the list.
    #[must_use]
    pub const fn own(&self) -> &Own {
        &self.own
    }

    /// Another link has this id (`IdTaken`): draws a new one. The keys and the stored list stay.
    ///
    /// # Errors
    ///
    /// [`NoLink::Crypto`].
    pub fn another_id(&mut self, entropy: &mut dyn Entropy) -> Result<(), NoLink> {
        self.id = new_id(entropy).map_err(|_| NoLink::Crypto)?;
        Ok(())
    }

    /// The question that makes the link, and its body. `stored` is the pack with the list of `files` that
    /// [`Own::seal_list`] made, and `key` is the newest one of the space.
    ///
    /// # Errors
    ///
    /// See [`NoLink`].
    pub fn create(
        &self,
        wish: &Wish<'_>,
        stored: PackId,
        files: &SharedList,
        key: &SealKey,
        entropy: &mut dyn Entropy,
    ) -> Result<(LinkCreate, LinkParts), NoLink> {
        let mut options = wish.options.clone();
        options.title = self.own.title(wish.title, entropy)?;
        options.message = self.own.message(wish.message, entropy)?;
        let ask = LinkCreate {
            link: self.id,
            space: wish.space,
            kind: wish.kind,
            manifest: ObjectName::Pack { id: stored },
            options,
            request: self.request(wish.request, entropy)?,
            comments: wish.comments.clone().map_or(Setting::Unset, Setting::Is),
        };
        Ok((ask, self.parts(wish, files, key, entropy)?))
    }

    /// Puts this link in the place of an older one, whose address opens nothing from then on. It is needed when fewer people
    /// may open the link than before, or when it gets another password. All other options stay as the older link had them.
    ///
    /// # Errors
    ///
    /// See [`NoLink`].
    pub fn instead(
        &self,
        wish: &Wish<'_>,
        stored: PackId,
        files: &SharedList,
        key: &SealKey,
        entropy: &mut dyn Entropy,
    ) -> Result<Instead, NoLink> {
        let change = LinkUpdating::Rotate {
            to: self.id,
            kind: wish.kind,
            subfolders: wish.options.subfolders,
            audience: wish.options.audience.clone(),
            manifest: ObjectName::Pack { id: stored },
            request: self.request(wish.request, entropy)?,
        };
        let texts = vec![
            self.own.new_title(wish.title, entropy)?,
            self.own.new_message(wish.message, entropy)?,
        ];
        Ok(Instead {
            change,
            parts: self.parts(wish, files, key, entropy)?,
            texts: changes(texts).ok_or(NoLink::Crypto)?,
        })
    }

    fn request(
        &self,
        request: Option<&SendTo>,
        entropy: &mut dyn Entropy,
    ) -> Result<Setting<LinkRequest>, NoLink> {
        Ok(match request {
            Some(request) => Setting::Is(request.seal(&self.own.address, entropy)?),
            None => Setting::Unset,
        })
    }

    fn parts(
        &self,
        wish: &Wish<'_>,
        files: &SharedList,
        key: &SealKey,
        entropy: &mut dyn Entropy,
    ) -> Result<LinkParts, NoLink> {
        let password = match &self.password {
            Some(record) => {
                Setting::Is(PasswordRecord::new(record.to_bytes()).ok_or(NoLink::Crypto)?)
            }
            None => Setting::Unset,
        };
        Ok(LinkParts {
            grants: files.grants()?,
            password,
            wraps: List::new(wish.wraps.clone()).ok_or(NoLink::TooManyPeople)?,
            own: self.own.seal(&wish.space, self.id, key, entropy)?,
        })
    }
}

impl Own {
    fn title(
        &self,
        title: Option<&str>,
        entropy: &mut dyn Entropy,
    ) -> Result<Setting<SealedTitle>, NoLink> {
        Ok(match title {
            Some(title) => Setting::Is(seal_title(&self.opens()?, title, entropy)?),
            None => Setting::Unset,
        })
    }

    fn message(
        &self,
        message: Option<&str>,
        entropy: &mut dyn Entropy,
    ) -> Result<Setting<SealedMessage>, NoLink> {
        Ok(match message {
            Some(message) => Setting::Is(seal_message(&self.opens()?, message, entropy)?),
            None => Setting::Unset,
        })
    }

    /// Another title for the link, or none.
    ///
    /// # Errors
    ///
    /// See [`NoLink`].
    pub fn new_title(
        &self,
        title: Option<&str>,
        entropy: &mut dyn Entropy,
    ) -> Result<LinkChange, NoLink> {
        let to = self.title(title, entropy)?;
        Ok(LinkChange::Title { to })
    }

    /// Another message for whoever opens the link, or none.
    ///
    /// # Errors
    ///
    /// See [`NoLink`].
    pub fn new_message(
        &self,
        message: Option<&str>,
        entropy: &mut dyn Entropy,
    ) -> Result<LinkChange, NoLink> {
        let to = self.message(message, entropy)?;
        Ok(LinkChange::Message { to })
    }

    /// A file request for a link that has none.
    ///
    /// # Errors
    ///
    /// [`NoLink::Crypto`].
    pub fn new_request(
        &self,
        request: &SendTo,
        entropy: &mut dyn Entropy,
    ) -> Result<LinkChange, NoLink> {
        let to = request.seal(&self.address, entropy)?;
        Ok(LinkChange::Request { to })
    }
}

/// The body of a `link_update` with these changes, in the order in which the storage wants them. All of them count, or
/// none. `None`: there is no change, there are more than one question takes, or two say different things about one option.
#[must_use]
pub fn changes(mut changes: Vec<LinkChange>) -> Option<LinkChanges> {
    changes.sort_by_key(|change| {
        let person = if let LinkChange::Person { wrap } = change {
            Some(wrap.member)
        } else {
            None
        };
        (change.number(), person)
    });
    let changes = LinkChanges {
        changes: List::new(changes)?,
    };
    changes.check().is_ok().then_some(changes)
}

/// The change for a live folder that has other files now, and its body. `stored` is the pack with the new list that
/// [`Own::seal_list`] made.
///
/// # Errors
///
/// [`NotMade::TooMuch`].
pub fn new_version(
    stored: PackId,
    files: &SharedList,
) -> Result<(LinkUpdating, LinkGrants), NotMade> {
    let change = LinkUpdating::Repoint {
        manifest: ObjectName::Pack { id: stored },
    };
    Ok((
        change,
        LinkGrants {
            grants: files.grants()?,
        },
    ))
}

#[cfg(test)]
#[path = "make_test.rs"]
mod make_test;
