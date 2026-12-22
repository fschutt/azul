//! ARCH29 9.11 (ARCH31-4R): the truth table of the leader's restore loop, every point of the product, the properties it is
//! written to keep, and what the node signs. The cells below are generated from the executable spec `truth.py` of the lane
//! (it asserts the same invariants over the same product before it writes them). Each test names the property (P-A, P-B, P-C
//! of the module's text) and the architecture section that keeps it (`planning/architecture.md`).

use super::*;
use crate::keys::Seed;
use crate::nodesig::{NodeSigned, Refused};
use crate::units::UnixSecs;

/// (age, replica, latch) -> action: 3 ages x 4 replicas x 4 latch values = 48 points (the brief's 36 cells are
/// 3 x 4 x {none, running, terminal}, the terminal cell spelled by its two kinds).
const CELLS: [(Age, Replica, Latch, Action); 48] = [
    (Age::Reach, Replica::Not, Latch::None, Action::Run),
    (Age::Reach, Replica::Not, Latch::Running, Action::Run),
    (
        Age::Reach,
        Replica::Not,
        Latch::Done,
        Action::Tell(Why::NoAnswers),
    ),
    (
        Age::Reach,
        Replica::Not,
        Latch::Failed,
        Action::Tell(Why::NoAnswers),
    ),
    (Age::Reach, Replica::Partly, Latch::None, Action::Run),
    (Age::Reach, Replica::Partly, Latch::Running, Action::Run),
    (
        Age::Reach,
        Replica::Partly,
        Latch::Done,
        Action::Tell(Why::EndedInPart),
    ),
    (
        Age::Reach,
        Replica::Partly,
        Latch::Failed,
        Action::Tell(Why::EndedInPart),
    ),
    (
        Age::Reach,
        Replica::Whole,
        Latch::None,
        Action::Report(Ends::Done),
    ),
    (
        Age::Reach,
        Replica::Whole,
        Latch::Running,
        Action::Report(Ends::Done),
    ),
    (Age::Reach, Replica::Whole, Latch::Done, Action::Leave),
    (
        Age::Reach,
        Replica::Whole,
        Latch::Failed,
        Action::Tell(Why::Contradicts),
    ),
    (
        Age::Reach,
        Replica::Failed,
        Latch::None,
        Action::Report(Ends::Failed),
    ),
    (
        Age::Reach,
        Replica::Failed,
        Latch::Running,
        Action::Report(Ends::Failed),
    ),
    (
        Age::Reach,
        Replica::Failed,
        Latch::Done,
        Action::Tell(Why::Contradicts),
    ),
    (Age::Reach, Replica::Failed, Latch::Failed, Action::Leave),
    (Age::Within, Replica::Not, Latch::None, Action::Run),
    (
        Age::Within,
        Replica::Not,
        Latch::Running,
        Action::Tell(Why::Unreported),
    ),
    (
        Age::Within,
        Replica::Not,
        Latch::Done,
        Action::Tell(Why::NoAnswers),
    ),
    (
        Age::Within,
        Replica::Not,
        Latch::Failed,
        Action::Tell(Why::NoAnswers),
    ),
    (Age::Within, Replica::Partly, Latch::None, Action::Run),
    (Age::Within, Replica::Partly, Latch::Running, Action::Run),
    (
        Age::Within,
        Replica::Partly,
        Latch::Done,
        Action::Tell(Why::EndedInPart),
    ),
    (
        Age::Within,
        Replica::Partly,
        Latch::Failed,
        Action::Tell(Why::EndedInPart),
    ),
    (
        Age::Within,
        Replica::Whole,
        Latch::None,
        Action::Report(Ends::Done),
    ),
    (
        Age::Within,
        Replica::Whole,
        Latch::Running,
        Action::Report(Ends::Done),
    ),
    (Age::Within, Replica::Whole, Latch::Done, Action::Leave),
    (
        Age::Within,
        Replica::Whole,
        Latch::Failed,
        Action::Tell(Why::Contradicts),
    ),
    (
        Age::Within,
        Replica::Failed,
        Latch::None,
        Action::Report(Ends::Failed),
    ),
    (
        Age::Within,
        Replica::Failed,
        Latch::Running,
        Action::Report(Ends::Failed),
    ),
    (
        Age::Within,
        Replica::Failed,
        Latch::Done,
        Action::Tell(Why::Contradicts),
    ),
    (Age::Within, Replica::Failed, Latch::Failed, Action::Leave),
    (
        Age::Past,
        Replica::Not,
        Latch::None,
        Action::Tell(Why::Unreported),
    ),
    (
        Age::Past,
        Replica::Not,
        Latch::Running,
        Action::Tell(Why::Unreported),
    ),
    (
        Age::Past,
        Replica::Not,
        Latch::Done,
        Action::Tell(Why::NoAnswers),
    ),
    (
        Age::Past,
        Replica::Not,
        Latch::Failed,
        Action::Tell(Why::NoAnswers),
    ),
    (
        Age::Past,
        Replica::Partly,
        Latch::None,
        Action::Tell(Why::HalfDone),
    ),
    (
        Age::Past,
        Replica::Partly,
        Latch::Running,
        Action::Tell(Why::HalfDone),
    ),
    (
        Age::Past,
        Replica::Partly,
        Latch::Done,
        Action::Tell(Why::EndedInPart),
    ),
    (
        Age::Past,
        Replica::Partly,
        Latch::Failed,
        Action::Tell(Why::EndedInPart),
    ),
    (
        Age::Past,
        Replica::Whole,
        Latch::None,
        Action::Report(Ends::Done),
    ),
    (
        Age::Past,
        Replica::Whole,
        Latch::Running,
        Action::Report(Ends::Done),
    ),
    (Age::Past, Replica::Whole, Latch::Done, Action::Leave),
    (
        Age::Past,
        Replica::Whole,
        Latch::Failed,
        Action::Tell(Why::Contradicts),
    ),
    (
        Age::Past,
        Replica::Failed,
        Latch::None,
        Action::Report(Ends::Failed),
    ),
    (
        Age::Past,
        Replica::Failed,
        Latch::Running,
        Action::Report(Ends::Failed),
    ),
    (
        Age::Past,
        Replica::Failed,
        Latch::Done,
        Action::Tell(Why::Contradicts),
    ),
    (Age::Past, Replica::Failed, Latch::Failed, Action::Leave),
];

