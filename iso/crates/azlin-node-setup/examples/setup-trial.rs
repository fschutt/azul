//! `setup-trial`: gives the orders of `azlin-node-setup` to a real rescue system, one step at a time. For a virtual machine with disks that may be lost.
//!
//! ```text
//! setup-trial key FILE       makes the key that signs the test images of one trial, and prints its public half
//! setup-trial USER@HOST --port 22 --key FILE --work DIR --program FILE --image FILE --signer FILE STEP
//!
//! take                       brings the program there and makes this work folder its owner
//! look [DRIVER ..]           says what the server is and what stands against the image. The drivers are the ones that the test image claims to have
//! list                       prints the disks and keeps the list for the next steps
//! write DISK REST            writes the image. REST: unused, fresh or keep:ID
//! write-changed DISK         the same with one other bit in the image, which has to be refused
//! write-unsigned DISK        the same with a list that another key signed, which has to be refused
//! write-cut DISK             the same, and only half of the image follows, which has to be refused
//! clear DISK [may-go]        empties a disk, and ends the arrays, volumes and swap that the list shows on it
//! settings [CARD]            writes node.json. CARD is the number of the network card in it, and without one it is 96:00:03:a1:b2:c3
//! restart                    starts the server again
//! ```
//!
//! DISK is the serial number, or `place:` and the end of the bus path. The orders repeat the list that `list` kept, so a disk that changed since then is
//! refused.
//!
//! The key comes first, because the program trusts exactly this one. `--key` is another one, for ssh.
//!
//! ```text
//! AZLIN_RELEASE_PUBKEY=$(setup-trial key ~/trial/signer.key) cargo build -p azlin-node-setup --features trial --bin azlin-node-setup
//! ```

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use azlin_node_setup::{
    Disk, Done, Identity, Listed, NodeJson, OldNode, Order, Rest, Seen, SignedImage, Use, UseEnds,
};
use azlin_orders::{
    send::{bring, Brought, Command, Input, Known, Login, Reached, Sender, Way},
    Digest, Ended, Number, OsRng, PublicKey, Zeroizing,
};
use azlin_proto::{
    image::{sign_image, Artifact, Channel, ImageManifest, FORMAT},
    profile::Arch,
    random_bytes,
    relkey::{Purpose, ReleaseKey},
};
use azlin_run_program::{Env, Program, Run, Time, NETWORK, SYSTEM};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{sig_keygen, SigningKeys},
};

const HELP: &str = "setup-trial USER@HOST --port N --key FILE --work DIR --program FILE --image FILE --signer FILE take|look|list|write|write-changed|write-unsigned|write-cut|clear|settings|restart [DISK] [..], or first: setup-trial key FILE";
/// How long one order may take. Without help from the processor a virtual machine is slow.
const LIMIT: Duration = Duration::from_secs(1200);
const SETTINGS: &str = r#"{"v":1,"join_code":"azlin-join-v1:of-the-trial","net":[{"card":"CARD","fixed":[{"addr":"203.0.113.7/24","gw":"203.0.113.1"}]}]}"#;

/// The network card of the virtual machine.
const CARD: &str = "96:00:03:a1:b2:c3";

/// What a virtual machine needs.
static DRIVERS: [&str; 2] = ["ahci", "virtio-pci"];

type Text<T> = Result<T, String>;

fn named<E: std::fmt::Display>(what: &Path) -> impl Fn(E) -> String + '_ {
    move |error| format!("{}: {error}", what.display())
}

/// A new file that only this user can read. One that is there stays as it is.
fn keep_secret(path: &Path, bytes: &[u8]) -> Text<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(named(path))
}

/// Who signs the list of an image.
#[derive(Clone, Copy)]
enum Signer {
    /// The key that the program trusts.
    OfTheTrial,
    /// Somebody else.
    Stranger,
}

type Seed = Zeroizing<[u8; 32]>;

fn new_seed() -> Seed {
    let mut seed = Seed::default();
    random_bytes(&mut *seed);
    seed
}

