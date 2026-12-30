use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

use azlin_linkkit::{
    testing::{send_to, shared, Packs, Storage, NOON, SPACE},
    visit::{Next, Program, Shown, Visit},
};
use azlin_regbase::MemberId;
use azlin_seams::Secret;
use azlin_wire::{
    ids::{Again, LinkRevision},
    values::Amount,
    verbs::{LinkGrants, LinkUse},
};

use super::*;

const BASE: &str = "https://drive.azlin.io";
const FILES: [(&str, &[u8]); 2] = [
    ("Offer/plan.txt", b"the plan"),
    ("Offer/price.txt", b"12 EUR"),
];

/// A storage in memory that keeps links, and the keys of the space.
#[derive(Default)]
struct Memory {
    inside: Mutex<Inside>,
    /// How often the space has got a new key.
    rekeyed: Mutex<u32>,
}

#[derive(Default)]
struct Inside {
    lists: BTreeMap<PackId, Vec<u8>>,
    links: BTreeMap<PublicLinkId, Link>,
    created: Vec<(LinkCreate, LinkParts)>,
    grants: Option<LinkGrants>,
    /// So many of the next answers get lost after the work was done.
    loses: usize,
    /// What it says to the next question in place of doing it.
    made: VecDeque<LinkMade>,
    updated: VecDeque<Result<LinkUpdated, Fault>>,
    revokes: Vec<usize>,
    due: Option<RekeyReason>,
}

impl Inside {
    fn answers<T>(&mut self, said: T) -> Result<T, Fault> {
        if self.loses == 0 {
            return Ok(said);
        }
        self.loses -= 1;
        Err(Fault::NoAnswer(NotDone::Unknown(azlin_client::Lost::Ended)))
    }
}

fn revision(number: u64) -> LinkRevision {
    LinkRevision::new(number).unwrap()
}

fn row(ask: &LinkCreate, parts: &LinkParts) -> Link {
    Link {
        link: ask.link,
        space: ask.space,
        by: MemberId::from_bytes([1; 16]),
        made: NOON,
        kind: ask.kind,
        manifest: ask.manifest.clone(),
        options: ask.options.clone(),
        password: match parts.password {
            Setting::Is(_) => Switch::On,
            Setting::Unset => Switch::Off,
        },
        state: LinkState::Open,
        used: LinkUse {
            downloads: Amount::of(0),
            bytes: Amount::of(0),
            devices: Amount::of(0),
            first_open: Setting::Unset,
            last_open: Setting::Unset,
        },
        request: ask.request.clone(),
        comments: ask.comments.clone(),
        changed: revision(1),
        own: Setting::Is(parts.own.clone()),
    }
}

impl LinkStorage for Memory {
    fn store(&self, space: SpaceId, list: SealedPack) -> Result<(), Fault> {
        assert_eq!(space, SPACE);
        self.inside
            .lock()
            .unwrap()
            .lists
            .insert(list.id(), list.into_bytes());
        Ok(())
    }

    fn read(&self, _space: SpaceId, list: PackId) -> Result<Found<Vec<u8>>, Fault> {
        let found = self.inside.lock().unwrap().lists.get(&list).cloned();
        Ok(found.map_or(Found::NotThere, Found::Here))
    }

    fn is_named(&self, _space: SpaceId, _list: PackId) {}

    fn create(&self, ask: &LinkCreate, parts: &LinkParts) -> Result<LinkMade, Fault> {
        let mut inside = self.inside.lock().unwrap();
        let ObjectName::Pack { id } = &ask.manifest else {
            panic!("{:?}", ask.manifest)
        };
        assert!(
            inside.lists.contains_key(id),
            "the list goes up before the link"
        );
        let was_there = inside.links.contains_key(&ask.link);
        inside.created.push((ask.clone(), parts.clone()));
        if let Some(said) = inside.made.pop_front() {
            return Ok(said);
        }
        inside.links.insert(ask.link, row(ask, parts));
        let again = if was_there {
            Again::Already
        } else {
            Again::Now
        };
        inside.answers(LinkMade::Now {
            again,
            time: NOON,
            forced: List::new(vec![LinkOption::Expires]).unwrap(),
            changed: revision(1),
        })
    }

