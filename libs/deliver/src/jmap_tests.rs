//! The HTTP client of JMAP against the stand-in on a loopback port, and the engine on top of it.

use std::fs;

use azlin_drop::{DropPublicRecord, DropSecret, Seeded};
use serde_json::json;

use crate::{
    engine::{Engine, Paths},
    fake_jmap::{serve, Stand, Where},
    jmap::{HttpConnect, HttpJmap, Jmap, JmapConnect, JmapError, When},
    rules::{Backlog, MailboxRule, Rules},
    testdir::TestDir,
    time::FixedClock,
};

fn open(stand: &Stand, base: &str) -> HttpJmap {
    let mut jmap = HttpJmap::new(base, "anna@example.org", "pw").unwrap();
    jmap.open_session().unwrap();
    let _ = stand;
    jmap
}

fn stand_with_mail() -> (Stand, String) {
    let stand = Stand::new();
    stand.add_account("anna@example.org", "pw");
    stand.deliver(
        "anna@example.org",
        Where::Inbox,
        b"Subject: one\r\n\r\n1\r\n",
        1_765_300_000,
    );
    stand.deliver(
        "anna@example.org",
        Where::Inbox,
        b"Subject: two\r\n\r\n2\r\n",
        1_765_300_100,
    );
    stand.deliver(
        "anna@example.org",
        Where::Junk,
        b"Subject: junk\r\n\r\n3\r\n",
        1_765_300_200,
    );
    let (base, _) = serve(&stand);
    (stand, base)
}

#[test]
fn the_session_is_found_through_a_redirect_and_the_urls_point_at_this_computer() {
    let (stand, base) = stand_with_mail();
    let mut jmap = open(&stand, &base);
    let folders = jmap.folders().unwrap();
    assert_eq!(folders.inbox.as_deref(), Some("mb-inbox"));
    assert_eq!(folders.junk.as_deref(), Some("mb-junk"));
    assert_eq!(jmap.email_state().unwrap(), "s3");
    // a mailbox that is made again is another account
    assert_eq!(jmap.account(), "a1");
    assert_eq!(jmap.max_upload(), Some(50_000_000));
    stand.remove_account("anna@example.org");
    stand.add_account("anna@example.org", "pw");
    assert_eq!(open(&stand, &base).account(), "a2");
}

#[test]
fn a_wrong_password_is_denied_and_a_stopped_server_is_down() {
    let (stand, base) = stand_with_mail();
    let mut wrong = HttpJmap::new(&base, "anna@example.org", "nope").unwrap();
    assert_eq!(wrong.open_session(), Err(JmapError::Denied));
    assert_eq!(
        HttpConnect.connect(&base, "nobody@example.org", "pw").err(),
        Some(JmapError::Denied)
    );
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    assert!(matches!(
        HttpConnect.connect(&closed, "anna@example.org", "pw").err(),
        Some(JmapError::Down(_))
    ));
    assert!(matches!(
        HttpConnect
            .connect("http://192.0.2.1:8080", "anna@example.org", "pw")
            .err(),
        Some(JmapError::Protocol(_))
    ));
    drop(stand);
}

#[test]
fn query_get_and_download_over_http() {
    let (stand, base) = stand_with_mail();
    let mut jmap = open(&stand, &base);
    let page = jmap.query("mb-inbox", When::default(), 0, 10).unwrap();
    assert_eq!(
        page.ids,
        vec!["m0002".to_string(), "m0001".to_string()],
        "newest first"
    );
    let later = jmap
        .query(
            "mb-inbox",
            When {
                after: Some(1_765_300_050),
                before: None,
            },
            0,
            10,
        )
        .unwrap();
    assert_eq!(later.ids, vec!["m0002".to_string()]);
    let earlier = jmap
        .query(
            "mb-inbox",
            When {
                after: None,
                before: Some(1_765_300_050),
            },
            0,
            10,
        )
        .unwrap();
    assert_eq!(earlier.ids, vec!["m0001".to_string()]);
    let second = jmap.query("mb-inbox", When::default(), 1, 10).unwrap();
    assert_eq!(second.ids, vec!["m0001".to_string()]);
    let infos = jmap
        .get(&["m0001".to_string(), "m9999".to_string()])
        .unwrap();
    assert_eq!(infos.len(), 1, "an id that is not there is left out");
    assert_eq!(
        (
            infos[0].received_at,
            infos[0].size,
            infos[0].keywords.clone()
        ),
        (1_765_300_000, 19, vec!["$seen".to_string()])
    );
    assert_eq!(infos[0].mailbox_ids, vec!["mb-inbox".to_string()]);
    assert_eq!(
        jmap.download(&infos[0].blob_id, 1000).unwrap(),
        b"Subject: one\r\n\r\n1\r\n"
    );
    assert_eq!(
        jmap.download(&infos[0].blob_id, 5),
        Err(JmapError::TooLarge)
    );
    assert!(matches!(
        jmap.download("../etc/passwd", 100),
        Err(JmapError::Protocol(_))
    ));
    assert!(matches!(
        jmap.download("b9999", 100),
        Err(JmapError::Protocol(_))
    ));
}

