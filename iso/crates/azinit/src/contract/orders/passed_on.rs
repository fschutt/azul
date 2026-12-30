//! An order to the machine on its way from the storage to init: two files on tmpfs.
//!
//! ```text
//!  s3d   writes  /run/azlin/orders/<id>.order     what the operator signed, and what s3d knows about the connection
//!  init  takes it, and writes  <id>.answer        the line of the desk, which goes to AzCtl as it is
//! ```
//!
//! init believes none of it. The order has its signature, and each row of a map key has the word of the root key, whose name stands in the
//! `node.toml` that only init reads.

use std::path::{Path, PathBuf};

use azlin_known::Read;
use azlin_orders::server::Moment;
use azlin_orders::{HexBytes, ServerId};
use azlin_proto::placement::sign::KeyRow;
use azlin_wire::ids::DeskSalt;
use serde::{Deserialize, Serialize};

/// Where an order waits for init. s3d writes there, and init makes the folder at its start.
pub const FOLDER: &str = "/run/azlin/orders";

/// The most bytes of a [`PassedOn`] that init reads: an order of 64 KiB, and the rows of the map keys.
pub const PASSED_MOST: u64 = 1 << 20;

/// The file in [`crate::contract::files::HEALTH_DIR`] with the salt of the desk of the machine, 64 hexadecimal digits. Only init writes there.
pub const SALT_FILE: &str = "orders-salt";

/// What stands in [`SALT_FILE`] on a server whose network an order cannot change.
pub const NO_DESK: &str = "";

const ORDER: &str = "order";
const ANSWER: &str = "answer";

/// What the storage hands to init.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PassedOn {
    /// When the connection began over which the order came. `None`: the storage could not read the clock of the kernel.
    ///
    /// A storage that somebody took over can lie here. It still has no yes, because that is an order too, and only the operator signs one.
    pub connected: Option<Moment>,
    /// The map keys as the storage has them.
    pub keys: Vec<KeyRow>,
    /// The order as it came.
    pub order: HexBytes,
}

impl PassedOn {
    #[must_use]
    pub fn began(&self) -> Read<Moment> {
        // without the moment no connection counts as a new one
        self.connected.map_or(Read::NotThere, Read::Known)
    }
}

/// What stands in [`SALT_FILE`].
#[must_use]
pub fn salt_text(salt: &DeskSalt) -> String {
    ServerId(*salt.as_bytes()).to_string()
}

/// The salt in [`SALT_FILE`]. `None`: it is no salt.
#[must_use]
pub fn salt_of(text: &str) -> Option<DeskSalt> {
    let text = serde_json::Value::from(text.trim());
    let ServerId(salt) = serde_json::from_value(text).ok()?;
    Some(DeskSalt::from_bytes(salt))
}

/// The file in which an order waits for init.
#[must_use]
pub fn order_file(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.{ORDER}"))
}

/// The file in which its answer comes.
#[must_use]
pub fn answer_file(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.{ANSWER}"))
}

/// The id of the order that waits in `file`. `None`: it is another file.
#[must_use]
pub fn id_of(file: &Path) -> Option<&str> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let id = file.file_name()?.to_str()?.strip_suffix(ORDER)?;
    let id = id.strip_suffix('.')?;
    (!id.is_empty() && id.chars().all(plain)).then_some(id)
}
