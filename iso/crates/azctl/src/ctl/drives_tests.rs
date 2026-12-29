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
    assert_eq!(
        grace_end(UnixSecs::new(1_000_000), 48),
        1_000_000 + 48 * 3600
    );
    assert_eq!(
        grace_end(UnixSecs::new(1_000_000), 0),
        1_000_000,
        "0 hours: it locks at once"
    );
    assert_eq!(
        grace_end(UnixSecs::new(i64::MAX - 5), 720),
        i64::MAX,
        "no overflow"
    );
}

/// Drive `d-x` on the cluster `b1`, whose servers answer nobody.
async fn a_drive(ctl: &Ctl) {
    let (block, _) = ctl
        .block_create("b1", "http://127.0.0.1:1", 2, 1, "local")
        .await
        .unwrap();
    let insert = "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) \
                  values('d-x', 'd-x-bucket', ?, '1TB', 1000000000000, 0)";
    ctl.client.execute(insert, args![block.id]).await.unwrap();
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
        // a drive on a cluster that does not answer: the listing cannot be made
        a_drive(&ctl).await;
        let refused = ban(&ctl, "d-x", "abuse", 24, false, true, false)
            .await
            .expect_err("a failed listing stops the ban");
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
    const _: () = assert!(BAN_TX_BLOCKS >= 1);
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
            "every credential issued up to the lead past now is cut off"
        );
        let log = log_actions(&ctl).await;
        assert!(log.contains(&"ban".to_string()), "{log:?}");
        // banned already: refused, nothing moves
        let again = ban(&ctl, "d-x", "abuse", 48, true, true, false)
            .await
            .expect_err("banned already");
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
            .expect_err("not banned");
        assert!(format!("{nothing:#}").contains("not banned"), "{nothing:#}");
    });
}

// ---- what `ban` does with the clock, the listing and the batches (REVIEW28-delta MONEY-APPS-18, -20) ---

/// A paid drive `d-x` (bucket `d-x-bucket`) on a block: the world a ban meets.
async fn a_drive_to_ban(ctl: &Ctl) {
    ctl.apply_schema().await.unwrap();
    let (block, _) = ctl
        .block_create("b1", "http://b1.test", 2, 1, "local")
        .await
        .unwrap();
    let bucket = azlin_proto::units::ByteSize::gib(1);
    let days = azlin_proto::units::Days::new(14);
    ctl.bucket_create("d-x-bucket", &block, bucket, false, days)
        .await
        .unwrap();
    let insert = format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) \
         values('d-x', 'd-x-bucket', {}, '1TB', 1000000000000, 0)",
        block.id
    );
    ctl.client.execute(&insert, vec![]).await.unwrap();
}

fn master_vars() -> [(&'static str, String); 1] {
    let master = azlin_proto::master::MasterKey::new(0, [4; 32]);
    [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())]
}

const T0: i64 = 1_791_590_400;

/// REVIEW28-delta MONEY-APPS-20: the only test of the grace's start was `grace_end` alone and a range
/// that holds for the plan's reading of the clock as well (plan and run fall in one second), so a
/// `ban` that computed the end at plan time passed. Through `ban`: the clock reads an hour later at
/// each reading, the plan shows the end of its own reading, and the written end counts from the
/// reading after the confirmation - the hours the app promised from the moment the ban is written.
#[test]
fn x_delta_money_apps_20_ban_counts_its_grace_from_the_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(
        dir.path(),
        "trial",
        &master_vars(),
        |ctl| async move {
            a_drive_to_ban(&ctl).await;
            let readings = std::sync::atomic::AtomicI64::new(0);
            let clock =
                move || T0 + 3600 * readings.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let outside = || Outside {
                now: Some(&clock),
                listed: Some(Ok((Vec::new(), true))),
            };
            let done = ban_with(&ctl, "d-x", "abuse", 24, false, true, false, outside())
                .await
                .expect("banned");
            assert_eq!(
                done.details["ban_until"],
                when(T0 + 24 * 3600),
                "the plan shows the end of the reading it was made at"
            );
            assert_eq!(
                drive_ban_until(&ctl).await,
                Some(T0 + 3600 + 24 * 3600),
                "the written end counts from the confirmation"
            );
            assert_eq!(done.result["ban_until"], when(T0 + 3600 + 24 * 3600));
        },
    );
}

