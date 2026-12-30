//! A computer of a person, as the client process has it: its folder, its sign-in, and what it shows a node.
//!
//! The functions of `azcloud_kit::devices` do all of it, the same ones that `azdrive` and the windows call.
//! They wait for the network on the thread that calls them, so each call here goes to a thread of its own.
//!
//! | in the folder of a device | what |
//! |---|---|
//! | `computer/` | the state folder of its account, a copy of the one that the opening of the account has made |
//! | `newest.json`, `log/` | what the test's own app writes down ([`entries`](super::entries)) |

use std::path::{Path, PathBuf};
use std::sync::Arc;

use azlin_client::{
    Account, ClientSettings, ClientVersion, HelloNeeds, Holder, Introduction, Limits, NoCredential,
    NodeAt, NotDone, Platform, Uploads,
};
use azcloud_kit::devices::{AccountFolder, Fault, ThisDevice, Way};
use azcloud_kit::space::{Lists, ListsNow};
use azcloud_kit::state::StateDir;
use azlin_regbase::{sign_hello_proof, AccountId, DocumentKey, Exporter, HelloFrom};
use azlin_seams::{OsEntropy, SpaceId};
use azlin_space_log::Author;
use azlin_wire::values::CredentialBytes;
use azul_storage::footprint::Allow;
use azul_storage::DriveError;
use rustls::crypto::CryptoProvider;

use super::keys::of_another_storage;
use super::orders::{Comes, Shows};

/// The version that the computers of the test say.
pub const VERSION: ClientVersion = ClientVersion::new(0, 1, 0);

/// The state folder in the folder of a device.
const STATE: &str = "computer";
/// The credential in the state folder of an account, with a few words around it: the one file that the next copy of the
/// same computer takes over.
pub const CREDENTIAL: &str = "account/credential";

/// The cryptography of the connections: aws-lc-rs with the hybrid key exchanges and no other. The list that
/// the library gives by itself has X25519 alone in it too, and the client refuses such a list.
pub fn provider() -> CryptoProvider {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    CryptoProvider {
        kx_groups: vec![kx_group::X25519MLKEM768, kx_group::SECP256R1MLKEM768],
        ..default_provider()
    }
}

/// What the client of a computer is started with.
#[derive(Clone)]
pub struct Settings {
    /// Where it reaches the nodes; none: where the line of the storage says.
    pub nodes: Option<Vec<NodeAt>>,
    pub limits: Limits,
    pub uploads: Option<Arc<dyn Uploads>>,
}

impl Settings {
    pub fn client(&self, folder: PathBuf, way: Way) -> ClientSettings {
        ClientSettings {
            folder,
            anchors: way.anchors,
            nodes: match &self.nodes {
                Some(nodes) => nodes.clone(),
                None => way.nodes,
            },
            version: VERSION,
            platform: Platform::Server,
            limits: self.limits,
            provider: Arc::new(provider()),
            uploads: self.uploads.clone(),
        }
    }
}

/// The folder of an account at `path`. Its keys lie in a file there, since a server has no keychain.
///
/// # Errors
/// The disk.
pub fn account_folder(path: &Path) -> Result<AccountFolder, Fault> {
    let state = StateDir::open(path)?;
    Ok(AccountFolder::of(
        &state.allowing_plain_secrets(Allow::PlainSecrets),
    ))
}

/// Runs something that waits for the network or the disk on a thread that may wait.
///
/// # Errors
/// Those of `work`, or its thread has broken off.
pub async fn waits<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Fault> + Send + 'static,
) -> Result<T, Fault> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|broken| Fault::Computer(format!("a thread broke off: {broken}")))?
}

/// A computer that is signed in.
pub struct Computer {
    device: ThisDevice,
    lists: Arc<dyn Lists>,
    comes: Comes,
    /// What the lists of its own first space said before it began to show something else.
    before: Option<ListsNow>,
}

