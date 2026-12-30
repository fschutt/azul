use azul_crypto::kem::{kem_keygen_from_seed, KemSecret};
use azul_crypto::registry::SUITE_STRONG_1024;

use super::*;
use crate::fixture::{even, grid, issuer, issuer_for, map_key, map_key_for, root, vouched};
use crate::keys::{key_trust, KeyRow, Use, Uses, KEY_OVERLAP_SECS};
use crate::map::{Rule, ServerState};
use crate::names::BoxId;

const T0: i64 = 1_790_000_000;
/// The server whose list it is, and another one.
const ME: ServerId = 1;
const OTHER: ServerId = 2;

/// The sealing key of server `id`, made up for the tests.
fn box_key(id: ServerId) -> (KemPublic, KemSecret) {
    let seed = [u8::try_from(id).expect("a small number"); 32];
    kem_keygen_from_seed(SUITE_STRONG_1024, &seed).expect("suite 3 is built in")
}

/// Three servers, and the map names the sealing key of each.
fn map() -> ClusterMap {
    let mut map = grid(1, 3, 2, Rule::THREE_SERVERS, even);
    for server in &mut map.servers {
        server.seal = BoxId::of(&box_key(server.id).0);
    }
    map
}

fn seal_for(id: ServerId) -> ServerSeal {
    ServerSeal::in_map(&map(), id, box_key(id).0).expect("the key of the map")
}

fn token(text: &str) -> OpenAuth {
    OpenAuth::Bearer(Zeroizing::new(text.to_string()))
}

fn at(url: &str, auth: OpenAuth) -> OpenAddress {
    OpenAddress {
        url: url.to_string(),
        roots: Roots::Turso,
        auth,
    }
}

fn remote(name: &str) -> OpenPlace {
    OpenPlace::Remote {
        kind: RemoteKind::Libsql,
        at: at(
            &format!("libsql://{name}.example.net"),
            token(&format!("token of {name}")),
        ),
        older: Vec::new(),
    }
}

/// The five databases that a server opens.
fn places() -> BTreeMap<Database, OpenPlace> {
    [
        Database::Ctl,
        Database::Rel,
        Database::Fleet,
        Database::Tele,
        Database::Bulk,
    ]
    .into_iter()
    .map(|db| (db, remote(db.name())))
    .collect()
}

fn made_by(
    key: &MapKey,
    id: ServerId,
    number: u64,
    databases: &BTreeMap<Database, OpenPlace>,
) -> SignedDatabases {
    let draft = Draft {
        number,
        made: T0,
        databases,
    };
    SignedDatabases::make(&draft, &seal_for(id), key).expect("a list")
}

fn trust(rows: &[KeyRow]) -> MapTrust {
    key_trust(Some(&issuer()), &[], rows)
}

/// The trust of a server that knows map key 1.
fn first_key() -> MapTrust {
    trust(&[vouched(&map_key(1), T0)])
}

fn checked(signed: &SignedDatabases) -> DatabaseList {
    signed.check(&first_key(), T0).expect("the operator's list")
}

/// What server `id` reads in `list`.
fn opened_by(
    id: ServerId,
    list: &DatabaseList,
) -> Result<BTreeMap<Database, OpenPlace>, NotOpened> {
    let (_, secret) = box_key(id);
    list.open(id, |context, envelope| {
        seal::open(&Policy::strongest(), &secret, context, envelope)
    })
}

/// The text of a list, written by hand once and never made from the code: what a server of today reads must read tomorrow as well, and
/// what AzCtl writes has these fields in this order.
const FIXED: &str = concat!(
    r#"{"cluster":"eu1","server":1,"number":4,"made":1790000000,"databases":{"#,
    r#""bulk":{"type":"libsql","url":"libsql://bulk.example.net","access":"write","auth":{"bearer":"c2VhbGVk"},"roots":"turso"},"#,
    r#""ctl":{"type":"turso","url":"libsql://ctl.example.net","access":"read","auth":{"bearer":"c2VhbGVk"},"roots":"system"},"#,
    r#""fleet":{"type":"sqld","url":"https://db.example.org:8443","access":"write","auth":{"basic":{"user":"eu1","password":"c2VhbGVk"}},"#,
    r#""roots":{"pinned_hash":"ab"},"fallback":[{"url":"libsql://fleet.example.net","auth":{"bearer":"c2VhbGVk"},"roots":"turso"}]},"#,
    r#""rel":{"type":"node-local","url":"file:/var/lib/azlin/rel.db","access":"read"},"#,
    r#""tele":{"type":"libsql","url":"libsql://tele.example.net","access":"write","auth":{"bearer":"c2VhbGVk"},"roots":"turso"}}}"#
);

