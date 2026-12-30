//! A mail server that is not there: the sample run and the tests give it the orders of a real one ([`crate::mail_setup::MailOrders`]).
//!
//! It remembers what the orders made, so a second look shows what the first order did. An upgrade goes one step further with each look, and so does the copy of
//! older mail.

use std::{
    collections::BTreeSet,
    sync::{Mutex, MutexGuard, PoisonError},
};

use azlin_orders::{send::Processor, SecretText};

use crate::{
    server_orders::{
        program::{
            Answers, Certificate, Data, Difference, Domain, Done, Is, KeyKind, Machine, OlderMail, Order, Part, Program, PublicKey, Runs, Stand, Step, Trouble, Upgrade, Version, Waiting,
        },
        Seen,
    },
    stalwart_plan::MAIL_PORTS,
    words::{Outcome, Words},
};

/// The version that a sample server runs, older than the one that this app installs.
pub const OLD: Version = Version { major: 1, minor: 2, patch: 4 };
const GIB: u64 = 1 << 30;

/// How the new version turns out after an upgrade, and whether the copy before a set-up works.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Newer {
    #[default]
    Good,
    /// It has these troubles, so the old one comes back.
    Worse(BTreeSet<Trouble>),
    /// The server works on it, and answers with these words until [`SampleMail::refuse`] takes them back.
    Unwatched(Words),
}

struct State {
    stand: Stand,
    /// There is mail of this version, and no copy of it.
    older: Option<Version>,
    newer: Newer,
    orders: Vec<Order>,
    refuses: Option<Words>,
}

/// The mail server.
pub struct SampleMail(Mutex<State>);

fn keys() -> Vec<PublicKey> {
    let key = |selector: &str, kind, key: &str| PublicKey { selector: selector.into(), kind, key: key.to_string() };
    vec![
        key("v1-ed25519-sample", KeyKind::Ed25519, "11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo="),
        key("v1-rsa-sample", KeyKind::Rsa, "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A"),
    ]
}

fn ports() -> BTreeSet<u16> {
    MAIL_PORTS.iter().map(|(port, _)| *port).collect()
}

impl SampleMail {
    fn of(stand: Stand) -> SampleMail {
        SampleMail(Mutex::new(State { stand, older: None, newer: Newer::Good, orders: Vec::new(), refuses: None }))
    }

    /// A server without a mail server.
    #[must_use]
    pub fn missing() -> SampleMail {
        SampleMail::of(Stand {
            program: Program::None,
            brought: Seen::Known(BTreeSet::new()),
            runs: Seen::Known(Runs::No),
            answers: Answers::No,
            ports: Seen::Known(BTreeSet::new()),
            differs: vec![Difference { part: Part::Account, is: Is::Missing }, Difference { part: Part::Service, is: Is::Missing }],
            used: Seen::Known(12),
            certificate: Seen::NotKnown,
            domains: Seen::NotKnown,
            upgrade: Upgrade::None,
            older_mail: OlderMail::None,
            old_data: Seen::Known(0),
        })
    }

    /// A server whose mail server was taken away. The mail of the version `of` is still there.
    #[must_use]
    pub fn with_older_mail(of: Version) -> SampleMail {
        let sample = SampleMail::missing();
        sample.state().older = Some(of);
        sample
    }

