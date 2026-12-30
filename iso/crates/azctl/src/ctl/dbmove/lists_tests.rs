//! A server's token opens what the server needs, and its list is the operator's.

use std::pin::Pin;

use azlin_proto::control::Node;
use azlin_proto::dbs::{Place, Target};
use azlin_proto::master::MasterKey;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{Rule, Server};
use azlin_proto::placement::names::BoxId;
use azlin_proto::placement::sign::key_trust;

use super::super::super::turso::tests::{platform, Turso};
use super::super::super::turso::Platform;
use super::super::super::words::tests::{key_of, says as reports, with_two_servers, write};
use super::*;

const T0: i64 = 1_760_000_000;
const CTL: &str = "azlin-trial";

/// The databases of the environment `trial` at the stand-in of Turso.
struct Trial<'a> {
    turso: &'a Turso,
    platform: Platform,
}

fn name_of(db: Db) -> String {
    match db {
        Db::Ctl => CTL.to_string(),
        db => format!("{CTL}-{}", db.name()),
    }
}

fn url_of(db: Db) -> String {
    format!("libsql://{}.turso.test", name_of(db))
}

/// Makes tokens of ctl, whatever it is asked for.
struct OfCtl<'a>(&'a Trial<'a>);

impl Tokens for OfCtl<'_> {
    async fn mint(&self, _: Db, may: May) -> Result<Zeroizing<String>, String> {
        self.0.mint(Db::Ctl, may).await
    }
}

/// Databases that take every token.
#[derive(Clone)]
struct EveryTokenOpens;

impl HttpPost for EveryTokenOpens {
    fn post_json<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
        _: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let one = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;
        Box::pin(async move { Ok((200, one.as_bytes().to_vec())) })
    }
}

impl Tokens for Trial<'_> {
    async fn mint(&self, of: Db, may: May) -> Result<Zeroizing<String>, String> {
        let days = azlin_proto::units::Days::new(1);
        let name = name_of(of);
        let made = self.platform.mint(self.turso, &name, days, may).await;
        made.map(Zeroizing::new)
    }
}

/// `of` have an address of their own.
fn moved(of: &[Db]) -> Moved {
    let place = |db: &Db| (*db, Place::new(&url_of(*db), "mine".to_string().into()));
    Moved::new(of.iter().map(place).collect())
}

fn trust() -> MapTrust {
    let row = fixture::vouched(&fixture::map_key(0), T0);
    key_trust(Some(&fixture::issuer()), &[], &[row])
}

/// The plan's table (who may do what in which database) is what the tokens are made after.
#[test]
fn a_token_may_do_no_more_than_the_databases_at_its_address_need() {
    let rights = |of: &[Db]| -> Vec<(Db, May)> {
        let all = addresses(&url_of(Db::Ctl), &moved(of));
        all.iter().map(|a| (a.of, a.may())).collect()
    };
    assert_eq!(rights(&[]), [(Db::Ctl, May::AsServer)]);
    assert_eq!(
        rights(&[Db::Rel, Db::Fleet]),
        [
            (Db::Ctl, May::AsServer),
            (Db::Rel, May::Read),
            (Db::Fleet, May::Write)
        ]
    );
    // with everything that a server writes gone, its token of ctl only reads
    let last = rights(&[Db::Fleet, Db::Tele, Db::Bulk]);
    assert_eq!(last.first(), Some(&(Db::Ctl, May::Read)));
    // the databases of the customers are in no server's list
    assert!(of_a_server().all(|db| db != Database::Accounts && db != Database::Biz));
}

