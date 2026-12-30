//! A page of the list of links, as a server could make one up, and what stands beside a change.

use azlin_regbase::{LeaderTime, MemberId};
use azlin_seams::SpaceId;
use azlin_wire::{
    ids::{LinkRevision, ObjectName},
    values::{Amount, List, Setting, Switch},
    verbs::{
        AfterLink, Audience, Link, LinkGrants, LinkKind, LinkOptions, LinkState, LinkUpdating,
        LinkUse, LinksOf, Notify, Rest, Rights,
    },
};

use super::{next_after, Beside};

const SPACE: SpaceId = SpaceId::from_bytes([4; 16]);

fn time() -> LeaderTime {
    LeaderTime::from_secs(1_800_000_000)
}

/// A link of this space. `id` has 12 letters, and the ids are in the order of the alphabet.
fn link(id: &str, space: SpaceId) -> Link {
    let options = LinkOptions {
        audience: Audience::Anyone,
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
    };
    let none = || Amount::new(0).unwrap();
    Link {
        link: id.parse().unwrap(),
        space,
        by: MemberId::from_bytes([3; 16]),
        made: time(),
        kind: LinkKind::File,
        manifest: ObjectName::Pack {
            id: azlin_content::PackId::from_bytes([5; 16]),
        },
        options,
        password: Switch::Off,
        state: LinkState::Open,
        used: LinkUse {
            downloads: none(),
            bytes: none(),
            devices: none(),
            first_open: Setting::Unset,
            last_open: Setting::Unset,
        },
        request: Setting::Unset,
        comments: Setting::Unset,
        changed: LinkRevision::new(1).unwrap(),
        own: Setting::Unset,
    }
}

#[test]
fn a_page_of_links_leads_on_and_never_back() {
    let all = LinksOf::Space { space: SPACE };
    let (one, two) = (link("aaaaaaaaaaaa", SPACE), link("aaaaaaaaaaba", SPACE));
    let behind = |link: &Link| AfterLink::Link { link: link.link };

    let page = [one.clone(), two.clone()];
    let next = next_after(all, AfterLink::Start, &page, Rest::More);
    assert_eq!(next, Some(Some(behind(&two))));
    assert_eq!(
        next_after(all, behind(&one), &[two.clone()], Rest::End),
        Some(None)
    );
    assert_eq!(
        next_after(all, AfterLink::Start, &[], Rest::End),
        Some(None)
    );

    // More is to come, and no link says where.
    assert_eq!(next_after(all, AfterLink::Start, &[], Rest::More), None);
    // One that stood in the page before, one twice, and two in the wrong order.
    assert_eq!(next_after(all, behind(&two), &page, Rest::More), None);
    let twice = [one.clone(), one.clone()];
    assert_eq!(next_after(all, AfterLink::Start, &twice, Rest::End), None);
    let back = [two.clone(), one.clone()];
    assert_eq!(next_after(all, AfterLink::Start, &back, Rest::End), None);

    // A link of another space, and another link than the one that was asked for.
    let other = [link("aaaaaaaaaaca", SpaceId::from_bytes([9; 16]))];
    assert_eq!(next_after(all, AfterLink::Start, &other, Rest::End), None);
    let only = LinksOf::One { link: one.link };
    let two = [two];
    assert_eq!(next_after(only, AfterLink::Start, &two, Rest::End), None);
}

#[test]
fn a_change_of_a_link_goes_out_with_its_own_body_only() {
    let grants = LinkGrants {
        grants: List::new(Vec::new()).unwrap(),
    };
    let manifest = || ObjectName::Pack {
        id: azlin_content::PackId::from_bytes([5; 16]),
    };
    let repoint = LinkUpdating::Repoint {
        manifest: manifest(),
    };
    assert!(Beside::Grants(&grants).for_change(&repoint).is_ok());
    assert!(Beside::Nothing.for_change(&LinkUpdating::Pause).is_ok());

    // A list without a grant and a list without a change have the same bytes, so the storage could not tell them apart.
    assert!(Beside::Grants(&grants)
        .for_change(&LinkUpdating::Options)
        .is_err());
    assert!(Beside::Grants(&grants)
        .for_change(&LinkUpdating::Resume)
        .is_err());
    assert!(Beside::Nothing.for_change(&repoint).is_err());
}
