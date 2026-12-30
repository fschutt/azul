//! Links for people without an account.

use azlin_links::{PublicLinkId, Slug};
use azlin_wire::{
    ids::{DeviceToken, LinkRevision, LoginId, ObjectName},
    values::*,
    verbs::*,
};

use super::{envelope, group, key, list, log, member, pack, request, space, time, Rows, NOW};

/// The link `aaaaaaaaaaia`.
fn link() -> PublicLinkId {
    PublicLinkId::from_bytes([0, 0, 0, 0, 0, 0, 1, 0]).unwrap()
}

/// The link `aaaaaaaaaaib`, with a new key.
fn next_link() -> PublicLinkId {
    PublicLinkId::from_bytes([0, 0, 0, 0, 0, 0, 1, 1]).unwrap()
}

fn revision(number: u64) -> LinkRevision {
    LinkRevision::new(number).unwrap()
}

fn manifest() -> ObjectName {
    ObjectName::Pack { id: pack().1 }
}

fn title() -> Setting<SealedTitle> {
    Setting::Is(SealedTitle::new(vec![0x3e]).unwrap())
}

/// The file request of a link, with its public key as the maker of the link sealed it.
fn link_request() -> LinkRequest {
    LinkRequest {
        id: request(),
        key: SealedRequestKey::new(vec![0x3d]).unwrap(),
    }
}

/// The key of a link, for those who manage it.
fn own() -> SealedLinkKey {
    SealedLinkKey::new(vec![0x3c]).unwrap()
}

/// Each option has another value than its neighbours where it can, so that two that change places are noticed.
fn options(audience: Audience) -> LinkOptions {
    LinkOptions {
        audience,
        app_only: Switch::On,
        subfolders: Switch::Off,
        not_before: Setting::Is(time(NOW)),
        expires: Setting::Is(time(NOW + 1)),
        expires_after_open: Setting::Is(Seconds::new(3600).unwrap()),
        idle_expiry: Setting::Is(Seconds::new(7200).unwrap()),
        one_time: Switch::On,
        most_downloads: Setting::Is(CountLimit::new(5).unwrap()),
        most_bytes: Setting::Is(BytesLimit::new(6).unwrap()),
        most_devices: Setting::Is(DevicesLimit::new(7).unwrap()),
        rights: Rights::PreviewOnly,
        upload: Switch::Off,
        edit: Switch::On,
        comment: Switch::Off,
        reshare: Switch::On,
        watermark: Switch::Off,
        notify: Notify::EveryOpen,
        open_log: Switch::On,
        title: title(),
        message: Setting::Is(SealedMessage::new(vec![0x3f]).unwrap()),
        slug: Setting::Is(Slug::parse("summer-2026").unwrap()),
    }
}

fn grants() -> List<LinkGrant, 0, { azlin_wire::limits::LINK_GRANTS_MOST }> {
    list(vec![
        LinkGrant {
            object: manifest(),
            part: PartOfObject::Whole,
        },
        LinkGrant {
            object: manifest(),
            part: PartOfObject::Bytes {
                from: ReadBytes::new(40).unwrap(),
                count: ReadLength::new(300).unwrap(),
            },
        },
    ])
}

