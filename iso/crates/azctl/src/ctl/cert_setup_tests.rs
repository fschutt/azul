//! `azctl cert setup`: the records it prints and how it reads what DNS answers.

use super::*;

const ACCT: &str = "https://acme-v02.api.letsencrypt.org/acme/acct/123";
const ZONE: &str = "acme.azlin-challenge.net";

fn names() -> Vec<String> {
    vec![
        "n1.s3.azlin.io".to_string(),
        "b1.s3.azlin.io".to_string(),
        "n2.s3.azlin.io".to_string(),
        "b1.s3.azlin.io".to_string(),
    ]
}

#[test]
fn every_domain_gets_caa_for_our_account_and_every_name_its_challenge_cname() {
    let domains = vec![
        "s3.azlin.io".to_string(),
        "azlin-dns-failover.com".to_string(),
    ];
    let r = expected_records(&domains, &names(), ZONE, ACCT);
    let caa: Vec<&Record> = r.iter().filter(|r| r.kind == RecordKind::Caa).collect();
    assert_eq!(caa.len(), 4, "issue and issuewild on both domains");
    assert!(caa.iter().any(|r| r.name == "s3.azlin.io"
        && r.value == format!("0 issue \"letsencrypt.org; accounturi={ACCT}\"")));
    assert!(caa.iter().any(|r| r.name == "azlin-dns-failover.com"
        && r.value == format!("0 issuewild \"letsencrypt.org; accounturi={ACCT}\"")));
    let cname: Vec<&Record> = r.iter().filter(|r| r.kind == RecordKind::Cname).collect();
    assert_eq!(cname.len(), 3, "one per name, a name twice once");
    assert!(cname
        .iter()
        .any(|r| r.name == "_acme-challenge.n1.s3.azlin.io"
            && r.value == "n1.s3.azlin.io.acme.azlin-challenge.net"));
    // the line an operator copies into the zone
    let line = cname[0].zone_line();
    assert!(line.contains("CNAME") && line.ends_with('.'), "{line}");
}

#[test]
fn a_caa_answer_reads_in_presentation_form_and_in_rfc_3597_hex() {
    assert_eq!(
        caa_of("0 issue \"letsencrypt.org; accounturi=https://x/acct/1\""),
        Some((
            0,
            "issue".into(),
            "letsencrypt.org; accounturi=https://x/acct/1".into()
        ))
    );
    // `\# <len> <hex>`: flags, the tag's length, the tag, the value
    let value = "letsencrypt.org";
    let mut hex = String::from("00 05 ");
    for b in b"issue".iter().chain(value.as_bytes()) {
        hex.push_str(&format!("{b:02x}"));
    }
    let data = format!("\\# {} {hex}", 2 + 5 + value.len());
    assert_eq!(caa_of(&data), Some((0, "issue".into(), value.to_string())));
    assert_eq!(caa_of("\\# 3 0005"), None, "cut short");
    assert_eq!(caa_of("nonsense"), None);
}

#[test]
fn a_record_is_there_only_when_dns_answers_exactly_it() {
    let r = expected_records(&["s3.azlin.io".to_string()], &names()[..1], ZONE, ACCT);
    let cname = r.iter().find(|r| r.kind == RecordKind::Cname).unwrap();
    assert!(present(
        cname,
        &["N1.s3.azlin.io.acme.azlin-challenge.net.".into()]
    ));
    assert!(!present(cname, &["n1.s3.azlin.io.elsewhere.net".into()]));
    assert!(!present(cname, &[]));
    let issue = r
        .iter()
        .find(|r| r.kind == RecordKind::Caa && r.value.contains(" issue "))
        .unwrap();
    assert!(present(
        issue,
        &[format!("0 issue \"letsencrypt.org; accounturi={ACCT}\"")]
    ));
    assert!(
        !present(issue, &["0 issue \"letsencrypt.org\"".into()]),
        "without accounturi any account of Let's Encrypt may issue"
    );
    assert!(!present(
        issue,
        &["0 issue \"letsencrypt.org; accounturi=https://acme-v02.api.letsencrypt.org/acme/acct/999\"".into()]
    ));
}

