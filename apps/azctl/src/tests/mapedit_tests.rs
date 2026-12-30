//! No azul types here: the cluster-map editor's words (what a layout survives and why, the
//! rules, the changes, the steps, the problems and refusals, the space, the preview, the
//! glossary, the facts a tile shows), its typed calls, and when it watches the moves.

use azctl::api::{
    Capacity, Change, DiskState, DiskTile, Edit, EditError, EditorDoc, Mark, MoveState, Preview,
    Problem, RebalanceDoc, RebalanceView, RuleChoice, ServerTile, Shape, StepLine, Survives,
    TestGap,
};

use super::*;
use crate::runner::Call;

const TB: u64 = 1_000_000_000_000;

/// A layout that survives a disk and a server, not a datacenter: 2 of 6 pieces per server.
fn three_servers() -> Survives {
    Survives {
        placeable: true,
        disk: true,
        server: true,
        dc: false,
        per_server: 2,
        per_dc: 6,
        loosened: false,
        disks: 36,
        servers: 3,
        dcs: 1,
    }
}

#[test]
fn the_protection_says_the_chunks_shape_from_the_protocol_and_no_fixed_text() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        shape_words(Shape::PROTOCOL, true),
        "Each chunk is cut into 4 data pieces and 2 spare pieces, each on a different disk. \
         Any 2 disks may fail at the same time without data loss."
    );
    let other = shape_words(Shape { data: 8, spare: 3 }, true);
    assert!(other.contains("8 data pieces") && other.contains("Any 3 disks"), "{other}");
    let none = shape_words(Shape::PROTOCOL, false);
    assert!(none.contains("at least 6 disks"), "{none}");
}

#[test]
fn what_a_layout_survives_reads_as_marks_and_a_reason_for_each_level() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        survives_line(&three_servers()),
        "a disk \u{2714}, a server \u{2714}, a datacenter \u{2718}"
    );
    let why = why_lines(&three_servers(), Shape::PROTOCOL);
    assert_eq!(why.len(), 3);
    assert_eq!(
        why[1],
        "A server holds at most 2 of the 6 pieces; losing it leaves 4, enough to read the chunk (4 are needed)."
    );
    assert_eq!(
        why[2],
        "A datacenter can hold 6 of the 6 pieces; losing it can leave 0, fewer than the 4 needed."
    );
    let nothing = Survives {
        disks: 5,
        ..Survives::default()
    };
    assert_eq!(survives_line(&nothing), "nothing yet, too few disks take data");
    assert_eq!(
        why_lines(&nothing, Shape::PROTOCOL),
        vec!["A chunk needs 6 different disks that take data; the map has 5.".to_string()]
    );
}

#[test]
fn every_rule_reads_in_words_with_the_numbers_it_places_by() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        rule_words(RuleChoice::ThreeServers),
        "At least 3 servers, at most 2 pieces on each"
    );
    assert_eq!(
        rule_words(RuleChoice::ThreeDcsTwoServers),
        "3 datacenters with two servers each"
    );
    assert_eq!(
        rule_words(RuleChoice::Custom {
            per_server: 2,
            per_dc: 4
        }),
        "Your own limits: at most 2 pieces on a server, 4 in a datacenter"
    );
    for c in RuleChoice::PRESETS {
        let w = rule_words(c);
        assert!(!w.is_empty() && !w.starts_with("azctl-") && !w.contains('{'), "{c:?}: {w}");
    }
}