/// P-A (2.17 "What a restore re-anchors", S43): every point of the table decides as ARCH29 9.11.2 says.
#[test]
fn every_point_of_the_table_decides_as_the_section_says() {
    for (age, replica, latch, want) in CELLS {
        assert_eq!(
            decide(age, replica, latch),
            want,
            "age {age:?}, replica {replica:?}, latch {latch:?}"
        );
    }
}

/// The table is the whole product: each (age, replica, latch) once, none missing, none twice.
#[test]
fn the_table_is_the_whole_product_once() {
    let mut seen = std::collections::BTreeSet::new();
    for (age, replica, latch, _) in CELLS {
        assert!(
            seen.insert((age, replica, latch)),
            "{age:?} {replica:?} {latch:?} twice"
        );
    }
    assert_eq!(
        seen.len(),
        Age::ALL.len() * Replica::ALL.len() * Latch::ALL.len()
    );
}

/// P-A (2.17): a latch that says `running` decides as no latch, except where a leader's begun request has lost its answers
/// (`Not` outside the reach: told) - the leader that started is no reason to run it again or to leave it.
#[test]
fn a_running_latch_decides_as_no_latch_except_for_a_begun_request_that_lost_its_answers() {
    for age in Age::ALL {
        for replica in Replica::ALL {
            let same = decide(age, replica, Latch::Running) == decide(age, replica, Latch::None);
            assert!(
                same || (replica, age) == (Replica::Not, Age::Within),
                "age {age:?}, replica {replica:?}"
            );
        }
    }
    assert_eq!(decide(Age::Within, Replica::Not, Latch::None), Action::Run);
    assert_eq!(
        decide(Age::Within, Replica::Not, Latch::Running),
        Action::Tell(Why::Unreported)
    );
}

