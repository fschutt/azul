//! Drives of a storage operator other than Azlin. What is asserted is what the servers of the tests RECEIVE: a drive
//! token leaves for its own operator and for nobody else, whatever the files of this computer say.

use std::sync::Arc;

use azul_appkit_config::operators::{
    sign_card, Adding, CardBody, Operator, OperatorLink, PriceKeyText, MAX_OPERATORS,
};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{self, sig_keygen, SigningKeys},
    Policy,
};
use azul_storage::{
    config::{keyring_key, DriveAuth, DriveEntry, DriveLocation},
    keyring::{KeyringNamespace, KeyringStore, MemoryKeyring},
    operator::{OperatorTrust, PriceKey},
    testing::TempDir,
    trust::TrustClass,
    HttpCall, HttpReply, Transport,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use super::{grant_key, header, json as reply, Fake, Shared};
use crate::{
    account::{Account, JoinCode},
    claim::ClaimKey,
    drive::{opened_at, AzlinAccount, TransportFactory},
    operators::{bind, family_of, fetch_card, split, test_cluster, OperatorProblem, OperatorStore},
    pending::{self, PendingCheckout, Polled, Transient},
    prices::{self, Whose},
    shared::{RefreshOutcome, SharedKeyring},
    state::StateDir,
    token::TokenError,
    AzlinSession, TokenServer,
};

const LIVE: &str = "https://token.azlin.io";

/// An operator with its keys, and the server that answers for it.
struct Party {
    keys: SigningKeys,
    card: Operator,
    fake: Arc<Fake>,
}

/// The price key made from one byte, and its public half as a card writes it.
fn price_key(seed: u8) -> (SigningKeys, String) {
    let keys = SigningKeys::from_bytes(SUITE_STRONG_1024, &[seed; 64]).unwrap();
    let public = STANDARD.encode(keys.verify_keys().to_bytes());
    (keys, public)
}

fn body(name: &str, host: &str, serial: u64) -> CardBody {
    CardBody {
        name: name.to_string(),
        token_server: format!("https://token.{host}"),
        hosts: vec![format!(".s3.{host}")],
        contact: String::new(),
        serial,
        test: false,
        price_keys: vec![PriceKeyText {
            generation: 4,
            suite: 3,
            key: price_key(9).1,
        }],
    }
}

fn read(keys: &SigningKeys, body: &CardBody) -> Operator {
    Operator::read(&sign_card(keys, body, &mut OsRng).unwrap()).unwrap()
}

/// The drive `id` as the token server of `host` answers it, with the drive token `token`.
fn answer(host: &str, id: &str, token: &str) -> Value {
    json!({
        "drive": {"id": id, "name": "Photos",
            "location": {"kind": "s3", "endpoint": format!("https://b1.s3.{host}"), "region": "eu", "bucket": "d-1",
                "path_style": true, "auth": {"type": "azlin", "drive_id": id, "account_url": "https://evil.example"}}},
        "credentials": {"access_key_id": "AK", "secret_access_key": "sk", "session_token": "st",
            "expires_at": "2099-01-01T00:00:00Z"},
        "drive_token": token, "tier": "100GB",
    })
}

/// An operator whose server signs up `d_1`, rotates its token, invites, and answers everything else with `{}`.
fn party(name: &str, host: &'static str) -> Party {
    let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap();
    let card = read(&keys, &body(name, host, 1));
    let fake = Fake::new(move |call, _| {
        let path = call
            .url
            .trim_start_matches(&format!("https://token.{host}"));
        Ok(match path {
            "/v1/drives" => reply(201, &answer(host, "d_1", "dt_f.0.aaa").to_string()),
            "/v1/drives/d_1/credentials" => {
                reply(200, &answer(host, "d_1", "dt_f.1.bbb").to_string())
            }
            "/v1/drives/d_1/lockdown" => reply(200, &answer(host, "d_1", "dt_g.0.new").to_string()),
            "/v1/drives/d_1/members" => {
                reply(201, r#"{"member": "m_2", "drive_token": "dt_m.0.joins"}"#)
            }
            _ => reply(200, "{}"),
        })
    });
    Party { keys, card, fake }
}

/// The transport the apps make for an operator: its card's hosts, and the operator it says it is of.
struct Of(Arc<Fake>, OperatorTrust);

impl Transport for Of {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.1.admits(&call.url)?;
        self.0.send(call)
    }

    fn trust_class(&self) -> TrustClass {
        TrustClass::Operator
    }

    fn operator(&self) -> Option<&OperatorTrust> {
        Some(&self.1)
    }
}

impl Party {
    fn transport(&self) -> Of {
        Of(self.fake.clone(), self.card.trust().clone())
    }

    fn transports(&self) -> TransportFactory {
        let (fake, trust) = (self.fake.clone(), self.card.trust().clone());
        Arc::new(move || Box::new(Of(fake.clone(), trust.clone())) as Box<dyn Transport>)
    }

    fn url(&self) -> &str {
        self.card.token_server()
    }

    /// The bearer tokens this server received.
    fn bearers(&self) -> Vec<String> {
        self.fake
            .calls()
            .iter()
            .filter_map(|call| header(call, "authorization"))
            .map(str::to_string)
            .collect()
    }
}

fn azlin() -> Arc<Fake> {
    Fake::new(|_, _| Ok(reply(200, "{}")))
}

fn azlin_transports(fake: &Arc<Fake>) -> TransportFactory {
    let fake = fake.clone();
    Arc::new(move || Box::new(Shared(fake.clone())) as Box<dyn Transport>)
}

fn keyring(dir: &TempDir) -> (SharedKeyring, Arc<MemoryKeyring>) {
    let keyring = Arc::new(MemoryKeyring::new());
    let shared = SharedKeyring::with_lock_root(
        keyring.clone(),
        KeyringNamespace::azlin_shared(),
        dir.path(),
    );
    (shared, keyring)
}

/// `d_1` of `party` on this device: its entry of the drives file, its session in `shared`.
fn signed_up(party: &Party, shared: &SharedKeyring) -> DriveEntry {
    let transport = party.transport();
    let server = TokenServer::new(party.url(), &transport).unwrap();
    let bundle = server.create_dev_drive("Photos", "100GB").unwrap();
    shared.keep_new_drive(&bundle).unwrap();
    bundle.entry_named("Photos", server.base())
}

#[test]
fn a_kept_token_says_whose_it_is_and_a_damaged_one_is_nobodys() {
    let id = "a".repeat(64);
    let kept = bind(Some(&id), " dt_f.0.aaa ");
    assert_eq!(split(&kept), Ok((Some(id.as_str()), "dt_f.0.aaa")));
    assert_eq!(split("dt_f.0.aaa"), Ok((None, "dt_f.0.aaa")));
    assert_eq!(family_of(&kept), Some("f"));
    assert_eq!(family_of("dt_f.0.aaa"), Some("f"));
    let twice = bind(Some(&id), &kept);
    for damaged in [
        "op:",
        "op:x",
        "op:x:dt_f.0.a",
        &format!("op:{id}"),
        &format!("op:{id}:"),
        &twice,
    ] {
        assert!(split(damaged).is_err(), "{damaged}");
    }
}

/// THE rule: the token of a drive is sent to its operator, as that operator gave it, and to nobody else.
#[test]
fn a_drive_token_leaves_for_its_own_operator_and_for_no_other_server() {
    let dir = TempDir::new("operators-token");
    let (nord, sued, live) = (
        party("Nordlicht", "nord.example"),
        party("Südwind", "sued.example"),
        azlin(),
    );
    let (shared, _) = keyring(&dir);
    let entry = signed_up(&nord, &shared);
    assert_eq!(
        entry.operator(),
        Some(nord.card.id()),
        "the entry names the operator, not the address in the answer"
    );

    let live_transport = Shared(live.clone());
    let sued_transport = sued.transport();
    let elsewhere = [
        TokenServer::new(LIVE, &live_transport).unwrap(),
        TokenServer::new(sued.url(), &sued_transport).unwrap(),
    ];
    for server in &elsewhere {
        let outcome = server.refresh(shared.spend("d_1").unwrap(), None);
        let RefreshOutcome::Refused {
            refusal: None,
            error: TokenError::Config(why),
        } = outcome
        else {
            panic!("the token was sent to {}", server.base());
        };
        assert!(why.contains("not sent there"), "{why}");
        // Every other call that carries the token.
        let key = grant_key();
        let sent = shared.with_drive_token("d_1", |token| {
            [
                server.info("d_1", token).map(|_| ()),
                server.add_member("d_1", token, None, &key).map(|_| ()),
                server.remove_member("d_1", token, "m_2", &key).map(|_| ()),
                server.lockdown("d_1", token, &key).map(|_| ()),
                server
                    .restore("d_1", token, "a/", "2026-10-08T09:00:00Z", &key)
                    .map(|_| ()),
                server.restore_status("d_1", token, "r_1").map(|_| ()),
                server.recovery_keys("d_1", token).map(|_| ()),
                server
                    .redeem_voucher("V-1", Some(("d_1", token)), "", &key)
                    .map(|_| ()),
                server.drive_status("d_1", token).map(|_| ()),
                server
                    .create_backup_key("d_1", token, "backups/web1/", 30)
                    .map(|_| ()),
                server.drive_keys("d_1", token).map(|_| ()),
                server.remove_key("d_1", token, "AZK1"),
            ]
        });
        for (at, result) in sent.unwrap().into_iter().enumerate() {
            assert!(
                matches!(result, Err(TokenError::Config(_))),
                "call {at} at {}: {result:?}",
                server.base()
            );
        }
    }
    assert!(
        live.calls().is_empty() && sued.fake.calls().is_empty(),
        "nothing at all reached another server"
    );

    let transport = nord.transport();
    let server = TokenServer::new(nord.url(), &transport).unwrap();
    let kept = server
        .refresh(shared.spend("d_1").unwrap(), None)
        .rotated()
        .unwrap()
        .keep();
    assert_eq!(
        nord.bearers(),
        ["Bearer dt_f.0.aaa"],
        "as the operator gave it, without this device's mark"
    );
    assert_eq!(
        kept.session.operator(),
        Ok(Some(nord.card.id())),
        "the next token is that operator's too"
    );
    // And a token of Azlin's goes to no operator.
    let mark = nord.fake.calls().len();
    assert!(server.info("d_1", "dt_f.0.azlins").is_err());
    assert_eq!(nord.fake.calls().len(), mark);
}

#[test]
fn an_operators_token_server_is_the_address_on_its_card() {
    let nord = party("Nordlicht", "nord.example");
    let transport = nord.transport();
    for url in [
        LIVE,
        "https://token.evil.example",
        "https://token.nord.example.evil.example",
        "https://b1.s3.nord.example",
        "https://token.nord.example:444",
        "http://token.nord.example",
    ] {
        assert!(TokenServer::new(url, &transport).is_err(), "{url}");
    }
    let server = TokenServer::new("https://token.nord.example/", &transport).unwrap();
    assert_eq!(server.reference(), format!("operator:{}", nord.card.id()));
    assert!(
        server.is_the_one_of(&server.reference())
            && !server.is_the_one_of(LIVE)
            && !server.is_the_one_of("")
    );
}

/// A same-user program writes `drives.json`: another operator, none, a plain address. The token in the keyring says whose
/// it is, so the drive opens as what it is or not at all, and nothing is sent.
#[test]
fn a_changed_drives_file_opens_nothing_and_sends_nothing() {
    let dir = TempDir::new("operators-file");
    let (nord, sued, live) = (
        party("Nordlicht", "nord.example"),
        party("Südwind", "sued.example"),
        azlin(),
    );
    let (shared, keyring) = keyring(&dir);
    let entry = signed_up(&nord, &shared);
    let calls = nord.fake.calls().len();
    let open = |entry: &DriveEntry, transports: &TransportFactory| {
        let text = keyring.get(&keyring_key("d_1")).unwrap().unwrap();
        let session = AzlinSession::from_keyring_secret(&text).unwrap();
        let target = opened_at(entry, LIVE, transports)?;
        AzlinAccount::new(
            entry,
            session,
            &target,
            shared.clone(),
            transports.clone(),
            Box::new(|_, _| ()),
        )
    };
    let opened = open(&entry, &nord.transports()).unwrap();
    assert_eq!(opened.token_url(), nord.url());

    let named = |account_url: &str| {
        let mut changed = entry.clone();
        if let DriveLocation::S3 {
            auth: DriveAuth::Azlin {
                account_url: at, ..
            },
            ..
        } = &mut changed.location
        {
            *at = account_url.to_string();
        }
        changed
    };
    let of_sued = format!("operator:{}", sued.card.id());
    for (what, entry, transports) in [
        ("no operator", named(""), azlin_transports(&live)),
        (
            "an address",
            named("https://evil.example"),
            azlin_transports(&live),
        ),
        ("another operator", named(&of_sued), sued.transports()),
        (
            "the right name over another operator's connection",
            entry.clone(),
            sued.transports(),
        ),
        (
            "the right name over Azlin's connection",
            entry.clone(),
            azlin_transports(&live),
        ),
        (
            "another name over the right connection",
            named(&of_sued),
            nord.transports(),
        ),
        (
            "no name over the right connection",
            named(""),
            nord.transports(),
        ),
    ] {
        assert!(open(&entry, &transports).is_err(), "{what}");
    }
    assert!(live.calls().is_empty() && sued.fake.calls().is_empty());
    assert_eq!(nord.fake.calls().len(), calls);
}

/// The way is chosen by the token of one read of the account file, the drive by another. When `current` moved in between,
/// the drive's signed requests are not for the operator of the first.
#[test]
fn an_account_opens_no_drive_over_the_transport_of_another_operator() {
    let dir = TempDir::new("operators-astray");
    let (nord, sued) = (
        party("Nordlicht", "nord.example"),
        party("Südwind", "sued.example"),
    );
    let state = StateDir::open(dir.path()).unwrap();
    Account::sign_up_at_token_server(&state, nord.url(), nord.transports(), "100GB", "Photos")
        .unwrap();
    let before = (nord.fake.calls().len(), sued.fake.calls().len());
    let why = Account::open(&state, sued.url(), sued.transports(), None)
        .err()
        .unwrap()
        .to_string();
    assert!(why.contains("not one of this storage operator"), "{why}");
    assert!(Account::open(&state, nord.url(), nord.transports(), None).is_ok());
    assert_eq!(
        (nord.fake.calls().len(), sued.fake.calls().len()),
        before,
        "opening sends nothing"
    );
}

/// An operator chooses the ids of its drives and the text of its answers, and gets nothing for it: no drive of another
/// server loses its token, no entry of the drives file its place.
#[test]
fn an_operators_answer_takes_the_place_of_no_other_drive() {
    let dir = TempDir::new("operators-ids");
    let nord = party("Nordlicht", "nord.example");
    let transport = nord.transport();
    let server = TokenServer::new(nord.url(), &transport).unwrap();
    let from = |change: &dyn Fn(&mut Value)| {
        let mut answer = answer("nord.example", "d_1", "dt_f.0.aaa");
        change(&mut answer);
        server.bundle_of(&answer)
    };
    assert!(from(&|_| ()).is_ok());
    let id = nord.card.id().to_string();
    let bad: [(&str, Box<dyn Fn(&mut Value)>); 8] = [
        (
            "an entry of another name",
            Box::new(|a| a["drive"]["id"] = json!("nas-1a2b")),
        ),
        (
            "no id of an account drive",
            Box::new(|a| {
                a["drive"]["id"] = json!("k3f9");
                a["drive"]["location"]["auth"]["drive_id"] = json!("k3f9");
            }),
        ),
        (
            "an id with a slash",
            Box::new(|a| {
                a["drive"]["id"] = json!("d_1/device-key");
                a["drive"]["location"]["auth"]["drive_id"] = json!("d_1/device-key");
            }),
        ),
        (
            "a bucket elsewhere",
            Box::new(|a| a["drive"]["location"]["endpoint"] = json!("https://s3.evil.example")),
        ),
        (
            "a bucket of Azlin's",
            Box::new(|a| a["drive"]["location"]["endpoint"] = json!("https://b1.s3.azlin.io")),
        ),
        (
            "a plain key drive",
            Box::new(|a| a["drive"]["location"]["auth"] = json!({"type": "keyring"})),
        ),
        (
            "a token that names an operator",
            Box::new(move |a| a["drive_token"] = json!(format!("op:{id}:dt_x.0.y"))),
        ),
        (
            "an entry that names an operator",
            Box::new(|a| {
                a["drive"]["location"]["auth"]["account_url"] = json!("operator:x");
            }),
        ),
    ];
    for (what, change) in bad {
        assert!(from(&*change).is_err(), "{what}");
    }

    // A drive of Azlin's with the same id is here: its session stays, and the operator's is refused.
    let (shared, keyring) = keyring(&dir);
    let azlins =
        crate::DriveBundle::from_value(&answer("nord.example", "d_1", "dt_a.0.azlins")).unwrap();
    shared.keep_new_drive(&azlins).unwrap();
    let before = keyring.get(&keyring_key("d_1")).unwrap();
    assert!(shared.keep_new_drive(&from(&|_| ()).unwrap()).is_err());
    assert_eq!(keyring.get(&keyring_key("d_1")).unwrap(), before);
    // So does an entry that is no session at all (an S3 drive's keys under that name).
    keyring
        .set(
            &keyring_key("d_1"),
            r#"{"access_key_id": "MINE", "secret_access_key": "x"}"#,
        )
        .unwrap();
    assert!(shared.keep_new_drive(&from(&|_| ()).unwrap()).is_err());
}

#[test]
fn a_join_code_carries_its_operator_and_joins_nowhere_else() {
    let dirs = [
        TempDir::new("operators-join-a"),
        TempDir::new("operators-join-b"),
    ];
    let (nord, sued) = (
        party("Nordlicht", "nord.example"),
        party("Südwind", "sued.example"),
    );
    let first = StateDir::open(dirs[0].path()).unwrap();
    let account =
        Account::sign_up_at_token_server(&first, nord.url(), nord.transports(), "100GB", "Photos")
            .unwrap();
    let code = account.invite(None).unwrap();
    assert_eq!(
        split(&code.drive_token).unwrap(),
        (Some(nord.card.id()), "dt_m.0.joins")
    );
    assert_eq!(
        Account::operator_of(&first, None).unwrap().as_deref(),
        Some(nord.card.id())
    );
    let code = JoinCode::decode(&code.encode()).unwrap();

    let second = StateDir::open(dirs[1].path()).unwrap();
    assert_eq!(
        Account::operator_of(&second, None).unwrap(),
        None,
        "a device without a drive"
    );
    let live = azlin();
    assert!(Account::join(&second, LIVE, azlin_transports(&live), &code).is_err());
    assert!(Account::join(&second, sued.url(), sued.transports(), &code).is_err());
    assert!(
        live.calls().is_empty() && sued.fake.calls().is_empty(),
        "the code's token went to nobody else"
    );
    let joined = Account::join(&second, nord.url(), nord.transports(), &code).unwrap();
    assert_eq!(joined.token_url(), nord.url());
    assert!(nord.bearers().contains(&"Bearer dt_m.0.joins".to_string()));

    // The account opened with another server's way: its next refresh sends nothing.
    let mut astray = Account::open(&second, LIVE, azlin_transports(&live), None).unwrap();
    assert!(astray.refresh().is_err() && astray.info().is_err() && astray.lockdown().is_err());
    assert!(live.calls().is_empty());
    // And a drive of the same id from another operator does not take its place.
    let taken =
        Account::sign_up_at_token_server(&second, sued.url(), sued.transports(), "100GB", "Photos");
    assert!(taken.is_err());
    assert_eq!(
        Account::operator_of(&second, None).unwrap().as_deref(),
        Some(nord.card.id())
    );
}

#[test]
fn a_lockdown_leaves_the_new_token_with_the_operator() {
    let dir = TempDir::new("operators-lockdown");
    let nord = party("Nordlicht", "nord.example");
    let state = StateDir::open(dir.path()).unwrap();
    let mut account =
        Account::sign_up_at_token_server(&state, nord.url(), nord.transports(), "100GB", "Photos")
            .unwrap();
    account.lockdown().unwrap();
    assert_eq!(
        split(&account.drive_token().unwrap()).unwrap(),
        (Some(nord.card.id()), "dt_g.0.new")
    );
}

fn store(dir: &TempDir) -> (OperatorStore, Arc<MemoryKeyring>, std::path::PathBuf) {
    let keyring = Arc::new(MemoryKeyring::new());
    let file = dir.path().join("operators.json");
    (
        OperatorStore::new(keyring.clone(), file.clone()),
        keyring,
        file,
    )
}

#[test]
fn an_operator_is_added_found_replaced_and_removed() {
    let dir = TempDir::new("operators-store");
    let (nord, sued) = (
        party("Nordlicht", "nord.example"),
        party("Südwind", "sued.example"),
    );
    let (store, _, _) = store(&dir);
    assert!(store.list().unwrap().is_empty());
    assert_eq!(store.add(&nord.card).unwrap(), Adding::New);
    assert_eq!(store.add(&nord.card).unwrap(), Adding::Same);
    assert_eq!(store.add(&sued.card).unwrap(), Adding::New);
    assert_eq!(store.get(nord.card.id()).unwrap(), nord.card);
    for words in ["nordlicht", nord.card.id(), &nord.card.fingerprint()] {
        assert_eq!(store.find(words).unwrap(), nord.card, "{words}");
    }
    assert!(store.find("Westwind").is_err() && store.find("").is_err());

    // A move: the operator signs a new card, and the address changes with it.
    let mut moved = body("Nordlicht", "nord.example", 2);
    moved.token_server = "https://api.nord.example".into();
    let moved = read(&nord.keys, &moved);
    assert_eq!(store.add(&moved).unwrap(), Adding::Newer);
    assert_eq!(
        store.get(nord.card.id()).unwrap().token_server(),
        "https://api.nord.example"
    );
    assert!(
        store.add(&nord.card).is_err(),
        "the older card does not come back"
    );
    assert_eq!(store.list().unwrap().len(), 2);

    assert!(store.remove(nord.card.id()).unwrap());
    assert!(!store.remove(nord.card.id()).unwrap());
    assert!(matches!(
        store.get(nord.card.id()),
        Err(OperatorProblem::NotAdded { .. })
    ));
    assert_eq!(store.get(sued.card.id()).unwrap(), sued.card);
}

/// The cards are a plain file. Whatever a program of the user writes there, an operator is used with the card that was
/// confirmed or not at all.
#[test]
fn a_changed_card_file_ends_in_a_question_and_never_at_another_address() {
    let dir = TempDir::new("operators-cards");
    let (nord, evil) = (
        party("Nordlicht", "nord.example"),
        party("Nordlicht", "evil.example"),
    );
    let (store, keyring, file) = store(&dir);
    store.add(&nord.card).unwrap();
    let good = std::fs::read_to_string(&file).unwrap();
    let write = |cards: &[&str]| {
        let text =
            json!({"format": "azcloud.operator-cards", "version": 1, "cards": cards}).to_string();
        std::fs::write(&file, text).unwrap();
    };
    // The operator's own newer card, which nobody confirmed here, counts as little as a stranger's.
    let newer = read(&nord.keys, &body("Nordlicht", "elsewhere.example", 2));
    let damaged = nord.card.text().replace("\"body\"", "\"body \"");
    for cards in [
        vec![],
        vec![evil.card.text()],
        vec![newer.text()],
        vec![damaged.as_str()],
        vec!["x"],
    ] {
        write(&cards);
        assert!(
            matches!(
                store.get(nord.card.id()),
                Err(OperatorProblem::CardMissing { .. })
            ),
            "{} cards",
            cards.len()
        );
        assert!(store.list().unwrap()[0].card.is_none());
    }
    for text in ["", "{", "[]", &"x".repeat(2_000_000)] {
        std::fs::write(&file, text).unwrap();
        assert!(matches!(
            store.get(nord.card.id()),
            Err(OperatorProblem::CardMissing { .. })
        ));
    }
    std::fs::remove_file(&file).unwrap();
    let problem = store.get(nord.card.id()).unwrap_err();
    assert!(
        problem.to_string().contains("Nordlicht")
            && problem.to_string().contains(&nord.card.fingerprint())
    );
    // The strangers are in the file beside the right card: only the right one counts.
    write(&[evil.card.text(), newer.text(), nord.card.text()]);
    assert_eq!(store.get(nord.card.id()).unwrap(), nord.card);
    assert!(store.get(evil.card.id()).is_err());
    // Adding the card again repairs the file.
    std::fs::write(&file, "x").unwrap();
    assert_eq!(store.add(&nord.card).unwrap(), Adding::Same);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), good);
    // Pins that do not read are no empty list: nothing is added over them.
    keyring.set(crate::operators::PINS_KEY, "x").unwrap();
    assert!(store.add(&nord.card).is_err() && store.list().is_err());
    assert!(matches!(
        store.get(nord.card.id()),
        Err(OperatorProblem::Unreadable(_))
    ));
}