#[test]
fn every_change_reads_as_a_sentence() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        change_words(&Change::ServerJoins {
            name: "s2".into(),
            dc: "dc1".into(),
            disks: 12,
            ready: 0,
            bytes: 192 * TB,
            key: "c2lnbmVy".into(),
            link: "5b0c6e0f9a417d22".into(),
            address: "10.0.0.2:9001".into(),
            apps: "203.0.113.12:12611".into(),
        }),
        "Add server s2 in dc1 with 12 disks (192.0 TB). Key c2lnbmVy, key for links 5b0c6e0f9a417d22, \
         address 10.0.0.2:9001, for apps 203.0.113.12:12611"
    );
    assert_eq!(
        change_words(&Change::DiskShare {
            disk: 7,
            server: "s1".into(),
            from: 1000,
            to: 500,
        }),
        "Disk 7 on s1: share 100 % \u{2192} 50 %"
    );
    assert_eq!(
        change_words(&Change::Rule {
            from: RuleChoice::OneServer,
            to: RuleChoice::ThreeServers,
        }),
        "Placement rule: Spread over the disks, any number on one server \u{2192} At least 3 servers, at most 2 pieces on each"
    );
    assert_eq!(
        change_words(&Change::DiskState {
            disk: 14,
            server: "s1".into(),
            from: DiskState::BurnIn,
            to: DiskState::In,
        }),
        "Disk 14 on s1: Being tested \u{2192} In use"
    );
    let all = [
        Change::FirstMap {
            cluster: "eu1".into(),
            operator: "Azlin".into(),
            root: "abababababababab".into(),
            rule: RuleChoice::OneServer,
        },
        Change::Operator {
            from: "Azlin".into(),
            to: "Example Storage".into(),
        },
        Change::Voters {
            servers: vec!["s1".into()],
        },
        Change::Voters {
            servers: vec!["s1".into(), "s2".into(), "s3".into()],
        },
        Change::Seeds {
            servers: vec!["s1".into(), "s2".into()],
        },
        Change::DcJoins {
            name: "dc2".into(),
            metro: String::new(),
        },
        Change::DcJoins {
            name: "dc2".into(),
            metro: "fra".into(),
        },
        Change::ServerDrains { name: "s4".into() },
        Change::ServerLeaves {
            name: "s4".into(),
            still_votes: false,
        },
        Change::DiskJoins {
            disk: 40,
            server: "s1".into(),
            bytes: 16 * TB,
            state: DiskState::BurnIn,
        },
    ];
    for c in &all {
        let w = change_words(c);
        assert!(!w.starts_with("azctl-") && !w.contains('{'), "{c:?}: {w}");
    }
}

/// What the operator signs besides servers and disks, as `azctl` writes it: a stranger's key or address in the
/// map must stand in the window before Apply, with what tells it apart.
#[test]
fn a_new_key_and_a_changed_value_are_shown_with_what_they_are() {
    en();
    let words = |change: serde_json::Value| {
        change_words(&serde_json::from_value(change).expect("a change as azctl writes it"))
    };
    let day = 1_760_000_000;
    assert_eq!(
        words(serde_json::json!({
            "change": "key_joins", "of": { "use": "payments" }, "key": "101dae1b5a7336e5",
            "trusted": { "from": day, "until": null },
        })),
        "New payments key (101dae1b5a7336e5): counts from 2025-10-09 08:53:20 UTC"
    );
    assert_eq!(
        words(serde_json::json!({
            "change": "key_dates", "of": { "use": "identity", "group": 0 }, "key": "101dae1b5a7336e5",
            "was": { "from": day, "until": null }, "trusted": { "from": day, "until": day + 60 },
        })),
        "identity key of metadata group 0 (101dae1b5a7336e5): counts from 2025-10-09 08:53:20 UTC \u{2192} \
         counts from 2025-10-09 08:53:20 UTC to 2025-10-09 08:54:20 UTC"
    );
    assert_eq!(
        words(serde_json::json!({
            "change": "value", "of": { "part": "server", "name": "s1" }, "field": "address",
            "from": "10.0.0.1:9001", "to": "192.0.2.9:9001",
        })),
        "Server s1, address: 10.0.0.1:9001 \u{2192} 192.0.2.9:9001"
    );
    assert_eq!(
        words(serde_json::json!({
            "change": "value", "of": { "part": "class", "name": "wide" }, "field": "every_dc",
            "from": "no", "to": null,
        })),
        "Storage class wide, even share for each datacenter: no \u{2192} \u{2013}"
    );
}

