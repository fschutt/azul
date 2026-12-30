//! Who gets a new credential from the leader, and who does not. The leader is a real one: his state machine, the entries of his log, the
//! signed map and the keys of the group.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use azlin_creds::{
    verify_credential_bytes, CredError, Credential, InstalledAccount, OwnDevice, RefreshFrom,
    Shown as OnThis, VerifierNow, VerifyRules,
};
use azlin_keys::{ChainSeq, Span};
use azlin_regbase::{
    sign_hello_proof, AccountId, AccountKind, AccountRole, AsksFrom, ClientVersion,
    CredentialNonce, DayStart, DeviceId, DocumentKey, HelloFrom, MemberId, MemberKind, Place,
    PolicyEpoch, RefusalWord,
};
use azlin_registry::account::{apply_delete, DeleteFacts};
use azlin_registry::apply::Applied;
use azlin_registry::canon::to_vec;
use azlin_registry::entries::{EntryKey, LogOf};
use azlin_registry::rows::{AppFacts, AppScopes, RevokeReason};
use azlin_registry::testkit::{
    connection, devices_out, first_entry, key_proof, keys_with, member_out, signing_key, Fixture,
};
use azlin_registry::{
    AccountState, Change, DeviceRow, DeviceState, MemberRow, MemberState, RegistryStore, Sure,
};
use azlin_seams::Hash48;
use rusqlite::{params, Connection};

use super::super::checks::Checker;
use super::super::leader_tests::Leader;
use super::super::{entry_id, SqlRegistry, SCHEMA};
use super::*;
use crate::s3d::keyholder::Keys;

/// Carol, alone in an account of her own, with a laptop and a phone.
struct Carol {
    account: AccountId,
    member: MemberId,
    laptop: DeviceId,
    phone: DeviceId,
    /// The key of the laptop. The phone has it too, so both can ask.
    key: DocumentKey,
}

/// The connection of the laptop. It was open before anything happened to the laptop, and stays open.
const OPEN: u8 = 7;

impl Carol {
    /// The `n`th of these accounts, on `leader`.
    fn on(leader: &Leader, n: u8) -> Carol {
        let carol = Carol {
            account: AccountId::from_bytes([n; 16]),
            member: MemberId::from_bytes([n.wrapping_add(50); 16]),
            laptop: DeviceId::from_bytes([n.wrapping_add(100); 16]),
            phone: DeviceId::from_bytes([n.wrapping_add(150); 16]),
            key: signing_key(n),
        };
        leader.commit(&carol.rows());
        carol
    }

    fn rows(&self) -> Vec<Change> {
        let base = Fixture::new();
        let device = |device| DeviceRow {
            keys: keys_with(&self.key),
            ..base.device_row(self.account, self.member, device, DeviceState::Active)
        };
        vec![
            Change::PutAccount(base.account_row(self.account, AccountKind::Business)),
            Change::PutMember(base.member_row(
                self.account,
                self.member,
                AccountRole::Owner,
                MemberState::Active,
            )),
            Change::PutDevice(device(self.laptop)),
            Change::PutDevice(device(self.phone)),
            Change::AddEntry(first_entry(self.account)),
        ]
    }

    /// `device` asks on the connection `on` for the first time with the credential that it has.
    fn asks_with(&self, device: DeviceId, on: u8, has: Option<CredentialNonce>) -> AskedRefresh {
        self.asks_again(device, on, has, 1)
    }

    /// The same for the time number `attempt`.
    fn asks_again(
        &self,
        device: DeviceId,
        on: u8,
        has: Option<CredentialNonce>,
        attempt: u32,
    ) -> AskedRefresh {
        let from = AsksFrom::Device {
            device,
            last: has,
            attempt,
        };
        let signed = key_proof(&from, &self.account, on, &self.key);
        let shown = Shown {
            account: self.account,
            from: RefreshFrom::Device {
                device,
                proof: signed.proof,
                last: has,
                attempt,
            },
            client: ClientVersion::new(1, 0, 0),
        };
        AskedRefresh {
            shown: shown.encode().unwrap(),
            exporter: signed.exporter.as_bytes().to_vec(),
        }
    }