/// EDGE2-1: `drives ban` is dated by the control database's clock - its grace, the revocation row
/// that cuts the drive's credentials and the rows it writes beside it - and asks the database for it
/// when no clock is given (the production path: `Outside::now` none). The old code stamped all of it
/// with this computer's second typed as the Worker's. The test's two clocks agree, so it asserts that
/// the stamps are the database's reading around the run and that the row leads it by the lead.
#[test]
fn x_delta_edge2_1_a_ban_is_dated_by_the_control_database() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(
        dir.path(),
        "trial",
        &master_vars(),
        |ctl| async move {
            a_drive_to_ban(&ctl).await;
            let before = ctl.db_now().await.unwrap().get();
            let outside = Outside {
                now: None,
                listed: Some(Ok((Vec::new(), true))),
            };
            let done = ban_with(&ctl, "d-x", "abuse", 24, false, true, false, outside)
                .await
                .expect("banned");
            let after = ctl.db_now().await.unwrap().get();
            let until = drive_ban_until(&ctl).await.expect("banned");
            assert!(
                (before + 24 * 3600..=after + 24 * 3600).contains(&until),
                "the grace ends at {until}, counted from the database's second {before}..{after}"
            );
            assert!(done.warnings.is_empty(), "{:?}", done.warnings);
            // the plan says what the row does: it leads now by the lead, it does not stop at now
            assert!(
                done.steps
                    .iter()
                    .any(|s| s.contains("issued up to 10 s past now")),
                "{:?}",
                done.steps
            );
            assert!(
                !done.steps.iter().any(|s| s.contains("issued before now")),
                "{:?}",
                done.steps
            );
            let rows = ctl
                .client
                .query(
                    "select not_before, created_at from revocations where drive = 'd-x'",
                    vec![],
                )
                .await
                .unwrap();
            let r = rows.first().expect("the revocation row of the ban");
            let lead = azlin_proto::creds::REVOCATION_LEAD_SECS.to_i64();
            assert!(
                (before..=after).contains(&r.i64("created_at")),
                "the row was stamped {} by this computer's clock, the database's is {before}..{after}",
                r.i64("created_at")
            );
            assert!(r.i64("not_before") >= before + lead);
        },
    );
}

