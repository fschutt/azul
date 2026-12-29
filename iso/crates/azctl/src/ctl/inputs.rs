//! `azctl build check-inputs` and `azctl build bump-kernel` (§8.4): is there a newer stable kernel of
//! the pinned series, does a kernel CVE touch a file compiled into our kernels, and are the other pinned
//! inputs (Rust, Limine, Zig, sqld, Debian) current. The daily job (`iso-kernel-check.yml`) opens the
//! bump PR; the weekly job reports the rest. Exit code 3 means "something to do".
//!
//! What `bump-kernel` trusts (REVIEW28 T2-1): the maintainer's detached signature on the tarball, checked
//! with `gpgv` against the keys in [`KERNEL_KEYRING`] and the fingerprints in [`KERNEL_SIGNERS`], and
//! nothing from kernel.org's `sha256sums.asc`. That file comes from the same CDN as the tarball, is signed
//! by an autosigner key the maintainers' page says is no substitute for their signatures, and a forged
//! line in front of its PGP armour reads like a signed one to any parser of the whole text: a CDN that
//! serves a tampered tarball serves a matching sums line, and the pin would have been the attacker's.
//! The pin is the SHA-256 of the tarball whose signature verified.

use serde::Serialize;
use serde_json::Value;

use super::build::{iso_dir, out_dir, INPUTS, RUST_VERSION};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub kernel_pinned: String,
    pub kernel_latest: Option<String>,
    /// Always null now (the document's field stays, the contract only grows): the hash was read from
    /// kernel.org's unsigned-by-a-maintainer sums (REVIEW28 T2-1). `bump-kernel` prints the SHA-256 of the
    /// tarball whose maintainer signature verified and writes it into the pin.
    pub kernel_sha256: Option<String>,
    pub kernel_series_eol: bool,
    pub kernel_update: bool,
    pub cve_hits: Vec<CveHit>,
    pub inputs: Vec<InputState>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CveHit {
    pub id: String,
    pub title: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InputState {
    pub name: String,
    pub pinned: String,
    pub latest: Option<String>,
    pub current: bool,
}

pub fn pinned_kernel() -> &'static str {
    INPUTS
        .iter()
        .find(|i| i.name == "kernel")
        .map(|i| i.version)
        .unwrap_or("0")
}

fn series(v: &str) -> String {
    v.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// Whether `v` is a kernel release number: digits in two or three dot-separated fields (7.2, 7.2.12). A
/// value from kernel.org's JSON goes into URLs, file names, a branch name and the pin: `7.2.13$(cmd)` has the
/// series 7.2 and used to pass as a release (REVIEW28 T2-10).
pub fn is_version(v: &str) -> bool {
    let fields: Vec<&str> = v.split('.').collect();
    (2..=3).contains(&fields.len())
        && fields
            .iter()
            .all(|f| !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()))
}

fn client() -> anyhow::Result<reqwest::Client> {
    super::http::builder(std::time::Duration::from_secs(60))
        .user_agent(format!(
            "azctl/{} (+https://azlin.io)",
            azlin_proto::version()
        ))
        .build()
        .map_err(|e| anyhow::anyhow!("the HTTP client: {e}"))
}

/// The newest release of series `series` among kernel.org's `releases`, first in the file; only a value that
/// is a release number counts ([`is_version`]).
fn newest_of_series(releases: &[Value], series_wanted: &str) -> Option<String> {
    releases
        .iter()
        .filter_map(|r| r["version"].as_str())
        .find(|v| is_version(v) && series(v) == series_wanted)
        .map(String::from)
}

/// kernel.org's `releases.json`: the newest version of the pinned series, or the series' end of life.
pub async fn kernel_latest(rep: &mut Report) -> anyhow::Result<()> {
    let v: Value = azinit::util::http::json_capped(
        client()?
            .get("https://www.kernel.org/releases.json")
            .send()
            .await?
            .error_for_status()?,
        azinit::util::http::ANSWER_MAX,
    )
    .await?;
    let pinned_series = series(pinned_kernel());
    let releases = v["releases"].as_array().cloned().unwrap_or_default();
    match newest_of_series(&releases, &pinned_series) {
        Some(latest) => {
            rep.kernel_update = latest != pinned_kernel();
            rep.kernel_latest = Some(latest);
        }
        None => {
            rep.kernel_series_eol = true;
            let stable = releases
                .iter()
                .find(|r| r["moniker"] == "stable")
                .and_then(|r| r["version"].as_str())
                .unwrap_or("?");
            let longterm = releases
                .iter()
                .find(|r| r["moniker"] == "longterm")
                .and_then(|r| r["version"].as_str())
                .unwrap_or("?");
            rep.notes.push(format!("series {pinned_series} is end of life on kernel.org: latest stable {stable}, newest longterm {longterm} (§8.4: move to the next stable series)"));
        }
    }
    Ok(())
}

/// Whose signature on a kernel tarball this tool accepts: the fingerprint of the signer's PRIMARY key (what
/// gpgv's `VALIDSIG` names last; its first field is the signing subkey) and the name it belongs to, as
/// kernel.org/category/signatures.html lists them. This list is the trust root, not the keyring file: a key
/// someone adds to [`KERNEL_KEYRING`] signs nothing until its fingerprint is here, in a commit. Greg
/// Kroah-Hartman signs the stable and longterm releases; another maintainer (Sasha Levin signs some) is
/// added by checking the fingerprint against that page, adding the key to the keyring and a row here.
pub const KERNEL_SIGNERS: &[(&str, &str)] = &[(
    "647F28654894E3BD457199BE38DBBDC86092693E",
    "Greg Kroah-Hartman",
)];