    fn asks(&self, has: &Credential) -> AskedRefresh {
        self.asks_with(self.laptop, OPEN, Some(has.claims().nonce))
    }
}

/// Changes the rows as the group does it when such an order counts.
fn done<R>(
    leader: &Leader,
    work: impl FnOnce(&SqlRegistry<'_>, &ApplyCtx) -> Result<Applied<R>, ApplyError>,
) {
    let db = leader.sm.lock();
    let mut rows = SqlRegistry::new(&db.conn);
    let ctx = ApplyCtx::new(
        MetaGroupId::FIRST,
        LogIndex::new(1_000),
        leader.now(),
        Sure::Agreed,
    );
    let applied = work(&rows, &ctx).unwrap();
    assert!(
        !applied.changes.is_empty(),
        "the order has changed something"
    );
    rows.commit(&applied.changes).unwrap();
}

fn the_laptop_is_out(leader: &Leader, carol: &Carol) {
    done(leader, |rows, ctx| {
        devices_out(rows, ctx, &[carol.laptop], RevokeReason::DeviceRemoved)
    });
}

/// The bytes of the credential, and the list of the person's devices.
fn granted_answer(said: Refreshed) -> (Vec<u8>, Vec<OwnDevice>) {
    let answer = match said {
        Refreshed::Granted(answer) => RefreshAnswerWire::decode(&answer).unwrap(),
        Refreshed::Refused(answer) | Refreshed::NotTheNewest(answer) => {
            panic!("no credential: {:?}", RefreshAnswerWire::decode(&answer))
        }
        Refreshed::NotNow => panic!("nothing was given out"),
    };
    match answer {
        RefreshAnswerWire::Granted {
            credential, own, ..
        } => (credential, own),
        other => panic!("the answer says something else: {other:?}"),
    }
}

async fn gets(leader: &impl Leads, asked: &AskedRefresh) -> Credential {
    let (paper, _) = granted_answer(refresh(leader, asked).await.unwrap());
    Credential::decode(&paper).unwrap()
}

/// The credential, and what the person hears about her account with it.
async fn hears(leader: &impl Leads, asked: &AskedRefresh) -> (Credential, Option<AccountNotice>) {
    let answer = match refresh(leader, asked).await.unwrap() {
        Refreshed::Granted(answer) => RefreshAnswerWire::decode(&answer).unwrap(),
        other => panic!("no credential: {other:?}"),
    };
    match answer {
        RefreshAnswerWire::Granted {
            credential, notice, ..
        } => (Credential::decode(&credential).unwrap(), notice),
        other => panic!("the answer says something else: {other:?}"),
    }
}

/// The word of the refusal. A credential, also one beside a refusal, is a failure of the test.
async fn no_credential(leader: &impl Leads, asked: &AskedRefresh) -> RefusalWord {
    match refresh(leader, asked).await.unwrap() {
        Refreshed::Refused(answer) => match RefreshAnswerWire::decode(&answer).unwrap() {
            RefreshAnswerWire::Refused { reason, .. } => reason,
            other => panic!("a refusal that says something else: {other:?}"),
        },
        other => panic!("not refused: {other:?}"),
    }
}

/// A server whose copy is behind. It believes that it leads, looks into its old rows, and its entry goes through the group.
struct Behind<'a> {
    group: &'a Leader,
    old: Mutex<Connection>,
    papers: Counted<'a>,
}

impl<'a> Behind<'a> {
    /// Its copy has the rows of today, and none that comes later.
    fn like(group: &'a Leader, carol: &Carol) -> Behind<'a> {
        let old = Connection::open_in_memory().unwrap();
        old.execute_batch(SCHEMA).unwrap();
        SqlRegistry::new(&old).commit(&carol.rows()).unwrap();
        Behind {
            group,
            old: Mutex::new(old),
            papers: Counted {
                keys: &group.keys,
                written: AtomicUsize::new(0),
            },
        }
    }
}

impl Leads for Behind<'_> {
    fn signs(&self) -> &dyn Signs {
        &self.papers
    }

    fn now(&self) -> Result<LeaderTime, NodeError> {
        Leads::now(self.group)
    }

    async fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        let (old, checker) = (self.old.lock().unwrap(), Checker::new());
        let read = rows(&SqlRegistry::new(&old), &checker.checks());
        read.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        self.group.log(order).await
    }
}

