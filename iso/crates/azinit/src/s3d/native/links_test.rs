//! A program of Dora makes, changes, ends and lists links, and somebody whom nobody knows opens one. The rows are the real ones. What the leader says to
//! an order or to a visitor says the test, because both have tests of their own.

use azlin_guest_proof::testkit::member;
use azlin_links::PublicLinkId;
use azlin_regbase::{DropId, Exporter, SpaceId};
use azlin_registry::dispatch::requests::RequestsReply;
use azlin_registry::share_rows::{LinkNow, ShareFact};
use azlin_spaces::GrantRole;
use azlin_wire::body::Body as _;
use azlin_wire::head::Header;
use azlin_wire::ids::LoginId;
use azlin_wire::refuse::{Conflict, Forbidden, NotFound, ObjectNames, Refusal, WhyWait};
use azlin_wire::values::{Count, Setting, Switch};
use azlin_wire::verbs::{
    AfterLink, AskedLink, Audience, Link, LinkChange, LinkOpened, LinkStep, LoginOutcome,
    PartOfObject,
};

use super::super::guests::tests::{ALICE, DORA, PHOTOS};
use super::super::requests::tests::{at, meter, sealed, Office, DIARY, METERS};
use super::super::test_bed::{Fault, Got, HERE, NOW};
use super::*;
use crate::s3d::meta::registry::visitors::tests::link as example;

/// A link of Alice to a photo, one of hers into the diary, one of the program to a photo, and one that nobody made.
const TO_A_PHOTO: u8 = 1;
const INTO_THE_DIARY: u8 = 2;
const MADE_BY_THE_PROGRAM: u8 = 3;
const NOT_THERE: u8 = 4;

fn id(n: u8) -> PublicLinkId {
    PublicLinkId::from_bytes([1, 2, 3, 4, 5, 6, 7, n]).expect("an id")
}

fn link(n: u8, space: SpaceId, by: u8) -> LinkNow {
    let row = example(n, Audience::Anyone, Setting::Unset);
    let what = LinkCreate {
        space,
        ..row.what.clone().into_header()
    };
    let made = at(NOW - 60);
    LinkNow {
        what: Written::new(what).expect("a short header"),
        by: member(by),
        made,
        keyed: made,
        resumed: made,
        ..row
    }
}

impl Office {
    /// The program reads the photos and manages the diary.
    async fn with_links() -> Office {
        let office = Office::new().await;
        office.lets_in(PHOTOS, GrantRole::Viewer);
        office.lets_in(DIARY, GrantRole::Manager);
        for link in [
            link(TO_A_PHOTO, PHOTOS, ALICE),
            link(INTO_THE_DIARY, DIARY, ALICE),
            link(MADE_BY_THE_PROGRAM, PHOTOS, DORA),
        ] {
            office.share(ShareFact::Link(link));
        }
        office
    }

    /// What the leader says to the next order about links.
    fn says_of_links(&self, reply: LinksReply) {
        let mut around = self.bed.desk.around();
        around.replies.push_back(Said::Links(reply));
    }

    /// The orders about links that reached the leader.
    fn link_orders(&self) -> Vec<LinksCmd> {
        let orders = self.bed.desk.around().orders.clone().into_iter();
        let orders = orders.filter_map(|order| match order {
            Command::Links(order) => Some(order),
            _ => None,
        });
        orders.collect()
    }

    async fn ends(&self, links: &[u8]) -> Vec<LinkEnded> {
        let links = links.iter().map(|n| id(*n)).collect();
        let ask = LinkRevoke {
            links: List::new(links).expect("a short list"),
        };
        let got = self.bed.ask(&self.program, ask, b"").await;
        got.done::<LinkRevokeAnswer>().outcomes.into_vec()
    }

    /// The links of a list, each with the word whether its key came with it.
    async fn lists_links(&self, of: LinksOf) -> Vec<(PublicLinkId, bool)> {
        let ask = LinkList {
            of,
            after: AfterLink::Start,
            most: Count::new(10).expect("a small number"),
        };
        let got = self.bed.ask(&self.program, ask, b"").await;
        assert_eq!(got.done::<LinkListAnswer>().rest, Rest::End);
        let links = links_of(&got).into_iter();
        links
            .map(|link| (link.link, matches!(link.own, Setting::Is(_))))
            .collect()
    }
}

/// The documents of an answer. Before each of them stands its length.
fn links_of(got: &Got) -> Vec<Link> {
    let (mut rest, mut links) = (&got.body[..], Vec::new());
    while let Some((length, behind)) = rest.split_first_chunk::<4>() {
        let (link, behind) = behind.split_at(u32::from_be_bytes(*length) as usize);
        links.push(Link::decode(link).expect("a link"));
        rest = behind;
    }
    assert!(rest.is_empty());
    links
}

// ---- making and changing ----

