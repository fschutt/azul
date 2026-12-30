//! Links are made, changed, ended, listed and opened by the two teams of the test bed.
//!
//! Bob writes the photos and makes the link of most tests. Anna manages the photos. Carl reads the photos and manages the diary, in which nobody
//! else is.

use azlin_creds::{AppPerms, AppScope, Scope, Scopes};
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountRole, Again, DayStart, MemberKind, SpaceId};
use azlin_seams::{ByteCount, RestoreEpoch};
use azlin_spaces::GrantRole;
use azlin_wire::head::Header as _;
use azlin_wire::ids::LinkRevision;
use azlin_wire::values::{Count, List, SealedLinkKey, Setting, Switch};
use azlin_wire::verbs::{
    AfterLink, AskedLink, Audience, Link, LinkChange, LinkChanges, LinkCreate, LinkEnded, LinkKind,
    LinkList, LinkMade, LinkOpened, LinkParts, LinkResolve, LinkState, LinkStep, LinkUpdate,
    LinkUpdated, LinkUpdating, LinksOf, Notify, PartOfObject, PausedBy, Rest,
};

use super::list::{by_owner, list};
use super::look::Password;
use super::{look, Body, Counted, End, LinksCmd, LinksReply, Make, NoLink, Open, Update, Went};
use crate::canon::{from_slice, Writer};
use crate::check::tests::bed::{
    account, at, elsewhere, member, person, Bed, ANNA, BOB, CARL, DIARY, DORA, NOW, PHOTOS,
};
use crate::check::{Known, Reach};
use crate::dispatch::tests::support::CHECKS;
use crate::dispatch::{Checks, Entry, Order};
use crate::rows::{AccountDoor, AppFacts, AppScopes, MemberState};
use crate::said::Said;
use crate::share_rows::example::{grant, link_id, none_set, object};
use crate::share_rows::{BlockRow, LinkBlock, ShareFact};
use crate::store::{Change, RegistryRead as _, RegistryStore as _};
use crate::sync_rows::{
    FilesBack, NewestRestores, ObjectAt, ObjectChange, ObjectFact, ObjectMove, ObjectSeen,
    RestoreRow, SyncFact, SyncPart, SyncRow, SyncRowKey, CLUSTER,
};

/// The team, and what lies in its spaces.
struct Links {
    bed: Bed,
}

impl Links {
    fn new() -> Links {
        let mut links = Links { bed: Bed::new() };
        for space in [PHOTOS, DIARY] {
            links.has_object(space, 1);
            links.has_object(space, 9);
        }
        links
    }

    fn has_object(&mut self, space: SpaceId, n: u8) {
        let name = ObjectAt {
            account: account(),
            space,
            name: object(n),
        };
        let fact = ObjectFact {
            hash: azlin_content::PackName::from_bytes([n; 32]),
            length: ByteCount::new(1_000),
            created: at(0),
            seen: ObjectSeen::There,
        };
        self.bed.fx.reg.put_object(name, fact);
    }

    /// Gives the order `secs` seconds after the team began, and writes what comes of it.
    fn give_at(&mut self, secs: u64, cmd: &LinksCmd) -> LinksReply {
        let checks = Checks {
            teams: self.bed.teams(),
            ..CHECKS
        };
        let entry = Entry {
            ctx: self.bed.fx.ctx(1, at(secs).as_secs()),
            checks: &checks,
        };
        let applied = cmd.apply(&self.bed.fx.reg, &entry).unwrap();
        self.bed.fx.commit(&applied).unwrap();
        applied.reply
    }

    fn give(&mut self, cmd: &LinksCmd) -> LinksReply {
        self.give_at(NOW, cmd)
    }

    fn makes(&mut self, by: u8, n: u8, space: SpaceId) -> LinkMade {
        let make = self.make(by, n, space);
        made(self.give(&make))
    }