/// RED when a token of a server opens another database than its own: it is found before the list is signed.
#[tokio::test]
async fn a_servers_token_opens_its_own_database_and_no_other() {
    let turso = Turso::new(false);
    for db in [Db::Ctl, Db::Rel, Db::Accounts] {
        let made = platform().create_database(&turso, &name_of(db)).await;
        made.expect("a database");
    }
    let tokens = Trial {
        turso: &turso,
        platform: platform(),
    };
    let at = addresses(&url_of(Db::Ctl), &moved(&[Db::Rel]));
    let one = mint(&tokens, &at, 1, "n1").await.expect("tokens");
    let targets = |of: &[(Db, Db)]| -> Vec<Target> {
        let target = |(db, at): &(Db, Db)| Target {
            db: *db,
            url: url_of(*at),
        };
        of.iter().map(target).collect()
    };
    let right = targets(&[
        (Db::Ctl, Db::Ctl),
        (Db::Rel, Db::Rel),
        (Db::Accounts, Db::Accounts),
    ]);
    prove(&turso, &right, std::slice::from_ref(&one))
        .await
        .expect("each opens its own");

    // the provider made a token of ctl where one of rel was wanted
    let mixed = mint(&OfCtl(&tokens), &at, 2, "n2").await.expect("tokens");
    let e = prove(&turso, &right, &[mixed]).await.expect_err("of ctl");
    let e = e.to_string();
    assert!(e.contains("server n2 rel does not open its own"), "{e}");
    // the provider lets a token of one database into every other
    let e = prove(&EveryTokenOpens, &right, std::slice::from_ref(&one)).await;
    let e = e.expect_err("opens too much").to_string();
    assert!(e.contains("server n1 ctl opened rel"), "{e}");

    // ended in the meantime, for example by a second run
    platform().invalidate(&turso, CTL).await.expect("ended");
    let e = prove(&turso, &right, &[one]).await.expect_err("ended");
    let e = e.to_string();
    assert!(e.contains("not handed out") && e.contains("n1"), "{e}");
    assert!(!e.contains("tok:") && !e.contains("server:"), "{e}");
}

fn map_with(servers: &[ServerId]) -> ClusterMap {
    let mut map = fixture::first(fixture::CLUSTER, Rule::ONE_SERVER, T0);
    for id in servers {
        let key = key_of(u64::from(*id)).strong_public();
        let seal = azlin_proto::keys::strong_public_of(&key).expect("a strong key");
        map.servers.push(Server {
            seal: BoxId::of(&seal),
            ..fixture::server(*id, 1)
        });
    }
    map
}

/// The rows of the servers 1 and 2 name their strong keys.
async fn strong_rows(ctl: &Ctl) {
    let master = MasterKey::new(0, [3; 32]);
    let nodes = ctl.nodes(None).await.expect("the servers");
    for node in nodes {
        let node: Node = (*node).clone();
        let id = u64::try_from(node.id).expect("a number");
        write(ctl, &format!("delete from nodes where id = {id}")).await;
        let strong = Node {
            box_pubkey: key_of(id).strong_public(),
            ..node
        };
        let row = azlin_proto::rowsig::node_insert(&master, &strong, 20);
        ctl.client.transaction(&[row]).await.expect("the row");
    }
}

fn tokens_for(server: ServerId, token: &str) -> ServerTokens {
    let tokens = addresses(&url_of(Db::Ctl), &Moved::default())
        .into_iter()
        .map(|at| (at, Zeroizing::new(token.to_string())))
        .collect();
    ServerTokens {
        server,
        name: format!("n{server}"),
        tokens,
    }
}

/// The new list has a number above everything that the server has seen, and its tokens open with the key of that server alone.
#[test]
fn a_new_list_is_newer_than_every_other_and_sealed_to_its_server() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        strong_rows(&ctl).await;
        // server 1 has seen list 6, which the database lost
        reports(&ctl, 1, |facts| {
            facts.databases = HeldList::Refused {
                uses: 4,
                offered: 6,
                databases: vec!["rel".to_string()],
            };
        })
        .await;
        let (map, key) = (map_with(&[1, 2]), fixture::map_key(0));
        let tokens = [tokens_for(1, "for one"), tokens_for(2, "for two")];
        let new = sign(&ctl, &map, &trust(), &key, &tokens).await;
        let new = new.expect("two lists");
        let numbers: Vec<u64> = new.iter().map(|list| list.number).collect();
        assert_eq!(numbers, [7, 1]);
        hand_out(&ctl, &new).await.expect("handed out");

        let there = newest(&ctl, &trust(), &[1, 2], |_| true)
            .await
            .expect("a read");
        let opened = |list: ServerId, by: u64| {
            let me = key_of(by).box_key();
            there[&list].open(list, |bound, envelope| me.open_strong(bound, envelope))
        };
        let own = opened(2, 2).expect("its own list");
        let OpenPlace::Remote { at, .. } = &own[&Database::Fleet] else {
            panic!("an address")
        };
        assert_eq!(at.auth, OpenAuth::Bearer(Zeroizing::new("for two".into())));
        assert!(
            opened(2, 1).is_err(),
            "server 1 reads the token of server 2"
        );

        let again = sign(&ctl, &map, &trust(), &key, &tokens).await;
        let again = again.expect("two more");
        assert_eq!((again[0].number, again[1].number), (8, 2));
    });
}

