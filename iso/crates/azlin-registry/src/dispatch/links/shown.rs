//! What a visitor gets of a link: the page in front of it, the open link, and what his credential says.
//!
//! The row of a link has more than that. [`azlin_wire::verbs::LinkParts::own`] is the key of the link, sealed for those who manage it. No function
//! of this file reads it, so no visitor gets it: with it a guest whose link ended yesterday could keep the way to the next one.

use azlin_creds::{LogRef, RequestRef, Scope, Scopes, ScopesError};
use azlin_links::credential::{CredentialClaims, CredentialSpec, LinkScope};
use azlin_links::{LogId, PublicLinkId, RequestId};
use azlin_regbase::{LeaderTime, MemberId};
use azlin_wire::values::{CredentialBytes, Envelope, Setting, Switch};
use azlin_wire::verbs::{LinkFace, OpenLink};

use crate::check::{link_of, link_ref, Known, Reach};
use crate::share_rows::LinkNow;

/// The page in front of a link. The title and the message are sealed with the key in its address, so a server that shows them cannot read them.
pub fn face(row: &LinkNow) -> LinkFace {
    let what = row.what.header();
    LinkFace {
        kind: what.kind,
        title: what.options.title.clone(),
        message: what.options.message.clone(),
        password: match row.parts.header().password {
            Setting::Is(_) => Switch::On,
            Setting::Unset => Switch::Off,
        },
        app_only: what.options.app_only,
        open_log: what.options.open_log,
    }
}

/// The open link. `member` is the one who opened it, if we know him: for a link to named people he gets his own copy of its key, and nobody else's.
pub fn opened(
    row: &LinkNow,
    credential: CredentialBytes,
    until: LeaderTime,
    member: Option<&MemberId>,
) -> OpenLink {
    let what = row.what.header();
    let wraps = row.parts.header().wraps.as_slice();
    let his = member.and_then(|member| wraps.iter().find(|wrap| wrap.member == *member));
    let when = |on: Switch| on == Switch::On;
    OpenLink {
        link: row.link(),
        space: row.space(),
        kind: what.kind,
        manifest: what.manifest.clone(),
        credential,
        until,
        rights: what.options.rights,
        watermark: what.options.watermark,
        title: what.options.title.clone(),
        message: what.options.message.clone(),
        key: his.map_or(Setting::Unset, |wrap| -> Setting<Envelope> {
            Setting::Is(wrap.envelope.clone())
        }),
        request: if when(what.options.upload) {
            what.request.clone()
        } else {
            Setting::Unset
        },
        comments: if when(what.options.comment) {
            what.comments.clone()
        } else {
            Setting::Unset
        },
    }
}

/// What the credential of a visitor may do, in the words of a credential.
///
/// # Errors
/// More than a credential takes. A link gives three at the most.
pub fn scopes(spec: &CredentialSpec) -> Result<Scopes, ScopesError> {
    let scopes = spec.scopes.iter().map(|scope| match scope {
        LinkScope::Read(link) => Scope::LinkRead {
            link: link_ref(link),
        },
        LinkScope::RequestUpload(request) => Scope::RequestUpload {
            request: RequestRef::from_bytes(*request.as_bytes()),
        },
        LinkScope::LogAppend(log) => Scope::LogAppend {
            log: LogRef::from_bytes(*log.as_bytes()),
        },
    });
    Scopes::new(scopes.collect())
}

/// The link whose credential somebody has shown. `None`: it is the credential of a person or of an app.
#[must_use]
pub fn link_in(known: &Known) -> Option<PublicLinkId> {
    let Reach::Only(scopes) = &known.reach else {
        return None;
    };
    scopes.as_slice().iter().find_map(|scope| match scope {
        Scope::LinkRead { link } => link_of(link),
        Scope::RequestUpload { .. }
        | Scope::LogAppend { .. }
        | Scope::App(_)
        | Scope::Recovering
        | Scope::AppItself => None,
    })
}

/// The credential of a link that somebody has shown, in the words of libs/links. `None`: it is the credential of a person or of an app.
pub fn shown(known: &Known) -> Option<CredentialClaims> {
    let Reach::Only(scopes) = &known.reach else {
        return None;
    };
    let of_a_link = |scope: &Scope| match scope {
        Scope::LinkRead { link } => link_of(link).map(LinkScope::Read),
        Scope::RequestUpload { request } => Some(LinkScope::RequestUpload(RequestId::from_bytes(
            *request.as_bytes(),
        ))),
        Scope::LogAppend { log } => Some(LinkScope::LogAppend(LogId::from_bytes(*log.as_bytes()))),
        Scope::App(_) | Scope::Recovering | Scope::AppItself => None,
    };
    let scopes: Option<Vec<LinkScope>> = scopes.as_slice().iter().map(of_a_link).collect();
    let scopes = scopes?;
    let reads = scopes
        .iter()
        .any(|scope| matches!(scope, LinkScope::Read(_)));
    reads.then(|| CredentialClaims::new(known.since, known.until, scopes))
}