    fn make(&self, by: u8, n: u8, space: SpaceId) -> LinksCmd {
        LinksCmd::Make(Make {
            account: account(),
            by: self.bed.known(by),
            ask: Said::new(question(n, space)).unwrap(),
            parts: Said::new(parts(n)).unwrap(),
        })
    }

    fn update(&self, by: u8, n: u8, seen: LinkRevision, change: LinkUpdating) -> LinksCmd {
        LinksCmd::Update(Update {
            account: account(),
            by: self.bed.known(by),
            ask: Said::new(LinkUpdate {
                link: link_id(n),
                seen,
                change,
            })
            .unwrap(),
            body: Body::None,
        })
    }

    /// New values of options, for a link that nobody has changed before.
    fn options(&self, by: u8, n: u8, changes: Vec<LinkChange>) -> LinksCmd {
        LinksCmd::Update(Update {
            account: account(),
            by: self.bed.known(by),
            ask: Said::new(LinkUpdate {
                link: link_id(n),
                seen: LinkRevision::FIRST,
                change: LinkUpdating::Options,
            })
            .unwrap(),
            body: Body::Changes(
                Said::new(LinkChanges {
                    changes: List::new(changes).unwrap(),
                })
                .unwrap(),
            ),
        })
    }

    /// The link `n` gets a new key, and with it the number `to`.
    fn new_key(&self, by: u8, n: u8, to: u8) -> LinksCmd {
        LinksCmd::Update(Update {
            account: account(),
            by: self.bed.known(by),
            ask: Said::new(LinkUpdate {
                link: link_id(n),
                seen: LinkRevision::FIRST,
                change: LinkUpdating::Rotate {
                    to: link_id(to),
                    kind: LinkKind::File,
                    subfolders: Switch::Off,
                    audience: Audience::Anyone,
                    manifest: object(9),
                    request: Setting::Unset,
                    title: Setting::Unset,
                    message: Setting::Unset,
                },
            })
            .unwrap(),
            body: Body::Parts(Said::new(parts(to)).unwrap()),
        })
    }

    /// Makes `n` an app that reads in this space. The answer is its credential for it.
    fn is_an_app(&mut self, n: u8, space: SpaceId) -> Known {
        let (role, state) = (AccountRole::Member, MemberState::Active);
        let fx = &mut self.bed.fx;
        let mut row = fx.member_row(account(), member(n), role, state);
        row.kind = MemberKind::App;
        row.app = Some(AppFacts {
            apps: AppScopes::new(b"ci\n".to_vec()).unwrap(),
            expires_at: Some(DayStart::of(at(NOW))),
            attestation_policy: None,
        });
        fx.reg.seed(&[Change::PutMember(row)]);
        self.bed.grant(space, person(n), GrantRole::Viewer);
        let scope = Scope::App(AppScope {
            space,
            perms: AppPerms::READ,
        });
        let mut known = self.bed.known(n);
        known.who.device = None;
        known.reach = Reach::Only(Scopes::new(vec![scope]).unwrap());
        known
    }

    /// The operator blocks the link `n`, or opens it again.
    fn operator_says(&mut self, n: u8, is: LinkBlock) {
        self.bed.share(ShareFact::Block(BlockRow {
            link: link_id(n),
            is,
            at: at(NOW),
        }));
    }

    fn ends(&mut self, by: u8, links: &[PublicLinkId]) -> Vec<LinkEnded> {
        self.are_ended(self.bed.known(by), links)
    }

    fn are_ended(&mut self, by: Known, links: &[PublicLinkId]) -> Vec<LinkEnded> {
        let end = LinksCmd::End(End {
            account: account(),
            by,
            links: links.to_vec(),
        });
        match self.give(&end) {
            LinksReply::Ended(answer) => answer.into_header().outcomes.as_slice().to_vec(),
            other => panic!("{other:?}"),
        }
    }

