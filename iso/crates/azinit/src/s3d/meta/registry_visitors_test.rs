//! Visitors of the links of Anna. The leader is a real one, with the keys of the group and the log.

use azlin_creds::Credential;
use azlin_linkpass::guesses::GUESSES_OF_ONE;
use azlin_linkpass::{Challenge, CHALLENGE_LEN, COST_LINK};
use azlin_links::{ChangeMark, Changed, Pauses};
use azlin_proto::raft::Sure;
use azlin_regbase::{DropId, LogIndex, MetaGroupId, RequestId, SpaceId};
use azlin_registry::check::{SignedWith, Who};
use azlin_registry::dispatch::links::look::used;
use azlin_registry::share_rows::{ShareFact, ShareRowOf};
use azlin_registry::{ApplyCtx, Change};
use azlin_seams::ByteCount;
use azlin_wire::ids::ObjectName;
use azlin_wire::values::{BytesLimit, List, PasswordRecord, SealedLinkKey, Switch};
use azlin_wire::verbs::{
    Audience, LinkCreate, LinkGrant, LinkKind, LinkOptions, LinkParts, Notify, OpenLink,
    PartOfObject, Rights,
};

use super::super::bed_tests::{opened_by, take_out, DEVICE};
use super::super::leader_tests::Leader;
use super::*;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);

/// A link for everybody, one with a password, one for people with an account, and one that nobody made.
const OPEN: u8 = 1;
const LOCKED: u8 = 2;
const SIGNED_IN: u8 = 3;
const NOT_THERE: u8 = 4;

/// What a device makes of the right password, and of a wrong one.
const RIGHT: [u8; 32] = [5; 32];
const WRONG: [u8; 32] = [6; 32];

/// The key of a link in the row, as whoever manages the link reads it.
const OWN: [u8; 64] = [0x77; 64];

fn id(n: u8) -> PublicLinkId {
    PublicLinkId::from_bytes([1, 2, 3, 4, 5, 6, 7, n]).unwrap()
}

/// Somebody on a connection of his own, whom nobody knows.
fn stranger(n: u8) -> Stands<'static> {
    Stands {
        known: None,
        exporter: Exporter::from_bytes([n; 64]),
        from: [n; 16],
    }
}

/// A link of Anna that shows one file. It has no other options.
pub(crate) fn link(n: u8, audience: Audience, password: Setting<PasswordRecord>) -> LinkNow {
    let options = LinkOptions {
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
    };
    let what = LinkCreate {
        link: id(n),
        space: SpaceId::from_bytes([1; 16]),
        kind: LinkKind::File,
        manifest: ObjectName::Drop {
            request: RequestId::from_bytes([1; 16]),
            drop: DropId::from_bytes([9; 16]),
        },
        options,
        request: Setting::Unset,
        comments: Setting::Unset,
    };
    let parts = LinkParts {
        grants: List::new(Vec::new()).unwrap(),
        password,
        wraps: List::new(Vec::new()).unwrap(),
        own: SealedLinkKey::new(OWN.to_vec()).unwrap(),
    };
    let made = LeaderTime::from_secs(super::super::bed_tests::NOW);
    LinkNow {
        what: Said::new(what).unwrap(),
        parts: Said::new(parts).unwrap(),
        by: ANNA,
        made,
        keyed: made,
        pauses: Pauses::NONE,
        resumed: made,
        ended: None,
        changed: Changed::first(),
        asked: ChangeMark::from_bytes([n; 32]),
        forced: Vec::new(),
    }
}

struct Site {
    leader: Leader,
    visits: Visits,
    anna: Known,
}

impl Site {
    async fn new() -> Site {
        let (leader, anna) = (Leader::founded().await, opened_by(ANNA));
        leader.commit(&anna.rows);
        let challenge = Challenge {
            salt: [3; 16],
            cost: COST_LINK,
        };
        let record = Record::of(challenge, &RIGHT).unwrap().to_bytes();
        let password = Setting::Is(PasswordRecord::new(record).unwrap());
        for link in [
            link(OPEN, Audience::Anyone, Setting::Unset),
            link(LOCKED, Audience::Anyone, password),
            link(SIGNED_IN, Audience::SignedIn, Setting::Unset),
        ] {
            leader.commit(&[Change::PutShareRow(ShareRowOf {
                account: anna.owner.who.account,
                fact: ShareFact::Link(link),
            })]);
        }
        Site {
            leader,
            visits: Visits::new().unwrap(),
            anna: anna.owner,
        }
    }

