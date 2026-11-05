//! `azctl drives`' rules, in memory (no Turso, no network).

use super::*;

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_string()).collect()
}

#[test]
fn a_grace_is_whole_hours_from_none_to_thirty_days() {
    assert_eq!(grace_ok(48), Ok(48));
    assert_eq!(grace_ok(0), Ok(0), "it locks at once");
    assert_eq!(grace_ok(720), Ok(720));
    assert!(grace_ok(721).is_err());
    assert!(grace_ok(-1).is_err());
}

#[test]
fn a_bucket_s_share_manifests_are_its_azs_files_under_the_shares_folder() {
    let keys = s(&[
        "data/ab/ab12",
        ".azlin/shares/00ff.azs",
        ".azlin/shares/notes.txt",
        ".azlin/index.db",
        "photos/.azlin/shares/x.azs",
    ]);
    assert_eq!(manifests_in(&keys), s(&[".azlin/shares/00ff.azs"]));
}

#[test]
fn a_reported_share_link_names_the_drive_s_manifest_or_is_refused() {
    let key = [5u8; 32];
    let id = hex::encode(share::share_id(&key));
    let k = hex::encode(key);
    let url = format!("https://b1.s3.azlin.io/d-x/.azlin/shares/{id}.azs?X-Amz-Signature=ab");
    let encoded: String = url
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    let link = format!("https://view.azlin.io/#m={encoded}&k={k}");
    let t = share_target(&link, "d-x").expect("the drive's share");
    assert_eq!(t.manifest_key, format!(".azlin/shares/{id}.azs"));
    assert!(share_target(&link, "d-y").is_err(), "another drive's link");
    let bare = format!("https://dl.azlin.io/s/{id}");
    let why = share_target(&bare, "d-x").expect_err("no share key");
    assert!(why.contains("share key"), "{why}");
    let served = format!("https://dl.azlin.io/s/{id}#k={k}");
    assert!(
        share_target(&served, "d-x").is_ok(),
        "the server's form names no bucket"
    );
}

#[test]
fn keys_to_delete_are_trimmed_counted_once_and_limited() {
    assert_eq!(
        keys_ok(&s(&[" data/ab/x ", "data/ab/x", "b"])),
        Ok(s(&["data/ab/x", "b"]))
    );
    assert!(keys_ok(&[]).is_err());
    assert!(keys_ok(&s(&["  "])).is_err());
    let many: Vec<String> = (0..=MAX_KEYS).map(|i| format!("k{i}")).collect();
    assert!(keys_ok(&many).is_err());
}

#[test]
fn the_drive_s_log_names_the_operator() {
    let who = operator();
    assert!(who.starts_with("ctl:"), "{who}");
    assert!(who.len() > 4, "{who}");
    assert!(!who.contains(' '), "{who}");
}

/// REVIEW28 C6-9: a listing of the share manifests that failed read as "none", and the ban went on
/// without their link blocks; it could not be repeated either ("banned already").
#[test]
fn c6_9_a_failed_listing_refuses_the_ban() {
    let failed = || Err(anyhow::anyhow!("listing .azlin/shares/: HTTP 503"));
    let why = share_blocks("d-x", failed(), false)
        .expect_err("a failed listing stops the ban")
        .to_string();
    assert!(
        why.contains("could not be listed") && why.contains("--without-share-blocks"),
        "{why}"
    );
    assert!(why.contains("nothing was changed"), "{why}");
    assert!(why.contains("HTTP 503"), "the cause is named: {why}");
    // the operator's explicit choice
    let (manifests, _) = share_blocks("d-x", failed(), true).expect("banned without blocks");
    assert!(manifests.is_empty());
    // a listing that worked: the manifests among the keys, and whether the listing is whole
    let keys = s(&[
        "data/ab/x",
        ".azlin/shares/00ff.azs",
        ".azlin/shares/notes.txt",
    ]);
    let (manifests, complete) = share_blocks("d-x", Ok((keys.clone(), true)), false).unwrap();
    assert_eq!(manifests, s(&[".azlin/shares/00ff.azs"]));
    assert!(complete);
    let (_, complete) = share_blocks("d-x", Ok((keys, false)), false).unwrap();
    assert!(!complete, "a listing cut at its cap says so");
}

