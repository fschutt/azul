use azul_storage::testing::TempDir;

use super::*;
use crate::{
    control::database_came,
    fixtures::{container_with, keyset, small_site, Keyset, HOST, PROGRAM, SITE},
    limits::Limits,
    plan::{Mode, Plan, Rollout},
    push::{accept, Accepted, Put},
    server::Shared,
};

const NOW: u64 = 1_800_000_000;
/// An app that keeps its database in a file, as the templates of WordPress and Laravel do.
const ON_A_FILE: &str = "[[run.mount]]\nguest = \"/data/db\"\npersist = \"db\"\nquota_mb = 16\nexclusive = true\n";
const NO_FILE: &str = "[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 16\n";

struct Bench {
    dir: TempDir,
    proxy: Store,
    site: Store,
    keys: Keyset,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-app-database");
    let proxy = Store::new(dir.path().join("root"));
    crate::commands::make_keys(&proxy, crate::commands::Keys::Missing, &mut Vec::new()).unwrap();
    std::fs::write(proxy.root().join("azrun.sock"), b"").unwrap();
    let site = proxy.ensure_site(HOST).unwrap();
    Bench { dir, proxy, site, keys: keyset() }
}

impl Bench {
    fn put(&self, version: u64, more: &str, put: Put) -> Accepted {
        let run = format!("\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\n{more}", "f2".repeat(32));
        let text = crate::fixtures::authored(&run).replace("kind = \"static\"", "kind = \"wasix\"");
        let (bytes, _) = container_with(&self.keys, &text, SITE, version, &small_site());
        let file = self.dir.path().join(format!("{version}.sdt"));
        std::fs::write(&file, bytes).unwrap();
        accept(&self.site, &Limits::default(), NOW, &file, put).unwrap()
    }

    fn root_of(&self, version: u64) -> [u8; 32] {
        let name = self.site.versions().into_iter().find(|name| name.starts_with(&format!("{version:020}-"))).unwrap();
        azlin_sdt::text::unhex(name.split_once('-').unwrap().1).unwrap()
    }

    /// Everybody is to get `version`.
    fn plan(&self, version: u64) {
        let new = self.root_of(version);
        Plan::update(&self.site, |plan| {
            plan.rollout = Some(Rollout { new, old: None, percent: 100, issued: NOW });
            Ok(())
        })
        .unwrap();
    }

    fn give_an_address(&self) {
        crate::relay::store::save_config(&self.site.relay_dir(), &crate::fixtures::database_of_an_app()).unwrap();
    }

    fn is_live(&self) -> bool {
        self.site.current().unwrap().is_some()
    }
}

#[test]
fn a_new_site_on_a_file_stays_a_preview_until_it_has_an_address() {
    let bench = bench();
    let Accepted::Staged { holds: holds @ Holds::NoAddress { .. }, .. } = bench.put(1, ON_A_FILE, Put::AsSet) else { panic!("it is live") };
    let why = holds.to_string();
    assert!(why.contains("no database address") && why.contains(&format!("relay bind --site {HOST}")), "{why}");
    let status = crate::status::Status::load(&bench.site).unwrap().unwrap();
    assert!(status.note.contains("no database address"), "{}", status.note);
    // A rollout names it, whatever way the word came.
    assert_eq!(Plan::load(&bench.site).unwrap().mode, Mode::Staged);
    bench.plan(1);
    let shared = Shared::new(None);
    let held = crate::rollout::take(&bench.site, &Limits::default(), &shared).unwrap();
    assert!(held.contains("no database address") && !bench.is_live() && shared.get().is_none(), "{held}");
    bench.give_an_address();
    let after = crate::rollout::take(&bench.site, &Limits::default(), &shared);
    assert!(after.is_none() && bench.is_live() && shared.get().is_some(), "{after:?}");
    assert_eq!(status_line(&bench.site), None);
}