/// REVIEW28-delta MONEY-APPS-18 and -20: the share manifests beyond the ban's own transaction go in
/// batches after it, and a batch that fails leaves the ban standing with those manifests not
/// blocked - which the document said as a warning and the exit code ignored: `drives ban X && ...`
/// went on. Through `ban`: more manifests than a transaction takes, the database takes the first
/// 200 and refuses the next batch. The ban stands, the warning counts what is open, the result
/// counts blocked and pending, the action is done in part and the run exits 1.
#[test]
fn x_delta_money_apps_18_a_ban_whose_later_batch_fails_stands_and_is_done_in_part() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(
        dir.path(),
        "trial",
        &master_vars(),
        |ctl| async move {
            a_drive_to_ban(&ctl).await;
            let refuse = format!(
                "create trigger refuse_later_blocks before insert on link_blocks \
             when (select count(*) from link_blocks) >= {BAN_TX_BLOCKS} \
             begin select raise(abort, 'the later batch is refused'); end"
            );
            ctl.client.execute(&refuse, vec![]).await.unwrap();
            let keys: Vec<String> = (0..BAN_TX_BLOCKS + 5)
                .map(|i| format!(".azlin/shares/{i:05}.azs"))
                .collect();
            let clock = || T0;
            let outside = Outside {
                now: Some(&clock),
                listed: Some(Ok((keys, true))),
            };
            assert!(!out::degraded(), "setup: a run that is whole so far");
            let done = ban_with(&ctl, "d-x", "abuse", 24, false, true, false, outside)
                .await
                .expect("the ban stands whatever the later batches do");
            assert!(done.done, "{done:?}");
            assert_eq!(drive_ban_until(&ctl).await, Some(T0 + 24 * 3600));
            assert_eq!(done.result["share_manifests_blocked"], BAN_TX_BLOCKS);
            assert_eq!(done.result["share_manifests_pending"], 5);
            assert!(
                done.warnings
                    .iter()
                    .any(|w| w
                        .contains("the ban stands, but 5 share manifest(s) are not blocked yet")),
                "{:?}",
                done.warnings
            );
            let blocks = ctl
                .client
                .query("select count(*) as n from link_blocks", vec![])
                .await
                .unwrap();
            assert_eq!(
                blocks.first().map(|r| r.i64("n")),
                Some(BAN_TX_BLOCKS as i64),
                "the ban's own transaction wrote its blocks and the refused batch none"
            );
            assert!(done.degraded, "done in part: {done:?}");
            assert!(out::done_line(&done).contains("done in part"));
            assert_eq!(out::exit_for(0), 1, "and the run exits 1");
        },
    );
}

/// The control of the above: every manifest blocked, the action is whole and the run exits 0.
#[test]
fn x_delta_money_apps_18_a_ban_whose_batches_all_go_in_is_whole() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(
        dir.path(),
        "trial",
        &master_vars(),
        |ctl| async move {
            a_drive_to_ban(&ctl).await;
            let keys: Vec<String> = (0..BAN_TX_BLOCKS + 5)
                .map(|i| format!(".azlin/shares/{i:05}.azs"))
                .collect();
            let clock = || T0;
            let outside = Outside {
                now: Some(&clock),
                listed: Some(Ok((keys, true))),
            };
            let done = ban_with(&ctl, "d-x", "abuse", 24, false, true, false, outside)
                .await
                .expect("banned");
            assert_eq!(done.result["share_manifests_pending"], 0);
            assert!(!done.degraded && done.warnings.is_empty(), "{done:?}");
            assert_eq!(out::exit_for(0), 0);
        },
    );
}

