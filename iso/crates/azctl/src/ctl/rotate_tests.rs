//! A new map key signs again what the operator has signed, and nothing that somebody else signed with the old one.

use azlin_keycert::{Role, SignerId, SignerRevocation};
use azlin_proto::args;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::prices::PriceAnchor;
use azlin_proto::placement::rows::price_row;
use azlin_proto::placement::sign::MapKey;
use azlin_proto::prices::{self, Book, Ladder, SignedRow};
use azlin_proto::server_word::HeldMap;
use azlin_proto::units::UnixSecs;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::Value;

use azinit::util::now;

use super::config::secret_name;
use super::control::Ctl;
use super::keychain;
use super::map::held::tests::while_they_report;
use super::map::{self, Draft, NotSignedHere};
use super::map_tests::with_a_published_epoch;
use super::operator_card::{self, CardDoc, Words};
use super::out::{self, Action};
use super::prices::insert_signed;
use super::seen::Seen;
use super::signed_lists::ListKind;

const DAY: i64 = 86_400;

/// The rotation while server 7 says that it holds no map yet.
async fn rotate(ctl: &Ctl, answer: NotSignedHere<'_>, dry_run: bool) -> anyhow::Result<Action> {
    rotate_while(ctl, HeldMap::None, answer, dry_run).await
}

/// The rotation while server 7 says that it holds `held`.
async fn rotate_while(
    ctl: &Ctl,
    held: HeldMap,
    answer: NotSignedHere<'_>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let root = fixture::root();
    let rotation = map::rotate(
        ctl,
        "trial",
        map::Root::Open(&root),
        map::OldKey::SignsOneMoreDay,
        answer,
        true,
        dry_run,
    );
    while_they_report(ctl, &[7], held, rotation).await
}

fn price_list(version: u64) -> Ladder {
    let mut list = prices::seed("decided").expect("the seed");
    list.version = version;
    list.active_from = Some(0);
    list
}

/// Server `id` joins on top of `map`, and `key` signs it: published past azctl, as a thief of the key does it.
async fn thief_adds_server(ctl: &Ctl, key: &MapKey, map: &ClusterMap, id: u32) -> ClusterMap {
    let mut next = map.successor(now());
    let dc = next.servers[0].dc;
    map::put_server(&mut next, fixture::server(id, dc)).expect("a server joins");
    map::publish(ctl, &key.sign(&next).unwrap()).await.unwrap();
    next
}

async fn price_rows(ctl: &Ctl) -> Vec<SignedRow> {
    let sql = "select * from price_ladders order by version";
    let rows = ctl.client.query(sql, vec![]).await.unwrap();
    rows.iter().map(price_row).collect()
}

/// The newest epoch and the generation that signed it.
async fn newest(ctl: &Ctl) -> (u64, u32) {
    let (row, _) = map::published(ctl, "trial", "eu1")
        .await
        .unwrap()
        .expect("a map");
    (row.epoch, row.key_gen)
}

/// Map key 1, which another computer made. Its row is in the database, and this computer does not have it.
async fn made_elsewhere(ctl: &Ctl) -> MapKey {
    let key = fixture::map_key(1);
    let row = fixture::vouched(&key, now());
    ctl.client
        .execute(
            "insert into map_keys (gen, cluster, uses, lowest, pubkey, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?, ?, 0)",
            args![
                row.gen,
                row.cluster.as_str(),
                row.uses.as_str(),
                row.lowest,
                row.pubkey.as_str(),
                row.vouch.as_str(),
                row.activated_at
            ],
        )
        .await
        .unwrap();
    key
}

fn makes_no_new_key(a: &Action) -> bool {
    a.warnings.iter().any(|w| w.contains("makes no new key"))
}

/// The lowest generation of a map key whose prices count for whoever has the card.
fn lowest_for_prices(card: &CardDoc) -> u32 {
    let card: Value = serde_json::from_str(&card.text).unwrap();
    let body = STANDARD.decode(card["body"].as_str().unwrap()).unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    let anchor = PriceAnchor::parse(body["prices"].as_str().expect("who signs")).unwrap();
    assert_eq!(anchor.issuer, fixture::issuer());
    anchor.lowest
}

