use std::ffi::OsStr;

use super::*;
use crate::{name::NameProblem, WhyGit};

fn why(at: &str, text: &str, system: System) -> Option<WhyOut> {
    read(&Rel::parse(at).unwrap(), OsStr::new(text), system).err().map(|no| no.why)
}

#[test]
fn a_link_stays_when_every_step_up_is_taken_from_its_own_folder() {
    for system in System::ALL {
        for (at, text) in [
            ("l", "a.txt"),
            ("l", "."),
            ("l", "./sub//a.txt"),
            ("l", "sub/."),
            ("d/l", ".."),
            ("d/l", "../"),
            ("d/l", "../plans/june.txt"),
            ("a/b/l", ".././../x"),
            ("l", "..."),
            ("l", "..a/b.."),
            ("d/l", "bücher/ä.txt"),
        ] {
            // Windows drops a dot at the end of a name, so `...` and `b..` are none there.
            let expected = (system == System::Windows && (text == "..." || text.ends_with(".."))) && text != "..";
            assert_eq!(why(at, text, system).is_some(), expected, "{at} -> {text} on {}", system.label());
        }
    }
}

#[test]
fn a_link_that_can_lead_out_is_none() {
    for system in System::ALL {
        for (at, text, expected) in [
            ("l", "", WhyOut::Empty),
            ("l", "/etc/passwd", WhyOut::Absolute),
            ("l", "//server/share", WhyOut::Absolute),
            ("l", "..", WhyOut::Climbs),
            ("l", "./../x", WhyOut::Climbs),
            ("d/l", "../../x", WhyOut::Climbs),
            ("d/e/l", "../../../x", WhyOut::Climbs),
            ("l", "d/up/../.ssh/id_ed25519", WhyOut::UpAfterName),
            ("l", "d/..", WhyOut::UpAfterName),
            ("d/l", "../d/./..", WhyOut::UpAfterName),
            ("l", ".git/hooks", WhyOut::Name(WhyNot::Git)),
            ("l", "sub/GIT~1/config", WhyOut::Name(WhyNot::Git)),
        ] {
            assert_eq!(why(at, text, system), Some(expected), "{at} -> {text} on {}", system.label());
        }
    }
    assert_eq!(why("l", &"a/".repeat(rel::MOST_NAMES + 1), System::Linux), Some(WhyOut::TooDeep));
    assert_eq!(why("l", &"a/".repeat(rel::MOST_NAMES), System::Linux), None);
    assert_eq!(why("l", &"./".repeat(LONGEST_LINK), System::Linux), Some(WhyOut::TooLong));
}

#[test]
fn a_link_is_read_as_the_system_reads_it() {
    let colon = Some(WhyOut::Name(WhyNot::Name(NameProblem::Colon)));
    for (text, on_windows) in [
        ("a\\..\\..\\x", Some(WhyOut::UpAfterName)),
        ("..\\x", Some(WhyOut::Climbs)),
        ("\\windows", Some(WhyOut::Absolute)),
        ("C:x", colon),
        ("a.txt:s", colon),
        ("sub/NUL", Some(WhyOut::Name(WhyNot::Name(NameProblem::DeviceName)))),
    ] {
        assert_eq!(why("l", text, System::Windows), on_windows, "{text}");
        assert_eq!(why("l", text, System::Linux), None, "{text}: ordinary letters of a name there");
    }
}

#[test]
fn a_link_of_a_job_may_lead_into_its_repository() {
    let at = Rel::parse_with_git("work/l", WhyGit::RepositoryOfTheJob).unwrap();
    assert_eq!(InnerLink::read(&at, "../.git/HEAD").unwrap().text(), "../.git/HEAD");
    assert_eq!(InnerLink::read(&at, "../../.git/HEAD").unwrap_err().why, WhyOut::Climbs);
}

#[test]
fn the_message_says_what_is_wrong() {
    let at = Rel::parse("l").unwrap();
    for (text, says) in [("a/../b", "\"a/../b\": it has a \"..\" behind a name"), (".git", "whose settings can name programs"), ("/etc", "the top of the disk")] {
        let said = InnerLink::read(&at, text).unwrap_err().to_string();
        assert!(said.contains(says), "{said}");
    }
    assert!(InnerLink::read(&at, "x".repeat(9000)).unwrap_err().to_string().len() < 400);
}

/// The two links of the module's text and every other pair out of a few words, made on the disk in both orders. The control: by the count of
/// the `..` alone some pair does lead out, so the disk does what the text above says.
#[cfg(unix)]
#[test]
fn no_two_links_lead_out_together() {
    use std::{fs, os::unix::fs::symlink, path::Path};

    /// The count of the words alone.
    fn by_count(at: &str, text: &str) -> bool {
        let mut deep = at.split('/').count() - 1;
        text.split('/').all(|part| match part {
            ".." if deep == 0 => false,
            ".." => {
                deep -= 1;
                true
            }
            _ => {
                deep += 1;
                true
            }
        })
    }

    let folder = crate::test_folder::TempDir::new("two-links");
    let top = folder.path().join("drive");
    fs::create_dir_all(top.join("d/e")).unwrap();
    fs::write(folder.path().join("secret"), "s").unwrap();
    fs::write(top.join("secret"), "own").unwrap();
    let real = top.canonicalize().unwrap();
    let words = ["..", "d", "e", "up", "note", "secret"];
    let mut texts: Vec<String> = words.iter().map(ToString::to_string).collect();
    for _ in 0..2 {
        let longer: Vec<String> = texts.iter().flat_map(|text| words.iter().map(move |word| format!("{text}/{word}"))).collect();
        texts.extend(longer);
        texts.sort();
        texts.dedup();
    }
    let leads_out = |link: &Path| link.canonicalize().is_ok_and(|to| !to.starts_with(&real));
    let (mut tried, mut fooled) = (0, 0);
    let kept = |at: &str, text: &str| InnerLink::read(&Rel::parse(at).unwrap(), text).is_ok();
    let (first, second) = ("d/up", "note");
    for one in texts.iter().filter(|text| by_count(first, text)) {
        symlink(one, top.join(first)).unwrap();
        for two in texts.iter().filter(|text| by_count(second, text)) {
            symlink(two, top.join(second)).unwrap();
            let out = leads_out(&top.join(first)) || leads_out(&top.join(second));
            if kept(first, one) && kept(second, two) {
                assert!(!out, "{first} -> {one} and {second} -> {two}");
                tried += 1;
            } else if out {
                fooled += 1;
            }
            fs::remove_file(top.join(second)).unwrap();
        }
        fs::remove_file(top.join(first)).unwrap();
    }
    assert!(tried > 1000, "{tried} pairs were kept");
    assert!(fooled > 0, "the count of the words alone lets no pair lead out: this test shows nothing");
}
