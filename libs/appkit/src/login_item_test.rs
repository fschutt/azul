use azul_storage::testing::TempDir;

use super::*;

const NAMES: Names = Names { label: "io.azlin.test", entry: "io.azlin.test", script: "AzTest" };

fn item(program: &str, args: &[&str], kind: Kind) -> LoginItem {
    LoginItem { names: NAMES, title: "AzTest", comment: "a test", program: PathBuf::from(program), args: args.iter().map(|a| (*a).to_string()).collect(), kind }
}

fn places(system: System, dir: &TempDir) -> Places {
    Places { system, home: dir.path().join("home"), config: dir.path().join("config") }
}

const SYSTEMS: [System; 3] = [System::MacOs, System::Linux, System::Windows];

#[test]
fn an_app_opens_its_window_and_a_service_has_none() {
    let app = item("/Applications/A & B.app/Contents/MacOS/AzTest", &[], Kind::App);
    let agent = app.launch_agent();
    assert!(agent.contains("<string>/Applications/A &amp; B.app/Contents/MacOS/AzTest</string>\n\t</array>"), "{agent}");
    assert!(agent.contains("<key>RunAtLoad</key>\n\t<true/>") && !agent.contains("KeepAlive"), "{agent}");
    assert!(app.desktop_entry().contains("Exec=\"/Applications/A & B.app/Contents/MacOS/AzTest\"\n"), "{}", app.desktop_entry());
    assert!(!app.desktop_entry().contains("NoDisplay"));
    assert!(app.startup_script().contains("\"\"\", 1, False"), "{}", app.startup_script());

    let service = item("/opt/x", &["serve", "--state", "/a b"], Kind::Service { log: PathBuf::from("/a b/x.log") });
    assert!(service.launch_agent().contains("KeepAlive") && service.launch_agent().contains("<string>/a b/x.log</string>"));
    assert!(service.desktop_entry().contains("Exec=\"/opt/x\" serve --state \"/a b\"\n") && service.desktop_entry().contains("NoDisplay=true"));
    assert!(service.startup_script().contains("shell.Run \"\"\"/opt/x\"\" serve --state \"\"/a b\"\"\", 0, False"), "{}", service.startup_script());
}

#[test]
fn a_percent_sign_in_a_path_is_no_field_code() {
    assert_eq!(exec_arg("/a%f/$x"), "\"/a%%f/\\$x\"");
}

#[test]
fn an_item_is_written_found_and_taken_away() {
    let dir = TempDir::new("login-item");
    for system in SYSTEMS {
        let places = places(system, &dir);
        let item = item("/opt/AzTest", &[], Kind::App);
        assert!(!is_enabled(&places, &NAMES));
        assert!(!item.follow(&places).unwrap(), "no item: none is made");
        let path = item.enable(&places).unwrap();
        assert!(path.is_file() && is_enabled(&places, &NAMES), "{path:?}");
        assert!(disable(&places, &NAMES).unwrap());
        assert!(!disable(&places, &NAMES).unwrap());
    }
}

#[test]
fn an_item_follows_an_app_that_was_moved_but_not_onto_a_disk_image() {
    let dir = TempDir::new("login-item-moved");
    for system in SYSTEMS {
        let places = places(system, &dir);
        let (old, new) = (item("/old/AzTest", &[], Kind::App), item("/new/AzTest", &[], Kind::App));
        let path = old.enable(&places).unwrap();
        assert!(!item("/Volumes/AzTest/AzTest", &[], Kind::App).follow(&places).unwrap());
        assert!(!item("/private/var/AppTranslocation/x/AzTest", &[], Kind::App).follow(&places).unwrap());
        assert!(new.follow(&places).unwrap());
        assert!(!new.follow(&places).unwrap(), "it is right now");
        assert_eq!(std::fs::read(path).unwrap(), new.bytes(system));
    }
}

/// The settings of a Linux desktop leave the entry there and write into it that it is off. The next start of the app switched it on again.
#[test]
fn an_item_that_was_switched_off_in_the_settings_of_the_desktop_stays_off() {
    let dir = TempDir::new("login-item-off");
    let places = places(System::Linux, &dir);
    let (old, new) = (item("/old/AzTest", &[], Kind::App), item("/new/AzTest", &[], Kind::App));
    let path = old.enable(&places).unwrap();
    let on = std::fs::read_to_string(&path).unwrap();
    for off in [format!("{on}Hidden=true\n"), on.replace("Autostart-enabled=true", "Autostart-enabled=false")] {
        std::fs::write(&path, &off).unwrap();
        assert!(!is_enabled(&places, &NAMES), "{off}");
        assert!(!new.follow(&places).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), off);
    }
    new.enable(&places).unwrap();
    assert!(is_enabled(&places, &NAMES), "switched on in the app: it is on again");
}

#[test]
fn windows_reads_an_umlaut_and_an_image_or_an_update_has_a_path_that_lasts() {
    let bytes = item("C:\\\u{fc}\\AzTest.exe", &[], Kind::App).bytes(System::Windows);
    assert_eq!(bytes[..2], [0xFF, 0xFE]);
    assert!(bytes.windows(2).any(|pair| pair == [0xFC, 0x00]));
    assert_eq!(lasting(PathBuf::from("/opt/AzTest (deleted)"), None), PathBuf::from("/opt/AzTest"));
    let dir = TempDir::new("login-item-image");
    let image = dir.path().join("AzTest.AppImage");
    assert_eq!(lasting(PathBuf::from("/tmp/.mount/AzTest"), Some(image.clone().into_os_string())), PathBuf::from("/tmp/.mount/AzTest"), "no such file");
    std::fs::write(&image, "x").unwrap();
    assert_eq!(lasting(PathBuf::from("/tmp/.mount/AzTest"), Some(image.clone().into_os_string())), image);
}