/// P-A (2.17, S43): a run is proposed only for a request nothing ended whose pages this replica did not all apply; a
/// request the replica knows nothing of runs inside the six days, and one a leader began only inside the reach; half of one
/// resumes up to the six days. An ended request is never run again, whatever the replica says.
#[test]
fn a_run_needs_no_end_and_never_goes_past_the_six_days() {
    for age in Age::ALL {
        for replica in Replica::ALL {
            for latch in Latch::ALL {
                if decide(age, replica, latch) != Action::Run {
                    continue;
                }
                assert!(
                    !latch.ended(),
                    "{age:?} {replica:?} {latch:?}: an ended request runs again"
                );
                assert!(
                    matches!(replica, Replica::Not | Replica::Partly),
                    "{age:?} {replica:?} {latch:?}: a request the replica applied runs again"
                );
                assert!(
                    age != Age::Past,
                    "{age:?} {replica:?} {latch:?}: a run past the answers' memory"
                );
                assert!(
                    !(replica == Replica::Not && latch == Latch::Running && age != Age::Reach),
                    "{age:?} {replica:?} {latch:?}: a begun request whose answers are gone runs outside the reach"
                );
            }
        }
    }
}

/// P-C (4.1 "Node-written rows are signed by the node"): a report is what the replica proves (`done` for a whole chain,
/// `failed` for a failed page) for a request no latch ended; never an order, never written over a latched end.
#[test]
fn a_report_is_the_replicas_truth_for_a_request_no_latch_ended() {
    for age in Age::ALL {
        for replica in Replica::ALL {
            for latch in Latch::ALL {
                let Action::Report(ends) = decide(age, replica, latch) else {
                    continue;
                };
                assert!(
                    !latch.ended(),
                    "{age:?} {replica:?} {latch:?}: a report over a latched end"
                );
                let want = match replica {
                    Replica::Whole => Ends::Done,
                    Replica::Failed => Ends::Failed,
                    other => {
                        panic!("{age:?} {other:?} {latch:?}: a report without a chain that ended")
                    }
                };
                assert_eq!(ends, want, "{age:?} {replica:?} {latch:?}");
            }
        }
    }
}

/// An ended request is never run or reported again: `Leave` for the agreeing replica, a telling for the rest.
#[test]
fn a_latched_end_is_left_or_told_and_never_acted_on() {
    for age in Age::ALL {
        for replica in Replica::ALL {
            for latch in [Latch::Done, Latch::Failed] {
                assert!(
                    matches!(decide(age, replica, latch), Action::Leave | Action::Tell(_)),
                    "{age:?} {replica:?} {latch:?}"
                );
            }
        }
    }
}

/// What the replica proves does not depend on the request's age; only the four rows that rest on a replica that knows
/// nothing, or half, do.
#[test]
fn only_the_cells_of_a_replica_that_knows_nothing_or_half_depend_on_age() {
    let mut depends = Vec::new();
    for replica in Replica::ALL {
        for latch in Latch::ALL {
            let first = decide(Age::ALL[0], replica, latch);
            if Age::ALL.iter().any(|a| decide(*a, replica, latch) != first) {
                depends.push((replica, latch));
            }
        }
    }
    assert_eq!(
        depends,
        [
            (Replica::Not, Latch::None),
            (Replica::Not, Latch::Running),
            (Replica::Partly, Latch::None),
            (Replica::Partly, Latch::Running),
        ]
    );
}

/// The older the request, the less is run: nothing past the answers' memory, and inside the six days only what is not a
/// begun request that lost its answers.
#[test]
fn the_runs_shrink_with_age() {
    let runs = |age: Age| -> Vec<(Replica, Latch)> {
        let mut v = Vec::new();
        for replica in Replica::ALL {
            for latch in Latch::ALL {
                if decide(age, replica, latch) == Action::Run {
                    v.push((replica, latch));
                }
            }
        }
        v
    };
    assert!(runs(Age::Past).is_empty());
    let (within, reach) = (runs(Age::Within), runs(Age::Reach));
    assert!(within.iter().all(|c| reach.contains(c)) && within.len() < reach.len());
}

/// Five reasons to tell, three of them open the page (the cells that leave a half-done or false restore behind), and every
/// reason is reachable.
#[test]
fn the_tellings_are_five_reasons_and_three_are_paged() {
    let mut why = std::collections::BTreeSet::new();
    for (_, _, _, action) in CELLS {
        if let Action::Tell(w) = action {
            why.insert(w);
        }
    }
    assert_eq!(why.into_iter().collect::<Vec<_>>(), Why::ALL.to_vec());
    let paged: Vec<Why> = Why::ALL.into_iter().filter(|w| w.paged()).collect();
    assert_eq!(paged, [Why::EndedInPart, Why::HalfDone, Why::Contradicts]);
}

