//! A link in the words of azlin/1, and in those of libs/links, which has the rules.
//!
//! The two say the same in different types: azlin/1 has the sealed title as bytes with a limit, libs/links has the number of days as a span of
//! time. Each word of the one has a word in the other. The tests turn every link there and back.

use azlin_links as links;
use azlin_links::{
    ByteRange, Change, Counters, Grant, Grants, LinkRow, ObjectRef, OpaqueRecord, OptionName,
    Sealed, Wrap,
};
use azlin_regbase::ObjectName;
use azlin_seams::{ByteCount, Span};
use azlin_wire::ids::LogName;
use azlin_wire::values::{
    BytesLimit, CountLimit, DevicesLimit, Envelope, List, PasswordRecord, SealedMessage,
    SealedTitle, Seconds, Setting, Switch,
};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{LinkGrant, LinkOption, LinkRequest, LinkWrap, PartOfObject};

use super::LinkNow;

/// A value of a link that the other side has no word for. Example: a sealed title of three bytes, which nobody can have sealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0} of a link is no such thing")]
pub struct NoForm(pub &'static str);

fn is_on(switch: Switch) -> bool {
    switch == Switch::On
}

const fn switch(on: bool) -> Switch {
    if on {
        Switch::On
    } else {
        Switch::Off
    }
}

/// The value of a setting in the other type.
fn from_setting<T, U>(setting: &Setting<T>, form: impl FnOnce(&T) -> U) -> Option<U> {
    match setting {
        Setting::Unset => None,
        Setting::Is(value) => Some(form(value)),
    }
}

fn to_setting<T>(value: Option<T>) -> Setting<T> {
    value.map_or(Setting::Unset, Setting::Is)
}

/// A limit that is there and has a word, one that is not there, or none of both.
fn limit<T, U>(
    value: Option<T>,
    form: impl FnOnce(T) -> Option<U>,
    what: &'static str,
) -> Result<Setting<U>, NoForm> {
    match value {
        None => Ok(Setting::Unset),
        Some(value) => form(value).map(Setting::Is).ok_or(NoForm(what)),
    }
}

// ---- from azlin/1 ----

/// The name of an object as libs/links compares it: a number for the kind of name, and the name.
///
/// # Errors
///
/// The name is longer than libs/links takes.
pub fn object_ref(name: &ObjectName) -> Result<ObjectRef, NoForm> {
    let bytes = match name {
        ObjectName::Pack { id } => [[1].as_slice(), id.as_bytes()].concat(),
        ObjectName::Repository { name } => [[2].as_slice(), name.as_str().as_bytes()].concat(),
        ObjectName::Drop { request, drop } => {
            [[3].as_slice(), request.as_bytes(), drop.as_bytes()].concat()
        }
    };
    ObjectRef::new(bytes).map_err(|_| NoForm("the name of an object"))
}

/// Bytes `from` to `from + count` of an object.
///
/// # Errors
///
/// They end behind the largest number.
pub fn part(part: &PartOfObject) -> Result<Option<ByteRange>, NoForm> {
    match part {
        PartOfObject::Whole => Ok(None),
        PartOfObject::Bytes { from, count } => {
            ByteRange::new(ByteCount::new(from.get()), ByteCount::new(count.get()))
                .map(Some)
                .map_err(|_| NoForm("a part of an object"))
        }
    }
}

/// # Errors
///
/// A part of an object that ends behind the largest number.
pub fn grants(asked: &[LinkGrant]) -> Result<Grants, NoForm> {
    let grants = asked
        .iter()
        .map(|grant| {
            Ok(Grant {
                object: object_ref(&grant.object)?,
                range: part(&grant.part)?,
            })
        })
        .collect::<Result<Vec<_>, NoForm>>()?;
    Grants::new(grants).map_err(|_| NoForm("the list of objects"))
}

fn sealed(bytes: &[u8], what: &'static str) -> Result<Sealed, NoForm> {
    Sealed::new(bytes.to_vec()).map_err(|_| NoForm(what))
}

fn sealed_setting(bytes: Option<&[u8]>, what: &'static str) -> Result<Option<Sealed>, NoForm> {
    bytes.map(|bytes| sealed(bytes, what)).transpose()
}

fn wrap(asked: &LinkWrap) -> Result<Wrap, NoForm> {
    const WHAT: &str = "the key for a person";
    let sealed = sealed(asked.envelope.as_bytes(), WHAT)?;
    Wrap::new(asked.member, asked.key, sealed).map_err(|_| NoForm(WHAT))
}

/// # Errors
///
/// A wrapped key that is too short for one.
pub fn wraps(asked: &[LinkWrap]) -> Result<Vec<Wrap>, NoForm> {
    asked.iter().map(wrap).collect()
}

/// # Errors
///
/// More bytes than libs/links takes.
pub fn password(asked: &Setting<PasswordRecord>) -> Result<Option<OpaqueRecord>, NoForm> {
    from_setting(asked, |record| {
        OpaqueRecord::new(record.as_bytes().to_vec())
    })
    .transpose()
    .map_err(|_| NoForm("the record of a password"))
}

#[must_use]
pub fn audience(asked: &wire::Audience) -> links::Audience {
    match asked {
        wire::Audience::Anyone => links::Audience::Anyone,
        wire::Audience::SignedIn => links::Audience::SignedIn,
        wire::Audience::Members => links::Audience::Members,
        wire::Audience::Groups { groups } => links::Audience::Groups {
            groups: groups.as_slice().iter().copied().collect(),
        },
        wire::Audience::People { people } => links::Audience::People {
            people: people.as_slice().iter().copied().collect(),
        },
        wire::Audience::Approval => links::Audience::Approval,
    }
}

#[must_use]
pub const fn kind(asked: wire::LinkKind) -> links::LinkKind {
    match asked {
        wire::LinkKind::File => links::LinkKind::File,
        wire::LinkKind::Selection => links::LinkKind::Selection,
        wire::LinkKind::FolderSnapshot => links::LinkKind::FolderSnapshot,
        wire::LinkKind::FolderLive => links::LinkKind::FolderLive,
        wire::LinkKind::Version => links::LinkKind::Version,
    }
}

const fn rights(asked: wire::Rights) -> links::Rights {
    match asked {
        wire::Rights::Download => links::Rights::Download,
        wire::Rights::PreviewOnly => links::Rights::PreviewOnly,
    }
}

const fn notify(asked: wire::Notify) -> links::Notify {
    match asked {
        wire::Notify::Never => links::Notify::Never,
        wire::Notify::FirstOpen => links::Notify::FirstOpen,
        wire::Notify::EveryOpen => links::Notify::EveryOpen,
    }
}

const fn span(seconds: &Seconds) -> Span {
    Span::secs(seconds.get())
}

/// The type of a limit in azlin/1 ends where the one of libs/links does, so nothing is cut off here.
fn count(limit: &CountLimit) -> u32 {
    u32::try_from(limit.get()).unwrap_or(u32::MAX)
}

fn devices(limit: &DevicesLimit) -> u16 {
    u16::try_from(limit.get()).unwrap_or(u16::MAX)
}

#[must_use]
pub const fn request(id: &azlin_regbase::RequestId) -> links::RequestId {
    links::RequestId::from_bytes(*id.as_bytes())
}

#[must_use]
pub const fn log(name: &LogName) -> links::LogId {
    links::LogId::from_bytes(*name.as_bytes())
}

/// # Errors
///
/// A sealed title or message that is too short for one.
pub fn options(
    asked: &wire::LinkOptions,
    of_kind: wire::LinkKind,
    has_password: bool,
) -> Result<links::LinkOptions, NoForm> {
    let title = from_setting(&asked.title, |title| title.as_bytes().to_vec());
    let message = from_setting(&asked.message, |message| message.as_bytes().to_vec());
    Ok(links::LinkOptions {
        audience: audience(&asked.audience),
        password: has_password,
        app_only: is_on(asked.app_only),
        kind: kind(of_kind),
        subfolders: is_on(asked.subfolders),
        not_before: from_setting(&asked.not_before, |time| *time),
        expires_at: from_setting(&asked.expires, |time| *time),
        expires_after_open: from_setting(&asked.expires_after_open, span),
        idle_expiry: from_setting(&asked.idle_expiry, span),
        one_time: is_on(asked.one_time),
        max_downloads: from_setting(&asked.most_downloads, count),
        bytes_cap: from_setting(&asked.most_bytes, |most| ByteCount::new(most.get())),
        max_devices: from_setting(&asked.most_devices, devices),
        rights: rights(asked.rights),
        allow_upload: is_on(asked.upload),
        edit: is_on(asked.edit),
        comment: is_on(asked.comment),
        allow_reshare: is_on(asked.reshare),
        watermark: is_on(asked.watermark),
        notify: notify(asked.notify),
        open_log: is_on(asked.open_log),
        title: sealed_setting(title.as_deref(), "the title")?,
        message: sealed_setting(message.as_deref(), "the message")?,
        slug: from_setting(&asked.slug, Clone::clone),
    })
}

/// The change of one option.
///
/// # Errors
///
/// A sealed value that is too short for one.
pub fn change(asked: &wire::LinkChange) -> Result<Change, NoForm> {
    use wire::LinkChange as Asked;
    Ok(match asked {
        Asked::AppOnly { to } => Change::AppOnly(is_on(*to)),
        Asked::NotBefore { to } => Change::NotBefore(from_setting(to, |time| *time)),
        Asked::Expires { to } => Change::ExpiresAt(from_setting(to, |time| *time)),
        Asked::ExpiresAfterOpen { to } => Change::ExpiresAfterOpen(from_setting(to, span)),
        Asked::IdleExpiry { to } => Change::IdleExpiry(from_setting(to, span)),
        Asked::OneTime { to } => Change::OneTime(is_on(*to)),
        Asked::MostDownloads { to } => Change::MaxDownloads(from_setting(to, count)),
        Asked::MostBytes { to } => {
            Change::BytesCap(from_setting(to, |most| ByteCount::new(most.get())))
        }
        Asked::MostDevices { to } => Change::MaxDevices(from_setting(to, devices)),
        Asked::Rights { to } => Change::Rights(rights(*to)),
        Asked::Upload { to } => Change::AllowUpload(is_on(*to)),
        Asked::Edit { to } => Change::Edit(is_on(*to)),
        Asked::Comment { to } => Change::Comment(is_on(*to)),
        Asked::Reshare { to } => Change::AllowReshare(is_on(*to)),
        Asked::Watermark { to } => Change::Watermark(is_on(*to)),
        Asked::Notify { to } => Change::Notify(notify(*to)),
        Asked::OpenLog { to } => Change::OpenLog(is_on(*to)),
        Asked::Title { to } => Change::Title(sealed_setting(
            from_setting(to, |title| title.as_bytes().to_vec()).as_deref(),
            "the title",
        )?),
        Asked::Message { to } => Change::Message(sealed_setting(
            from_setting(to, |message| message.as_bytes().to_vec()).as_deref(),
            "the message",
        )?),
        Asked::Slug { to } => Change::Slug(from_setting(to, Clone::clone)),
        Asked::Request { to } => Change::PairRequest(request(&to.id)),
        Asked::Comments { to } => Change::PairCommentLog(log(to)),
        Asked::Person { wrap: asked } => Change::AddWrap(wrap(asked)?),
    })
}

/// The row of libs/links for a row of the registry.
///
/// # Errors
///
/// A value that no link can have.
pub fn row_of(now: &LinkNow, used: Counters) -> Result<LinkRow, NoForm> {
    let what = now.what.header();
    let parts = now.parts.header();
    let password = password(&parts.password)?;
    let wraps = wraps(parts.wraps.as_slice())?;
    let count = wraps.len();
    let wraps: std::collections::BTreeMap<_, _> = wraps
        .into_iter()
        .map(|wrap| (wrap.member(), wrap))
        .collect();
    if wraps.len() != count {
        return Err(NoForm("the list of people"));
    }
    Ok(LinkRow {
        id: what.link,
        space: what.space,
        created_by: now.by,
        options: options(&what.options, what.kind, password.is_some())?,
        manifest_object: object_ref(&what.manifest)?,
        grants: grants(parts.grants.as_slice())?,
        opaque_record: password,
        wraps,
        request_id: from_setting(&what.request, |shown| request(&shown.id)),
        comment_log: from_setting(&what.comments, log),
        counters: used,
        pauses: now.pauses,
        revoked_at: now.ended,
        created_at: now.made,
        keyed_at: now.keyed,
    })
}

// ---- to azlin/1 ----

#[must_use]
pub const fn option_name(name: OptionName) -> LinkOption {
    match name {
        OptionName::Audience => LinkOption::Audience,
        OptionName::Password => LinkOption::Password,
        OptionName::AppOnly => LinkOption::AppOnly,
        OptionName::Kind => LinkOption::Kind,
        OptionName::Subfolders => LinkOption::Subfolders,
        OptionName::NotBefore => LinkOption::NotBefore,
        OptionName::ExpiresAt => LinkOption::Expires,
        OptionName::ExpiresAfterOpen => LinkOption::ExpiresAfterOpen,
        OptionName::IdleExpiry => LinkOption::IdleExpiry,
        OptionName::OneTime => LinkOption::OneTime,
        OptionName::MaxDownloads => LinkOption::MostDownloads,
        OptionName::BytesCap => LinkOption::MostBytes,
        OptionName::MaxDevices => LinkOption::MostDevices,
        OptionName::Rights => LinkOption::Rights,
        OptionName::AllowUpload => LinkOption::Upload,
        OptionName::Edit => LinkOption::Edit,
        OptionName::Comment => LinkOption::Comment,
        OptionName::AllowReshare => LinkOption::Reshare,
        OptionName::Watermark => LinkOption::Watermark,
        OptionName::Notify => LinkOption::Notify,
        OptionName::OpenLog => LinkOption::OpenLog,
        OptionName::Title => LinkOption::Title,
        OptionName::Message => LinkOption::Message,
        OptionName::Slug => LinkOption::Slug,
    }
}

/// Each name once, in the order of the numbers.
#[must_use]
pub fn option_names(names: impl IntoIterator<Item = OptionName>) -> Vec<LinkOption> {
    let names: std::collections::BTreeSet<LinkOption> =
        names.into_iter().map(option_name).collect();
    names.into_iter().collect()
}

#[must_use]
pub const fn paused_by(by: links::PausedBy) -> wire::PausedBy {
    match by {
        links::PausedBy::Owner => wire::PausedBy::Owner,
        links::PausedBy::Reports => wire::PausedBy::Reports,
        links::PausedBy::Operator => wire::PausedBy::Operator,
    }
}

fn audience_out(audience: &links::Audience) -> Result<wire::Audience, NoForm> {
    const WHAT: NoForm = NoForm("the audience");
    Ok(match audience {
        links::Audience::Anyone => wire::Audience::Anyone,
        links::Audience::SignedIn => wire::Audience::SignedIn,
        links::Audience::Members => wire::Audience::Members,
        links::Audience::Groups { groups } => wire::Audience::Groups {
            groups: List::new(groups.iter().copied().collect()).ok_or(WHAT)?,
        },
        links::Audience::People { people } => wire::Audience::People {
            people: List::new(people.iter().copied().collect()).ok_or(WHAT)?,
        },
        links::Audience::Approval => wire::Audience::Approval,
    })
}

const fn kind_out(kind: links::LinkKind) -> wire::LinkKind {
    match kind {
        links::LinkKind::File => wire::LinkKind::File,
        links::LinkKind::Selection => wire::LinkKind::Selection,
        links::LinkKind::FolderSnapshot => wire::LinkKind::FolderSnapshot,
        links::LinkKind::FolderLive => wire::LinkKind::FolderLive,
        links::LinkKind::Version => wire::LinkKind::Version,
    }
}

const fn rights_out(rights: links::Rights) -> wire::Rights {
    match rights {
        links::Rights::Download => wire::Rights::Download,
        links::Rights::PreviewOnly => wire::Rights::PreviewOnly,
    }
}

const fn notify_out(notify: links::Notify) -> wire::Notify {
    match notify {
        links::Notify::Never => wire::Notify::Never,
        links::Notify::FirstOpen => wire::Notify::FirstOpen,
        links::Notify::EveryOpen => wire::Notify::EveryOpen,
    }
}

fn options_out(options: &links::LinkOptions) -> Result<wire::LinkOptions, NoForm> {
    let seconds = |span: Span| Seconds::new(span.as_secs());
    let bytes = |sealed: &Sealed| sealed.as_bytes().to_vec();
    Ok(wire::LinkOptions {
        audience: audience_out(&options.audience)?,
        app_only: switch(options.app_only),
        subfolders: switch(options.subfolders),
        not_before: to_setting(options.not_before),
        expires: to_setting(options.expires_at),
        expires_after_open: limit(
            options.expires_after_open,
            seconds,
            "the time after an open",
        )?,
        idle_expiry: limit(options.idle_expiry, seconds, "the time without an open")?,
        one_time: switch(options.one_time),
        most_downloads: limit(
            options.max_downloads,
            |most| CountLimit::new(u64::from(most)),
            "the number of downloads",
        )?,
        most_bytes: limit(
            options.bytes_cap,
            |most| BytesLimit::new(most.get()),
            "the number of bytes",
        )?,
        most_devices: limit(
            options.max_devices,
            |most| DevicesLimit::new(u64::from(most)),
            "the number of devices",
        )?,
        rights: rights_out(options.rights),
        upload: switch(options.allow_upload),
        edit: switch(options.edit),
        comment: switch(options.comment),
        reshare: switch(options.allow_reshare),
        watermark: switch(options.watermark),
        notify: notify_out(options.notify),
        open_log: switch(options.open_log),
        title: limit(
            options.title.as_ref().map(bytes),
            SealedTitle::new,
            "the title",
        )?,
        message: limit(
            options.message.as_ref().map(bytes),
            SealedMessage::new,
            "the message",
        )?,
        slug: to_setting(options.slug.clone()),
    })
}

/// What a link names and libs/links does not keep, because it compares only a short form of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// The sealed list of what the link shows.
    pub manifest: ObjectName,
    /// The file request with its key. The key is sealed with the key of the link, and no server reads it.
    pub request: Setting<LinkRequest>,
}

