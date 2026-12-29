//! `azctl build` (D59, D60): the one build entry point. Rust binaries build natively (`cargo zigbuild` for
//! the musl image targets); kernels and images run `image/build.sh`, natively on Linux or inside the
//! pinned Debian container on macOS. `build fetch` fills the input cache; `--offline` builds from it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::config::CtlConfig;

/// Pinned inputs (§8.4), by version and SHA-256. Checked and bumped by the weekly job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Input {
    pub name: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub file: &'static str,
    /// The build host (as `host_suffix`) a prebuilt tool runs on; `None` for sources, which every host
    /// needs. `build fetch` downloads only the tools of the host it runs on.
    pub host: Option<&'static str>,
}

pub const INPUTS: &[Input] = &[
    Input {
        name: "kernel",
        version: "7.2.12",
        url: "https://cdn.kernel.org/pub/linux/kernel/v7.x/linux-7.2.12.tar.xz",
        sha256: "bb18468a8dc8978aa00caa6446e753f7b6da3fee56b6b7f38b16f9430ba02d4f",
        file: "linux-7.2.12.tar.xz",
        host: None,
    },
    Input {
        name: "limine",
        version: "12.9.4",
        url: "https://github.com/limine-bootloader/limine/releases/download/v12.9.4/limine-12.9.4.tar.gz",
        sha256: "4f75ffca8e11a1030e43e2b9ab82fac1a0f8985e1c40d429fea9fd2972693447",
        file: "limine-12.9.4.tar.gz",
        host: None,
    },
    // the image's static mkfs.xfs (image/mkxfs.sh): xfsprogs and the libraries it links
    Input {
        name: "xfsprogs",
        version: "7.2.1",
        url: "https://mirrors.edge.kernel.org/pub/linux/utils/fs/xfs/xfsprogs/xfsprogs-7.2.1.tar.xz",
        sha256: "c45f5fd81fdebcdae61938fcfdff86c9960b39fc89a06df633730d93876cd27d",
        file: "xfsprogs-7.2.1.tar.xz",
        host: None,
    },
    Input {
        name: "urcu",
        version: "0.15.7",
        url: "https://lttng.org/files/urcu/userspace-rcu-0.15.7.tar.bz2",
        sha256: "2556b83adc0f9b3ac8024e613e17d014d04c4c49110604ce55fcb14eae32edd3",
        file: "userspace-rcu-0.15.7.tar.bz2",
        host: None,
    },
    Input {
        name: "inih",
        version: "r62",
        url: "https://github.com/benhoyt/inih/archive/refs/tags/r62.tar.gz",
        sha256: "9c15fa751bb8093d042dae1b9f125eb45198c32c6704cd5481ccde460d4f8151",
        file: "inih-r62.tar.gz",
        host: None,
    },
    Input {
        name: "util-linux",
        version: "2.42.4",
        url: "https://mirrors.edge.kernel.org/pub/linux/utils/util-linux/v2.42/util-linux-2.42.4.tar.xz",
        sha256: "fbd62a100ab7bb8746ba0661255c3c48185b1e9021507c624da01fbc696330ec",
        file: "util-linux-2.42.4.tar.xz",
        host: None,
    },
    Input {
        name: "zig",
        version: "0.17.0",
        url: "https://ziglang.org/download/0.17.0/zig-x86_64-linux-0.17.0.tar.xz",
        sha256: "1cbe9df9f27e6b78d14ccbca43b6703a404ef79ef1c463de901d7f088d4e2026",
        file: "zig-x86_64-linux-0.17.0.tar.xz",
        host: Some("x86_64-linux"),
    },
    Input {
        name: "zig",
        version: "0.17.0",
        url: "https://ziglang.org/download/0.17.0/zig-aarch64-linux-0.17.0.tar.xz",
        sha256: "9e8d11661d4ae3bd57702a3832781e23ad151dde5798e16a5ccd503f65234ff8",
        file: "zig-aarch64-linux-0.17.0.tar.xz",
        host: Some("aarch64-linux"),
    },
    Input {
        name: "zig",
        version: "0.17.0",
        url: "https://ziglang.org/download/0.17.0/zig-aarch64-macos-0.17.0.tar.xz",
        sha256: "b607e9b9234790a008116ae5bdb71c6243b84b9fb42a53a9e70fde41c06c536a",
        file: "zig-aarch64-macos-0.17.0.tar.xz",
        host: Some("aarch64-darwin"),
    },
    Input {
        name: "zig",
        version: "0.17.0",
        url: "https://ziglang.org/download/0.17.0/zig-x86_64-macos-0.17.0.tar.xz",
        sha256: "4f9a1c5269aa17ebda5e6d3c2b89d6cbf36f7d2b22a0306e9ab98f25f95529c6",
        file: "zig-x86_64-macos-0.17.0.tar.xz",
        host: Some("x86_64-darwin"),
    },
    // Intel's CPU microcode, built into the x86 kernel for early loading (the profiles' `firmware`):
    // a release of github.com/intel/Intel-Linux-Processor-Microcode-Data-Files, published 2026-09-25
    Input {
        name: "intel-ucode",
        version: "20260925",
        url: "https://github.com/intel/Intel-Linux-Processor-Microcode-Data-Files/archive/refs/tags/microcode-20260925.tar.gz",
        sha256: "0ec19023dad1e6dd0c5909174b8dff2555b91cf01671e36271a1ef36655c0cfc",
        file: "microcode-20260925.tar.gz",
        host: None,
    },
    Input {
        name: "sqld",
        version: "0.24.32",
        url: "https://github.com/tursodatabase/libsql/releases/download/libsql-server-v0.24.32/libsql-server-x86_64-unknown-linux-gnu.tar.xz",
        sha256: "71720fc8648c19efef416efebd47145ef59b62e198770533530a858e1336879f",
        file: "libsql-server-x86_64-unknown-linux-gnu.tar.xz",
        host: Some("x86_64-linux"),
    },
];

/// Tools for the established-tool checks (§16.5): fetched by `build fetch --only s3s-fs,minio,warp`
/// into `<cache>/tools/bin`. s3s-fs and MinIO are built from source (cargo install / go install; go
/// compares the source of this version with Go's checksum database), warp is a pinned release
/// tarball.
pub const S3S_FS_VERSION: &str = "0.17.0";
pub const MINIO_SOURCE: &str = "github.com/minio/minio@v0.0.0-20260212201848-7aac2a2c5b7c";
pub const WARP_URL: &str =
    "https://github.com/minio/warp/releases/download/v1.3.0/warp_Linux_x86_64.tar.gz";
/// The most a pinned input's download may be (the biggest is the kernel's tarball, 160 MB); the SHA-256 is checked after.
pub(crate) const INPUT_MAX: usize = 512 * 1024 * 1024;
pub const WARP_SHA256: &str = "e406bf04136ac1545b2a61d8d2b01823ec6e5f039d1af1b762a585e210a1b245";

pub const DEBIAN_IMAGE: &str = "debian:trixie-20261020-slim";
pub const RUST_VERSION: &str = "1.100.1";
pub const ZIGBUILD_VERSION: &str = "0.23.4";

pub fn cache_dir() -> PathBuf {
    if let Ok(d) = crate::ctx::var("AZLIN_BUILD_CACHE") {
        return PathBuf::from(d);
    }
    if let Ok(cfg) = CtlConfig::load() {
        if let Some(d) = cfg.build.cache_dir {
            return PathBuf::from(d);
        }
    }
    let home = crate::ctx::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join(".cache")
        .join("azlin")
        .join("build")
}

pub fn iso_dir() -> anyhow::Result<PathBuf> {
    super::dev::workspace_root()
        .map(|r| r.join("iso"))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "run inside the repository (iso/Cargo.toml not found above the current directory)"
            )
        })
}

pub fn out_dir() -> anyhow::Result<PathBuf> {
    Ok(iso_dir()?.join("out"))
}

/// The SHA-256 of a file, read in pieces, as hex.
pub(crate) fn sha256_file(p: &Path) -> anyhow::Result<String> {
    use sha2::Digest;
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(azlin_proto::hex(&h.finalize()))
}

/// Downloads every pinned input into the cache (and verifies what is already there).
pub async fn fetch(only: Option<&str>, sync_bucket: bool) -> anyhow::Result<()> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let client = super::http::client(std::time::Duration::from_secs(1800))?;
    let wanted = |name: &str| {
        only.map(|o| o.split(',').any(|x| x.trim() == name))
            .unwrap_or(true)
    };
    let host = host_suffix();
    for i in INPUTS
        .iter()
        .filter(|i| wanted(i.name) && i.host.is_none_or(|h| h == host))
    {
        let p = dir.join(i.file);
        if super::look::present(&p)? && sha256_file(&p)? == i.sha256 {
            say!("{:<8} {:<10} cached   {}", i.name, i.version, p.display());
            continue;
        }
        say!("{:<8} {:<10} fetching {}", i.name, i.version, i.url);
        let bytes = azinit::util::http::bytes_capped(
            client.get(i.url).send().await?.error_for_status()?,
            INPUT_MAX,
        )
        .await?;
        let got = azlin_proto::hex(&azlin_proto::sha256(&bytes));
        anyhow::ensure!(
            got == i.sha256,
            "{}: SHA-256 mismatch: expected {} got {got}",
            i.name,
            i.sha256
        );
        std::fs::write(&p, &bytes)?;
    }
    // vendored crates
    let vendor = dir.join("vendor");
    if wanted("crates") {
        say!("crates   vendoring into {}", vendor.display());
        let st = crate::ctx::command("cargo")
            .args(["vendor", "--locked", "--versioned-dirs"])
            .arg(&vendor)
            .current_dir(iso_dir()?)
            .status()?;
        anyhow::ensure!(st.success(), "cargo vendor failed");
    }
    if wanted("image") {
        if let Some(rt) = container_runtime() {
            let oci = dir.join("debian-build-image.tar");
            if !super::look::present(&oci)? {
                say!("image    saving {DEBIAN_IMAGE} as an OCI archive");
                let _ = crate::ctx::command(&rt)
                    .args(["pull", DEBIAN_IMAGE])
                    .status();
                let _ = crate::ctx::command(&rt)
                    .args(["save", "-o"])
                    .arg(&oci)
                    .arg(DEBIAN_IMAGE)
                    .status();
            }
        } else {
            say!("image    no container runtime: the Debian build image is not cached (fine on Linux)");
        }
    }
    let tools = dir.join("tools");
    if wanted("s3s-fs") && !super::look::present(&tools.join("bin").join("s3s-fs"))? {
        say!("s3s-fs   cargo install s3s-fs {S3S_FS_VERSION}");
        let st = crate::ctx::command("cargo")
            .args([
                "install",
                "s3s-fs",
                "--version",
                S3S_FS_VERSION,
                "--locked",
                "--root",
            ])
            .arg(&tools)
            .status()?;
        if !st.success() {
            say!("s3s-fs   install failed (the differential suite skips it)");
        }
    }
    if wanted("minio") && !super::look::present(&tools.join("bin").join("minio"))? {
        say!("minio    go install {MINIO_SOURCE}");
        let st = crate::ctx::command("go")
            .args(["install", MINIO_SOURCE])
            .env("GOBIN", tools.join("bin"))
            .env("GOPATH", dir.join("go"))
            .status();
        if !st.map(|s| s.success()).unwrap_or(false) {
            say!("minio    install failed or no Go toolchain (the differential suite skips it)");
        }
    }
    if wanted("warp") && !super::look::present(&tools.join("bin").join("warp"))? {
        say!("warp     fetching {WARP_URL}");
        let bytes = azinit::util::http::bytes_capped(
            client.get(WARP_URL).send().await?.error_for_status()?,
            INPUT_MAX,
        )
        .await?;
        let got = azlin_proto::hex(&azlin_proto::sha256(&bytes));
        anyhow::ensure!(
            got == WARP_SHA256,
            "warp: SHA-256 mismatch: expected {WARP_SHA256} got {got}"
        );
        let tar = dir.join("warp_Linux_x86_64.tar.gz");
        std::fs::write(&tar, &bytes)?;
        std::fs::create_dir_all(tools.join("bin"))?;
        let st = crate::ctx::command("tar")
            .arg("-xzf")
            .arg(&tar)
            .arg("-C")
            .arg(tools.join("bin"))
            .arg("warp")
            .status()?;
        anyhow::ensure!(st.success(), "extracting warp failed");
    }
    if sync_bucket {
        sync_cache_bucket(&dir).await?;
    }
    say!("input cache: {}", dir.display());
    Ok(())
}