/// The keys behind [`KERNEL_SIGNERS`], as a binary OpenPGP keyring relative to `iso/`. Made once with
/// `gpg --auto-key-locate clear,wkd --locate-keys gregkh@kernel.org` (kernel.org's web key directory),
/// the fingerprint compared with the page above, then `gpg --export --export-options export-minimal
/// <fingerprint> > iso/kernel/keys/kernel-release.gpg`.
pub const KERNEL_KEYRING: &str = "kernel/keys/kernel-release.gpg";

/// A signature file is a few hundred bytes; this is a cap, not an expectation.
const SIGN_MAX: usize = 64 * 1024;

/// How long the decompression and the check may take (a tarball is 160 MB; a minute is generous).
const VERIFY_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

/// What gpgv's `--status-fd` lines say about a tarball's signature, judged against `allowed`: the PRIMARY
/// key's fingerprint of every `VALIDSIG` line (its 11th field) must be listed, any bad, expired, revoked
/// or unknown-key signature is a refusal, and so is an answer without a `VALIDSIG`. Returns who signed.
pub fn good_signer(status: &str, allowed: &[(&str, &str)]) -> Result<String, String> {
    let mut valid: Vec<String> = Vec::new();
    for line in status.lines() {
        let Some(rest) = line.strip_prefix("[GNUPG:] ") else {
            continue;
        };
        let words: Vec<&str> = rest.split_whitespace().collect();
        match words.first().copied() {
            Some(
                kind @ ("BADSIG" | "ERRSIG" | "EXPSIG" | "EXPKEYSIG" | "REVKEYSIG" | "NO_PUBKEY"),
            ) => {
                return Err(format!(
                    "the signature is not good ({kind}): {}",
                    rest.trim()
                ));
            }
            Some("VALIDSIG") => {
                // VALIDSIG <fpr> <date> <ts> <expire-ts> <version> <reserved> <pk-algo> <hash-algo> <class> <primary-fpr>
                match words.get(10) {
                    Some(primary) => valid.push(primary.to_ascii_uppercase()),
                    None => {
                        return Err(format!(
                            "a VALIDSIG line without the primary key's fingerprint: {}",
                            rest.trim()
                        ))
                    }
                }
            }
            _ => {}
        }
    }
    if valid.is_empty() {
        return Err("gpgv reported no valid signature".into());
    }
    let mut who = Vec::new();
    for fpr in &valid {
        match allowed.iter().find(|(a, _)| a.eq_ignore_ascii_case(fpr)) {
            Some((a, name)) => who.push(format!("{name} {a}")),
            None => {
                return Err(format!(
                    "signed by key {fpr}, which is not one of KERNEL_SIGNERS"
                ))
            }
        }
    }
    who.dedup();
    Ok(who.join(", "))
}

/// `xz -cd <tar_xz> | gpgv --keyring <keyring> <sign> -`: the maintainer's detached signature covers the
/// DEcompressed tar (kernel.org's page: "the signature is made against the uncompressed version of the
/// archive"). Fails closed: a missing `xz` or `gpgv`, a bad or missing signature, a signer that is not in
/// `allowed`, a decompression that failed. Returns who signed. A throwaway home directory, so nothing of
/// the operator's own keyring is read or written.
pub async fn verify_kernel_tarball(
    tar_xz: &std::path::Path,
    sign: &std::path::Path,
    keyring: &std::path::Path,
    allowed: &[(&str, &str)],
) -> anyhow::Result<String> {
    use azlin_run_program::{End, Input, NotStarted, Output, Program, Ran, Time, Why, SYSTEM};
    let missing = |e: NotStarted| {
        if e.why == Why::NoSuchProgram {
            anyhow::anyhow!("{} is not installed: the kernel's signature cannot be checked without it (macOS: brew install gnupg xz; Debian: apt-get install gpgv xz-utils)", e.program)
        } else {
            anyhow::Error::new(e)
        }
    };
    // an absolute keyring: gpgv looks a bare name up in its home directory
    let keyring = std::fs::canonicalize(keyring)
        .map_err(|e| anyhow::anyhow!("the kernel keyring {}: {e}", keyring.display()))?;
    let home = tempfile::tempdir()?;
    let program = |name: &'static str, words: &[&std::ffi::OsStr]| {
        let limit = Time::AtMost(VERIFY_LIMIT);
        crate::ctx::program(Program::on_path(name), words, &[SYSTEM], limit)
    };
    let xz = program("xz", &["-cd".as_ref(), "--".as_ref(), tar_xz.as_ref()])
        .out(Output::Read)
        .err(Output::Dropped);
    let gpgv = program(
        "gpgv",
        &[
            "--homedir".as_ref(),
            home.path().as_ref(),
            "--keyring".as_ref(),
            keyring.as_ref(),
            "--status-fd".as_ref(),
            "2".as_ref(),
            sign.as_ref(),
            "-".as_ref(),
        ],
    )
    .out(Output::Dropped);
    // gpgv reads what xz writes; when gpgv ends early, the pipe closes and xz ends too
    let both = move || -> anyhow::Result<(Ran, Ran)> {
        let mut xz = xz.start().map_err(missing)?;
        let tar = xz
            .output()
            .take()
            .ok_or_else(|| anyhow::anyhow!("xz gave no output pipe"))?;
        let gpgv = crate::ctx::wait(gpgv.input(Input::File(file_of(tar)))).map_err(missing)?;
        Ok((gpgv, xz.wait()))
    };
    let (gpgv, xz) = tokio::task::spawn_blocking(both).await??;
    crate::ctx::checkpoint()?;
    anyhow::ensure!(
        !matches!(gpgv.end, End::OverTime(_)),
        "checking the signature took more than {VERIFY_LIMIT:?}"
    );
    let status = gpgv.err.text();
    let who = good_signer(&status, allowed).map_err(|why| {
        anyhow::anyhow!(
            "{} is not signed by a kernel maintainer we trust: {why}",
            tar_xz.display()
        )
    })?;
    anyhow::ensure!(
        gpgv.went_well(),
        "gpgv {} although its status named a good signature",
        gpgv.end
    );
    anyhow::ensure!(
        xz.went_well(),
        "xz could not decompress {}",
        tar_xz.display()
    );
    Ok(who)
}

