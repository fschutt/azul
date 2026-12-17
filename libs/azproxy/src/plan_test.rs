use azul_storage::testing::TempDir;

use super::*;

fn store(dir: &TempDir) -> Store {
    Store::new(dir.path().join("site"))
}

fn sample() -> Plan {
    Plan {
        mode: Mode::Staged,
        rollout: Some(Rollout { new: [0xaa; 32], old: Some([0xbb; 32]), percent: 5, issued: 1_800_000_000 }),
        grants: vec![Grant { root: [1; 32], token: token_hash("a.example.org", "one"), until: 1_800_003_600 }, Grant { root: [2; 32], token: token_hash("a.example.org", "two"), until: 1_800_007_200 }],
    }
}

#[test]
fn a_plan_is_written_the_one_way_and_reads_back() {
    let plan = sample();
    let text = plan.to_text();
    assert!(text.starts_with("azproxy-plan 1\nmode staged\nrollout "), "{text}");
    assert!(text.contains(&format!("rollout {} {} 5 1800000000\n", "aa".repeat(32), "bb".repeat(32))), "{text}");
    assert_eq!(text.lines().filter(|line| line.starts_with("grant ")).count(), 2);
    assert_eq!(Plan::parse(&text).unwrap(), plan);
    assert_eq!(Plan::parse(&Plan::default().to_text()).unwrap(), Plan::default());
    assert_eq!(Plan::default().to_text(), "azproxy-plan 1\nmode auto\n");
    let first_release = Plan { mode: Mode::Staged, rollout: Some(Rollout { new: [3; 32], old: None, percent: 100, issued: 7 }), grants: Vec::new() };
    assert!(first_release.to_text().contains(&format!("rollout {} - 100 7\n", "03".repeat(32))));
    assert_eq!(Plan::parse(&first_release.to_text()).unwrap(), first_release);
}

#[test]
fn a_plan_file_that_is_not_what_the_program_writes_is_refused_with_a_sentence() {
    let good = sample().to_text();
    let new = "aa".repeat(32);
    let old = "bb".repeat(32);
    let cases = [
        good.replace("azproxy-plan 1", "azproxy-plan 2"),
        good.replacen("mode staged\n", "", 1),
        good.replace("mode staged\n", "mode staged\nmode auto\n"),
        good.replace("mode staged", "mode paused"),
        good.replace(" 5 1800000000", " 101 1800000000"),
        good.replace(" 5 1800000000", " five 1800000000"),
        good.replace(&format!("{old} 5"), &format!("{new} 5")),
        good.replace(&format!(" {old} 5"), " - 5"),
        good.replace(&new, &"AA".repeat(32)),
        good.replace(&new, &"aa".repeat(31)),
        good.replace("mode staged\nrollout", "rollout"),
        format!("{good}extra line\n"),
        format!("{good} "),
        good.replace("mode staged", "mode  staged"),
        good.replace("\n", "\r\n"),
    ];
    for text in cases {
        assert_eq!(Plan::parse(&text).unwrap_err().code, "plan-file", "{text}");
    }
    let nine: String = (0..=MAX_GRANTS).map(|at| format!("grant {} {} {}\n", "01".repeat(32), "02".repeat(48), 100 + at)).collect();
    assert_eq!(Plan::parse(&format!("azproxy-plan 1\nmode auto\n{nine}")).unwrap_err().code, "plan-file", "more than the most grants");
    assert_eq!(Plan::parse(&"x".repeat(MAX_PLAN_BYTES + 1)).unwrap_err().code, "plan-file");
}

#[test]
fn the_plan_of_a_site_is_the_default_until_a_record_changes_it_and_a_change_that_fails_writes_nothing() {
    let dir = TempDir::new("azproxy-plan");
    let store = store(&dir);
    assert_eq!(Plan::load(&store).unwrap(), Plan::default());
    assert!(!store.plan_file().exists(), "reading makes no file");
    Plan::update(&store, |plan| {
        plan.mode = Mode::Staged;
        Ok(())
    })
    .unwrap();
    assert_eq!(Plan::load(&store).unwrap().mode, Mode::Staged);
    let refused = Plan::update(&store, |plan| -> Result<(), Failure> {
        plan.mode = Mode::Auto;
        Err(Failure::usage("no"))
    });
    assert!(refused.is_err());
    assert_eq!(Plan::load(&store).unwrap().mode, Mode::Staged, "a change that failed is not written");
    let kept = Plan::update(&store, |plan| {
        plan.grants = sample().grants;
        Ok(plan.grants.len())
    })
    .unwrap();
    assert_eq!((kept, Plan::load(&store).unwrap().grants.len(), Plan::load(&store).unwrap().mode), (2, 2, Mode::Staged), "a change keeps what it did not touch");
    std::fs::write(store.plan_file(), "azproxy-plan 1\nmode nonsense\n").unwrap();
    assert_eq!(Plan::load(&store).unwrap_err().code, "plan-file");
    assert_eq!(Plan::update(&store, |_| Ok(())).unwrap_err().code, "plan-file", "a damaged file is never written over");
}

