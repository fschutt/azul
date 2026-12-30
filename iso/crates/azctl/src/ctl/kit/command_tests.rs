//! The way from the sheet to databases that work, on a computer that has a new, empty database.

use azlin_clusterkeys::root::GAP_AFTER_A_COPY;
use azlin_proto::backup::{file_name, Export, TableDump};
use azlin_proto::hrana::Value;
use azlin_proto::master::MasterKey;
use azlin_proto::placement::fixture;
use clap::Parser;

use super::super::super::map::own_card;
use super::super::super::schema::tests::with_db_vars;
use super::super::super::schema::{EPOCH, VERSION};
use super::super::tests::{
    databases, kit, login, provider, put_export, target, LATER, MADE_AT, READER,
};
use super::super::{client, off_site};
use super::*;
use crate::ctx::{self, Io};

/// The export of the kit's tests, with the row that says which version the tables have.
fn whole() -> Export {
    let mut export = databases(
        "live",
        MADE_AT,
        &[fixture::vouched(&fixture::map_key(0), MADE_AT)],
    );
    let cols = ["id", "epoch", "version", "applied_at"].map(String::from);
    let row = [1, EPOCH, VERSION, MADE_AT].map(Value::Integer);
    let meta = TableDump::new("schema_meta", cols.to_vec(), &[row.to_vec()]);
    export.tables.push(meta);
    export
}

fn args(maker: Option<&str>) -> FromKit {
    FromKit {
        maker: maker.map(String::from),
        ..FromKit::default()
    }
}

/// How many services the database knows: the export has one.
async fn services(ctl: &Ctl) -> i64 {
    let sql = "select count(*) as n from service_status";
    let rows = ctl.client.query(sql, vec![]).await.expect("a count");
    rows.first().expect("a row").int("n").expect("a number")
}

/// RED when the sheet and the copy are there and azctl does not come to a database that works and a map key that counts.
#[test]
fn a_new_computer_gets_the_databases_and_the_next_map_key() {
    let dir = tempfile::tempdir().expect("a folder");
    let state = dir.path().join("azctl");
    std::fs::create_dir_all(&state).expect("a folder");
    let copy_dir = dir.path().join("copy");
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    with_db_vars(&state, "trial", &vars, |ctl| async move {
        let url = provider(&copy_dir).await;
        let identity = Identity::generate();
        let copy = off_site(Some(&target(&url)), login(READER)).await;
        let sheet = kit(copy.expect("the copy"), &identity);
        let server = client(&target(&url)).expect("the login of the servers");
        let name = file_name("live", MADE_AT);
        put_export(&server, &whole(), &identity, &name).await;
        let (at, sheet) = (&ctl, &sheet);
        let run = |args: FromKit| async move {
            let later = UnixSecs::new(LATER);
            bring_back(at, sheet, &args, None, true, later).await
        };

        // a server signed the export, and this computer knows none: the person says that he means this one
        let plan = FromKit {
            dry_run: true,
            ..args(None)
        };
        let plan = run(plan).await.expect("a plan").text();
        assert!(plan.contains("did not make the backup"), "{plan}");
        assert!(plan.contains("2026-12-30"), "{plan}");
        let e = run(args(None)).await.expect_err("nobody named the key");
        let e = e.to_string();
        let (_, key) = e.split_once("--maker ").expect("the name of the key");
        let key = key.trim_end_matches('`').to_string();
        assert!(own_card("trial").is_none(), "no key was taken");
        assert!(secrets::stored_identity().expect("a read").is_none());

        run(args(Some(&key))).await.expect("restored");
        assert_eq!(services(&ctl).await, 1);
        let card = own_card("trial").expect("a map key");
        assert_eq!(card.gen, GAP_AFTER_A_COPY);
        assert_eq!(card.issuer, fixture::issuer());
        let trust = own_trust(&ctl, "trial").await.expect("the map keys");
        assert!(trust.accepts(card.gen, LATER));
        assert!(!trust.accepts(0, LATER), "the lost key has ended");
        let kept = secrets::stored_identity().expect("a read");
        assert_eq!(kept.expect("an identity").text(), identity.text());

        // once more: the rows are there, and nobody said that this is the same run
        let e = run(args(Some(&key))).await.expect_err("there are rows");
        assert!(e.to_string().contains("--go-on"), "{e}");
        assert_eq!(services(&ctl).await, 1);
    });
}

/// What the person writes behind `azctl kit make`.
#[derive(clap::Parser)]
struct Written {
    #[command(flatten)]
    sheet: NewSheet,
}

/// The standard input of a program has the password of the off-site copy in its first line. RED when azctl looks for the old sheet there and
/// takes the password for a line of it.
#[tokio::test]
async fn a_program_that_makes_a_sheet_names_the_file_of_the_root_key() {
    let written = Written::try_parse_from(["make", "--copy-user", READER.0]);
    let sheet = written.expect("what he wrote").sheet;
    let io = Io::new(std::io::sink(), std::io::sink());
    let io = io.with_stdin(std::io::Cursor::new("the password\n"));
    let (_run, _entered) = ctx::begin(io);
    let made = make_sheet(&CtlConfig::default(), "trial", sheet).await;
    let e = made.expect_err("one input for two things").to_string();
    assert!(e.contains("--root-file"), "{e}");
}

/// A program gives the text of the sheet. A typing error names its line and does not repeat it.
#[test]
fn a_sheet_comes_in_on_the_standard_input() {
    let sheet = kit(azlin_clusterkeys::kit::OffSite::None, &Identity::generate());
    let text = sheet.to_text();
    let given = |text: String| {
        let io = Io::new(std::io::sink(), std::io::sink());
        let io = io.with_stdin(std::io::Cursor::new(text));
        let (_run, _entered) = ctx::begin(io);
        typed_in().map(|kit| kit.to_text())
    };
    let read = given(text.to_string()).expect("the sheet");
    assert_eq!(read, text);
    let e = given(String::new()).expect_err("an empty input");
    assert!(e.to_string().contains("standard input"), "{e}");
    let damaged = text.replacen("root: ", "root: 7", 1);
    let e = given(damaged).expect_err("a typing error").to_string();
    assert!(e.contains("`root`") && !e.contains("7"), "{e}");
}