    /// How many links open this file of the photos.
    fn links_of(&self, n: u8) -> u32 {
        let key = SyncRowKey::Of(PHOTOS, SyncPart::Object(object(n)));
        let row = self.bed.fx.reg.sync_row(&account(), &key).unwrap();
        match row.map(|row| row.fact) {
            None => 0,
            Some(SyncFact::Object(_, row)) => row.links,
            Some(other) => panic!("{other:?}"),
        }
    }

    /// Somebody whom nobody knows presses the button on the page of the link.
    fn open(&self, n: u8) -> LinksCmd {
        LinksCmd::Open(Open {
            account: account(),
            ask: Said::new(LinkResolve {
                asked: AskedLink::Id { link: link_id(n) },
                step: LinkStep::Open,
                device: Setting::Unset,
            })
            .unwrap(),
            by: None,
            password: Password::NotShown,
        })
    }

    fn is_opened(&mut self, n: u8) -> LinkOpened {
        let open = self.open(n);
        match self.give(&open) {
            LinksReply::Opened(answer) => answer.into_header().outcome,
            other => panic!("{other:?}"),
        }
    }

    /// What `by` sees of these links.
    fn sees(&self, by: u8, of: &LinksOf) -> Vec<Link> {
        let ask = LinkList {
            of: of.clone(),
            after: AfterLink::Start,
            most: Count::new(10).unwrap(),
        };
        let known = self.bed.known(by);
        let reg = &self.bed.fx.reg;
        let found = list(reg, self.bed.teams(), &known, &account(), &ask, at(NOW)).unwrap();
        assert_eq!(found.rest, Rest::End);
        found.links
    }
}

fn question(n: u8, space: SpaceId) -> LinkCreate {
    LinkCreate {
        link: link_id(n),
        space,
        kind: LinkKind::File,
        manifest: object(9),
        options: none_set(Audience::Anyone),
        request: Setting::Unset,
        comments: Setting::Unset,
    }
}

/// The key of the link stands in them, sealed, with the number of the link as its bytes.
fn parts(n: u8) -> LinkParts {
    LinkParts {
        grants: List::new(vec![grant(1, PartOfObject::Whole)]).unwrap(),
        password: Setting::Unset,
        wraps: List::new(Vec::new()).unwrap(),
        own: own(n),
    }
}

fn own(n: u8) -> SealedLinkKey {
    SealedLinkKey::new(vec![n; 64]).unwrap()
}

fn made(reply: LinksReply) -> LinkMade {
    match reply {
        LinksReply::Made(answer) => answer.into_header().outcome,
        other => panic!("{other:?}"),
    }
}

fn updated(reply: LinksReply) -> LinkUpdated {
    match reply {
        LinksReply::Updated(answer) => answer.into_header().outcome,
        other => panic!("{other:?}"),
    }
}

fn is_made(made: &LinkMade, as_said: Again) -> bool {
    matches!(made, LinkMade::Now { again, .. } if *again == as_said)
}

fn is_changed(updated: &LinkUpdated, as_said: Again) -> bool {
    matches!(updated, LinkUpdated::Now { again, .. } if *again == as_said)
}

fn ids(links: &[Link]) -> Vec<PublicLinkId> {
    links.iter().map(|link| link.link).collect()
}

// ---- the files of a link ----

/// RED when a link does not count at its files: somebody deletes a file, and the visitor finds an empty link.
#[test]
fn a_file_counts_the_links_that_open_it() {
    let mut team = Links::new();
    // the list of the link is a file too, and all links of this test have the same one
    assert!(is_made(&team.makes(BOB, 1, PHOTOS), Again::Now));
    assert_eq!((team.links_of(1), team.links_of(9)), (1, 1));
    assert!(is_made(&team.makes(BOB, 1, PHOTOS), Again::Already));
    assert_eq!(team.links_of(1), 1, "the same link counts once");

    let paused = team.update(BOB, 1, LinkRevision::FIRST, LinkUpdating::Pause);
    assert!(is_changed(&updated(team.give(&paused)), Again::Now));
    assert_eq!(team.links_of(1), 1, "a link that waits still has its files");

    assert_eq!(team.ends(BOB, &[link_id(1)]), [LinkEnded::Now]);
    assert_eq!((team.links_of(1), team.links_of(9)), (0, 0));
    assert_eq!(team.ends(BOB, &[link_id(1)]), [LinkEnded::Already]);
    assert_eq!(team.links_of(1), 0);
}