fn test_key(seed: &[u8; 32]) -> Text<ReleaseKey> {
    ReleaseKey::from_seed(Purpose::Test, seed)
}

/// Makes the key of a trial. A program that trusts it writes everything that it signed, so it does not go where somebody could commit it.
fn new_signer(path: &Path) -> Text<ReleaseKey> {
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        Some(_) | None => Path::new("."),
    };
    for above in fs::canonicalize(folder).map_err(named(folder))?.ancestors() {
        match fs::symlink_metadata(above.join(".git")) {
            Ok(_) => {
                return Err(format!(
                    "{} is a repository, and no key goes there",
                    above.display()
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(named(above)(error)),
        }
    }
    let seed = new_seed();
    keep_secret(path, &*seed)?;
    test_key(&seed)
}

/// The `ssh` of this computer.
struct Ssh {
    place: String,
    port: String,
    key: PathBuf,
    work: PathBuf,
}

impl Way for Ssh {
    type Error = String;

    fn start(&self, command: Command, input: Input<'_>) -> Reached<String> {
        let input = match input.whole() {
            Ok(input) => input,
            Err(error) => return Reached::NotStarted(error.to_string()),
        };
        let words = [
            "-i".to_string(),
            self.key.display().to_string(),
            "-p".into(),
            self.port.clone(),
            "-o".into(),
            "BatchMode=yes".into(),
            "-o".into(),
            "StrictHostKeyChecking=accept-new".into(),
            "-o".into(),
            format!(
                "UserKnownHostsFile={}",
                self.work.join("known_hosts").display()
            ),
            self.place.clone(),
            command.text(),
        ];
        let run = Run::new(
            Program::on_path("ssh"),
            words,
            Env::ours(&[SYSTEM, NETWORK]),
            Time::AtMost(LIMIT),
        )
        .input(azlin_run_program::Input::Bytes(input));
        match run.run() {
            Ok(ran) => match ran.end {
                // ssh itself ends with 255 when there was no connection, or when it broke
                azlin_run_program::End::Code(255) => Reached::Broke(ran.err.text().into_owned()),
                azlin_run_program::End::Code(code) => {
                    if !ran.err.bytes.is_empty() {
                        println!("the program said: {}", ran.err.text());
                    }
                    Reached::Ran {
                        code,
                        printed: ran.out.bytes,
                    }
                }
                other => Reached::Broke(other.to_string()),
            },
            Err(why) => Reached::NotStarted(why.to_string()),
        }
    }
}

struct Trial {
    ssh: Ssh,
    program: PathBuf,
    image: PathBuf,
    signer: PathBuf,
}

impl Trial {
    fn at(&self, name: &str) -> PathBuf {
        self.ssh.work.join(name)
    }

    /// The owner of this work folder. The first step makes the key.
    fn owner(&self) -> Text<SigningKeys> {
        let path = self.at("owner.key");
        if let Ok(bytes) = fs::read(&path) {
            return SigningKeys::from_bytes(SUITE_STRONG_1024, &bytes)
                .map_err(|error| format!("{}: {error:?}", path.display()));
        }
        let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng)
            .map_err(|error| format!("no key: {error:?}"))?;
        keep_secret(&path, &keys.to_bytes())?;
        Ok(keys)
    }

    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Text<T> {
        let path = self.at(name);
        let bytes = fs::read(&path).map_err(named(&path))?;
        serde_json::from_slice(&bytes).map_err(named(&path))
    }

    fn keep<T: serde::Serialize>(&self, name: &str, what: &T) -> Text<()> {
        let path = self.at(name);
        let bytes = serde_json::to_vec_pretty(what).map_err(named(&path))?;
        fs::write(&path, bytes).map_err(named(&path))
    }

    fn take(&self) -> Text<()> {
        let program = fs::read(&self.program).map_err(named(&self.program))?;
        let key = PublicKey::of(&self.owner()?.verify_keys());
        let brought = bring::<Order, _>(&self.ssh, Login::Root, &program, "trial".into(), key);
        println!("{brought:?}");
        let Brought::Claim(Ended::Done(claimed)) = brought else {
            return Err("it did not take this owner".into());
        };
        let known = Known {
            server: claimed.server(),
            last: Number::NONE,
            changed: Number::NONE,
        };
        self.keep("known.json", &known)
    }

    /// Gives one order. The number has risen whatever came of it.
    fn give(&self, order: Order, file: &[u8]) -> Text<()> {
        let (keys, mut known) = (self.owner()?, self.read::<Known>("known.json")?);
        let sender = Sender {
            way: &self.ssh,
            login: Login::Root,
            keys: &keys,
            name: "trial",
        };
        let sent = sender.own(&mut known, order, file, &mut OsRng);
        self.keep("known.json", &known)?;
        println!("{sent:#?}");
        if let azlin_orders::send::Sent::Ended(Ended::Done(Done::Disks(disks))) = &sent {
            self.keep("list.json", disks)?;
        }
        Ok(())
    }

    fn disk(&self, wanted: &str) -> Text<Disk> {
        let is = |disk: &Disk| match &disk.id.identity {
            Identity::Serial(number) | Identity::WorldWide(number) => number.as_str() == wanted,
            Identity::Place(place) | Identity::Unread(place) | Identity::Shared { place, .. } => {
                wanted
                    .strip_prefix("place:")
                    .is_some_and(|end| place.bus.as_str().ends_with(end))
            }
            Identity::NotRead => false,
        };
        self.read::<Vec<Listed>>("list.json")?
            .into_iter()
            .filter_map(|listed| match listed {
                Listed::Disk(disk) => Some(disk),
                Listed::NotRead { .. } => None,
            })
            .find(is)
            .ok_or_else(|| format!("{wanted} is not in the list"))
    }

    fn signer(&self, who: Signer) -> Text<ReleaseKey> {
        match who {
            Signer::OfTheTrial => {
                let bytes = Zeroizing::new(fs::read(&self.signer).map_err(named(&self.signer))?);
                let seed = <&[u8; 32]>::try_from(bytes.as_slice()).map_err(named(&self.signer))?;
                test_key(seed)
            }
            Signer::Stranger => test_key(&new_seed()),
        }
    }

    /// The packed image, and its list with a signature.
    fn image(&self, signer: Signer, drivers: &[&str]) -> Text<(Vec<u8>, SignedImage)> {
        let packed = fs::read(&self.image).map_err(named(&self.image))?;
        let arch = Arch::of_this_build().ok_or("no image for this processor")?;
        let list = ImageManifest {
            format: FORMAT.into(),
            image_slug: format!("generic-{}-{}", arch.as_str(), arch.baseline().as_str()),
            version: "v0.0.1".into(),
            arch: arch.as_str().into(),
            cpu_baseline: arch.baseline().as_str().into(),
            commit: "0".repeat(40),
            source_date_epoch: 1,
            inputs: Default::default(),
            channel: Channel::Dev,
            approvers_min: 1,
            trust: None,
            floor: None,
            min_from: None,
            drivers: drivers.iter().map(|driver| (*driver).to_string()).collect(),
            firmware: vec![],
            profiles: vec![],
            artifacts: vec![Artifact::of("disk", &packed)],
        };
        let manifest = list.to_bytes();
        let signed = SignedImage {
            signature: sign_image(&self.signer(signer)?, &manifest),
            manifest: String::from_utf8(manifest).map_err(|error| error.to_string())?,
        };
        Ok((packed, signed))
    }

    fn write(
        &self,
        disk: &str,
        rest: Rest,
        signer: Signer,
        change: impl FnOnce(&mut Vec<u8>),
    ) -> Text<()> {
        let (mut packed, image) = self.image(signer, &DRIVERS)?;
        let (whole, bytes) = (packed.len(), packed.len() as u64);
        change(&mut packed);
        // a file with another bit has its own digest, as somebody who changed the image on purpose would send it
        let sha384 = Digest::of(&packed);
        let disk = self.disk(disk)?.id;
        println!("{} of {whole} bytes follow the order", packed.len());
        self.keep("image.json", &(sha384, disk.identity.clone()))?;
        self.give(
            Order::WriteImage {
                disk,
                image,
                sha384,
                bytes,
                rest,
            },
            &packed,
        )
    }

    fn step(&self, words: &[&str]) -> Text<()> {
        match words {
            ["take"] => self.take(),
            ["look"] => self.look(&DRIVERS),
            ["look", drivers @ ..] => self.look(drivers),
            ["list"] => self.give(Order::ListDisks, &[]),
            ["write", disk, "unused"] => self.write(disk, Rest::Unused, Signer::OfTheTrial, |_| {}),
            ["write", disk, "fresh"] => self.write(disk, Rest::Fresh, Signer::OfTheTrial, |_| {}),
            ["write", disk, keep] if keep.starts_with("keep:") => {
                let id = keep["keep:".len()..].into();
                self.write(disk, Rest::Keep { id }, Signer::OfTheTrial, |_| {})
            }
            ["write-changed", disk] => {
                self.write(disk, Rest::Unused, Signer::OfTheTrial, |packed| {
                    let middle = packed.len() / 2;
                    packed[middle] ^= 1;
                })
            }
            ["write-unsigned", disk] => self.write(disk, Rest::Unused, Signer::Stranger, |_| {}),
            ["write-cut", disk] => self.write(disk, Rest::Unused, Signer::OfTheTrial, |packed| {
                packed.truncate(packed.len() / 2)
            }),
            ["clear", disk] => self.clear(disk, OldNode::None),
            ["clear", disk, "may-go"] => self.clear(disk, OldNode::MayGo),
            ["settings"] => self.settings(CARD),
            ["settings", card] => self.settings(card),
            ["restart"] => {
                let (image, disk) = self.read("image.json")?;
                self.give(Order::Restart { image, disk }, &[])
            }
            _ => Err(HELP.into()),
        }
    }

    fn settings(&self, card: &str) -> Text<()> {
        let node: NodeJson = serde_json::from_str(&SETTINGS.replace("CARD", card))
            .map_err(|error| error.to_string())?;
        let (image, disk) = self.read("image.json")?;
        self.give(Order::FirstSettings { image, disk, node }, &[])
    }

    fn look(&self, drivers: &[&str]) -> Text<()> {
        let (_, image) = self.image(Signer::OfTheTrial, drivers)?;
        self.give(Order::LookAtServer { image }, &[])
    }

    fn clear(&self, disk: &str, old_node: OldNode) -> Text<()> {
        let disk = self.disk(disk)?;
        let used = match disk.used {
            Seen::Known(used) => used,
            Seen::NotKnown => vec![],
        };
        let stop: Vec<Use> = used
            .into_iter()
            .filter(|by| by.ends() == UseEnds::WithAnOrder)
            .collect();
        self.give(
            Order::ClearDisk {
                disk: disk.id,
                old_node,
                stop,
            },
            &[],
        )
    }
}

fn run() -> Text<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match &words[..] {
        ["key", file] => {
            println!("{}", new_signer(Path::new(file))?.public());
            Ok(())
        }
        [place, "--port", port, "--key", key, "--work", work, "--program", program, "--image", image, "--signer", signer, step @ ..] =>
        {
            fs::create_dir_all(work).map_err(named(Path::new(work)))?;
            let ssh = Ssh {
                place: (*place).to_string(),
                port: (*port).to_string(),
                key: key.into(),
                work: work.into(),
            };
            Trial {
                ssh,
                program: program.into(),
                image: image.into(),
                signer: signer.into(),
            }
            .step(step)
        }
        _ => Err(HELP.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("setup-trial: {why}");
            ExitCode::FAILURE
        }
    }
}