#[test]
fn a_step_names_who_made_it_when_and_what() {
    let _words = crate::l10n::in_english();
    let st = StepLine {
        at: 0,
        by: "felix".into(),
        edit: Edit::SetDiskShare {
            disk: 7,
            weight_milli: 500,
        },
        server: Some("s1".into()),
    };
    assert_eq!(
        step_words(&st),
        "felix, 1970-01-01 00:00:00 UTC: set the share of disk 7 on s1 to 50 %"
    );
    let dead = StepLine {
        edit: Edit::RemoveServer {
            server: 4,
            dead: true,
        },
        server: Some("s4".into()),
        ..st
    };
    assert!(step_words(&dead).ends_with("marked server s4 as dead"));
}

#[test]
fn a_rule_that_needs_more_servers_says_what_one_would_hold() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        problem_words(&Problem::RuleNeedsServers {
            need: 3,
            have: 2,
            per: 3,
            left: 3,
            data: 4,
        }),
        "This rule needs at least 3 servers: with 2, one would hold 3 pieces, and losing it would leave 3 of the 4 needed."
    );
    assert_eq!(
        problem_words(&Problem::Untested {
            disk: 14,
            server: "s1".into(),
            gap: Some(TestGap::NoTest),
        }),
        "Disk 14 on s1 has not passed its test yet; it can join after the test."
    );
    assert_eq!(
        refused_words(&EditError::StillHoldsData {
            server: "s1".into()
        }),
        "Server s1 still holds data: it can be removed once it is emptied and its data has moved."
    );
}

#[test]
fn every_problem_and_every_refusal_has_words_of_its_own() {
    let _words = crate::l10n::in_english();
    let problems = [
        Problem::Outdated {
            base: 3,
            published: 4,
        },
        Problem::TooFewDisks { have: 5, need: 6 },
        Problem::RuleNeedsDcs {
            need: 3,
            have: 2,
            per: 3,
            left: 3,
            data: 4,
        },
        Problem::RuleNeedsDisks { per: 2 },
        Problem::Untested {
            disk: 1,
            server: "s1".into(),
            gap: None,
        },
        Problem::Waiting {
            server: "s5".into(),
        },
        Problem::Rebuild {
            disk: 1,
            server: "s1".into(),
        },
        Problem::EmptyDc { name: "dc2".into() },
        Problem::StillMoving { epochs: vec![3, 4] },
        Problem::NoChange,
        Problem::Invalid {
            why: "disk 3 is listed twice".into(),
        },
    ];
    let mut seen = std::collections::BTreeSet::new();
    for p in &problems {
        let w = problem_words(p);
        assert!(!w.starts_with("azctl-") && !w.contains("{ $") && w.len() > 20, "{p:?}: {w}");
        assert!(seen.insert(w), "{p:?} shares its words");
    }
    for gap in [
        TestGap::NoTest,
        TestGap::Failed,
        TestGap::OtherDisk,
        TestGap::NoSerial,
        TestGap::NotSigned,
    ] {
        let w = problem_words(&Problem::Untested {
            disk: 1,
            server: "s1".into(),
            gap: Some(gap),
        });
        assert!(seen.insert(w.clone()), "{gap:?} shares its words: {w}");
    }
    let refusals = [
        EditError::DcName,
        EditError::DcExists { name: "dc1".into() },
        EditError::NoDisk { disk: 1 },
        EditError::NoServer { server: 1 },
        EditError::StateNotAllowed {
            disk: 1,
            from: DiskState::Out,
            to: DiskState::In,
        },
        EditError::ShareTooHigh,
        EditError::RuleLimits,
        EditError::OnlyVoter {
            server: "s1".into(),
        },
        EditError::NothingToEmpty {
            server: "s1".into(),
        },
        EditError::NothingToUndo,
        EditError::ChangedElsewhere,
    ];
    for e in &refusals {
        let w = refused_words(e);
        assert!(!w.starts_with("azctl-") && !w.contains("{ $") && w.ends_with('.'), "{e:?}: {w}");
    }
}