#[test]
fn a_version_that_waited_for_its_address_goes_live_by_itself_when_the_owner_did_not_stage_it() {
    let kept = |put: Put| {
        let bench = bench();
        assert!(matches!(bench.put(3, ON_A_FILE, put), Accepted::Staged { .. }));
        assert_eq!(database_came(&bench.site).unwrap(), None, "it still waits");
        bench
    };
    let bench = kept(Put::AsSet);
    bench.give_an_address();
    assert_eq!(database_came(&bench.site).unwrap(), Some(3));
    assert!(bench.is_live() && bench.site.floor().unwrap() == 3 && Plan::load(&bench.site).unwrap().mode == Mode::Auto);
    assert_eq!(database_came(&bench.site).unwrap(), None, "once");
    // An admin asked for approvals after it came.
    let bench = kept(Put::AsSet);
    bench.give_an_address();
    let publisher = crate::status::load_publisher(&bench.site).unwrap().unwrap();
    let _ = crate::approval::ask_again(&bench.proxy, HOST, &publisher).unwrap();
    assert!(database_came(&bench.site).unwrap().is_none() && !bench.is_live());
    // A newer one that needs no database came, and the first does not come back.
    let bench = kept(Put::AsSet);
    assert!(matches!(bench.put(4, NO_FILE, Put::AsSet), Accepted::Live { version: 4, .. }));
    bench.give_an_address();
    assert!(database_came(&bench.site).unwrap().is_none() && bench.site.current().unwrap().unwrap().ends_with(crate::store::version_name(4, &bench.root_of(4))));
    // The owner staged it, or his rollout says what everybody gets.
    let bench = kept(Put::Staged);
    bench.give_an_address();
    assert!(database_came(&bench.site).unwrap().is_none() && !bench.is_live());
    let bench = kept(Put::AsSet);
    bench.plan(3);
    bench.give_an_address();
    assert!(database_came(&bench.site).unwrap().is_none() && !bench.is_live());
}

#[test]
fn a_site_that_lives_on_a_file_goes_on_and_its_status_says_so() {
    let bench = bench();
    // Another server of the network has it live, and this one joins.
    assert!(matches!(bench.put(1, ON_A_FILE, Put::Known), Accepted::Live { version: 1, .. }));
    assert!(status_line(&bench.site).unwrap().contains("for trying out"));
    assert!(matches!(bench.put(2, ON_A_FILE, Put::AsSet), Accepted::Live { version: 2, .. }));
    bench.give_an_address();
    assert_eq!(status_line(&bench.site), None);
}

#[test]
fn a_site_that_lived_without_a_file_does_not_start_with_one() {
    let bench = bench();
    assert!(matches!(bench.put(1, NO_FILE, Put::AsSet), Accepted::Live { version: 1, .. }));
    assert!(matches!(bench.put(2, ON_A_FILE, Put::AsSet), Accepted::Staged { version: 2, holds: Holds::NoAddress { .. }, .. }));
    assert!(bench.site.current().unwrap().unwrap().ends_with(format!("{:020}-{}", 1, azlin_sdt::text::hex(&bench.root_of(1)))));
}

/// A share shows two versions, and a server that joined late may have had neither.
#[test]
fn a_share_waits_while_the_version_for_the_rest_would_begin_with_a_file() {
    let share = |bench: &Bench| {
        let (old, new) = (bench.root_of(1), bench.root_of(2));
        Plan::update(&bench.site, |plan| {
            plan.mode = Mode::Staged;
            plan.rollout = Some(Rollout { new, old: Some(old), percent: 5, issued: NOW });
            Ok(())
        })
        .unwrap();
    };
    let joined = bench();
    Plan::update(&joined.site, |plan| {
        plan.mode = Mode::Staged;
        Ok(())
    })
    .unwrap();
    joined.put(1, ON_A_FILE, Put::AsSet);
    joined.put(2, NO_FILE, Put::AsSet);
    share(&joined);
    let shared = Shared::new(None);
    let held = crate::rollout::take(&joined.site, &Limits::default(), &shared).unwrap();
    assert!(held.contains("version 1 is not live") && held.contains("no database address") && !joined.is_live() && shared.get().is_none(), "{held}");
    // The list of the sites names the address before a proxy has looked at it.
    assert!(crate::service_state::Services::load(&joined.site, NOW).relay.is_none());
    joined.give_an_address();
    assert!(crate::service_state::Services::load(&joined.site, NOW).relay.is_some());
    assert_eq!(crate::rollout::take(&joined.site, &Limits::default(), &shared), None);
    assert!(joined.is_live() && shared.picture().split.is_some());
    // One that lives on the file already goes on.
    let lives = bench();
    lives.put(1, ON_A_FILE, Put::Known);
    Plan::update(&lives.site, |plan| {
        plan.mode = Mode::Staged;
        Ok(())
    })
    .unwrap();
    lives.put(2, NO_FILE, Put::AsSet);
    share(&lives);
    let shared = Shared::new(None);
    assert_eq!(crate::rollout::take(&lives.site, &Limits::default(), &shared), None);
    assert_eq!(shared.get().unwrap().version, 1);
}