/// The hostile act: the map key was stolen, and the thief publishes a map in which his server 9 joins. The operator replaces the key.
/// The rotation names server 9 and changes nothing before the operator has answered. His answer is for what he has read: when the
/// thief adds server 10 in between, he is asked again. If he leaves the map out, the new key signs none of it.
#[test]
fn a_map_by_the_stolen_key_is_shown_before_the_new_key_signs_it() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let old = map::map_key("trial").unwrap();
        assert_eq!(newest(&ctl).await, (first.epoch, 0));
        let his = thief_adds_server(&ctl, &old, &first, 9).await;
        let key_gen = || map::own_card("trial").map(|card| card.gen);

        let e = rotate(&ctl, NotSignedHere::Ask, false)
            .await
            .expect_err("nobody has read it");
        assert_eq!(out::kind_of(&e), out::REFUSED);
        assert!(format!("{e:#}").contains("server s9 joins"), "{e:#}");
        assert_eq!((key_gen(), newest(&ctl).await), (Some(0), (his.epoch, 0)));
        let trust = map::own_trust(&ctl, "trial").await.unwrap();
        assert_eq!(trust.newest(), Some(0), "no new key was made");

        let plan = rotate(&ctl, NotSignedHere::Ask, true).await.unwrap();
        assert!(plan.text().contains("server s9 joins"), "{}", plan.text());
        let read = plan.details["plan_hash"].as_str().unwrap();
        let his = thief_adds_server(&ctl, &old, &his, 10).await;
        let e = rotate(&ctl, NotSignedHere::Read(read), false)
            .await
            .expect_err("server s10 came later");
        assert!(
            format!("{e:#}").contains("changed after it was previewed"),
            "{e:#}"
        );
        assert_eq!((key_gen(), newest(&ctl).await), (Some(0), (his.epoch, 0)));

        let done = rotate(&ctl, NotSignedHere::LeaveOut, false).await.unwrap();
        assert_eq!(done.result["epochs"], serde_json::json!({}));
        assert!(
            done.warnings.iter().any(|w| w.contains("ends in a day")),
            "{:?}",
            done.warnings
        );
        assert_eq!((key_gen(), newest(&ctl).await), (Some(1), (his.epoch, 0)));
    });
}

/// The operator reads the plan and says that the map is right: another operator has published it from his computer. Then the new key
/// signs it, and nobody is asked about it a second time.
#[test]
fn a_map_from_another_computer_is_signed_again_once_the_operator_has_read_it() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map::map_key("trial").unwrap();
        let second = thief_adds_server(&ctl, &key, &first, 9).await;
        let plan = rotate(&ctl, NotSignedHere::Ask, true).await.unwrap();
        let read = plan.details["plan_hash"].as_str().unwrap();
        let done = rotate(&ctl, NotSignedHere::Read(read), false)
            .await
            .unwrap();
        assert_eq!(done.result["epochs"]["eu1"], second.epoch + 1);
        assert_eq!(newest(&ctl).await, (second.epoch + 1, 1));

        let done = rotate(&ctl, NotSignedHere::Ask, false)
            .await
            .expect("it is known now");
        assert_eq!(done.result["gen"], 2);
        assert_eq!(newest(&ctl).await, (second.epoch + 2, 2));
    });
}

/// `map apply` signs the published map as well, together with the draft on top of it. So the plan and the window show what that map
/// changes, and a run with `--yes` and without the hash of a plan is refused.
#[test]
fn a_draft_on_a_map_from_elsewhere_shows_what_that_map_changes() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let edit = |map: &ClusterMap| {
            let mut draft = Draft::on(map, now());
            draft.map.operator = "Nord".into();
            map::save_draft("trial", &draft).unwrap();
        };
        let apply = |dry_run: bool| map::apply(&ctl, "trial", "eu1", 1, true, dry_run, false, None);
        edit(&first);
        let own = apply(true).await.expect("the map below it is from here");
        assert!(
            !own.text().contains("not signed on this computer"),
            "{}",
            own.text()
        );

        let key = map::map_key("trial").unwrap();
        let his = thief_adds_server(&ctl, &key, &first, 9).await;
        edit(&his);
        let shown = apply(true).await.expect("a plan");
        assert!(shown.text().contains("server s9 joins"), "{}", shown.text());
        let e = apply(false).await.expect_err("nobody has read it");
        assert!(format!("{e:#}").contains("server s9 joins"), "{e:#}");
        assert_eq!(newest(&ctl).await, (his.epoch, 0), "nothing was published");

        let window = super::mapedit::preview_of(&ctl, "trial", 1).await.unwrap();
        let unread = window.unread.expect("the window shows it");
        let epochs = (unread.epoch, unread.after_epoch);
        assert_eq!(epochs, (his.epoch, Some(first.epoch)));
    });
}

/// The control database was set back to map 1, and server 7 holds map 2, which this computer never saw. The new key is made at once, since the
/// old one may be stolen. RED when it signs map 1 again as a second map 2.
#[test]
fn a_new_map_key_signs_no_map_that_is_older_than_the_one_of_a_server() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let theirs = map::map_key("trial").unwrap().sign(&first.successor(now()));
        let theirs = HeldMap::Map(theirs.unwrap().mark().unwrap());
        let done = rotate_while(&ctl, theirs, NotSignedHere::Ask, false).await;
        let done = done.expect("the key is made");
        assert_eq!(done.result["gen"], 1);
        let said = |what: &str| done.warnings.iter().any(|w| w.contains(what));
        assert!(
            said("server 7") && said("not signed again"),
            "{:?}",
            done.warnings
        );
        assert_eq!(newest(&ctl).await, (first.epoch, 0));
        // the servers have what the database has: the next run signs it, with the same key
        rotate(&ctl, NotSignedHere::Ask, false)
            .await
            .expect("signed");
        assert_eq!(newest(&ctl).await, (first.epoch + 1, 1));
    });
}

