use super::*;

const ROOT: &str = "-----BEGIN CERTIFICATE-----\nnot read here\n-----END CERTIFICATE-----\n";

/// A home folder of its own for one test.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("azlin-trust-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(CONFIG_DIR)).expect("a folder");
        Home(dir)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(CONFIG_DIR).join(file), text).expect("a file");
    }

    fn trust(&self) -> Result<TrustPems, String> {
        shared_trust(None, Some(&self.0))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_file_and_no_section_are_the_public_roots() {
    let home = Home::new("none");
    assert_eq!(home.trust(), Ok(TrustPems::default()));
    for text in ["", "  \n", "{}", "\u{feff}{\"currentTheme\": \"flora\"}"] {
        home.write(CONFIG_FILE, text);
        assert_eq!(home.trust(), Ok(TrustPems::default()), "{text:?}");
    }
    assert_eq!(
        shared_trust(Some("off"), Some(&home.0)),
        Ok(TrustPems::default())
    );
    assert_eq!(shared_trust(None, None), Ok(TrustPems::default()));
}

#[test]
fn a_blocked_authority_is_read_from_beside_the_file_and_from_the_home_folder() {
    let home = Home::new("blocked");
    home.write("bad.pem", ROOT);
    for entry in ["bad.pem", "~/.azlin/bad.pem"] {
        home.write(
            CONFIG_FILE,
            &format!("{{\"trust\": {{\"distrusted_roots\": [\"{entry}\"]}}}}"),
        );
        let trust = home.trust().expect("it reads");
        assert_eq!(
            (trust.pinned, trust.distrusted),
            (None, vec![ROOT.to_string()]),
            "{entry}"
        );
    }
}

/// What cannot be understood is no "nothing blocked": every caller gets an error and makes no connection.
#[test]
fn a_file_that_cannot_be_understood_trusts_nothing() {
    let home = Home::new("broken");
    for text in [
        "{\"trust\": {\"distrusted_roots\": [\"bad.pem\"],}}",
        "[]",
        "{\"trust\": []}",
        "{\"trust\": {\"distrusted_roots\": \"bad.pem\"}}",
        "{\"trust\": {\"distrusted_roots\": [7]}}",
        "{\"trust\": {\"distrusted_roots\": [\"missing.pem\"]}}",
    ] {
        home.write(CONFIG_FILE, text);
        assert!(home.trust().is_err(), "{text}");
    }
}

/// A misspelt key blocks nothing, so it has to be said.
#[test]
fn a_key_nobody_knows_is_a_problem_that_names_the_right_ones() {
    let mut config = object_of("{\"trust\": {\"distrusted_root\": [\"bad.pem\"]}}")
        .unwrap()
        .unwrap();
    let mut problems = Vec::new();
    let section = TrustSection::take(&mut config, &mut problems);
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("trust.distrusted_root is no key"),
        "{problems:?}"
    );
    assert!(problems[0].contains("distrusted_roots"), "{problems:?}");
    // It stays in the file that is written back.
    assert!(section.to_value().unwrap()["distrusted_root"].is_array());
}