/// The owner dropped the folder by mistake, and the data is still here.
#[test]
fn a_site_goes_back_to_the_file_that_it_left_here_until_it_had_an_address() {
    for had_an_address in [false, true] {
        let bench = bench();
        bench.put(1, ON_A_FILE, Put::Known);
        if had_an_address {
            bench.give_an_address();
        }
        assert!(matches!(bench.put(2, NO_FILE, Put::AsSet), Accepted::Live { version: 2, .. }));
        if had_an_address {
            std::fs::remove_file(bench.site.relay_dir().join("config.toml")).unwrap();
        }
        let (old, new) = (bench.root_of(1), bench.root_of(2));
        Plan::update(&bench.site, |plan| {
            plan.mode = Mode::Staged;
            plan.rollout = Some(Rollout { new, old: Some(old), percent: 0, issued: NOW });
            Ok(())
        })
        .unwrap();
        let shared = Shared::new(None);
        let note = crate::rollout::take(&bench.site, &Limits::default(), &shared);
        if had_an_address {
            assert!(note.unwrap().contains("no database address") && shared.get().is_none(), "what is in the file is old");
        } else {
            assert_eq!(note, None);
            assert_eq!(shared.get().unwrap().version, 1);
        }
    }
}

/// The other server of the network lives on a file too, or it has an address that this one was not given.
#[test]
fn what_the_owner_released_goes_live_when_the_network_keeps_it_in_a_file() {
    for database in [Database::OnAFile, Database::NotOnAFile] {
        let bench = bench();
        bench.put(1, ON_A_FILE, Put::AsSet);
        let release = released::Release { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: HOST.to_string(), new: bench.root_of(1), old: None, percent: 100, database, issued: NOW };
        std::fs::create_dir_all(released::dir(&bench.proxy)).unwrap();
        std::fs::write(released::dir(&bench.proxy).join(format!("{HOST}.txt")), format!("{}sig 00\n", release.body())).unwrap();
        assert!(released::held(&bench.proxy, HOST).is_some());
        bench.plan(1);
        let note = crate::rollout::take(&bench.site, &Limits::default(), &Shared::new(None));
        match database {
            Database::OnAFile => assert!(note.is_none() && bench.is_live(), "{note:?}"),
            Database::NotOnAFile => assert!(note.unwrap().contains("no database address") && !bench.is_live(), "it would begin with an empty file"),
        }
    }
}