/// Mirrors the cache into the `azlin-build-cache` bucket (our storage / R2; MinIO in tests).
pub async fn sync_cache_bucket(dir: &Path) -> anyhow::Result<()> {
    let cfg = CtlConfig::load()?;
    let Some(bucket) = cfg.build.cache_bucket.clone() else {
        say!("no build.cache_bucket configured: skipping the bucket sync");
        return Ok(());
    };
    let endpoint = cfg
        .build
        .cache_endpoint
        .clone()
        .or_else(|| crate::ctx::var("AZLIN_CACHE_ENDPOINT").ok())
        .ok_or_else(|| anyhow::anyhow!("build.cache_endpoint"))?;
    let akid = crate::ctx::var("AZLIN_CACHE_ACCESS_KEY").or_else(|_| {
        // gate:keychain::get_lenient( allow: the key store is the fallback after the variable: none, or a key store that cannot be read (said), is the missing-key error of this line, and nothing is made from it [X-DELTA-STRUCT-KIT-9]
        super::keychain::get_lenient("build/cache-access-key").ok_or(std::env::VarError::NotPresent)
    })?;
    let secret = crate::ctx::var("AZLIN_CACHE_SECRET_KEY").or_else(|_| {
        // gate:keychain::get_lenient( allow: the key store is the fallback after the variable: none, or a key store that cannot be read (said), is the missing-key error of this line, and nothing is made from it [X-DELTA-STRUCT-KIT-9]
        super::keychain::get_lenient("build/cache-secret-key").ok_or(std::env::VarError::NotPresent)
    })?;
    let s3 = azlin_proto::s3req::S3Client::with_static_keys(&endpoint, &bucket, &akid, &secret);
    let http = super::http::client(std::time::Duration::from_secs(1800))?;
    for i in INPUTS {
        let p = dir.join(i.file);
        if !super::look::present(&p)? {
            continue;
        }
        let key = format!("inputs/{}", i.file);
        let head = super::testing::send(&http, s3.head_object(azinit::util::now(), &key)).await?;
        if head.0 == 200 {
            continue;
        }
        let body = std::fs::read(&p)?;
        let r = super::testing::send(
            &http,
            s3.put_object(
                azinit::util::now(),
                &key,
                body,
                "application/octet-stream",
                vec![],
            ),
        )
        .await?;
        anyhow::ensure!(r.0 == 200, "upload {key}: http {}", r.0);
        say!("synced {key}");
    }
    Ok(())
}

pub fn container_runtime() -> Option<String> {
    if let Ok(cfg) = CtlConfig::load() {
        if let Some(r) = cfg.build.container_runtime {
            return Some(r);
        }
    }
    ["docker", "podman", "nerdctl"]
        .iter()
        .find(|b| which(b))
        .map(|s| s.to_string())
}

