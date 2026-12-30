//! Bob may send files to a request and read nothing. He asks this node for the key of the request, and his program believes it only with the entry of a
//! manager. The signatures and the check of his program are the real ones.

use azlin_chain::Running;
use azlin_creds::{Certificate, GrantClaims};
use azlin_guest_proof::testkit::{device, member, seal_key, Company, Servers, Space};
use azlin_guest_proof::{Heads, Reader};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{
    document_verifier, AccountKind, AccountRole, HelloFrom, PolicyEpoch, RequestId,
};
use azlin_registry::entries::{EntryKey, EntryRow, LogMark, LogOf};
use azlin_registry::rows::{DeviceState, MemberState};
use azlin_registry::space_rows::{SpaceFact, SpaceRowOf, Took};
use azlin_registry::testkit::Fixture;
use azlin_registry::Change;
use azlin_seams::{Epoch, Span, Stamp};
use azlin_spaces::{Actor, Authority, FileRequest, GrantRole, GrantTo, Judged, Payer, SpaceOp};
use azlin_teamlog::Role;
use azlin_wire::body::Body as _;
use azlin_wire::head::Header as _;
use azlin_wire::refuse::{NotFound, Refusal, WhyWait};
use azlin_wire::values::Setting;
use azlin_wire::verbs::RightProof;

use super::super::allowed::{May, Yes};
use super::super::between::After;
use super::super::guests::tests::log_of;
use super::super::proofs::tests::key_row;
use super::super::session::Guest;
use super::super::test_bed::{row, Bed, Fault, Got, Person, NOW};
use super::*;

const ALICE: u8 = 1;
const BOB: u8 = 2;
const INVOICES: RequestId = RequestId::from_bytes([0x71; 16]);
const NOBODYS: RequestId = RequestId::from_bytes([0x73; 16]);

/// A node with Alice's company, her space with a request in it, and Bob at his laptop.
struct Office {
    bed: Bed,
    company: Company,
    space: Space,
    bob: Guest,
}

impl Office {
    async fn new() -> Office {
        let mut company = Company::new(1);
        company.lets_in(ALICE, BOB, Role::Member, &[]);
        let account = company.account();
        let mut space = Space::new(&company, ALICE, 7);
        let mut list = Listed {
            mark: None,
            rows: Vec::new(),
        };
        list.adds(&company, &space, Authority::Creator);
        for op in [
            SpaceOp::RequestSet(invoices()),
            SpaceOp::Grant {
                to: GrantTo::Member(member(BOB)),
                role: GrantRole::Uploader { request: INVOICES },
                cap_bytes: None,
                payer: Payer::Owner,
            },
        ] {
            space.adds(&company, ALICE, Authority::Manager, op);
            list.adds(&company, &space, Authority::Manager);
        }

        let bed = Bed::new();
        let made = Fixture::new();
        let role = AccountRole::Member;
        let bobs = made.member_row(account, member(BOB), role, MemberState::Active);
        let laptop = made.device_row(account, member(BOB), device(BOB), DeviceState::Active);
        {
            let mut around = bed.desk.around();
            around.accounts.insert(account.to_string(), row(&account));
            let first = made.account_row(account, AccountKind::Team);
            around.registry.seed(&[Change::PutAccount(first)]);
            around.registry.seed(&log_of(&company));
            around.registry.seed(&list.all(&company, &space));
            around.registry.seed(&[key_row(&bed.desk.signs)]);
            let rows = [Change::PutMember(bobs), Change::PutDevice(laptop)];
            around.registry.seed(&rows);
        }

        let person = Person {
            member: member(BOB),
            ..bed.authority.device(account)
        };
        let claims = GrantClaims {
            device: Some(device(BOB)),
            policy_epoch: PolicyEpoch::new(1),
            place: company.place(),
            ..person.claims()
        };
        let person = person.with(bed.authority.sign(claims));
        let yes = May::Yes(Yes {
            owner: Some(account),
            space: Some(space.id()),
            places: Default::default(),
        });
        {
            let mut around = bed.desk.around();
            around.rights.insert(person.member, yes.clone());
            around.rights_of_the_leader.insert(person.member, yes);
        }
        let (bob, exporter) = bed.stranger();
        let from = HelloFrom::Device(device(BOB));
        let (got, after) = bed.hello(&bob, &person.shows_as(from, exporter)).await;
        assert_eq!((got.status(), after), (Status::Ok, After::Known), "{got:?}");
        Office {
            bed,
            company,
            space,
            bob,
        }
    }