/// A link for one download, and what the servers tell about it.
fn went(links: &[(u8, u32, u64)]) -> LinksCmd {
    let went = links.iter().map(|(n, downloads, bytes)| Went {
        link: link_id(*n),
        downloads: *downloads,
        bytes: ByteCount::new(*bytes),
    });
    LinksCmd::Count {
        account: account(),
        went: went.collect(),
    }
}

/// Two people read it at the same time, and both have all but the end of it. RED when both get that too, or when a photo behind a used link still counts it
/// and cannot be deleted.
#[test]
fn a_link_for_one_download_ends_with_the_first() {
    let mut team = Links::new();
    for n in [1, 2] {
        team.makes(BOB, n, PHOTOS);
    }
    let once = team.options(BOB, 1, vec![LinkChange::OneTime { to: Switch::On }]);
    assert!(is_changed(&updated(team.give(&once)), Again::Now));
    let counted = |yes: &[Counted]| LinksReply::Counted(yes.to_vec());
    // bytes alone use up no download
    assert_eq!(
        team.give(&went(&[(1, 0, 700), (2, 0, 1)])),
        counted(&[Counted::Yes, Counted::Yes])
    );
    assert_eq!(team.is_opened(1), LinkOpened::Open);
    assert_eq!(team.links_of(1), 2);

    assert_eq!(team.give(&went(&[(1, 1, 300)])), counted(&[Counted::Yes]));
    assert_eq!(team.is_opened(1), LinkOpened::Used);
    assert_eq!(team.links_of(1), 1);
    assert_eq!(
        team.give(&went(&[(1, 1, 300)])),
        counted(&[Counted::NoMore])
    );
    assert_eq!(team.links_of(1), 1);
    // the other link has as many as come
    assert_eq!(team.give(&went(&[(2, 2, 1)])), counted(&[Counted::Yes]));
    assert_eq!(team.is_opened(2), LinkOpened::Open);
    let used = |n| look::used(&team.bed.fx.reg, &account(), &link_id(n)).unwrap();
    assert_eq!((used(1).downloads, used(2).downloads), (1, 2));
    assert_eq!(used(2).bytes_served, ByteCount::new(2));
}

/// Each count of an order starts from the row before it. RED when a link that stands there twice loses one of the two.
#[test]
fn a_link_stands_once_in_an_order_that_counts() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    assert_eq!(
        team.give(&went(&[(1, 1, 5), (1, 1, 5)])),
        LinksReply::Refused(NoLink::BadForm)
    );
}

fn another(team: &mut Links) -> LinksReply {
    let make = team.make(BOB, 2, PHOTOS);
    team.give(&make)
}

/// The servers burnt down, and the photo that a link opens still comes out of the copy. RED when the link cannot end before the photo is there, when
/// the photo counts a link that has ended, or when Bob hears that the photo is gone.
#[test]
fn a_link_to_a_file_that_is_still_on_its_way_ends_at_once() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    for n in [1, 9] {
        let at = ObjectAt {
            account: account(),
            space: PHOTOS,
            name: object(n),
        };
        let was = team.bed.fx.reg.object(&at).unwrap().unwrap();
        let to = ObjectMove::Purge;
        let gone = Change::ChangeObject(ObjectChange { at, was, to });
        team.bed.fx.reg.commit(&[gone]).unwrap();
    }
    assert_eq!(
        another(&mut team),
        LinksReply::Refused(NoLink::NoSuchObject)
    );

    let number = RestoreEpoch::new(7);
    let newest = SyncFact::Restores(NewestRestores {
        any: number,
        of_storage: number,
    });
    let row = SyncFact::Restore(
        PHOTOS,
        RestoreRow {
            number,
            document: Vec::new(),
            head: None,
            files: FilesBack::OnTheWay,
        },
    );
    let rows = [(CLUSTER, newest), (account(), row)];
    let rows = rows.map(|(account, fact)| Change::PutSyncRow(SyncRow { account, fact }));
    team.bed.fx.reg.commit(&rows).unwrap();
    assert_eq!(
        another(&mut team),
        LinksReply::Refused(NoLink::ObjectOnItsWay)
    );
    assert_eq!(team.links_of(1), 1);
    assert_eq!(team.ends(BOB, &[link_id(1)]), [LinkEnded::Now]);
    assert_eq!((team.links_of(1), team.links_of(9)), (0, 0));
}