// ---- what the node signs -------------------------------------------------------------------------------------------

fn pubkey(seed: &Seed) -> String {
    crate::b64(seed.identity().verifying_key().as_bytes())
}

fn request() -> Request {
    Request {
        id: "r_0123456789abcdefghijklmnop".into(),
        bucket: "d-abc".into(),
        prefix: "docs/".into(),
        as_of: 1_790_000_000,
        requested_at: crate::units::UnixSecs::new(1_790_000_100),
    }
}

fn report(node: u64) -> RestoreReport {
    RestoreReport {
        node_id: node,
        request_id: request().id,
        digest: request_digest(&request()),
        status: ReportStatus::Done,
        done_at: Some(UnixSecs::new(1_790_000_200)),
        objects: Some(42),
        error: None,
    }
}

/// P-C (4.1): the signature covers every field of the report: flipping any one of the seven makes it fail.
#[test]
fn each_field_of_the_report_is_bound_by_the_signature() {
    let seed = Seed([7; 32]);
    let key = pubkey(&seed);
    let signed = NodeSigned::sign(report(2), &seed);
    let sig = signed.sig().to_string();
    assert_eq!(
        signed.verify(2, &key),
        Ok(report(2)),
        "the untouched report verifies"
    );
    let flips: Vec<(&str, RestoreReport)> = vec![
        (
            "request id",
            RestoreReport {
                request_id: "r_other".into(),
                ..report(2)
            },
        ),
        (
            "digest",
            RestoreReport {
                digest: request_digest(&Request {
                    prefix: "other/".into(),
                    ..request()
                }),
                ..report(2)
            },
        ),
        (
            "status",
            RestoreReport {
                status: ReportStatus::Failed,
                ..report(2)
            },
        ),
        (
            "done_at",
            RestoreReport {
                done_at: Some(UnixSecs::new(1_790_000_201)),
                ..report(2)
            },
        ),
        (
            "objects",
            RestoreReport {
                objects: Some(43),
                ..report(2)
            },
        ),
        (
            "error",
            RestoreReport {
                error: Some("x".into()),
                ..report(2)
            },
        ),
        (
            "done_at to none",
            RestoreReport {
                done_at: None,
                ..report(2)
            },
        ),
    ];
    for (what, flipped) in flips {
        assert_eq!(
            NodeSigned::new(flipped, sig.clone()).verify(2, &key),
            Err(Refused::BadSignature),
            "a report with another {what} verified"
        );
    }
}

/// P-C (4.1): node 2 signing for node 3 is no word of node 3's, and node 3 naming itself under node 2's key is none of node
/// 2's.
#[test]
fn a_report_of_another_node_is_refused() {
    let (two, three) = (Seed([2; 32]), Seed([3; 32]));
    let by_three = NodeSigned::sign(report(3), &three);
    assert_eq!(by_three.clone().verify(3, &pubkey(&three)), Ok(report(3)));
    assert_eq!(
        by_three.verify(3, &pubkey(&two)),
        Err(Refused::BadSignature)
    );
    let forged = NodeSigned::sign(report(3), &two);
    assert_eq!(
        forged.clone().verify(2, &pubkey(&two)),
        Err(Refused::NamesAnotherNode)
    );
    assert_eq!(
        forged.verify(3, &pubkey(&three)),
        Err(Refused::BadSignature)
    );
}

