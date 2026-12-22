//! A stand-in for the approval app on a phone, for a terminal on this computer: it speaks the same
//! protocol over the same transport, so the way from a request to an approval is run before the app
//! exists. It is no approval app: its key is a file and it checks nobody, so it says tier `test`,
//! and that counts for images of a test key only (`approve::gate_ok`, `approval::check_activation`).
//!
//! ```text
//! cargo run -p azlin-pair --features iroh,software-key --example phone_standin -- DIR pair CODE
//! cargo run -p azlin-pair --features iroh,software-key --example phone_standin -- DIR answer
//! ```
//!
//! `pair` takes the text of the QR code (`azctl pair` prints it), shows the six digits and asks
//! whether both screens show the same. `answer` looks whether a paired computer asks for something,
//! shows every line of it, and approves or refuses.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_pair::approve::{fetch, Fetched};
use azlin_pair::iroh_transport::{IrohEndpoint, Relays, Setup};
use azlin_pair::pair::{phone_pair, PairedComputer};
use azlin_pair::{DeviceInfo, Method, Platform, QrPayload, SoftwareKey, Tier};

type Failed = Box<dyn std::error::Error>;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The 32 bytes in `path`, made on first use, for this user only.
fn seed(path: &Path) -> Result<[u8; 32], Failed> {
    if !path.exists() {
        let mut bytes = [0u8; 32];
        azlin_proto::random_bytes(&mut bytes);
        write_private(path, &bytes)?;
    }
    Ok(std::fs::read(path)?.as_slice().try_into()?)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(bytes)
}

fn yes(question: &str) -> Result<bool, Failed> {
    print!("{question} [yes/no] ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim() == "yes")
}

async fn endpoint(dir: &Path, relays: Relays) -> Result<IrohEndpoint, Failed> {
    let discovery = relays != Relays::None;
    Ok(IrohEndpoint::bind(Setup {
        secret: seed(&dir.join("endpoint.key"))?.into(),
        alpns: Vec::new(),
        relays,
        discovery,
        relay_roots: Vec::new(),
    })
    .await?)
}

async fn run(dir: PathBuf, words: Vec<String>) -> Result<(), Failed> {
    std::fs::create_dir_all(&dir)?;
    let key = SoftwareKey::from_seed(
        seed(&dir.join("approval.key"))?,
        Method::Fingerprint,
        Tier::Test,
    )?;
    let computers = dir.join("computer.json");
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["pair", code] => {
            let qr = QrPayload::parse(code)?;
            let me = DeviceInfo::approver("Stand-in (test)", Platform::Test, &key);
            let ep = endpoint(&dir, Relays::None).await?;
            let check = phone_pair(&ep, &qr, me, now()).await?;
            println!(
                "{} shows a code. Here it is {}",
                check.computer.name, check.code
            );
            let same = yes("Is it the same?")?;
            let computer = check.confirm(&key, same, now()).await?;
            write_private(&computers, &serde_json::to_vec(&computer)?)?;
            println!(
                "paired with {} as {}",
                computer.info.name, computer.my_device_id
            );
            ep.close().await;
        }
        ["answer"] => {
            let computer: PairedComputer = serde_json::from_slice(&std::fs::read(&computers)?)?;
            let ep = endpoint(&dir, Relays::N0).await?;
            match tokio::time::timeout(Duration::from_secs(60), fetch(&ep, &computer, now()))
                .await??
            {
                Fetched::Nothing(_) => println!("{} asks for nothing", computer.info.name),
                Fetched::Asked(asked) => {
                    println!("{}\n", asked.shown.title);
                    for line in asked
                        .shown
                        .lines
                        .iter()
                        .chain([&String::new()])
                        .chain(&asked.shown.all)
                    {
                        println!("  {line}");
                    }
                    let outcome = if asked.shown.approvable && yes("Approve?")? {
                        asked.approve(&key, now()).await?
                    } else {
                        asked.refuse(&key, now()).await?
                    };
                    println!(
                        "{}",
                        if outcome.accepted {
                            "sent"
                        } else {
                            outcome.reason.as_str()
                        }
                    );
                }
            }
            ep.close().await;
        }
        _ => return Err("usage: phone_standin DIR pair CODE | DIR answer".into()),
    }
    Ok(())
}

fn main() -> Result<(), Failed> {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(
        args.next()
            .ok_or("usage: phone_standin DIR pair CODE | DIR answer")?,
    );
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(dir, args.collect()))
}
