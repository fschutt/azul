//! The lists are real ones, signed with real keys. Only the servers are missing: what they would take is put into the lists here.

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{NewAccount, OwnDevice, WithKey},
    new_keys::names::{EntryNames, Name},
    signed_in::{MemberList, NewSpace, TeamLog},
};
use azlin_keys::strong::recovery::WayForm;
use azlin_regbase::new_key_suite;
use azlin_requests::key::{request_key, secret_for};
use azlin_seams::{AccountKind, ChainSeq, Stamp};
use azlin_spaces::{access, Caps, Principal, SpaceKind, SpaceRefusal};
use azlin_teamlog::{Role, TrustedKeys};
use azlin_wire::verbs::{SpaceChange, SpaceRow, TeamChange, TeamRow};

use super::{
    super::{
        ask_files::{ends, from_visitors, Most},
        space_change::Behind,
    },
    *,
};

const SPACE: SpaceId = SpaceId::from_bytes([0x51; 16]);
/// What the space seals with. The test needs no more of its key.
const OF_SPACE: [u8; 32] = [9; 32];

fn at(minute: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + 60 * minute)
}

/// The names with which somebody opens an account. Her device has none here.
fn called(person: &str) -> EntryNames {
    EntryNames::Person {
        name: Name::new(person).unwrap(),
        mail: None,
        device: None,
    }
}

/// Anna's laptop, her account, and her space.
struct Anna {
    new: NewAccount,
    team: TeamLog,
    list: MemberList,
    now: Stamp,
}

impl Anna {
    fn new() -> Anna {
        let new = NewAccount::draw(
            AccountKind::Personal,
            &called("Anna"),
            at(0),
            &mut OsEntropy,
        )
        .unwrap();
        let mut team = TeamLog::new(new.account(), TrustedKeys::none());
        let opens = new.first_change(WayForm::ForTests, &mut OsEntropy).unwrap();
        team_takes(&mut team, &opens, at(0));
        let mut list = MemberList::new(SPACE, &team);
        let made = NewSpace::make(
            SPACE,
            SpaceKind::Root,
            &team,
            new.first_device(),
            at(1),
            &mut OsEntropy,
        );
        list_takes(&mut list, made.unwrap().change(), &team, at(1));
        Anna {
            new,
            team,
            list,
            now: at(2),
        }
    }

    fn laptop(&self) -> &OwnDevice {
        self.new.first_device()
    }

    fn behind(&self) -> Behind<'_> {
        Behind {
            team: &self.team,
            list: &self.list,
            me: self.laptop(),
            now: self.now,
        }
    }

    fn orders(&mut self, order: SpaceOrder) -> Result<(), NotChanged> {
        let (change, after) = self.behind().sign(order, &mut OsEntropy)?;
        let mut list = self.list.clone();
        list_takes(&mut list, &change, &self.team, self.now);
        assert_eq!(list.place(), after.place());
        self.list = list;
        Ok(())
    }

    /// A change of the team, signed by the laptop.
    fn team_changes(&mut self, make: impl Fn(&WithKey<'_>) -> TeamChange) {
        let (me, person, stored) = (self.new.first_device(), self.new.person(), BTreeSet::new());
        let change = make(&WithKey::of(&self.team, me, person, &stored, self.now).unwrap());
        team_takes(&mut self.team, &change, self.now);
    }

    /// A mail server with this key for signing gets a key for signing in, and the right to send to `request`.
    fn lets_in(&mut self, request: &FileRequest) -> NewApp {
        let app = NewApp::draw(&mut OsEntropy).unwrap();
        self.team_changes(|inside| app.let_in(inside, &mut OsEntropy).unwrap());
        self.orders(may_send(request.request, app.member()))
            .unwrap();
        app
    }

    fn mailbox(&mut self, number: u8, sender: &SignerPublic) -> FileRequest {
        let request = RequestId::from_bytes([number; 16]);
        let (key, _) = request_key(new_key_suite(), &OF_SPACE, &SPACE, &request).unwrap();
        let made = mailbox(request, key, sender.clone(), &self.team.at(self.now));
        let op = SpaceOp::RequestSet(made.clone());
        self.orders(SpaceOrder {
            op,
            keys: Vec::new(),
        })
        .unwrap();
        made
    }

    /// The apps that may send to `request`, without the one with the newest key.
    fn older(&self, request: &FileRequest, newest: &NewApp) -> Vec<(MemberId, MemberState)> {
        let mut apps = apps_of(self.list.state(), &self.team.at(self.now), request.request);
        apps.retain(|(app, _)| *app != newest.member());
        apps
    }

    /// The first of the steps that take a server out: the app and its right.
    fn takes_app_out(&mut self, app: MemberId) {
        self.team_changes(|inside| take_app_out(inside, &app, &mut OsEntropy).unwrap());
        let op = SpaceOp::Revoke {
            grantee: Grantee::Member(app),
        };
        self.orders(SpaceOrder {
            op,
            keys: Vec::new(),
        })
        .unwrap();
    }

    fn servers(&self) -> Vec<MailServerStands> {
        standing(self.list.state(), &self.team.at(self.now))
    }
}