impl Computer {
    /// Signs in with the state folder in `folder`. When there is none yet, it begins with a copy of `first`.
    ///
    /// Also a computer that will show something wrong signs in as it should first, and reads the lists of its own
    /// space. So whatever is refused afterwards is refused for that one thing.
    ///
    /// # Errors
    /// The disk, or no node lets it in.
    pub fn open(
        folder: &Path,
        first: &Path,
        settings: Settings,
        space: SpaceId,
        comes: Comes,
    ) -> Result<Computer, Fault> {
        let state = folder.join(STATE);
        begin_with(&state, first).map_err(Fault::Computer)?;
        let starts = move |folder: PathBuf, way: Way| settings.client(folder, way);
        let device = ThisDevice::open(&account_folder(&state)?, &starts)?;
        let before = match before(&device, comes) {
            Ok(before) => before,
            Err(why) => {
                device.stop();
                return Err(why);
            }
        };
        Ok(Computer {
            lists: device.lists_of(space),
            device,
            comes,
            before,
        })
    }

    pub fn device(&self) -> &ThisDevice {
        &self.device
    }

    pub fn key(&self) -> &DocumentKey {
        self.device.signer()
    }

    /// Who may write in the space now, and who this computer is there.
    ///
    /// # Errors
    /// The lists could not be read.
    pub async fn lists(&self) -> Result<ListsNow, DriveError> {
        if let Some(before) = &self.before {
            return Ok(before.clone());
        }
        let lists = Arc::clone(&self.lists);
        let read = tokio::task::spawn_blocking(move || lists.now()).await;
        read.map_err(|broken| DriveError::Io(format!("a thread broke off: {broken}")))?
    }

    /// Gives the newest credential back to `first`, for the next copy of this computer. Without that a copy that is
    /// made after a quarter of an hour begins with one that has run out, and needs a new one before it can read
    /// anything. That may be the moment at which the test has taken the majority of the servers away.
    ///
    /// # Errors
    /// The disk.
    pub fn gives_back(&self, folder: &Path, first: &Path) -> Result<(), String> {
        match self.comes {
            Comes::AsAMember => {}
            Comes::AsAStranger(_) => return Ok(()),
        }
        let (newest, into) = (folder.join(STATE).join(CREDENTIAL), first.join(CREDENTIAL));
        let fault = |e: std::io::Error| format!("{}: {e}", into.display());
        let beside = into.with_extension("new");
        std::fs::copy(&newest, &beside).map_err(fault)?;
        std::fs::rename(&beside, &into).map_err(fault)
    }
}

/// Makes a computer show what its orders say. The answer is what its lists said until then; none for a member, who
/// reads them anew each time.
fn before(device: &ThisDevice, comes: Comes) -> Result<Option<ListsNow>, Fault> {
    let shows = match comes {
        Comes::AsAMember => return Ok(None),
        Comes::AsAStranger(shows) => shows,
    };
    let own = device.first_space()?;
    let lists = device.lists_of(own).now().map_err(Fault::from)?;
    let other = |credential| {
        Arc::new(Wrong {
            itself: device.introduces(),
            account: device.account(),
            author: lists.author,
            key: Arc::clone(device.signer()),
            shows: credential,
        })
    };
    match shows {
        Shows::ItsOwn => {}
        Shows::AnotherKey => {
            let random = DocumentKey::generate(&mut OsEntropy);
            let random = random.map_err(|e| Fault::Computer(format!("{e:?}")))?;
            device.client().sign_in(other(Shown::Key(random)));
        }
        Shows::AnotherConnection => device.client().sign_in(other(Shown::Connection)),
        Shows::AnotherStorage => {
            let made = of_another_storage(&device.account(), &lists.author, device.signer());
            let made = made.map_err(Fault::Computer)?;
            device.client().sign_in(other(Shown::Credential(made)));
        }
    }
    Ok(Some(lists))
}

/// A device that shows one wrong thing. All the rest is its own.
struct Wrong {
    itself: Arc<dyn Account>,
    account: AccountId,
    author: Author,
    key: Arc<DocumentKey>,
    shows: Shown,
}

