use azul_storage::testing::TempDir;

use super::*;

const NAMES: Names = Names { label: "io.azlin.test", entry: "io.azlin.test", script: "AzTest" };

fn offer_in(dir: &TempDir, system: System) -> AtLogin {
    let places = Places { system, home: dir.path().join("home"), config: dir.path().join("config") };
    let item = LoginItem { names: NAMES, title: "AzTest", comment: "a test", program: PathBuf::from("/opt/AzTest"), args: Vec::new(), kind: Kind::App };
    AtLogin::new(places, item)
}

#[test]
fn the_switch_shows_whether_the_item_is_there() {
    let dir = TempDir::new("at-login");
    for system in [System::MacOs, System::Linux, System::Windows] {
        assert_eq!(offer_in(&dir, system).now, Starts::ByHand);
        let done = offer_in(&dir, system).work(Wanted::Start);
        assert!(done.iter().all(|outcome| outcome.error().is_none()), "{done:?}");
        assert_eq!(offer_in(&dir, system).now, Starts::AtLogin);
        let done = offer_in(&dir, system).work(Wanted::StartNot);
        assert!(done.iter().all(|outcome| outcome.error().is_none()), "{done:?}");
        assert_eq!(offer_in(&dir, system).now, Starts::ByHand);
    }
}

#[test]
fn an_item_that_cannot_be_written_is_said() {
    let dir = TempDir::new("at-login-refused");
    // a file stands where the folder has to be
    std::fs::write(dir.path().join("config"), "x").unwrap();
    let done = offer_in(&dir, System::Linux).work(Wanted::Start);
    assert!(done.iter().any(|outcome| outcome.error().is_some()), "{done:?}");
}