#[test]
fn a_full_list_and_a_name_that_is_taken_add_nothing() {
    let dir = TempDir::new("operators-full");
    let (store, _, _) = store(&dir);
    let nord = party("Nordlicht", "nord.example");
    store.add(&nord.card).unwrap();
    assert!(store
        .add(&party("Nord licht", "evil.example").card)
        .is_err());
    for n in 1..MAX_OPERATORS {
        let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap();
        let name = format!(
            "Operator {}",
            char::from(b'a' + u8::try_from(n).unwrap() * 2)
        );
        store
            .add(&read(&keys, &body(&name, "nord.example", 1)))
            .unwrap();
    }
    assert!(store.add(&party("Westwind", "west.example").card).is_err());
    assert_eq!(store.list().unwrap().len(), MAX_OPERATORS);
}

#[test]
fn a_card_is_fetched_from_the_link_and_must_be_that_operators() {
    let nord = party("Nordlicht", "nord.example");
    let link = OperatorLink::read(&nord.card.link()).unwrap();
    let serve = |status: u16, text: String| {
        let fake = Fake::new(move |_, _| Ok(reply(status, &text)));
        let fetched = fetch_card(
            &link,
            &Of(fake.clone(), crate::operators::link_trust(&link).unwrap()),
        );
        (fetched, fake.calls())
    };
    let (fetched, calls) = serve(200, nord.card.text().to_string());
    assert_eq!(fetched.unwrap(), nord.card);
    assert_eq!(calls[0].url, "https://token.nord.example/v1/operator");
    assert!(header(&calls[0], "authorization").is_none());
    assert!(
        serve(
            200,
            party("Nordlicht", "nord.example").card.text().to_string()
        )
        .0
        .is_err(),
        "another key"
    );
    assert!(serve(404, nord.card.text().to_string()).0.is_err());
    assert!(serve(200, "<html>".into()).0.is_err());
}