fn wrap() -> LinkWrap {
    LinkWrap {
        member: member(),
        key: key(),
        envelope: envelope(),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    making(rows);
    changing(rows);
    listing(rows);
    opening(rows);
}

fn making(rows: &mut Rows) {
    rows.ask(LinkCreate {
        link: link(),
        space: space(),
        kind: LinkKind::FolderLive,
        manifest: manifest(),
        options: options(Audience::People {
            people: list(vec![member()]),
        }),
        request: Setting::Is(link_request()),
        comments: Setting::Is(log()),
    });
    rows.add(
        "link_create",
        "body",
        &LinkParts {
            grants: grants(),
            password: Setting::Is(PasswordRecord::new(vec![0x40]).unwrap()),
            wraps: list(vec![wrap()]),
            own: own(),
        },
    );
    rows.answer::<LinkCreate>(
        "",
        &LinkCreateAnswer {
            outcome: LinkMade::Now {
                again: Again::Now,
                time: time(NOW),
                forced: list(vec![LinkOption::Expires, LinkOption::Slug]),
                changed: revision(1),
            },
        },
    );
}

fn changing(rows: &mut Rows) {
    rows.ask(LinkUpdate {
        link: link(),
        seen: revision(3),
        change: LinkUpdating::Rotate {
            to: next_link(),
            kind: LinkKind::FolderSnapshot,
            subfolders: Switch::On,
            audience: Audience::Groups {
                groups: list(vec![group()]),
            },
            manifest: manifest(),
            request: Setting::Unset,
            title: title(),
            message: Setting::Unset,
        },
    });
    rows.add(
        "link_update",
        "body with options",
        &LinkChanges {
            changes: list(vec![
                LinkChange::Expires { to: Setting::Unset },
                LinkChange::Rights {
                    to: Rights::Download,
                },
                LinkChange::Person { wrap: wrap() },
            ]),
        },
    );
    rows.add(
        "link_update",
        "body for a new version",
        &LinkGrants { grants: grants() },
    );
    rows.answer::<LinkUpdate>(
        "",
        &LinkUpdateAnswer {
            outcome: LinkUpdated::NeedsNewKey {
                options: list(vec![LinkOption::Audience]),
            },
        },
    );
    rows.answer::<LinkUpdate>(
        " when it is done",
        &LinkUpdateAnswer {
            outcome: LinkUpdated::Now {
                again: Again::Already,
                forced: list(vec![]),
                changed: revision(4),
            },
        },
    );

    rows.ask(LinkRevoke {
        links: list(vec![link()]),
    });
    rows.answer::<LinkRevoke>(
        "",
        &LinkRevokeAnswer {
            outcomes: list(vec![LinkEnded::Already]),
        },
    );
}

fn listing(rows: &mut Rows) {
    rows.ask(LinkList {
        of: LinksOf::Space { space: space() },
        after: AfterLink::Link { link: link() },
        most: Count::new(1000).unwrap(),
    });
    rows.answer::<LinkList>(
        "",
        &LinkListAnswer {
            rows: azlin_wire::values::Rows::new(1).unwrap(),
            rest: Rest::End,
        },
    );
    rows.add(
        "link_list",
        "document of the answer",
        &Link {
            link: link(),
            space: space(),
            by: member(),
            made: time(NOW - 1),
            kind: LinkKind::File,
            manifest: manifest(),
            options: options(Audience::Anyone),
            password: Switch::On,
            state: LinkState::Paused {
                by: list(vec![PausedBy::Owner, PausedBy::Reports]),
            },
            used: LinkUse {
                downloads: Amount::of(2),
                bytes: Amount::of(600),
                devices: Amount::of(1),
                first_open: Setting::Is(time(NOW)),
                last_open: Setting::Is(time(NOW + 1)),
            },
            request: Setting::Unset,
            comments: Setting::Is(log()),
            changed: revision(4),
            own: Setting::Is(own()),
        },
    );
}

fn opening(rows: &mut Rows) {
    rows.ask(LinkResolve {
        asked: AskedLink::Slug {
            slug: Slug::parse("summer-2026").unwrap(),
        },
        step: LinkStep::OpenAndBeNamed,
        device: Setting::Is(DeviceToken::from_bytes([0x1f; 16])),
    });
    rows.answer::<LinkResolve>(
        "",
        &LinkResolveAnswer {
            outcome: LinkOpened::Open,
        },
    );
    rows.answer::<LinkResolve>(
        " when the time is over",
        &LinkResolveAnswer {
            outcome: LinkOpened::Expired {
                by: LinkExpiry::Idle,
            },
        },
    );
    rows.answer::<LinkResolve>(
        " when somebody has to let him in",
        &LinkResolveAnswer {
            outcome: LinkOpened::AskFirst {
                request: Setting::Is(link_request()),
            },
        },
    );
    rows.add(
        "link_resolve",
        "body with the page in front",
        &LinkFace {
            kind: LinkKind::Selection,
            title: title(),
            message: Setting::Unset,
            password: Switch::On,
            app_only: Switch::Off,
            open_log: Switch::On,
        },
    );
    rows.add(
        "link_resolve",
        "body with the open link",
        &OpenLink {
            link: link(),
            space: space(),
            kind: LinkKind::Version,
            manifest: manifest(),
            credential: CredentialBytes::new(vec![0xc0, 0xc1]).unwrap(),
            until: time(NOW + 900),
            rights: Rights::Download,
            watermark: Switch::On,
            title: title(),
            message: Setting::Unset,
            key: Setting::Is(envelope()),
            request: Setting::Is(link_request()),
            comments: Setting::Unset,
        },
    );

    rows.ask(LinkLogin {
        asked: AskedLink::Id { link: link() },
        step: LoginStep::Second {
            login: LoginId::from_bytes([0x20; 16]),
        },
    });
    rows.answer::<LinkLogin>(
        "",
        &LinkLoginAnswer {
            outcome: LoginOutcome::Wrong {
                left: GuessesLeft::new(3).unwrap(),
            },
        },
    );
    rows.answer::<LinkLogin>(
        " after too many guesses",
        &LinkLoginAnswer {
            outcome: LoginOutcome::TooMany {
                whose: Guesses::Everybodys,
                until: time(NOW),
            },
        },
    );
}