    fn update(&self, ask: &LinkUpdate, beside: Beside<'_>) -> Result<LinkUpdated, Fault> {
        let mut inside = self.inside.lock().unwrap();
        if let Some(said) = inside.updated.pop_front() {
            return said;
        }
        match (&ask.change, beside) {
            (
                LinkUpdating::Rotate {
                    to,
                    manifest,
                    request,
                    title,
                    message,
                    ..
                },
                Beside::Parts(parts),
            ) => {
                if let Some(mut link) = inside.links.remove(&ask.link) {
                    link.link = *to;
                    link.manifest = manifest.clone();
                    link.request = request.clone();
                    link.options.title = title.clone();
                    link.options.message = message.clone();
                    link.own = Setting::Is(parts.own.clone());
                    inside.links.insert(*to, link);
                }
                inside.answers(LinkUpdated::Rotated {
                    again: Again::Now,
                    changed: revision(2),
                })
            }
            (LinkUpdating::Repoint { manifest }, Beside::Grants(grants)) => {
                inside.grants = Some(grants.clone());
                inside.links.get_mut(&ask.link).unwrap().manifest = manifest.clone();
                inside.answers(now())
            }
            (LinkUpdating::Pause, Beside::Nothing) => {
                let by = List::new(vec![PausedBy::Owner]).unwrap();
                inside.links.get_mut(&ask.link).unwrap().state = LinkState::Paused { by };
                inside.answers(now())
            }
            (LinkUpdating::Resume, Beside::Nothing) => {
                inside.links.get_mut(&ask.link).unwrap().state = LinkState::Open;
                inside.answers(now())
            }
            other => panic!("{other:?}"),
        }
    }

    fn revoke(&self, ask: &LinkRevoke) -> Result<Vec<LinkEnded>, Fault> {
        let mut inside = self.inside.lock().unwrap();
        let asked = ask.links.as_slice();
        inside.revokes.push(asked.len());
        let ended = asked.iter().map(|link| match inside.links.remove(link) {
            Some(_) => LinkEnded::Now,
            None => LinkEnded::NotThere,
        });
        let ended = ended.collect();
        inside.answers(ended)
    }

    /// Two links on a page.
    fn page(&self, of: LinksOf, after: AfterLink) -> Result<LinkPage, Fault> {
        let inside = self.inside.lock().unwrap();
        let asked = |link: &&Link| match of {
            LinksOf::Everything => panic!("only the links of this space are shown"),
            LinksOf::Space { space } => link.space == space,
            LinksOf::One { link: one } => link.link == one,
        };
        let behind = inside
            .links
            .values()
            .filter(asked)
            .filter(|link| match after {
                AfterLink::Start => true,
                AfterLink::Link { link: before } => before < link.link,
            });
        let mut links: Vec<Link> = behind.take(3).cloned().collect();
        let more = links.len() == 3;
        links.truncate(2);
        let last = links.last().map(|link| AfterLink::Link { link: link.link });
        Ok(LinkPage {
            links,
            next: last.filter(|_| more),
        })
    }

    fn key_due(&self, _space: SpaceId) -> Result<Option<RekeyReason>, Fault> {
        Ok(self.inside.lock().unwrap().due)
    }
}

fn now() -> LinkUpdated {
    LinkUpdated::Now {
        again: Again::Now,
        forced: List::new(Vec::new()).unwrap(),
        changed: revision(2),
    }
}

impl Memory {
    fn newest_epoch(&self) -> Epoch {
        Epoch::new(1 + *self.rekeyed.lock().unwrap()).unwrap()
    }
}

impl Keys for Memory {
    fn newest(&self) -> Result<SealKey, DriveError> {
        match self.numbered(self.newest_epoch()) {
            Read::Known(key) => Ok(key),
            Read::NotThere | Read::NotKnown(_) => panic!("the newest key is there"),
        }
    }

    fn numbered(&self, epoch: Epoch) -> Read<SealKey> {
        if epoch > self.newest_epoch() {
            return Read::NotThere;
        }
        Read::Known(SealKey {
            epoch,
            key: Secret::from_bytes([u8::try_from(epoch.get()).unwrap(); 32]),
        })
    }
}

/// Anna's device, the storage behind it, and the packs of the files of her space.
struct World {
    memory: Arc<Memory>,
    links: SpaceLinks,
}

impl World {
    fn new() -> World {
        let memory = Arc::new(Memory::default());
        World {
            links: SpaceLinks {
                storage: Arc::clone(&memory) as Arc<dyn LinkStorage>,
                keys: Arc::clone(&memory) as Arc<dyn Keys>,
                space: SPACE,
            },
            memory,
        }
    }

    fn inside(&self) -> std::sync::MutexGuard<'_, Inside> {
        self.memory.inside.lock().unwrap()
    }

    fn only(&self) -> Mine {
        let mine = self.links.mine().unwrap();
        assert_eq!((mine.links.len(), mine.rest), (1, Rest::End));
        mine.links.into_iter().next().unwrap()
    }
}