#[test]
fn the_test_cluster_is_an_operator_of_this_computer() {
    let test = test_cluster("http://127.0.0.1:8081").unwrap();
    assert!(test.is_test() && test.trust().admits("http://127.0.0.1:9001/x").is_ok());
    assert!(
        test_cluster("https://token.nord.example").is_err()
            && test_cluster("http://10.0.0.2:8081").is_err()
    );
}

/// "No such checkout" from the wrong server would take the claim secret of a paid order with it.
#[test]
fn an_order_is_asked_about_where_it_was_made_and_nowhere_else() {
    let dir = TempDir::new("operators-orders");
    let (shared, _) = keyring(&dir);
    let nord = party("Nordlicht", "nord.example");
    let transport = nord.transport();
    let at_nord = TokenServer::new(nord.url(), &transport).unwrap();
    let gone = Fake::new(|_, _| {
        Ok(reply(
            404,
            r#"{"error": "no_such_checkout", "message": "gone"}"#,
        ))
    });
    let live_transport = Shared(gone.clone());
    let at_live = TokenServer::new(LIVE, &live_transport).unwrap();
    let claim = ClaimKey::generate().unwrap();
    let order = PendingCheckout::new("ck_1", &claim, "100GB", &at_nord.reference(), "Photos");
    assert_eq!(order.operator(), Some(nord.card.id()));
    pending::add(&shared, &order).unwrap();

    assert!(matches!(
        pending::poll(&at_live, &shared, &order),
        Polled::Transient(Transient::Unread(_))
    ));
    assert!(matches!(
        pending::abandon(&at_live, &shared, "ck_1"),
        pending::Abandoned::Kept { paid: false, .. }
    ));
    assert!(gone.calls().is_empty());
    assert_eq!(pending::list(&shared).unwrap().len(), 1);

    // An operator that answers with the id of an order made elsewhere does not push it off the list.
    let azlins = PendingCheckout::new("ck_1", &ClaimKey::generate().unwrap(), "100GB", LIVE, "");
    assert!(pending::add(&shared, &azlins).is_err());
    assert_eq!(
        pending::list(&shared).unwrap()[0].claim_secret,
        order.claim_secret
    );
    // The same order at two operators is two orders.
    let here = PendingCheckout::new("ck_2", &ClaimKey::generate().unwrap(), "100GB", LIVE, "");
    assert!(matches!(
        pending::begin(&shared, &here),
        Ok(pending::Begun::Fresh)
    ));
}