/// The end of a pipe as a file, which another program can take as its input.
fn file_of(pipe: std::process::ChildStdout) -> std::fs::File {
    #[cfg(unix)]
    return std::os::fd::OwnedFd::from(pipe).into();
    #[cfg(windows)]
    return std::os::windows::io::OwnedHandle::from(pipe).into();
}

/// The directories our configs compile, when no `out/<target>.files.txt` exists yet.
const COMPILED_PREFIXES: &[&str] = &[
    "init/",
    "kernel/",
    "mm/",
    "lib/",
    "block/",
    "fs/xfs/",
    "fs/fat/",
    "fs/proc/",
    "fs/sysfs/",
    "fs/",
    "net/core/",
    "net/ipv4/",
    "net/ipv6/",
    "net/sched/sch_fq",
    "net/packet/",
    "net/unix/",
    "net/socket.c",
    "crypto/crc32",
    "arch/x86/",
    "arch/arm64/",
    "drivers/base/",
    "drivers/block/virtio",
    "drivers/net/virtio",
    "drivers/scsi/virtio",
    "drivers/scsi/sd",
    "drivers/virtio/",
    "drivers/pci/",
    "drivers/acpi/",
    "drivers/ata/",
    "drivers/net/ethernet/intel/",
    "drivers/net/ethernet/realtek/",
    "drivers/net/ethernet/mellanox/mlx5/",
    "drivers/watchdog/",
    "drivers/input/evdev",
    "drivers/input/keyboard/gpio",
    "drivers/firmware/qemu_fw_cfg",
    "drivers/char/hw_random/",
    "drivers/rtc/",
    "drivers/tty/serial/8250/",
    "drivers/tty/serial/amba-pl011",
    "drivers/edac/amd64",
    "drivers/hwmon/k10temp",
    "drivers/gpio/gpio-pl061",
    "drivers/clocksource/arm_arch_timer",
    "drivers/irqchip/",
    "drivers/firmware/psci/",
    "security/",
    "io_uring/NEVER",
];

fn compiled_files() -> Vec<String> {
    let Ok(out) = out_dir() else { return vec![] };
    let mut files = Vec::new();
    // every image line's kernel: build.sh lists its compiled files beside it
    let lines = std::fs::read_dir(out.join("images"))
        .map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default();
    for dir in lines {
        if let Ok(text) = std::fs::read_to_string(dir.join("files.txt")) {
            files.extend(text.lines().map(String::from));
        }
    }
    files.sort();
    files.dedup();
    files
}

fn affects_us(files: &[String], compiled: &[String]) -> Vec<String> {
    files
        .iter()
        .filter(|f| {
            if !compiled.is_empty() {
                compiled.iter().any(|c| c == *f)
            } else {
                COMPILED_PREFIXES.iter().any(|p| f.starts_with(p))
            }
        })
        .cloned()
        .collect()
}

/// The kernel CNA's announcements (lore's atom feed): CVEs whose affected files we compile.
pub async fn kernel_cves(rep: &mut Report) -> anyhow::Result<()> {
    let text = azinit::util::http::text_capped(
        client()?
            .get("https://lore.kernel.org/linux-cve-announce/new.atom")
            .send()
            .await?
            .error_for_status()?,
        azinit::util::http::ANSWER_MAX,
    )
    .await?;
    let compiled = compiled_files();
    if compiled.is_empty() {
        rep.notes.push("no out/<target>.files.txt: matching CVE files against the configured directories instead of the compiled file list".into());
    }
    for entry in text.split("<entry>").skip(1) {
        let title = entry
            .split("<title>")
            .nth(1)
            .and_then(|t| t.split("</title>").next())
            .unwrap_or("")
            .trim();
        let title = azlin_proto::s3req::xml_unescape(title);
        let Some(id) = title.split(':').next().filter(|i| i.starts_with("CVE-")) else {
            continue;
        };
        let content = entry
            .split("<content")
            .nth(1)
            .and_then(|c| c.split('>').nth(1))
            .and_then(|c| c.split("</content>").next())
            .unwrap_or("");
        let content = azlin_proto::s3req::xml_unescape(&azlin_proto::s3req::xml_unescape(content));
        let mut files = Vec::new();
        let mut in_files = false;
        for line in content.lines() {
            let l = line.trim();
            if l.starts_with("The file(s) affected by this issue are") {
                in_files = true;
                continue;
            }
            if in_files {
                if l.is_empty() {
                    if !files.is_empty() {
                        break;
                    }
                    continue;
                }
                if l.contains('/') && !l.contains(' ') {
                    files.push(l.to_string());
                } else if !files.is_empty() {
                    break;
                }
            }
        }
        let hit = affects_us(&files, &compiled);
        if !hit.is_empty() {
            rep.cve_hits.push(CveHit {
                id: id.to_string(),
                title: title.clone(),
                files: hit,
            });
        }
    }
    Ok(())
}

async fn gh_latest_tag(repo: &str, prefix: &str) -> Option<String> {
    let resp = client()
        .ok()?
        .get(format!(
            "https://api.github.com/repos/{repo}/releases?per_page=30"
        ))
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    let v: Value = azinit::util::http::json_capped(resp, azinit::util::http::ANSWER_MAX)
        .await
        .ok()?;
    v.as_array()?
        .iter()
        .filter_map(|r| r["tag_name"].as_str())
        .find(|t| t.starts_with(prefix))
        .map(|t| {
            t.trim_start_matches(prefix)
                .trim_start_matches('v')
                .to_string()
        })
}