fn offer() -> (Share<'static>, Packs) {
    let (list, packs) = shared(&FILES, &mut OsEntropy);
    let share = Share {
        files: list.files,
        title: Some("Offer"),
        message: Some("Hello Ben"),
        ..Share::new(LinkKind::FolderSnapshot, Audience::Anyone)
    };
    (share, packs)
}

fn text(made: &MadeLink) -> String {
    made.address(BASE).unwrap().to_text().to_string()
}

#[test]
fn a_link_of_the_space_opens_for_a_visitor_and_stands_in_my_links() {
    let world = World::new();
    let (share, packs) = offer();
    let made = world.links.make(share).unwrap();
    assert_eq!(
        made.forced,
        [LinkOption::Expires],
        "the rules of the account want an end"
    );

    let (ask, parts) = world.inside().created[0].clone();
    let ObjectName::Pack { id } = &ask.manifest else {
        panic!("{:?}", ask.manifest)
    };
    let list = world.inside().lists[id].clone();
    let mut storage = Storage::after(ask, &parts, list, packs);
    let mut visit = Visit::new(made.address(BASE).unwrap(), Program::App);
    storage.drive(&mut visit);
    visit.open();
    storage.drive(&mut visit);
    let Next::Show(Shown::Files(files)) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(files.title.as_deref(), Some("Offer"));
    let names: Vec<&str> = files.list.files.iter().map(|file| &*file.name).collect();
    assert_eq!(names, ["Offer/plan.txt", "Offer/price.txt"]);

    let mine = world.only();
    assert_eq!(mine.title.as_deref(), Some("Offer"));
    assert_eq!(*mine.address(BASE).unwrap().to_text(), text(&made));
}

/// Without the question that is asked again, the person sees an error, presses the button once more, and two links are open.
#[test]
fn a_lost_answer_makes_one_link() {
    let world = World::new();
    world.inside().loses = 2;
    let made = world.links.make(offer().0).unwrap();
    let ids: Vec<PublicLinkId> = world
        .inside()
        .created
        .iter()
        .map(|(ask, _)| ask.link)
        .collect();
    assert_eq!(ids, [made.link; 3]);
    assert_eq!(world.only().row.link, made.link);

    // With no answer at all it is there too, and "My links" shows it.
    let world = World::new();
    world.inside().loses = 3;
    let why = world.links.make(offer().0).unwrap_err();
    assert!(
        matches!(
            why,
            LinkFault::Storage(Fault::NoAnswer(NotDone::Unknown(_)))
        ),
        "{why:?}"
    );
    assert_eq!(world.only().title.as_deref(), Some("Offer"));
}

#[test]
fn an_id_that_another_link_has_is_drawn_anew() {
    let world = World::new();
    world.inside().made.push_back(LinkMade::IdTaken);
    let made = world.links.make(offer().0).unwrap();
    {
        let inside = world.inside();
        let [(first, _), (second, _)] = inside.created.as_slice() else {
            panic!("{:?}", inside.created.len())
        };
        assert_ne!(first.link, second.link);
        assert_eq!(second.link, made.link);
        assert_eq!(
            (first.manifest == second.manifest, inside.lists.len()),
            (true, 1),
            "the list went up once"
        );
    }
    assert_eq!(*world.only().address(BASE).unwrap().to_text(), text(&made));
}

#[test]
fn a_link_that_the_storage_does_not_make_says_why() {
    let options = || List::new(vec![LinkOption::Audience]).unwrap();
    let named = vec![LinkOption::Audience];
    let said = [
        (LinkMade::SlugTaken, LinkFault::NameTaken),
        (
            LinkMade::PolicyForbids { options: options() },
            LinkFault::NotAllowed(named.clone()),
        ),
        (
            LinkMade::Contradicts { options: options() },
            LinkFault::Contradicts(named),
        ),
    ];
    for (said, why) in said {
        let world = World::new();
        world.inside().made.push_back(said);
        assert_eq!(world.links.make(offer().0).unwrap_err(), why);
    }
    let world = World::new();
    let nothing = Share::new(LinkKind::Selection, Audience::Anyone);
    let why = world.links.make(nothing).unwrap_err();
    assert_eq!(
        why,
        LinkFault::NotSealed(NoLink::List(azlin_linkkit::list::NotMade::Empty))
    );
    assert!(world.inside().lists.is_empty() && world.inside().created.is_empty());
}