/// A thief writes into the table, and later he has the map key too. The next map key signs what leads to the operator's databases, and
/// nothing that leads to the thief's.
#[test]
fn a_new_map_key_signs_no_list_that_leads_to_somebody_elses_database() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        let key = fixture::map_key(0);
        let own = addresses(&url_of(Db::Ctl), &Moved::default());
        let ours = fixture::databases_at(1, 3, &key, |_| url_of(Db::Ctl));
        let his = fixture::databases_at(2, 4, &key, |_| "libsql://his.test".to_string());
        // under a key that no root vouches for, and above the good one
        let other = fixture::map_key_of(&fixture::root_of(9), 0, 9);
        let forged = fixture::databases_at(1, 9, &other, |_| "libsql://his.test".to_string());
        let rows = [(1, 3, &ours), (1, 9, &forged), (2, 4, &his)];
        let rows: Vec<Stmt> = rows
            .into_iter()
            .map(|(server, number, list)| put(server, number, list).expect("a row"))
            .collect();
        ctl.client.transaction(&rows).await.expect("the rows");

        let next = fixture::map_key(1);
        let both = key_trust(
            Some(&fixture::issuer()),
            &[],
            &[fixture::vouched(&key, T0), fixture::vouched(&next, T0 + 1)],
        );
        let again = sign_lists_again(&ctl, &both, &next, &own, &[1, 2]).await;
        let again = again.expect("signed again");
        assert_eq!(again.lists, 1);
        assert!(again.left[0].contains("list 4 of server 2"), "{again:?}");
        let there = newest(&ctl, &both, &[1, 2], |_| true)
            .await
            .expect("a read");
        let one = there[&1].signed();
        assert_eq!((there[&1].number(), one.key_gen), (3, 1));
        assert_eq!(one.body, ours.body, "no server has to try anything");
        assert_eq!(there[&2].signed().key_gen, 0);

        let twice = sign_lists_again(&ctl, &both, &next, &own, &[1, 2]).await;
        assert_eq!(twice.expect("a second run").lists, 0);

        // whoever stole key 0 writes a list above ours. When key 2 comes, it is passed over, and ours goes on
        let above = fixture::databases_at(1, 90, &key, |_| url_of(Db::Ctl));
        let above = put(1, 90, &above).expect("a row");
        ctl.client.transaction(&[above]).await.expect("the row");
        let third = fixture::map_key(2);
        let rows = [&key, &next, &third].map(|key| fixture::vouched(key, T0 + i64::from(key.gen)));
        let all = key_trust(Some(&fixture::issuer()), &[], &rows);
        let again = sign_lists_again(&ctl, &all, &third, &own, &[1]).await;
        assert_eq!(again.expect("signed again").lists, 1);
        let there = newest(&ctl, &all, &[1], |gen| gen == 2).await;
        assert_eq!(there.expect("a read")[&1].number(), 3);
    });
}

/// A server that somebody took over can only shut itself out: it names the highest number there is.
#[test]
fn no_list_follows_the_highest_number() {
    let uses = |number| HeldList::Uses { number };
    assert_eq!(next_number(None, None), Some(1));
    assert_eq!(next_number(None, Some(&uses(4))), Some(5));
    assert_eq!(next_number(None, Some(&uses(u64::MAX))), None);
    let most = u64::try_from(i64::MAX).expect("a number");
    assert_eq!(next_number(None, Some(&uses(most))), None);
    assert_eq!(next_number(None, Some(&uses(most - 1))), Some(most));
}
