//! The tool behind `scripts/sign-release.sh apps` and the ceremony of the root key. It writes the texts that are signed, puts the signed ones
//! together and checks the result with the code of the clients. It reads no secret key and contacts nothing: `azlin_sign` signs.
//!
//! ```text
//! azlin-release pin NUMBER PUBLIC_HEX                                     the line for UPDATE_ROOT_KEYS
//! azlin-release root-text NUMBER BEFORE_PUBLIC_HEX ROOT_PUBLIC_HEX OUT     the statement about the next root (both roots sign it)
//! azlin-release key-text NUMBER DAYS ROOT_PUBLIC_HEX KEY_PUBLIC_HEX OUT    the statement about the release key (the root signs it)
//! azlin-release list-text FOLDER PLAN_JSON OUT [BEFORE PINS KEY_TEXT]      the list of a release folder, with a preview
//! azlin-release bundle OUT KEY_TEXT KEY_SIG LIST_TEXT LIST_SIG [ROOT_TEXT SIG_BEFORE SIG_ROOT]...
//! azlin-release check BUNDLE PINS CHANNEL [FOLDER TAG]                     as a client checks it; the files of the release TAG are unpacked
//! ```
//!
//! `PINS` is a pin or several with commas. `BEFORE` is the owner's own copy of the file that was signed last, never a download: what stays
//! from it is signed again. `KEY_TEXT` is the statement about the key that signs now, and a list of a key before that one is refused.
//! Exit status: 0 good, 1 refused, 2 a bad argument.

use std::{
    collections::BTreeMap,
    path::Path,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use azul_app_release::{
    bundle::{Bundle, Signed, SignedRoot},
    keys::{KeyStatement, RootStatement},
    list::{List, Rollout},
    marks::Marks,
    package,
    pins::{RootPin, Trust},
    safe_from::SafeFrom,
    sign::{list_of, preview, Asset, Plan},
    text,
};
use azul_crypto::{registry::SUITE_STRONG_1024, sig::VerifyKeys};
use azul_storage::scratch::Scratch;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(Failure::Usage(why)) => {
            eprintln!("azlin-release: {why}");
            ExitCode::from(2)
        }
        Err(Failure::Refused(why)) => {
            eprintln!("azlin-release: {why}");
            ExitCode::from(1)
        }
    }
}

enum Failure {
    Usage(String),
    Refused(String),
}

impl From<azul_app_release::Refusal> for Failure {
    fn from(refusal: azul_app_release::Refusal) -> Failure {
        Failure::Refused(refusal.to_string())
    }
}

fn usage<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Usage(why.into()))
}

/// The largest text or key file that is read.
const SMALL: u64 = 4 << 20;

fn read(path: &str) -> Result<Vec<u8>, Failure> {
    let size = std::fs::metadata(path)
        .map_err(|e| Failure::Usage(format!("{path}: {e}")))?
        .len();
    if size > SMALL {
        return usage(format!("{path} has {size} bytes, over {SMALL}"));
    }
    std::fs::read(path).map_err(|e| Failure::Usage(format!("{path}: {e}")))
}

fn read_text(path: &str) -> Result<String, Failure> {
    String::from_utf8(read(path)?).map_err(|_| Failure::Usage(format!("{path} is not text")))
}

/// Writes a new file. One that is there is never replaced: it may be the one that is signed.
fn write_new(path: &str, bytes: &[u8]) -> Result<(), Failure> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| Failure::Usage(format!("{path}: {e}")))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| Failure::Usage(format!("{path}: {e}")))
}

/// The public key in a file of `azlin_sign keygen`: the hex of a bundle under suite 3.
fn public(path: &str) -> Result<VerifyKeys, Failure> {
    let digits = read_text(path)?;
    let bytes = text::from_hex(digits.trim())
        .ok_or_else(|| Failure::Usage(format!("{path} is not lower-case hex")))?;
    VerifyKeys::from_bytes(SUITE_STRONG_1024, &bytes)
        .map_err(|e| Failure::Usage(format!("{path} is no public key of suite 3: {e:?}")))
}