// ==== Prices ====

const NOW: i64 = 1_800_000_000;

fn ladder(version: u64, year_cents: i64) -> azlin_contract::PriceLadder {
    serde_json::from_value(json!({
        "version": version, "name": "default", "currency": "EUR", "active_from": 1_700_000_000,
        "tiers": [{"id": "100GB", "quota_bytes": 100_000_000_000_i64,
            "prices": {"EUR": {"month_cents": 199, "year_cents": year_cents}}}],
        "sell_limit_permille": 1000, "growth_alert_permille": 700, "fill_alert_permille": 800,
    }))
    .unwrap()
}

/// `ladder` as the token server hands it out, signed as `azctl prices` signs it: the signature of an operator's document.
fn signed(ladder: &azlin_contract::PriceLadder, seed: u8, key_gen: u32) -> Value {
    signed_for("azlin-operator-document-v1", ladder, seed, key_gen, 2)
}

/// The same with a signature for `domain` that holds the first `records` of its two signatures.
fn signed_for(
    domain: &str,
    ladder: &azlin_contract::PriceLadder,
    seed: u8,
    key_gen: u32,
    records: usize,
) -> Value {
    let keys = price_key(seed).0;
    let mut set = sig::sign(
        &Policy::strongest(),
        &keys,
        domain,
        &ladder.canonical(),
        &mut OsRng,
    )
    .unwrap();
    set.records.truncate(records);
    json!({"key_gen": key_gen, "body": serde_json::to_string(ladder).unwrap(), "sig": STANDARD.encode(set.to_bytes())})
}