#[test]
fn the_space_shows_now_and_after_with_an_arrow_where_the_change_alters_it() {
    let _words = crate::l10n::in_english();
    let before = Capacity {
        raw: 192 * TB,
        usable: 128 * TB,
        used: 30 * TB,
        data: 20 * TB,
        joining: 0,
        leaving: 0,
    };
    let after = Capacity {
        raw: 384 * TB,
        usable: 256 * TB,
        joining: 16 * TB,
        ..before
    };
    let rows = capacity_rows(Some(&before), &after);
    assert_eq!(rows[0], ("Raw space".to_string(), "192.0 TB \u{2192} 384.0 TB".to_string()));
    assert_eq!(rows[1].1, "128.0 TB \u{2192} 256.0 TB");
    assert!(rows[2].1.contains("20.0 TB of customers' data"), "{:?}", rows[2]);
    assert_eq!(rows[3], ("Still to be tested".to_string(), "0 B \u{2192} 16.0 TB".to_string()));
    assert_eq!(rows.len(), 4, "nothing is being emptied");
    let alone = capacity_rows(None, &before);
    assert_eq!(alone[0].1, "192.0 TB");
}

#[test]
fn a_link_speed_moves_at_eighty_percent_of_its_line_rate() {
    let _words = crate::l10n::in_english();
    assert_eq!(link_of("10"), Some(1_000_000_000));
    assert_eq!(link_of(" 2.5 "), Some(250_000_000));
    assert_eq!(link_of(""), None);
    assert_eq!(link_of("fast"), None);
    assert_eq!(link_of("0"), None);
    let choices = link_choices();
    assert_eq!(choices.len(), LINKS.len());
    assert_eq!(choices[0], (String::new(), "standard (10 Gbit/s)".to_string()));
    assert_eq!(link_of("10"), Some(azctl::api::DEFAULT_LINK_BYTES_PER_SEC));
}

#[test]
fn the_glossary_explains_every_term_in_a_full_sentence() {
    let _words = crate::l10n::in_english();
    let mut stems = std::collections::BTreeSet::new();
    for term in Term::ALL {
        let (word, _) = term.keys();
        let w = crate::l10n::t(word);
        let m = term.meaning();
        assert!(!w.starts_with("azctl-"), "{term:?} has no word");
        assert!(m.ends_with('.') && !m.contains("{ $") && m.len() > 40, "{term:?}: {m}");
        assert!(stems.insert(term.stem()), "{term:?}'s stem is taken");
    }
    assert!(Term::Piece.meaning().contains("4 data pieces"));
}

#[test]
fn a_disk_offers_only_the_moves_its_life_allows_each_in_words() {
    let _words = crate::l10n::in_english();
    let labels: Vec<String> = azctl::api::next_states(DiskState::In)
        .into_iter()
        .map(|s| crate::l10n::t(state_action(s)))
        .collect();
    assert_eq!(labels, ["Empty this disk", "Mark as gone"]);
    let all: std::collections::BTreeSet<&str> = [
        DiskState::New,
        DiskState::BurnIn,
        DiskState::In,
        DiskState::Draining,
        DiskState::Out,
    ]
    .into_iter()
    .map(state_action)
    .collect();
    assert_eq!(all.len(), 5, "a label per state");
    assert_eq!(share_words(1000), "100 %");
    assert_eq!(share_words(0), "0 %");
    assert_eq!(share_words(125), "12.5 %");
}