/// The keys of the group, and how many papers they were asked for.
struct Counted<'a> {
    keys: &'a Keys,
    written: AtomicUsize,
}

impl Signs for Counted<'_> {
    fn open(&self) -> BoxFuture<'_, Result<SignerId, NotSigned>> {
        self.keys.open()
    }

    fn credential(
        &self,
        key: SignerId,
        facts: GrantClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        self.written.fetch_add(1, Ordering::SeqCst);
        self.keys.credential(key, facts)
    }

    fn assertion(
        &self,
        key: SignerId,
        facts: AssertionClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        self.written.fetch_add(1, Ordering::SeqCst);
        self.keys.assertion(key, facts)
    }
}

/// The laptop gets a credential that every server accepts, on the connections of the laptop and from nobody else.
#[tokio::test]
async fn a_known_device_gets_a_credential_that_only_it_can_show() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let answer = refresh(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    let (paper, own) = granted_answer(answer.unwrap());
    let own: Vec<DeviceId> = own.iter().map(|device| device.device).collect();
    assert_eq!(own.len(), 2);
    assert!(own.contains(&carol.laptop) && own.contains(&carol.phone));

    let anchors = leader.look(|rows| rows.anchors()).await.unwrap();
    let on = connection(9);
    let accepted = |key: &DocumentKey| {
        let from = HelloFrom::Device(carol.laptop);
        let proof = sign_hello_proof(&from, &carol.account, &on, key, &mut OsEntropy).unwrap();
        verify_credential_bytes(
            &paper,
            &OnThis {
                exporter: &on,
                proof: Some(&proof),
            },
            &anchors,
            &InstalledAccount::new(carol.account, MetaGroupId::FIRST),
            VerifierNow::trusted(leader.now()),
            &VerifyRules::DEFAULT,
        )
    };
    let shown = accepted(&carol.key).unwrap();
    assert_eq!(shown.account(), carol.account);
    assert_eq!(shown.member(), carol.member);
    assert_eq!(shown.device(), Some(carol.laptop));
    assert_eq!(shown.scopes(), None);
    assert_eq!(shown.holder(), Holder::Key(carol.key.public().id()));
    let copied = accepted(&signing_key(200));
    assert!(matches!(copied, Err(CredError::Proof(_))), "{copied:?}");
}

/// The condition for the whole session part: who was taken out gets nothing new. Every case has a credential that is good for an hour yet,
/// names it, and asks on the connection that was open before.
#[tokio::test]
async fn a_removed_device_with_its_key_gets_no_new_credential() {
    let leader = Leader::founded().await;

    // the laptop is taken out by the phone
    let carol = Carol::on(&leader, 1);
    let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    let old = gets(&leader, &carol.asks(&old)).await;
    let behind = Behind::like(&leader, &carol);
    the_laptop_is_out(&leader, &carol);
    let entries = leader.entries();
    assert!(old.claims().expires_at > leader.now(), "it is still valid");
    assert_eq!(
        no_credential(&leader, &carol.asks(&old)).await,
        RefusalWord::Unauthorized
    );
    let anew = carol.asks_with(carol.laptop, OPEN + 1, None);
    assert_eq!(
        no_credential(&leader, &anew).await,
        RefusalWord::Unauthorized
    );
    assert_eq!(
        leader.entries(),
        entries,
        "his own rows say it, so nothing is logged"
    );
    // the phone is as before
    gets(&leader, &carol.asks_with(carol.phone, OPEN, None)).await;

    // a server that has not heard of it: its rows say yes, the entry says no, and nothing is signed
    let entries = leader.entries();
    let word = no_credential(&behind, &carol.asks(&old)).await;
    assert_eq!(word, RefusalWord::Unauthorized);
    assert_eq!(leader.entries(), entries + 1);
    assert_eq!(behind.papers.written.load(Ordering::SeqCst), 0);

    // Carol locks everything but her phone
    let carol = Carol::on(&leader, 2);
    let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    done(&leader, |rows, ctx| {
        let all = rows.devices_of_member(&carol.account, &carol.member)?;
        let others = all.iter().map(|row| row.device);
        let others: Vec<DeviceId> = others.filter(|id| *id != carol.phone).collect();
        devices_out(rows, ctx, &others, RevokeReason::DeviceRemoved)
    });
    assert_eq!(
        no_credential(&leader, &carol.asks(&old)).await,
        RefusalWord::Unauthorized
    );
    gets(&leader, &carol.asks_with(carol.phone, OPEN, None)).await;

    // Carol herself is taken out
    let carol = Carol::on(&leader, 3);
    let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    done(&leader, |rows, ctx| {
        member_out(rows, ctx, &carol.account, &carol.member)
    });
    assert_eq!(
        no_credential(&leader, &carol.asks(&old)).await,
        RefusalWord::Unauthorized
    );
    let phone = carol.asks_with(carol.phone, OPEN, None);
    assert_eq!(
        no_credential(&leader, &phone).await,
        RefusalWord::Unauthorized
    );
}