    async fn asks(&self, link: u8, step: LinkStep, stands: &Stands<'_>) -> Visited {
        let ask = LinkResolve {
            asked: AskedLink::Id { link: id(link) },
            step,
            device: Setting::Unset,
        };
        let asked = AskedVisit::resolve(&ask, stands).unwrap();
        visit(&self.leader, &self.visits, &asked).await.unwrap()
    }

    /// What somebody hears who presses the button, or looks at the page.
    async fn hears(&self, link: u8, step: LinkStep, stands: &Stands<'_>) -> LinkOpened {
        outcome(&self.asks(link, step, stands).await)
    }

    async fn login(&self, link: u8, step: LoginStep, proof: &[u8], stands: &Stands<'_>) -> Visited {
        let ask = LinkLogin {
            asked: AskedLink::Id { link: id(link) },
            step,
        };
        let asked = AskedVisit::login(&ask, proof.to_vec(), stands).unwrap();
        visit(&self.leader, &self.visits, &asked).await.unwrap()
    }

    /// The first message of a login, and the number for the second one.
    async fn begins(&self, link: u8, stands: &Stands<'_>) -> LoginId {
        let said = self.login(link, LoginStep::First, &[], stands).await;
        match told(&said) {
            (LoginOutcome::GoOn { login }, CHALLENGE_LEN) => login,
            other => panic!("{other:?}"),
        }
    }

    /// Both messages of a login.
    async fn types(&self, link: u8, proof: &[u8; 32], stands: &Stands<'_>) -> LoginOutcome {
        let login = self.begins(link, stands).await;
        let second = LoginStep::Second { login };
        told(&self.login(link, second, proof, stands).await).0
    }
}

fn outcome(said: &Visited) -> LinkOpened {
    match said {
        Visited::Answer { header, .. } => LinkResolveAnswer::decode(header).unwrap().outcome,
        other => panic!("{other:?}"),
    }
}

/// What an answer to a login says, and how long its body is.
fn told(said: &Visited) -> (LoginOutcome, usize) {
    match said {
        Visited::Answer { header, body } => {
            let answer = LinkLoginAnswer::decode(header).unwrap();
            (answer.outcome, body.len())
        }
        other => panic!("{other:?}"),
    }
}