/// RED when each link of an order reads the count from before the order: of three links that end, one would count, and nobody could delete the
/// file ever again.
#[test]
fn three_links_that_end_in_one_order_all_let_go_of_their_file() {
    let mut team = Links::new();
    let links = [1, 2, 3].map(link_id);
    for n in 1..=3 {
        team.makes(BOB, n, PHOTOS);
    }
    team.makes(BOB, 4, PHOTOS);
    assert_eq!(team.links_of(1), 4);
    // and one of them stands there twice
    let [one, two, three] = links;
    let said = team.ends(BOB, &[one, two, three, two]);
    let twice = [
        LinkEnded::Now,
        LinkEnded::Now,
        LinkEnded::Now,
        LinkEnded::Already,
    ];
    assert_eq!(said, twice);
    assert_eq!(team.links_of(1), 1);
}

// ---- each message twice ----

#[test]
fn a_link_that_was_asked_for_twice_is_there_once() {
    let mut team = Links::new();
    assert!(is_made(&team.makes(BOB, 1, PHOTOS), Again::Now));
    assert!(is_made(&team.makes(BOB, 1, PHOTOS), Again::Already));
    assert_eq!(ids(&team.sees(BOB, &LinksOf::Everything)), [link_id(1)]);

    // Anna's phone has drawn the same number: that is not the link of Bob a second time
    assert_eq!(team.makes(ANNA, 1, PHOTOS), LinkMade::IdTaken);
}

/// A poster shows the address of the link, with its key. Whoever got the number later would show his own files there.
#[test]
fn the_number_of_a_link_that_was_ended_is_not_given_out_again() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    assert_eq!(team.ends(BOB, &[link_id(1)]), [LinkEnded::Now]);
    assert_eq!(team.ends(BOB, &[link_id(1)]), [LinkEnded::Already]);
    assert_eq!(team.makes(ANNA, 1, PHOTOS), LinkMade::IdTaken);
    assert_eq!(team.is_opened(1), LinkOpened::Ended);
}

/// Bob pauses the link on his phone, and in the same second his laptop, which has not heard of it, pauses it too. Then the phone, whose train
/// was in a tunnel, sends its question again.
#[test]
fn of_two_devices_that_change_a_link_at_once_the_second_one_hears_of_the_first() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    let first = LinkRevision::FIRST;
    let pause = team.update(BOB, 1, first, LinkUpdating::Pause);
    assert!(is_changed(&updated(team.give(&pause)), Again::Now));

    let by_anna = team.update(ANNA, 1, first, LinkUpdating::Pause);
    let now = first.next().unwrap();
    assert_eq!(
        team.give(&by_anna),
        LinksReply::Refused(NoLink::ChangedSince { changed: now.get() })
    );
    assert!(is_changed(&updated(team.give(&pause)), Again::Already));
    assert_eq!(team.is_opened(1), LinkOpened::Paused);
}

// ---- who may do what ----

#[test]
fn a_link_into_nothing_is_not_made() {
    let mut team = Links::new();
    let mut ask = question(1, PHOTOS);
    ask.manifest = object(7);
    let make = LinksCmd::Make(Make {
        account: account(),
        by: team.bed.known(BOB),
        ask: Said::new(ask).unwrap(),
        parts: Said::new(parts(1)).unwrap(),
    });
    let refused = LinksReply::Refused(NoLink::NoSuchObject);
    assert_eq!(team.give(&make), refused);
}