#[test]
fn a_list_has_these_bytes() {
    let body: Body = serde_json::from_str(FIXED).expect("the fixed text reads");
    assert_eq!((body.server, body.number, body.made), (ME, 4, T0));
    assert_eq!(serde_json::to_string(&body).expect("writes"), FIXED);

    let signed = SignedDatabases::over(FIXED.to_string(), &map_key(1)).expect("signs");
    let list = checked(&signed);
    let fleet: Vec<_> = list
        .addresses()
        .filter(|(db, _)| *db == Database::Fleet)
        .collect();
    assert_eq!(fleet, [(Database::Fleet, "https://db.example.org:8443")]);

    let slot = Slot {
        cluster: &list.cluster,
        server: list.server,
        number: list.number,
        db: Database::Ctl,
    };
    assert_eq!(
        slot.context("libsql://ctl.example.net"),
        b"azlin-endpoints-token-v1\neu1\n1\n4\nctl\nlibsql://ctl.example.net"
    );
}

/// The whole way: AzCtl seals the tokens and signs, another server hands the list on, and the one it is for reads its tokens. The old
/// address of `fleet` has a token of its own, for the new one does not open the old database.
#[test]
fn a_server_reads_its_tokens_and_the_others_only_hand_them_on() {
    let mut databases = places();
    databases.insert(
        Database::Fleet,
        OpenPlace::Remote {
            kind: RemoteKind::Sqld,
            at: at(
                "https://db.example.org:8443",
                OpenAuth::Basic {
                    user: "eu1".to_string(),
                    password: Zeroizing::new("the new password".to_string()),
                },
            ),
            older: vec![at("libsql://fleet.example.net", token("the old token"))],
        },
    );
    databases.insert(
        Database::Rel,
        OpenPlace::OnServer {
            file: "file:/var/lib/azlin/rel.db".to_string(),
        },
    );
    let list = checked(&made_by(&map_key(1), ME, 4, &databases));
    assert_eq!(opened_by(ME, &list), Ok(databases));
    assert_eq!(
        opened_by(OTHER, &list),
        Err(NotOpened::OtherServer { server: ME })
    );
    assert!(!list.signed().body.contains("the old token"));
}

/// Whoever stole a map key signs what he likes, and still has no token. He takes the sealed one of `ctl` and writes it into a
/// list with his own address, into the next list, into another database, or into the list of a server that he runs.
#[test]
fn a_sealed_token_opens_in_no_other_list_and_for_no_other_address() {
    let key = map_key(1);
    let honest = made_by(&key, ME, 4, &places());
    let forged = |from: &str, to: &str| {
        assert_eq!(honest.body.matches(from).count(), 1, "{from}");
        let signed = SignedDatabases::over(honest.body.replace(from, to), &key).expect("signs");
        checked(&signed)
    };
    let to_him = forged("libsql://ctl.example.net", "libsql://ctl.example.com");
    assert_eq!(opened_by(ME, &to_him), Err(NotOpened::Sealed { db: "ctl" }));
    let next = forged("\"number\":4", "\"number\":5");
    assert!(matches!(
        opened_by(ME, &next),
        Err(NotOpened::Sealed { .. })
    ));
    let his_server = forged("\"server\":1", "\"server\":2");
    assert!(matches!(
        opened_by(OTHER, &his_server),
        Err(NotOpened::Sealed { .. })
    ));
    // the token of `fleet` writes: in the place of the one of `ctl` it opens for nobody
    let list = checked(&honest);
    let mut swapped = list.clone();
    let fleet = swapped.databases[&Database::Fleet].clone();
    swapped.databases.get_mut(&Database::Ctl).expect("ctl").auth = fleet.auth;
    assert_eq!(
        opened_by(ME, &swapped),
        Err(NotOpened::Sealed { db: "ctl" })
    );
    assert_eq!(opened_by(ME, &list), Ok(places()));
}

/// The row of a server in the control database holds its sealing key, and so does the signed map. Somebody who can write the database
/// puts his own key into the row: AzCtl seals nothing.
#[test]
fn nothing_is_sealed_to_a_key_that_the_map_does_not_name() {
    let (his, _) = box_key(9);
    assert_eq!(
        ServerSeal::in_map(&map(), ME, his).err(),
        Some(NoTokens::NoSeal {
            server: ME,
            why: NoSeal::OtherKey
        })
    );
    let mut without = map();
    for server in &mut without.servers {
        if server.id == ME {
            server.state = ServerState::Removed;
        }
    }
    assert_eq!(
        ServerSeal::in_map(&without, ME, box_key(ME).0).err(),
        Some(NoTokens::NoSeal {
            server: ME,
            why: NoSeal::Removed
        })
    );
    assert_eq!(
        ServerSeal::in_map(&map(), 77, box_key(ME).0).err(),
        Some(NoTokens::NotInMap { server: 77 })
    );
}

