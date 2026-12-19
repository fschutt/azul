use super::*;

fn quick() -> Classifier {
    Classifier::new(Mode::Quick, Limits::default())
}

#[test]
fn log2_fixed_is_exact_at_powers_of_two_and_close_between() {
    assert_eq!(log2_fixed(1), 0);
    assert_eq!(log2_fixed(2), 1 << 16);
    assert_eq!(log2_fixed(1024), 10 << 16);
    // log2(3) = 1.58496...: 103872.3 in 16 fraction bits; the squaring loop truncates.
    assert!((103_871..=103_873).contains(&log2_fixed(3)), "{}", log2_fixed(3));
    assert!(log2_fixed(u64::MAX) < 64 << 16);
    assert_eq!(log2_fixed(0), 0);
}

#[test]
fn a_hard_denied_text_is_denied_in_quick_mode_and_in_manual_mode() {
    for mode in [Mode::Quick, Mode::Manual] {
        let mut classifier = Classifier::new(mode, Limits::default());
        for text in [
            "DROP TABLE wp_users",
            "GRANT ALL ON *.* TO 'x'@'%'",
            "ALTER TABLE wp_posts ADD x INT",
            "CREATE USER 'x'@'%' IDENTIFIED BY 'y'",
            "SELECT * FROM wp_users INTO OUTFILE '/tmp/x'",
            "SELECT LOAD_FILE('/etc/passwd')",
            "LOAD DATA INFILE '/tmp/x' INTO TABLE t",
            "SELECT table_name FROM information_schema.tables",
            "SELECT * FROM `information_schema`.`columns`",
            "SELECT user, authentication_string FROM mysql.user",
            "SELECT * FROM performance_schema.threads",
            "SELECT SLEEP(5)",
            "SELECT BENCHMARK(1000000, MD5('a'))",
            "SELECT 1; DROP TABLE t",
            "SELECT /*! 1 */ 2",
        ] {
            let outcome = classifier.decide(Subject::Sql(text));
            assert!(matches!(outcome, Outcome::Decided(Decision { verdict: Verdict::Deny, source: Source::Hard(_), .. })), "{text}: {outcome:?}");
            assert!(!outcome.allowed());
        }
    }
}

#[test]
fn nothing_overrides_a_hard_rule() {
    let mut classifier = quick();
    assert!(!classifier.verdict(Subject::Sql("DROP TABLE t"), Verdict::Allow));
    assert!(!classifier.add_known(Subject::Sql("SELECT SLEEP(?)")));
    assert!(!classifier.decide(Subject::Sql("DROP TABLE t")).allowed());
    let seq = classifier.log().back().unwrap().seq;
    assert!(!classifier.mark_wrong(seq), "a hard deny is not marked as wrong");
}

#[test]
fn words_that_only_contain_a_banned_word_are_no_hard_deny() {
    let mut classifier = quick();
    for text in ["SELECT grant_id, dropped_at FROM mysql_sessions WHERE sleep_mode = 1", "SELECT * FROM wp_posts WHERE post_title = 'DROP TABLE x'"] {
        assert!(!matches!(classifier.decide(Subject::Sql(text)).decision().source, Source::Hard(_)), "{text}");
    }
}

#[test]
fn the_same_input_gives_the_same_decision() {
    let train = |classifier: &mut Classifier| {
        classifier.verdict(Subject::Sql("SELECT * FROM wp_posts WHERE ID = 1"), Verdict::Allow);
        classifier.verdict(Subject::Sql("SELECT option_value FROM wp_options WHERE option_name = 'x'"), Verdict::Allow);
        classifier.verdict(Subject::Sql("DELETE FROM wp_users WHERE 1 = 1"), Verdict::Deny);
    };
    let (mut a, mut b) = (quick(), quick());
    train(&mut a);
    train(&mut b);
    for text in ["SELECT post_title FROM wp_posts WHERE ID = 7", "DELETE FROM wp_users WHERE ID = 3", "UPDATE wp_options SET x = 1"] {
        let (one, two) = (a.decide(Subject::Sql(text)), b.decide(Subject::Sql(text)));
        assert_eq!(one, two, "{text}");
        assert_eq!(one, a.decide(Subject::Sql(text)), "{text}: a second call");
    }
}

#[test]
fn without_verdicts_unsure_is_deny() {
    let mut classifier = quick();
    let outcome = classifier.decide(Subject::Sql("SELECT * FROM wp_posts WHERE ID = 1"));
    assert_eq!(outcome.decision().source, Source::Counts);
    assert_eq!(outcome.decision().score, 0);
    assert!(!outcome.allowed());
}