fn tiers(year_cents: u64) -> Value {
    json!({
        "tiers": [{"id": "100GB", "quota_bytes": 100_000_000_000_i64, "price_cents_month": 199,
            "price_cents_year": year_cents, "currency": "EUR", "prepay_months": [1, 12]}],
        "ladder": {"version": 3, "currency": "EUR", "active_from": null,
            "signed": signed(&ladder(3, 1990), 9, 4)},
    })
}

#[test]
fn a_price_is_shown_only_when_the_operator_signed_it() {
    let nord = party("Nordlicht", "nord.example");
    let whose = Whose::Operator(nord.card.trust());
    assert_eq!(prices::check(&tiers(1990), &whose, NOW), Ok(()));
    let with = |change: &dyn Fn(&mut Value)| {
        let mut answer = tiers(1990);
        change(&mut answer);
        prices::check(&answer, &whose, NOW)
    };
    let bad: [(&str, Box<dyn Fn(&mut Value)>); 10] = [
        (
            "a changed price",
            Box::new(|a| a["tiers"][0]["price_cents_year"] = json!(1989)),
        ),
        (
            "a changed size",
            Box::new(|a| a["tiers"][0]["quota_bytes"] = json!(1)),
        ),
        (
            "a tier nobody signed",
            Box::new(|a| a["tiers"][0]["id"] = json!("1TB")),
        ),
        (
            "no signature",
            Box::new(|a| {
                a["ladder"].as_object_mut().unwrap().remove("signed");
            }),
        ),
        (
            "no ladder",
            Box::new(|a| {
                a.as_object_mut().unwrap().remove("ladder");
            }),
        ),
        (
            "a changed ladder",
            Box::new(|a| {
                a["ladder"]["signed"]["body"] =
                    json!(serde_json::to_string(&ladder(3, 1)).unwrap());
            }),
        ),
        (
            "another key",
            Box::new(|a| a["ladder"]["signed"] = signed(&ladder(3, 1990), 8, 4)),
        ),
        (
            "an unknown key",
            Box::new(|a| a["ladder"]["signed"] = signed(&ladder(3, 1990), 9, 5)),
        ),
        (
            "another version than it says",
            Box::new(|a| a["ladder"]["version"] = json!(4)),
        ),
        (
            "a coming price nobody signed",
            Box::new(|a| {
                a["scheduled_changes"] = json!([{"id": 1, "from_version": 3, "to_version": 4,
                "announced_at": "2026-10-01T00:00:00Z", "effective_at": "2026-12-01T00:00:00Z",
                "prices": {"100GB": {"EUR": {"month_cents": 299, "year_cents": 2990}}}}]);
            }),
        ),
    ];
    for (what, change) in bad {
        assert!(with(&*change).is_err(), "{what}");
    }
    assert!(
        prices::check(&tiers(1990), &whose, 1_600_000_000).is_err(),
        "before its start"
    );
    // A server that sells nothing shows no price: there is nothing to sign.
    assert_eq!(prices::check(&json!({"tiers": []}), &whose, NOW), Ok(()));
    // The keys of the build are read or refused, never passed over.
    assert!(prices::keys_of(&[(1, "x")]).is_err());
    let (keys, public) = price_key(1);
    assert_eq!(
        prices::keys_of(&[(1, &public)]).unwrap(),
        [PriceKey {
            generation: 1,
            key: keys.verify_keys()
        }]
    );
}