/// P-C (4.1): the domain tag keeps three signatures apart: a signature over a request (`restore_requests`) is no report, a
/// signature over a report no request, and a latch row's message is neither.
#[test]
fn a_report_a_request_and_a_latch_row_are_three_messages() {
    let seed = Seed([9; 32]);
    let rq = request();
    let as_request = crate::keys::ed::sign_b64(&seed.identity(), &rq.msg());
    assert!(
        NodeSigned::new(report(2), as_request)
            .verify(2, &pubkey(&seed))
            .is_err(),
        "a signature of the request read as a report"
    );
    let rp = report(2);
    let as_report = NodeSigned::sign(rp.clone(), &seed).sig().to_string();
    assert!(
        crate::keys::ed::verify_b64(&pubkey(&seed), &rq.msg(), &as_report).is_err(),
        "a signature of a report read as a request"
    );
    let outcome = Outcome {
        request_id: rq.id.clone(),
        status: ReportStatus::Done,
        done_at: rp.done_at,
        objects: rp.objects,
        error: None,
        node_id: 2,
        report_sig: as_report.clone(),
        latched_at: UnixSecs::new(1_790_000_300),
        sig: None,
    };
    assert_ne!(outcome_msg(&outcome, &request_digest(&rq)), rp.message());
    assert_ne!(outcome_msg(&outcome, &request_digest(&rq)), rq.msg());
}

/// P-C: the latch row's message binds the request's digest and the node's own signature: a row moved to another request, or
/// with another evidence, is another message.
#[test]
fn a_latch_row_binds_its_request_and_its_evidence() {
    let rq = request();
    let base = Outcome {
        request_id: rq.id.clone(),
        status: ReportStatus::Done,
        done_at: Some(UnixSecs::new(1)),
        objects: Some(2),
        error: None,
        node_id: 2,
        report_sig: "evidence".into(),
        latched_at: UnixSecs::new(3),
        sig: None,
    };
    let digest = request_digest(&rq);
    let want = outcome_msg(&base, &digest);
    assert_ne!(
        want,
        outcome_msg(
            &base,
            &request_digest(&Request {
                as_of: 1,
                ..rq.clone()
            })
        ),
        "the digest"
    );
    assert_ne!(
        want,
        outcome_msg(
            &Outcome {
                report_sig: "other".into(),
                ..base.clone()
            },
            &digest
        ),
        "the evidence"
    );
    assert_ne!(
        want,
        outcome_msg(
            &Outcome {
                request_id: "r_x".into(),
                ..base.clone()
            },
            &digest
        ),
        "the request id"
    );
    assert_ne!(
        want,
        outcome_msg(
            &Outcome {
                node_id: 3,
                ..base.clone()
            },
            &digest
        ),
        "the node"
    );
    assert_ne!(
        want,
        outcome_msg(
            &Outcome {
                status: ReportStatus::Failed,
                ..base.clone()
            },
            &digest
        ),
        "the status"
    );
    assert_ne!(
        want,
        outcome_msg(
            &Outcome {
                latched_at: UnixSecs::new(4),
                ..base
            },
            &digest
        ),
        "the latch time"
    );
}

/// The statuses a report can say are the three a latch row can hold, and only `done` and `failed` end a request.
#[test]
fn the_report_statuses_are_the_latch_statuses() {
    for s in [
        ReportStatus::Running,
        ReportStatus::Done,
        ReportStatus::Failed,
    ] {
        assert_eq!(ReportStatus::parse(s.as_str()), Some(s));
        assert!(LATCH_STATUSES.contains(&format!("'{}'", s.as_str())));
        assert_eq!(s.terminal(), s.latch().ended());
    }
    assert_eq!(ReportStatus::parse("queued"), None);
    assert_eq!(ReportStatus::parse("refused"), None);
    assert_eq!(ReportStatus::parse("DONE"), None);
}

