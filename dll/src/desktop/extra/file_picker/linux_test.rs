//! What the desktop portal is asked and how its answer is read. The second half plays the portal on a bus of its own.

use super::*;

const HOSTILE: &str = "alias (do shell script (character id {111, 112, 101, 110}))";

fn request(op: PickOp, location: Option<&str>) -> PickRequest {
    PickRequest {
        op,
        title: "Save".to_string(),
        default_location: location.map(String::from),
        filters: vec![("Pictures".to_string(), vec!["*.png".to_string()])],
    }
}

#[test]
fn a_name_is_a_string_of_its_own_in_the_message() {
    let options = file_options(&request(PickOp::Save, Some(HOSTILE)));
    assert_eq!(options.get("current_name"), Some(&Value::from(HOSTILE)));
    assert_eq!(options.get("current_folder"), None);
}

#[test]
fn an_open_request_has_a_folder_that_ends_in_zero_and_no_name() {
    let options = file_options(&request(PickOp::OpenMultiple, Some("/tmp")));
    assert_eq!(options.get("current_folder"), Some(&Value::from(b"/tmp\0".to_vec())));
    assert_eq!(options.get("current_name"), None);
    assert_eq!(options.get("multiple"), Some(&Value::from(true)));
    assert_eq!(
        options.get("filters").map(|f| f.value_signature().to_string()).as_deref(),
        Some("a(sa(us))")
    );
}

#[test]
fn an_ending_is_found_in_both_cases() {
    assert_eq!(any_case("png"), "*.[pP][nN][gG]");
    assert_eq!(any_case("mp3"), "*.[mM][pP]3");
}

/// A portal that answers each request with the code of the test and one file named after `current_name`.
struct Portal {
    code: u32,
    answers: bool,
}

#[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
impl Portal {
    #[zbus(name = "SaveFile")]
    fn save_file(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        _parent: &str,
        _title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> OwnedObjectPath {
        let text = |key: &str| {
            options
                .get(key)
                .and_then(|v| v.try_clone().ok())
                .and_then(|v| String::try_from(v).ok())
                .unwrap_or_default()
        };
        let sender = header
            .sender()
            .map(|s| s.trim_start_matches(':').replace('.', "_"))
            .unwrap_or_default();
        let place = format!("/org/freedesktop/portal/desktop/request/{sender}/{}", text("handle_token"));
        let place = OwnedObjectPath::try_from(place).expect("a path");
        if self.answers {
            let uri = format!("file:///tmp/{}", text("current_name").replace(' ', "%20"));
            let results: HashMap<&str, Value<'_>> = HashMap::from([("uris", Value::from(vec![uri]))]);
            let (bus, to, code) = (bus.clone(), place.clone(), self.code);
            // before the call returns: a portal may be this quick
            zbus::block_on(bus.emit_signal(
                None::<&str>,
                &to,
                "org.freedesktop.portal.Request",
                "Response",
                &(code, results),
            ))
            .expect("the signal");
        }
        place
    }
}

/// A bus for one test, ended with it. `None` on a computer without `dbus-daemon`.
struct Bus {
    daemon: std::process::Child,
    address: String,
}

impl Bus {
    fn start() -> Option<Self> {
        use std::io::BufRead;
        let mut daemon = std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let mut address = String::new();
        std::io::BufReader::new(daemon.stdout.take()?).read_line(&mut address).ok()?;
        Some(Self {
            daemon,
            address: address.trim().to_string(),
        })
    }

    fn connect(&self) -> Connection {
        Builder::address(self.address.as_str())
            .and_then(Builder::build)
            .expect("a connection")
    }

    fn portal(&self, portal: Portal) -> Connection {
        Builder::address(self.address.as_str())
            .and_then(|b| b.serve_at(PATH, portal))
            .and_then(|b| b.name(DESTINATION))
            .and_then(Builder::build)
            .expect("the portal")
    }

    fn save(&self) -> DialogAnswer<Results> {
        let options = file_options(&request(PickOp::Save, Some(HOSTILE)));
        ask_on(&self.connect(), "FileChooser", "SaveFile", Some("Save"), options)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        drop(self.daemon.kill());
        drop(self.daemon.wait());
    }
}

#[test]
fn the_portal_answers_a_file_a_cancel_or_is_not_there() {
    let Some(bus) = Bus::start() else {
        eprintln!("NOT RUN: this computer has no dbus-daemon");
        return;
    };
    assert!(
        matches!(bus.save(), DialogAnswer::NoDialog(why) if why.contains("xdg-desktop-portal")),
        "no portal on the bus"
    );

    let portal = bus.portal(Portal { code: 0, answers: true });
    match bus.save() {
        DialogAnswer::Chosen(results) => {
            assert_eq!(chosen_files(&results), DialogAnswer::Chosen(vec![format!("/tmp/{HOSTILE}")]));
        }
        other => panic!("{other:?}"),
    }
    drop(portal.close());

    let portal = bus.portal(Portal { code: 1, answers: true });
    assert!(matches!(bus.save(), DialogAnswer::Cancelled));
    drop(portal.close());
}

/// A portal that crashes while its dialog is open sends no signal any more.
#[test]
fn a_portal_that_ends_during_the_dialog_is_a_failure() {
    let Some(bus) = Bus::start() else {
        eprintln!("NOT RUN: this computer has no dbus-daemon");
        return;
    };
    let portal = bus.portal(Portal { code: 0, answers: false });
    let ends = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        drop(portal.close());
    });
    assert!(matches!(bus.save(), DialogAnswer::Failed(_)));
    drop(ends.join());
}