#[test]
fn a_list_counts_only_when_a_map_key_signed_it_that_may() {
    let key = map_key(1);
    let list = made_by(&key, ME, 4, &places());
    let prices_only = root()
        .vouch(&key, Uses::of(&[Use::Map, Use::Prices]), 0, T0)
        .expect("a vouch");
    assert_eq!(
        list.check(&trust(&[prices_only]), T0).err(),
        Some(NotTaken::NotItsUse { gen: 1 })
    );
    assert_eq!(
        list.check(&trust(&[]), T0).err(),
        Some(NotTaken::UnknownKey { gen: 1 })
    );
    let changed = SignedDatabases {
        body: list.body.replace("ctl.example.net", "ctl.example.com"),
        ..list.clone()
    };
    assert_eq!(
        changed.check(&first_key(), T0).err(),
        Some(NotTaken::BadSignature { gen: 1 })
    );
    // the signature under a price list is another one
    let prices = SignedDatabases {
        sig: key.sign_prices(list.body.as_bytes()).expect("signs"),
        ..list
    };
    assert_eq!(
        prices.check(&first_key(), T0).err(),
        Some(NotTaken::BadSignature { gen: 1 })
    );
    // the map key says one cluster, the text another
    let theirs = SignedDatabases::over(
        FIXED.replace("\"eu1\",\"server\"", "\"us1\",\"server\""),
        &key,
    )
    .expect("signs");
    assert_eq!(
        theirs.check(&first_key(), T0).err(),
        Some(NotTaken::OtherCluster {
            cluster: ClusterName::parse("us1").expect("a name")
        })
    );
}

/// Map key 1 is replaced. A day later nobody can send a server anywhere with it, and a server that starts again still finds its
/// databases with the list on its own disk.
#[test]
fn a_replaced_key_sends_nobody_anywhere_and_a_server_still_starts() {
    let (first, second) = (map_key(1), map_key(2));
    let begins = T0 + 1_000;
    let both = trust(&[vouched(&first, T0), vouched(&second, begins)]);
    let list = made_by(&first, ME, 4, &places());
    let later = begins + KEY_OVERLAP_SECS;
    assert!(list.check(&both, later - 1).is_ok());
    assert_eq!(
        list.check(&both, later).err(),
        Some(NotTaken::Replaced { gen: 1 })
    );
    let kept = list.check_kept(&both).expect("its own list");
    assert_eq!(opened_by(ME, &kept), Ok(places()));

    // AzCtl signs the same list with the new key, and no server has to try an address
    let again = kept.sign_again(&second).expect("signs");
    let again = again.check(&both, later).expect("by the new key");
    assert_eq!(again.beside(&kept), Beside::SignedAgain);
    assert_eq!(kept.beside(&again), Beside::Same);
    assert_eq!(opened_by(ME, &again), Ok(places()));
}

#[test]
fn the_higher_number_counts_and_two_texts_with_one_number_are_a_fault() {
    let key = map_key(1);
    let number = |n: u64| checked(&made_by(&key, ME, n, &places()));
    let four = number(4);
    assert_eq!(number(5).beside(&four), Beside::Newer);
    assert_eq!(number(3).beside(&four), Beside::Older);
    assert_eq!(four.beside(&four), Beside::Same);
    // each seal has a random part, so a second list with number 4 is another text
    assert_eq!(number(4).beside(&four), Beside::TwoOfOneNumber);
    let other = checked(&made_by(&key, OTHER, 5, &places()));
    assert_eq!(other.beside(&four), Beside::OtherServer);
}

/// AzCtl signs no list that the server would refuse: the server would work with the old one and the operator would wait.
#[test]
fn a_list_that_a_server_would_refuse_is_not_signed() {
    let make = |number: u64, databases: &BTreeMap<Database, OpenPlace>, key: &MapKey| {
        let draft = Draft {
            number,
            made: T0,
            databases,
        };
        SignedDatabases::make(&draft, &seal_for(ME), key).err()
    };
    let key = map_key(1);
    let mut without = places();
    without.remove(&Database::Tele);
    assert_eq!(
        make(4, &without, &key),
        Some(NotMade::Databases(DescriptorError::MissingDatabase("tele")))
    );
    let mut more = places();
    more.insert(Database::Accounts, remote("accounts"));
    assert_eq!(
        make(4, &more, &key),
        Some(NotMade::Databases(DescriptorError::NotForHolder(
            "accounts"
        )))
    );
    let mut broken = places();
    broken.insert(Database::Ctl, remote("a\nb"));
    assert_eq!(make(4, &broken, &key), Some(NotMade::BadUrl));
    let mut blank = places();
    blank.insert(
        Database::Ctl,
        OpenPlace::Remote {
            kind: RemoteKind::Turso,
            at: at("libsql://ctl.example.net", token("")),
            older: Vec::new(),
        },
    );
    assert_eq!(make(4, &blank, &key), Some(NotMade::NoToken));
    assert_eq!(make(0, &places(), &key), Some(NotMade::NoNumber));
    let theirs = map_key_for(issuer_for(&root(), "us1"), 1, 1);
    assert!(matches!(
        make(4, &places(), &theirs),
        Some(NotMade::OtherCluster { .. })
    ));
}

#[test]
fn a_token_is_never_printed() {
    let shown = format!("{:?}", places());
    assert!(!shown.contains("token of"), "{shown}");
    let basic = OpenAuth::Basic {
        user: "eu1".to_string(),
        password: Zeroizing::new("secret".to_string()),
    };
    assert_eq!(format!("{basic:?}"), "Basic(eu1, ..)");
}