/// A day after a new map key began, the old one signs nothing any more. The price lists have the new signature by then, so new drives
/// are sold and old ones are renewed, and the operator's card names the new key alone. A price list that the thief of the old key put
/// there is named, is not signed again, and ends.
#[test]
fn a_new_map_key_signs_the_price_lists_again_and_not_the_one_of_the_thief() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let old = map::map_key("trial").unwrap();
        for version in [1, 2] {
            let row = prices::sign_ladder(&old, &price_list(version), now()).unwrap();
            insert_signed(&ctl, ListKind::Ladder, &row).await.unwrap();
        }
        let his = prices::sign_ladder(&old, &price_list(3), now()).unwrap();
        ctl.client
            .execute(
                "insert into price_ladders(version, body, hash, key_gen, sig, created_at) values(3, ?, ?, 0, ?, 0)",
                args![his.body, his.hash, his.sig],
            )
            .await
            .unwrap();
        let words = Words {
            name: "Nordlicht Storage".into(),
            token_server: "https://token.nordlicht.example".into(),
            hosts: vec![".s3.nordlicht.example".into()],
            contact: String::new(),
        };
        let (card, _) = operator_card::publish(&ctl, "trial", &words).await.unwrap();
        assert_eq!(lowest_for_prices(&card), 0);

        let e = rotate(&ctl, NotSignedHere::Ask, false)
            .await
            .expect_err("list 3 is not from here");
        let said = format!("{e:#}");
        assert!(
            said.contains("price list 3") && !said.contains("price list 2"),
            "{said}"
        );
        let done = rotate(&ctl, NotSignedHere::LeaveOut, false).await.unwrap();
        assert_eq!(done.result["lists"].as_array().map(Vec::len), Some(2));

        let rows = price_rows(&ctl).await;
        let trust = map::own_trust(&ctl, "trial").await.unwrap();
        let sold = |at: i64| {
            let (book, _) = Book::from_rows(&trust, &rows, &[], at);
            book.ladders.iter().map(|l| l.version).collect::<Vec<_>>()
        };
        assert_eq!(sold(now() + 2 * DAY), [1, 2]);

        let renewed = operator_card::stored(&ctl, "trial")
            .await
            .unwrap()
            .expect("a card");
        assert!(renewed.serial > card.serial);
        assert_eq!(lowest_for_prices(&renewed), 1);
    });
}

/// A rotation is cut off after the new key was made and before everything has its signature. The next run finishes it with that key, also
/// when somebody has put the old signatures back meanwhile. The run after that makes a new key again.
#[test]
fn a_rotation_that_was_cut_off_goes_on_with_the_key_it_has_made() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let old = map::map_key("trial").unwrap();
        let row = prices::sign_ladder(&old, &price_list(1), now()).unwrap();
        insert_signed(&ctl, ListKind::Ladder, &row).await.unwrap();
        rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();

        // as if the run had ended between the map and the list
        ctl.seen
            .change(|seen| seen.rotation_begins(1))
            .await
            .unwrap();
        ctl.client
            .execute(
                "update price_ladders set key_gen = 0, sig = ? where version = 1",
                args![row.sig],
            )
            .await
            .unwrap();
        let done = rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        assert_eq!(done.result["gen"], 1, "no further key");
        assert!(makes_no_new_key(&done), "{:?}", done.warnings);
        assert_eq!(price_rows(&ctl).await[0].key_gen, Some(1));
        assert_eq!(
            newest(&ctl).await,
            (first.epoch + 1, 1),
            "the map had its signature"
        );

        let done = rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        assert_eq!(done.result["gen"], 2);
        assert!(!makes_no_new_key(&done), "{:?}", done.warnings);
    });
}