#[test]
fn the_release_goes_to_who_took_the_rollout_and_to_who_may_follow_it() {
    let refusal = crate::records::Refusal::new(NEEDS_ONE, Holds::NoAddress { host: HOST.to_string() }.to_string());
    let needs = Rolled::of(false, &format!("two: refused: {refusal}"));
    assert_eq!(needs, Rolled::NeedsAddress);
    let on_a_file = Rolled::of(true, &format!("one: applied rollout seq 3: site {HOST}: everyone gets the new version (100%) {}", super::ON_A_FILE));
    let elsewhere = Rolled::of(true, "one: applied rollout seq 3");
    // The same from the rows of a command; the word is cut off from a sentence that is too long.
    let row = |why: crate::outcome::Cause, text: &str| Rolled::of_row(&Answer::Refused(crate::outcome::Reason::new(why, text)));
    assert_eq!((row(Cause::NeedsDatabase, ""), row(Cause::Unlisted("refused".to_string()), &refusal.text), row(Cause::Busy, "")), (needs, needs, Rolled::NotDone));
    assert_eq!(Rolled::of_row(&Answer::Done(vec![format!("applied rollout seq 3 {}", super::ON_A_FILE)])), on_a_file);
    let gets = |answers: &[(&str, Rolled)]| release_for(&answers.iter().map(|(name, answer)| ((*name).to_string(), *answer)).collect::<Vec<_>>());
    assert_eq!(gets(&[("one", on_a_file), ("two", needs)]), (Database::OnAFile, vec!["one".to_string(), "two".to_string()]));
    assert_eq!(gets(&[("one", on_a_file), ("two", needs), ("three", Rolled::of(false, "not reached"))]), (Database::NotOnAFile, vec!["one".to_string()]), "three may have the address");
    assert_eq!(gets(&[("one", on_a_file), ("two", needs), ("three", elsewhere)]), (Database::NotOnAFile, vec!["one".to_string(), "three".to_string()]), "the address of three is where the database is");
    assert_eq!(gets(&[("one", elsewhere), ("two", needs)]), (Database::NotOnAFile, vec!["one".to_string()]));
    assert_eq!(gets(&[("one", needs), ("two", needs)]), (Database::NotOnAFile, Vec::new()), "a new site waits for its address everywhere");
}

#[test]
fn a_server_says_where_the_app_keeps_its_database() {
    let bench = bench();
    bench.put(1, ON_A_FILE, Put::Known);
    let dir = bench.site.version_dir(&bench.root_of(1)).unwrap();
    assert_eq!(database_of(&bench.site, &dir), Database::OnAFile);
    bench.give_an_address();
    assert_eq!(database_of(&bench.site, &dir), Database::NotOnAFile);
}

#[test]
fn the_templates_that_start_on_a_file_are_known_and_a_program_without_a_database_is_not() {
    let of = |name: &str| {
        let template = azlin_sdt::templates::find(name).unwrap();
        let (_, text) = azlin_sdt::templates::render(template, "shop", None).into_iter().find(|(path, _)| path == azlin_sdt::sitefile::FILE).unwrap();
        is_in_a_file(&azlin_sdt::sitefile::parse(&text, PROGRAM).unwrap().meta)
    };
    assert_eq!(["wordpress", "laravel", "php", "static"].map(of), [true, true, false, false]);
}