#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C probe: a PATH search skips what it cannot look at, as a shell does; no container runtime found is said and the build goes on without one"
)]
fn which(bin: &str) -> bool {
    crate::ctx::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
pub struct BuildOpts {
    pub all: bool,
    pub host: bool,
    pub image_binaries: bool,
    pub kernels: bool,
    pub images: bool,
    pub offline: bool,
    /// The image lines to build (`generic-x86-v1`); empty: every line a profile needs.
    pub image_slugs: Vec<String>,
    pub release: bool,
}

/// The image lines to build: the ones named, else one per arch that has profiles, each built for
/// its arch's baseline. A name that is not an image slug is refused.
pub fn image_lines(named: &[String]) -> anyhow::Result<Vec<String>> {
    if named.is_empty() {
        let mut v: Vec<String> = Vec::new();
        for p in super::profiles::all()? {
            let line = azlin_proto::profile::image_line(p.arch, p.arch.baseline());
            if !v.contains(&line) {
                v.push(line);
            }
        }
        v.sort();
        return Ok(v);
    }
    for n in named {
        azlin_proto::profile::parse_image_slug(n).map_err(|e| anyhow::anyhow!(e))?;
    }
    Ok(named.to_vec())
}

/// `SOURCE_DATE_EPOCH` for reproducibility: the run's variable, else the commit time of HEAD
/// (D59). Without either the build is dated 1970 (0) and says so and why: its files then carry
/// no real date, and it does not reproduce a build of the commit.
pub fn source_date_epoch(iso: &Path) -> i64 {
    if let Ok(s) = crate::ctx::var("SOURCE_DATE_EPOCH") {
        match s.trim().parse() {
            Ok(t) => return t,
            Err(_) => errln!("warning: SOURCE_DATE_EPOCH {s:?} is no number of seconds: the commit's time is used"),
        }
    }
    let dated = super::git::run(
        Some(iso),
        &["log", "-1", "--format=%ct"],
        "date the build by its commit (SOURCE_DATE_EPOCH)",
    )
    .and_then(|s| {
        s.parse::<i64>()
            .map_err(|e| anyhow::anyhow!("git log answered {s:?}: {e}"))
    });
    match dated {
        Ok(t) => t,
        Err(e) => {
            errln!(
                "warning: SOURCE_DATE_EPOCH is 0 (1970) for this build, so its files carry no real date and it does not reproduce the commit's build: {e:#}. Build in a git checkout, or set SOURCE_DATE_EPOCH"
            );
            0
        }
    }
}

/// HEAD's commit in the checkout at `iso`, from the git program.
///
/// # Errors
/// git not installed (named), or no commit to name (not a checkout).
pub fn head_commit(iso: &Path) -> anyhow::Result<String> {
    super::git::run(
        Some(iso),
        &["rev-parse", "HEAD"],
        "name the commit an image is built from",
    )
}

/// [`head_commit`] where a commit is only a note (a profile's registration): empty, after a
/// warning that says why, when there is none.
pub fn git_commit(iso: &Path) -> String {
    head_commit(iso).unwrap_or_else(|e| {
        errln!(
            "warning: the commit of {} is not known: {e:#}",
            iso.display()
        );
        String::new()
    })
}

pub async fn build(o: BuildOpts) -> anyhow::Result<()> {
    let iso = iso_dir()?;
    let out = out_dir()?;
    std::fs::create_dir_all(&out)?;
    let sde = source_date_epoch(&iso);
    let all = o.all || (!o.host && !o.image_binaries && !o.kernels && !o.images);
    let cache = cache_dir();
    let mut env: Vec<(String, String)> = vec![
        ("SOURCE_DATE_EPOCH".into(), sde.to_string()),
        ("CARGO_INCREMENTAL".into(), "0".into()),
        (
            "RUSTFLAGS".into(),
            format!(
                "--remap-path-prefix={}=/src --remap-path-prefix={}=/cargo",
                iso.display(),
                crate::ctx::var("CARGO_HOME").unwrap_or_else(|_| format!(
                    "{}/.cargo",
                    crate::ctx::var("HOME").unwrap_or_default()
                ))
            ),
        ),
    ];
    if o.offline {
        let vendor = cache.join("vendor");
        anyhow::ensure!(
            super::look::present(&vendor)?,
            "offline build needs the vendored crates: run `azctl build fetch` first"
        );
        let cfg = iso.join(".cargo").join("offline.toml");
        std::fs::write(&cfg, format!("[source.crates-io]\nreplace-with = \"vendored\"\n[source.vendored]\ndirectory = \"{}\"\n[net]\noffline = true\n", vendor.display()))?;
        env.push(("CARGO_NET_OFFLINE".into(), "true".into()));
        env.push(("AZLIN_OFFLINE".into(), "1".into()));
    }
    let profile = if o.release || all { "release" } else { "dev" };
    if all || o.host {
        say!("== host binaries ({profile})");
        // azctl (dev) plus azinit (dev): `dev up --processes` starts azinit next to azctl
        let mut cmd = crate::ctx::command("cargo");
        cmd.args([
            "build",
            "-p",
            "azctl",
            "-p",
            "azinit",
            "--features",
            "azctl/dev,azinit/dev",
        ]);
        if profile == "release" {
            cmd.arg("--release");
        }
        if o.offline {
            cmd.args(["--config", ".cargo/offline.toml", "--offline"]);
        }
        run(&mut cmd, &iso, &env)?;
        let bin = iso.join("target").join(profile).join("azctl");
        let suffix = host_suffix();
        std::fs::copy(&bin, out.join(format!("azctl-host-dev-{suffix}")))?;
        std::fs::copy(
            iso.join("target").join(profile).join("azinit"),
            out.join(format!("azinit-host-dev-{suffix}")),
        )?;
        let mut cmd = crate::ctx::command("cargo");
        cmd.args(["build", "-p", "azctl", "--features", "host"]);
        if profile == "release" {
            cmd.arg("--release");
        }
        if o.offline {
            cmd.args(["--config", ".cargo/offline.toml", "--offline"]);
        }
        run(&mut cmd, &iso, &env)?;
        std::fs::copy(&bin, out.join(format!("azctl-host-{suffix}")))?;
    }
    if all || o.image_binaries {
        say!("== image binaries (musl, static)");
        let zig = ensure_zig(&cache)?;
        // the pinned cargo-zigbuild, installed into the cache (not over the user's own)
        let zigbuild_root = cache
            .join("tools")
            .join(format!("cargo-zigbuild-{ZIGBUILD_VERSION}"));
        let path = format!(
            "{}:{}:{}",
            zigbuild_root.join("bin").display(),
            zig.display(),
            crate::ctx::var("PATH").unwrap_or_default()
        );
        let mut env2 = env.clone();
        env2.push(("PATH".into(), path));
        if !super::look::file(&zigbuild_root.join("bin").join("cargo-zigbuild"))? {
            say!("installing cargo-zigbuild {ZIGBUILD_VERSION}");
            let mut cmd = crate::ctx::command("cargo");
            cmd.args([
                "install",
                "cargo-zigbuild",
                "--version",
                ZIGBUILD_VERSION,
                "--locked",
                "--root",
            ])
            .arg(&zigbuild_root);
            run(&mut cmd, &iso, &env2)?;
        }
        let lines = image_lines(&o.image_slugs)?;
        let version = image_version(&iso)?;
        for (target, arch) in [
            ("x86_64-unknown-linux-musl", "x86_64"),
            ("aarch64-unknown-linux-musl", "aarch64"),
        ] {
            if !lines.iter().any(|l| image_line_machine(l) == Some(arch)) {
                continue;
            }
            // the pinned binary itself, as `cargo zigbuild` would run it (cargo prefers
            // `$CARGO_HOME/bin` when the PATH lacks it)
            let (args, control_url) = image_build(target);
            let mut cmd = crate::ctx::command(zigbuild_root.join("bin").join("cargo-zigbuild"));
            cmd.args(args);
            if o.offline {
                cmd.args(["--config", ".cargo/offline.toml", "--offline"]);
            }
            let mut env3 = env2.clone();
            release_keys_ok(
                crate::ctx::var("AZLIN_RELEASE_PUBKEY").ok().as_deref(),
                control_url.is_some(),
                super::relkey::dev_public_key(&super::dev::state_dir()).as_deref(),
            )
            .map_err(|e| anyhow::anyhow!(e))?;
            approvers_anchor_ok(
                crate::ctx::var("AZLIN_APPROVERS_ANCHOR").ok().as_deref(),
                control_url.is_some(),
            )
            .map_err(|e| anyhow::anyhow!(e))?;
            if let Some(url) = control_url {
                env3.push(("AZLIN_CONTROL_URL".into(), url));
            }
            // the target's flags join the reproducibility flags (a later RUSTFLAGS wins)
            let remap = env
                .iter()
                .find(|(k, _)| k == "RUSTFLAGS")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            env3.push(("RUSTFLAGS".into(), image_rustflags(target, &remap)));
            env3.push(version_env(&version));
            env3.extend(image_c_env(target));
            run(&mut cmd, &iso, &env3)?;
            // where cargo put it: the run's target folder when one is set (ST-33)
            let target_dir = env3
                .iter()
                .rev()
                .find(|(k, _)| k == "CARGO_TARGET_DIR")
                .map(|(_, v)| v.clone())
                .or_else(|| crate::ctx::var("CARGO_TARGET_DIR").ok());
            let built = image_binary(&iso, target_dir.as_deref(), target);
            let elf = std::fs::read(&built)?;
            static_pie_check(&elf)
                .and_then(|()| version_check(&elf, &version))
                .map_err(|e| anyhow::anyhow!("{}: {e}", built.display()))?;
            std::fs::copy(&built, out.join(format!("azinit-{arch}")))?;
            say!("   {}", out.join(format!("azinit-{arch}")).display());
        }
    }
    if all || o.kernels || o.images {
        say!("== kernels and images");
        let (what, built) = if o.kernels && !o.images && !all {
            ("kernels", Built::Kernel)
        } else if o.images && !o.kernels && !all {
            ("images", Built::KernelAndMedia)
        } else {
            ("all", Built::KernelAndMedia)
        };
        let mut args = vec![what.to_string()];
        let lines = image_lines(&o.image_slugs)?;
        for line in &lines {
            write_image_inputs(&out, line)?;
            args.push(format!("--image={line}"));
        }
        // the boot loader's sentence names the version too
        let mut env2 = env.clone();
        env2.push(version_env(&image_version(&iso)?));
        run_image_build(&iso, &cache, &args, &env2)?;
        for line in &lines {
            let release_build = image_control_url().is_some();
            let m = write_image_manifest(&out, &iso, line, built, sde, release_build)?;
            say!(
                "   {}/images/{line}/manifest.json: {} {}",
                out.display(),
                m.version,
                m.channel.as_str()
            );
        }
    }
    say!("done: {}", out.display());
    Ok(())
}

/// The control URL an image build compiles in (`AZLIN_CONTROL_URL`, empty counts as none): with
/// one the build is a release build, without one a dev build ([`image_cargo_args`]).
pub fn image_control_url() -> Option<String> {
    crate::ctx::var("AZLIN_CONTROL_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// What `azctl build --image-binaries` runs for `target`: the cargo arguments of its kind as this
/// run's [`image_control_url`] decides it, and that URL.
pub fn image_build(target: &str) -> (Vec<String>, Option<String>) {
    let url = image_control_url();
    (image_cargo_args(target, url.is_some()), url)
}

/// The cargo arguments of the image binary for `target`: azinit with the `image` profile
/// (iso/Cargo.toml: release, optimised for size, the hot crates at full speed). The image node
/// serves S3 over iroh too (docs/AZDRIVE-INTEGRATION.md): AzDrive prefers it and falls back to
/// HTTPS. A `release_build` (its control URL compiled in) is azinit without `dev`; any other
/// image (the VM suites', a local one) is built with `dev`, which is what makes it a dev build:
/// the node decides by its cfg alone (azinit `s3d::BUILD`, ARCH27 RF7), never by a missing URL.
pub fn image_cargo_args(target: &str, release_build: bool) -> Vec<String> {
    let features = if release_build { "iroh" } else { "iroh,dev" };
    [
        "zigbuild",
        "--profile",
        "image",
        "-p",
        "azinit",
        "--features",
        features,
        "--target",
        target,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Where cargo puts the image binary of `target` (the profile's directory is named after it):
/// under `target_dir` (the run's `CARGO_TARGET_DIR`, relative to `iso` when it is relative), else
/// `iso/target`. A build into a shared target folder copied from `iso/target` and failed (ST-33).
pub fn image_binary(iso: &Path, target_dir: Option<&str>, target: &str) -> PathBuf {
    let root = match target_dir.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) if Path::new(d).is_absolute() => PathBuf::from(d),
        Some(d) => iso.join(d),
        None => iso.join("target"),
    };
    root.join(target).join("image").join("azinit")
}

/// The C flags of the image binary's C dependencies (aws-lc, SQLite, mimalloc, blake3): no unwind
/// tables, since no Rust panic unwinds through C ([`image_rustflags`] keeps the Rust code's). The
/// cc crate reads `CFLAGS_<target>` in both spellings, and the hyphenated one first, so both are
/// set to the same value.
pub fn image_c_env(target: &str) -> Vec<(String, String)> {
    let flags = "-fno-asynchronous-unwind-tables -fno-unwind-tables".to_string();
    vec![
        (format!("CFLAGS_{target}"), flags.clone()),
        (format!("CFLAGS_{}", target.replace('-', "_")), flags),
    ]
}

/// The RUSTFLAGS of an image binary for `triple`: `remap` (the reproducibility flags every build
/// gets) and the target's own flags, in one explicit set, because RUSTFLAGS replaces the cargo
/// config's `target.<triple>.rustflags`. A static PIE (`crt-static` with `relocation-model=pie`)
/// gives PID 1 and the network-facing s3d address-space randomisation. Its relative relocations
/// stay plain RELA (about 2 MB raw, notes/audits/iso-size-2026-10.md): the linker, the pinned zig's
/// `zig cc`, refuses `-z pack-relative-relocs`. The CPU is the architecture's baseline: a higher
/// level would not run on the arm64 dev VM, and a cloud server's CPU is not chosen by us. The Rust
/// code keeps its unwind tables (1.0-1.4 MB of `.eh_frame`): the binary unwinds, so a panic in
/// one s3d request ends that request only (ENTERPRISE27 M05); the C dependencies never unwind a
/// Rust panic and go without ([`image_c_env`]).
pub fn image_rustflags(triple: &str, remap: &str) -> String {
    let cpu = if triple.starts_with("aarch64") {
        "generic"
    } else {
        "x86-64"
    };
    format!("{remap} -C target-cpu={cpu} -C target-feature=+crt-static -C relocation-model=pie")
}

/// The variable with the version of an image: CI gives it to `azctl build`, and `azctl build` to the
/// compiler and to `image/build.sh`.
const IMAGE_VERSION: &str = "AZLIN_IMAGE_VERSION";

/// The version of the image for the compiler ([`azlin_proto::version`]) and for `image/build.sh`.
fn version_env(version: &str) -> (String, String) {
    (IMAGE_VERSION.into(), version.into())
}

/// Whether the program `elf` calls itself `version`, the one that the manifest of its image will name. A
/// node takes an update when the release it is asked to run is not the one it says it is: a program under
/// another name takes the same update again and again.
fn version_check(elf: &[u8], version: &str) -> Result<(), String> {
    match elf
        .windows(version.len().max(1))
        .any(|w| w == version.as_bytes())
    {
        true => Ok(()),
        false => Err(format!(
            "it does not call itself {version}, the version of its image"
        )),
    }
}

/// Whether `elf` (a built azinit) is a static position-independent executable: a 64-bit ELF of
/// type `ET_DYN` with no `PT_INTERP` (no dynamic loader). `azctl build` refuses the binary
/// otherwise, so a toolchain that quietly links a fixed-address or dynamic binary fails the build.
pub fn static_pie_check(elf: &[u8]) -> Result<(), String> {
    let u16_at = |at: usize| {
        elf.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| {
        elf.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u64_at = |at: usize| {
        elf.get(at..at + 8).map(|b| {
            let mut a = [0u8; 8];
            a.copy_from_slice(b);
            u64::from_le_bytes(a)
        })
    };
    if elf.get(..4) != Some(b"\x7fELF".as_slice())
        || elf.get(4) != Some(&2)
        || elf.get(5) != Some(&1)
    {
        return Err("not a 64-bit little-endian ELF".into());
    }
    match u16_at(16) {
        Some(3) => {}
        Some(2) => return Err("ET_EXEC: linked at a fixed address, no ASLR".into()),
        other => return Err(format!("ELF type {other:?}, not an executable")),
    }
    let (Some(phoff), Some(phentsize), Some(phnum)) = (u64_at(32), u16_at(54), u16_at(56)) else {
        return Err("a truncated ELF header".into());
    };
    for i in 0..usize::from(phnum) {
        let at = usize::try_from(phoff)
            .ok()
            .and_then(|o| o.checked_add(i * usize::from(phentsize)))
            .ok_or("a program header out of range")?;
        match u32_at(at) {
            Some(3) => return Err("PT_INTERP: dynamically linked".into()),
            Some(_) => {}
            None => return Err("a truncated program header table".into()),
        }
    }
    Ok(())
}

/// Whether a build may compile in `pubkeys` (`AZLIN_RELEASE_PUBKEY`, comma-separated) as the
/// release keys. A release build (one with a control URL) needs two distinct keys, the current one
/// and the next: the image trusts only what it was built with, so a rotation without a second key
/// already in the field means trusting the first one to sign its own replacement. The dev key
/// (`dev_public`, this machine's) is never among them: it is sealed with a passphrase only, and a
/// release build trusts nothing it signed.
pub fn release_keys_ok(
    pubkeys: Option<&str>,
    release_build: bool,
    dev_public: Option<&str>,
) -> Result<(), String> {
    if !release_build {
        return Ok(());
    }
    // a key is 3,500 characters: a message names its beginning
    let head = |k: &str| k.chars().take(24).collect::<String>();
    let mut keys: Vec<&str> = Vec::new();
    for k in pubkeys.unwrap_or("").split(',').map(str::trim) {
        if k.is_empty() {
            continue;
        }
        let (purpose, _) = azlin_proto::relkey::parse_public(k)
            .map_err(|e| format!("AZLIN_RELEASE_PUBKEY: {}...: {e}", head(k)))?;
        if purpose != azlin_proto::relkey::Purpose::Release || dev_public == Some(k) {
            return Err(format!(
                "AZLIN_RELEASE_PUBKEY names a test key ({}): a release build never trusts one",
                azlin_proto::release::key_id(k)
            ));
        }
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    if keys.len() != 2 {
        return Err(format!(
            "AZLIN_RELEASE_PUBKEY names {} distinct release key(s); a release build carries the \
             current and the next one (`azctl release key new --offline-export <file>` on the offline \
             machine makes the next; only its public half goes into the variable)",
            keys.len()
        ));
    }
    Ok(())
}

/// Whether a build may go without an approver list (`AZLIN_APPROVERS_ANCHOR`, `<number>:<SHA-256>:<SHA-256 of list 1>`):
/// a release build may not. List 1 is signed by the two release keys of its time, so an image after a
/// rotation that does not carry a list accepts none, and then no further image, for good. One for each
/// control database, comma-separated. Whether it is the newest is asked where the database is at hand:
/// `image sign` and `image activate` ([`super::image::servers_follow`]).
pub fn approvers_anchor_ok(anchor: Option<&str>, release_build: bool) -> Result<(), String> {
    if !release_build {
        return Ok(());
    }
    let text = anchor.map(str::trim).filter(|t| !t.is_empty()).ok_or(
        "AZLIN_APPROVERS_ANCHOR is empty: a release build carries the newest approver list, \
         `<number>:<SHA-256>:<SHA-256 of list 1>` (`azctl approvers --json`: anchor)",
    )?;
    text.split(',').try_for_each(|t| {
        azlin_proto::approval::Anchor::parse(t)
            .map(|_| ())
            .map_err(|e| format!("AZLIN_APPROVERS_ANCHOR: {e}"))
    })
}

/// The machine (`x86_64`, `aarch64`) of the `azinit` an image line embeds, so that
/// `--image-binaries --kernels --image generic-arm64-v80` builds the binary its kernel needs.
fn image_line_machine(image_slug: &str) -> Option<&'static str> {
    azlin_proto::profile::parse_image_slug(image_slug)
        .ok()
        .map(|(arch, _)| arch.machine())
}

fn host_suffix() -> &'static str {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => "x86_64-linux",
        ("aarch64", "linux") => "aarch64-linux",
        ("aarch64", "macos") => "aarch64-darwin",
        ("x86_64", "macos") => "x86_64-darwin",
        _ => "unknown",
    }
}

/// The pinned Zig of this build host, extracted next to its tarball (`build fetch` downloads it), or
/// else `zig` from the PATH.
fn ensure_zig(cache: &Path) -> anyhow::Result<PathBuf> {
    let host = host_suffix();
    let pin = INPUTS
        .iter()
        .find(|i| i.name == "zig" && i.host == Some(host));
    if let Some(pin) = pin {
        let dir = cache.join(format!("zig-{}-{host}", pin.version));
        if super::look::present(&dir.join("zig"))? {
            return Ok(dir);
        }
        let tar = cache.join(pin.file);
        if super::look::present(&tar)? {
            std::fs::create_dir_all(&dir)?;
            let st = crate::ctx::command("tar")
                .arg("-xf")
                .arg(&tar)
                .arg("-C")
                .arg(&dir)
                .arg("--strip-components=1")
                .status()?;
            anyhow::ensure!(st.success(), "extracting zig failed");
            return Ok(dir);
        }
    }
    if which("zig") {
        return Ok(PathBuf::from("."));
    }
    anyhow::bail!("zig 0.17.0 for {host} not found: run `azctl build fetch --only zig`")
}

fn run(cmd: &mut Command, cwd: &Path, env: &[(String, String)]) -> anyhow::Result<()> {
    cmd.current_dir(cwd);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let st = cmd.status()?;
    anyhow::ensure!(st.success(), "command failed: {cmd:?}");
    Ok(())
}

/// The build container's platform: the Dockerfile cross-compiles from x86_64 (`gcc-aarch64-linux-gnu`,
/// `nasm` for Limine), so on Apple silicon it runs emulated (colima `--vz-rosetta`, Docker Desktop with
/// Rosetta, or QEMU user mode) and builds the same bytes as an x86_64 host.
const BUILD_PLATFORM: &str = "linux/amd64";

/// The container runtime's volume for `image/build.sh`'s work tree (`docker volume rm` to start over).
const WORK_VOLUME: &str = "azlin-build-work";

/// `image/build.sh` natively on Linux; inside the pinned Debian container elsewhere (D59).
fn run_image_build(
    iso: &Path,
    cache: &Path,
    args: &[String],
    env: &[(String, String)],
) -> anyhow::Result<()> {
    let script = iso.join("image").join("build.sh");
    if cfg!(target_os = "linux") && crate::ctx::var("AZLIN_BUILD_IN_CONTAINER").is_err() {
        let mut cmd = crate::ctx::command("bash");
        cmd.arg(&script).args(args).env("AZLIN_BUILD_CACHE", cache);
        return run(&mut cmd, iso, env);
    }
    let rt = container_runtime().ok_or_else(|| anyhow::anyhow!("kernels and images need a Linux container runtime on this OS (Docker, colima or OrbStack)"))?;
    let image = "azlin-build:local";
    let mut b = crate::ctx::command(&rt);
    b.args(["build", "--platform", BUILD_PLATFORM, "-t", image, "-f"])
        .arg(iso.join("image").join("Dockerfile"))
        .arg(iso.join("image"));
    run(&mut b, iso, &[])?;
    let mut cmd = crate::ctx::command(&rt);
    cmd.args(["run", "--rm", "--platform", BUILD_PLATFORM, "-v"])
        .arg(format!("{}:/work/iso", iso.display()))
        .arg("-v")
        .arg(format!("{}:/root/.cache/azlin/build", cache.display()))
        .arg("-e")
        .arg("AZLIN_BUILD_IN_CONTAINER=1")
        // the kernel tree has names that differ only in case (xt_CONNMARK.h, xt_connmark.h) and
        // relative symlinks (arch/arm64/tools/syscall_64.tbl): a bind mount from macOS (case-insensitive
        // APFS, virtiofs) breaks both, so sources are extracted and built on the runtime's own disk, in a
        // volume kept between runs
        .arg("-v")
        .arg(format!("{WORK_VOLUME}:/root/azlin-build-work"))
        .arg("-e")
        .arg("AZLIN_BUILD_WORK=/root/azlin-build-work");
    for (k, v) in env {
        cmd.arg("-e").arg(format!("{k}={v}"));
    }
    cmd.arg(image)
        .arg("bash")
        .arg("/work/iso/image/build.sh")
        .args(args);
    run(&mut cmd, iso, &[])
}

/// The inputs of an image line's kernel build, written next to its outputs before `image/build.sh`
/// runs: the merged kernel fragment of every profile of its arch (drafts included: their drivers
/// are built and tested) and the firmware the profiles build in.
pub fn write_image_inputs(out: &Path, image_slug: &str) -> anyhow::Result<()> {
    let (arch, _) =
        azlin_proto::profile::parse_image_slug(image_slug).map_err(|e| anyhow::anyhow!(e))?;
    let profiles = super::profiles::of_arch(arch)?;
    let slugs: Vec<&str> = profiles.iter().map(|p| p.slug.as_str()).collect();
    let fragment = super::profiles::merged_fragment(arch, &slugs)?;
    let mut firmware: Vec<String> = profiles.iter().flat_map(|p| p.all_firmware()).collect();
    firmware.sort();
    firmware.dedup();
    let dir = out.join("images").join(image_slug);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("fragment.config"), fragment)?;
    std::fs::write(
        dir.join("firmware.list"),
        firmware
            .iter()
            .map(|f| format!("{f}\n"))
            .collect::<String>(),
    )?;
    Ok(())
}

/// The pinned inputs a manifest names: every source by version and SHA-256, the toolchain by
/// version. The same table builds in CI and on the owner's machine, so both write the same.
pub fn manifest_inputs() -> std::collections::BTreeMap<String, String> {
    let mut m = std::collections::BTreeMap::new();
    for i in INPUTS.iter().filter(|i| i.host.is_none()) {
        m.insert(i.name.to_string(), format!("{} {}", i.version, i.sha256));
    }
    if let Some(zig) = INPUTS.iter().find(|i| i.name == "zig") {
        m.insert("zig".into(), zig.version.to_string());
    }
    m.insert("rust".into(), RUST_VERSION.into());
    m.insert("cargo-zigbuild".into(), ZIGBUILD_VERSION.into());
    m.insert("debian".into(), DEBIAN_IMAGE.into());
    m
}

/// The version an image built at `iso`'s commit carries: `AZLIN_IMAGE_VERSION` (CI passes the
/// tag), else the tag on the commit, else a dev label `v-dev-<commit>` that no release build
/// takes.
///
/// # Errors
/// None of the three is there: no variable, no tag, and the commit cannot be read. Such an image would
/// have no name of its own, and a node could not tell it from the next one.
pub fn image_version(iso: &Path) -> anyhow::Result<String> {
    if let Ok(v) = crate::ctx::var(IMAGE_VERSION) {
        if !v.is_empty() {
            return Ok(v);
        }
    }
    // no tag on HEAD is the common case (a dev build), not a failure; git missing is said by the
    // commit's lookup below
    let tag = super::git::run(
        Some(iso),
        &["describe", "--tags", "--exact-match", "HEAD"],
        "find the release tag of the build",
    )
    .ok()
    .filter(|t| azlin_proto::release::version_key(t).is_some());
    if let Some(tag) = tag {
        return Ok(tag);
    }
    let c = head_commit(iso)
        .map_err(|e| anyhow::anyhow!("the image has no version: {IMAGE_VERSION} is not set, and the commit of the source is not known: {e:#}"))?;
    Ok(format!("v-dev-{}", c.get(..12).unwrap_or(&c)))
}

/// What [`assemble_manifest`] builds a manifest from.
pub struct ManifestParts<'a> {
    pub image_slug: &'a str,
    pub version: &'a str,
    pub commit: &'a str,
    pub source_date_epoch: i64,
    /// A release build (one with a control URL): the release channel.
    pub release_build: bool,
    /// `iso/releases/<version>/release.toml`, when the tag has one.
    pub release_file: Option<&'a str>,
    /// The kernel's `.config` as built.
    pub kernel_config: &'a str,
    /// `firmware.sums`: `<sha256>  <path>` per built-in file.
    pub firmware_sums: &'a str,
    pub artifacts: Vec<azlin_proto::image::Artifact>,
}

/// The manifest of an image from its build's outputs: the drivers its `.config` builds in, the
/// firmware, the confirmed profiles of its arch it covers (a draft's drivers are built in, but
/// it is not covered), and the release decisions of the release file. A release build needs an
/// ordered version and its release file.
pub fn assemble_manifest(
    p: ManifestParts<'_>,
) -> anyhow::Result<azlin_proto::image::ImageManifest> {
    use azlin_proto::image::{Channel, CoveredProfile, ImageManifest, ReleaseFile, FORMAT};
    let (arch, cpu) =
        azlin_proto::profile::parse_image_slug(p.image_slug).map_err(|e| anyhow::anyhow!(e))?;
    let release = match (p.release_build, p.release_file) {
        (_, Some(text)) => {
            Some(ReleaseFile::parse(text, p.version).map_err(|e| anyhow::anyhow!(e))?)
        }
        (true, None) => anyhow::bail!(
            "a release image needs iso/releases/{}/release.toml (floor, min_from, approvers_min), \
             committed with the tag",
            p.version
        ),
        (false, None) => None,
    };
    let profiles: Vec<CoveredProfile> = super::profiles::of_arch(arch)?
        .into_iter()
        .filter(|pr| !pr.draft)
        .map(|pr| CoveredProfile {
            devices_sha256: pr.devices_sha256(),
            slug: pr.slug,
        })
        .collect();
    let mut firmware: Vec<String> = p
        .firmware_sums
        .lines()
        .filter_map(|l| {
            let (sha, path) = l.split_once("  ")?;
            Some(format!("{} {sha}", path.trim()))
        })
        .collect();
    firmware.sort();
    let m = ImageManifest {
        format: FORMAT.into(),
        image_slug: p.image_slug.into(),
        version: p.version.into(),
        arch: arch.as_str().into(),
        cpu_baseline: cpu.as_str().into(),
        commit: p.commit.into(),
        source_date_epoch: p.source_date_epoch,
        inputs: manifest_inputs(),
        channel: if p.release_build {
            Channel::Release
        } else {
            Channel::Dev
        },
        approvers_min: release.as_ref().map(|r| r.approvers_min).unwrap_or(0),
        // the two values the binaries of this build were compiled with
        trust: p.release_build.then(|| {
            azlin_proto::image::Trust::compiled(
                crate::ctx::var("AZLIN_RELEASE_PUBKEY").ok().as_deref(),
                crate::ctx::var("AZLIN_APPROVERS_ANCHOR").ok().as_deref(),
            )
        }),
        floor: release.as_ref().map(|r| r.floor.clone()),
        min_from: release.as_ref().map(|r| r.min_from.clone()),
        drivers: super::profiles::drivers()?.built_in(p.kernel_config),
        firmware,
        profiles,
        artifacts: p.artifacts,
    };
    // the bytes are what is signed: they must read back as they are
    ImageManifest::parse(&m.to_bytes()).map_err(|e| anyhow::anyhow!(e))?;
    Ok(m)
}

/// What a run of `image/build.sh` made of an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Built {
    /// `--kernels`: the kernel, which is all that a virtual machine of the drills needs. An ISO and a disk
    /// image in the folder are of an earlier run and carry another kernel.
    Kernel,
    /// The kernel, the ISO and the disk image, for each processor.
    KernelAndMedia,
}

impl Built {
    /// The names and files of the image that this run made.
    fn files(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Built::Kernel => &super::image::FILES[..1],
            Built::KernelAndMedia => &super::image::FILES,
        }
    }
}