#[test]
fn hovering_a_server_or_a_disk_shows_its_facts() {
    let _words = crate::l10n::in_english();
    let disk = |id: u32, state: DiskState| DiskTile {
        id,
        tag: format!("t{id}"),
        capacity_gb: 16_000,
        state,
        was: None,
        weight_was: None,
        weight_milli: 1000,
        share_permille: 83,
        mark: Mark::Same,
        next: azctl::api::next_states(state),
    };
    let srv = ServerTile {
        id: 3,
        name: "s1".into(),
        profile: Some("hdd12".into()),
        disks: vec![disk(1, DiskState::In), disk(2, DiskState::In), disk(3, DiskState::Out)],
        ..ServerTile::default()
    };
    assert_eq!(
        server_facts(&srv),
        [
            "Server s1 (number 3), 2 disks",
            "Hardware type: hdd12",
            "It has not reported yet."
        ]
    );
    let mut k = disk(7, DiskState::In);
    k.was = Some(DiskState::BurnIn);
    assert_eq!(
        disk_facts(&k, Some("Slot 07"), Some(4 * TB)),
        [
            "Disk 7 (t7), 16.0 TB",
            "Bay: Slot 07",
            "State: Being tested \u{2192} In use",
            "Share: 100 % (8.3 % of all new data)",
            "It holds 4.0 TB."
        ]
    );
}

#[test]
fn the_preview_says_what_moves_how_long_and_what_holds_while_it_moves() {
    let _words = crate::l10n::in_english();
    let p = Preview {
        cluster: "eu1".into(),
        from_epoch: 3,
        to_epoch: 4,
        stored_bytes: 30 * TB,
        bytes_to_move: 10 * TB,
        moved_permille: 333,
        link_bytes_per_sec: 1_000_000_000,
        seconds: 10_000,
        before: Some(three_servers()),
        after: three_servers(),
        during: three_servers(),
        rebuilds: vec![5],
        ..Preview::default()
    };
    let rows = preview_rows(&p);
    assert_eq!(
        rows[0],
        (
            "Data that moves".to_string(),
            "about 10.0 TB of the 30.0 TB stored (33.3 %)".to_string()
        )
    );
    assert_eq!(rows[1].1, "about 2 h 46 min at 1.0 GB/s");
    assert_eq!(rows[2].0, "Survives now");
    assert!(rows[4].1.ends_with("The old pieces stay until their new copies are written."));
    assert_eq!(
        rows[5].1,
        "1 disk leaves without being emptied; its pieces are rebuilt from the others."
    );
}

#[test]
fn the_moves_are_watched_until_the_applied_version_has_settled() {
    let look = |state: MoveState, epoch: u64, settled: bool| RebalanceView {
        doc: RebalanceDoc {
            state,
            map_epoch: Some(epoch),
            settled: Some(settled),
            ..RebalanceDoc::default()
        },
        ..RebalanceView::default()
    };
    assert!(still_watching(&look(MoveState::Idle, 4, true), Some(5)), "version 5 not there yet");
    assert!(still_watching(&look(MoveState::Idle, 5, false), Some(5)), "not settled yet");
    assert!(!still_watching(&look(MoveState::Idle, 5, true), Some(5)));
    assert!(still_watching(&look(MoveState::Rebalancing, 5, true), None));
    assert!(!still_watching(&look(MoveState::Idle, 5, true), None));
}

/// ARCH27 K1-4, TESTREVIEW27 (mapedit_tests.rs:463): azctl fills `map_epoch` with the published
/// version the moment Apply publishes it, so "map_epoch >= the applied version" holds before
/// any server has polled it. Only `settled` (every map server fresh and settled under that
/// version, `rebalance::map_settled`) ends the watch; a look without it is no proof.
#[test]
fn the_watch_waits_for_every_server_to_report_the_applied_epoch() {
    let look = |epoch: u64, settled: Option<bool>| RebalanceView {
        doc: RebalanceDoc {
            state: MoveState::Idle,
            map_epoch: Some(epoch),
            settled,
            ..RebalanceDoc::default()
        },
        ..RebalanceView::default()
    };
    // just published: the version is 5, no server has said anything about it
    assert!(still_watching(&look(5, None), Some(5)), "unknown is not settled");
    assert!(still_watching(&look(5, Some(false)), Some(5)));
    assert!(!still_watching(&look(5, Some(true)), Some(5)));
    // a later version published meanwhile, settled: the awaited one is settled too
    assert!(!still_watching(&look(6, Some(true)), Some(5)));
    // nothing awaited: only moving data keeps the watch
    assert!(!still_watching(&look(5, None), None));
}