fn is_open(said: &Visited) -> OpenLink {
    assert_eq!(outcome(said), LinkOpened::Open);
    match said {
        Visited::Answer { body, .. } => OpenLink::decode(body).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// A server that was shown the credential of this open link.
fn with_its_credential(open: &OpenLink) -> Known {
    let paper = Credential::decode(open.credential.as_bytes()).unwrap();
    let claims = paper.claims();
    Known {
        who: Who {
            account: claims.account,
            member: claims.member,
            device: claims.device,
        },
        nonce: claims.nonce,
        signed_with: SignedWith {
            group: paper.certificate().group,
            epoch: claims.key_epoch,
        },
        rules: claims.policy_epoch,
        place: claims.place,
        reach: Reach::Only(claims.scopes.clone().unwrap()),
        since: claims.issued_at,
        until: claims.expires_at,
        signed_in: claims.sso.as_ref().map(|sso| sso.auth_time),
    }
}

/// RED when a link that nobody made is told apart from one with a password: by the length of the salt, by the number of tries, or by the limit.
/// Then somebody finds out by trying which links there are.
#[tokio::test]
async fn a_link_that_is_not_there_answers_a_login_like_a_wrong_password() {
    let site = Site::new().await;
    let mut heard = Vec::new();
    for link in [LOCKED, NOT_THERE] {
        let him = stranger(link);
        let mut words = Vec::new();
        for _ in 0..GUESSES_OF_ONE {
            words.push(site.types(link, &WRONG, &him).await);
        }
        let more = site.login(link, LoginStep::First, &[], &him).await;
        words.push(told(&more).0);
        heard.push(words);
    }
    assert_eq!(heard[0], heard[1]);
    let last = heard[0].last();
    let too_many = |whose: &WhoseGuesses| *whose == WhoseGuesses::Yours;
    assert!(
        matches!(last, Some(LoginOutcome::TooMany { whose, .. }) if too_many(whose)),
        "{last:?}"
    );
    // the right password does not help him now, and somebody else still has his own tries
    let him = stranger(LOCKED);
    let right = site.login(LOCKED, LoginStep::First, &[], &him).await;
    assert!(matches!(told(&right).0, LoginOutcome::TooMany { .. }));
    let other = site.types(LOCKED, &RIGHT, &stranger(9)).await;
    assert_eq!(other, LoginOutcome::Right);
}

/// RED when the server lets somebody in who has only read along which link was opened: the password counts for the one who has shown it.
#[tokio::test]
async fn a_password_opens_the_link_on_the_connection_that_showed_it() {
    let site = Site::new().await;
    let (anna, eve) = (stranger(1), stranger(2));
    let before = site.hears(LOCKED, LinkStep::Open, &anna).await;
    assert_eq!(before, LinkOpened::Password);
    let typed = site.types(LOCKED, &RIGHT, &anna).await;
    assert_eq!(typed, LoginOutcome::Right);
    let hers = site.hears(LOCKED, LinkStep::Open, &anna).await;
    assert_eq!(hers, LinkOpened::Open);
    let not_eves = site.hears(LOCKED, LinkStep::Open, &eve).await;
    assert_eq!(not_eves, LinkOpened::Password);
    // Eve has the number of Anna's login, and not her connection
    let login = site.begins(LOCKED, &anna).await;
    let second = LoginStep::Second { login };
    let hers = site.login(LOCKED, second, &RIGHT, &eve).await;
    assert_eq!(hers, Visited::NotNow);
}

/// An answer gets lost, and the program sends the same once more. RED when that costs a second try, or when somebody can use one try for many
/// passwords.
#[tokio::test]
async fn the_second_message_of_a_login_counts_once() {
    let (site, him) = (Site::new().await, stranger(1));
    let login = site.begins(LOCKED, &him).await;
    let second = LoginStep::Second { login };
    let first = site.login(LOCKED, second, &WRONG, &him).await;
    assert_eq!(site.login(LOCKED, second, &WRONG, &him).await, first);
    // the right password comes too late for this login
    assert_eq!(site.login(LOCKED, second, &RIGHT, &him).await, first);
    let still = site.hears(LOCKED, LinkStep::Open, &him).await;
    assert_eq!(still, LinkOpened::Password);
    let left = |n| LoginOutcome::Wrong {
        left: GuessesLeft::new(n).unwrap(),
    };
    let most = u64::from(GUESSES_OF_ONE);
    assert_eq!(told(&first).0, left(most - 1));
    assert_eq!(site.types(LOCKED, &WRONG, &him).await, left(most - 2));
}

/// RED when the key of the link for those who manage it goes out to a visitor. Whoever has it opens the title and the message of the link, and
/// makes its address again, also after it got another one.
#[tokio::test]
async fn a_visitor_never_gets_the_envelope_of_the_owner() {
    let site = Site::new().await;
    for step in [LinkStep::Look, LinkStep::Open, LinkStep::OpenAndBeNamed] {
        let Visited::Answer { header, body } = site.asks(OPEN, step, &stranger(1)).await else {
            panic!("{step:?}");
        };
        assert!(!body.is_empty(), "{step:?}");
        for bytes in [header, body] {
            assert!(
                !bytes.windows(16).any(|some| *some == OWN[..16]),
                "{step:?}"
            );
        }
    }
}

/// RED when the credential of a visitor names a person, or opens more than the link.
#[tokio::test]
async fn the_credential_of_a_link_is_nobodys_and_reads_this_link_alone() {
    let site = Site::new().await;
    let anna = Stands {
        known: Some(&site.anna),
        ..stranger(1)
    };
    let open = is_open(&site.asks(OPEN, LinkStep::Open, &anna).await);
    let paper = Credential::decode(open.credential.as_bytes()).unwrap();
    let claims = paper.claims();
    assert_eq!((claims.member, claims.device), (NOBODY, None));
    assert_eq!(claims.holder, Holder::WhoeverHasIt);
    assert_eq!(claims.account, site.anna.who.account);
    let scopes = claims.scopes.clone().unwrap();
    let link = azlin_registry::check::link_ref(&id(OPEN));
    assert_eq!(scopes.as_slice(), [azlin_creds::Scope::LinkRead { link }]);
    assert_eq!(open.until, claims.expires_at);
    assert_eq!(
        claims.expires_at,
        claims.issued_at.checked_add(CREDENTIAL_TTL).unwrap()
    );
}

/// A program looks at every address in a mail, and somebody opens a link again and again that is not for him. RED when each time costs an entry of
/// the log on the disks of all voters.
#[tokio::test]
async fn only_an_opening_is_written_into_the_log() {
    let site = Site::new().await;
    let (him, before) = (stranger(1), site.leader.entries());
    let face = site.hears(OPEN, LinkStep::Look, &him).await;
    assert_eq!(face, LinkOpened::Face);
    let shut = site.hears(SIGNED_IN, LinkStep::Open, &him).await;
    assert_eq!(shut, LinkOpened::SignIn);
    assert_eq!(site.leader.entries(), before);
    let open = is_open(&site.asks(OPEN, LinkStep::Open, &him).await);
    assert_eq!(site.leader.entries(), before + 1);

    let known = with_its_credential(&open);
    let shows_it = Stands {
        known: Some(&known),
        ..him
    };
    let on = site.hears(OPEN, LinkStep::GoOn, &shows_it).await;
    assert_eq!(on, LinkOpened::Open);
    // the credential of one link is none for another one
    let other = site.hears(SIGNED_IN, LinkStep::GoOn, &shows_it).await;
    assert_ne!(other, LinkOpened::Open);
    let without = site.hears(OPEN, LinkStep::GoOn, &him).await;
    assert_eq!(without, LinkOpened::OldCredential);
    assert_eq!(site.leader.entries(), before + 1);
}

/// Anna opens a link that is for people with an account, and a minute later her laptop is taken out. RED when she goes on with the link because its
/// credential says nothing about her.
#[tokio::test]
async fn whoever_was_taken_out_does_not_go_on_with_a_link_for_people() {
    let site = Site::new().await;
    let anna = Stands {
        known: Some(&site.anna),
        ..stranger(1)
    };
    let open = is_open(&site.asks(SIGNED_IN, LinkStep::Open, &anna).await);
    let known = with_its_credential(&open);
    let shows_it = Stands {
        known: Some(&known),
        ..stranger(1)
    };
    let on = site.asks(SIGNED_IN, LinkStep::GoOn, &shows_it).await;
    let newer = with_its_credential(&is_open(&on));

    // another server leads from now on, and it knows nobody: she opens the link once more
    let new = Visits::new().unwrap();
    let ask = LinkResolve {
        asked: AskedLink::Id {
            link: id(SIGNED_IN),
        },
        step: LinkStep::GoOn,
        device: Setting::Unset,
    };
    let asked = AskedVisit::resolve(&ask, &shows_it).unwrap();
    let there = visit(&site.leader, &new, &asked).await.unwrap();
    assert_eq!(outcome(&there), LinkOpened::SignIn);

    let now = site.leader.now();
    let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(99), now, Sure::Agreed);
    take_out(&site.leader.sm.lock().conn, &ctx, DEVICE);
    let shows_the_newer = Stands {
        known: Some(&newer),
        ..stranger(1)
    };
    let out = site
        .hears(SIGNED_IN, LinkStep::GoOn, &shows_the_newer)
        .await;
    assert_eq!(out, LinkOpened::SignIn);
}

// ---- what goes out over a link ----

/// Two files, as a link shows them.
const PHOTO: u8 = 1;
const FILM: u8 = 2;

/// The link 5 of Anna with both files.
const SHOWS_BOTH: u8 = 5;

fn file(n: u8) -> ObjectName {
    ObjectName::Drop {
        request: RequestId::from_bytes([1; 16]),
        drop: DropId::from_bytes([n; 16]),
    }
}

/// So many bytes of a file of 100, from its beginning.
fn piece(n: u8, to: u64) -> Piece {
    Piece {
        object: file(n),
        from: ByteCount::ZERO,
        to: ByteCount::new(to),
        whole: ByteCount::new(100),
    }
}

impl Site {
    fn shows_both(&self, options: impl FnOnce(&mut LinkOptions)) {
        let row = link(SHOWS_BOTH, Audience::Anyone, Setting::Unset);
        let mut what = row.what.clone().into_header();
        options(&mut what.options);
        let grants = [PHOTO, FILM].map(|n| LinkGrant {
            object: file(n),
            part: PartOfObject::Whole,
        });
        let parts = LinkParts {
            grants: List::new(grants.to_vec()).unwrap(),
            ..row.parts.clone().into_header()
        };
        self.leader.commit(&[Change::PutShareRow(ShareRowOf {
            account: self.anna.who.account,
            fact: ShareFact::Link(LinkNow {
                what: Said::new(what).unwrap(),
                parts: Said::new(parts).unwrap(),
                ..row
            }),
        })]);
    }

    /// Somebody opens the link, and a server is shown his credential.
    async fn opens_both(&self, n: u8) -> Known {
        let said = self.asks(SHOWS_BOTH, LinkStep::Open, &stranger(n)).await;
        with_its_credential(&is_open(&said))
    }

    async fn sends(&self, known: &Known, piece: &Piece) -> Visited {
        let asked = AskedVisit::sent(piece, known);
        visit(&self.leader, &self.visits, &asked).await.unwrap()
    }

    /// The downloads and the bytes in the row of the link.
    async fn counted(&self) -> (u64, u64) {
        let account = self.anna.who.account;
        let read = move |view: &dyn RegistryRead| used(view, &account, &id(SHOWS_BOTH));
        let used = self.leader.look(read).await.unwrap();
        (used.downloads, used.bytes_served.get())
    }
}

/// Bob and Carl have both opened a link for one download, and both have the photo. RED when both get the end of the film, or when the one whose last piece
/// got lost does not get it again.
#[tokio::test]
async fn of_two_visitors_one_gets_the_only_download() {
    let site = Site::new().await;
    site.shows_both(|options| options.one_time = Switch::On);
    let (bob, carl) = (site.opens_both(1).await, site.opens_both(2).await);
    for him in [&bob, &carl] {
        let said = site.sends(him, &piece(PHOTO, 100)).await;
        assert!(
            matches!(said, Visited::GoesOn | Visited::Later { .. }),
            "{said:?}"
        );
    }
    let end = piece(FILM, 100);
    assert_eq!(site.sends(&bob, &end).await, Visited::GoesOn);
    assert_eq!(site.counted().await.0, 1);
    assert_eq!(site.sends(&carl, &end).await, Visited::NoMore);
    assert!(matches!(
        site.sends(&bob, &end).await,
        Visited::GoesOn | Visited::Later { .. }
    ));
    assert_eq!(site.counted().await.0, 1);
    let third = site.hears(SHOWS_BOTH, LinkStep::Open, &stranger(3)).await;
    assert_eq!(third, LinkOpened::Used);
}

/// RED when a large file is never a download, because its last piece goes out with another credential than its first one.
#[tokio::test]
async fn a_download_goes_on_with_a_newer_credential() {
    let site = Site::new().await;
    site.shows_both(|options| options.one_time = Switch::On);
    let first = site.opens_both(1).await;
    site.sends(&first, &piece(PHOTO, 100)).await;
    let shows_it = Stands {
        known: Some(&first),
        ..stranger(1)
    };
    let on = site.asks(SHOWS_BOTH, LinkStep::GoOn, &shows_it).await;
    let second = with_its_credential(&is_open(&on));
    assert_ne!(second.nonce, first.nonce);
    let end = site.sends(&second, &piece(FILM, 100)).await;
    assert_eq!(end, Visited::GoesOn);
    assert_eq!(site.counted().await.0, 1);
}

/// The maker has allowed 150 bytes, and each of the files has 100.
#[tokio::test]
async fn a_link_gives_no_more_bytes_than_its_maker_said() {
    let site = Site::new().await;
    let most = BytesLimit::new(150).unwrap();
    site.shows_both(|options| options.most_bytes = Setting::Is(most));
    let him = site.opens_both(1).await;
    let first = site.sends(&him, &piece(PHOTO, 100)).await;
    assert_eq!(first, Visited::GoesOn);
    let second = site.sends(&him, &piece(FILM, 100)).await;
    assert_eq!(second, Visited::NoMore);
    // the row says it now, so every server says no by itself
    assert!(site.counted().await.1 >= 150);
}

/// RED when each picture on a page costs an entry of the log on the disks of all voters, or when what waited gets lost.
#[tokio::test]
async fn many_pieces_are_written_with_one_entry() {
    let site = Site::new().await;
    site.shows_both(|_| {});
    let him = site.opens_both(1).await;
    let before = site.leader.entries();
    let photo = piece(PHOTO, 10);
    assert_eq!(site.sends(&him, &photo).await, Visited::GoesOn);
    assert_eq!(site.leader.entries(), before + 1);
    let second = site.sends(&him, &photo).await;
    assert!(matches!(second, Visited::Later { .. }), "{second:?}");
    for _ in 0..20 {
        assert_eq!(site.sends(&him, &photo).await, Visited::GoesOn);
    }
    assert_eq!(site.leader.entries(), before + 1);
    assert_eq!(site.counted().await, (0, 10));

    let asked = AskedVisit::write_what_waits(&him);
    visit(&site.leader, &site.visits, &asked).await.unwrap();
    assert_eq!(site.leader.entries(), before + 2);
    assert_eq!(site.counted().await, (0, 220));
}

/// RED when somebody can try addresses as fast as he likes.
#[tokio::test]
async fn whoever_tries_made_up_addresses_waits() {
    let (site, him) = (Site::new().await, stranger(1));
    for _ in 0..MISS_CAPACITY {
        let said = site.asks(NOT_THERE, LinkStep::Look, &him).await;
        assert_eq!(said, Visited::NotThere);
    }
    let said = site.asks(OPEN, LinkStep::Look, &him).await;
    assert!(matches!(said, Visited::Slower { .. }), "{said:?}");
    let other = site.hears(OPEN, LinkStep::Look, &stranger(2)).await;
    assert_eq!(other, LinkOpened::Face);
}

/// RED when a table grows with every visitor, or when the newest one goes instead of the oldest.
#[test]
fn what_is_remembered_has_an_end() {
    let now = LeaderTime::from_secs(1_000);
    let mut kept: Kept<usize, usize> = Kept::new(Span::minutes(10));
    for n in 0..=REMEMBERED {
        kept.put(n, n, now);
    }
    assert_eq!((kept.of.len(), kept.order.len()), (REMEMBERED, REMEMBERED));
    assert_eq!(kept.get(&0, now), None);
    assert_eq!(kept.get(&1, now).copied(), Some(1));
    let later = now.checked_add(Span::minutes(10)).unwrap();
    assert_eq!(kept.get(&1, later), None);
    assert_eq!(kept.take(&REMEMBERED, now), Some(REMEMBERED));
    assert_eq!(
        (kept.of.len(), kept.order.len()),
        (REMEMBERED - 2, REMEMBERED - 2)
    );
}

/// RED when the network of a visitor, or what he typed, gets into a line of the log of a server.
#[test]
fn a_question_prints_nothing_about_the_visitor() {
    let ask = LinkResolve {
        asked: AskedLink::Id { link: id(OPEN) },
        step: LinkStep::Look,
        device: Setting::Unset,
    };
    let asked = AskedVisit::resolve(&ask, &stranger(0xcd)).unwrap();
    assert_eq!(format!("{asked:?}"), "AskedVisit(link_resolve)");
}