/// Somebody has deleted one of three files a second ago. The program sends that one again, and not all of them.
#[tokio::test]
async fn a_link_to_a_file_that_went_names_the_file() {
    let office = Office::new().await;
    office.leader_says(RequestsReply::Taken);
    let photo = sealed(5_000);
    let (stranger, _) = office.bed.stranger();
    let sent = office.bed.ask(&stranger, meter(1, &photo), &photo).await;
    assert!(sent.whole);
    let file = |drop: u8| ObjectName::Drop {
        request: METERS,
        drop: DropId::from_bytes([drop; 16]),
    };

    let LinkNow { what, parts, .. } = link(NOT_THERE, PHOTOS, DORA);
    let ask = LinkCreate {
        manifest: file(1),
        ..what.into_header()
    };
    let grants = [1, 2, 3].map(|n| LinkGrant {
        object: file(n),
        part: PartOfObject::Whole,
    });
    let parts = LinkParts {
        grants: List::new(grants.to_vec()).expect("a short list"),
        ..parts.into_header()
    };
    office.says_of_links(LinksReply::Refused(NoLink::NoSuchObject));
    let parts = parts.encode().expect("a short document");
    let got = office.bed.ask(&office.program, ask, &parts).await;
    let what = Missing::Object;
    assert_eq!(got.refused(), NotFound { what }.into());
    let names = ObjectNames::read(&got.body).expect("names").names;
    assert_eq!(names.as_slice(), [file(2), file(3)]);
}

/// Each change of a link reaches the leader as it was asked, and his no comes back as one.
#[tokio::test]
async fn a_change_of_a_link_goes_to_the_leader_as_it_was_asked() {
    let office = Office::with_links().await;
    let office_hours = LinkChanges {
        changes: List::new(vec![LinkChange::AppOnly { to: Switch::On }]).expect("one change"),
    };
    let nothing_shown = LinkGrants {
        grants: List::new(Vec::new()).expect("an empty list"),
    };
    let manifest = ObjectName::Drop {
        request: METERS,
        drop: DropId::from_bytes([1; 16]),
    };
    let to = Audience::SignedIn;
    let changes = [
        (LinkUpdating::Options, office_hours.encode().expect("short")),
        (LinkUpdating::Audience { to }, Vec::new()),
        (
            LinkUpdating::Repoint { manifest },
            nothing_shown.encode().expect("short"),
        ),
        (LinkUpdating::Pause, Vec::new()),
        (LinkUpdating::Resume, Vec::new()),
    ];
    let mut asked = Vec::new();
    for (n, (change, body)) in (1..).zip(changes) {
        let ask = LinkUpdate {
            link: id(TO_A_PHOTO),
            seen: LinkRevision::new(1).expect("not 0"),
            change,
        };
        asked.push(ask.clone());
        let (why, refusal): (NoLink, Refusal) = if n % 2 == 0 {
            let why = WhyForbidden::Role;
            (NoLink::NotAllowed, Forbidden { why }.into())
        } else {
            let changed = LinkRevision::new(n).expect("not 0");
            let with = Lost::Link { changed };
            (
                NoLink::ChangedSince { changed: n },
                Conflict { with }.into(),
            )
        };
        office.says_of_links(LinksReply::Refused(why));
        let got = office.bed.ask(&office.program, ask, &body).await;
        assert_eq!(got.refused(), refusal, "change {n}");
    }
    let orders = office.link_orders().into_iter().map(|order| match order {
        LinksCmd::Update(update) => update.ask.into_header(),
        other => panic!("{other:?}"),
    });
    assert_eq!(orders.collect::<Vec<_>>(), asked);
}

// ---- ending ----

/// RED when a program that manages one folder ends a link into another one, or when one link that it may not end keeps the others open.
#[tokio::test]
async fn each_link_of_a_question_has_an_answer_of_its_own() {
    let office = Office::with_links().await;
    office.asks_about(None);
    let one_for_each = LinkRevokeAnswer {
        outcomes: List::new(vec![LinkEnded::Now, LinkEnded::NotAllowed]).expect("two"),
    };
    let one_for_each = Written::new(one_for_each).expect("a short header");
    office.says_of_links(LinksReply::Ended(one_for_each));
    let heard = office.ends(&[INTO_THE_DIARY, NOT_THERE, TO_A_PHOTO]).await;
    let (now, no) = (LinkEnded::Now, LinkEnded::NotAllowed);
    assert_eq!(heard, [now, LinkEnded::NotThere, no]);
    let orders = office.link_orders();
    let [LinksCmd::End(end)] = &orders[..] else {
        panic!("{orders:?}");
    };
    assert_eq!(end.account, office.company.account());
    assert_eq!(end.links, [id(INTO_THE_DIARY), id(TO_A_PHOTO)]);
}