/// REVIEW28 C6-9: "{hours} hours to migrate" count from the moment the ban is written, not from
/// when the plan was shown.
#[test]
fn c6_9_the_grace_is_counted_from_the_confirmation() {
    assert_eq!(grace_end(1_000_000, 48), 1_000_000 + 48 * 3600);
    assert_eq!(
        grace_end(1_000_000, 0),
        1_000_000,
        "0 hours: it locks at once"
    );
    assert_eq!(grace_end(i64::MAX - 5, 720), i64::MAX, "no overflow");
}

/// REVIEW28 C6-9, through `ban` itself: a drive whose share manifests cannot be listed is not
/// banned, and `--without-share-blocks` goes on to the plan.
#[test]
fn c6_9_a_ban_whose_share_manifests_cannot_be_listed_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [4; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        // a drive whose block has no address: the listing cannot be made
        let insert = "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) \
                      values('d-x', 'd-x-bucket', 1, '1TB', 1000000000000, 0)";
        ctl.client.execute(insert, vec![]).await.unwrap();
        let refused = ban(&ctl, "d-x", "abuse", 24, false, true, false)
            .await
            .err()
            .expect("a failed listing stops the ban");
        let said = format!("{refused:#}");
        assert!(
            said.contains("could not be listed") && said.contains("--without-share-blocks"),
            "{said}"
        );
        let rows = ctl
            .client
            .query("select ban_until from drives where id = 'd-x'", vec![])
            .await
            .unwrap();
        assert_eq!(
            rows.first().and_then(|r| r.opt_i64("ban_until")),
            None,
            "nothing was changed"
        );
        // the operator's explicit choice goes on to the plan
        let plan = ban(&ctl, "d-x", "abuse", 24, true, true, true)
            .await
            .expect("planned without share blocks");
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("--without-share-blocks")),
            "{:?}",
            plan.warnings
        );
        assert_eq!(plan.details["share_manifests"], 0);
    });
}

/// REVIEW28 C6-10: a listing stops at its cap and says so.
#[test]
fn c6_10_a_listing_stops_at_its_cap() {
    let page = |n: usize, from: usize| -> Vec<String> {
        (from..from + n)
            .map(|i| format!(".azlin/shares/{i:05}.azs"))
            .collect()
    };
    let mut keys = Vec::new();
    assert_eq!(take_page(&mut keys, page(1000, 0), 2500), Taken::Room);
    assert_eq!(take_page(&mut keys, page(1000, 1000), 2500), Taken::Room);
    assert_eq!(keys.len(), 2000);
    assert_eq!(
        take_page(&mut keys, page(1000, 2000), 2500),
        Taken::Cut,
        "500 of the page's 1000 fit"
    );
    assert_eq!(keys.len(), 2500, "never more than the cap");
    assert_eq!(
        keys.last().map(String::as_str),
        Some(".azlin/shares/02499.azs")
    );
    // a page that fills the cap exactly is full, not cut: only a further page tells more is there
    let mut exact = Vec::new();
    assert_eq!(take_page(&mut exact, page(10, 0), 10), Taken::Full);
    assert_eq!(take_page(&mut exact, page(1, 10), 10), Taken::Cut);
    assert_eq!(exact.len(), 10);
}

/// REVIEW28 C6-10: a ban of a drive with tens of thousands of manifests does not send one
/// request with a statement for each of them.
#[test]
fn c6_10_the_blocks_beyond_the_transactions_size_follow_in_batches() {
    let blocks: Vec<u32> = (0..501).collect();
    let (first, rest) = block_batches(&blocks, 200);
    assert_eq!(first.len(), 200);
    assert_eq!(
        rest.iter().map(Vec::len).collect::<Vec<_>>(),
        vec![200, 101]
    );
    let again: Vec<u32> = first.iter().chain(rest.iter().flatten()).copied().collect();
    assert_eq!(again, blocks, "every block once, in order");
    let (few, none) = block_batches(&blocks[..3], 200);
    assert_eq!(
        (few.len(), none.len()),
        (3, 0),
        "a small ban is one transaction"
    );
    let (nothing, nowhere) = block_batches::<u32>(&[], 200);
    assert!(nothing.is_empty() && nowhere.is_empty());
    assert!(BAN_TX_BLOCKS >= 1);
}