/// The question that would make this link.
///
/// # Errors
///
/// A value that azlin/1 cannot write, or names that are not those of this row.
pub fn what_of(row: &LinkRow, names: Named) -> Result<wire::LinkCreate, NoForm> {
    let Named {
        manifest,
        request: shown,
    } = names;
    if object_ref(&manifest)? != row.manifest_object {
        return Err(NoForm("the list of what it shows"));
    }
    if from_setting(&shown, |shown| request(&shown.id)) != row.request_id {
        return Err(NoForm("the file request"));
    }
    Ok(wire::LinkCreate {
        link: row.id,
        space: row.space,
        kind: kind_out(row.options.kind),
        manifest,
        options: options_out(&row.options)?,
        request: shown,
        comments: to_setting(
            row.comment_log
                .map(|id| LogName::from_bytes(*id.as_bytes())),
        ),
    })
}

/// The parts with the people of this row. Everything else belongs to the key and stays.
///
/// # Errors
///
/// A key for a person that is longer than azlin/1 writes.
pub fn parts_of(row: &LinkRow, before: &wire::LinkParts) -> Result<wire::LinkParts, NoForm> {
    const WHAT: NoForm = NoForm("the key for a person");
    let wraps = row
        .wraps
        .values()
        .map(|wrap| {
            Ok(LinkWrap {
                member: wrap.member(),
                key: wrap.key(),
                envelope: Envelope::new(wrap.sealed().as_bytes().to_vec()).ok_or(WHAT)?,
            })
        })
        .collect::<Result<Vec<_>, NoForm>>()?;
    Ok(wire::LinkParts {
        wraps: List::new(wraps).ok_or(WHAT)?,
        ..before.clone()
    })
}

#[cfg(test)]
#[path = "forms_test.rs"]
mod tests;