/// Her row alone is enough, also while the rows of her devices do not say it.
#[tokio::test]
async fn somebody_who_is_not_active_gets_no_credential_with_a_device_that_is() {
    let leader = Leader::founded().await;
    let states = MemberState::VARIANTS.iter();
    let states = states.filter(|state| **state != MemberState::Active);
    for (n, state) in (1_u8..).zip(states) {
        let carol = Carol::on(&leader, n);
        let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
        let row =
            Fixture::new().member_row(carol.account, carol.member, AccountRole::Owner, *state);
        leader.commit(&[Change::PutMember(row)]);
        let word = no_credential(&leader, &carol.asks(&old)).await;
        assert_eq!(word, RefusalWord::CredentialsRevoked, "{state:?}");
    }
}

/// The owner has asked for the end of the account: for fourteen days its people still read, and he can take it back. Into one that is closed
/// nobody comes.
#[tokio::test]
async fn an_account_in_its_last_days_gives_out_credentials_and_a_closed_one_none() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let account = carol.account;
    let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    done(&leader, |rows, ctx| {
        apply_delete(rows, ctx, &DeleteFacts::Requested { account })
    });
    let old = gets(&leader, &carol.asks(&old)).await;
    leader.days_later(13);
    gets(&leader, &carol.asks(&old)).await;

    for (n, state) in [(2, AccountState::Locked), (3, AccountState::Archived)] {
        let carol = Carol::on(&leader, n);
        let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
        let mut row = Fixture::new().account_row(carol.account, AccountKind::Business);
        row.state = state;
        leader.commit(&[Change::PutAccount(row)]);
        let word = no_credential(&leader, &carol.asks(&old)).await;
        assert_eq!(word, RefusalWord::AccountLocked, "{state:?}");
    }
}

/// No e-mail reminds anybody. So in the last week the laptop hears it with each new credential, and later on which day something changes.
/// Nobody goes without a credential for that. After a payment the next one says no more of it.
#[tokio::test]
async fn whoever_signs_in_hears_that_the_paid_time_ends() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let today = DayStart::of(leader.now());
    let later = |days| today.plus_days(Span::days(days)).unwrap();
    let earlier = |days| today.minus_days(Span::days(days)).unwrap();
    let (first, said) = hears(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    assert_eq!(said, None, "nobody pays for this account");

    let mut has = first;
    for (paid_until, expected) in [
        (later(30), None),
        (
            later(5),
            Some(AccountNotice::EndsSoon { ends_on: later(5) }),
        ),
        (
            earlier(3),
            Some(AccountNotice::Ended {
                ended_on: earlier(3),
                read_only_from: later(11),
            }),
        ),
        (
            earlier(20),
            Some(AccountNotice::ReadOnly {
                ended_on: earlier(20),
            }),
        ),
        (later(365), None),
    ] {
        let mut row = Fixture::new().account_row(carol.account, AccountKind::Business);
        row.period_until = Some(paid_until);
        leader.commit(&[Change::PutAccount(row)]);
        let (next, said) = hears(&leader, &carol.asks(&has)).await;
        assert_eq!(said, expected, "paid until {paid_until:?}");
        has = next;
    }
}

