//! What a program can be told, and to whom an order goes.

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{frame, Digest, Number, Release, Role, ServerId};

/// The list of orders of one program: an enum with a variant for each order. The program and the app use the same type.
///
/// ```
/// use azlin_orders::{Does, OrderSet, Release, Role};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Serialize, Deserialize)]
/// #[serde(rename_all = "kebab-case", deny_unknown_fields)]
/// enum Orders {
///     OpenPort { port: u16 },
/// }
///
/// #[derive(Serialize, Deserialize)]
/// enum Done {
///     PortOpen,
/// }
///
/// #[derive(Serialize, Deserialize)]
/// enum No {
///     PortTaken,
/// }
///
/// impl OrderSet for Orders {
///     const NAME: &'static str = "door";
///     const VERSION: u32 = 1;
///     const RELEASE: Release = Release::read("1.4.2").unwrap();
///     type Done = Done;
///     type No = No;
///
///     fn word(&self) -> &'static str {
///         match self {
///             Orders::OpenPort { .. } => "open-port",
///         }
///     }
///
///     fn least(&self) -> Role {
///         match self {
///             Orders::OpenPort { .. } => Role::Admin,
///         }
///     }
///
///     fn does(&self) -> Does {
///         match self {
///             Orders::OpenPort { .. } => Does::Changes,
///         }
///     }
/// }
/// ```
pub trait OrderSet: Serialize + DeserializeOwned {
    /// The name of the program, for example `azlin-root`. Letters, digits and `-`.
    const NAME: &'static str;
    /// Goes up with every change of an order, a result or a reason. Two versions do not talk to each other, except about a new program.
    const VERSION: u32;
    /// The version of the program that this list was built with, for example `Release::read(env!("CARGO_PKG_VERSION")).unwrap()`. An app replaces an
    /// older program on a machine, also when both have the same orders. So it goes up with every change that has to reach the machines.
    const RELEASE: Release;
    /// What an order that was carried out answers.
    type Done: Serialize + DeserializeOwned;
    /// Why this program did not carry an order out. What all programs have in common is in [`crate::Refusal`].
    type No: Serialize + DeserializeOwned;

    /// The order in one word, for the record on the machine. No value of the order may be in it: the record outlives a password.
    fn word(&self) -> &'static str;

    /// Who may give this order at least. There is no default, so a new order does not compile before somebody has decided it.
    ///
    /// [`Role::Owner`] is right for every order through which an admin could get more rights than the role has: whatever puts a program, a unit of
    /// systemd, a rule of `sudo` or a file of root there whose content the order chooses.
    fn least(&self) -> Role;

    /// Whether the order changes anything. There is no default here either.
    fn does(&self) -> Does;

    /// The file that comes after the order, for example a package.
    fn attached(&self) -> Attached {
        Attached::Nothing
    }
}

/// What an order does on the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// It only reads. The record of the last order stays as it is: an app that looks once a minute would otherwise push the last change out of it, and
    /// the owner could not see any more who made it.
    Looks,
    Changes,
}

/// What follows an order on the same connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attached {
    Nothing,
    /// So many bytes. The digest is in the signed order, so the file needs no signature of its own.
    File { sha384: Digest, bytes: u64 },
}

/// Which list of orders, in which version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetName {
    pub name: String,
    pub version: u32,
}

/// The address of an order. It is signed together with the order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub server: ServerId,
    pub number: Number,
    pub set: SetName,
}

/// An order of the frame, or one of the program's own list.
#[derive(Debug)]
pub enum Act<S> {
    Frame(frame::Order),
    Own(S),
}

impl<S: OrderSet> Act<S> {
    #[must_use]
    pub fn set(&self) -> SetName {
        match self {
            Act::Frame(_) => SetName { name: frame::Order::NAME.to_string(), version: frame::Order::VERSION },
            Act::Own(_) => SetName { name: S::NAME.to_string(), version: S::VERSION },
        }
    }

    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Act::Frame(order) => order.word(),
            Act::Own(order) => order.word(),
        }
    }

    #[must_use]
    pub fn least(&self) -> Role {
        match self {
            Act::Frame(order) => order.least(),
            Act::Own(order) => order.least(),
        }
    }

    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Act::Frame(order) => order.does(),
            Act::Own(order) => order.does(),
        }
    }

    #[must_use]
    pub fn attached(&self) -> Attached {
        match self {
            Act::Frame(order) => order.attached(),
            Act::Own(order) => order.attached(),
        }
    }
}

/// Where the program with this name is on every machine. `/usr/local/bin` is a real folder on each Linux, and `/usr/local/sbin` is a link on some.
#[must_use]
pub fn program_path(name: &str) -> String {
    format!("/usr/local/bin/{name}")
}

/// The folder of a program on every machine. Only root can look into it.
#[must_use]
pub(crate) fn home_path(name: &str) -> String {
    format!("/var/lib/{name}")
}

/// Where the app puts the program for its first start. It is not beside the program itself: on an older Debian the group `staff` may write in
/// `/usr/local/bin`, and could change the file before it starts.
#[must_use]
pub(crate) fn copied_path(name: &str) -> String {
    format!("{}/copied", home_path(name))
}