/// P-B (ARCH29 9.11.5): the page statement has a mark for every argument in the order of its text for every way it is called - the
/// leader's by the database's clock, the token server's tick by a bound one, with and without a cursor and blocks - and the bound clock
/// is the Worker's three times (the age, the floor of the window, and without a cursor the bound of the first page) and the database's
/// clock in SQL nowhere.
#[test]
fn the_page_statement_has_a_mark_for_every_argument_whatever_clock_cuts_it() {
    use crate::hrana::Value;
    let cursor = Position {
        stamp: Value::Integer(500),
        kind: "text".into(),
        id_prefix: b"r_1".to_vec(),
    };
    let at = Value::Integer(1_000);
    for blocks in [None, Some(&[1i64, 2][..])] {
        for after in [None, Some(&cursor)] {
            let by_db = page_stmt(blocks, after, PageClock::Database);
            let by_bound = page_stmt(blocks, after, PageClock::Bound(UnixSecs::new(1_000)));
            let cursor_marks = if after.is_some() { 4 } else { 0 };
            let block_marks = blocks.map_or(0, <[i64]>::len);
            assert_eq!(
                by_db.sql.matches('?').count(),
                by_db.args.len(),
                "{blocks:?} {after:?}"
            );
            assert_eq!(
                by_db.args.len(),
                cursor_marks + block_marks,
                "the database's clock binds nothing"
            );
            assert_eq!(
                by_bound.sql.matches('?').count(),
                by_bound.args.len(),
                "{blocks:?} {after:?}"
            );
            let clock_marks = if after.is_some() { 2 } else { 3 };
            assert_eq!(
                by_bound.args.len(),
                clock_marks + cursor_marks + block_marks
            );
            assert!(
                by_bound.args.iter().take(2).all(|v| *v == at),
                "the age and the floor of the window are the first two marks of the text"
            );
            if after.is_none() {
                assert_eq!(
                    by_bound.args.get(2),
                    Some(&at),
                    "the bound of the first page"
                );
            }
            assert!(by_db.sql.contains(crate::control::DB_NOW_SQL));
            assert!(
                !by_bound.sql.contains(crate::control::DB_NOW_SQL),
                "the bound clock reads the database's clock nowhere"
            );
        }
    }
}

/// P-C (4.1): the report's MESSAGE - the bytes the node signs - begins with its domain tag and carries every field. The signature test above flips a field and
/// asks `verify` to refuse, and for the node id `NodeSigned::verify` refuses by its own check of the claimed node, so a message without the node id would pass it;
/// this reads the message itself: the tag first (`restore_report`: no other table's record, built over the same fields, signs the same bytes), then each of the
/// seven fields, each of which changes the bytes when it changes.
#[test]
fn each_field_of_the_report_is_in_the_message_that_is_signed_after_its_domain_tag() {
    use crate::rowsig::Msg;
    assert_eq!(RestoreReport::TABLE, "restore_report");
    let base = report(2);
    let message = base.message();
    assert!(
        message.starts_with(&Msg::new(RestoreReport::TABLE).bytes()),
        "the domain tag comes first"
    );
    let flipped = [
        (
            "node id",
            RestoreReport {
                node_id: 3,
                ..base.clone()
            },
        ),
        (
            "request id",
            RestoreReport {
                request_id: "r_other".into(),
                ..base.clone()
            },
        ),
        (
            "digest",
            RestoreReport {
                digest: "0".repeat(base.digest.len()),
                ..base.clone()
            },
        ),
        (
            "status",
            RestoreReport {
                status: ReportStatus::Failed,
                ..base.clone()
            },
        ),
        (
            "done_at",
            RestoreReport {
                done_at: Some(UnixSecs::new(1_790_000_201)),
                ..base.clone()
            },
        ),
        (
            "objects",
            RestoreReport {
                objects: Some(43),
                ..base.clone()
            },
        ),
        (
            "error",
            RestoreReport {
                error: Some("x".into()),
                ..base.clone()
            },
        ),
    ];
    for (what, other) in flipped {
        assert_ne!(other.message(), message, "the {what} is not in the message");
    }
}

/// P-C (4.1, ARCH29 9.11.7): the matrix lists the leader's six report columns of `restore_requests` as unsigned and mutable - a node token writes them beside a signed
/// request, which is why nothing acts on them - and the latch table as a table a token master signs, the nodes read and no node writes; neither table is left out.
#[test]
fn the_matrix_lists_the_report_columns_and_the_latch_table() {
    use crate::authority::{Auth, Role, Verb, TABLES};
    let table = |name: &str| {
        TABLES
            .iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("{name} is no table of the matrix"))
    };
    let requests = table("restore_requests");
    for column in [
        "status",
        "done_at",
        "objects",
        "error",
        "report_node",
        "report_sig",
    ] {
        assert!(
            requests.mutable_unsigned.contains(&column),
            "the report column {column} is a node token's to write and is listed as such"
        );
    }
    let latch = table("restore_outcomes");
    assert_eq!(
        latch.auth,
        Auth::MasterSigned,
        "a token master signs a latch row"
    );
    assert!(
        latch.mutable_unsigned.is_empty(),
        "no column of a latch row is left unsigned"
    );
    assert_eq!(
        latch.verbs(Role::Node),
        Verb::READ,
        "the leader reads the latch"
    );
}