/// Bob writes the photos and nothing else. Dora is in no space at all: for her there is no such space.
#[test]
fn nobody_makes_a_link_into_a_space_that_is_not_his() {
    let mut team = Links::new();
    let refused = LinksReply::Refused(NoLink::NoSuchSpace);
    for (by, space) in [(BOB, DIARY), (DORA, PHOTOS)] {
        let make = team.make(by, 1, space);
        assert_eq!(team.give(&make), refused);
    }
}

/// Carl reads the photos and manages the diary. One question of his names a link of each.
#[test]
fn whoever_ends_links_of_two_spaces_ends_those_that_he_may_end() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    team.makes(CARL, 2, DIARY);
    let both = [link_id(1), link_id(2)];
    let said = [LinkEnded::NotAllowed, LinkEnded::Now];
    assert_eq!(team.ends(CARL, &both), said);
    assert_eq!(team.is_opened(1), LinkOpened::Open);
    assert_eq!(team.is_opened(2), LinkOpened::Ended);

    // for Dora there is neither of the two
    let nothing = [LinkEnded::NotThere, LinkEnded::NotThere];
    assert_eq!(team.ends(DORA, &both), nothing);
}

/// An app of the team works in two spaces, and has a credential of its own for each. Somebody finds the one for the photos.
#[test]
fn an_app_for_one_space_ends_no_link_in_another() {
    let mut team = Links::new();
    let photos = team.is_an_app(DORA, PHOTOS);
    let diary = team.is_an_app(DORA, DIARY);
    for (n, space, app) in [(1, PHOTOS, &photos), (2, DIARY, &diary)] {
        let LinksCmd::Make(make) = team.make(DORA, n, space) else {
            panic!("another order");
        };
        let by = app.clone();
        let said = made(team.give(&LinksCmd::Make(Make { by, ..make })));
        assert!(is_made(&said, Again::Now), "{said:?}");
    }
    let both = [link_id(1), link_id(2)];
    let said = [LinkEnded::Now, LinkEnded::NotThere];
    assert_eq!(team.are_ended(photos, &both), said);
    assert_eq!(team.is_opened(2), LinkOpened::Open);
    assert_eq!(team.are_ended(diary, &both[1..]), [LinkEnded::Now]);
}

/// Nobody writes into an archived space. The links into it are still open to the world, so somebody has to be able to end them.
#[test]
fn whoever_manages_an_archived_space_ends_the_links_of_others_there() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    team.bed.space(PHOTOS, Some(NOW - 1));
    let make = team.make(BOB, 2, PHOTOS);
    assert_eq!(team.give(&make), LinksReply::Refused(NoLink::Archived));
    assert_eq!(team.ends(ANNA, &[link_id(1)]), [LinkEnded::Now]);
}

/// The server makes one order of them for each account.
#[test]
fn links_are_ended_in_the_account_that_has_them() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    let owners = by_owner(&team.bed.fx.reg, &[link_id(1), link_id(5)]).unwrap();
    assert_eq!(owners.get(&account()), Some(&vec![link_id(1)]));
    assert_eq!(owners.get(&elsewhere()), None);
    assert_eq!(owners.len(), 1);
}

// ---- the list ----

#[test]
fn a_list_leaves_out_the_links_of_a_space_that_somebody_is_not_in() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    team.makes(CARL, 2, DIARY);
    let photos = LinksOf::Space { space: PHOTOS };
    let diary = LinksOf::Space { space: DIARY };
    let one = LinksOf::One { link: link_id(2) };

    // Anna manages the photos, so their links are among hers. The diary is not.
    assert_eq!(ids(&team.sees(ANNA, &LinksOf::Everything)), [link_id(1)]);
    assert_eq!(ids(&team.sees(ANNA, &photos)), [link_id(1)]);
    assert!(team.sees(ANNA, &diary).is_empty());
    assert!(team.sees(ANNA, &one).is_empty());
    // Carl reads the photos. He sees their links there, and they are not his.
    assert_eq!(ids(&team.sees(CARL, &LinksOf::Everything)), [link_id(2)]);
    assert_eq!(ids(&team.sees(CARL, &photos)), [link_id(1)]);
}