/// Map key 1 was made on another computer and is published. Then it was stolen, and somebody wants to replace it here, where key 0 still
/// signs. azctl asks for key 1, he copies it from the other computer and runs the command again. That run signs with the stolen key 1.
/// The plan and the result say that it makes no new key, and the run after it makes key 2.
#[test]
fn a_key_copied_from_another_computer_is_not_shown_as_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let elsewhere = made_elsewhere(&ctl).await;
        let copied = secret_name("trial", "map-key-g1");
        keychain::put(&copied, "map key 1", &elsewhere.entry()).unwrap();

        let plan = rotate(&ctl, NotSignedHere::Ask, true).await.unwrap();
        assert!(makes_no_new_key(&plan), "{}", plan.text());
        let done = rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        assert_eq!(done.result["gen"], 1);
        assert_eq!(done.result["new_key"], false);
        assert!(makes_no_new_key(&done), "{:?}", done.warnings);
        assert_eq!(map::own_card("trial"), Some(elsewhere.card()));

        let done = rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        assert_eq!(done.result["gen"], 2);
        assert_eq!(done.result["new_key"], true);
        assert!(!makes_no_new_key(&done), "{:?}", done.warnings);
    });
}

/// Map key 1 was made on another computer. A rotation here ends without a key, because this keychain does not hold key 1. Later key 1 is
/// copied here, and then it is stolen: the next rotation has to make key 2. It must not take the run that failed for one that was cut off
/// after it had made key 1, and leave the stolen key in its place.
#[test]
fn a_rotation_that_found_no_key_is_not_taken_for_one_that_was_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let elsewhere = made_elsewhere(&ctl).await;
        let e = rotate(&ctl, NotSignedHere::Ask, false)
            .await
            .expect_err("key 1 is not here");
        assert!(format!("{e:#}").contains("does not hold its key"), "{e:#}");
        assert_eq!(ctl.seen.read(Seen::rotation).unwrap(), None);

        let own = secret_name("trial", "map-key");
        keychain::put(&own, "the map key", &elsewhere.entry()).unwrap();
        let done = rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        assert_eq!(done.result["gen"], 2);
        assert_eq!(newest(&ctl).await, (first.epoch + 1, 2));
    });
}

/// The map key was stolen. The run that replaces it is cut off right after the new key is published: the old one signs nothing any more,
/// and the newest map still has its signature. azctl reads that map all the same, since this computer has seen it before, and the next
/// run signs it with the new key.
#[test]
fn a_stolen_key_ends_at_once_and_a_run_that_was_cut_off_is_finished() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let root = fixture::root();
        assert_eq!(newest(&ctl).await, (first.epoch, 0));
        let ends = map::OldKey::EndsNow;
        map::key_rotate_with(&ctl, "trial", map::Root::Open(&root), ends)
            .await
            .unwrap();
        let trust = map::own_trust(&ctl, "trial").await.unwrap();
        assert!(!trust.accepts(0, now()) && trust.accepts(1, now()));

        assert_eq!(newest(&ctl).await, (first.epoch, 0));
        rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        assert_eq!(newest(&ctl).await, (first.epoch + 1, 1));
    });
}

/// The operator has ended a stolen payments key, and later replaces the map key. RED when the rotation leaves the word about it under the old
/// map key: a day later the stolen payments key is good again. Or when nobody is told which words were signed again.
#[test]
fn a_key_that_was_ended_stays_so_after_a_rotation() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let old = map::map_key("trial").unwrap();
        let stolen = fixture::payments_key(0).key.signer_id();
        let id = SignerId::from_bytes(*stolen.bytes());
        let since = UnixSecs::new(5);
        let word = SignerRevocation::issue(Role::Payments, id, since, &old).unwrap();
        let sql = "insert into key_ends (key, text, made_at) values (?, ?, 0)";
        let row = args![stolen.to_string(), word.to_text()];
        ctl.client.execute(sql, row).await.unwrap();

        let done = rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        let named = done
            .warnings
            .iter()
            .any(|w| w.contains(&stolen.to_string()));
        assert!(named, "{:?}", done.warnings);

        let new = map::map_key("trial").unwrap();
        assert_ne!(new.gen, old.gen);
        let rows = ctl.client.query("select text from key_ends", vec![]);
        let rows = rows.await.unwrap();
        let texts: Vec<String> = rows.iter().map(|row| row.str("text")).collect();
        let [text] = texts.as_slice() else {
            panic!("one word about one key: {texts:?}");
        };
        let word = SignerRevocation::parse(text).unwrap();
        assert_eq!(word.voucher, new.public().map_key_id());
        assert_eq!((word.key, word.from), (id, since));
    });
}

/// A map key signs for one cluster. The first map of another one, or a second key for it, is refused before anything is asked or changed.
#[test]
fn a_second_cluster_gets_an_environment_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let root = fixture::root();
        let draft = map::draft(&ctl, "trial", "us1").await.map(|_| ());
        let key = map::key_init_for(&ctl, "trial", "us1", map::Root::Open(&root))
            .await
            .map(|_| ());
        for refused in [draft, key] {
            let why = format!("{:#}", refused.expect_err("another cluster"));
            assert!(why.contains("signs for the cluster eu1"), "{why}");
        }
        assert_eq!(map::key_rows(&ctl).await.unwrap().len(), 1);
    });
}