/// "I could not read it" is never a yes, whichever row it is.
#[tokio::test]
async fn a_row_that_does_not_read_is_an_error_and_no_credential() {
    let leader = Leader::founded().await;
    for (n, table) in (1_u8..).zip(["reg_device", "reg_member", "reg_account", "reg_log_entry"]) {
        let carol = Carol::on(&leader, n);
        let id = match table {
            "reg_device" => to_vec(&carol.laptop),
            "reg_member" => to_vec(&(carol.account, carol.member)),
            "reg_account" => to_vec(&carol.account),
            _ => entry_id(&carol.account, &EntryKey::first_of(LogOf::Team)),
        };
        let old = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
        let entries = leader.entries();
        let sql = |sql: String| leader.sm.lock().conn.execute_batch(&sql).unwrap();
        sql(format!("alter table {table} rename to gone"));
        let said = refresh(&leader, &carol.asks(&old)).await;
        assert!(said.is_err(), "{table} is not there: {said:?}");
        assert_eq!(leader.entries(), entries, "{table} is not there");
        sql(format!("alter table gone rename to {table}"));
        let old = gets(&leader, &carol.asks(&old)).await;
        assert!(old.claims().expires_at > leader.now());

        let entries = leader.entries();
        let damage = format!("update {table} set row = substr(row, 2) where id = ?1");
        let damaged = leader.sm.lock().conn.execute(&damage, params![id]);
        assert_eq!(damaged.unwrap(), 1);
        let said = refresh(&leader, &carol.asks(&old)).await;
        assert!(said.is_err(), "{table} is damaged: {said:?}");
        assert_eq!(leader.entries(), entries, "{table} is damaged");
    }
}

/// A stranger costs the leader a read, and the servers no entry. He does not learn which accounts and devices there are.
#[tokio::test]
async fn whoever_has_not_the_key_costs_no_entry_and_learns_nothing() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let stranger = Carol {
        key: signing_key(99),
        ..carol
    };
    let entries = leader.entries();
    // the right signature, on another connection than the one that it is for
    let mut moved = carol.asks_with(carol.laptop, OPEN, None);
    moved.exporter = connection(OPEN + 1).as_bytes().to_vec();
    // the signature of the laptop, for the phone
    let mut other = Shown::decode(&carol.asks_with(carol.laptop, OPEN, None).shown).unwrap();
    if let RefreshFrom::Device { device, .. } = &mut other.from {
        *device = carol.phone;
    }
    for asked in [
        stranger.asks_with(carol.laptop, OPEN, None),
        AskedRefresh {
            shown: other.encode().unwrap(),
            exporter: connection(OPEN).as_bytes().to_vec(),
        },
        carol.asks_with(DeviceId::from_bytes([222; 16]), OPEN, None),
        moved,
    ] {
        assert_eq!(
            no_credential(&leader, &asked).await,
            RefusalWord::Unauthorized
        );
    }
    assert_eq!(leader.entries(), entries);
}

/// The key that the group signs with is replaced while a question is on its way. The entry with the old one changes nothing, and the second
/// round takes the new one.
#[tokio::test]
async fn a_key_that_was_replaced_on_the_way_is_not_used() {
    /// The first look at the keys says the old one.
    struct Late<'a> {
        group: &'a Leader,
        old: Mutex<Option<SignerId>>,
    }
    impl Signs for Late<'_> {
        fn open(&self) -> BoxFuture<'_, Result<SignerId, NotSigned>> {
            match self.old.lock().unwrap().take() {
                Some(old) => Box::pin(async move { Ok(old) }),
                None => self.group.keys.open(),
            }
        }

        fn credential(
            &self,
            key: SignerId,
            facts: GrantClaims,
        ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
            self.group.keys.credential(key, facts)
        }

        fn assertion(
            &self,
            key: SignerId,
            facts: AssertionClaims,
        ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
            self.group.keys.assertion(key, facts)
        }
    }
    impl Leads for Late<'_> {
        fn signs(&self) -> &dyn Signs {
            self
        }

        fn now(&self) -> Result<LeaderTime, NodeError> {
            Leads::now(self.group)
        }

        async fn look_with<T: Send + 'static>(
            &self,
            rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
        ) -> Result<T, NodeError> {
            self.group.look_with(rows).await
        }

        async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
            self.group.log(order).await
        }
    }

    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let late = Late {
        group: &leader,
        old: Mutex::new(Some(signing_key(77).public().id())),
    };
    let entries = leader.entries();
    let paper = gets(&late, &carol.asks_with(carol.laptop, OPEN, None)).await;
    let open = leader.keys.open().await.unwrap();
    assert_eq!(paper.certificate().cred_pub.id(), open);
    assert_eq!(leader.entries(), entries + 2);
    let laptop = carol.laptop;
    let row = leader.look(move |rows| rows.device(&laptop)).await;
    let last = row.unwrap().unwrap().last_given.unwrap();
    assert_eq!(
        last.gave,
        paper.claims().nonce,
        "the first entry wrote no number down"
    );
}