/// With the key of a link Carl could write down its address, and open it after he is out of the space.
#[test]
fn a_viewer_sees_the_link_and_not_its_key() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    let photos = LinksOf::Space { space: PHOTOS };
    let key = |links: &[Link]| -> Vec<_> { links.iter().map(|link| link.own.clone()).collect() };
    assert_eq!(key(&team.sees(CARL, &photos)), [Setting::Unset]);
    assert_eq!(key(&team.sees(BOB, &photos)), [Setting::Is(own(1))]);
    assert_eq!(key(&team.sees(ANNA, &photos)), [Setting::Is(own(1))]);
}

#[test]
fn a_list_goes_on_behind_the_last_link_of_the_part_before() {
    let mut team = Links::new();
    for n in 1..=3 {
        team.makes(BOB, n, PHOTOS);
    }
    let known = team.bed.known(BOB);
    let part = |after| {
        let ask = LinkList {
            of: LinksOf::Everything,
            after,
            most: Count::new(2).unwrap(),
        };
        let reg = &team.bed.fx.reg;
        list(reg, team.bed.teams(), &known, &account(), &ask, at(NOW)).unwrap()
    };
    let first = part(AfterLink::Start);
    assert_eq!(ids(&first.links), [link_id(1), link_id(2)]);
    assert_eq!(first.rest, Rest::More);
    let second = part(AfterLink::Link { link: link_id(2) });
    assert_eq!(ids(&second.links), [link_id(3)]);
    assert_eq!(second.rest, Rest::End);
}

// ---- "lock everything but this device" ----

/// A thief has Bob's phone and makes a link to the photos. Bob locks everything but his laptop. RED when only new links look at the lock.
#[test]
fn a_link_from_before_the_lock_does_not_open() {
    let mut team = Links::new();
    team.bed.gets_a_phone(BOB, BOB);
    team.makes(BOB, 1, PHOTOS);
    team.makes(ANNA, 2, PHOTOS);
    assert_eq!(team.is_opened(1), LinkOpened::Open);

    team.bed.locks_the_others(BOB, NOW);
    assert_eq!(team.is_opened(1), LinkOpened::Paused);
    assert_eq!(team.is_opened(2), LinkOpened::Open, "the link of Anna");
    let his = team.sees(BOB, &LinksOf::Everything);
    let states: Vec<_> = his.into_iter().map(|link| link.state).collect();
    let by = List::new(vec![PausedBy::Lock]).unwrap();
    assert_eq!(states, [LinkState::Paused { by }]);

    // a change of an option does not open it by the way
    let to = Notify::FirstOpen;
    let change = team.options(BOB, 1, vec![LinkChange::Notify { to }]);
    assert!(is_changed(&updated(team.give(&change)), Again::Now));
    assert_eq!(team.is_opened(1), LinkOpened::Paused);
}

/// Anna knows the link from March, and not the one from yesterday.
#[test]
fn she_brings_back_the_links_from_before_a_day() {
    let mut team = Links::new();
    team.bed.gets_a_phone(ANNA, ANNA);
    team.makes(ANNA, 1, PHOTOS);
    team.makes(ANNA, 2, PHOTOS);
    team.bed.locks_the_others(ANNA, NOW);

    let resume = team.update(ANNA, 1, LinkRevision::FIRST, LinkUpdating::Resume);
    let said = updated(team.give_at(NOW + 1, &resume));
    assert!(is_changed(&said, Again::Now));
    assert_eq!(team.is_opened(1), LinkOpened::Open);
    assert_eq!(team.is_opened(2), LinkOpened::Paused);
}