fn team_takes(team: &mut TeamLog, change: &TeamChange, time: Stamp) {
    let mut seq = team.next();
    let rows = change.entries.as_slice().iter().map(|entry| {
        let row = TeamRow {
            seq: seq.unwrap(),
            time,
            entry: entry.clone(),
        };
        seq = row.seq.next();
        row
    });
    let rows: Vec<TeamRow> = rows.collect();
    team.take(&rows, time).unwrap();
}

fn list_takes(list: &mut MemberList, change: &SpaceChange, team: &TeamLog, time: Stamp) {
    let seq = list.next().unwrap_or(ChainSeq::MIN);
    let row = SpaceRow {
        seq,
        time,
        entry: change.entry.clone(),
    };
    list.take(&[row], team, time).unwrap();
}

fn sender() -> SignerPublic {
    DocumentKey::generate(&mut OsEntropy)
        .unwrap()
        .public()
        .clone()
}

#[test]
fn a_mail_server_may_send_files_to_one_request_and_nothing_else() {
    let mut anna = Anna::new();
    let request = anna.mailbox(1, &sender());
    let app = anna.lets_in(&request);

    let right = grant_of(anna.list.state(), &app.member()).unwrap();
    assert_eq!(
        right.role,
        GrantRole::Uploader {
            request: request.request
        }
    );
    assert!(!right.reads());
    // No other right reaches it by a group or by its role, and it signs no order of the team. So whoever breaks into the server
    // lists, reads, changes and deletes nothing, also not the mails that it has sent itself.
    let team = anna.team.at(anna.now);
    let row = team.member(&app.member()).unwrap();
    assert_eq!((row.kind, row.role), (MemberKind::App, Role::Member));
    assert!(row.app.as_ref().unwrap().scopes.is_empty());
    let asks = Principal::Member {
        member: app.member(),
        groups: team.effective_groups(&app.member(), anna.now),
    };
    assert_eq!(access(anna.list.state(), &asks, anna.now), Caps::DROP);
    // Whoever has the key of the space opens the mails.
    assert!(secret_for(&request.key, &OF_SPACE, &SPACE, &request.request).is_some());
}

#[test]
fn the_same_server_finds_its_request_and_another_one_does_not() {
    let mut anna = Anna::new();
    let (one, other) = (sender(), sender());
    let first = anna.mailbox(1, &one);
    let ended = anna.mailbox(2, &one);
    let op = SpaceOp::RequestEnd {
        request: ended.request,
    };
    anna.orders(SpaceOrder {
        op,
        keys: Vec::new(),
    })
    .unwrap();

    let found = |sender: &SignerPublic| -> Vec<RequestId> {
        requests_from(anna.list.state(), sender)
            .map(|row| row.request.request)
            .collect()
    };
    assert_eq!(found(&one), [first.request]);
    assert!(found(&other).is_empty());
}