#[test]
fn a_subject_without_a_seen_feature_stays_unsure_whatever_the_verdicts() {
    let mut classifier = quick();
    classifier.verdict(Subject::Sql("DELETE FROM wp_users WHERE ID = 1"), Verdict::Deny);
    let unseen = Subject::Function("render_block");
    assert_eq!(classifier.decide(unseen).decision().score, 0, "one deny verdict leans nothing unseen to allow");
    for i in 0..10 {
        classifier.verdict(Subject::Route { method: "GET", path: &format!("/page{i}") }, Verdict::Allow);
    }
    let outcome = classifier.decide(unseen);
    assert_eq!(outcome.decision().score, 0, "ten allow verdicts lean nothing unseen to allow");
    assert!(!outcome.allowed());
}

#[test]
fn a_verdict_moves_the_counts() {
    let mut classifier = quick();
    let probe = Subject::Sql("SELECT post_title FROM wp_posts WHERE ID = 9");
    classifier.verdict(Subject::Sql("DELETE FROM wp_users WHERE ID = 1"), Verdict::Deny);
    let before = classifier.decide(probe).decision().score;
    classifier.verdict(Subject::Sql("SELECT post_content FROM wp_posts WHERE ID = 2"), Verdict::Allow);
    let after = classifier.decide(probe).decision().score;
    assert!(after > before, "{before} -> {after}");
    assert!(classifier.decide(probe).allowed(), "a close template of an allowed one leans to allow");
    assert!(!classifier.decide(Subject::Sql("DELETE FROM wp_users WHERE ID = 5")).allowed());
}

#[test]
fn a_changed_verdict_takes_the_old_one_back_out_of_the_counts() {
    let mut once = quick();
    once.verdict(Subject::Function("wp_insert_post"), Verdict::Deny);
    let mut changed = quick();
    changed.verdict(Subject::Function("wp_insert_post"), Verdict::Allow);
    changed.verdict(Subject::Function("wp_insert_post"), Verdict::Deny);
    let probe = Subject::Function("wp_update_post");
    assert_eq!(once.decide(probe).decision().score, changed.decide(probe).decision().score);
}

#[test]
fn the_admins_verdict_decides_its_subject_in_both_modes() {
    for mode in [Mode::Quick, Mode::Manual] {
        let mut classifier = Classifier::new(mode, Limits::default());
        classifier.verdict(Subject::Route { method: "post", path: "/wp-login.php" }, Verdict::Allow);
        let outcome = classifier.decide(Subject::Route { method: "POST", path: "/wp-login.php" });
        assert_eq!(outcome, Outcome::Decided(Decision { verdict: Verdict::Allow, source: Source::Admin, score: 0, reason: "the admin's verdict".to_string() }));
    }
}

#[test]
fn in_manual_mode_nothing_is_decided_everything_is_proposed() {
    let mut classifier = Classifier::new(Mode::Manual, Limits::default());
    assert!(classifier.add_known(Subject::Sql("SELECT * FROM wp_posts WHERE ID = 1")));
    classifier.verdict(Subject::Sql("SELECT * FROM wp_terms WHERE term_id = 1"), Verdict::Allow);
    for subject in [Subject::Sql("SELECT * FROM wp_posts WHERE ID = 2"), Subject::Sql("SELECT * FROM wp_comments"), Subject::Function("get_header"), Subject::Route { method: "GET", path: "/feed" }] {
        let outcome = classifier.decide(subject);
        assert!(matches!(outcome, Outcome::Proposed(_)), "{subject:?}: {outcome:?}");
        assert!(!outcome.allowed(), "a proposal waits for the admin");
    }
    assert!(classifier.log().iter().filter(|line| line.key.starts_with("sql ") || line.key.starts_with("fn ") || line.key.starts_with("route ")).all(|line| line.proposed));
    classifier.set_mode(Mode::Quick);
    assert!(classifier.decide(Subject::Sql("SELECT * FROM wp_posts WHERE ID = 3")).allowed(), "the same scan prior decides in quick mode");
}

#[test]
fn a_scan_prior_is_known_good_by_template() {
    let mut classifier = quick();
    assert!(classifier.add_known(Subject::Sql("SELECT * FROM wp_posts WHERE ID = 0")));
    let outcome = classifier.decide(Subject::Sql("SELECT * FROM wp_posts WHERE ID = 12"));
    assert_eq!(outcome.decision().source, Source::Scan, "{outcome:?}");
    assert!(outcome.allowed());
}