/// A price list is signed twice, Ed25519 and ML-DSA-87. Whoever can forge one of the two (a quantum computer the first) shows no
/// price with it, and neither does a signature that the operator made for something else, such as its map.
#[test]
fn a_price_list_with_one_signature_of_two_shows_no_price() {
    let nord = party("Nordlicht", "nord.example");
    let whose = Whose::Operator(nord.card.trust());
    let shown = |signed: Value| {
        let mut answer = tiers(1990);
        answer["ladder"]["signed"] = signed;
        prices::check(&answer, &whose, NOW).is_ok()
    };
    let (list, document) = (ladder(3, 1990), "azlin-operator-document-v1");
    assert!(shown(signed_for(document, &list, 9, 4, 2)));
    assert!(
        !shown(signed_for(document, &list, 9, 4, 1)),
        "Ed25519 alone"
    );
    assert!(
        !shown(signed_for(document, &list, 9, 4, 0)),
        "no signature in the set"
    );
    assert!(
        !shown(signed_for("azlin-map-v1", &list, 9, 4, 2)),
        "signed for a map"
    );
    // The other half alone: ML-DSA-87 without Ed25519.
    let keys = price_key(9).0;
    let mut set = sig::sign(
        &Policy::strongest(),
        &keys,
        document,
        &list.canonical(),
        &mut OsRng,
    )
    .unwrap();
    set.records.remove(0);
    let mut half = signed(&list, 9, 4);
    half["sig"] = json!(STANDARD.encode(set.to_bytes()));
    assert!(!shown(half), "ML-DSA-87 alone");
}