/// `out/images/<image>/manifest.json` and `SHA256SUMS` from what `image/build.sh` wrote there.
///
/// # Errors
/// One of the files that were `built` cannot be read. A manifest without its ISO would be signed, and
/// that the image cannot be put on a server would come out there.
pub fn write_image_manifest(
    out: &Path,
    iso: &Path,
    image_slug: &str,
    built: Built,
    sde: i64,
    release_build: bool,
) -> anyhow::Result<azlin_proto::image::ImageManifest> {
    let dir = out.join("images").join(image_slug);
    let version = image_version(iso)?;
    let release_file =
        std::fs::read_to_string(iso.join("releases").join(&version).join("release.toml")).ok();
    let artifacts = artifacts_of(&dir, built)?;
    let m = assemble_manifest(ManifestParts {
        image_slug,
        version: &version,
        commit: &head_commit(iso)?,
        source_date_epoch: sde,
        release_build,
        release_file: release_file.as_deref(),
        kernel_config: &std::fs::read_to_string(dir.join("kernel.config")).unwrap_or_default(),
        firmware_sums: &std::fs::read_to_string(dir.join("firmware.sums")).unwrap_or_default(),
        artifacts,
    })?;
    let bytes = m.to_bytes();
    std::fs::write(dir.join("manifest.json"), &bytes)?;
    let mut sums = Vec::new();
    let files = built.files().iter().map(|(_, file)| *file);
    for file in files.chain(["manifest.json"]) {
        sums.push(azlin_proto::release::SumEntry {
            sha256: sha256_file(&dir.join(file))?,
            file: file.to_string(),
        });
    }
    std::fs::write(
        dir.join("SHA256SUMS"),
        azlin_proto::release::format_sums(&sums),
    )?;
    Ok(m)
}