/// TESTREVIEW27 (cert_setup_tests.rs:64): under CAA every `issue` record authorises its CA, so
/// our record beside `0 issue "letsencrypt.org"` (any account of Let's Encrypt) or another CA's
/// is no lock, and `cert setup` must not say ok; the checklist names the extra record. An
/// `issuewild` of another CA does not touch the `issue` check (it has its own), and an empty
/// issuer (`;`, nobody) is no extra one.
#[test]
fn an_extra_caa_issuer_is_not_ok() {
    let r = expected_records(&["s3.azlin.io".to_string()], &names()[..1], ZONE, ACCT);
    let issue = r
        .iter()
        .find(|r| r.kind == RecordKind::Caa && r.value.contains(" issue "))
        .unwrap();
    let ours = format!("0 issue \"letsencrypt.org; accounturi={ACCT}\"");
    assert!(present(issue, std::slice::from_ref(&ours)));
    for extra in [
        "0 issue \"letsencrypt.org\"",
        "0 issue \"digicert.com\"",
        "128 issue \"sectigo.com; validationmethods=dns-01\"",
    ] {
        let answers = vec![ours.clone(), extra.to_string()];
        assert!(
            !present(issue, &answers),
            "{extra} beside ours counted as ok"
        );
        assert_eq!(other_issuers(issue, &answers), vec![extra.to_string()]);
    }
    // another tag or nobody: still ours alone
    for harmless in [
        "0 issuewild \"digicert.com\"",
        "0 iodef \"mailto:ops@azlin.io\"",
        "0 issue \";\"",
    ] {
        let answers = vec![ours.clone(), harmless.to_string()];
        assert!(
            present(issue, &answers),
            "{harmless} counted as another issuer"
        );
    }
    // the checklist names it
    let answers = vec![ours.clone(), "0 issue \"digicert.com\"".to_string()];
    let doc = SetupDoc {
        env: "trial".into(),
        directory: "https://acme-v02.api.letsencrypt.org/directory".into(),
        account_url: ACCT.into(),
        zone: ZONE.into(),
        resolver: DOH.into(),
        domains: vec!["s3.azlin.io".into()],
        secrets: vec![],
        all_ok: false,
        enabled: false,
        checks: vec![Check {
            record: issue.clone(),
            ok: present(issue, &answers),
            seen: answers,
        }],
    };
    let text = setup_text(&doc);
    assert!(text.contains("MISSING"), "{text}");
    assert!(
        text.contains("another issuer is allowed too, remove: 0 issue \"digicert.com\""),
        "{text}"
    );
}

#[test]
fn the_checklist_says_what_is_missing_and_switches_nothing_on_until_all_is_there() {
    let records = expected_records(&["s3.azlin.io".to_string()], &names()[..1], ZONE, ACCT);
    let checks: Vec<Check> = records
        .into_iter()
        .map(|record| Check {
            ok: record.kind == RecordKind::Caa,
            seen: Vec::new(),
            record,
        })
        .collect();
    let doc = SetupDoc {
        env: "trial".into(),
        directory: "https://acme-v02.api.letsencrypt.org/directory".into(),
        account_url: ACCT.into(),
        zone: ZONE.into(),
        resolver: DOH.into(),
        domains: vec!["s3.azlin.io".into()],
        secrets: vec![
            ("acme_account_key".into(), true),
            ("challenge_zone_token".into(), false),
        ],
        all_ok: false,
        enabled: false,
        checks,
    };
    let text = setup_text(&doc);
    assert!(text.contains("MISSING"), "{text}");
    assert!(text.contains("_acme-challenge.n1.s3.azlin.io"), "{text}");
    assert!(text.contains("challenge_zone_token"), "{text}");
    assert!(!text.contains("--enable`: done"), "{text}");
    assert!(text.contains("azctl cert setup --enable"), "{text}");
    assert_eq!(
        enable_value(&["s3.azlin.io".into(), "azlin-dns-failover.com".into()]),
        "s3.azlin.io,azlin-dns-failover.com"
    );
}