/// Without the key of the group nothing is given out, and no entry says that something was.
#[tokio::test]
async fn a_leader_without_the_key_gives_out_nothing() {
    let leader = Leader::new().await;
    let carol = Carol::on(&leader, 1);
    let entries = leader.entries();
    let asked = carol.asks_with(carol.laptop, OPEN, None);
    assert_eq!(refresh(&leader, &asked).await.unwrap(), Refreshed::NotNow);
    assert_eq!(leader.entries(), entries);
}

/// With a clock that is a year ahead a credential for some hours would be good for a year. The laptop asks again, and when the clock is right
/// it gets one.
#[tokio::test]
async fn a_leader_that_does_not_know_the_time_signs_no_credential() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let asked = carol.asks_with(carol.laptop, OPEN, None);
    let entries = leader.entries();
    leader.knows_the_time(false);
    let said = refresh(&leader, &asked).await;
    assert!(matches!(said, Err(NodeError::Unavailable(_))), "{said:?}");
    assert_eq!(leader.entries(), entries, "and no entry says that he did");
    leader.knows_the_time(true);
    gets(&leader, &asked).await;
}

/// The day on which two computers seem to have asked with the key of `device`.
async fn twice_on(leader: &Leader, device: DeviceId) -> Option<DayStart> {
    let row = leader.look(move |rows| rows.device(&device)).await;
    row.unwrap().unwrap().twice_on
}

/// The answer gets lost, so the laptop names the same credential again. That is no second computer. A credential that was replaced long
/// ago is one, and both get their credential: the row says it, and the person decides.
#[tokio::test]
async fn a_lost_answer_is_no_second_computer_and_an_old_credential_is_one() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let first = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    let second = gets(&leader, &carol.asks(&first)).await;
    assert_ne!(second.claims().nonce, first.claims().nonce);
    let again = carol.asks_again(carol.laptop, OPEN, Some(first.claims().nonce), 2);
    let third = gets(&leader, &again).await;
    assert_eq!(
        twice_on(&leader, carol.laptop).await,
        None,
        "the second one never arrived"
    );
    let fourth = gets(&leader, &carol.asks(&third)).await;
    assert_ne!(fourth.claims().nonce, third.claims().nonce);
    assert_eq!(twice_on(&leader, carol.laptop).await, None);

    let answer = refresh(&leader, &carol.asks(&first)).await.unwrap();
    let (_, own) = granted_answer(answer);
    let today = DayStart::of(leader.now());
    assert_eq!(twice_on(&leader, carol.laptop).await, Some(today));
    let laptop = own.first().unwrap();
    assert_eq!(
        (laptop.device, laptop.twice_on),
        (carol.laptop, Some(today))
    );
}

/// The laptop asks one server, gives up after five seconds and asks another one. The first one gets to its question after all. RED when
/// that one looks like the question of a copy of the key, or ends the credential that the laptop has just got.
#[tokio::test]
async fn a_question_that_comes_late_changes_nothing_and_hears_the_number() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let first = gets(&leader, &carol.asks_with(carol.laptop, OPEN, None)).await;
    let has = Some(first.claims().nonce);
    let slow = carol.asks_again(carol.laptop, OPEN, has, 1);
    // a server that believes that it leads, and does not hear of the second question
    let behind = Behind::like(&leader, &carol);
    let second = gets(&leader, &carol.asks_again(carol.laptop, OPEN + 1, has, 2)).await;

    let laptop = carol.laptop;
    let before = leader.look(move |rows| rows.device(&laptop)).await;
    let before = before.unwrap();
    let hears = RefreshAnswerWire::NotTheNewest { attempt: 2 };
    let hears = Refreshed::NotTheNewest(hears.encode().unwrap());
    let entries = leader.entries();
    assert_eq!(refresh(&leader, &slow).await.unwrap(), hears);
    assert_eq!(leader.entries(), entries, "the rows of the leader say it");
    assert_eq!(refresh(&behind, &slow).await.unwrap(), hears);
    assert_eq!(leader.entries(), entries + 1);
    assert_eq!(behind.papers.written.load(Ordering::SeqCst), 0);
    let after = leader.look(move |rows| rows.device(&laptop)).await;
    assert_eq!(after.unwrap(), before);

    gets(&leader, &carol.asks(&second)).await;
    assert_eq!(twice_on(&leader, carol.laptop).await, None);
}