#[test]
fn a_coming_price_is_shown_with_the_ladder_it_moves_to() {
    let nord = party("Nordlicht", "nord.example");
    let whose = Whose::Operator(nord.card.trust());
    let mut answer = tiers(1990);
    answer["scheduled_changes"] = json!([{"id": 1, "from_version": 3, "to_version": 4,
        "announced_at": "2026-10-01T00:00:00Z", "effective_at": "2026-12-01T00:00:00Z",
        "prices": {"100GB": {"EUR": {"month_cents": 199, "year_cents": 2190}}}}]);
    answer["signed_changes"] = json!([signed(&ladder(4, 2190), 9, 4)]);
    assert_eq!(prices::check(&answer, &whose, NOW), Ok(()));
    answer["signed_changes"] = json!([signed(&ladder(4, 2190), 8, 4)]);
    assert!(prices::check(&answer, &whose, NOW).is_err());
}

/// The check is in the one place every tier list is read, so no screen can forget it.
#[test]
fn the_token_client_hands_out_no_unsigned_price_of_an_operator() {
    let nord = party("Nordlicht", "nord.example");
    for (year, shown) in [(1990, true), (1980, false)] {
        let fake = Fake::new(move |_, _| Ok(reply(200, &tiers(year).to_string())));
        let transport = Of(fake, nord.card.trust().clone());
        let server = TokenServer::new(nord.url(), &transport).unwrap();
        assert_eq!(server.tiers().is_ok(), shown);
        assert_eq!(server.tiers_in("DE").is_ok(), shown);
        assert_eq!(server.tier_news().is_ok(), shown);
    }
    // The test cluster signs nothing and sells nothing for money.
    let test = test_cluster("http://127.0.0.1:8081").unwrap();
    let mut plain = tiers(1);
    plain.as_object_mut().unwrap().remove("ladder");
    let transport = Of(
        Fake::new(move |_, _| Ok(reply(200, &plain.to_string()))),
        test.trust().clone(),
    );
    assert!(TokenServer::new(test.token_server(), &transport)
        .unwrap()
        .tiers()
        .is_ok());
}