#[test]
fn what_a_site_does_with_its_database_is_said_by_its_file() {
    let of = |text: &str| Need::of(&azlin_sdt::sitefile::parse(text, PROGRAM).unwrap().meta);
    let template = |name: &str| {
        let (_, text) = azlin_sdt::templates::render(azlin_sdt::templates::find(name).unwrap(), "shop", None).into_iter().find(|(path, _)| path == azlin_sdt::sitefile::FILE).unwrap();
        text
    };
    let with = |text: &str, relay: &str| text.trim_end().strip_suffix('}').map(|text| format!("{},\n  \"relay\": {relay}\n}}", text.trim_end())).unwrap();
    assert_eq!(["wordpress", "laravel", "php", "static"].map(|name| of(&template(name))), [Need::Writes, Need::Writes, Need::NotSaid, Need::Nothing]);
    let (page, app) = (template("az-app"), template("php"));
    assert_eq!((of(&with(&page, r#"{ "allow_write": false }"#)), of(&with(&page, "{}"))), (Need::Reads, Need::Writes));
    // the relay speaks for the pages in the browser: it does not say that the app only reads
    assert_eq!(of(&with(&app, r#"{ "allow_write": false }"#)), Need::NotSaid);
    for need in [Need::Nothing, Need::Reads, Need::NotSaid, Need::Writes] {
        assert_eq!(Need::of_word(Some(need.word())), need);
    }
    assert_eq!((Need::of_word(None), Need::of_word(Some("else"))), (Need::NotSaid, Need::NotSaid));
}

#[test]
fn a_function_of_the_site_s_own_program_counts_when_it_gets_a_way_to_a_database() {
    let of = |relay: &str, functions: &[(&str, &str)]| {
        let row = |(name, more): &(&str, &str)| format!(r#"{{ "name": "{name}", "code": "files/server/shop.wasm::run", "who": ["anon"]{more} }}"#);
        let rows: Vec<String> = functions.iter().map(row).collect();
        let text = format!(r#"{{ "format": 3, "site": {{ "name": "Shop", "hosts": ["shop.example.test"], "kind": "app" }}, "client": {{ "app": {{ "shell": "/index.html", "state": {{ "persist": "none" }} }} }}, "server_functions": [{}]{relay} }}"#, rows.join(", "));
        Need::of(&azlin_sdt::sitefile::parse(&text, PROGRAM).unwrap().meta)
    };
    let (without, with) = (("price", r#", "env": { "TAX": "19" }"#), ("order", r#", "env": { "DATABASE_URL": "" }"#));
    let reads = r#", "relay": { "allow_write": false }"#;
    assert_eq!((of("", &[without]), of(reads, &[without])), (Need::Nothing, Need::Reads));
    assert_eq!((of("", &[with]), of(reads, &[with]), of("", &[without, with])), (Need::NotSaid, Need::NotSaid, Need::NotSaid));
    // Nobody knows what answers at a host that a function may connect to.
    assert_eq!(of("", &[("pay", r#", "reach": ["https://api.pay.test"]"#)]), Need::NotSaid);
}

#[test]
fn a_new_site_says_it_while_it_is_a_preview_and_the_version_that_writes_counts() {
    let bench = bench();
    assert_eq!(Need::of_site(&bench.site, NOW), Need::NotSaid, "there is no version yet");
    bench.put(1, NO_FILE, Put::AsSet);
    assert_eq!(Need::of_site(&bench.site, NOW), Need::NotSaid);
    // it waits for the address of a database, and that is the moment somebody asks
    bench.put(2, ON_A_FILE, Put::AsSet);
    assert_eq!(Need::of_site(&bench.site, NOW), Need::Writes);
    bench.put(3, NO_FILE, Put::AsSet);
    // the newest one does not say it, and the one that is rolled out writes
    bench.plan(2);
    assert_eq!(Need::of_site(&bench.site, NOW), Need::Writes);
    let list = crate::sitelist::collect(&bench.proxy, NOW, Some(HOST)).unwrap();
    assert_eq!(list[0].to_json()["services"]["database"], list[0].services.database.word());
    assert_eq!(list[0].to_json()["services"]["databases"], serde_json::json!(["mysql"]));
}

#[test]
fn a_site_gets_no_database_of_a_kind_that_it_cannot_use() {
    let bench = bench();
    let kinds = Kinds::of_site(&bench.site, NOW);
    assert_eq!(kinds, Kinds::NotSaid, "there is no version yet");
    assert!(kinds.allow(HOST, BackendKind::LibSql).is_ok());
    bench.put(1, NO_FILE, Put::AsSet);
    let kinds = Kinds::of_site(&bench.site, NOW);
    assert_eq!(kinds, Kinds::These(vec![DatabaseKind::MySql]), "an app gets its database as MySQL");
    assert!(kinds.allow(HOST, BackendKind::MySql).is_ok());
    let refused = kinds.allow(HOST, BackendKind::LibSql).unwrap_err();
    assert!(refused.message.contains("works with mysql and not with libsql"), "{}", refused.message);
    assert!(Kinds::These(Vec::new()).allow(HOST, BackendKind::LibSql).is_ok(), "its next version may have one");
    for kinds in [Kinds::NotSaid, Kinds::These(Vec::new()), Kinds::These(DatabaseKind::ALL.to_vec())] {
        assert_eq!(Kinds::from_json(Some(&kinds.to_json())), kinds);
    }
    assert_eq!(Kinds::from_json(None), Kinds::NotSaid);
}
