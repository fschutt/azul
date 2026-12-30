use std::cell::RefCell;

use azlin_known::Read;
use azlin_run_program::Input;

use super::*;
use crate::server::system::{text_of, Said};

/// A Debian whose package manager ends each step as the test says.
struct Debian {
    steps: RefCell<Vec<(&'static str, Answered)>>,
    there: RefCell<Stands>,
}

impl Debian {
    fn answer(&self, program: &str, words: &[&str], _input: &str) -> Answered {
        if program == "dpkg-query" {
            return match *self.there.borrow() {
                Stands::Installed => Answered::Well("installed".to_string()),
                // what dpkg says of a package that was removed
                Stands::Missing => Answered::Well("config-files".to_string()),
                Stands::NotKnown => Answered::NotThere,
            };
        }
        assert_eq!((program, words.iter().filter(|word| **word == "apt-get").count()), ("systemd-run", 1));
        let (step, answer) = self.steps.borrow_mut().remove(0);
        assert!(words.contains(&step), "{words:?} and not {step}");
        if step == "install" && answer != Answered::Badly {
            *self.there.borrow_mut() = Stands::Installed;
        }
        answer
    }
}

impl System for Debian {
    fn path(&self, _program: &str) -> Read<std::path::PathBuf> {
        Read::NotThere
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        self.answer(program, words, text_of(&input)).into()
    }
}

fn debian(there: Stands, steps: &[(&'static str, Answered)]) -> Debian {
    Debian { steps: RefCell::new(steps.to_vec()), there: RefCell::new(there) }
}

fn well() -> Answered {
    Answered::Well(String::new())
}

#[test]
fn whether_the_package_is_there_decides_and_not_how_a_step_ended() {
    // the system fetches its lists itself at this moment, so the first step fails
    let busy = debian(Stands::Missing, &[("update", Answered::Badly), ("install", well())]);
    assert_eq!((install(&busy, "nftables"), busy.steps.borrow().len()), (Ok(Came::Installed), 0));
    // the answer of the second step was lost
    let lost = debian(Stands::Missing, &[("update", well()), ("install", Answered::NoAnswer)]);
    assert_eq!(install(&lost, "nftables"), Ok(Came::Installed));
    // old lists: the first try finds no such file, the second one has the new lists
    let again = debian(Stands::Missing, &[("update", Answered::Badly), ("install", Answered::Badly), ("update", well()), ("install", well())]);
    assert_eq!((install(&again, "nftables"), again.steps.borrow().len()), (Ok(Came::Installed), 0));
}

#[test]
fn two_tries_are_enough_and_another_system_is_left_alone() {
    let never = [("update", well()), ("install", Answered::Badly), ("update", well()), ("install", Answered::Badly)];
    assert_eq!(install(&debian(Stands::Missing, &never), "nftables"), Err(NoPackage::Refused));
    assert_eq!(install(&debian(Stands::NotKnown, &[]), "nftables"), Err(NoPackage::OtherSystem));
    assert_eq!(install(&debian(Stands::Installed, &[]), "nftables"), Ok(Came::WasThere));
}