/// K5 (TESTREVIEW27): the moves of an applied version stay watched while whether it settled is
/// unknown (`settled: None`) or a server did not answer. Before the fix `settled != Some(false)`
/// took an unknown state as settled, and watching stopped while a server was silent.
#[test]
fn a_server_that_did_not_answer_keeps_the_moves_watched() {
    let look = |settled: Option<bool>, error: Option<&str>| RebalanceView {
        doc: RebalanceDoc {
            state: MoveState::Idle,
            map_epoch: Some(5),
            settled,
            nodes: vec![azctl::api::NodeFill {
                name: "ams1-s2".into(),
                error: error.map(String::from),
                ..Default::default()
            }],
            ..RebalanceDoc::default()
        },
        ..RebalanceView::default()
    };
    assert!(
        !still_watching(&look(Some(true), None), Some(5)),
        "setup: settled and every server answered"
    );
    assert!(
        still_watching(&look(None, None), Some(5)),
        "K5: an unknown settled state stops the watch"
    );
    assert!(
        still_watching(&look(Some(true), Some("no answer within 10 s")), Some(5)),
        "K5: a silent server stops the watch"
    );
}

#[test]
fn the_editor_and_its_moves_are_fetched_as_typed_calls() {
    let keys: Vec<String> = fetches().into_iter().map(|f| f.key).collect();
    assert_eq!(keys, [EDITOR_KEY, MOVES_KEY]);
    let words = |a: &[&str]| a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    assert_eq!(Call::of_args(&words(&EDITOR)), Some(Call::MapEditor));
    assert_eq!(Call::of_args(&words(&MOVES)), Some(Call::MapMoves));
    let keys: Vec<String> = crate::pages::Page::Servers
        .fetches(&crate::pages::Filters::default())
        .into_iter()
        .map(|f| f.key)
        .collect();
    assert!(keys.starts_with(&[EDITOR_KEY.to_string(), MOVES_KEY.to_string()]), "{keys:?}");
}

#[test]
fn a_step_on_the_draft_is_a_typed_call_its_command_line_carries_whole() {
    let edit = Edit::SetRule {
        rule: RuleChoice::Custom {
            per_server: 2,
            per_dc: 6,
        },
    };
    let call = Call::MapEdit(edit.clone());
    assert_eq!(call.command(), "map edit");
    let args = call.args();
    assert_eq!(&args[..2], ["map", "edit"]);
    let back: Edit = serde_json::from_str(&args[2]).expect("the step as JSON");
    assert_eq!(back, edit);
    assert_eq!(
        Call::MapPreview {
            link: Some(1_000_000_000)
        }
        .args(),
        ["map", "preview", "--link-mbps", "8000"]
    );
    assert_eq!(
        Call::MapApply { link: None, draft: None }.args(),
        ["map", "apply", "--yes"]
    );
}

