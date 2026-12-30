//! A small list of orders for the tests, and on Unix the work behind them.

use serde::{Deserialize, Serialize};

use crate::{Attached, Digest, Does, OrderSet, Release, Role, SecretText};
#[cfg(unix)]
pub use {
    wire::{wire, Line, Opens, Program, Wire},
    work::{owned, ToyWork, LIMIT, RULE},
};

/// The app and the machine of a test.
#[cfg(unix)]
mod wire;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Toy {
    Name { name: String },
    Password {
        #[serde(with = "crate::secret")]
        password: SecretText,
    },
    /// Changes a rule that can go back, and ends in this way.
    Rule { rule: String, way: Way },
    Package { sha384: Digest, bytes: u64 },
    /// Only looks.
    Look,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    Made,
    /// It says that it is done, and never finished its change.
    Forgets,
    Stops,
    /// It writes a file that it did not name.
    WritesAnother,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToyDone {
    Named(String),
    Ruled,
    Has(Digest),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToyNo {
    NoUndo,
    Broken,
}

impl OrderSet for Toy {
    const NAME: &'static str = "toy";
    const VERSION: u32 = 7;
    const RELEASE: Release = Release::read("0.0.2").unwrap();
    type Done = ToyDone;
    type No = ToyNo;

    fn word(&self) -> &'static str {
        match self {
            Toy::Name { .. } => "name",
            Toy::Password { .. } => "password",
            Toy::Rule { .. } => "rule",
            Toy::Package { .. } => "package",
            Toy::Look => "toy-look",
        }
    }

    fn least(&self) -> Role {
        match self {
            Toy::Name { .. } | Toy::Password { .. } | Toy::Rule { .. } | Toy::Look => Role::Admin,
            Toy::Package { .. } => Role::Owner,
        }
    }

    fn does(&self) -> Does {
        match self {
            Toy::Name { .. } | Toy::Password { .. } | Toy::Rule { .. } | Toy::Package { .. } => Does::Changes,
            Toy::Look => Does::Looks,
        }
    }

    fn attached(&self) -> Attached {
        match self {
            Toy::Package { sha384, bytes } => Attached::File { sha384: *sha384, bytes: *bytes },
            Toy::Name { .. } | Toy::Password { .. } | Toy::Rule { .. } | Toy::Look => Attached::Nothing,
        }
    }
}

#[cfg(unix)]
mod work {
    use std::{path::Path, time::Duration};

    use super::{Toy, ToyDone, ToyNo, Way};
    use crate::{
        server::{Again, Carried, CarriedBy, Desk, FileOf, NotAgain, NotChanged, Place, Right, Work},
        testing::{content, Owned},
        Digest, Left,
    };

    pub const RULE: &str = "/etc/toy.conf";
    pub const LIMIT: Duration = Duration::from_secs(300);

    /// A machine with an owner and the old rule.
    pub fn owned(name: &str) -> Owned<ToyWork> {
        let owned = Owned::new(name, ToyWork::default());
        owned.bed.put(RULE, "old rule");
        owned
    }

    /// The program of the test. `fails`: its service does not take the old rule back.
    #[derive(Default)]
    pub struct ToyWork {
        pub fails: bool,
        pub reloaded: u32,
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    pub enum Reload {
        Service,
    }

    impl Again for ToyWork {
        type Again = Reload;

        fn again(&mut self, what: &Reload, _place: &Place) -> Result<(), NotAgain> {
            match what {
                Reload::Service if self.fails => Err(NotAgain),
                Reload::Service => {
                    self.reloaded += 1;
                    Ok(())
                }
            }
        }
    }

    impl Work for ToyWork {
        type Orders = Toy;
        const FILE_MOST: u64 = 1000;

        fn rights(order: &Toy) -> &'static [Right] {
            match order {
                Toy::Name { .. } | Toy::Password { .. } | Toy::Package { .. } | Toy::Look => &[],
                Toy::Rule { .. } => &[Right::Network],
            }
        }

        fn carry_out(&mut self, order: Toy, desk: &mut Desk<'_, ToyWork>) -> CarriedBy<ToyWork> {
            match order {
                Toy::Name { name } => Carried::Done(ToyDone::Named(name)),
                Toy::Look => Carried::Done(ToyDone::Named("looked".to_string())),
                Toy::Password { password } => Carried::Done(ToyDone::Named(password.expose().len().to_string())),
                Toy::Package { .. } => match desk.file() {
                    FileOf::Here(file) => match file.whole() {
                        Ok(bytes) => Carried::Done(ToyDone::Has(Digest::of(&bytes))),
                        Err(_) => Carried::NotSeen,
                    },
                    FileOf::Nothing => Carried::No(ToyNo::Broken),
                },
                Toy::Rule { rule, way } => {
                    let Ok(mut change) = desk.with_undo(&[Path::new(RULE)], vec![Reload::Service], LIMIT) else { return Carried::No(ToyNo::NoUndo) };
                    if way == Way::WritesAnother {
                        assert_eq!(change.put(Path::new("/etc/other.conf"), &content(&rule)), Err(NotChanged::NotNamed));
                        return Carried::No(ToyNo::Broken);
                    }
                    change.put(Path::new(RULE), &content(&rule)).unwrap();
                    match way {
                        Way::Made => match change.made() {
                            Ok(()) => Carried::Done(ToyDone::Ruled),
                            Err(_) => Carried::Stopped { why: ToyNo::NoUndo, left: Left::Changed },
                        },
                        Way::Forgets | Way::WritesAnother => Carried::Done(ToyDone::Ruled),
                        Way::Stops => Carried::Stopped { why: ToyNo::Broken, left: Left::AsBefore },
                    }
                }
            }
        }
    }
}