/// A page of the listing a [`listing_node`] serves.
#[derive(Clone)]
enum Page {
    /// This many manifests, and the token of the next page (none: the last).
    Keys(usize, Option<&'static str>),
    /// An error.
    Status(u16),
}

/// A node that lists a bucket as S3 does, page by page, and the request lines it was sent.
async fn listing_node(pages: Vec<Page>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        let mut next_key = 0usize;
        for page in pages {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut head = vec![0u8; 8192];
            let n = socket.read(&mut head).await.unwrap_or(0);
            let line = String::from_utf8_lossy(&head[..n])
                .lines()
                .next()
                .unwrap_or("")
                .to_string();
            log.lock().unwrap().push(line);
            let (status, body) = match page {
                Page::Status(code) => (code, String::new()),
                Page::Keys(count, token) => {
                    let mut xml = String::from("<ListBucketResult>");
                    xml.push_str(&format!("<IsTruncated>{}</IsTruncated>", token.is_some()));
                    if let Some(t) = token {
                        xml.push_str(&format!(
                            "<NextContinuationToken>{t}</NextContinuationToken>"
                        ));
                    }
                    for _ in 0..count {
                        xml.push_str(&format!(
                            "<Contents><Key>.azlin/shares/{next_key:05}.azs</Key><Size>1</Size></Contents>"
                        ));
                        next_key += 1;
                    }
                    xml.push_str("</ListBucketResult>");
                    (200, xml)
                }
            };
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (address, seen)
}

/// REVIEW28-delta MONEY-APPS-20: the c6_10 tests cover `take_page` and `block_batches`, not the loop
/// that reads the listing with them. Through `list_prefix` against a node that pages: it follows
/// the continuation token page by page, ends when the listing does, stops at its cap and says
/// there is more when the cap cuts a page or fills exactly with a token to follow, and a node that
/// answers an error is an error, never "no manifests".
#[test]
fn x_delta_money_apps_20_the_listing_follows_the_token_and_stops_at_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |_ctl| async move {
        let http = http();
        let list = |address: String, max: usize| {
            let http = http.clone();
            async move {
                let client = S3Client::with_static_keys(&address, "d-x-bucket", "AKID", "secret");
                list_prefix(&http, &client, share::SHARES_PREFIX, max).await
            }
        };
        // three pages, a cap in the middle of the third: 2500 keys and "there is more"
        let (node, seen) = listing_node(vec![
            Page::Keys(1000, Some("t1")),
            Page::Keys(1000, Some("t2")),
            Page::Keys(600, None),
        ])
        .await;
        let (keys, complete) = list(node, 2500).await.expect("listed");
        assert_eq!(keys.len(), 2500);
        assert!(!complete, "the cap cut the third page");
        assert_eq!(
            keys.last().map(String::as_str),
            Some(".azlin/shares/02499.azs")
        );
        let lines = seen.lock().unwrap().clone();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(!lines[0].contains("continuation-token"), "{lines:?}");
        assert!(lines[1].contains("continuation-token=t1"), "{lines:?}");
        assert!(lines[2].contains("continuation-token=t2"), "{lines:?}");
        // a listing that ends before the cap is whole
        let (node, _) =
            listing_node(vec![Page::Keys(1000, Some("t1")), Page::Keys(500, None)]).await;
        let (keys, complete) = list(node, 2500).await.expect("listed");
        assert_eq!((keys.len(), complete), (1500, true));
        // the cap reached exactly with a token still to follow: there is more, and no page is read for it
        let (node, seen) = listing_node(vec![
            Page::Keys(1000, Some("t1")),
            Page::Keys(1500, Some("t2")),
        ])
        .await;
        let (keys, complete) = list(node, 2500).await.expect("listed");
        assert_eq!((keys.len(), complete), (2500, false));
        assert_eq!(seen.lock().unwrap().len(), 2);
        // an error is an error
        let (node, _) = listing_node(vec![Page::Keys(10, Some("t1")), Page::Status(503)]).await;
        let failed = list(node, 2500).await.expect_err("a page that failed");
        assert!(format!("{failed:#}").contains("HTTP 503"), "{failed:#}");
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

/// X-DELTA-OPS-CMD-32: the plan of a ban and the plan of a delete-objects name the drive they act
/// on, read from the registry. The old code set `destructive` by hand and listed no target, so the
/// confirm said only "this destroys something".
#[test]
fn x_delta_ops_cmd_32_the_plans_of_a_ban_and_a_delete_name_the_drive() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [4; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        a_drive(&ctl).await;
        let banned = ban(&ctl, "d-x", "abuse", 24, true, true, true)
            .await
            .expect("a plan");
        let deleted = delete_objects(
            &ctl,
            "d-x",
            None,
            &["a/b.txt".to_string()],
            "abuse",
            true,
            true,
        )
        .await
        .expect("a plan");
        for (what, plan) in [("ban", &banned), ("delete-objects", &deleted)] {
            assert!(plan.is_destructive() && plan.dry_run, "{what}: {plan:?}");
            assert_eq!(plan.targets().len(), 1, "{what}: {:?}", plan.targets());
            assert_eq!(plan.targets()[0].kind, TargetKind::Drive, "{what}");
            assert_eq!(
                plan.targets()[0].claim,
                super::super::target::Claim::Own,
                "{what}: the drive was read from the registry"
            );
            assert!(
                plan.targets()[0].words.contains("d-x"),
                "{what}: {:?}",
                plan.targets()
            );
        }
    });
}
