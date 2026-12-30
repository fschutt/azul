use azlin_keys::{MemberId, Secret, SeededEntropy};
use azlin_wire::{
    ids::LinkRevision,
    values::{Amount, SealedLinkKey, Switch},
    verbs::{Audience, LinkKind, LinkOptions, LinkState, LinkUse},
};
use zeroize::Zeroizing;

use super::*;
use crate::{
    make::plain,
    request::SendTo,
    testing::{id, manifest, send_to, KEY, NOON, SPACE},
    text::{seal_message, seal_title},
};

const BASE: &str = "https://drive.azlin.io";

fn space_key(epoch: Epoch) -> SealKey {
    SealKey {
        epoch,
        key: Secret::from_bytes([3; 32]),
    }
}

/// The row of a link with a password, as the storage gives it to whoever made it.
fn row(request: &SendTo) -> Link {
    let mut entropy = SeededEntropy::from_u64(1);
    let own = Own {
        address: Zeroizing::new(KEY),
        password: Some(Zeroizing::new([2; 32])),
        people: None,
    };
    let opens = own.opens().unwrap();
    let copy = own.seal(&SPACE, id(), &space_key(Epoch::FIRST), &mut entropy);
    Link {
        link: id(),
        space: SPACE,
        by: MemberId::from_bytes([1; 16]),
        made: NOON,
        kind: LinkKind::FolderLive,
        manifest: manifest(1),
        options: LinkOptions {
            title: Setting::Is(seal_title(&opens, "Offer\nfor Ben", &mut entropy).unwrap()),
            message: Setting::Is(seal_message(&opens, "Hello Ben", &mut entropy).unwrap()),
            ..plain(Audience::Anyone)
        },
        password: Switch::On,
        state: LinkState::Open,
        used: LinkUse {
            downloads: Amount::of(2),
            bytes: Amount::of(600),
            devices: Amount::of(1),
            first_open: Setting::Is(NOON),
            last_open: Setting::Is(NOON),
        },
        request: Setting::Is(request.seal(&KEY, &mut entropy).unwrap()),
        comments: Setting::Unset,
        changed: LinkRevision::new(4).unwrap(),
        own: Setting::Is(copy.unwrap()),
    }
}

fn texts(mine: &Mine) -> (Option<&str>, Option<&str>) {
    (mine.title.as_deref(), mine.message.as_deref())
}

#[test]
fn a_row_of_my_links_has_its_title_and_can_be_copied() {
    let anna = send_to(1);
    let mut mine = Mine::read(row(&anna), |epoch| Some(space_key(epoch)));
    assert_eq!(texts(&mine), (Some("Offer for Ben"), Some("Hello Ben")));
    let link = LinkUrl::new(BASE, id(), KEY).unwrap();
    assert_eq!(mine.address(BASE), Ok(link.clone()));
    assert_eq!(mine.request(), Some(SendBack::To(Box::new(anna))));

    let name: azlin_links::Slug = "offer-mueller".parse().unwrap();
    mine.row.options.slug = Setting::Is(name.clone());
    assert_eq!(mine.address(BASE), Ok(link.named(name)));
    assert_eq!(mine.address(""), Err(NoAddress::Base(UrlError::BadBase)));
}

/// A new device has the newest key of the space first, and gets the older ones a moment later.
#[test]
fn a_row_whose_key_is_not_here_yet_says_which_one_it_needs() {
    let mine = Mine::read(row(&send_to(1)), |_| None);
    let Keys::NotYet { needs } = &mine.keys else {
        panic!("{:?}", mine.keys)
    };
    assert_eq!(*needs, Epoch::FIRST);
    assert_eq!(texts(&mine), (None, None));
    assert_eq!(mine.address(BASE), Err(NoAddress::NotYet));
    assert_eq!(mine.request(), None);
}

/// Ben reads in the space and may not change this link. That is no fault, so the app does not tell him to make a new link.
#[test]
fn a_reader_of_the_space_sees_the_link_and_does_not_get_its_address() {
    let mut row = row(&send_to(1));
    row.own = Setting::Unset;
    let mine = Mine::read(row, |epoch| Some(space_key(epoch)));
    assert!(matches!(mine.keys, Keys::NotGiven), "{:?}", mine.keys);
    assert_eq!(texts(&mine), (None, None));
    assert_eq!(mine.address(BASE), Err(NoAddress::NotGiven));
    assert_eq!(mine.request(), None);
}

#[test]
fn a_copy_that_does_not_belong_to_the_link_is_no_address() {
    let short = SealedLinkKey::new(vec![1, 2]).unwrap();
    let other_link = {
        let mut entropy = SeededEntropy::from_u64(2);
        let own = Own {
            address: Zeroizing::new([5; 32]),
            password: None,
            people: None,
        };
        let id = "mnopqrstuvwx".parse().unwrap();
        own.seal(&SPACE, id, &space_key(Epoch::FIRST), &mut entropy)
            .unwrap()
    };
    for copy in [short, other_link] {
        let mut row = row(&send_to(1));
        row.own = Setting::Is(copy);
        let mine = Mine::read(row, |epoch| Some(space_key(epoch)));
        assert!(matches!(mine.keys, Keys::Broken), "{:?}", mine.keys);
        assert_eq!(texts(&mine), (None, None));
        assert_eq!(mine.address(BASE), Err(NoAddress::Broken));
    }
}