/// The button that pays shows an amount of the payment options, which carry no signature of their own: each is held to
/// the signed ladder.
#[test]
fn payment_options_with_another_price_than_the_signed_one_are_not_shown() {
    let nord = party("Nordlicht", "nord.example");
    let whose = Whose::Operator(nord.card.trust());
    let list = tiers(1990);
    let ladder = prices::ladder_of(&list, &whose, NOW)
        .unwrap()
        .expect("something is on sale");
    let tier = list["tiers"][0]["id"].as_str().unwrap().to_string();
    let currency = list["tiers"][0]["currency"].as_str().unwrap().to_string();
    let year = ladder.charge(&tier, 12, &currency).expect("a year is sold");
    assert_eq!(year, 1990);
    let options = |price: Value, method: Value| json!({"price": price, "offers": [{"provider": "stripe", "methods": [method]}]});
    let cents = |amount: u64| json!({"amount_cents": amount, "currency": currency});
    let shown = |options: &Value| prices::check_options(options, &ladder, &tier, 12).is_ok();
    assert!(shown(&options(cents(year), cents(year))));
    assert!(
        shown(&options(cents(year), json!({"method": "card"}))),
        "a method without its own price takes the offer's"
    );
    assert!(
        shown(&json!({"offers": []})),
        "nothing is offered, so nothing is paid"
    );
    for (what, bad) in [
        ("a dearer method", options(cents(year), cents(year + 1))),
        ("a dearer offer", options(cents(year + 1), cents(year))),
        (
            "no price at all",
            options(json!({}), json!({"method": "card"})),
        ),
        (
            "another currency",
            options(
                cents(year),
                json!({"amount_cents": year, "currency": "XAF"}),
            ),
        ),
        (
            "half a price",
            options(cents(year), json!({"amount_cents": year})),
        ),
    ] {
        assert!(!shown(&bad), "{what}");
    }
    assert!(prices::check_options(
        &options(cents(year), cents(year)),
        &ladder,
        "no such size",
        12
    )
    .is_err());
}

/// Azlin's own prices are checked as soon as a build has a price key, and never before.
#[test]
fn azlins_prices_are_checked_once_the_build_has_a_key() {
    let key = price_key(7).1;
    assert!(Whose::azlin_with(&[], false).unwrap().is_none());
    assert!(Whose::azlin_with(&[(1, key.as_str())], false)
        .unwrap()
        .is_some());
    assert!(
        Whose::azlin_with(&[(1, key.as_str())], true)
            .unwrap()
            .is_none(),
        "a test build signs with its own"
    );
    let half = STANDARD.encode([7u8; 32]);
    for broken in ["no key", half.as_str()] {
        assert!(
            Whose::azlin_with(&[(1, broken)], false).is_err(),
            "nothing is shown on a broken anchor"
        );
    }
}