#[test]
fn mark_as_wrong_flips_the_subject_and_counts_the_rate() {
    let mut classifier = quick();
    classifier.add_known(Subject::Sql("SELECT * FROM wp_users WHERE ID = 1"));
    assert!(classifier.decide(Subject::Sql("SELECT * FROM wp_users WHERE ID = 2")).allowed());
    classifier.decide(Subject::Function("wp_mail"));
    assert_eq!(classifier.wrong_per_mille(), Some(0));
    let seq = classifier.log().front().unwrap().seq;
    assert!(classifier.mark_wrong(seq));
    assert!(!classifier.mark_wrong(seq), "once");
    assert!(!classifier.mark_wrong(9_999), "an unknown line");
    let outcome = classifier.decide(Subject::Sql("SELECT * FROM wp_users WHERE ID = 3"));
    assert_eq!((outcome.decision().verdict, outcome.decision().source), (Verdict::Deny, Source::Admin));
    assert_eq!(classifier.wrong_per_mille(), Some(500));
}

#[test]
fn the_review_list_is_sorted_by_uncertainty() {
    let mut classifier = quick();
    for i in 0..6 {
        classifier.verdict(Subject::Function(&format!("render_block_{i}")), Verdict::Allow);
        classifier.verdict(Subject::Function(&format!("wp_set_password_{i}")), Verdict::Deny);
    }
    classifier.decide(Subject::Function("render_block_9"));
    classifier.decide(Subject::Function("wp_set_password_9"));
    classifier.decide(Subject::Function("unknown_thing"));
    let review = classifier.review(10);
    assert_eq!(review.len(), 3);
    assert_eq!(review[0].key, "fn unknown_thing", "{review:?}");
    assert!(review.windows(2).all(|pair| pair[0].decision.score.unsigned_abs() <= pair[1].decision.score.unsigned_abs()));
    assert_eq!(classifier.review(1).len(), 1);
}

#[test]
fn the_caps_drop_the_oldest() {
    let mut classifier = Classifier::new(Mode::Quick, Limits { max_counts: 10, max_log: 3, max_verdicts: 2, max_features: 4 });
    for i in 0..20 {
        classifier.verdict(Subject::Function(&format!("f{i}_a{i}_b{i}")), if i % 2 == 0 { Verdict::Allow } else { Verdict::Deny });
        classifier.decide(Subject::Function(&format!("g{i}")));
    }
    assert!(classifier.counts_len() <= 10);
    assert_eq!(classifier.log().len(), 3);
    assert_eq!(classifier.log().front().unwrap().key, "fn g17");
    // only the last two verdicts are kept
    assert_eq!(classifier.decide(Subject::Function("f19_a19_b19")).decision().source, Source::Admin);
    assert_ne!(classifier.decide(Subject::Function("f0_a0_b0")).decision().source, Source::Admin);
    assert_eq!(Limits { max_counts: 0, max_log: usize::MAX, max_verdicts: 0, max_features: 0 }.capped(), Limits { max_counts: 1, max_log: Limits::HARD.max_log, max_verdicts: 1, max_features: 1 });
}

#[test]
fn a_refused_text_is_logged_without_a_key() {
    let mut classifier = quick();
    let outcome = classifier.decide(Subject::Sql("SELECT @x"));
    assert!(matches!(outcome.decision().source, Source::Hard("AZ_DENIED_TOKENIZE")), "{outcome:?}");
    assert_eq!(classifier.log().back().unwrap().key, "");
}

#[test]
fn login_and_payment_forms_pick_manual_mode() {
    assert!(has_login_or_payment(b"<form><input TYPE=\"password\" name=pwd></form>"));
    assert!(has_login_or_payment(b"<script src=\"https://js.stripe.com/v3/\"></script>"));
    assert!(!has_login_or_payment(b"<form><input type=\"search\"></form>"));
    assert_eq!(default_mode(true), Mode::Manual);
    assert_eq!(default_mode(false), Mode::Quick);
}

#[test]
fn function_and_route_features_split_names_and_shapes() {
    assert_eq!(features("fn wp_insertPost", 16), vec!["f:wp_insertpost", "n:wp", "n:insert", "n:post"]);
    assert_eq!(features("route GET /p/12/a.php", 16), vec!["r:GET /p/12/a.php", "m:GET", "p:p", "p:##", "p:a.php", "e:php"]);
    assert_eq!(features("fn a_b_c", 2).len(), 2);
}