// ---- the word of the operator ----

/// Somebody has reported the link of Bob. The one of Anna into the same space has nothing to do with it.
#[test]
fn one_blocked_link_leaves_the_others_open() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    team.makes(ANNA, 2, PHOTOS);
    team.operator_says(1, LinkBlock::Blocked);
    assert_eq!(team.is_opened(1), LinkOpened::Blocked);
    assert_eq!(team.is_opened(2), LinkOpened::Open);
    let by = List::new(vec![PausedBy::Operator]).unwrap();
    let state = |team: &Links| {
        let his = team.sees(BOB, &LinksOf::Everything);
        his.into_iter().map(|link| link.state).collect::<Vec<_>>()
    };
    assert_eq!(state(&team), [LinkState::Paused { by }]);

    // Bob pauses it and brings it back, and that opens nothing
    let first = LinkRevision::FIRST;
    let pause = team.update(BOB, 1, first, LinkUpdating::Pause);
    assert!(is_changed(&updated(team.give(&pause)), Again::Now));
    let resume = team.update(BOB, 1, first.next().unwrap(), LinkUpdating::Resume);
    assert!(is_changed(&updated(team.give(&resume)), Again::Now));
    assert_eq!(team.is_opened(1), LinkOpened::Blocked);

    // RED when a change of Bob writes the word of the operator into the row of the link: then he cannot take it back
    team.operator_says(1, LinkBlock::NotBlocked);
    assert_eq!(team.is_opened(1), LinkOpened::Open);
    assert_eq!(state(&team), [LinkState::Open]);
}

/// Bob gives the link a new key, and with it a new number. The operator has blocked the old number.
#[test]
fn a_new_key_does_not_open_a_blocked_link() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    team.makes(BOB, 2, PHOTOS);
    team.operator_says(1, LinkBlock::Blocked);
    let blocked = team.new_key(BOB, 1, 5);
    let frozen = LinkUpdated::Frozen {
        by: PausedBy::Operator,
    };
    assert_eq!(updated(team.give(&blocked)), frozen);
    assert_eq!(team.is_opened(1), LinkOpened::Blocked);
    // the same question about a link that nobody has blocked
    let other = team.new_key(BOB, 2, 6);
    let said = updated(team.give(&other));
    assert!(matches!(said, LinkUpdated::Rotated { .. }), "{said:?}");
    assert_eq!(team.is_opened(6), LinkOpened::Open);
}

/// A stranger hears of no account that was closed, only that there is no such link.
#[test]
fn no_link_of_a_closed_account_opens() {
    let mut team = Links::new();
    team.makes(BOB, 1, PHOTOS);
    team.bed.the_operator_makes_it(AccountDoor::Closed);
    let open = team.open(1);
    assert_eq!(team.give(&open), LinksReply::Refused(NoLink::NoSuchLink));
    team.bed.the_operator_makes_it(AccountDoor::Open);
    assert_eq!(team.is_opened(1), LinkOpened::Open);
}

// ---- an order that somebody has written by hand ----

/// "Everybody may write" and "nobody may write" in one question. A server that was broken into can put it into an order.
#[test]
fn a_question_that_contradicts_itself_does_not_read_in_an_order() {
    let twice = LinkChanges {
        changes: List::new(vec![
            LinkChange::Edit { to: Switch::On },
            LinkChange::Edit { to: Switch::Off },
        ])
        .unwrap(),
    };
    assert!(Said::new(twice.clone()).is_err());
    let mut order = Writer::new();
    order.blob(&twice.encode().unwrap());
    assert!(from_slice::<Said<LinkChanges>>(order.as_bytes()).is_err());

    let once = LinkChanges {
        changes: List::new(vec![LinkChange::Edit { to: Switch::On }]).unwrap(),
    };
    let mut order = Writer::new();
    order.blob(&once.encode().unwrap());
    let read = from_slice::<Said<LinkChanges>>(order.as_bytes()).unwrap();
    assert_eq!(read.header(), &once);
}