/// TESTREVIEW27 (cert_setup_tests.rs:92): the decision `cert setup` runs before it writes
/// `tls_domains`: a record DNS does not answer as ours, a secret that is missing, a dry run, no
/// `--enable` or a renewal on already each write nothing; everything in place and asked writes it.
#[test]
fn nothing_switches_the_renewal_on_until_every_record_and_secret_is_there() {
    let records = expected_records(&["s3.azlin.io".to_string()], &names()[..1], ZONE, ACCT);
    let checks = |missing: Option<RecordKind>| -> Vec<Check> {
        records
            .iter()
            .map(|r| Check {
                ok: Some(r.kind) != missing,
                seen: Vec::new(),
                record: r.clone(),
            })
            .collect()
    };
    let secrets = |set: bool| {
        vec![
            ("acme_account_key".to_string(), true),
            ("challenge_zone_token".to_string(), set),
        ]
    };
    assert!(all_in_place(&checks(None), &secrets(true)));
    for (name, ok) in [
        (
            "a CAA record missing",
            all_in_place(&checks(Some(RecordKind::Caa)), &secrets(true)),
        ),
        (
            "a challenge CNAME missing",
            all_in_place(&checks(Some(RecordKind::Cname)), &secrets(true)),
        ),
        (
            "a secret missing",
            all_in_place(&checks(None), &secrets(false)),
        ),
    ] {
        assert!(!ok, "{name}");
        assert!(
            !switches_on(true, ok, false, false),
            "{name} switched it on"
        );
    }
    assert!(switches_on(true, true, false, false), "in place and asked");
    assert!(!switches_on(true, true, false, true), "a dry run");
    assert!(!switches_on(false, true, false, false), "not asked");
    assert!(!switches_on(true, true, true, false), "on already");
}

/// AR3-2 N-4 (`cert_setup.rs:349`) and REVIEW28 C2-20: `cert setup --enable` read the failover
/// domain with `.ok()` and the blocks with `unwrap_or_default()`, then wrote the nodes'
/// `tls_domains` from what it read: a read that failed once dropped the failover domain from the
/// renewal list (or left a block's challenge CNAME out of the checks). A read that fails stops the
/// run, before the ACME account is touched and before anything is written.
#[test]
fn x_ar3_n4_c2_20_cert_setup_stops_when_a_read_it_decides_on_fails() {
    // each table the run decides on, made a view that does not read (an integer overflow where
    // the run looks: the column its query uses)
    for (table, columns) in [
        (
            "node_config",
            "abs(-9223372036854775807 - 1) as key, '' as value",
        ),
        ("blocks", "abs(-9223372036854775807 - 1) as id, '' as name"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
            ctl.apply_schema().await.unwrap();
            for sql in [
                format!("drop table {table}"),
                format!("create view {table} as select {columns}"),
            ] {
                ctl.client.execute(&sql, vec![]).await.unwrap();
            }
            let opts = SetupOpts {
                zone: Some("challenge.test".to_string()),
                directory: Some("http://127.0.0.1:1/directory".to_string()),
                enable: true,
                ..SetupOpts::default()
            };
            let e = setup(&CtlConfig::default(), "trial", &ctl, opts)
                .await
                .expect_err("N-4/C2-20: a read that failed was taken for an empty answer");
            assert!(format!("{e:#}").contains("overflow"), "{table}: {e:#}");
            assert!(
                super::super::keychain::get("trial/acme-account").is_none(),
                "{table}: the ACME account key was made after the failed read"
            );
        });
    }
}