// ---- a ban and its lifting, through the database (REVIEW28 C6-TS4) -------------------------------

/// `drives ban` writes the ban of the drive and its signed bucket, revokes what the drive had open
/// and writes the drive's log; `drives unban` lifts it; a ban is refused while one stands.
#[test]
fn c6_ts4_a_ban_is_written_and_lifted() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [4; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, _) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        ctl.bucket_create(
            "d-x-bucket",
            &block,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let insert = format!(
            "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) \
             values('d-x', 'd-x-bucket', {}, '1TB', 1000000000000, 0)",
            block.id
        );
        ctl.client.execute(&insert, vec![]).await.unwrap();
        let link = "insert into public_links(id, bucket, object_key, created_at) values('l1', 'd-x-bucket', 'k', 1)";
        ctl.client.execute(link, vec![]).await.unwrap();
        let t = now();
        // the plan changes nothing
        let plan = ban(&ctl, "d-x", "abuse", 24, true, true, true)
            .await
            .unwrap();
        assert!(plan.dry_run && !plan.done, "{plan:?}");
        assert_eq!(drive_ban_until(&ctl).await, None);
        // the run
        let done = ban(&ctl, "d-x", "abuse", 24, true, true, false)
            .await
            .expect("banned");
        assert!(done.done, "{done:?}");
        let until = drive_ban_until(&ctl).await.expect("the drive is banned");
        assert!(
            (t + 24 * 3600..=now() + 24 * 3600).contains(&until),
            "24 hours from the confirmation: {until} from {t}"
        );
        let bucket = ctl
            .client
            .query(
                "select ban_until from buckets where name = 'd-x-bucket'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            bucket.first().and_then(|r| r.opt_i64("ban_until")),
            Some(until),
            "the nodes read the bucket's ban"
        );
        let open = ctl
            .client
            .query(
                "select count(*) as n from public_links where bucket = 'd-x-bucket' and revoked_at is null",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(open.first().map(|r| r.i64("n")), Some(0), "its links stop");
        let cut = ctl
            .client
            .query(
                "select count(*) as n from revocations where drive = 'd-x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            cut.first().map(|r| r.i64("n")),
            Some(1),
            "every credential issued before now is cut off"
        );
        let log = log_actions(&ctl).await;
        assert!(log.contains(&"ban".to_string()), "{log:?}");
        // banned already: refused, nothing moves
        let again = ban(&ctl, "d-x", "abuse", 48, true, true, false)
            .await
            .err()
            .expect("banned already");
        assert!(format!("{again:#}").contains("banned already"), "{again:#}");
        assert_eq!(drive_ban_until(&ctl).await, Some(until));
        // the ban is lifted
        let lifted = unban(&ctl, "d-x", true, false).await.expect("unbanned");
        assert!(lifted.done, "{lifted:?}");
        assert_eq!(drive_ban_until(&ctl).await, None);
        let log = log_actions(&ctl).await;
        assert!(log.contains(&"unban".to_string()), "{log:?}");
        let nothing = unban(&ctl, "d-x", true, false)
            .await
            .err()
            .expect("not banned");
        assert!(format!("{nothing:#}").contains("not banned"), "{nothing:#}");
    });
}

async fn drive_ban_until(ctl: &Ctl) -> Option<i64> {
    let rows = ctl
        .client
        .query("select ban_until from drives where id = 'd-x'", vec![])
        .await
        .unwrap();
    rows.first().and_then(|r| r.opt_i64("ban_until"))
}

async fn log_actions(ctl: &Ctl) -> Vec<String> {
    let rows = ctl
        .client
        .query(
            "select action from lockdown_log where drive = 'd-x' order by id",
            vec![],
        )
        .await
        .unwrap();
    rows.iter().map(|r| r.str("action")).collect()
}