/// The files in `dir` that were `built`, as the manifest lists them.
fn artifacts_of(dir: &Path, built: Built) -> anyhow::Result<Vec<azlin_proto::image::Artifact>> {
    built
        .files()
        .iter()
        .map(|(name, file)| {
            let path = dir.join(file);
            let bytes = std::fs::read(&path)
                .map_err(|e| anyhow::anyhow!("the image has no {name}: {}: {e}", path.display()))?;
            Ok(azlin_proto::image::Artifact::of(name, &bytes))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        image_binary, image_build, image_c_env, image_cargo_args, image_line_machine, image_lines,
        image_rustflags, manifest_inputs, release_keys_ok, static_pie_check, DEBIAN_IMAGE, INPUTS,
        RUST_VERSION,
    };
    use azlin_proto::relkey::{fixture, Purpose};

    /// The kernel options s3d cannot run without. Under `CONFIG_EXPERT` allnoconfig turns off
    /// everything with a prompt, so each must be named in the common fragment.
    #[test]
    fn the_kernel_fragment_keeps_what_s3d_needs() {
        let common = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel/common.config"),
        )
        .expect("kernel/common.config");
        for option in [
            // SQLite's locks on raft.db and meta.db
            "CONFIG_FILE_LOCKING=y",
            // tokio
            "CONFIG_EPOLL=y",
            "CONFIG_EVENTFD=y",
            "CONFIG_FUTEX=y",
            // the data disks
            "CONFIG_XFS_FS=y",
        ] {
            assert!(
                common.lines().any(|l| l.trim() == option),
                "kernel/common.config lacks {option}"
            );
        }
    }

    #[test]
    fn every_build_host_has_its_own_zig() {
        for host in [
            "x86_64-linux",
            "aarch64-linux",
            "aarch64-darwin",
            "x86_64-darwin",
        ] {
            assert!(
                INPUTS
                    .iter()
                    .any(|i| i.name == "zig" && i.host == Some(host)),
                "no zig pinned for {host}"
            );
        }
    }

    /// The image scripts check their inputs against their own copy of the pins (they run in the
    /// build container without azctl): each copy must be the table's.
    #[test]
    fn the_image_scripts_pin_what_the_table_pins() {
        let image = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image");
        for (script, names) in [
            ("build.sh", &["kernel", "limine", "intel-ucode"][..]),
            ("mkxfs.sh", &["xfsprogs", "urcu", "inih", "util-linux"][..]),
        ] {
            let text = std::fs::read_to_string(image.join(script)).expect(script);
            for name in names {
                let pin = INPUTS
                    .iter()
                    .find(|i| i.name == *name)
                    .expect("pinned input");
                for (what, value) in [("version", pin.version), ("SHA-256", pin.sha256)] {
                    assert!(
                        text.lines()
                            .any(|l| l.split_once('=').is_some_and(|(_, v)| v.trim() == value)),
                        "image/{script} does not pin {name}'s {what} {value}"
                    );
                }
            }
        }
    }

    /// The build container and the toolchain file carry their own copy of two pins: a bump of
    /// the table alone would build with the old image or the old compiler.
    #[test]
    fn the_build_image_and_the_toolchain_file_pin_what_the_table_pins() {
        let iso = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dockerfile = std::fs::read_to_string(iso.join("image/Dockerfile")).expect("Dockerfile");
        let from = dockerfile
            .lines()
            .find_map(|l| l.strip_prefix("FROM "))
            .expect("a FROM line");
        assert!(
            from.starts_with(&format!("{DEBIAN_IMAGE}@sha256:")),
            "image/Dockerfile builds FROM {from}, the table pins {DEBIAN_IMAGE} (with its digest)"
        );
        let toolchain =
            std::fs::read_to_string(iso.join("rust-toolchain.toml")).expect("toolchain");
        assert!(
            toolchain
                .lines()
                .any(|l| l.trim() == format!("channel = \"{RUST_VERSION}\"")),
            "rust-toolchain.toml does not pin Rust {RUST_VERSION}"
        );
    }

    #[test]
    fn a_release_build_compiles_in_two_distinct_release_keys() {
        let key = |n: u8| fixture(Purpose::Release, n).1;
        let (current, next) = (key(1), key(2));
        let two = format!("{current},{next}");
        assert_eq!(release_keys_ok(Some(&two), true, None), Ok(()));
        assert!(
            release_keys_ok(Some(&current), true, None).is_err(),
            "one key"
        );
        assert!(
            release_keys_ok(Some(&format!("{current}, {current}")), true, None).is_err(),
            "the same key twice"
        );
        assert!(release_keys_ok(Some(&format!("{current},not-a-key")), true, None).is_err());
        // a bare Ed25519 key, what a release key was before suite 3
        let bare = azlin_proto::b64(&[5; 32]);
        assert!(release_keys_ok(Some(&format!("{two},{bare}")), true, None).is_err());
        let (_, test) = fixture(Purpose::Test, 1);
        let why = release_keys_ok(Some(&format!("{two},{test}")), true, None).unwrap_err();
        assert!(why.contains("test key"), "{why}");
        // three keys: a rotation carries two, the current and the next
        assert!(release_keys_ok(Some(&format!("{two},{}", key(3))), true, None).is_err());
        assert!(release_keys_ok(None, true, None).is_err(), "none at all");
        // a dev build (no control URL) trusts what node.toml names
        assert_eq!(release_keys_ok(None, false, None), Ok(()));
    }

    #[test]
    fn a_release_build_names_an_approver_list() {
        let good = format!("3:{}:{}", "ab".repeat(32), "cd".repeat(32));
        assert_eq!(super::approvers_anchor_ok(Some(&good), true), Ok(()));
        assert_eq!(
            super::approvers_anchor_ok(Some(&format!("{good},{good}")), true),
            Ok(())
        );
        assert!(super::approvers_anchor_ok(Some(&format!("{good},x")), true).is_err());
        for bad in [
            None,
            Some(""),
            Some(" "),
            Some("3"),
            Some("0:ab"),
            Some("3:zz"),
        ] {
            assert!(super::approvers_anchor_ok(bad, true).is_err(), "{bad:?}");
            assert_eq!(
                super::approvers_anchor_ok(bad, false),
                Ok(()),
                "a dev build"
            );
        }
    }

    #[test]
    fn a_release_build_refuses_the_dev_key_among_its_release_keys() {
        let key = |n: u8| fixture(Purpose::Release, n).1;
        let (current, dev) = (key(1), fixture(Purpose::Test, 3).1);
        let why = release_keys_ok(Some(&format!("{current},{dev}")), true, Some(&dev)).unwrap_err();
        assert!(why.contains("test key"), "{why}");
        assert_eq!(
            release_keys_ok(Some(&format!("{current},{}", key(2))), true, Some(&dev)),
            Ok(())
        );
    }

    /// `azctl build` sets RUSTFLAGS, which replaces any `target.<triple>.rustflags`: the cargo
    /// config must not claim flags the image binaries are not built with (a `target-cpu` the
    /// arm64 dev VM cannot run, `relocation-model=static` taking ASLR from PID 1).
    #[test]
    fn the_cargo_config_claims_no_image_flags_the_build_overrides() {
        let iso = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let config = std::fs::read_to_string(iso.join(".cargo/config.toml")).expect("config");
        for dead in ["target-cpu", "relocation-model", "rustflags"] {
            assert!(
                !config
                    .lines()
                    .filter(|l| !l.trim_start().starts_with('#'))
                    .any(|l| l.contains(dead)),
                ".cargo/config.toml sets {dead}, which azctl build's RUSTFLAGS replaces"
            );
        }
    }

    /// PID 1 and the network-facing s3d get ASLR only as a position-independent executable; the
    /// flags are one explicit set per target, since RUSTFLAGS replaces the cargo config's.
    #[test]
    fn the_image_binaries_are_built_static_pie_for_their_baseline() {
        for (triple, cpu) in [
            ("x86_64-unknown-linux-musl", "x86-64"),
            ("aarch64-unknown-linux-musl", "generic"),
        ] {
            let f = image_rustflags(triple, "--remap-path-prefix=/a=/src");
            assert!(f.starts_with("--remap-path-prefix=/a=/src"), "{f}");
            for want in [
                "-C target-feature=+crt-static",
                "-C relocation-model=pie",
                &format!("-C target-cpu={cpu}"),
            ] {
                assert!(f.contains(want), "{triple}: {f} lacks {want}");
            }
            assert!(!f.contains("relocation-model=static"), "{f}");
            // the linker is the pinned zig's `zig cc` (through cargo-zigbuild), which refuses
            // `-z pack-relative-relocs` ("unsupported linker extension flag") and
            // `--pack-dyn-relocs`: a flag it refuses fails every image build
            for refused in ["pack-relative-relocs", "pack-dyn-relocs"] {
                assert!(
                    !f.contains(refused),
                    "{triple}: zig cc refuses {refused}: {f}"
                );
            }
        }
    }

    /// A 64-bit little-endian ELF header with `e_type` and the given program header types.
    fn elf(e_type: u16, phdrs: &[u32]) -> Vec<u8> {
        let mut b = vec![0u8; 64 + 56 * phdrs.len()];
        b[..4].copy_from_slice(b"\x7fELF");
        b[4] = 2; // 64-bit
        b[5] = 1; // little-endian
        b[16..18].copy_from_slice(&e_type.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        b[56..58].copy_from_slice(&(phdrs.len() as u16).to_le_bytes());
        for (i, t) in phdrs.iter().enumerate() {
            let at = 64 + 56 * i;
            b[at..at + 4].copy_from_slice(&t.to_le_bytes());
        }
        b
    }

    /// The build checks what it built, so a toolchain that quietly links a fixed-address binary
    /// fails the build instead of shipping one.
    #[test]
    fn a_built_azinit_that_is_not_a_static_pie_fails_the_build() {
        const PT_LOAD: u32 = 1;
        const PT_INTERP: u32 = 3;
        const PT_DYNAMIC: u32 = 2;
        assert_eq!(static_pie_check(&elf(3, &[PT_LOAD, PT_DYNAMIC])), Ok(()));
        assert!(
            static_pie_check(&elf(2, &[PT_LOAD])).is_err(),
            "ET_EXEC: a fixed address"
        );
        assert!(
            static_pie_check(&elf(3, &[PT_INTERP, PT_LOAD])).is_err(),
            "an interpreter: dynamically linked"
        );
        assert!(static_pie_check(b"#!/bin/sh\n").is_err(), "not an ELF");
    }

    #[test]
    fn an_image_line_names_the_azinit_its_kernel_embeds() {
        assert_eq!(image_line_machine("generic-arm64-v80"), Some("aarch64"));
        assert_eq!(image_line_machine("generic-x86-v1"), Some("x86_64"));
        assert_eq!(image_line_machine("cloud-x86"), None);
        assert_eq!(
            image_lines(&[]).unwrap(),
            ["generic-arm64-v80", "generic-x86-v1"]
        );
        assert!(
            image_lines(&["cloud-x86".into()]).is_err(),
            "a retired target is no image line"
        );
    }

    /// The microcode is an input like the kernel: pinned by version and SHA-256 in the table and in
    /// build.sh's own copy, fetched and checked by `build fetch`, named in every manifest, and
    /// compared with Intel's newest release by `check-inputs`.
    #[test]
    fn the_microcode_pin_is_checked_like_the_kernel() {
        let ucode = INPUTS
            .iter()
            .find(|i| i.name == "intel-ucode")
            .expect("pinned");
        assert_eq!(ucode.version, "20260925");
        assert!(ucode
            .url
            .ends_with(&format!("microcode-{}.tar.gz", ucode.version)));
        assert_eq!(ucode.sha256.len(), 64);
        assert!(ucode.host.is_none(), "every build host fetches it");
        let inputs = manifest_inputs();
        assert_eq!(
            inputs.get("intel-ucode").map(String::as_str),
            Some(format!("20260925 {}", ucode.sha256).as_str())
        );
        assert!(inputs.get("kernel").unwrap().starts_with("7.2.12 "));
        assert!(
            !inputs.contains_key("sqld"),
            "a host tool is no image input"
        );
        let checked = include_str!("inputs.rs");
        assert!(
            checked.contains("\"intel/Intel-Linux-Processor-Microcode-Data-Files\""),
            "check-inputs compares the pin with Intel's newest release"
        );
    }

    /// The build writes, for each profile that names firmware, its files into the kernel
    /// (CONFIG_EXTRA_FIRMWARE from the pinned release), and the manifest lists them by hash.
    #[test]
    fn the_build_embeds_the_microcode_each_profile_names() {
        let dir = tempfile::tempdir().unwrap();
        super::write_image_inputs(dir.path(), "generic-x86-v1").unwrap();
        let list = std::fs::read_to_string(dir.path().join("images/generic-x86-v1/firmware.list"))
            .unwrap();
        assert_eq!(list, "intel-ucode/06-55-04\n");
        let frag =
            std::fs::read_to_string(dir.path().join("images/generic-x86-v1/fragment.config"))
                .unwrap();
        assert!(frag.lines().any(|l| l == "CONFIG_FW_LOADER=y"));
        super::write_image_inputs(dir.path(), "generic-arm64-v80").unwrap();
        let arm =
            std::fs::read_to_string(dir.path().join("images/generic-arm64-v80/firmware.list"))
                .unwrap();
        assert!(arm.is_empty(), "no arm64 profile names firmware");
        let script = include_str!("../../../../image/build.sh");
        assert!(
            script.contains("CONFIG_EXTRA_FIRMWARE=")
                && script.contains("CONFIG_EXTRA_FIRMWARE_DIR=")
        );
        let m = super::assemble_manifest(parts(
            "v-dev-0",
            false,
            None,
            "CONFIG_FW_LOADER=y\n",
            "b75a  intel-ucode/06-55-04\n",
        ))
        .unwrap();
        assert_eq!(m.firmware, ["intel-ucode/06-55-04 b75a"]);
    }

    fn parts<'a>(
        version: &'a str,
        release_build: bool,
        release_file: Option<&'a str>,
        config: &'a str,
        firmware: &'a str,
    ) -> super::ManifestParts<'a> {
        super::ManifestParts {
            image_slug: "generic-x86-v1",
            version,
            commit: "c0ffee",
            source_date_epoch: 1_792_237_172,
            release_build,
            release_file,
            kernel_config: config,
            firmware_sums: firmware,
            artifacts: vec![azlin_proto::image::Artifact::of("kernel", b"the kernel")],
        }
    }

    /// CI and the owner's machine assemble the same manifest from the same outputs: no build time,
    /// the release decisions from the release file, drafts built but not covered.
    #[test]
    fn ci_and_local_builds_write_the_same_manifest() {
        let config = "CONFIG_VIRTIO_PCI=y\nCONFIG_NET_VENDOR_BROADCOM=y\nCONFIG_TIGON3=y\n";
        let release = "floor = \"v1.1.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\n";
        let a = super::assemble_manifest(parts("v1.2.0", true, Some(release), config, "")).unwrap();
        let b = super::assemble_manifest(parts("v1.2.0", true, Some(release), config, "")).unwrap();
        assert_eq!(a.to_bytes(), b.to_bytes());
        assert_eq!(a.channel, azlin_proto::image::Channel::Release);
        assert_eq!(
            (a.floor.as_deref(), a.min_from.as_deref(), a.approvers_min),
            (Some("v1.1.0"), Some("v1.0.0"), 1)
        );
        assert_eq!(a.drivers, ["tg3", "virtio-pci"]);
        let covered: Vec<&str> = a.profiles.iter().map(|p| p.slug.as_str()).collect();
        assert_eq!(
            covered,
            ["qemu-x86-v1-virtio"],
            "the drafts are built, not covered"
        );
        assert!(
            super::assemble_manifest(parts("v1.2.0", true, None, config, "")).is_err(),
            "a release needs its release file"
        );
        let dev = super::assemble_manifest(parts("v-dev-c0ffee", false, None, config, "")).unwrap();
        assert_eq!(
            (dev.channel, dev.floor.clone(), dev.approvers_min),
            (azlin_proto::image::Channel::Dev, None, 0)
        );
    }

    /// The image of `v1.2.0` holds a program that says `v1.2.0`. One that was built without the version says
    /// `dev`, and is refused before it gets into a kernel.
    #[test]
    fn a_program_with_another_version_than_its_image_is_refused() {
        let program = |says: &str| [b"\x7fELF..", says.as_bytes(), b"..rodata"].concat();
        assert_eq!(super::version_check(&program("v1.2.0"), "v1.2.0"), Ok(()));
        for other in ["dev", "v1.1.9", ""] {
            assert!(
                super::version_check(&program(other), "v1.2.0").is_err(),
                "{other}"
            );
        }
    }

    /// An image of either processor is a kernel, an ISO and a disk image. One of them missing stops the
    /// build: `image/build.sh` left the media of ARM64 out for a long time, and the manifest listed the
    /// kernel alone without a word. A run for the kernel alone lists no ISO of an earlier run beside it.
    #[test]
    fn an_image_without_one_of_its_files_gets_no_manifest() {
        use super::Built;
        let dir = tempfile::tempdir().unwrap();
        for file in ["kernel", "disk.img.zst"] {
            std::fs::write(dir.path().join(file), file).unwrap();
        }
        let why = super::artifacts_of(dir.path(), Built::KernelAndMedia).unwrap_err();
        assert!(why.to_string().contains("the image has no iso"), "{why}");
        std::fs::write(dir.path().join("iso"), "iso").unwrap();
        let names = |built| -> Vec<String> {
            let all = super::artifacts_of(dir.path(), built).unwrap();
            all.into_iter().map(|a| a.name).collect()
        };
        assert_eq!(names(Built::KernelAndMedia), azlin_proto::image::ARTIFACTS);
        assert_eq!(names(Built::Kernel), ["kernel"]);
    }

    /// The second copy of the kernel in slot B costs almost nothing with a 128 MiB window: the disk
    /// image is compressed with `zstd --long=27`, the largest window a stock `zstd -d` takes.
    #[test]
    fn the_disk_images_second_slot_costs_almost_nothing() {
        let mkdisk = include_str!("../../../../image/mkdisk.sh");
        let zstd = mkdisk
            .lines()
            .find(|l| l.trim_start().starts_with("zstd "))
            .expect("a zstd line");
        assert!(zstd.contains("--long=27"), "{zstd}");
        assert!(
            mkdisk.contains("slot-b/kernel"),
            "both slots carry the kernel"
        );
    }

    fn iso_file(rel: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(rel);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// The crates whose loops set the node's throughput: hashing, erasure coding, the TLS and
    /// AEAD provider, the allocator, SQLite, the HTTP server stack and s3d itself.
    const HOT: [&str; 14] = [
        "azinit",
        "blake3",
        "sha2",
        "md-5",
        "crc-fast",
        "reed-solomon-simd",
        "aws-lc-sys",
        "aws-lc-rs",
        "rustls",
        "libmimalloc-sys",
        "libsqlite3-sys",
        "hyper",
        "h2",
        "tokio",
    ];

    /// ARCH27 RF7 (BuildKind): the node decides dev or release by its cfg alone, so the image
    /// build says which: a release image (its control URL compiled in) never has `dev`, every
    /// other image has it. Before, both were built alike and the node guessed from the missing URL.
    #[test]
    fn k10_an_image_without_a_control_url_is_a_dev_build_and_a_release_image_never() {
        for t in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
            let features = |release: bool| {
                let args = image_cargo_args(t, release);
                let at = args
                    .iter()
                    .position(|a| a == "--features")
                    .expect("features");
                args.get(at + 1).cloned().unwrap_or_default()
            };
            assert_eq!(features(true), "iroh");
            assert_eq!(features(false), "iroh,dev");
        }
    }

    /// K10 (TESTREVIEW27): the image build reads its kind from AZLIN_CONTROL_URL as the build
    /// runs it: a URL set builds azinit without dev and compiles the URL in; none (or an empty
    /// one) builds the dev image.
    #[test]
    fn k10_the_image_build_reads_the_control_url_for_its_kind() {
        let features = |args: &[String]| {
            let at = args
                .iter()
                .position(|a| a == "--features")
                .expect("features");
            args.get(at + 1).cloned().unwrap_or_default()
        };
        let t = "x86_64-unknown-linux-musl";
        for (url, release) in [("https://control.example", true), ("", false), (" ", false)] {
            let io =
                crate::Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_CONTROL_URL", url);
            let (_run, _entered) = crate::ctx::begin(io);
            let (args, compiled) = image_build(t);
            assert_eq!(
                features(&args),
                if release { "iroh" } else { "iroh,dev" },
                "{url:?}"
            );
            assert_eq!(compiled.is_some(), release, "{url:?}");
        }
        let (_run, _entered) = crate::ctx::begin(crate::Io::new(std::io::sink(), std::io::sink()));
        if crate::ctx::var("AZLIN_CONTROL_URL").is_err() {
            assert_eq!(
                features(&image_build(t).0),
                "iroh,dev",
                "unset: a dev image"
            );
        }
    }

    /// The image binary is built for size (`opt-level = "s"`): the boot file every upgrade
    /// transfers shrinks, while the hot crates stay at full speed through per-package overrides.
    /// azctl and the host tools keep the plain release profile.
    #[test]
    fn the_image_binaries_build_for_size_with_the_hot_crates_at_full_speed() {
        let manifest: toml::Value = toml::from_str(&iso_file("Cargo.toml")).unwrap();
        let image = &manifest["profile"]["image"];
        assert_eq!(image["inherits"].as_str(), Some("release"));
        assert_eq!(image["opt-level"].as_str(), Some("s"));
        for c in HOT {
            assert_eq!(
                image["package"][c]["opt-level"].as_integer(),
                Some(3),
                "{c} is not kept at opt-level 3"
            );
        }
        assert_eq!(
            manifest["profile"]["release"]["opt-level"].as_integer(),
            Some(3)
        );
        for t in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
            let args = image_cargo_args(t, true);
            assert!(
                args.windows(2).any(|w| w == ["--profile", "image"]),
                "{args:?}"
            );
            assert!(!args.iter().any(|a| a == "--release"), "{args:?}");
            assert!(
                args.windows(2).any(|w| w == ["--features", "iroh"]),
                "{args:?}"
            );
            let bin = image_binary(std::path::Path::new("/iso"), None, t);
            assert_eq!(
                bin,
                std::path::Path::new("/iso/target")
                    .join(t)
                    .join("image/azinit")
            );
            // ST-33: a shared target folder, absolute or relative to iso/; an empty one is none
            let shared = image_binary(std::path::Path::new("/iso"), Some("/shared/target"), t);
            assert_eq!(
                shared,
                std::path::Path::new("/shared/target")
                    .join(t)
                    .join("image/azinit")
            );
            let relative = image_binary(std::path::Path::new("/iso"), Some("tgt"), t);
            assert_eq!(
                relative,
                std::path::Path::new("/iso/tgt")
                    .join(t)
                    .join("image/azinit")
            );
            assert_eq!(
                image_binary(std::path::Path::new("/iso"), Some(" "), t),
                bin
            );
        }
    }

    /// The Rust code unwinds (a panic in one s3d request ends that request, M05), so it keeps
    /// its unwind tables: rustc refuses `force-unwind-tables=no` with `panic = "unwind"`. The C
    /// dependencies never unwind a Rust panic, and init's panic hook prints no backtrace, so they
    /// carry none.
    #[test]
    fn the_image_s_c_dependencies_carry_no_unwind_tables_and_its_rust_code_unwinds() {
        let profile: toml::Value = toml::from_str(&iso_file("Cargo.toml")).unwrap();
        assert_eq!(
            profile["profile"]["release"]["panic"].as_str(),
            Some("unwind")
        );
        for t in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
            let f = image_rustflags(t, "");
            assert!(!f.contains("force-unwind-tables=no"), "{f}");
            let env = image_c_env(t);
            for name in [
                format!("CFLAGS_{t}"),
                format!("CFLAGS_{}", t.replace('-', "_")),
            ] {
                let v = env
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.as_str())
                    .unwrap_or_else(|| panic!("{name} not set"));
                assert!(
                    v.contains("-fno-asynchronous-unwind-tables")
                        && v.contains("-fno-unwind-tables"),
                    "{name}={v}"
                );
            }
        }
        // what would read them: a backtrace, which init never captures or prints
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../azinit/src");
        let mut stack = vec![manifest];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    assert!(
                        !text.contains("Backtrace::") && !text.contains("RUST_BACKTRACE"),
                        "{} reads a backtrace",
                        p.display()
                    );
                }
            }
        }
    }

    /// One TLS provider in the node: iroh on aws-lc-rs like everything else, so `ring` is not in
    /// the image and two providers can never race for `install_default`.
    #[test]
    fn iroh_uses_the_one_crypto_provider() {
        let m: toml::Value = toml::from_str(&iso_file("crates/azinit/Cargo.toml")).unwrap();
        let feats: Vec<&str> = m["dependencies"]["iroh"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f.as_str())
            .collect();
        assert!(feats.contains(&"tls-aws-lc-rs"), "{feats:?}");
        assert!(!feats.contains(&"tls-ring"), "{feats:?}");
    }

    /// mkfs.xfs links all of libxfs and uses a part of it: built for size, with dead sections
    /// dropped by the linker. libblkid stays (the guard against overwriting a file system).
    #[test]
    fn mkfs_xfs_is_built_for_size_and_drops_unused_sections() {
        let s = iso_file("image/mkxfs.sh");
        let cflags = s
            .lines()
            .find(|l| l.starts_with("export CFLAGS="))
            .expect("export CFLAGS");
        for want in [
            "-Os",
            "-ffunction-sections",
            "-fdata-sections",
            "-Wl,--gc-sections",
        ] {
            assert!(cflags.contains(want), "{cflags} lacks {want}");
        }
        assert!(!cflags.contains("-O2"), "{cflags}");
        assert!(s.contains("libblkid"));
    }

    /// The fragments as one list of (option, value) per image, as build.sh gets them
    /// (`profiles::merged_fragment`: common.config, the arch's platform, every profile of the arch).
    fn kernel_options() -> Vec<(String, Vec<(String, String)>)> {
        azlin_proto::profile::Arch::ALL
            .into_iter()
            .map(|arch| {
                let slugs: Vec<String> = crate::ctl::profiles::of_arch(arch)
                    .unwrap()
                    .into_iter()
                    .map(|p| p.slug)
                    .collect();
                let refs: Vec<&str> = slugs.iter().map(String::as_str).collect();
                let text = crate::ctl::profiles::merged_fragment(arch, &refs).unwrap();
                let opts = text
                    .lines()
                    .filter_map(|l| l.trim().split_once('='))
                    .filter(|(k, _)| k.starts_with("CONFIG_"))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                (arch.as_str().to_string(), opts)
            })
            .collect()
    }

    /// The last value a target's fragments give `option` (a later line wins in Kconfig).
    fn value<'a>(opts: &'a [(String, String)], option: &str) -> Option<&'a str> {
        opts.iter()
            .rev()
            .find(|(k, _)| k == option)
            .map(|(_, v)| v.as_str())
    }

    /// The kernel's hardening, kept in every image and named in the fragments, so build.sh
    /// fails when a dependency change would quietly drop one. VMAP_STACK and INIT_STACK_ALL_ZERO
    /// were defaults until now; named, they are checked like the rest.
    #[test]
    fn every_kernel_keeps_its_hardening_options() {
        for (t, opts) in kernel_options() {
            for on in [
                "CONFIG_STRICT_KERNEL_RWX",
                "CONFIG_RANDOMIZE_BASE",
                "CONFIG_STACKPROTECTOR",
                "CONFIG_STACKPROTECTOR_STRONG",
                "CONFIG_SECCOMP",
                "CONFIG_VMAP_STACK",
                "CONFIG_INIT_STACK_ALL_ZERO",
            ] {
                assert_eq!(value(&opts, on), Some("y"), "{t}: {on}");
            }
            // no runtime code loading
            assert_eq!(value(&opts, "CONFIG_MODULES"), Some("n"), "{t}");
        }
        // build.sh checks the options turned off too, so a `select` cannot bring one back
        let build = iso_file("image/build.sh");
        assert!(
            build.contains("CONFIG_*=n)"),
            "build.sh does not check the =n options"
        );
    }

    /// The memory-pressure guard reads /proc/pressure/memory, which exists only with PSI.
    /// Transparent hugepages stay off: their compaction stalls are latency spikes the guard would
    /// read as pressure, and the node's allocator does not need them.
    #[test]
    fn the_kernel_reports_memory_pressure_and_keeps_transparent_hugepages_off() {
        for (t, opts) in kernel_options() {
            assert_eq!(value(&opts, "CONFIG_PSI"), Some("y"), "{t}");
            assert_eq!(
                value(&opts, "CONFIG_TRANSPARENT_HUGEPAGE"),
                Some("n"),
                "{t}"
            );
        }
    }

    /// The file systems a program of ours mounts, as `azlin_proto::kernel_needs::NEEDS` names them
    /// (a `Mount` row with its consumer): the one list of them (XFS on the data disks, FAT on the
    /// ESP with node.toml, efivarfs for the booted ESP of WO-11), as `CONFIG_*` names.
    fn mounted_file_systems() -> Vec<String> {
        azlin_proto::kernel_needs::NEEDS
            .iter()
            .filter(|n| {
                n.want && matches!(n.consumer, azlin_proto::kernel_needs::Consumer::Mount(_))
            })
            .map(|n| format!("CONFIG_{}", n.option))
            .collect()
    }

    /// The node mounts the file systems `kernel_needs::NEEDS` lists and the kernel's own pseudo
    /// file systems; every other file system is parsing code for disks it never sees.
    #[test]
    fn no_unused_filesystem_is_enabled() {
        let pseudo = ["CONFIG_PROC_FS", "CONFIG_SYSFS", "CONFIG_TMPFS"];
        let mounted = mounted_file_systems();
        // the list is the table's: the file systems of the node's disks are in it, others are not
        for yes in ["CONFIG_XFS_FS", "CONFIG_VFAT_FS", "CONFIG_EFIVAR_FS"] {
            assert!(mounted.iter().any(|m| m == yes), "{yes} not in {mounted:?}");
        }
        for no in ["CONFIG_EXT4_FS", "CONFIG_BTRFS_FS", "CONFIG_ISO9660_FS"] {
            assert!(!mounted.iter().any(|m| m == no), "{no} is in {mounted:?}");
        }
        for (t, opts) in kernel_options() {
            for (k, v) in &opts {
                if k.ends_with("_FS") && v == "y" && value(&opts, k) == Some("y") {
                    assert!(
                        pseudo.contains(&k.as_str()) || mounted.contains(k),
                        "{t}: {k} is enabled and no program of ours mounts it (a `Mount` row of kernel_needs::NEEDS names its consumer)"
                    );
                }
            }
            for off in ["CONFIG_EXT4_FS", "CONFIG_BTRFS_FS", "CONFIG_ISO9660_FS"] {
                assert_eq!(value(&opts, off), Some("n"), "{t}: {off}");
            }
        }
    }

    /// Interfaces nothing on the node calls stay out of the kernel: raw packet sockets (DHCP
    /// uses a UDP socket bound to the interface), legacy AIO, io_uring, file handles
    /// (open_by_handle_at), inotify, signalfd and timerfd (tokio uses epoll and eventfd). Each is
    /// attack surface, and AF_PACKET and io_uring have a history of local privilege escalations.
    #[test]
    fn the_kernel_leaves_out_interfaces_the_node_never_calls() {
        let off = [
            "CONFIG_PACKET",
            "CONFIG_AIO",
            "CONFIG_IO_URING",
            "CONFIG_FHANDLE",
            "CONFIG_INOTIFY_USER",
            "CONFIG_SIGNALFD",
            "CONFIG_TIMERFD",
        ];
        for (t, opts) in kernel_options() {
            for o in off {
                assert_eq!(value(&opts, o), Some("n"), "{t}: {o}");
            }
        }
        // the node's code does not call them either
        let calls = super::ci_gates_tests::the_node_s_calls_of_unused_interfaces();
        assert!(calls.is_empty(), "{calls:#?}");
    }

    /// build.sh writes the initramfs list it builds with; a second, hand-kept copy only drifts.
    #[test]
    fn the_initramfs_list_exists_only_as_build_sh_writes_it() {
        let stale =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel/initramfs.list");
        assert!(!stale.exists(), "{}", stale.display());
    }

    #[test]
    fn a_build_date_from_the_variable_needs_no_git() {
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("SOURCE_DATE_EPOCH", "1759000000");
        let (_run, _entered) = crate::ctx::begin(io);
        let nowhere = tempfile::tempdir().unwrap();
        assert_eq!(super::source_date_epoch(nowhere.path()), 1_759_000_000);
    }

    #[test]
    fn a_build_whose_date_falls_back_to_1970_says_so_and_why() {
        let err = super::super::test_io::Captured::default();
        let io = crate::Io::new(std::io::sink(), err.clone());
        let (_run, _entered) = crate::ctx::begin(io);
        // a folder that is no git checkout: git has no commit to date the build by
        let plain = tempfile::tempdir().unwrap();
        assert_eq!(super::source_date_epoch(plain.path()), 0);
        let said = err.text();
        assert!(said.contains("SOURCE_DATE_EPOCH is 0"), "{said}");
        assert!(said.contains("git"), "the reason: {said}");
    }

    #[test]
    fn an_image_manifest_is_not_written_without_the_commit_it_is_built_from() {
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        let (_run, _entered) = crate::ctx::begin(io);
        let plain = tempfile::tempdir().unwrap();
        let e = super::head_commit(plain.path()).expect_err("no commit outside a checkout");
        assert!(format!("{e:#}").contains("git"), "{e:#}");
    }
}

#[cfg(test)]
#[path = "ci_gates_tests.rs"]
mod ci_gates_tests;

#[cfg(test)]
#[path = "build_sources_test.rs"]
mod build_sources_test;