#[test]
fn the_editors_documents_read_back_from_the_json_the_library_writes() {
    let doc = EditorDoc {
        env: "trial".into(),
        cluster: "eu1".into(),
        rule: Some(RuleChoice::ThreeServers),
        changes: vec![Change::ServerDrains { name: "s4".into() }],
        problems: vec![Problem::NoChange],
        refused: Some(EditError::NothingToUndo),
        ..EditorDoc::default()
    };
    let v = serde_json::to_value(&doc).unwrap();
    assert_eq!(read_body("map editor", v.clone()), Ok(MapBody::Editor(doc.clone())));
    assert_eq!(read_body("map edit", v), Ok(MapBody::Editor(doc)));
    let p = Preview {
        ok: true,
        confirm_word: Some("eu1".into()),
        ..Preview::default()
    };
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(read_body("map preview", v), Ok(MapBody::Preview(p)));
    assert!(handles("map editor") && handles("map key") && !handles("map show"));
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

/// The body of a fixture the E2E's fake answers with, read as the window reads it.
fn map_body(text: &str) -> MapBody {
    match crate::model::parse(text, Some(0)) {
        crate::model::Parsed::Doc(d) => match d.body {
            crate::model::Body::MapEditor(b) => *b,
            other => panic!("not the editor's document: {other:?}"),
        },
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn the_fakes_documents_read_into_the_editors_own_types() {
    let _words = crate::l10n::in_english();
    let MapBody::Editor(d) = map_body(fixture!("map-editor.json")) else {
        panic!("map editor reads into the editor's view");
    };
    assert_eq!((d.published_epoch, d.draft_epoch), (Some(3), Some(4)));
    let servers = &d.layout[0].servers;
    assert_eq!(servers.len(), 2);
    assert_eq!(servers[1].mark, Mark::New);
    assert!(servers[1].disks.iter().all(|k| k.state == DiskState::BurnIn));
    assert_eq!(d.rules.len(), RuleChoice::PRESETS.len());
    assert_eq!(
        change_words(&d.changes[0]),
        "Add server ams1-s2 in ams1 with 6 disks (96.0 TB). Key dGhlIG1hZGUgdXAga2V5IG9mIGFtczEtczIgLi4uLi4=, key for links 5b0c6e0f9a417d22, \
         address 10.0.0.2:9001, for apps 203.0.113.12:12611"
    );
    assert!(step_words(&d.steps[0]).starts_with("operator, "));
    let MapBody::Editor(e) = map_body(fixture!("map-editor-edited.json")) else {
        panic!("map edit reads into the editor's view");
    };
    assert_eq!(e.rule, Some(RuleChoice::ThreeServers));
    let MapBody::Preview(p) = map_body(fixture!("map-preview.json")) else {
        panic!("map preview reads into the preview");
    };
    assert!(p.ok && p.drops);
    assert_eq!(p.confirm_word.as_deref(), Some("eu1"));
    let MapBody::Key(k) = map_body(fixture!("map-key.json")) else {
        panic!("map key reads into the key's state");
    };
    assert!(k.present);
    match crate::model::parse(fixture!("map-moves.json"), Some(0)) {
        crate::model::Parsed::Doc(doc) => {
            let crate::model::Body::Rebalance(m) = doc.body else {
                panic!("map moves reads into the moves");
            };
            assert_eq!(m.map_epoch, Some(4));
        }
        other => panic!("not a document: {other:?}"),
    }
}

/// TESTREVIEW27 (mapedit_tests.rs:516): Apply publishes the draft its preview showed. The call
/// carries the preview's fingerprint (azctl refuses a draft changed since and publishes nothing:
/// azctl's map_tests); the Servers page's plan and confirm of `map apply` carry the plan's the
/// same way, and a plan that names none runs as planned.
#[test]
fn apply_publishes_only_the_previewed_draft() {
    let call = Call::MapApply {
        link: None,
        draft: Some("5f1c".into()),
    };
    assert_eq!(call.args(), ["map", "apply", "--draft-hash", "5f1c", "--yes"]);
    let p = Preview {
        ok: true,
        draft_hash: "5f1c".into(),
        ..Preview::default()
    };
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["draft_hash"], "5f1c", "the preview names it: {v}");
    let request = crate::servers::apply_request();
    let plan = crate::model::ActionDoc {
        dry_run: true,
        details: serde_json::json!({ "draft_hash": "5f1c", "to_epoch": 4 }),
        ..crate::model::ActionDoc::default()
    };
    let confirmed = request.planned(&plan);
    assert_eq!(
        confirmed.run_args(),
        ["map", "apply", "--draft-hash", "5f1c", "--yes"]
    );
    // planned again: one fingerprint, the newest
    let again = crate::model::ActionDoc {
        details: serde_json::json!({ "draft_hash": "77aa" }),
        ..plan.clone()
    };
    assert_eq!(
        confirmed.planned(&again).run_args(),
        ["map", "apply", "--draft-hash", "77aa", "--yes"]
    );
    let none = request.planned(&crate::model::ActionDoc::default());
    assert_eq!(none.run_args(), ["map", "apply", "--yes"]);
}