/// The credential of the mail server says "an app", and names no space: what it may do say its grants, at the moment when it asks. The word
/// is for apps alone. Carol asks for it with her own key and her own number, and gets nothing.
#[tokio::test]
async fn an_app_gets_a_credential_for_an_app_and_a_person_gets_none() {
    let leader = Leader::founded().await;
    let carol = Carol::on(&leader, 1);
    let app = MemberId::from_bytes([240; 16]);
    let row = MemberRow {
        kind: MemberKind::App,
        keys: Some(keys_with(&carol.key)),
        app: Some(AppFacts {
            apps: AppScopes::new(b"mail".to_vec()).unwrap(),
            expires_at: None,
            attestation_policy: None,
        }),
        ..Fixture::new().member_row(carol.account, app, AccountRole::Member, MemberState::Active)
    };
    leader.commit(&[Change::PutMember(row)]);
    let asks = |member| {
        let signed = key_proof(&AsksFrom::App(member), &carol.account, OPEN, &carol.key);
        let shown = Shown {
            account: carol.account,
            from: RefreshFrom::App {
                member,
                proof: signed.proof,
            },
            client: ClientVersion::new(1, 0, 0),
        };
        AskedRefresh {
            shown: shown.encode().unwrap(),
            exporter: signed.exporter.as_bytes().to_vec(),
        }
    };
    let (paper, own) = granted_answer(refresh(&leader, &asks(app)).await.unwrap());
    assert!(own.is_empty(), "an app has no devices");
    let paper = Credential::decode(&paper).unwrap();
    let claims = paper.claims();
    assert_eq!((claims.member, claims.device), (app, None));
    let itself = Scopes::new(vec![Scope::AppItself]).unwrap();
    assert_eq!(claims.scopes, Some(itself));

    let word = no_credential(&leader, &asks(carol.member)).await;
    assert_eq!(word, RefusalWord::Unauthorized);
}

/// What a grant reaches, as the scopes of the credential. `None` in a credential means "whatever the person may do", so it stands there for
/// the person's own devices alone.
#[test]
fn an_app_and_somebody_who_comes_back_get_one_scope_each() {
    let facts = |reaches| GrantFacts {
        account: AccountId::from_bytes([1; 16]),
        member: MemberId::from_bytes([2; 16]),
        device: None,
        policy_epoch: PolicyEpoch::ZERO,
        issued_at: LeaderTime::from_secs(1_800_000_000),
        expires_at: LeaderTime::from_secs(1_800_000_600),
        nonce: CredentialNonce::from_bytes([3; 16]),
        reaches,
        sso: None,
        holder: signing_key(1).public().id(),
        hardware: None,
        place: Place {
            seq: ChainSeq::MIN,
            hash: Hash48::from_bytes([4; 48]),
            restores: RestoreEpoch::ZERO,
        },
    };
    let scopes = |reaches| claims_of(&facts(reaches)).map(|claims| claims.scopes);
    let recovering = Scopes::new(vec![Scope::Recovering]).unwrap();
    assert_eq!(scopes(Reaches::Recovering), Ok(Some(recovering)));
    assert_eq!(scopes(Reaches::AllOfThePerson), Ok(None));
    let mail = AppScopes::new(b"mail".to_vec()).unwrap();
    let itself = Scopes::new(vec![Scope::AppItself]).unwrap();
    assert_eq!(scopes(Reaches::Apps(mail)), Ok(Some(itself)));
}