/// With a new key the old one has to go, and only the one of this server.
#[test]
fn a_new_key_takes_the_older_ones_of_the_same_server_out() {
    let mut anna = Anna::new();
    let (mine, other) = (anna.mailbox(1, &sender()), anna.mailbox(2, &sender()));
    let old = anna.lets_in(&mine);
    anna.lets_in(&other);
    let new = anna.lets_in(&mine);
    assert_eq!(
        anna.older(&mine, &new),
        [(old.member(), MemberState::Active)]
    );

    // The computer goes off after the first of the two steps. The next time it does the second one.
    anna.team_changes(|inside| take_app_out(inside, &old.member(), &mut OsEntropy).unwrap());
    assert_eq!(
        anna.older(&mine, &new),
        [(old.member(), MemberState::Removed)]
    );
    let grantee = Grantee::Member(old.member());
    let op = SpaceOp::Revoke { grantee };
    anna.orders(SpaceOrder {
        op,
        keys: Vec::new(),
    })
    .unwrap();
    assert!(anna.older(&mine, &new).is_empty());
}

/// Somebody broke into the first server. He has the key with which it signs mails, and he does not need to sign in for sending one. So the server is
/// out only when its request has ended, and it stands in the list of the mail servers until then.
#[test]
fn a_mail_server_is_out_when_its_app_is_out_and_its_request_has_ended() {
    let mut anna = Anna::new();
    let (first, second) = (anna.mailbox(1, &sender()), anna.mailbox(2, &sender()));
    let (one, other) = (anna.lets_in(&first), anna.lets_in(&second));
    let stands = |request: &FileRequest, apps: &[MemberId]| MailServerStands {
        request: request.request,
        apps: apps.to_vec(),
    };
    let there = [stands(&first, &[one.member()]), stands(&second, &[other.member()])];
    assert_eq!(anna.servers(), there);

    anna.takes_app_out(one.member());
    assert_eq!(anna.servers()[0], stands(&first, &[]), "it can still send");
    let order = ends(anna.list.state(), first.request).unwrap();
    anna.orders(order).unwrap();
    assert_eq!(anna.servers(), there[1..]);
    assert!(ends(anna.list.state(), first.request).is_none(), "it is over");
    let row = anna.list.state().request(&first.request).unwrap();
    assert!(secret_for(&row.request.key, &OF_SPACE, &SPACE, &first.request).is_some(), "what came before still opens");
}

/// "Send me the photos" is a request of the same list, for everybody with the address. It is no mail server.
#[test]
fn a_request_for_visitors_stands_in_the_signed_list_until_somebody_ends_it() {
    let mut anna = Anna::new();
    let server = anna.mailbox(1, &sender());
    let id = RequestId::from_bytes([2; 16]);
    let (key, _) = request_key(new_key_suite(), &OF_SPACE, &SPACE, &id).unwrap();
    let team = anna.team.at(anna.now);
    let photos = from_visitors(id, key, Some(at(60)), Most::default(), &team, anna.now);
    assert_eq!((&photos.writer, photos.expires), (&None, Some(at(60))));
    let op = SpaceOp::RequestSet(photos.clone());
    anna.orders(SpaceOrder {
        op,
        keys: Vec::new(),
    })
    .unwrap();
    assert_eq!(anna.list.state().request(&id).unwrap().request, photos);
    let servers: Vec<RequestId> = anna.servers().iter().map(|one| one.request).collect();
    assert_eq!(servers, [server.request]);

    let order = ends(anna.list.state(), id).unwrap();
    anna.orders(order).unwrap();
    assert!(ends(anna.list.state(), id).is_none(), "it is over");
    let row = anna.list.state().request(&id).unwrap();
    assert!(row.ended_at.is_some());
    let secret = secret_for(&row.request.key, &OF_SPACE, &SPACE, &id);
    assert!(secret.is_some(), "what came before still opens");
}

/// A request keeps its key for life: the mails that are on their way are sealed to it.
#[test]
fn an_entry_that_the_rules_refuse_is_not_sent() {
    let mut anna = Anna::new();
    let request = anna.mailbox(1, &sender());
    let (key, _) = request_key(new_key_suite(), &[1; 32], &SPACE, &request.request).unwrap();
    let op = SpaceOp::RequestSet(FileRequest { key, ..request });
    let refused = anna.orders(SpaceOrder {
        op,
        keys: Vec::new(),
    });
    assert_eq!(
        refused,
        Err(NotChanged::Refused(SpaceRefusal::AnotherRequestKey))
    );
}
