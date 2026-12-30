//! The desk of the machine, seen from the storage: this program hands the order on to init and brings the answer back.
//!
//! It never carries one out. Whoever takes the storage over holds an order that he cannot make, and init reads the signature again.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_known::Read;
use azlin_orders::{answer_line, Ended, HexBytes, Refusal, Unsure};
use azlin_wire::ids::DeskSalt;
use azlin_wire::limits::NODE_ANSWER_MOST;
use tokio::sync::Mutex;
use tokio::time::Instant;

use super::super::answer::Refused;
use super::{Asks, Signed};
use crate::contract::files::HEALTH_DIR;
use crate::contract::orders::passed_on::{answer_file, order_file, salt_of, PassedOn, SALT_FILE};
use crate::util::durable::{claim, DurableFile};
use crate::util::{present, safe_fs};

/// How long init may take. It looks at a new firewall for twenty seconds, and a disk that is given a file system stands in the same queue.
const PATIENCE: Duration = Duration::from_secs(90);

/// How often this program looks whether the answer is there.
const LOOKS: Duration = Duration::from_millis(200);

pub(super) enum MachineDesk {
    Init {
        folder: PathBuf,
        /// Only init writes there.
        salt: PathBuf,
        patience: Duration,
        /// One order after the other.
        turn: Mutex<()>,
    },
    /// This program runs without init, on the computer of a developer for example. Nobody here changes the network.
    Nobody,
}

impl MachineDesk {
    /// The desk behind `folder`, when init has made the folder.
    pub(super) fn in_folder(folder: &Path) -> MachineDesk {
        match present::dir(folder) {
            Ok(true) => MachineDesk::with(folder, Path::new(HEALTH_DIR), PATIENCE),
            Ok(false) => MachineDesk::Nobody,
            Err(why) => {
                log::error!(target: "azlin::operator", "{}: {why}", folder.display());
                MachineDesk::Nobody
            }
        }
    }

    pub(super) fn with(folder: &Path, of_init: &Path, patience: Duration) -> MachineDesk {
        MachineDesk::Init {
            folder: folder.to_path_buf(),
            salt: of_init.join(SALT_FILE),
            patience,
            turn: Mutex::new(()),
        }
    }

    pub(super) fn salt(&self) -> Result<DeskSalt, Refused> {
        let MachineDesk::Init { salt, .. } = self else {
            return Err(Refused::NotBuilt);
        };
        let text = match safe_fs::read_regular_string(salt, 128) {
            Ok(text) => text,
            // init has started a moment ago
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Err(Refused::NotNow),
            Err(why) => {
                log::error!(target: "azlin::operator", "{}: {why}", salt.display());
                return Err(Refused::NotReadable);
            }
        };
        salt_of(&text).ok_or(Refused::NotReadable)
    }

    /// Leaves the order for init and waits for the answer.
    pub(super) async fn order(&self, order: Signed, asks: Asks) -> Result<String, Refused> {
        let MachineDesk::Init {
            folder,
            patience,
            turn,
            ..
        } = self
        else {
            return Err(Refused::NotBuilt);
        };
        let until = Instant::now() + *patience;
        let Ok(_turn) = tokio::time::timeout_at(until, turn.lock()).await else {
            return line(&Ended::Refused(Refusal::Busy));
        };
        let id = crate::s3d::admin::request_id();
        let (order_file, answer_file) = (order_file(folder, &id), answer_file(folder, &id));
        let passed = PassedOn {
            connected: match asks.began {
                Read::Known(began) => Some(began),
                Read::NotThere | Read::NotKnown(_) => None,
            },
            keys: asks.trust.rows().to_vec(),
            order: HexBytes(order.0),
        };
        let passed = serde_json::to_vec(&passed).map_err(|_| Refused::NotReadable)?;
        let left = DurableFile::secret(&order_file).replace(&passed);
        left.map_err(|why| cannot(&order_file, &why))?;
        loop {
            match safe_fs::read_regular_string(&answer_file, NODE_ANSWER_MOST) {
                Ok(answer) => {
                    if let Err(why) = std::fs::remove_file(&answer_file) {
                        log::warn!(target: "azlin::operator", "{}: {why}", answer_file.display());
                    }
                    return Ok(answer);
                }
                Err(why) if why.kind() == io::ErrorKind::NotFound => {}
                Err(why) => return Err(cannot(&answer_file, &why)),
            }
            if Instant::now() >= until {
                break;
            }
            tokio::time::sleep(LOOKS).await;
        }
        match claim(&order_file) {
            // init has not begun, and now it never does
            Ok(true) => line(&Ended::Refused(Refusal::Busy)),
            Ok(false) => line(&Ended::NotKnown(Unsure::NoAnswer)),
            Err(why) => {
                log::error!(target: "azlin::operator", "{}: {why}", order_file.display());
                line(&Ended::NotKnown(Unsure::NoAnswer))
            }
        }
    }
}

fn cannot(file: &Path, why: &io::Error) -> Refused {
    log::error!(target: "azlin::operator", "{}: {why}", file.display());
    Refused::NotReadable
}

fn line(ended: &Ended<(), ()>) -> Result<String, Refused> {
    answer_line(ended).ok_or(Refused::NotReadable)
}