/// The wrong thing.
enum Shown {
    /// A proof by this key, which is not the one in the credential.
    Key(DocumentKey),
    /// A proof for another connection.
    Connection,
    /// This credential, with a right proof.
    Credential(Vec<u8>),
}

impl Account for Wrong {
    fn hello_needs(&self) -> HelloNeeds {
        HelloNeeds::Nothing
    }

    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        let proof = |key: &DocumentKey| {
            let from = HelloFrom::Device(self.author.device);
            let proof = sign_hello_proof(&from, &self.account, exporter, key, &mut OsEntropy);
            proof.map(Holder::Key).map_err(|_| NoCredential)
        };
        match &self.shows {
            Shown::Key(key) => Ok(Introduction {
                credential: self.itself.hello(exporter)?.credential,
                holder: proof(key)?,
            }),
            // no two connections have the same exporter, so this one belongs to none
            Shown::Connection => {
                let another = Exporter::from_bytes(exporter.as_bytes().map(|byte| !byte));
                self.itself.hello(&another)
            }
            Shown::Credential(made) => Ok(Introduction {
                credential: CredentialBytes::new(made.clone()).ok_or(NoCredential)?,
                holder: proof(&self.key)?,
            }),
        }
    }
}

/// Copies the state folder `first` to `state`, when nothing is there. The copy is there whole or not at all: a
/// process that is killed in the middle leaves a folder with another name.
fn begin_with(state: &Path, first: &Path) -> Result<(), String> {
    if crate::ctl::look::present(state).map_err(|e| format!("{e:#}"))? {
        return Ok(());
    }
    let half = state.with_extension(format!("half-{}", std::process::id()));
    copy_folder(first, &half)?;
    std::fs::rename(&half, state).map_err(|e| format!("{}: {e}", state.display()))
}

fn copy_folder(from: &Path, to: &Path) -> Result<(), String> {
    let fault = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir(to).map_err(|e| fault(to, e))?;
    for entry in std::fs::read_dir(from).map_err(|e| fault(from, e))? {
        let entry = entry.map_err(|e| fault(from, e))?;
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().map_err(|e| fault(&from, e))?.is_dir() {
            copy_folder(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| fault(&from, e))?;
        }
    }
    Ok(())
}

/// Why no account was opened, or no computer signed in, for the next try: a storage that gave no answer may give one
/// in a moment. Everything else stays as it is.
pub fn may_go_better(why: &Fault) -> bool {
    match why {
        Fault::NoAnswer(why) => match why {
            NotDone::NoNode(_) | NotDone::Refused(_) => !why.is_final(),
            NotDone::Later { .. }
            | NotDone::NoAnswer(_)
            | NotDone::Unknown(_)
            | NotDone::NoMapYet
            | NotDone::NoWord(_) => true,
            NotDone::NoRightAnyMore | NotDone::Map(_) | NotDone::Stopped | NotDone::Disk(_) => {
                false
            }
        },
        Fault::NoTime(_) | Fault::Busy | Fault::InUse | Fault::TooManyTries => true,
        Fault::BadList { why, .. } => !why.is_alarm(),
        Fault::NoAccount
        | Fault::HalfOpened
        | Fault::HasAccount
        | Fault::SignedOut(_)
        | Fault::Waits { .. }
        | Fault::NoCredential(_)
        | Fault::BadCredential(_)
        | Fault::NoPersonKey(_)
        | Fault::NotOpened(_)
        | Fault::OtherKind { .. }
        | Fault::NoRestore(_)
        | Fault::Passkey(_)
        | Fault::NotLetIn(_)
        | Fault::NotTakenOut(_)
        | Fault::NoSpace(_)
        | Fault::NoSpaceKnown
        | Fault::Paper(_)
        | Fault::Invitation(_)
        | Fault::Drive(_)
        | Fault::NoNewKey(_)
        | Fault::NoKeys(_)
        | Fault::CodeTooOld
        | Fault::OtherAccount
        | Fault::BadNote(_)
        | Fault::NotConfirmed
        | Fault::PlainSecrets(_)
        | Fault::Keychain(_)
        | Fault::Computer(_) => false,
    }
}
