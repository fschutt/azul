use super::*;

#[test]
fn a_word_for_the_end_of_a_run_is_read_back_and_an_unknown_one_is_none() {
    for last in LastRun::ALL {
        assert_eq!(LastRun::of_word(last.word()), Some(last));
    }
    assert_eq!(LastRun::of_word("splendid"), None);
}

#[test]
fn every_standing_has_a_word_of_its_own_and_says_whether_the_cap_is_in_force() {
    for standing in Standing::ALL {
        assert_eq!(Standing::of_word(standing.word()), Some(standing));
        assert_eq!(standing.sentence().to_lowercase().starts_with("not in force"), !matches!(standing, Standing::InForce | Standing::LittleRoom | Standing::NotMeasured));
    }
    assert_eq!(Standing::of_word("in force"), None);
}

#[test]
fn the_word_for_the_state_is_the_one_of_the_kernel() {
    assert_eq!([0, 1, 3, 4, 7].map(Kept::of_landlock), [Kept::EngineOnly, Kept::Files, Kept::Files, Kept::FilesAndPorts, Kept::FilesAndPorts]);
    for kept in Kept::ALL {
        assert_eq!(Kept::of_word(kept.word()), Some(kept));
    }
    assert_eq!((Kept::of_word(""), Kept::of_word("files and more")), (None, None));
}

#[test]
fn the_word_about_the_users_is_read_back() {
    for users in Users::ALL {
        assert_eq!(Users::of_word(users.word()), Some(users));
        assert_eq!(users.sentence().starts_with("one user for all sites"), users == Users::One);
    }
    assert_eq!(Users::of_word("each"), None);
}

#[test]
fn how_far_the_crossing_is_is_read_back() {
    let failed = Crossing::Failed("no engine".to_string());
    for crossing in [Crossing::Done, Crossing::Trying, Crossing::Ready, failed] {
        assert_eq!(Crossing::of(crossing.word(), crossing.why()), Some(crossing.clone()));
    }
    assert_eq!([Crossing::of("failed", None), Crossing::of("Done", None)], [None, None]);
}

#[test]
fn every_stage_has_a_word_of_its_own_and_a_strange_word_is_no_good_end() {
    for (at, stage) in STAGES.iter().enumerate() {
        assert_eq!(Stage::from_word(stage.word()), *stage);
        assert!(STAGES[..at].iter().all(|other| other.word() != stage.word()), "{}", stage.word());
    }
    for word in ["", "Done", "done ", "finished", Stage::NotKnown.word()] {
        assert_eq!(Stage::from_word(word), Stage::NotKnown, "{word}");
    }
    assert!(!Stage::NotKnown.is_over() && Stage::NoAnswer(Silence::MaybeDone).is_over());
}