    /// A mail server that runs, with the mail of `domain`.
    #[must_use]
    pub fn running(version: Version, domain: &str) -> SampleMail {
        SampleMail::of(Stand {
            program: Program::Is(version),
            brought: Seen::Known(BTreeSet::from([version])),
            runs: Seen::Known(Runs::Yes),
            answers: Answers::Yes,
            ports: Seen::Known(ports()),
            differs: Vec::new(),
            used: Seen::Known(41),
            certificate: Seen::Known(Certificate::Authority { ends: "2099-01-01T00:00:00Z".into() }),
            domains: Seen::Known(vec![Domain { name: domain.into(), keys: keys() }]),
            upgrade: Upgrade::None,
            older_mail: OlderMail::None,
            old_data: Seen::Known(0),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes what a look says.
    pub fn change(&self, change: impl FnOnce(&mut Stand)) {
        change(&mut self.state().stand);
    }

    /// What the next upgrade comes to.
    pub fn turns_out(&self, newer: Newer) {
        self.state().newer = newer;
    }

    /// Every order is refused with these words, or none any more.
    pub fn refuse(&self, words: Option<Words>) {
        self.state().refuses = words;
    }

    /// The version that runs.
    #[must_use]
    pub fn program(&self) -> Program {
        self.state().stand.program
    }

    /// The orders so far.
    #[must_use]
    pub fn orders(&self) -> Vec<Order> {
        self.state().orders.clone()
    }

    /// Carries out an order.
    ///
    /// # Errors
    ///
    /// The words of [`SampleMail::refuse`], or those that a real server has for an order that it cannot carry out.
    pub fn give(&self, order: &Order) -> Outcome<Done> {
        let mut state = self.state();
        state.orders.push(order.clone());
        if let Some(words) = &state.refuses {
            return Err(words.clone());
        }
        let State { stand, older, newer, refuses, .. } = &mut *state;
        let refused = |reason: &str| Err(Words::new("azworkspace-orders-refused").arg("host", "sample").arg("reason", reason));
        Ok(match order {
            Order::LookAtMachine => Done::Machine(Machine {
                system: Seen::Known("Debian GNU/Linux 13 (trixie)".into()),
                processor: Processor::X86_64,
                memory: Seen::Known(4 * GIB),
                free: Seen::Known(60 * GIB),
                address: Seen::Known(std::net::Ipv4Addr::new(203, 0, 113, 7)),
                openssh: Seen::Known("1:10.0p1-7".into()),
                waiting: Seen::Known(Waiting { all: 12, security: 2 }),
                program: stand.program,
            }),
            Order::Look { .. } => {
                let now = stand.clone();
                goes_on(stand, older, newer);
                Done::Looked(now)
            }
            Order::Bring { version, .. } => {
                if let Seen::Known(brought) = &mut stand.brought {
                    brought.insert(*version);
                }
                Done::Brought
            }
            Order::SetUp { version, domain, .. } => {
                if !matches!(&stand.brought, Seen::Known(brought) if brought.contains(version)) {
                    return refused("NotBrought");
                }
                if let OlderMail::Copies { .. } = stand.older_mail {
                    return Err(Words::new("azworkspace-mail-program-upgrading").arg("host", "sample"));
                }
                if let Some(of) = *older {
                    stand.older_mail = OlderMail::Copies { of, to: *version };
                    return Ok(Done::CopyBegun);
                }
                let SampleMail(new) = SampleMail::running(*version, &domain.to_string());
                let new = new.into_inner().unwrap_or_else(PoisonError::into_inner).stand;
                let certificate = if stand.program == Program::None { Seen::Known(Certificate::Own) } else { stand.certificate.clone() };
                *stand = Stand { brought: stand.brought.clone(), upgrade: stand.upgrade.clone(), old_data: stand.old_data.clone(), certificate, ..new };
                Done::SetUp(stand.clone())
            }
            Order::Upgrade { to } => match (stand.program, &stand.brought) {
                (Program::Is(from), Seen::Known(brought)) if *to > from && brought.contains(to) => {
                    stand.upgrade = Upgrade::Works { from, to: *to, step: Step::Copies, trouble: BTreeSet::new() };
                    stand.runs = Seen::Known(Runs::No);
                    if let Newer::Unwatched(words) = newer {
                        *refuses = Some(words.clone());
                    }
                    Done::UpgradeBegun
                }
                (Program::Is(_), Seen::Known(_)) => return refused("NotNewer"),
                (Program::Is(_) | Program::None | Program::Other | Program::NotKnown, _) => return refused("NotBrought"),
            },
            Order::GetCertificate { .. } => {
                stand.certificate = Seen::Known(Certificate::Authority { ends: "2099-01-01T00:00:00Z".into() });
                Done::CertificateAsked
            }
            Order::Restart => {
                (stand.runs, stand.answers, stand.ports) = (Seen::Known(Runs::Yes), Answers::Yes, Seen::Known(ports()));
                Done::Restarted
            }
            Order::DeleteOldData => {
                stand.old_data = Seen::Known(0);
                Done::OldDataDeleted
            }
            Order::ShowAdministrator => Done::Administrator { user: "admin".to_string(), password: SecretText::new("sample".to_string()) },
            Order::TakeAway => {
                (stand.program, stand.runs, stand.answers) = (Program::None, Seen::Known(Runs::No), Answers::No);
                Done::TakenAway
            }
        })
    }
}

/// The next step of an upgrade, or the end of a copy of older mail.
fn goes_on(stand: &mut Stand, older: &mut Option<Version>, newer: &Newer) {
    if let OlderMail::Copies { of, .. } = stand.older_mail {
        stand.older_mail = match newer {
            Newer::Good | Newer::Unwatched(_) => {
                *older = None;
                stand.old_data = Seen::Known(3 * GIB);
                OlderMail::None
            }
            Newer::Worse(_) => OlderMail::NotCopied { of },
        };
        return;
    }
    let Upgrade::Works { from, to, step, .. } = stand.upgrade.clone() else { return };
    let works = |step: Step, trouble: BTreeSet<Trouble>| Upgrade::Works { from, to, step, trouble };
    let runs_again = |stand: &mut Stand, version: Version| {
        (stand.program, stand.runs, stand.answers) = (Program::Is(version), Seen::Known(Runs::Yes), Answers::Yes);
    };
    stand.upgrade = match (step, newer) {
        (Step::Copies, _) => works(Step::Tests, BTreeSet::new()),
        (Step::Tests, Newer::Good | Newer::Unwatched(_)) => works(Step::Opens, BTreeSet::new()),
        (Step::Tests, Newer::Worse(_)) => works(Step::GoesBack, BTreeSet::new()),
        (Step::Opens, _) => {
            runs_again(stand, to);
            stand.old_data = Seen::Known(3 * GIB);
            Upgrade::Done { from, to, copy: format!("/var/lib/azlin-root/mail/{from}-1800000000").into() }
        }
        (Step::GoesBack, newer) => {
            runs_again(stand, from);
            stand.old_data = Seen::Known(3 * GIB);
            let why = match newer {
                Newer::Good | Newer::Unwatched(_) => BTreeSet::new(),
                Newer::Worse(why) => why.clone(),
            };
            let new = format!("/var/lib/azlin-root/mail/{to}-1800000000-went-back").into();
            Upgrade::WentBack { from, to, why, now: BTreeSet::new(), data: Data::FromTheCopy { new } }
        }
    };
}