#[test]
fn the_plan_names_each_version_it_needs_once() {
    let plan = sample();
    assert_eq!(plan.roots(), vec![[0xaa; 32], [0xbb; 32], [1; 32], [2; 32]]);
    assert!(plan.names(&[0xbb; 32]) && plan.names(&[2; 32]) && !plan.names(&[9; 32]));
    let same = Plan { grants: vec![Grant { root: [0xaa; 32], token: [0; HASH_BYTES], until: 5 }], ..sample() };
    assert_eq!(same.roots(), vec![[0xaa; 32], [0xbb; 32]], "a version that is named twice is one");
    assert!(Plan::default().roots().is_empty());
}

#[test]
fn a_token_hash_is_of_its_site_and_its_token_and_reveals_neither() {
    let hash = token_hash("a.example.org", "0123456789abcdef");
    assert_eq!(hash, token_hash("a.example.org", "0123456789abcdef"));
    assert_ne!(hash, token_hash("b.example.org", "0123456789abcdef"), "another site, another hash");
    assert_ne!(hash, token_hash("a.example.org", "0123456789abcdee"), "another token, another hash");
    assert_ne!(hash, [0u8; HASH_BYTES]);
    assert!(!hex(&hash).contains("0123456789abcdef"));
}

#[test]
fn the_status_says_the_mode_the_share_and_the_grants_and_no_token() {
    let dir = TempDir::new("azproxy-plan");
    let store = store(&dir);
    let lines = sample().describe(&store, 1_800_000_100);
    assert!(lines[0].starts_with("mode          staged"), "{lines:?}");
    assert!(lines[1].starts_with("rollout       5% of the visitors get a version that is not here yet"), "{lines:?}");
    assert!(lines[1].contains("the rest get a version that is not here yet") && lines[1].contains("record of 100 seconds ago"), "{lines:?}");
    assert!(lines[2].contains("2 grants, 2 still open") && lines[2].contains("the last ends in 118 minutes"), "{lines:?}");
    let all = lines.join("\n");
    for grant in &sample().grants {
        assert!(!all.contains(&hex(&grant.token)), "the status shows no token and no hash of one");
    }
    assert_eq!(Plan::default().describe(&store, 5), ["mode          auto: a new verified file goes live at once"]);
    let release = Plan { mode: Mode::Staged, rollout: Some(Rollout { new: [3; 32], old: None, percent: 100, issued: 1_800_000_000 }), grants: Vec::new() };
    assert!(release.describe(&store, 1_800_000_001)[1].starts_with("rollout       everyone gets"), "{:?}", release.describe(&store, 1_800_000_001));
    let back = Plan { rollout: Some(Rollout { percent: 0, ..sample().rollout.unwrap() }), ..sample() };
    assert!(back.describe(&store, 1_800_000_100)[1].contains("0% for"), "{:?}", back.describe(&store, 1_800_000_100));
}

#[cfg(unix)]
#[test]
fn the_plan_lock_and_the_folders_of_the_store_are_private_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_plan_lock_and_the_folders_of_the_store_are_private_under_umask_002",
        |base| {
            let store = Store::new(base.join("site"));
            Plan::update(&store, |plan| {
                plan.mode = Mode::Staged;
                Ok(())
            })
            .unwrap();
            assert_eq!(mode_bits(&store.plan_lock_file()), 0o600, "the plan lock");
            assert_eq!(mode_bits(&store.state_dir()), 0o700, "the state folder");
            assert_eq!(mode_bits(&base.join("site")), 0o700, "the root of the store");
        },
    );
}