/// The leader writes every order into the log of the group, and somebody could send him a thousand made-up ids with each question.
#[tokio::test]
async fn an_end_that_changes_nothing_is_no_order() {
    let office = Office::with_links().await;
    office.asks_about(None);
    let heard = office.ends(&[TO_A_PHOTO, NOT_THERE]).await;
    assert_eq!(heard, [LinkEnded::NotAllowed, LinkEnded::NotThere]);

    let over = LinkNow {
        ended: Some(at(NOW - 1)),
        ..link(MADE_BY_THE_PROGRAM, PHOTOS, DORA)
    };
    office.share(ShareFact::Link(over));
    assert_eq!(
        office.ends(&[MADE_BY_THE_PROGRAM]).await,
        [LinkEnded::Already]
    );
    assert!(office.link_orders().is_empty());
}

// ---- the list ----

/// RED when "all my links" shows links into folders that the program only reads, or when a reader gets the key of somebody else's link.
#[tokio::test]
async fn a_list_shows_the_key_of_a_link_only_to_whoever_may_change_it() {
    let office = Office::with_links().await;
    office.asks_about(None);
    let mine = [(id(INTO_THE_DIARY), true), (id(MADE_BY_THE_PROGRAM), true)];
    assert_eq!(office.lists_links(LinksOf::Everything).await, mine);

    office.asks_about(Some(PHOTOS));
    let space = PHOTOS;
    let to_photos = [(id(TO_A_PHOTO), false), (id(MADE_BY_THE_PROGRAM), true)];
    assert_eq!(
        office.lists_links(LinksOf::Space { space }).await,
        to_photos
    );
}

// ---- visitors ----

fn looks(n: u8, step: LinkStep) -> LinkResolve {
    LinkResolve {
        asked: AskedLink::Id { link: id(n) },
        step,
        device: Setting::Unset,
    }
}

fn says<H: Header>(answer: &H) -> Visited {
    Visited::Answer {
        header: answer.encode().expect("a short header"),
        body: Vec::new(),
    }
}

/// The leader counts the guesses of a visitor by his network, and he remembers a password for one connection. So he has to hear both as this server
/// knows them, and with them the credential, by which somebody goes on with a link that he has opened.
#[tokio::test]
async fn the_leader_hears_from_which_connection_a_visitor_asks() {
    let office = Office::new().await;
    let (stranger, exporter) = office.bed.stranger();
    let password_first = LinkResolveAnswer {
        outcome: LinkOpened::Password,
    };
    office.bed.desk.around().visited = says(&password_first);
    let ask = looks(TO_A_PHOTO, LinkStep::Open);
    let got = office.bed.ask(&stranger, ask.clone(), b"").await;
    assert_eq!(got.done::<LinkResolveAnswer>(), password_first);
    let connection = Stands {
        known: None,
        exporter: Exporter::from_bytes(exporter),
        from: HERE.to_bytes(),
    };
    let first = AskedVisit::resolve(&ask, &connection).expect("a short question");

    let right = LinkLoginAnswer {
        outcome: LoginOutcome::Right,
    };
    office.bed.desk.around().visited = says(&right);
    let ask = LinkLogin {
        asked: AskedLink::Id {
            link: id(TO_A_PHOTO),
        },
        step: LoginStep::Second {
            login: LoginId::from_bytes([4; 16]),
        },
    };
    let proof = [5; 32];
    let got = office.bed.ask(&stranger, ask.clone(), &proof).await;
    assert_eq!(got.done::<LinkLoginAnswer>(), right);
    let second = AskedVisit::login(&ask, proof.to_vec(), &connection).expect("a short question");

    office.bed.desk.around().visited = says(&LinkResolveAnswer {
        outcome: LinkOpened::Ended,
    });
    let ask = looks(TO_A_PHOTO, LinkStep::GoOn);
    office.bed.ask(&office.program, ask.clone(), b"").await;
    let session = office.program.session().expect("a credential");
    let with_a_credential = Stands {
        known: Some(&session.known),
        exporter: office.program.exporter(),
        from: HERE.to_bytes(),
    };
    let third = AskedVisit::resolve(&ask, &with_a_credential).expect("a short question");
    // no `assert_eq`: a question holds a proof, so it cannot be printed
    assert!(office.bed.desk.around().visits == [first, second, third]);
}

#[tokio::test]
async fn what_the_leader_cannot_answer_now_is_no_missing_link() {
    let office = Office::new().await;
    let (stranger, _) = office.bed.stranger();
    let look = || {
        let ask = looks(TO_A_PHOTO, LinkStep::Look);
        office.bed.ask(&stranger, ask, b"")
    };
    let nonsense = Visited::Answer {
        header: vec![0xff; 5],
        body: Vec::new(),
    };
    for (said, why) in [
        (Visited::Slower { seconds: 30 }, WhyWait::Questions),
        (Visited::NotNow, WhyWait::Node),
        (nonsense, WhyWait::Node),
    ] {
        office.bed.desk.around().visited = said;
        assert_eq!(look().await.waits(), why);
    }
    office.bed.desk.around().visited = Visited::NotThere;
    let what = Missing::Link;
    assert_eq!(look().await.refused(), NotFound { what }.into());
    office.bed.desk.around().fault = Some(Fault::NoLeader);
    assert_eq!(look().await.waits(), WhyWait::TooFew);
}