    async fn asks(&self, request: RequestId) -> Got {
        let ask = SpaceKeyGet {
            of: KeysOf::Request {
                space: self.space.id(),
                request,
            },
            from: Epoch::FIRST,
            after: Setting::Unset,
        };
        self.bed.ask(&self.bob, ask, b"").await
    }
}

fn invoices() -> FileRequest {
    FileRequest {
        request: INVOICES,
        key: seal_key(9),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    }
}

/// The member list of a space as rows.
struct Listed {
    mark: Option<LogMark>,
    rows: Vec<Change>,
}

impl Listed {
    /// The newest entry, and how it was judged.
    fn adds(&mut self, company: &Company, space: &Space, authority: Authority) {
        let account = company.account();
        let newest = space.state().chain_head().expect("a first entry");
        let sent = space.entry_at(newest.seq).expect("the newest entry");
        let entry = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Space(space.id()),
                seq: newest.seq,
            },
            time: company.now(),
            hash: newest.hash,
            entry: sent.encode().expect("a short entry"),
        };
        let judged = Judged {
            by: Actor {
                account,
                member: member(ALICE),
            },
            authority,
            counts_from: company.now(),
            wait: None,
        };
        let took = Took {
            entry: newest.seq,
            judged,
        };
        self.mark = Some(LogMark::after(self.mark.as_ref(), &entry, None));
        self.rows.push(Change::AddEntry(entry));
        let fact = SpaceFact::Took(space.id(), took);
        self.rows
            .push(Change::PutSpaceRow(SpaceRowOf { account, fact }));
    }

    /// All rows of the space. The one that says what it is comes first, because the store takes no other row of a new space before it.
    fn all(self, company: &Company, space: &Space) -> Vec<Change> {
        let account = company.account();
        let now = space.state().row().expect("a space");
        let mut all = vec![Change::PutSpaceRow(SpaceRowOf {
            account,
            fact: SpaceFact::Now(now),
        })];
        all.extend(self.rows);
        all.push(Change::PutLogMark(self.mark.expect("a first entry")));
        all
    }
}

/// Bob's program checks the two heads, finds the entry of a manager, and has the key. A request that never was gives no proof.
#[tokio::test]
async fn whoever_sends_files_gets_the_key_with_the_entry_of_a_manager() {
    let office = Office::new().await;
    let got = office.asks(INVOICES).await;
    got.done::<SpaceKeyGetAnswer>();
    let proof = RightProof::read(&got.body).expect("a proof");

    // Both ends are signed by the key that this certificate names.
    let certificate = Certificate::decode(proof.certificate.as_bytes());
    let key = certificate.expect("a certificate").cred_pub.id();
    assert_eq!(proof.team_head.signer(), key);

    let servers: &Servers = &office.bed.desk.signs;
    let (account, space) = (office.company.account(), office.space.id());
    let time = servers.time(Stamp::from_secs(NOW));
    let running = Running::since_the_start(Span::ZERO);
    let team = proof.team_head.check(account, servers.documents());
    let Setting::Is(head) = &proof.space_head else {
        panic!("a proof about a space has two heads");
    };
    let list = head.check(account, space, servers.documents());
    let heads = Heads {
        team: team.expect("signed").fresh(&time, running).expect("of now"),
        space: list.expect("signed").fresh(&time, running).expect("of now"),
    };
    let signatures = document_verifier();
    let reader = Reader {
        account,
        signatures: &signatures,
        own: None,
        list: None,
        passkeys: None,
    };
    let made = reader.who_made(space, &INVOICES, &proof, &heads);
    let made = made.expect("Alice manages the space");
    assert_eq!((made.by, made.request), (member(ALICE), invoices()));

    let what = Missing::Request;
    let nothing: Refusal = NotFound { what }.into();
    assert_eq!(office.asks(NOBODYS).await.refused(), nothing);
}

/// This server is cut off, and at 12:04 the others take the entry that ends the request. With a signed "the list ends here, as of 12:05" from this server the
/// scan station would call that entry an alarm later. So the station hears that it should ask again.
#[tokio::test]
async fn a_server_that_is_behind_signs_no_end_of_a_list_for_a_file_request() {
    let office = Office::new().await;
    office.bed.desk.around().fault = Some(Fault::NoLeader);
    assert_eq!(office.asks(INVOICES).await.waits(), WhyWait::TooFew);
    office.bed.desk.around().fault = None;
    office.asks(INVOICES).await.done::<SpaceKeyGetAnswer>();
}