fn number(what: &str, text_of_it: &str) -> Result<u64, Failure> {
    text::number(text_of_it)
        .filter(|n| *n > 0)
        .ok_or_else(|| Failure::Usage(format!("{what} is a number from 1 on, not {text_of_it:?}")))
}

fn now() -> Result<u64, Failure> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| Failure::Usage(String::from("the clock of this computer is before 1970")))
}

fn run(args: &[&str]) -> Result<String, Failure> {
    match args {
        ["pin", n, key] => Ok(RootPin::of(number("the number of the root", n)?, &public(key)?).to_string()),
        ["root-text", n, before, root, out] => {
            let statement = RootStatement { number: number("the number of the root", n)?, issued: now()?, before: public(before)?, root: public(root)? };
            let text = statement.text();
            RootStatement::parse(&text)?;
            write_new(out, text.as_bytes())?;
            Ok(format!("{out}: root key {n}, {}", RootPin::of(statement.number, &statement.root)))
        }
        ["key-text", n, days, root, key, out] => {
            let issued = now()?;
            let until = issued.saturating_add(number("the days", days)?.saturating_mul(86_400));
            let statement = KeyStatement { number: number("the number of the release key", n)?, issued, until, root: public(root)?, key: public(key)? };
            let text = statement.text();
            KeyStatement::parse(&text)?;
            write_new(out, text.as_bytes())?;
            Ok(format!("{out}: release key {n} (key id {}) until {}", statement.key.bundle_id().to_hex(), azul_app_release::sign::date(until)))
        }
        ["list-text", folder, plan, out] => list_text(folder, plan, out, None),
        ["list-text", folder, plan, out, before, pins, key] => {
            let key = KeyStatement::parse(&read_text(key)?)?.number;
            list_text(folder, plan, out, Some((before, pins, key)))
        }
        ["bundle", out, key_text, key_sig, list_text, list_sig, roots @ ..] if roots.len() % 3 == 0 => {
            let signature = |path: &str| read(path).map(|bytes| text::hex(&bytes));
            let mut steps = Vec::new();
            for step in roots.chunks(3) {
                steps.push(SignedRoot { text: read_text(step[0])?, before: signature(step[1])?, root: signature(step[2])? });
            }
            let key = Signed { text: read_text(key_text)?, signature: signature(key_sig)? };
            let list = Signed { text: read_text(list_text)?, signature: signature(list_sig)? };
            let bytes = Bundle::new(steps, key, list).to_bytes();
            Bundle::from_bytes(&bytes)?;
            write_new(out, &bytes)?;
            Ok(format!("{out}: {} bytes", bytes.len()))
        }
        ["check", bundle, pins, channel] => check(bundle, pins, channel, None),
        ["check", bundle, pins, channel, folder, tag] => check(bundle, pins, channel, Some((Path::new(folder), tag))),
        _ => usage("commands: pin, root-text, key-text, list-text, bundle, check (their arguments stand at the top of azlin_release.rs)"),
    }
}

/// The JSON of a plan. `folders` comes from doc/workers/downloads/sources.json, the notes from the owner; scripts/sign-release.sh writes it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    channel: String,
    version: String,
    tag: String,
    #[serde(default = "a_year_and_a_month")]
    days: u64,
    /// `everyone`, `four-days` (10, 30, 50, 100 percent) or `halted` (nobody who does not have it).
    rollout: String,
    /// The app, or `*`, and the lowest version without a known hole, `none`, or `not-yet` when every version has one.
    #[serde(default)]
    safe_from: BTreeMap<String, String>,
    #[serde(default)]
    notes: BTreeMap<String, Vec<(String, String)>>,
    folders: BTreeMap<String, String>,
}

/// 400 days, as for the install manifests.
const fn a_year_and_a_month() -> u64 {
    400
}