/// Rust, Limine, Zig, sqld, Debian: pinned vs latest.
pub async fn other_inputs(rep: &mut Report) {
    let c = match client() {
        Ok(c) => c,
        Err(e) => {
            rep.notes
                .push(format!("the other inputs were not checked: {e:#}"));
            return;
        }
    };
    let rust = c
        .get("https://static.rust-lang.org/dist/channel-rust-stable.toml")
        .send()
        .await
        .ok()
        .and_then(|r| r.error_for_status().ok());
    let rust_latest = match rust {
        Some(r) => azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX)
            .await
            .ok()
            .and_then(|t| {
                t.split("[pkg.rust]")
                    .nth(1)
                    .and_then(|s| s.split("version = \"").nth(1))
                    .and_then(|s| s.split(' ').next())
                    .map(String::from)
            }),
        None => None,
    };
    rep.inputs.push(InputState {
        name: "rust".into(),
        pinned: RUST_VERSION.into(),
        current: rust_latest.as_deref() == Some(RUST_VERSION) || rust_latest.is_none(),
        latest: rust_latest,
    });
    let limine = gh_latest_tag("limine-bootloader/limine", "v").await;
    let zig = c
        .get("https://ziglang.org/download/index.json")
        .send()
        .await
        .ok()
        .and_then(|r| r.error_for_status().ok());
    let zig_latest = match zig {
        Some(r) => azinit::util::http::json_capped::<Value>(r, azinit::util::http::ANSWER_MAX)
            .await
            .ok()
            .and_then(|v| {
                let mut keys: Vec<String> = v
                    .as_object()?
                    .keys()
                    .filter(|k| {
                        k.chars()
                            .next()
                            .map(|c| c.is_ascii_digit())
                            .unwrap_or(false)
                    })
                    .cloned()
                    .collect();
                keys.sort_by_key(|k| azlin_proto::control::semver_key(k));
                keys.pop()
            }),
        None => None,
    };
    let sqld = gh_latest_tag("tursodatabase/libsql", "libsql-server-v").await;
    // Intel's microcode releases are tagged microcode-YYYYMMDD; a pin behind the newest is red
    let ucode = gh_latest_tag(
        "intel/Intel-Linux-Processor-Microcode-Data-Files",
        "microcode-",
    )
    .await;
    let debian = c
        .get(
            "https://hub.docker.com/v2/repositories/library/debian/tags?name=trixie-&page_size=100",
        )
        .send()
        .await
        .ok()
        .and_then(|r| r.error_for_status().ok());
    let debian_latest = match debian {
        Some(r) => azinit::util::http::json_capped::<Value>(r, azinit::util::http::ANSWER_MAX)
            .await
            .ok()
            .and_then(|v| {
                let mut tags: Vec<String> = v["results"]
                    .as_array()?
                    .iter()
                    .filter_map(|t| t["name"].as_str())
                    .filter(|n| n.ends_with("-slim") && n.len() == "trixie-20260918-slim".len())
                    .map(String::from)
                    .collect();
                tags.sort();
                tags.pop()
            }),
        None => None,
    };
    let utils = "https://mirrors.edge.kernel.org/pub/linux/utils";
    let xfsprogs = listing_latest(
        &c,
        &format!("{utils}/fs/xfs/xfsprogs/"),
        "xfsprogs-",
        ".tar.xz",
    )
    .await;
    let urcu = listing_latest(
        &c,
        "https://lttng.org/files/urcu/",
        "userspace-rcu-",
        ".tar.bz2",
    )
    .await;
    // util-linux keeps a directory per series (v2.42/): the newest series, then its newest file
    let util_linux = match listing_latest(&c, &format!("{utils}/util-linux/"), "v", "/").await {
        Some(series) => {
            listing_latest(
                &c,
                &format!("{utils}/util-linux/v{series}/"),
                "util-linux-",
                ".tar.xz",
            )
            .await
        }
        None => None,
    };
    let inih = gh_latest_tag("benhoyt/inih", "r")
        .await
        .map(|v| format!("r{v}"));
    for (name, latest) in [
        ("xfsprogs", xfsprogs),
        ("urcu", urcu),
        ("util-linux", util_linux),
        ("inih", inih),
    ] {
        let pinned = INPUTS
            .iter()
            .find(|i| i.name == name)
            .map(|i| i.version)
            .unwrap_or("")
            .to_string();
        let current = latest.as_deref().map(|l| l == pinned).unwrap_or(true);
        rep.inputs.push(InputState {
            name: name.into(),
            pinned,
            latest,
            current,
        });
    }
    for (name, pinned, latest) in [
        (
            "limine",
            INPUTS
                .iter()
                .find(|i| i.name == "limine")
                .map(|i| i.version)
                .unwrap_or("")
                .to_string(),
            limine,
        ),
        (
            "zig",
            INPUTS
                .iter()
                .find(|i| i.name == "zig")
                .map(|i| i.version)
                .unwrap_or("")
                .to_string(),
            zig_latest,
        ),
        (
            "sqld",
            INPUTS
                .iter()
                .find(|i| i.name == "sqld")
                .map(|i| i.version)
                .unwrap_or("")
                .to_string(),
            sqld,
        ),
        (
            "intel-ucode",
            INPUTS
                .iter()
                .find(|i| i.name == "intel-ucode")
                .map(|i| i.version)
                .unwrap_or("")
                .to_string(),
            ucode,
        ),
        (
            "debian",
            super::build::DEBIAN_IMAGE
                .trim_start_matches("debian:")
                .to_string(),
            debian_latest,
        ),
    ] {
        let current = latest.as_deref().map(|l| l == pinned).unwrap_or(true);
        rep.inputs.push(InputState {
            name: name.into(),
            pinned,
            latest,
            current,
        });
    }
}