/// Carl managed the space and could copy each of its links. He was taken out, so the link gets another address.
#[test]
fn a_new_address_shows_the_same_files_and_the_old_one_opens_nothing() {
    let world = World::new();
    let (share, _) = offer();
    let anna = send_to(1);
    let old = world
        .links
        .make(Share {
            request: Some(&anna),
            ..share
        })
        .unwrap();
    let before = world.only();

    // The space has no new key yet, and Carl has the one that counts.
    world.inside().due = Some(RekeyReason::Removal);
    assert_eq!(
        world.links.renew(&before, None).unwrap_err(),
        LinkFault::KeyDue
    );
    assert_eq!(world.only().row.link, old.link);

    world.inside().due = None;
    *world.memory.rekeyed.lock().unwrap() = 1;
    let new = world.links.renew(&before, None).unwrap();
    assert_ne!(new.link, old.link);
    let after = world.only();
    assert_eq!(*after.address(BASE).unwrap().to_text(), text(&new));
    assert_eq!(
        (after.title.as_deref(), after.message.as_deref()),
        (Some("Offer"), Some("Hello Ben"))
    );
    assert_eq!(after.request(), Some(SendBack::To(Box::new(anna))));

    let Setting::Is(copy) = &after.row.own else {
        panic!("{:?}", after.row.own)
    };
    assert_eq!(
        Own::sealed_with(copy),
        Epoch::new(2),
        "Carl does not have this key"
    );
    let ObjectName::Pack { id } = &after.row.manifest else {
        panic!("{:?}", after.row.manifest)
    };
    let sealed = world.inside().lists[id].clone();
    let files = keys_of(&after).unwrap().open_list(&sealed, &SPACE).unwrap();
    assert_eq!(files.files.len(), 2);
    assert!(keys_of(&before)
        .unwrap()
        .open_list(&sealed, &SPACE)
        .is_err());
}

/// Carl was a manager and is taken out. He could copy all links of the space.
#[test]
fn all_links_of_a_space_get_new_addresses() {
    let world = World::new();
    let make = |password| {
        let share = Share {
            password,
            ..offer().0
        };
        world.links.make(share).unwrap().link
    };
    let (open, locked, over) = (make(None), make(Some("apple tree")), make(None));
    world.inside().links.get_mut(&over).unwrap().state = LinkState::Ended { time: NOON };

    world.inside().due = Some(RekeyReason::Removal);
    let not_yet = world.links.renew_all().unwrap_err();
    assert_eq!(not_yet, LinkFault::KeyDue);
    assert!(world.links.one(open).unwrap().is_some(), "none was changed");

    world.inside().due = None;
    let renewed = world.links.renew_all().unwrap();
    let [new] = &renewed.done[..] else {
        panic!("{renewed:?}")
    };
    assert!(world.links.one(open).unwrap().is_none());
    assert_eq!(
        world.links.one(new.link).unwrap().unwrap().row.link,
        new.link
    );
    let [asks] = &renewed.need_password[..] else {
        panic!("{renewed:?}")
    };
    assert_eq!((asks.row.link, renewed.failed.len()), (locked, 0));

    // With the password it gets one too.
    let new = world.links.renew(asks, Some("apple tree")).unwrap();
    assert_ne!(new.link, locked);
    assert!(world.links.one(locked).unwrap().is_none());
}

#[test]
fn a_link_that_cannot_get_a_new_address_says_why() {
    let world = World::new();
    world.links.make(offer().0).unwrap();
    let link = world.only();

    let mut with_password = link.clone();
    with_password.row.password = Switch::On;
    assert_eq!(
        world.links.renew(&with_password, None).unwrap_err(),
        LinkFault::NeedsPassword
    );
    let mut for_some = link.clone();
    for_some.row.options.audience = Audience::Approval;
    assert_eq!(
        world.links.renew(&for_some, None).unwrap_err(),
        LinkFault::NamedPeople
    );
    let mut of_somebody = link.clone();
    of_somebody.keys = LinkKeys::NotGiven;
    assert_eq!(
        world.links.renew(&of_somebody, None).unwrap_err(),
        LinkFault::NoKeys(NoAddress::NotGiven)
    );

    // The storage names a file request of its own. A new address would hand it on as if Anna had made it.
    let other = world
        .links
        .make(Share {
            request: Some(&send_to(2)),
            ..offer().0
        })
        .unwrap();
    let mut swapped = link;
    swapped.row.request = world.inside().links[&other.link].request.clone();
    assert_eq!(
        world.links.renew(&swapped, None).unwrap_err(),
        LinkFault::NoKeys(NoAddress::Broken)
    );

    world.inside().lists.clear();
    swapped.row.request = Setting::Unset;
    assert_eq!(
        world.links.renew(&swapped, None).unwrap_err(),
        LinkFault::NoList
    );
}