/// The list that was signed last. Its signatures have to be good, by the release key `key` or a later one, but it may have run out. A list of
/// a key that was replaced may come from whoever stole that key, and what stays from it would be vouched for by the new one.
fn list_before(path: &str, pins: &str, channel: &str, key: u64) -> Result<List, Failure> {
    let trust = Trust::parse(pins, key).map_err(Failure::Usage)?;
    let bundle = Bundle::from_bytes(&read(path)?)?;
    let made = List::parse(&bundle.list.text)?;
    Ok(bundle
        .open(&trust, &Marks::default(), channel, made.issued)?
        .list)
}

fn list_text(
    folder: &str,
    plan: &str,
    out: &str,
    before: Option<(&str, &str, u64)>,
) -> Result<String, Failure> {
    let file: PlanFile =
        serde_json::from_slice(&read(plan)?).map_err(|e| Failure::Usage(format!("{plan}: {e}")))?;
    let issued = now()?;
    let rollout = match file.rollout.as_str() {
        "everyone" => Rollout::Everyone,
        "four-days" => Rollout::four_days(issued),
        // its one step is far behind the end of the list
        "halted" => Rollout::Steps(vec![(1, issued.saturating_add(3_650 * 86_400))]),
        other => {
            return usage(format!(
                "the rollout is everyone, four-days or halted, not {other:?}"
            ))
        }
    };
    let safe_from = file
        .safe_from
        .into_iter()
        .map(|(app, value)| match SafeFrom::parse(&value) {
            Some(safe) => Ok((app, safe)),
            None => usage(format!(
                "the safe version of {app} is a version, none or not-yet, not {value:?}"
            )),
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let assets_path = Path::new(folder).join("release-assets.json");
    let assets: Vec<Asset> = serde_json::from_slice(&read(&assets_path.to_string_lossy())?)
        .map_err(|e| Failure::Usage(format!("{}: {e}", assets_path.display())))?;
    let before = before
        .map(|(path, pins, key)| list_before(path, pins, &file.channel, key))
        .transpose()?;
    let plan = Plan {
        channel: file.channel,
        version: file.version,
        tag: file.tag,
        issued,
        days: file.days,
        rollout,
        safe_from,
        notes: file.notes,
        folders: file.folders,
    };
    let list = list_of(Path::new(folder), &assets, &plan, before.as_ref())?;
    write_new(out, list.text().as_bytes())?;
    Ok(format!(
        "{}{out}: {} releases, not signed yet",
        preview(&list, before.as_ref()),
        list.releases.len()
    ))
}

fn check(
    bundle: &str,
    pins: &str,
    channel: &str,
    folder: Option<(&Path, &str)>,
) -> Result<String, Failure> {
    let trust = Trust::parse(pins, 1).map_err(Failure::Usage)?;
    let opened =
        Bundle::from_bytes(&read(bundle)?)?.open(&trust, &Marks::default(), channel, now()?)?;
    let mut files = 0usize;
    let mut said = String::new();
    if let Some((folder, tag)) = folder {
        for release in &opened.list.releases {
            if release.tag != tag {
                // its files lie in the folder of its own release
                said.push_str(&format!(
                    "  {} {} stays from the release {}: its files were not looked at\n",
                    release.app, release.version, release.tag
                ));
                continue;
            }
            for file in &release.files {
                let into = Scratch::new("release-check")
                    .keep(&format!("{}-{files}", std::process::id()))
                    .map_err(|e| Failure::Refused(format!("no folder to unpack into: {e}")))?;
                let laid_out =
                    package::lay_out(&folder.join(&file.name), file, &into.join("files"));
                // collapse-ok: the folder is this program's own, made a line above
                let _ = std::fs::remove_dir_all(&into);
                laid_out?;
                files += 1;
            }
        }
        if files == 0 {
            return Err(Failure::Refused(format!(
                "the list has no file of the release {tag}"
            )));
        }
    }
    Ok(format!(
        "{said}good: root key {}, release key {}, channel {}, {} releases until {}, {files} files unpacked",
        opened.root.number,
        opened.key_number,
        opened.list.channel,
        opened.list.releases.len(),
        azul_app_release::sign::date(opened.list.until)
    ))
}