#[test]
fn changes_and_cannot_calculate_changes_over_http() {
    let (stand, base) = stand_with_mail();
    let mut jmap = open(&stand, &base);
    let changes = jmap.changes("s1", 50).unwrap();
    assert_eq!(
        changes.created,
        vec!["m0002".to_string(), "m0003".to_string()]
    );
    assert_eq!(
        (changes.new_state.as_str(), changes.has_more),
        ("s3", false)
    );
    let page = jmap.changes("s0", 2).unwrap();
    assert_eq!(
        (page.created.len(), page.has_more, page.new_state.as_str()),
        (2, true, "s2")
    );
    stand.forget_changes("anna@example.org");
    assert_eq!(
        jmap.changes("s1", 50),
        Err(JmapError::CannotCalculateChanges)
    );
}

#[test]
fn destroy_over_http_says_what_is_gone_and_what_is_refused() {
    let (stand, base) = stand_with_mail();
    let mut jmap = open(&stand, &base);
    let seen = jmap.email_state().unwrap();
    assert_eq!(jmap.destroy(&["m0001".to_string()], "s0"), Err(JmapError::StateMismatch), "something changed since");
    assert!(stand.has("anna@example.org", "m0001"));
    let out = jmap
        .destroy(&["m0001".to_string(), "m7777".to_string()], &seen)
        .unwrap();
    assert!(out.gone.contains(&"m0001".to_string()));
    assert!(!stand.has("anna@example.org", "m0001"));
    stand.with(|s| s.faults.refuse_destroy = true);
    let out = jmap.destroy(&["m0002".to_string()], &seen).unwrap();
    assert_eq!(
        out.refused,
        vec![("m0002".to_string(), "forbidden".to_string())]
    );
    assert!(stand.has("anna@example.org", "m0002"));
}

#[test]
fn a_download_that_is_cut_short_is_an_error_and_not_a_short_message() {
    let (stand, base) = stand_with_mail();
    let mut jmap = open(&stand, &base);
    stand.with(|s| s.faults.cut_downloads = 1);
    let infos = jmap.get(&["m0001".to_string()]).unwrap();
    assert!(jmap.download(&infos[0].blob_id, 1000).is_err());
    assert_eq!(
        jmap.download(&infos[0].blob_id, 1000).unwrap().len(),
        19,
        "the next try works"
    );
}

#[test]
fn the_engine_runs_end_to_end_over_the_http_client() {
    let (stand, base) = stand_with_mail();
    let dir = TestDir::new("jmap-engine");
    let paths = Paths {
        rules: dir.join("rules.json"),
        drop_file: dir.join("drop.json"),
        spool: dir.join("spool"),
        state: dir.join("state"),
    };
    let password_file = dir.join("anna.secret");
    fs::write(&password_file, "pw\n").unwrap();
    let mut rules = Rules::with_mailboxes(vec![MailboxRule {
        address: "anna@example.org".to_string(),
        login: "anna@example.org".to_string(),
        password_file: password_file.to_string_lossy().to_string(),
        delete_after_sync: true,
        delay_seconds: 0,
        backlog: Backlog::CopyDelete,
    }]);
    rules.jmap = base;
    fs::write(&paths.rules, rules.to_json()).unwrap();
    let (secret, public) = DropSecret::generate(&mut Seeded::new(b"drive")).unwrap();
    fs::write(
        &paths.drop_file,
        json!({ "version": 1, "drop": DropPublicRecord::of(&public) }).to_string(),
    )
    .unwrap();
    let clock = FixedClock::new(1_765_400_000);
    let mut engine = Engine::new(
        paths.clone(),
        Box::new(clock.clone()),
        Box::new(HttpConnect),
        Box::new(Seeded::new(b"run")),
    )
    .unwrap();
    engine.set_free(Box::new(|_| Some(u64::MAX)));
    let report = engine.pass();
    assert_eq!((report.noticed, report.sealed), (3, 3), "{report:?}");
    // The drive's side: every sealed file is opened with the secret and the ack is written.
    for entry in fs::read_dir(&paths.spool).unwrap().flatten() {
        let file_name = entry.file_name().to_string_lossy().to_string();
        let Some(name) = azlin_drop::handover::name_of_sealed(&file_name) else {
            continue;
        };
        let bytes = fs::read(entry.path()).unwrap();
        let plain =
            azlin_drop::open(&secret, &[5], format!("drop:{name}").as_bytes(), &bytes).unwrap();
        let (_, message) = azlin_drop::plain::decode(&plain).unwrap();
        assert!(message.starts_with(b"Subject: "));
        let ack = azlin_drop::Ack {
            object: azlin_drop::handover::object_key(name).unwrap(),
            size: bytes.len() as u64,
            sha256: azlin_drop::handover::sha256_hex(&bytes),
            at: 1,
        };
        fs::write(paths.spool.join(format!("{name}.ack")), ack.to_json()).unwrap();
    }
    let report = engine.pass();
    assert_eq!((report.verified, report.deleted), (3, 3), "{report:?}");
    assert_eq!(stand.count("anna@example.org"), 0);
}
