use super::*;

/// What the probe says about Defender on a machine whose service has its folder below ProgramData, and one line more.
fn facts(more: &str) -> Facts {
    machine_check::read(&format!(
        "AZ-system=windows\nAZ-defender=on\nAZ-jobs-folder=C:\\ProgramData\\Azlin\\azci\\jobs\nAZ-defender-set-by=person\nAZ-defender-left-out=\n{more}\nAZ-end=yes\n"
    ))
    .unwrap()
}

const OURS: &str = "AZ-defender-left-out=C:\\ProgramData\\Azlin\\azci\\jobs";

#[test]
fn the_exception_is_made_after_a_yes_and_taken_back_without_one() {
    assert_eq!(Choice::JobsLeftOut.on(&facts("")), Next::Ask);
    assert_eq!(Choice::Full.on(&facts("")), Next::AlreadySo);
    assert_eq!(Choice::JobsLeftOut.on(&facts(OURS)), Next::AlreadySo);
    assert_eq!(Choice::Full.on(&facts(OURS)), Next::TakeBack);
    // more protection is possible also while Defender is switched off
    assert_eq!(Choice::Full.on(&facts(&format!("{OURS}\nAZ-defender=off"))), Next::TakeBack);
    assert_eq!(Choice::JobsLeftOut.on(&facts("AZ-defender=off")), Next::DefenderOff);
}

#[test]
fn what_somebody_else_decides_stays() {
    for choice in [Choice::Full, Choice::JobsLeftOut] {
        assert_eq!(choice.on(&facts("AZ-defender-set-by=company")), Next::Company);
        assert_eq!(choice.on(&facts("AZ-defender-left-out=C:")), Next::MoreLeftOut);
        assert_eq!(choice.on(&facts(&format!("{OURS}|C:\\ProgramData"))), Next::MoreLeftOut);
        // somebody without the rights of an administrator does not see the list
        assert_eq!(choice.on(&facts("AZ-defender-set-by=?")), Next::NotKnown);
    }
}

#[test]
fn only_two_words_are_a_choice() {
    assert_eq!((Choice::of("full"), Choice::of("jobs-left-out")), (Some(Choice::Full), Some(Choice::JobsLeftOut)));
    for word in ["off", "", "Full", "none"] {
        assert_eq!(Choice::of(word), None, "{word:?}");
    }
}

#[test]
fn the_script_names_one_folder_and_no_program() {
    assert!(SCRIPT.is_ascii());
    for never in ["ExclusionProcess", "ExclusionExtension", "ExclusionIpAddress", "Set-MpPreference", "DisableRealtimeMonitoring"] {
        assert!(!SCRIPT.contains(never), "{never}");
    }
    for line in SCRIPT.lines().filter(|line| line.contains("Add-MpPreference")) {
        assert_eq!(line.trim(), "Add-MpPreference -ExclusionPath $jobs");
    }
}