#[test]
fn my_links_reads_every_page_and_shows_a_link_that_it_cannot_copy() {
    let world = World::new();
    let made: Vec<MadeLink> = (0..5)
        .map(|_| world.links.make(offer().0).unwrap())
        .collect();
    let somebody_elses = made[3].link;
    world.inside().links.get_mut(&somebody_elses).unwrap().own = Setting::Unset;
    let ended = made[4].link;
    world.inside().links.get_mut(&ended).unwrap().state = LinkState::Ended { time: NOON };

    let mine = world.links.mine().unwrap();
    assert_eq!((mine.links.len(), mine.rest), (5, Rest::End));
    for link in &mine.links {
        let copied = link.address(BASE);
        if link.row.link == somebody_elses {
            assert_eq!(
                (copied.unwrap_err(), link.title.as_deref()),
                (NoAddress::NotGiven, None)
            );
        } else {
            let one = made.iter().find(|one| one.link == link.row.link).unwrap();
            assert_eq!(*copied.unwrap().to_text(), text(one));
        }
    }
    assert!(mine.alive().all(|link| link.row.link != ended));
}

#[test]
fn a_live_folder_shows_the_files_that_it_has_now() {
    let world = World::new();
    let (share, _) = offer();
    let made = world
        .links
        .make(Share {
            kind: LinkKind::FolderLive,
            ..share
        })
        .unwrap();
    let (list, _) = shared(&[("Offer/new.txt", b"new")], &mut OsEntropy);
    let grants = list.grants().unwrap();
    world.links.show_now(&world.only(), list.files).unwrap();

    let link = world.only();
    assert_eq!(link.row.link, made.link, "the address stays");
    assert_eq!(world.inside().grants, Some(LinkGrants { grants }));
    let ObjectName::Pack { id } = &link.row.manifest else {
        panic!("{:?}", link.row.manifest)
    };
    let sealed = world.inside().lists[id].clone();
    let files = keys_of(&link).unwrap().open_list(&sealed, &SPACE).unwrap();
    assert_eq!(files.files[0].name, "Offer/new.txt");
}

#[test]
fn a_change_that_the_storage_does_not_make_says_why() {
    let world = World::new();
    world.links.make(offer().0).unwrap();
    let link = world.only();
    world.links.pause(&link).unwrap();
    assert!(matches!(world.only().row.state, LinkState::Paused { .. }));
    world.links.go_on(&link).unwrap();
    assert_eq!(world.only().row.state, LinkState::Open);

    let with = Lost::Link {
        changed: revision(9),
    };
    let conflict = Fault::NoAnswer(NotDone::Refused(azlin_client::Claimed::of(
        Conflict { with }.into(),
    )));
    let said = [
        (Err(conflict), LinkFault::ChangedMeanwhile),
        (Ok(LinkUpdated::Over), LinkFault::Over),
        (
            Ok(LinkUpdated::Frozen {
                by: PausedBy::Reports,
            }),
            LinkFault::Frozen(PausedBy::Reports),
        ),
        (Ok(LinkUpdated::NotLive), LinkFault::NotLive),
        // The answer to a question about a new key. "Paused" would be a guess.
        (
            Ok(LinkUpdated::IdTaken),
            LinkFault::Storage(Fault::NotConfirmed),
        ),
    ];
    for (said, why) in said {
        world.inside().updated.push_back(said);
        assert_eq!(world.links.pause(&link).unwrap_err(), why);
    }
    let both = vec![
        LinkChange::OneTime { to: Switch::On },
        LinkChange::OneTime { to: Switch::Off },
    ];
    assert!(
        world.links.change(&link, both).is_err(),
        "nobody can say which of the two counts"
    );
}

#[test]
fn ended_links_are_answered_in_the_order_of_the_question() {
    let world = World::new();
    let made = world.links.make(offer().0).unwrap();
    let nobodys: PublicLinkId = "abcdefghijkl".parse().unwrap();
    let ended = world.links.end(&[nobodys, made.link]).unwrap();
    assert_eq!(ended, [LinkEnded::NotThere, LinkEnded::Now]);
    assert!(world.inside().links.is_empty());

    // More than one question takes.
    let many = vec![nobodys; LINKS_MOST as usize + 1];
    assert_eq!(world.links.end(&many).unwrap().len(), many.len());
    assert_eq!(world.inside().revokes, [2, 1000, 1]);
    assert_eq!(world.links.end(&[]), Ok(Vec::new()));
}