/// The newest release in a web server's directory listing at `url`: the versions between
/// `stem` and `ext` in its file names. None when the listing cannot be read.
async fn listing_latest(c: &reqwest::Client, url: &str, stem: &str, ext: &str) -> Option<String> {
    let resp = c.get(url).send().await.ok()?.error_for_status().ok()?;
    let page = azinit::util::http::text_capped(resp, azinit::util::http::ANSWER_MAX)
        .await
        .ok()?;
    newest_in_listing(&page, stem, ext)
}

/// The highest version `v` for which `<stem><v><ext>` appears in `page` (an HTML directory
/// listing). A version is digits and dots only, so release candidates and signatures
/// (`-rc1`, `.tar.xz.sign`) do not count as releases.
pub fn newest_in_listing(page: &str, stem: &str, ext: &str) -> Option<String> {
    let mut found: Vec<&str> = Vec::new();
    let mut rest = page;
    while let Some(at) = rest.find(stem) {
        let after = &rest[at + stem.len()..];
        let len = after
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(after.len());
        let mut v = &after[..len];
        let mut tail = &after[len..];
        // the extension may start with a dot the version run took ("1.2.tar.xz")
        if !tail.starts_with(ext) && ext.starts_with('.') {
            if let Some(cut) = v.rfind('.') {
                if after[cut..].starts_with(ext) {
                    tail = &after[cut..];
                    v = &after[..cut];
                }
            }
        }
        let next = tail.get(ext.len()..).and_then(|t| t.chars().next());
        let whole = tail.starts_with(ext)
            && !matches!(next, Some(c) if c.is_ascii_alphanumeric() || c == '.');
        if whole && !v.is_empty() && v.starts_with(|c: char| c.is_ascii_digit()) {
            found.push(v);
        }
        rest = &rest[at + stem.len()..];
    }
    found
        .into_iter()
        .max_by_key(|v| azlin_proto::control::semver_key(v))
        .map(String::from)
}

/// The pinned inputs `check-inputs` compares with their latest release: the kernel on its own
/// (its series and CVEs), the rest in [`other_inputs`].
pub const WATCHED: &[&str] = &[
    "kernel",
    "limine",
    "zig",
    "sqld",
    "intel-ucode",
    "xfsprogs",
    "urcu",
    "util-linux",
    "inih",
];

pub struct CheckOpts {
    pub kernel: bool,
    pub cves: bool,
    pub all: bool,
    pub json: bool,
}

pub async fn check(o: CheckOpts) -> anyhow::Result<i32> {
    let mut rep = Report {
        kernel_pinned: pinned_kernel().into(),
        ..Default::default()
    };
    if o.kernel || o.all {
        if let Err(e) = kernel_latest(&mut rep).await {
            rep.notes.push(format!("kernel.org: {e}"));
        }
    }
    if o.cves || o.all {
        if let Err(e) = kernel_cves(&mut rep).await {
            rep.notes.push(format!("cve feed: {e}"));
        }
    }
    if o.all {
        other_inputs(&mut rep).await;
        // an input pinned without a watch would age unnoticed: the report says so
        for i in INPUTS.iter().filter(|i| !WATCHED.contains(&i.name)) {
            rep.notes.push(format!(
                "{} {} is pinned but not compared with its releases (inputs.rs WATCHED)",
                i.name, i.version
            ));
        }
    }
    let todo = rep.kernel_update
        || rep.kernel_series_eol
        || !rep.cve_hits.is_empty()
        || rep.inputs.iter().any(|i| !i.current);
    if o.json {
        super::out::emit(&rep, |_| String::new())?;
    } else {
        say!(
            "kernel: pinned {} latest {}{}",
            rep.kernel_pinned,
            rep.kernel_latest.as_deref().unwrap_or("?"),
            if rep.kernel_update {
                "  <-- bump (`azctl build bump-kernel`)"
            } else {
                ""
            }
        );
        for h in &rep.cve_hits {
            say!("CVE: {} ({}): {}", h.id, h.title, h.files.join(", "));
        }
        for i in &rep.inputs {
            say!(
                "{:<8} pinned {:<24} latest {:<24} {}",
                i.name,
                i.pinned,
                i.latest.as_deref().unwrap_or("?"),
                if i.current { "ok" } else { "<-- update" }
            );
        }
        for n in &rep.notes {
            say!("note: {n}");
        }
    }
    Ok(if todo { 3 } else { 0 })
}

