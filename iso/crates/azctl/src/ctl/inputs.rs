//! `azctl build check-inputs` and `azctl build bump-kernel` (§8.4): is there a newer stable kernel of
//! the pinned series, does a kernel CVE touch a file compiled into our kernels, and are the other pinned
//! inputs (Rust, Limine, Zig, sqld, Debian) current. The daily job (`iso-kernel-check.yml`) opens the
//! bump PR; the weekly job reports the rest. Exit code 3 means "something to do".

use serde::Serialize;
use serde_json::Value;

use super::build::{iso_dir, out_dir, INPUTS, RUST_VERSION};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub kernel_pinned: String,
    pub kernel_latest: Option<String>,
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

fn client() -> anyhow::Result<reqwest::Client> {
    super::http::builder(std::time::Duration::from_secs(60))
        .user_agent(format!(
            "azctl/{} (+https://azlin.io)",
            azlin_proto::version()
        ))
        .build()
        .map_err(|e| anyhow::anyhow!("the HTTP client: {e}"))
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
    let same: Vec<&Value> = releases
        .iter()
        .filter(|r| {
            r["version"]
                .as_str()
                .map(|s| series(s) == pinned_series)
                .unwrap_or(false)
        })
        .collect();
    match same.first() {
        Some(r) => {
            let latest = r["version"].as_str().unwrap_or("").to_string();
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

/// The tarball's SHA-256 from kernel.org's signed sums (the signature itself is checked by CI's
/// `gpg --verify` step; here the sum is read from the clearsigned text).
pub async fn kernel_sha256(version: &str) -> anyhow::Result<String> {
    let major = version.split('.').next().unwrap_or("7");
    let url = format!("https://cdn.kernel.org/pub/linux/kernel/v{major}.x/sha256sums.asc");
    let text = azinit::util::http::text_capped(
        client()?.get(&url).send().await?.error_for_status()?,
        azinit::util::http::ANSWER_MAX,
    )
    .await?;
    let want = format!("linux-{version}.tar.xz");
    text.lines()
        .find_map(|l| {
            let (sum, file) = l.split_once("  ")?;
            (file.trim() == want).then(|| sum.trim().to_string())
        })
        .ok_or_else(|| anyhow::anyhow!("{want} not in {url}"))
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
        if let Some(v) = rep.kernel_latest.clone().filter(|_| rep.kernel_update) {
            match kernel_sha256(&v).await {
                Ok(s) => rep.kernel_sha256 = Some(s),
                Err(e) => rep.notes.push(format!("sha256sums: {e}")),
            }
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

/// Rewrites the kernel pin everywhere (build.rs, build.sh, README, PLAN) after verifying the tarball.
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
    anyhow::ensure!(new != old, "already at {old}");
    let sha = kernel_sha256(&new).await?;
    let major = new.split('.').next().unwrap_or("7");
    let url = format!("https://cdn.kernel.org/pub/linux/kernel/v{major}.x/linux-{new}.tar.xz");
    say!("downloading {url}");
    let bytes = azinit::util::http::bytes_capped(
        client()?.get(&url).send().await?.error_for_status()?,
        super::build::INPUT_MAX,
    )
    .await?;
    let got = azlin_proto::hex(&azlin_proto::sha256(&bytes));
    anyhow::ensure!(
        got == sha,
        "linux-{new}.tar.xz: SHA-256 {got} does not match kernel.org's {sha}"
    );
    let cache = super::build::cache_dir();
    std::fs::create_dir_all(&cache)?;
    std::fs::write(cache.join(format!("linux-{new}.tar.xz")), &bytes)?;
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
        ".github/workflows/iso.yml",
    ] {
        let p = iso.join(rel);
        let p = if p.exists() {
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
        "kernel {old} -> {new} (sha256 {sha}); run `azctl build --kernels` and `azctl test kernel`"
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