/// Rewrites the kernel pin everywhere (build.rs, build.sh, README) after the tarball's maintainer
/// signature has verified ([`verify_kernel_tarball`]).
pub async fn bump_kernel(version: Option<String>) -> anyhow::Result<()> {
    let old = pinned_kernel().to_string();
    let mut rep = Report::default();
    let new = match version {
        Some(v) => v,
        None => {
            kernel_latest(&mut rep).await?;
            rep.kernel_latest.ok_or_else(|| {
                anyhow::anyhow!("no release of series {} on kernel.org", series(&old))
            })?
        }
    };
    anyhow::ensure!(
        is_version(&new),
        "{new:?} is not a kernel release number (digits in two or three fields: 7.2.12)"
    );
    anyhow::ensure!(new != old, "already at {old}");
    let major = new.split('.').next().unwrap_or("7");
    let base = format!("https://cdn.kernel.org/pub/linux/kernel/v{major}.x");
    let url = format!("{base}/linux-{new}.tar.xz");
    say!("downloading {url}");
    let bytes = azinit::util::http::bytes_capped(
        client()?.get(&url).send().await?.error_for_status()?,
        super::build::INPUT_MAX,
    )
    .await?;
    let sign_url = format!("{base}/linux-{new}.tar.sign");
    let sign_bytes = azinit::util::http::bytes_capped(
        client()?.get(&sign_url).send().await?.error_for_status()?,
        SIGN_MAX,
    )
    .await?;
    // The tarball is a part file until its maintainer signature has held: `azctl build fetch` would take
    // a file of the final name for the pin's, so the name appears after the check and never before.
    let cache = super::build::cache_dir();
    std::fs::create_dir_all(&cache)?;
    let part = cache.join(format!(".linux-{new}.tar.xz.part"));
    let sign_file = cache.join(format!(".linux-{new}.tar.sign.part"));
    std::fs::write(&part, &bytes)?;
    std::fs::write(&sign_file, &sign_bytes)?;
    let keyring = iso_dir()?.join(KERNEL_KEYRING);
    let checked = verify_kernel_tarball(&part, &sign_file, &keyring, KERNEL_SIGNERS).await;
    let _ = std::fs::remove_file(&sign_file);
    let signer = match checked {
        Ok(who) => who,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    say!("linux-{new}.tar is signed by {signer}");
    // the pin is the hash of the bytes that passed, never a hash somebody else wrote down
    let sha = azlin_proto::hex(&azlin_proto::sha256(&bytes));
    std::fs::rename(&part, cache.join(format!("linux-{new}.tar.xz")))?;
    let old_sha = INPUTS
        .iter()
        .find(|i| i.name == "kernel")
        .map(|i| i.sha256)
        .unwrap_or("");
    let iso = iso_dir()?;
    let mut changed = 0;
    for rel in [
        "crates/azctl/src/ctl/build.rs",
        "image/build.sh",
        "README.md",
    ] {
        let p = iso.join(rel);
        let p = if super::look::present(&p)? {
            p
        } else {
            iso.parent().map(|r| r.join(rel)).unwrap_or(p)
        };
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let out = text
            .replace(&format!("linux-{old}"), &format!("linux-{new}"))
            .replace(&format!("\"{old}\""), &format!("\"{new}\""))
            .replace(
                &format!("KERNEL_VERSION={old}"),
                &format!("KERNEL_VERSION={new}"),
            )
            .replace(old_sha, &sha)
            .replace(&format!("**{old}**"), &format!("**{new}**"))
            .replace(&format!("kernel {old}"), &format!("kernel {new}"));
        if out != text {
            std::fs::write(&p, out)?;
            changed += 1;
            say!("updated {}", p.display());
        }
    }
    anyhow::ensure!(changed > 0, "nothing referenced {old}");
    say!(
        "kernel {old} -> {new} (sha256 {sha}, signed by {signer}); run `azctl build --kernels` and `azctl test kernel`"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pinned build input is watched for a newer release: an input added to the build
    /// without a check would age unnoticed (mkfs.xfs's four sources were).
    #[test]
    fn every_pinned_input_is_watched() {
        for i in INPUTS {
            assert!(
                WATCHED.contains(&i.name),
                "{} is pinned but `azctl build check-inputs` does not look for a newer one",
                i.name
            );
        }
    }

    /// The fingerprint of Greg Kroah-Hartman's primary key (kernel.org/category/signatures.html).
    const GREG: &str = "647F28654894E3BD457199BE38DBBDC86092693E";

    /// What `xz -cd linux-7.2.12.tar.xz | gpgv --keyring iso/kernel/keys/kernel-release.gpg --status-fd 2
    /// linux-7.2.12.tar.sign -` printed on 2026-11-05 (the tarball is the pin in build.rs).
    const REAL_7_2_12: &str = "[GNUPG:] NEWSIG\n\
[GNUPG:] KEY_CONSIDERED 647F28654894E3BD457199BE38DBBDC86092693E 0\n\
[GNUPG:] SIG_ID S9vaFaRVWgWTdd+A8jiv9QPKN/I 2026-10-21 1792571661\n\
[GNUPG:] GOODSIG 38DBBDC86092693E Greg Kroah-Hartman <gregkh@kernel.org>\n\
[GNUPG:] VALIDSIG 647F28654894E3BD457199BE38DBBDC86092693E 2026-10-21 1792571661 0 4 0 1 10 00 647F28654894E3BD457199BE38DBBDC86092693E\n";

    fn validsig(signing: &str, primary: &str) -> String {
        format!("[GNUPG:] GOODSIG 0 someone\n[GNUPG:] VALIDSIG {signing} 2026-10-21 1792571661 0 4 0 1 10 00 {primary}\n")
    }

    /// REVIEW28 T2-1: only a valid signature of a pinned PRIMARY key passes, and everything else
    /// gpgv can say is a refusal: the sums of the tarball's own CDN were taken for a check and were none.
    #[test]
    fn t2_1_good_signer_accepts_only_a_valid_signature_of_a_pinned_primary_key() {
        assert_eq!(
            good_signer(REAL_7_2_12, KERNEL_SIGNERS).as_deref(),
            Ok(format!("Greg Kroah-Hartman {GREG}").as_str()),
            "the real answer for 7.2.12"
        );
        let stranger = "1111111111111111111111111111111111111111";
        for (why, status) in [
            ("nothing was said", String::new()),
            ("a line that is not gpgv's status", format!("VALIDSIG {GREG} 2026 1 0 4 0 1 10 00 {GREG}\n")),
            ("a good signature of a stranger", validsig(stranger, stranger)),
            // the subkey is the pinned key, the primary key is not: a key of somebody else that carries ours as a subkey
            ("our fingerprint used as a subkey of a stranger's key", validsig(GREG, stranger)),
            ("GOODSIG without VALIDSIG", "[GNUPG:] GOODSIG 38DBBDC86092693E Greg\n".to_string()),
            ("a VALIDSIG without the primary key's field", format!("[GNUPG:] VALIDSIG {GREG} 2026-10-21 1 0 4 0 1 10 00\n")),
            ("a bad signature after a good one", format!("{REAL_7_2_12}[GNUPG:] BADSIG 38DBBDC86092693E Greg\n")),
            ("a bad signature before a good one", format!("[GNUPG:] BADSIG 38DBBDC86092693E Greg\n{REAL_7_2_12}")),
            ("an expired signature", format!("{REAL_7_2_12}[GNUPG:] EXPSIG 38DBBDC86092693E Greg\n")),
            ("an expired key", format!("{REAL_7_2_12}[GNUPG:] EXPKEYSIG 38DBBDC86092693E Greg\n")),
            ("a revoked key", format!("{REAL_7_2_12}[GNUPG:] REVKEYSIG 38DBBDC86092693E Greg\n")),
            ("a key the keyring lacks", "[GNUPG:] ERRSIG 38DBBDC86092693E 1 10 00 1792571661 9 647F\n[GNUPG:] NO_PUBKEY 38DBBDC86092693E\n".to_string()),
            ("a second, unknown signer beside the good one", format!("{REAL_7_2_12}{}", validsig(stranger, stranger))),
        ] {
            let got = good_signer(&status, KERNEL_SIGNERS);
            assert!(got.is_err(), "{why}: accepted as {got:?}");
        }
        // fingerprints compare without regard to case
        let lower = REAL_7_2_12.replace(GREG, &GREG.to_ascii_lowercase());
        assert!(good_signer(&lower, KERNEL_SIGNERS).is_ok());
    }

    /// Whether the programs a test of the signature needs are installed. Without them the test says
    /// SKIP, unless AZ_REQUIRE=1 (CI): then it fails, because a gate that passes by not running is none.
    fn have(tools: &[&str]) -> bool {
        let missing: Vec<&str> = tools
            .iter()
            .copied()
            .filter(|t| {
                std::process::Command::new(t)
                    .arg("--version")
                    .output()
                    .is_err()
            })
            .collect();
        if missing.is_empty() {
            return true;
        }
        assert!(
            !std::env::var("AZ_REQUIRE").is_ok_and(|v| v == "1"),
            "AZ_REQUIRE=1 and {missing:?} is not installed"
        );
        eprintln!("SKIP: {missing:?} is not installed");
        false
    }

    fn run(cmd: &mut std::process::Command) -> String {
        let out = cmd.output().expect("the program starts");
        assert!(
            out.status.success(),
            "{cmd:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// REVIEW28 T2-1 through the real programs: a tarball signed by a key in `allowed` passes; the same
    /// tarball with another list, a changed tarball, a signature of nothing, an empty or garbage signature file
    /// and a keyring without the key are refused. (A throwaway key in a throwaway GNUPGHOME.)
    #[tokio::test]
    async fn t2_1_a_tarball_signed_by_a_stranger_or_not_at_all_is_refused() {
        if !have(&["gpg", "gpgv", "xz"]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("gnupg");
        std::fs::create_dir(&home).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let gpg = |args: &[&str]| {
            let mut c = std::process::Command::new("gpg");
            c.arg("--homedir")
                .arg(&home)
                .args([
                    "--batch",
                    "--yes",
                    "--pinentry-mode",
                    "loopback",
                    "--passphrase",
                    "",
                ])
                .args(args);
            run(&mut c)
        };
        gpg(&[
            "--quick-generate-key",
            "azctl test <t@example.invalid>",
            "ed25519",
            "sign",
            "never",
        ]);
        let listing = gpg(&["--list-keys", "--with-colons"]);
        let fpr = listing
            .lines()
            .find_map(|l| {
                l.strip_prefix("fpr:::::::::")
                    .map(|f| f.trim_end_matches(':').to_string())
            })
            .expect("the key has a fingerprint");
        let ring = dir.path().join("ring.gpg");
        gpg(&["--output", ring.to_str().unwrap(), "--export", &fpr]);

        let tar = dir.path().join("linux-9.9.9.tar");
        std::fs::write(
            &tar,
            (0..300_000u32)
                .map(|i| (i % 251) as u8)
                .collect::<Vec<u8>>(),
        )
        .unwrap();
        let sign = dir.path().join("linux-9.9.9.tar.sign");
        gpg(&[
            "--output",
            sign.to_str().unwrap(),
            "--detach-sign",
            tar.to_str().unwrap(),
        ]);
        run(std::process::Command::new("xz")
            .args(["-k", "-f"])
            .arg(&tar));
        let tar_xz = dir.path().join("linux-9.9.9.tar.xz");

        let ours: &[(&str, &str)] = &[(fpr.as_str(), "the test key")];
        let who = verify_kernel_tarball(&tar_xz, &sign, &ring, ours)
            .await
            .expect("the signed tarball passes");
        assert!(who.contains(&fpr), "{who}");

        let other: &[(&str, &str)] = &[(GREG, "Greg Kroah-Hartman")];
        let err = verify_kernel_tarball(&tar_xz, &sign, &ring, other)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("not one of KERNEL_SIGNERS"),
            "a signer that is not listed: {err}"
        );

        // the tarball was changed after it was signed
        let mut bytes = std::fs::read(&tar).unwrap();
        bytes[1234] ^= 1;
        std::fs::write(&tar, &bytes).unwrap();
        run(std::process::Command::new("xz")
            .args(["-k", "-f"])
            .arg(&tar));
        let err = verify_kernel_tarball(&tar_xz, &sign, &ring, ours)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("BADSIG"), "a changed tarball: {err}");

        // no signature, a garbage signature, a keyring without the key
        let empty = dir.path().join("empty.sign");
        std::fs::write(&empty, b"").unwrap();
        assert!(
            verify_kernel_tarball(&tar_xz, &empty, &ring, ours)
                .await
                .is_err(),
            "an empty signature file"
        );
        let junk = dir.path().join("junk.sign");
        std::fs::write(&junk, b"this is not a signature").unwrap();
        assert!(
            verify_kernel_tarball(&tar_xz, &junk, &ring, ours)
                .await
                .is_err(),
            "a garbage signature file"
        );
        let no_key = dir.path().join("nokey.gpg");
        std::fs::write(&no_key, b"").unwrap();
        assert!(
            verify_kernel_tarball(&tar_xz, &sign, &no_key, ours)
                .await
                .is_err(),
            "a keyring without the signer"
        );
        // a tarball that is not xz at all
        let not_xz = dir.path().join("not.tar.xz");
        std::fs::write(&not_xz, b"plain bytes").unwrap();
        assert!(
            verify_kernel_tarball(&not_xz, &sign, &ring, ours)
                .await
                .is_err(),
            "a file xz cannot read"
        );
    }

    /// REVIEW28 T2-1: the fingerprint list in the code is the trust root and the keyring file is only where
    /// the keys are kept: the file holds the primary keys of KERNEL_SIGNERS, no more and no fewer.
    #[test]
    fn t2_1_the_pinned_keyring_holds_exactly_the_pinned_signers_keys() {
        if !have(&["gpg"]) {
            return;
        }
        let ring = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(KERNEL_KEYRING);
        let ring =
            std::fs::canonicalize(&ring).unwrap_or_else(|e| panic!("{}: {e}", ring.display()));
        let listing = run(std::process::Command::new("gpg")
            .args(["--show-keys", "--with-colons"])
            .arg(&ring));
        // the fingerprint line right after each `pub` line is the primary key's
        let mut primaries = Vec::new();
        let mut lines = listing.lines();
        while let Some(l) = lines.next() {
            if l.starts_with("pub:") {
                let f = lines
                    .find(|x| x.starts_with("fpr:"))
                    .expect("a pub key has a fingerprint");
                primaries.push(f.split(':').nth(9).unwrap().to_string());
            }
        }
        primaries.sort();
        let mut pinned: Vec<String> = KERNEL_SIGNERS.iter().map(|(f, _)| f.to_string()).collect();
        pinned.sort();
        assert_eq!(
            primaries,
            pinned,
            "{} and KERNEL_SIGNERS disagree",
            ring.display()
        );
    }

    /// REVIEW28 T2-10: a value from kernel.org's JSON goes into URLs, file names, a branch name and the
    /// pin; `7.2.13$(cmd)` has the series 7.2 and used to pass as the newest release.
    #[test]
    fn t2_10_a_release_number_is_digits_in_two_or_three_fields() {
        for ok in ["7.2", "7.2.12", "6.18.5", "10.0.1"] {
            assert!(is_version(ok), "{ok}");
        }
        for bad in [
            "",
            "7",
            "7.2.12.1",
            "7..2",
            "7.2.",
            ".7.2",
            "7.2.13$(touch x)",
            "7.2.12-rc1",
            "7.2.1;x",
            "7.2.\n3",
            "7.2.1 2",
            "٣.٢",
            "7.2.1234567890",
        ] {
            assert!(!is_version(bad), "{bad:?}");
        }
    }

    #[test]
    fn t2_10_a_hostile_release_in_the_json_is_never_the_newest() {
        let releases: Vec<Value> = serde_json::from_str(
            r#"[{"version":"7.2.13$(touch x)","moniker":"stable"},{"version":"7.3.1","moniker":"mainline"},
                {"version":"7.2.12","moniker":"stable"},{"moniker":"stable"}]"#,
        )
        .unwrap();
        assert_eq!(
            newest_of_series(&releases, "7.2").as_deref(),
            Some("7.2.12")
        );
        assert_eq!(newest_of_series(&releases, "7.3").as_deref(), Some("7.3.1"));
        assert_eq!(newest_of_series(&releases, "6.18"), None);
    }

    /// The listings of kernel.org's mirror and lttng.org: the newest release by version, not by
    /// text, without signatures and release candidates.
    #[test]
    fn the_newest_release_is_read_from_a_directory_listing() {
        let xfs = r#"<a href="xfsprogs-6.9.0.tar.xz">xfsprogs-6.9.0.tar.xz</a>
<a href="xfsprogs-7.2.0.tar.sign">xfsprogs-7.2.0.tar.sign</a>
<a href="xfsprogs-7.2.0.tar.xz">xfsprogs-7.2.0.tar.xz</a>
<a href="xfsprogs-7.10.0-rc1.tar.xz">xfsprogs-7.10.0-rc1.tar.xz</a>
<a href="xfsprogs-7.3.1.tar.xz">xfsprogs-7.3.1.tar.xz</a>"#;
        assert_eq!(
            newest_in_listing(xfs, "xfsprogs-", ".tar.xz").as_deref(),
            Some("7.3.1")
        );
        let urcu = r#"<a href="userspace-rcu-0.15.7.tar.bz2">x</a> <a href="userspace-rcu-0.15.7.tar.bz2.asc">x</a>
<a href="userspace-rcu-0.9.9.tar.bz2">x</a>"#;
        assert_eq!(
            newest_in_listing(urcu, "userspace-rcu-", ".tar.bz2").as_deref(),
            Some("0.15.7")
        );
        let series =
            r#"<a href="v2.9/">v2.9/</a> <a href="v2.42/">v2.42/</a> <a href="v2.41/">v2.41/</a>"#;
        assert_eq!(newest_in_listing(series, "v", "/").as_deref(), Some("2.42"));
        assert_eq!(newest_in_listing("nothing here", "v", "/"), None);
    }
}
