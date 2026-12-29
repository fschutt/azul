//! `azctl image ...`: release images from CI to the nodes (planning/architecture.md
//! §2.20). CI builds unsigned images; the owner's machine imports them, reproduces the same
//! bytes, signs the manifest, uploads the chunks and the rows, reads everything back as a node
//! would, and puts the image live with a phone's approval. Each step checks again what the one
//! before checked, from the files, never from a cached verdict. The AzCtl GUI runs these commands
//! with `--json` (iso/docs/AZCTL-JSON.md) and never holds a key.
//!
//! The staging directory of an image is `~/.cache/azlin/images/<image_slug>/<version>/`: the CI
//! artifacts (`kernel`, `iso`, `disk.img.zst`, `manifest.json`, `SHA256SUMS`), `reproduced.json`
//! after `image reproduce`, `manifest.sig` after `image sign`.

use std::path::{Path, PathBuf};

use azlin_proto::args;
use azlin_proto::image::{Artifact, Channel, ImageManifest, ARTIFACTS};
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::profile::{image_line, Arch};
use azlin_proto::scrub::visible;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::control::Ctl;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

/// The files of an image in its staging directory, by artifact name.
pub const FILES: [(&str, &str); 3] = [
    ("kernel", "kernel"),
    ("iso", "iso"),
    ("disk", "disk.img.zst"),
];

/// The staging directory of `image_slug` at `version`.
pub fn staging(image_slug: &str, version: &str) -> anyhow::Result<PathBuf> {
    azlin_proto::profile::parse_image_slug(image_slug).map_err(|e| out::err(out::USAGE, e))?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    };
    anyhow::ensure!(
        plain(version) && version != "." && version != "..",
        "{version:?} is not a version"
    );
    let home = crate::ctx::var("HOME").unwrap_or_else(|_| ".".into());
    Ok(PathBuf::from(home)
        .join(".cache/azlin/images")
        .join(image_slug)
        .join(version))
}

/// One check of an image, as the GUI lists it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

fn check(name: &str, r: Result<String, String>) -> Check {
    match r {
        Ok(detail) => Check {
            name: name.into(),
            ok: true,
            detail,
        },
        Err(detail) => Check {
            name: name.into(),
            ok: false,
            detail,
        },
    }
}

/// The checks of a staged image that need no network: `SHA256SUMS` matches the files, the
/// manifest reads, names this slug and version and lists every file's size and chunk hashes, its
/// inputs are this azctl's pins, the kernel is under its cap, and no draft profile is covered.
pub fn local_checks(
    dir: &Path,
    image_slug: &str,
    version: &str,
) -> (Option<ImageManifest>, Vec<Check>) {
    let mut out = Vec::new();
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap_or_default();
    let listed = azlin_proto::release::parse_sums(&sums);
    out.push(check("SHA256SUMS matches the files", {
        let mut bad = Vec::new();
        for e in &listed {
            match std::fs::read(dir.join(&e.file)) {
                Ok(b) if azlin_proto::hex(&azlin_proto::sha256(&b)) == e.sha256 => {}
                Ok(_) => bad.push(format!("{}: another SHA-256", e.file)),
                Err(err) => bad.push(format!("{}: {err}", e.file)),
            }
        }
        if listed.is_empty() {
            bad.push("no SHA256SUMS".into());
        }
        if bad.is_empty() {
            Ok(format!("{} files", listed.len()))
        } else {
            Err(bad.join("; "))
        }
    }));
    let bytes = std::fs::read(dir.join("manifest.json")).unwrap_or_default();
    let m = match ImageManifest::parse(&bytes) {
        Ok(m) => m,
        Err(e) => {
            out.push(check("the manifest reads", Err(e)));
            return (None, out);
        }
    };
    out.push(check("the manifest names this image", {
        if m.image_slug == image_slug && m.version == version {
            Ok(format!(
                "{} {} ({}, {})",
                m.image_slug,
                m.version,
                m.arch,
                m.channel.as_str()
            ))
        } else {
            Err(format!("it names {} {}", m.image_slug, m.version))
        }
    }));
    out.push(check("every artifact's size and chunk hashes", {
        let mut bad = Vec::new();
        for (name, file) in FILES {
            match (m.artifact(name), std::fs::read(dir.join(file))) {
                (Some(a), Ok(b)) if Artifact::of(name, &b) == *a => {}
                (Some(_), Ok(_)) => bad.push(format!("{file}: not as listed")),
                (Some(_), Err(e)) => bad.push(format!("{file}: {e}")),
                (None, Ok(_)) => bad.push(format!("{file} is not in the manifest")),
                (None, Err(_)) => {}
            }
        }
        if m.artifact("kernel").is_none() {
            bad.push("no kernel".into());
        }
        if bad.is_empty() {
            Ok("every chunk recomputed".into())
        } else {
            Err(bad.join("; "))
        }
    }));
    out.push(check("the inputs are the pins of this azctl", {
        let pins = super::build::manifest_inputs();
        let diff: Vec<String> = pins
            .iter()
            .filter(|(k, v)| m.inputs.get(*k) != Some(v))
            .map(|(k, v)| {
                format!(
                    "{k}: {} pinned, {} built",
                    v,
                    m.inputs.get(k).map(String::as_str).unwrap_or("-")
                )
            })
            .chain(
                m.inputs
                    .keys()
                    .filter(|k| !pins.contains_key(*k))
                    .map(|k| format!("{k}: not pinned")),
            )
            .collect();
        if diff.is_empty() {
            Ok(format!("{} inputs", pins.len()))
        } else {
            Err(diff.join("; "))
        }
    }));
    out.push(check("the kernel is under its cap", {
        match m.artifact("kernel") {
            Some(k) if k.size <= azlin_proto::image::KERNEL_CAP => Ok(format!("{} bytes", k.size)),
            Some(k) => Err(format!(
                "{} bytes, over {}",
                k.size,
                azlin_proto::image::KERNEL_CAP
            )),
            None => Err("no kernel".into()),
        }
    }));
    out.push(check("no draft profile is covered", {
        let drafts: Vec<String> = m
            .profiles
            .iter()
            .filter(|p| {
                super::profiles::get(&p.slug)
                    .map(|f| f.draft)
                    .unwrap_or(true)
            })
            .map(|p| p.slug.clone())
            .collect();
        if drafts.is_empty() {
            Ok(m.profiles
                .iter()
                .map(|p| p.slug.as_str())
                .collect::<Vec<_>>()
                .join(", "))
        } else {
            Err(format!("drafts or unknown: {}", drafts.join(", ")))
        }
    }));
    (Some(m), out)
}

/// The check of a manifest's commit against what GitHub says its tag names (`tag`: that answer).
/// A dev image is built from a commit, not a tag, so it passes without one.
pub fn tag_check(m: &ImageManifest, tag: anyhow::Result<Option<String>>) -> Result<String, String> {
    match (m.channel, tag) {
        (_, Ok(Some(c))) if c == m.commit => Ok(c),
        (_, Ok(Some(c))) => Err(format!(
            "tag {} is {c}, the manifest says {}",
            m.version, m.commit
        )),
        (Channel::Dev, _) => Ok(format!("a dev image of {}", m.commit)),
        (Channel::Release, Ok(None)) => {
            Err(format!("the repository on GitHub has no tag {}", m.version))
        }
        (Channel::Release, Err(e)) => Err(format!(
            "the tag {} could not be looked up: {e:#}",
            m.version
        )),
    }
}

/// The checks that read the control database: the manifest's commit is its tag's, the version is
/// ordered and new for the line, every covered profile is registered, confirmed and unretired with
/// the same device set.
async fn control_checks(ctl: &Ctl, m: &ImageManifest) -> Vec<Check> {
    let mut out = Vec::new();
    let tag = match m.channel {
        Channel::Release => match super::github::GitHub::configured() {
            Ok(gh) => gh.tag_commit(&m.version).await,
            Err(e) => Err(e),
        },
        Channel::Dev => Ok(None),
    };
    out.push(check(
        "the manifest's commit is its tag's",
        tag_check(m, tag),
    ));
    let existing = ctl
        .rows(
            "select version, state from images where image_slug = ?",
            args![m.image_slug.clone()],
        )
        .await;
    out.push(check(
        "the version is new and ordered for its line",
        match existing {
            Err(e) => Err(format!("images: {e:#}")),
            Ok(rows) => {
                let ordered = azlin_proto::release::version_key(&m.version).is_some();
                let taken = rows.iter().any(|r| r.get("version") == Some(&m.version));
                let newest = rows
                    .iter()
                    .filter_map(|r| r.get("version").cloned())
                    .filter(|v| azlin_proto::release::version_key(v).is_some())
                    .max_by_key(|v| azlin_proto::release::version_key(v));
                match (ordered || m.channel == Channel::Dev, taken, &newest) {
                    (false, _, _) => Err(format!("{} is not an ordered version", m.version)),
                    (_, true, _) => Err(format!(
                        "{} {} is in the control database already",
                        m.image_slug, m.version
                    )),
                    (_, _, Some(n))
                        if ordered && azlin_proto::release::is_downgrade(&m.version, n) =>
                    {
                        Err(format!(
                            "{} is below {n}, the newest of the line",
                            m.version
                        ))
                    }
                    _ => Ok(newest
                        .clone()
                        .map(|n| format!("after {n}"))
                        .unwrap_or_else(|| "the first of its line".into())),
                }
            }
        },
    ));
    let rows = ctl
        .rows(
            "select slug, devices_sha256, confirmed_at, retired_at from hw_profiles",
            vec![],
        )
        .await
        .unwrap_or_default();
    out.push(check(
        "every covered profile is registered with the same devices",
        {
            let mut bad = Vec::new();
            for p in &m.profiles {
                match rows.iter().find(|r| r.get("slug") == Some(&p.slug)) {
                    None => bad.push(format!("{}: not registered", p.slug)),
                    Some(r) if r.get("devices_sha256") != Some(&p.devices_sha256) => {
                        bad.push(format!("{}: another device set", p.slug))
                    }
                    Some(r) if r.get("confirmed_at").is_none_or(|v| v.is_empty()) => {
                        bad.push(format!("{}: a draft", p.slug))
                    }
                    Some(r) if r.get("retired_at").is_some_and(|v| !v.is_empty()) => {
                        bad.push(format!("{}: retired", p.slug))
                    }
                    Some(_) => {}
                }
            }
            if bad.is_empty() {
                Ok(format!("{} profile(s)", m.profiles.len()))
            } else {
                Err(bad.join("; "))
            }
        },
    ));
    out
}

/// The document of `image import-ci` and of the checks `image sign` runs again.
#[derive(Debug, Clone, Serialize)]
pub struct ImportDoc {
    pub image_slug: String,
    pub version: String,
    pub staging: PathBuf,
    pub channel: Option<String>,
    pub commit: Option<String>,
    pub checks: Vec<Check>,
    pub ok: bool,
}

/// `image import-ci --run <id> | --dir <path>`: the CI artifact of one image into its staging
/// directory (a run's from GitHub's API, ctl/github.rs), then every check. A finding is not an
/// error: the document lists it and the exit is 1.
pub async fn import_ci(
    ctl: &Ctl,
    run: Option<&str>,
    dir: Option<&Path>,
    image_slug: &str,
    version: &str,
) -> anyhow::Result<ImportDoc> {
    let stage = staging(image_slug, version)?;
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    match (run, dir) {
        (Some(id), None) => {
            let name = format!("image-{image_slug}-{version}");
            let gh = super::github::GitHub::configured()?;
            let artifact = gh.run_artifact(id, &name).await?;
            gh.download_artifact(&artifact, &stage).await?;
        }
        (None, Some(d)) => {
            for f in [
                "kernel",
                "iso",
                "disk.img.zst",
                "manifest.json",
                "SHA256SUMS",
            ] {
                if super::look::file(&d.join(f))? {
                    std::fs::copy(d.join(f), stage.join(f))?;
                }
            }
        }
        _ => return Err(out::err(out::USAGE, "one of --run <id> or --dir <path>")),
    }
    let (m, mut checks) = local_checks(&stage, image_slug, version);
    if let Some(m) = &m {
        checks.extend(control_checks(ctl, m).await);
    }
    Ok(ImportDoc {
        image_slug: image_slug.into(),
        version: version.into(),
        staging: stage,
        channel: m.as_ref().map(|m| m.channel.as_str().to_string()),
        commit: m.as_ref().map(|m| m.commit.clone()),
        ok: checks.iter().all(|c| c.ok),
        checks,
    })
}

/// One file of a reproduction: the SHA-256 of the local build and of CI's.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Reproduced {
    pub file: String,
    pub local: Option<String>,
    pub ci: Option<String>,
}

/// Compares the local build in `local` (`out/images/<slug>/`) with the staged CI artifacts in
/// `stage`, file by file. Equal bytes everywhere: the owner's machine built what CI built.
pub fn compare(local: &Path, stage: &Path) -> Vec<Reproduced> {
    let hash = |p: PathBuf| {
        std::fs::read(p)
            .ok()
            .map(|b| azlin_proto::hex(&azlin_proto::sha256(&b)))
    };
    ["kernel", "iso", "disk.img.zst", "manifest.json"]
        .iter()
        .map(|f| Reproduced {
            file: f.to_string(),
            local: hash(local.join(f)),
            ci: hash(stage.join(f)),
        })
        .filter(|r| r.local.is_some() || r.ci.is_some())
        .collect()
}

/// Whether a comparison shows the same bytes: every file on both sides, equal, the manifest
/// among them.
pub fn reproduced(r: &[Reproduced]) -> Result<(), String> {
    let bad: Vec<String> = r
        .iter()
        .filter(|x| x.local.is_none() || x.local != x.ci)
        .map(|x| format!("{}: local {} CI {}", x.file, short(&x.local), short(&x.ci)))
        .collect();
    if !r.iter().any(|x| x.file == "manifest.json") {
        return Err("no manifest to compare".into());
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(bad.join("; "))
    }
}

fn short(h: &Option<String>) -> String {
    h.as_deref()
        .map(|h| h.get(..12).unwrap_or(h).to_string())
        .unwrap_or_else(|| "missing".into())
}

/// `image reproduce <slug> <version>`: the local build at the tag against CI's artifact;
/// `reproduced.json` records it for the GUI (`image sign` compares again from the files).
pub fn reproduce(image_slug: &str, version: &str) -> anyhow::Result<Value> {
    let stage = staging(image_slug, version)?;
    let local = super::build::out_dir()?.join("images").join(image_slug);
    let r = compare(&local, &stage);
    std::fs::write(
        stage.join("reproduced.json"),
        serde_json::to_vec_pretty(&r)?,
    )?;
    let verdict = reproduced(&r);
    Ok(json!({
        "image_slug": image_slug,
        "version": version,
        "files": r,
        "reproduced": verdict.is_ok(),
        "differences": verdict.err(),
    }))
}

/// What changes against the active image of the line: inputs, profiles, drivers, floor.
pub fn manifest_diff(old: Option<&ImageManifest>, new: &ImageManifest) -> Vec<String> {
    let Some(old) = old else {
        return vec!["the first image of its line".into()];
    };
    let mut d = Vec::new();
    for (k, v) in &new.inputs {
        if old.inputs.get(k) != Some(v) {
            d.push(format!(
                "input {k}: {} -> {v}",
                old.inputs.get(k).map(String::as_str).unwrap_or("-")
            ));
        }
    }
    let slugs = |m: &ImageManifest| {
        m.profiles
            .iter()
            .map(|p| p.slug.clone())
            .collect::<Vec<_>>()
    };
    for p in slugs(new).iter().filter(|p| !slugs(old).contains(p)) {
        d.push(format!("profile added: {p}"));
    }
    for p in slugs(old).iter().filter(|p| !slugs(new).contains(p)) {
        d.push(format!("profile dropped: {p}"));
    }
    for x in new.drivers.iter().filter(|x| !old.drivers.contains(x)) {
        d.push(format!("driver added: {x}"));
    }
    for x in old.drivers.iter().filter(|x| !new.drivers.contains(x)) {
        d.push(format!("driver dropped: {x}"));
    }
    if old.floor != new.floor {
        d.push(format!("floor: {:?} -> {:?}", old.floor, new.floor));
    }
    d
}

/// The active image of a line, if any.
async fn active_of(ctl: &Ctl, image_slug: &str) -> Option<ImageManifest> {
    let rows = ctl
        .rows(
            "select manifest from images where image_slug = ? and state = 'active' order by activated_at desc limit 1",
            args![image_slug],
        )
        .await
        .ok()?;
    ImageManifest::parse(rows.first()?.get("manifest")?.as_bytes()).ok()
}

/// `image sign <slug> <version> [--dev]`: every check again from the files (the import's, the
/// reproduction compared anew), the difference from the active image shown, then the signature
/// (the dev key's passphrase in phase A, Touch ID in phase B) written as `manifest.sig`.
pub async fn sign(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    dev: bool,
    pass: super::relkey::Passphrase,
    signature: Option<&std::path::Path>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    anyhow::ensure!(
        !dev || signature.is_none(),
        "a signature made elsewhere is a release key's: without --dev"
    );
    let stage = staging(image_slug, version)?;
    let (m, mut checks) = local_checks(&stage, image_slug, version);
    let m = m.ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!("no readable manifest in {}", stage.display()),
        )
    })?;
    checks.extend(control_checks(ctl, &m).await);
    if m.channel == Channel::Release {
        checks.push(check(
            "a server that runs it accepts the newest approver list",
            match approver_lists(ctl).await {
                Ok(lists) => servers_follow(&m, &lists).map(|()| "it does".into()),
                Err(e) => Err(format!("the approver lists: {e:#}")),
            },
        ));
    }
    let local = super::build::out_dir()?.join("images").join(image_slug);
    checks.push(check(
        "the local build reproduced CI's bytes",
        reproduced(&compare(&local, &stage)).map(|_| "every file equal".into()),
    ));
    checks.push(check(
        "the signing key fits the channel",
        match (m.channel, dev) {
            (Channel::Dev, true) | (Channel::Release, false) => Ok(m.channel.as_str().into()),
            (Channel::Release, true) => {
                Err("a release image is never signed with the dev key".into())
            }
            (Channel::Dev, false) => Err("a dev image is signed with the dev key (--dev)".into()),
        },
    ));
    let mut a = Action::new(
        "image sign",
        dry_run,
        format!("sign {image_slug} {version}"),
    );
    a.details = json!({
        "image_slug": image_slug,
        "version": version,
        "channel": m.channel.as_str(),
        "manifest_sha256": ImageManifest::sha256_of(&std::fs::read(stage.join("manifest.json"))?),
        "checks": checks,
        "diff": manifest_diff(active_of(ctl, image_slug).await.as_ref(), &m),
    });
    a.steps.push(if let Some(file) = signature {
        format!(
            "check the offline signer's signature in {} against the manifest",
            file.display()
        )
    } else if dev {
        "sign the manifest with the dev key (its passphrase)".to_string()
    } else {
        "sign the manifest with the release key (Touch ID)".to_string()
    });
    a.steps
        .push(format!("write {}", stage.join("manifest.sig").display()));
    let failed: Vec<&Check> = checks.iter().filter(|c| !c.ok).collect();
    for c in &failed {
        a.warnings.push(format!("{}: {}", c.name, c.detail));
    }
    if dry_run {
        return Ok(a);
    }
    if !failed.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!("not signed: {}", a.warnings.join("; ")),
        ));
    }
    let bytes = std::fs::read(stage.join("manifest.json"))?;
    let sig = match signature {
        Some(file) => {
            std::fs::read_to_string(file).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?
        }
        None => {
            let key = super::relkey::signer(&super::dev::state_dir(), dev, pass)?;
            azlin_proto::image::sign_image(&key, &bytes)
        }
    };
    let kid = azlin_proto::image::verify_image(&super::release::trusted_pubkeys(), &bytes, &sig)
        .map_err(|e| {
            anyhow::anyhow!("the signature does not verify against this azctl's release keys ({e})")
        })?;
    std::fs::write(stage.join("manifest.sig"), &sig)?;
    a.finish(json!({ "key_id": kid, "sig": stage.join("manifest.sig") }));
    Ok(a)
}

/// Whether a server that runs the release image `m` accepts the newest of `lists`. If it does not, the
/// image after this one is refused there for good, so such an image is not signed and does not go live.
pub fn servers_follow(
    m: &ImageManifest,
    lists: &[azlin_proto::approval::ListRow],
) -> Result<(), String> {
    let trust = m.trust.as_ref().ok_or(
        "the manifest does not say which release keys and approver lists the image was built with",
    )?;
    if trust.release_keys.len() != 2 {
        return Err(format!(
            "the image trusts {} release keys, not two",
            trust.release_keys.len()
        ));
    }
    trust.follows(lists).map_err(|e| {
        format!(
            "{e}: build it with AZLIN_APPROVERS_ANCHOR naming the newest list (`azctl approvers --json`: anchor)"
        )
    })
}

/// The staged manifest, its bytes and its signature; refused unsigned.
fn signed(
    image_slug: &str,
    version: &str,
) -> anyhow::Result<(PathBuf, Vec<u8>, ImageManifest, String, String)> {
    let stage = staging(image_slug, version)?;
    let bytes = std::fs::read(stage.join("manifest.json")).map_err(|e| {
        out::err(
            out::NOT_FOUND,
            format!("{}: {e} (`azctl image import-ci`)", stage.display()),
        )
    })?;
    let m = ImageManifest::parse(&bytes).map_err(|e| anyhow::anyhow!(e))?;
    let sig = std::fs::read_to_string(stage.join("manifest.sig")).map_err(|_| {
        out::err(
            out::REFUSED,
            format!("{image_slug} {version} is not signed: `azctl image sign` first"),
        )
    })?;
    let kid = azlin_proto::image::verify_image(&super::release::trusted_pubkeys(), &bytes, &sig)
        .map_err(|e| out::err(out::REFUSED, format!("manifest.sig does not verify ({e})")))?;
    Ok((stage, bytes, m, sig, kid))
}

/// The statements `image upload` ends with, to be committed as ONE transaction (C2-8): the
/// `images` row, the profiles it covers, its signature. The chunks are stored before (one per
/// request).
pub fn upload_rows(
    m: &ImageManifest,
    bytes: &[u8],
    sig: &str,
    kid: &str,
    now: i64,
) -> Vec<azlin_proto::hrana::Stmt> {
    use azlin_proto::hrana::Stmt;
    let kernel = m.artifact("kernel");
    let mut v = vec![Stmt::new(
        "insert into images(image_slug, version, arch, cpu_baseline, kernel_size, kernel_sha256, manifest, \
         manifest_sha256, uploaded_at, uploaded_by) values(?,?,?,?,?,?,?,?,?,?)",
        args![
            m.image_slug.clone(),
            m.version.clone(),
            m.arch.clone(),
            m.cpu_baseline.clone(),
            kernel.map(|k| k.size as i64).unwrap_or(0),
            kernel.map(|k| k.sha256.clone()).unwrap_or_default(),
            String::from_utf8_lossy(bytes).to_string(),
            ImageManifest::sha256_of(bytes),
            now,
            kid
        ],
    )];
    let id = "(select id from images where image_slug = ? and version = ?)";
    for p in &m.profiles {
        v.push(Stmt::new(
            format!(
                "insert into image_profiles(image_id, slug, devices_sha256) values({id}, ?, ?)"
            ),
            args![
                m.image_slug.clone(),
                m.version.clone(),
                p.slug.clone(),
                p.devices_sha256.clone()
            ],
        ));
    }
    v.push(Stmt::new(
        format!("insert into image_sigs(image_id, key_id, sig, signed_at) values({id}, ?, ?, ?)"),
        args![
            m.image_slug.clone(),
            m.version.clone(),
            kid,
            sig.trim().to_string(),
            now
        ],
    ));
    v
}

/// The staged, signed image `image upload` stores: [`signed`]'s answer, named.
struct Upload<'a> {
    image_slug: &'a str,
    version: &'a str,
    stage: &'a Path,
    /// The manifest as signed.
    manifest: &'a [u8],
    m: &'a ImageManifest,
    sig: &'a str,
    kid: &'a str,
}

/// `image upload <slug> <version>`: signed, no row for it yet, every profile it covers registered
/// and confirmed; every chunk into `release_blobs` (one per request, so a failed upload is re-run),
/// then the rows in one transaction.
pub async fn upload(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let (stage, bytes, m, sig, kid) = signed(image_slug, version)?;
    let up = Upload {
        image_slug,
        version,
        stage: &stage,
        manifest: &bytes,
        m: &m,
        sig: &sig,
        kid: &kid,
    };
    store(ctl, &up, dry_run).await
}

/// [`upload`] of a staged image.
async fn store(ctl: &Ctl, up: &Upload<'_>, dry_run: bool) -> anyhow::Result<Action> {
    let Upload {
        image_slug,
        version,
        stage,
        m,
        kid,
        ..
    } = *up;
    let mut a = Action::new(
        "image upload",
        dry_run,
        format!("upload {image_slug} {version} to the control database"),
    );
    let mut chunks = 0usize;
    for (name, file) in FILES {
        if let Some(art) = m.artifact(name) {
            chunks += art.chunks.len();
            a.steps.push(format!(
                "{} chunks of {file} into release_blobs ({} bytes)",
                art.chunks.len(),
                art.size
            ));
        }
    }
    a.steps.push(
        "then in one transaction: the images row (uploaded), the profiles it covers, its signature"
            .into(),
    );
    a.details = json!({ "image_slug": image_slug, "version": version, "key_id": kid, "chunks": chunks, "profiles": m.profiles });
    let taken = ctl
        .rows(
            "select state from images where image_slug = ? and version = ?",
            args![image_slug, version],
        )
        .await?;
    if let Some(r) = taken.first() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "{image_slug} {version} is in the control database already ({})",
                r.get("state").cloned().unwrap_or_default()
            ),
        ));
    }
    let drafts: Vec<String> = m
        .profiles
        .iter()
        .filter(|p| {
            super::profiles::get(&p.slug)
                .map(|f| f.draft)
                .unwrap_or(true)
        })
        .map(|p| p.slug.clone())
        .collect();
    if !drafts.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "covers draft profiles: {} (capture and confirm them first)",
                drafts.join(", ")
            ),
        ));
    }
    // and in the control database, where the rows' own triggers judge them (C2-8): a profile it
    // does not know, holds under another device set, or leaves a draft is refused here, in the
    // plan, not after the chunks went up
    registered_profiles(ctl, m).await?;
    if dry_run {
        return Ok(a);
    }
    for (name, file) in FILES {
        let Some(art) = m.artifact(name) else {
            continue;
        };
        let body = std::fs::read(stage.join(file))?;
        anyhow::ensure!(
            Artifact::of(name, &body) == *art,
            "{file} is not the file the manifest lists"
        );
        let target = azlin_proto::image::blob_target(image_slug, name);
        for (seq, chunk) in body.chunks(azlin_proto::release::BLOB_CHUNK).enumerate() {
            ctl.client
                .execute(
                    "insert or replace into release_blobs(version, target, seq, bytes) values(?, ?, ?, ?)",
                    vec![
                        version.into(),
                        target.clone().into(),
                        azlin_proto::hrana::Value::Integer(seq as i64),
                        azlin_proto::hrana::Value::Blob(chunk.to_vec()),
                    ],
                )
                .await?;
        }
        say!(
            "{image_slug} {version}: {file} stored ({} chunks)",
            art.chunks.len()
        );
    }
    store_rows(ctl, up).await?;
    ctl.log_done(
        "ctl",
        "image-upload",
        Some(&format!("{image_slug} {version}")),
    )
    .await;
    a.finish(json!({ "state": "uploaded", "chunks": chunks }));
    Ok(a)
}

/// The image's rows in ONE transaction (C2-8). They were independent statements of a pipeline: a
/// trigger that refused a profile row left the `images` row and its signature behind, and rows are
/// never deleted nor an uploaded image's version reused, so the version was burned and a rebuild
/// needed. Now a database that refuses one row writes none, the version stays free, and the chunks
/// stored before stay for the next run. A transaction whose answer was lost may have landed: the
/// error says so, and `image verify` goes on from the stored image.
async fn store_rows(ctl: &Ctl, up: &Upload<'_>) -> anyhow::Result<()> {
    let rows = upload_rows(up.m, up.manifest, up.sig, up.kid, azinit::util::now());
    ctl.client.transaction(&rows).await.map(|_| ()).map_err(|e| {
        let (kind, then) = if e.may_have_applied() {
            (
                out::FAILED,
                "the answer was lost, so the rows may be there: `azctl image list` shows whether, and `azctl image verify` goes on from them",
            )
        } else {
            (
                out::REFUSED,
                "nothing was written; the stored chunks stay for the next run",
            )
        };
        out::err(
            kind,
            format!(
                "{} {}: the control database did not take the rows ({e}); {then}",
                up.image_slug, up.version
            ),
        )
    })
}

/// Every profile the manifest covers is in the control database, not retired, with the device set
/// the manifest names, and confirmed: the checks the database's own triggers make of the profile
/// rows (`image_profiles_match`, `image_profiles_confirmed`), made before anything is stored.
async fn registered_profiles(ctl: &Ctl, m: &ImageManifest) -> anyhow::Result<()> {
    for p in &m.profiles {
        super::profiles::require_registered(ctl, &p.slug).await?;
        let rows = ctl
            .rows(
                "select devices_sha256, confirmed_at from hw_profiles where slug = ?",
                args![p.slug.clone()],
            )
            .await?;
        let Some(row) = rows.first() else {
            continue;
        };
        if row.get("devices_sha256") != Some(&p.devices_sha256) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "profile {}: the manifest names another device set than the control database's (changed hardware needs a new slug)",
                    p.slug
                ),
            ));
        }
        if row.get("confirmed_at").is_none_or(|v| v.is_empty()) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "profile {} is a draft in the control database: capture and confirm it first",
                    p.slug
                ),
            ));
        }
    }
    Ok(())
}

/// `image verify <slug> <version>`: every chunk read back through the nodes' own read path (two
/// rows per query, each against the manifest), the stored manifest byte for byte the signed local
/// one, its signature against this azctl's keys; then `verified`.
pub async fn verify(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let (_stage, bytes, m, _sig, kid) = signed(image_slug, version)?;
    let mut a = Action::new(
        "image verify",
        dry_run,
        format!("read {image_slug} {version} back as a node does"),
    );
    a.steps
        .push("read every chunk of every artifact back and check it against the manifest".into());
    a.steps.push(
        "compare the stored manifest with the signed one, check its signature, set verified".into(),
    );
    a.details = json!({ "image_slug": image_slug, "version": version, "key_id": kid });
    if dry_run {
        return Ok(a);
    }
    let rows = ctl.client
        .query(
            "select i.id, i.state, i.manifest, s.sig from images i join image_sigs s on s.image_id = i.id \
             where i.image_slug = ? and i.version = ?",
            args![image_slug, version],
        )
        .await?;
    let row = rows.iter().next().ok_or_else(|| {
        out::err(
            out::NOT_FOUND,
            format!("{image_slug} {version} is not uploaded"),
        )
    })?;
    anyhow::ensure!(
        row.str("manifest").as_bytes() == bytes.as_slice(),
        "the stored manifest is not the signed one"
    );
    azlin_proto::image::verify_image(
        &super::release::trusted_pubkeys(),
        row.str("manifest").as_bytes(),
        &row.str("sig"),
    )
    .map_err(|e| anyhow::anyhow!("the stored signature: {e}"))?;
    let mut read = 0u64;
    for (name, _) in FILES {
        if let Some(art) = m.artifact(name) {
            let back = azlin_proto::image::read_artifact(&ctl.client, image_slug, version, art)
                .await
                .map_err(|e| anyhow::anyhow!(e))?;
            read += back.len() as u64;
        }
    }
    if row.str("state") == "uploaded" {
        ctl.client
            .execute(
                "update images set state = 'verified', verified_at = ? where id = ?",
                args![azinit::util::now(), row.i64("id")],
            )
            .await?;
    }
    a.finish(json!({ "state": "verified", "bytes_read": read }));
    Ok(a)
}

/// The approval file checked as azctl checks it before it stores it: every image field against
/// azctl's own manifest, the nonce's form, `expires` not passed, and the signature against the
/// approver chain the control database holds, walked from the genesis with this azctl's keys.
pub fn check_approval(
    text: &str,
    bytes: &[u8],
    m: &ImageManifest,
    kid: &str,
    lists: &[azlin_proto::approval::ListRow],
    now: i64,
) -> Result<String, String> {
    let a = azlin_proto::approval::Activation::parse(text)?;
    let nonce = a.get("nonce");
    if nonce.len() != 64 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("nonce: 64 hex digits".into());
    }
    let expires: i64 = a.get("expires").parse().map_err(|_| "expires: a time")?;
    if now > expires {
        return Err(format!(
            "the approval reached azctl after it expired ({expires})"
        ));
    }
    servers_follow(m, lists)?;
    let set = azlin_proto::approval::walk_chain(
        None,
        &super::release::approver_anchors(),
        lists,
        &super::release::trusted_pubkeys(),
        m.approvers_min,
    )?;
    azlin_proto::approval::check_activation(&[text.to_string()], bytes, m, kid, &set, now)
}

pub(super) async fn approver_lists(
    ctl: &Ctl,
) -> anyhow::Result<Vec<azlin_proto::approval::ListRow>> {
    super::approvers::lists(ctl).await
}

/// The image fields of an activation of `m` (`bytes`, its exact signed bytes) under the release
/// key `kid`, installable until `not_after`: what the phone is asked to sign, in the
/// statement's order.
pub fn activation_fields(
    m: &ImageManifest,
    bytes: &[u8],
    kid: &str,
    not_after: i64,
) -> Vec<(String, String)> {
    vec![
        ("image_slug".into(), m.image_slug.clone()),
        ("version".into(), m.version.clone()),
        ("arch".into(), m.arch.clone()),
        ("channel".into(), m.channel.as_str().to_string()),
        ("floor".into(), m.floor.clone().unwrap_or_default()),
        ("manifest_sha256".into(), ImageManifest::sha256_of(bytes)),
        ("image_sig_key_id".into(), kid.to_string()),
        ("not_after".into(), not_after.to_string()),
    ]
}

/// The request that puts the signed release image `image_slug` `version` live: its activation
/// fields (installable for [`super::approvers::NOT_AFTER_SECS`] from `now`) under the approver
/// list the chain of `lists` reaches (at least the manifest's `approvers_min`), and that list.
pub fn activation_ask(
    lists: &[azlin_proto::approval::ListRow],
    image_slug: &str,
    version: &str,
    now: i64,
) -> anyhow::Result<(azlin_pair::approve::Ask, azlin_proto::approval::ApproverSet)> {
    let (_stage, bytes, m, _sig, kid) = signed(image_slug, version)?;
    if m.channel != Channel::Release {
        return Err(out::err(
            out::REFUSED,
            "a dev image goes live without a phone's approval",
        ));
    }
    servers_follow(&m, lists).map_err(|e| out::err(out::REFUSED, e))?;
    let set = azlin_proto::approval::walk_chain(
        None,
        &super::release::approver_anchors(),
        lists,
        &super::release::trusted_pubkeys(),
        m.approvers_min,
    )
    .map_err(|e| out::err(out::REFUSED, e))?;
    let image = activation_fields(
        &m,
        &bytes,
        &kid,
        now + super::approvers::NOT_AFTER_SECS.to_i64(),
    );
    Ok((
        azlin_pair::approve::Ask::Activate {
            image,
            approver_set: set.seq,
        },
        set,
    ))
}

/// The approver lists `image push` kept beside the image at its last read (`approvers.json`):
/// what a push during an outage asks the phone under.
pub fn cached_lists(
    image_slug: &str,
    version: &str,
) -> anyhow::Result<Vec<azlin_proto::approval::ListRow>> {
    let path = staging(image_slug, version)?.join("approvers.json");
    let bytes = std::fs::read(&path).map_err(|e| {
        out::err(
            out::UNREACHABLE,
            format!(
                "the control database is out of reach and {} was never written ({e})",
                path.display()
            ),
        )
    })?;
    let rows: Vec<Value> = serde_json::from_slice(&bytes)?;
    Ok(rows
        .iter()
        .map(|r| azlin_proto::approval::ListRow {
            seq: r["seq"].as_u64().unwrap_or(0),
            doc: r["doc"].as_str().unwrap_or("").to_string(),
            sigs: r["sigs"].as_str().unwrap_or("").to_string(),
        })
        .collect())
}

/// `--ask-phone`: a paired approver's phone is asked to put `image_slug` `version` live, while
/// this run waits (two minutes). The approval file it signed, beside the image.
pub async fn ask_phone(
    lists: &[azlin_proto::approval::ListRow],
    image_slug: &str,
    version: &str,
) -> anyhow::Result<PathBuf> {
    use azlin_pair::approve::Verdict;
    let (ask, set) = activation_ask(lists, image_slug, version, azinit::util::now())?;
    let asker = super::approvers::Asker::load()?;
    let eligible = super::approvers::eligible_or_refuse(&set, &asker.phones)?;
    let waiting = asker.post(ask, eligible).await?;
    let id = waiting.pending.id.clone();
    match waiting.wait_saying().await {
        Ok(Verdict::Approved { text, name, .. }) => {
            let path = super::approvers::approval_file(&staging(image_slug, version)?, &id);
            super::config::write_private(&path, text.as_bytes())?;
            say!("approved on \"{name}\"");
            Ok(path)
        }
        Ok(Verdict::Refused { name, .. }) => Err(out::err(
            out::REFUSED,
            format!("refused on \"{name}\": nothing was changed"),
        )),
        Err(azlin_pair::PairError::Timeout) => Err(out::err(
            out::REFUSED,
            "no answer from the phone in time: nothing was changed. Was its approval app open, and is it online? Asking again makes a new request",
        )),
        Err(e) => Err(super::approvers::pair_err(e)),
    }
}

/// `image activate <slug> <version> --approval <file> --confirm <version>`: a verified image goes
/// live; a release image only with a phone's approval, checked here and stored for the nodes,
/// which check it again (check 7). Never automatic, never part of another command.
pub async fn activate(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    approval: Option<&Path>,
    confirm: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let (_stage, bytes, m, _sig, kid) = signed(image_slug, version)?;
    let mut a = Action::new(
        "image activate",
        dry_run,
        format!("put {image_slug} {version} live"),
    );
    let rows = ctl
        .rows(
            "select id, state from images where image_slug = ? and version = ?",
            args![image_slug, version],
        )
        .await?;
    let row = rows.first().ok_or_else(|| {
        out::err(
            out::NOT_FOUND,
            format!("{image_slug} {version} is not uploaded"),
        )
    })?;
    let state = row.get("state").cloned().unwrap_or_default();
    let id: i64 = row.get("id").and_then(|i| i.parse().ok()).unwrap_or(0);
    let servers: Vec<String> = ctl
        .nodes(None)
        .await?
        .into_iter()
        .filter(|n| {
            n.profile
                .as_ref()
                .is_some_and(|p| m.profiles.iter().any(|c| &c.slug == p))
        })
        .map(|n| n.name.clone())
        .collect();
    a.details = json!({ "image_slug": image_slug, "version": version, "channel": m.channel.as_str(), "state": state, "servers": servers });
    a.steps.push(match m.channel {
        Channel::Release => "check the phone's approval and store it for the nodes".into(),
        Channel::Dev => "a dev image: no approval (dev builds only take it)".into(),
    });
    a.steps
        .push("set the image active: `azctl rollout start` can name its version".into());
    if !matches!(state.as_str(), "verified" | "active") {
        a.warnings.push(format!(
            "the image is {state}, not verified (`azctl image verify`)"
        ));
    }
    if dry_run {
        return Ok(a);
    }
    if confirm != version {
        return Err(out::needs_confirmation(&format!(
            "put {image_slug} {version} live? (--confirm {version})"
        )));
    }
    // one that is live already gets a new approval: the phone's holds for 30 days, and after that
    // neither the servers nor azctl install the image
    anyhow::ensure!(
        matches!(state.as_str(), "verified" | "active"),
        "{image_slug} {version} is {state}: only a verified image goes live"
    );
    if m.channel == Channel::Release {
        let path = approval.ok_or_else(|| {
            out::err(
                out::REFUSED,
                "a release image goes live only with a phone's approval (--approval <file>)",
            )
        })?;
        let text = std::fs::read_to_string(path)?;
        let lists = approver_lists(ctl).await?;
        let who = check_approval(&text, &bytes, &m, &kid, &lists, azinit::util::now())
            .map_err(|e| out::err(out::REFUSED, e))?;
        ctl.client
            .execute(
                "insert into image_approvals(image_id, approval_text) values(?, ?)",
                args![id, text],
            )
            .await?;
        say!("approval of {who} stored");
    }
    ctl.client
        .execute(
            "update images set state = 'active', activated_at = ? where id = ?",
            args![azinit::util::now(), id],
        )
        .await?;
    ctl.log_done(
        "ctl",
        "image-activate",
        Some(&format!("{image_slug} {version}")),
    )
    .await;
    a.finish(json!({ "state": "active", "servers": servers }));
    Ok(a)
}

/// `image push <slug> <version> --node <n> [--approval <file>]`: during a control-plane outage, the
/// signed image straight to a node's admin port, with its approval and the approver lists (the
/// cache of the last read, `approvers.json` in the staging directory); the node checks 1-7 and
/// the kernel itself, behind its upgrade gate.
pub async fn push(
    ops: &super::ops::Ops,
    image_slug: &str,
    version: &str,
    node: &str,
    approval: Option<&Path>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let (stage, bytes, m, sig, _kid) = signed(image_slug, version)?;
    let mut a = Action::new(
        "image push",
        dry_run,
        format!("push {image_slug} {version} to {node}'s admin port"),
    );
    a.steps.push(format!("POST /admin/image on {node}: the manifest, its signature, the approval, the approver lists, the kernel"));
    a.steps.push(
        "the node checks it as an image from the control database, drains and hands over".into(),
    );
    a.details = json!({ "image_slug": image_slug, "version": version, "node": node });
    if dry_run {
        return Ok(a);
    }
    let n = ops.ctl.node_by_name(node).await?;
    let lists = match approver_lists(&ops.ctl).await {
        Ok(l) => {
            std::fs::write(
                stage.join("approvers.json"),
                serde_json::to_vec(
                    &l.iter()
                        .map(|x| json!({"seq": x.seq, "doc": x.doc, "sigs": x.sigs}))
                        .collect::<Vec<_>>(),
                )?,
            )?;
            serde_json::from_slice::<Value>(&std::fs::read(stage.join("approvers.json"))?)?
        }
        Err(_) => serde_json::from_slice::<Value>(
            &std::fs::read(stage.join("approvers.json")).unwrap_or_else(|_| b"[]".to_vec()),
        )?,
    };
    let approvals: Vec<String> = match approval {
        Some(p) => vec![std::fs::read_to_string(p)?],
        None => Vec::new(),
    };
    anyhow::ensure!(
        m.channel == Channel::Dev || !approvals.is_empty(),
        "a release image needs its phone approval (--approval)"
    );
    let head = json!({
        "image_slug": image_slug,
        "version": version,
        "manifest": String::from_utf8_lossy(&bytes),
        "sigs": [sig],
        "approvals": approvals,
        "approvers": lists,
    });
    let mut body = serde_json::to_vec(&head)?;
    body.push(b'\n');
    body.extend_from_slice(&std::fs::read(stage.join("kernel"))?);
    let ep = ops
        .checked_admin(&n)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    let mut r = ep
        .post("/admin/image")
        .timeout(std::time::Duration::from_secs(600))
        .body(body);
    if let Some(t) = ops.admin_token(&n) {
        r = r.bearer_auth(t);
    }
    let resp = r.send().await?;
    let st = resp.status();
    let text = azinit::util::http::text_capped(resp, azinit::util::http::ANSWER_MAX)
        .await
        .unwrap_or_default();
    anyhow::ensure!(st.is_success(), "{node} /admin/image: {st} {}", text.trim());
    a.finish(json!({ "node": node, "answer": serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)) }));
    Ok(a)
}

/// What an image of the control database is wanted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// Its file on this computer (`image media`), also before it goes live: to try it.
    File,
    /// To install a server of ours with it: only what went live, a release image with a phone's
    /// approval that still holds.
    Server,
}

/// An image of the control database after its check: a release key signed exactly this manifest, the
/// manifest names the image and the version that were asked for, no lowest version forbids it, and
/// for a server it is approved. [`checked`], [`for_profile`] and [`for_processor`] alone make one, so
/// whatever is written onto a disk or shown in a plan is what was signed, never what a row says about
/// itself.
///
/// Example: somebody writes the manifest of last year's image, with its good signature, into the
/// row of today's version. The signature holds, the version in the manifest is another one than the
/// row's, and the image is refused.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedImage {
    manifest: ImageManifest,
}

impl CheckedImage {
    /// The image's name in its signed manifest.
    #[must_use]
    pub fn slug(&self) -> &str {
        &self.manifest.image_slug
    }

    /// The version in its signed manifest.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.manifest.version
    }

    /// Its file `name` (`kernel`, `iso`, `disk`) as the signed manifest lists it.
    ///
    /// # Errors
    /// The image has no such file.
    pub fn artifact(&self, name: &str) -> anyhow::Result<&Artifact> {
        self.manifest.artifact(name).ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("{} {} has no {name}", self.slug(), self.version()),
            )
        })
    }
}

/// The image `image_slug` `version` of the control database, checked for what it is `wanted`.
///
/// # Errors
/// There is no such image, or one of the checks of [`CheckedImage`] does not hold; the message says
/// which.
pub async fn checked(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    wanted: Wanted,
) -> anyhow::Result<CheckedImage> {
    let rows = ctl
        .client
        .query(
            "select id, image_slug, version, manifest from images \
             where image_slug = ? and version = ? and state in ('verified', 'active')",
            args![image_slug, version],
        )
        .await?;
    let row = rows.first().ok_or_else(|| {
        out::err(
            out::NOT_FOUND,
            format!("{image_slug} {version} is not a verified or active image"),
        )
    })?;
    check_row(ctl, row, wanted, &super::release::trusted_pubkeys()).await
}

/// The image a server of `profile` is installed with: of the live images whose signed manifest
/// covers the profile, the one with the highest signed version. The rows' own dates and versions
/// choose nothing.
///
/// # Errors
/// No live image covers the profile, or none of those that do passes its check: why, for the plan.
pub async fn for_profile(ctl: &Ctl, profile: &str) -> anyhow::Result<CheckedImage> {
    let rows = ctl
        .client
        .query(
            "select i.id, i.image_slug, i.version, i.manifest from images i \
             join image_profiles p on p.image_id = i.id \
             where p.slug = ? and i.state = 'active' order by i.activated_at desc",
            args![profile],
        )
        .await?;
    let covers = |m: &ImageManifest| match m.profiles.iter().any(|p| p.slug == profile) {
        true => Ok(()),
        false => Err(format!("does not cover {profile} in its signed manifest")),
    };
    newest_for_a_server(ctl, &rows, &super::release::trusted_pubkeys(), covers)
        .await
        .map_err(|refused| {
            let mut why = super::fleet::no_image(profile);
            if !refused.is_empty() {
                why.push_str(&format!(" (left out: {})", refused.join("; ")));
            }
            out::err(out::REFUSED, why)
        })
}

/// Why there is no image for a new server.
#[derive(Debug)]
pub enum NoImage {
    /// The set-up can never work on this server, whatever the person does there.
    NoneLive(Arch),
    /// There are images for this processor, and each of them failed its check.
    Refused { arch: Arch, why: Vec<String> },
    /// The control database gave no answer, so nobody knows whether there is one.
    NotAsked(azlin_proto::hrana::HranaError),
}

impl std::fmt::Display for NoImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoImage::NoneLive(arch) => write!(
                f,
                "there is no storage image for a server with {} processor yet",
                spoken(*arch)
            ),
            NoImage::Refused { arch, why } => write!(
                f,
                "no storage image for a server with {} processor passes its check: {}",
                spoken(*arch),
                why.join("; ")
            ),
            NoImage::NotAsked(why) => {
                write!(
                    f,
                    "the control database did not say which storage images there are: {why}"
                )
            }
        }
    }
}

impl std::error::Error for NoImage {}

/// The processor with its article, as a sentence says it.
fn spoken(arch: Arch) -> &'static str {
    match arch {
        Arch::X86 => "an x86-64",
        Arch::Arm64 => "an ARM64",
    }
}

/// The image that a new server is set up with: of the live images for its processor the newest that a
/// release key signed, that is approved, and that has all its files. The server itself names its processor
/// (the rescue system's `uname`), before anything is sent to it; a person never chooses. What an image is
/// for is read from its signed name (`generic-arm64-v80`), never from a column of its row.
///
/// # Errors
/// [`NoImage`]. Asked before the first write, so the person hears it before the server is changed.
pub async fn for_processor(ctl: &Ctl, arch: Arch) -> Result<CheckedImage, NoImage> {
    newest_for_processor(ctl, arch, &super::release::trusted_pubkeys()).await
}

/// [`for_processor`] with the release keys that this azctl trusts.
async fn newest_for_processor(
    ctl: &Ctl,
    arch: Arch,
    trusted: &[String],
) -> Result<CheckedImage, NoImage> {
    let line = image_line(arch, arch.baseline());
    let rows = ctl
        .client
        .query(
            "select id, image_slug, version, manifest from images \
             where image_slug = ? and state = 'active'",
            args![line],
        )
        .await
        .map_err(NoImage::NotAsked)?;
    if rows.is_empty() {
        return Err(NoImage::NoneLive(arch));
    }
    let whole = |m: &ImageManifest| match ARTIFACTS.iter().find(|a| m.artifact(a).is_none()) {
        None => Ok(()),
        Some(missing) => Err(format!("has no {missing}")),
    };
    newest_for_a_server(ctl, &rows, trusted, whole)
        .await
        .map_err(|why| NoImage::Refused { arch, why })
}

/// Of the images in `rows` the one with the highest signed version that a server of ours may be set up with
/// and that `fits`; else why each of them was left out.
async fn newest_for_a_server(
    ctl: &Ctl,
    rows: &azlin_proto::hrana::Rows,
    trusted: &[String],
    fits: impl Fn(&ImageManifest) -> Result<(), String>,
) -> Result<CheckedImage, Vec<String>> {
    let mut newest: Option<CheckedImage> = None;
    let mut refused = Vec::new();
    for row in rows.iter() {
        let image = match check_row(ctl, row, Wanted::Server, trusted).await {
            Ok(image) => image,
            Err(why) => {
                refused.push(format!("{why:#}"));
                continue;
            }
        };
        if let Err(why) = fits(&image.manifest) {
            refused.push(format!("{} {} {why}", image.slug(), image.version()));
            continue;
        }
        let key = |i: &CheckedImage| azlin_proto::release::version_key(i.version());
        if newest.as_ref().is_none_or(|n| key(&image) > key(n)) {
            newest = Some(image);
        }
    }
    newest.ok_or(refused)
}

/// The one check of an image row, against the `trusted` release keys.
async fn check_row(
    ctl: &Ctl,
    row: azlin_proto::hrana::Row<'_>,
    wanted: Wanted,
    trusted: &[String],
) -> anyhow::Result<CheckedImage> {
    let (id, slug, version) = (row.i64("id"), row.str("image_slug"), row.str("version"));
    let bytes = row.str("manifest").into_bytes();
    let texts = |sql: &'static str| async move {
        let rows = ctl.client.query(sql, args![id]).await?;
        anyhow::Ok(rows.iter().map(|r| r.str("text")).collect::<Vec<String>>())
    };
    let refuse = |why: String| {
        out::err(
            out::REFUSED,
            format!("{} {}: {why}", visible(&slug), visible(&version)),
        )
    };
    let sigs = texts("select sig as text from image_sigs where image_id = ?").await?;
    let key_id = sigs
        .iter()
        .find_map(|sig| azlin_proto::image::verify_image(trusted, &bytes, sig).ok())
        .ok_or_else(|| {
            refuse("no release key that this azctl knows signed the image's manifest".into())
        })?;
    let manifest = ImageManifest::parse(&bytes).map_err(&refuse)?;
    if manifest.image_slug != slug || manifest.version != version {
        return Err(refuse(format!(
            "the signed manifest in this row is the one of {} {}: somebody else wrote the row",
            manifest.image_slug, manifest.version
        )));
    }
    let floor = ctl
        .seen
        .change(|seen| seen.image(&manifest.image_slug, manifest.floor.as_deref()))
        .await?;
    if let Some(floor) = floor {
        if azlin_proto::release::version_key(&manifest.version).is_none()
            || azlin_proto::release::is_downgrade(&manifest.version, &floor)
        {
            return Err(refuse(format!(
                "it is below {floor}, the lowest version a signed image allows"
            )));
        }
    }
    match (wanted, manifest.channel) {
        (Wanted::File, Channel::Release | Channel::Dev) => {}
        // the servers of the local environment run dev builds, all others release builds, which refuse it
        (Wanted::Server, Channel::Dev) if super::env::Env::of(&ctl.env).is_dev() => {}
        (Wanted::Server, Channel::Dev) => {
            return Err(refuse(
                "it is a dev image, which our servers do not start".into(),
            ));
        }
        (Wanted::Server, Channel::Release) => {
            let approvals =
                texts("select approval_text as text from image_approvals where image_id = ?")
                    .await?;
            approved(&approvals, &bytes, &manifest, &key_id, &approver_lists(ctl).await?).map_err(
                |why| {
                    refuse(format!(
                        "{why}. `azctl image activate {slug} {version} --ask-phone --confirm {version}` asks the phone for a new approval"
                    ))
                },
            )?;
        }
    }
    Ok(CheckedImage { manifest })
}

/// Whether one of the stored `approvals` of the release image `m`, whose manifest was `signed` as this
/// text, still holds, as a server checks it before it installs the image.
fn approved(
    approvals: &[String],
    signed: &[u8],
    m: &ImageManifest,
    kid: &str,
    lists: &[azlin_proto::approval::ListRow],
) -> Result<String, String> {
    let set = azlin_proto::approval::walk_chain(
        None,
        &super::release::approver_anchors(),
        lists,
        &super::release::trusted_pubkeys(),
        m.approvers_min,
    )?;
    let now = azinit::util::now();
    azlin_proto::approval::check_activation(approvals, signed, m, kid, &set, now)
}

/// The file `artifact` (`iso` or `disk`) of a checked image, from the control database into the local
/// cache: every chunk is checked against the signed manifest, and the file in the cache once more on
/// every use.
pub async fn media(ctl: &Ctl, image: &CheckedImage, artifact: &str) -> anyhow::Result<PathBuf> {
    let file = FILES
        .iter()
        .find(|(n, _)| *n == artifact)
        .map(|(_, f)| *f)
        .ok_or_else(|| out::err(out::USAGE, "the media are iso or disk"))?;
    let art = image.artifact(artifact)?;
    let dir = staging(image.slug(), image.version())?.join("media");
    let path = dir.join(file);
    if let Ok(b) = std::fs::read(&path) {
        if Artifact::of(artifact, &b) == *art {
            return Ok(path);
        }
    }
    let body = azlin_proto::image::read_artifact(&ctl.client, image.slug(), image.version(), art)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&path, &body)?;
    Ok(path)
}

// ---- image list: the documents the CLI prints and AzCtl gets typed (`azctl::api::images`) ----
//
// Missing fields read as their default, so a document of another azctl still reads.

/// `image list`: every image in Turso, newest first, and the one being prepared here.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ImagesDoc {
    pub images: Vec<ImageRow>,
    /// The image staged last on this computer (import, reproduce, sign, upload); `None` before
    /// the first import.
    pub prepared: Option<PreparedImage>,
}

/// One image as `image list` shows it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ImageRow {
    pub image_slug: String,
    pub version: String,
    pub arch: String,
    /// The CPU level the userspace was built for (`v1` .. `v4` on x86).
    pub cpu_baseline: String,
    /// `uploaded` | `verified` | `active` | `retired`.
    pub state: String,
    pub kernel_size: i64,
    /// The signing key's id (no personal data).
    pub uploaded_by: String,
    pub uploaded_at: Option<i64>,
    pub verified_at: Option<i64>,
    pub activated_at: Option<i64>,
    pub retired_at: Option<i64>,
    /// The paired phone's approvals of its activation.
    pub approvals: i64,
    /// The hardware profiles it covers (`image_profiles`).
    pub profiles: Vec<String>,
}

/// The image being prepared on this computer, each step read from its staging folder: never a
/// cached verdict.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PreparedImage {
    pub image_slug: String,
    pub version: String,
    /// Its staging folder (`~/.cache/azlin/images/<image_slug>/<version>`).
    pub staging: String,
    /// When its manifest was staged.
    pub imported_at: Option<i64>,
    /// Whether the local build made CI's bytes (`reproduced.json`); `None` before `image
    /// reproduce`.
    pub reproduced: Option<bool>,
    /// `manifest.sig` is there (`image sign`).
    pub signed: bool,
    /// Turso has it (`image upload`).
    pub uploaded: bool,
    /// What it changes against the active image of its line.
    pub differences: Vec<String>,
    /// The checks of its files it fails, by name.
    pub errors: Vec<String>,
}

/// Where every image is staged on this computer.
fn staging_root() -> PathBuf {
    let home = crate::ctx::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".cache/azlin/images")
}

/// The image staged last under `root` (by its manifest's time): its slug, version and folder.
pub fn newest_staged(root: &Path) -> Option<(String, String, PathBuf)> {
    let mut newest: Option<(std::time::SystemTime, String, String, PathBuf)> = None;
    for slug in std::fs::read_dir(root).ok()?.flatten() {
        let Ok(versions) = std::fs::read_dir(slug.path()) else {
            continue;
        };
        for version in versions.flatten() {
            let dir = version.path();
            let Ok(at) = std::fs::metadata(dir.join("manifest.json")).and_then(|m| m.modified())
            else {
                continue;
            };
            if newest.as_ref().is_none_or(|(t, ..)| at > *t) {
                newest = Some((
                    at,
                    slug.file_name().to_string_lossy().into_owned(),
                    version.file_name().to_string_lossy().into_owned(),
                    dir,
                ));
            }
        }
    }
    newest.map(|(_, slug, version, dir)| (slug, version, dir))
}

/// The prepared image staged in `dir`, its steps from the files there; `images` says whether
/// Turso has it, `active` is its line's active manifest (the differences).
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C display only: `signed` in the prepared-image document; false asks for a signature, it releases nothing"
)]
pub fn prepared_of(
    dir: &Path,
    image_slug: &str,
    version: &str,
    images: &[ImageRow],
    active: Option<&ImageManifest>,
) -> PreparedImage {
    let (m, checks) = local_checks(dir, image_slug, version);
    let imported_at = std::fs::metadata(dir.join("manifest.json"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok());
    let reproduced = std::fs::read(dir.join("reproduced.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<Reproduced>>(&b).ok())
        .map(|r| self::reproduced(&r).is_ok());
    PreparedImage {
        image_slug: image_slug.to_string(),
        version: version.to_string(),
        staging: dir.display().to_string(),
        imported_at,
        reproduced,
        signed: dir.join("manifest.sig").is_file(),
        uploaded: images
            .iter()
            .any(|i| i.image_slug == image_slug && i.version == version),
        differences: m
            .as_ref()
            .map(|m| manifest_diff(active, m))
            .unwrap_or_default(),
        errors: checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| c.name.clone())
            .collect(),
    }
}

/// `image list`'s prepared image: the one staged last on this computer, if any.
pub async fn prepared(ctl: &Ctl, images: &[ImageRow]) -> Option<PreparedImage> {
    let (slug, version, dir) = newest_staged(&staging_root())?;
    let active = active_of(ctl, &slug).await;
    Some(prepared_of(&dir, &slug, &version, images, active.as_ref()))
}

/// `image list`: every image, newest first, with its state, approvals and profiles, and the one
/// being prepared here.
pub async fn list_doc(ctl: &Ctl) -> anyhow::Result<ImagesDoc> {
    let images = list(ctl).await?;
    let prepared = prepared(ctl, &images).await;
    Ok(ImagesDoc { images, prepared })
}

/// The images in Turso, newest first, with their state, approvals and profiles.
pub async fn list(ctl: &Ctl) -> anyhow::Result<Vec<ImageRow>> {
    let rows = ctl
        .rows(
            "select i.image_slug, i.version, i.arch, i.cpu_baseline, i.state, i.kernel_size, i.uploaded_by, \
             i.uploaded_at, i.verified_at, i.activated_at, i.retired_at, (select count(*) from image_approvals a \
             where a.image_id = i.id) as approvals, (select group_concat(p.slug, ' ') from image_profiles p \
             where p.image_id = i.id) as profiles from images i order by i.uploaded_at desc",
            vec![],
        )
        .await?;
    let num = |r: &std::collections::BTreeMap<String, String>, k: &str| {
        r.get(k).and_then(|v| v.parse::<i64>().ok())
    };
    Ok(rows
        .iter()
        .map(|r| ImageRow {
            image_slug: r.get("image_slug").cloned().unwrap_or_default(),
            version: r.get("version").cloned().unwrap_or_default(),
            arch: r.get("arch").cloned().unwrap_or_default(),
            cpu_baseline: r.get("cpu_baseline").cloned().unwrap_or_default(),
            state: r.get("state").cloned().unwrap_or_default(),
            kernel_size: num(r, "kernel_size").unwrap_or(0),
            uploaded_by: r.get("uploaded_by").cloned().unwrap_or_default(),
            uploaded_at: num(r, "uploaded_at"),
            verified_at: num(r, "verified_at"),
            activated_at: num(r, "activated_at"),
            retired_at: num(r, "retired_at"),
            approvals: num(r, "approvals").unwrap_or(0),
            profiles: r
                .get("profiles")
                .map(|p| p.split_whitespace().map(String::from).collect())
                .unwrap_or_default(),
        })
        .collect())
}

/// What `image gc` deletes, from `(image_slug, version, state)` of every image and the releases
/// the nodes run or are told to run: of each line, every kernel at or above the lowest release in
/// use, and the newest below it (the rollback target), stay; the ISO and disk image stay only for
/// the newest active image of the line. A retired image whose kernel is no longer kept goes whole.
/// `(target, version)` pairs of `release_blobs` to delete.
pub fn gc_plan(images: &[(String, String, String)], in_use: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lines: std::collections::BTreeSet<&str> = images.iter().map(|i| i.0.as_str()).collect();
    for line in lines {
        let of: Vec<&(String, String, String)> = images.iter().filter(|i| i.0 == line).collect();
        let versions: Vec<String> = of.iter().map(|i| i.1.clone()).collect();
        let go = azlin_proto::release::blobs_to_retire(&versions, in_use);
        let newest_active = of
            .iter()
            .filter(|i| i.2 == "active")
            .filter_map(|i| azlin_proto::release::version_key(&i.1).map(|k| (k, i.1.clone())))
            .max()
            .map(|(_, v)| v);
        for i in &of {
            let kernel_goes = go.contains(&i.1) && i.2 != "active" && i.2 != "verified";
            if kernel_goes {
                out.push((azlin_proto::image::blob_target(line, "kernel"), i.1.clone()));
            }
            if newest_active.as_deref() != Some(i.1.as_str()) && i.2 != "uploaded" {
                for media in ["iso", "disk"] {
                    out.push((azlin_proto::image::blob_target(line, media), i.1.clone()));
                }
            }
        }
    }
    out
}

/// `image retire <slug> <version>`: no node is told to run it, it is not a rollback target; then
/// `retired`, and `image gc` may take its chunks.
pub async fn retire(
    ctl: &Ctl,
    image_slug: &str,
    version: &str,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let mut a = Action::destructive(
        "image retire",
        dry_run,
        format!("retire {image_slug} {version}"),
        Targets::one(Target::new(
            TargetKind::Database,
            format!("image {image_slug} {version} in the control database: retired, its chunks may go with `image gc`"),
        )),
    );
    let wanted: Vec<String> = ctl
        .nodes(None)
        .await?
        .into_iter()
        .filter_map(|n| n.desired_release.clone())
        .collect();
    if wanted.iter().any(|w| w == version) {
        return Err(out::err(
            out::REFUSED,
            format!("a node is told to run {version}"),
        ));
    }
    a.steps
        .push("set the image retired; its chunks go with the next `image gc --apply`".into());
    if dry_run {
        return Ok(a);
    }
    ctl.client
        .execute(
            "update images set state = 'retired', retired_at = ? where image_slug = ? and version = ? and state <> 'retired'",
            args![azinit::util::now(), image_slug, version],
        )
        .await?;
    a.finish(json!({ "state": "retired" }));
    Ok(a)
}

/// `image gc [--apply]`: the chunks [`gc_plan`] names (a dry run unless `--apply`), and chunk sets
/// older than a day with no images row (an interrupted upload).
pub async fn gc(ctl: &Ctl, apply: bool) -> anyhow::Result<Action> {
    let mut a = Action::destructive(
        "image gc",
        !apply,
        "delete the image chunks no node can need",
        Targets::one(Target::own(
            TargetKind::Database,
            "the image chunks in the control database that no image and no node can need",
        )),
    );
    let images: Vec<(String, String, String)> = ctl
        .rows("select image_slug, version, state from images", vec![])
        .await?
        .iter()
        .map(|r| {
            (
                r.get("image_slug").cloned().unwrap_or_default(),
                r.get("version").cloned().unwrap_or_default(),
                r.get("state").cloned().unwrap_or_default(),
            )
        })
        .collect();
    let mut in_use: Vec<String> = ctl
        .statuses()
        .await?
        .into_iter()
        .filter_map(|s| s.release)
        .collect();
    in_use.extend(
        ctl.nodes(None)
            .await?
            .into_iter()
            .filter_map(|n| n.desired_release.clone()),
    );
    let plan = gc_plan(&images, &in_use);
    for (target, version) in &plan {
        a.steps.push(format!("delete {target} {version}"));
    }
    a.details = json!({ "delete": plan.iter().map(|(t, v)| json!({"target": t, "version": v})).collect::<Vec<_>>() });
    if !apply {
        return Ok(a);
    }
    let mut deleted = 0u64;
    for (target, version) in &plan {
        match ctl
            .client
            .execute(
                "delete from release_blobs where target = ? and version = ?",
                args![target.clone(), version.clone()],
            )
            .await
        {
            Ok(n) => deleted += n,
            // the database keeps a verified or active image's chunks (its trigger): say so, go on
            Err(e) => a.warnings.push(format!("{target} {version}: {e}")),
        }
    }
    a.finish(json!({ "rows_deleted": deleted }));
    Ok(a)
}

/// A release image's manifest for the tests.
#[cfg(test)]
pub(super) fn fixture_manifest(version: &str) -> ImageManifest {
    ImageManifest {
        format: azlin_proto::image::FORMAT.into(),
        image_slug: "generic-x86-v1".into(),
        version: version.into(),
        arch: "x86".into(),
        cpu_baseline: "v1".into(),
        commit: "c".into(),
        source_date_epoch: 1,
        inputs: super::build::manifest_inputs(),
        channel: Channel::Release,
        approvers_min: 1,
        trust: None,
        floor: Some("v1.1.0".into()),
        min_from: Some("v1.0.0".into()),
        drivers: vec![],
        firmware: vec![],
        profiles: vec![],
        artifacts: vec![Artifact::of("kernel", b"kernel")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(dir: &Path, kernel: &[u8], mutate: impl FnOnce(&mut ImageManifest)) {
        let mut m = fixture_manifest("v1.2.0");
        m.artifacts = vec![Artifact::of("kernel", kernel)];
        mutate(&mut m);
        std::fs::write(dir.join("kernel"), kernel).unwrap();
        std::fs::write(dir.join("manifest.json"), m.to_bytes()).unwrap();
        let sums = azlin_proto::release::format_sums(&[
            azlin_proto::release::SumEntry {
                sha256: azlin_proto::hex(&azlin_proto::sha256(kernel)),
                file: "kernel".into(),
            },
            azlin_proto::release::SumEntry {
                sha256: azlin_proto::hex(&azlin_proto::sha256(&m.to_bytes())),
                file: "manifest.json".into(),
            },
        ]);
        std::fs::write(dir.join("SHA256SUMS"), sums).unwrap();
    }

    #[test]
    fn an_imported_artifact_is_checked_file_by_file() {
        let d = tempfile::tempdir().unwrap();
        staged(d.path(), b"the kernel", |_| {});
        let (m, checks) = local_checks(d.path(), "generic-x86-v1", "v1.2.0");
        assert!(m.is_some());
        assert!(checks.iter().all(|c| c.ok), "{checks:?}");
        // a kernel swapped after the manifest was written
        std::fs::write(d.path().join("kernel"), b"another kernel").unwrap();
        let (_, checks) = local_checks(d.path(), "generic-x86-v1", "v1.2.0");
        assert!(checks
            .iter()
            .any(|c| !c.ok && c.name.contains("SHA256SUMS")));
        assert!(checks.iter().any(|c| !c.ok && c.name.contains("chunk")));
    }

    #[test]
    fn image_sign_refuses_inputs_that_differ_from_the_commits_pins() {
        let d = tempfile::tempdir().unwrap();
        staged(d.path(), b"k", |m| {
            m.inputs.insert("kernel".into(), "7.2.13 00".into());
        });
        let (_, checks) = local_checks(d.path(), "generic-x86-v1", "v1.2.0");
        let pins = checks.iter().find(|c| c.name.contains("pins")).unwrap();
        assert!(!pins.ok && pins.detail.contains("kernel"), "{pins:?}");
    }

    #[test]
    fn image_sign_refuses_an_artifact_the_local_build_did_not_reproduce() {
        let (local, ci) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        staged(local.path(), b"the kernel", |_| {});
        staged(ci.path(), b"the kernel", |_| {});
        assert_eq!(reproduced(&compare(local.path(), ci.path())), Ok(()));
        staged(ci.path(), b"the kernel, built elsewhere", |_| {});
        let why = reproduced(&compare(local.path(), ci.path())).unwrap_err();
        assert!(
            why.contains("kernel") && why.contains("manifest.json"),
            "{why}"
        );
        std::fs::remove_file(local.path().join("kernel")).unwrap();
        assert!(
            reproduced(&compare(local.path(), ci.path())).is_err(),
            "a file the local build lacks"
        );
    }

    #[test]
    fn image_sign_refuses_a_manifest_whose_commit_is_not_the_tag() {
        // the check names the tag and both commits; without the tag a release is refused
        let m = ImageManifest::parse(&{
            let d = tempfile::tempdir().unwrap();
            staged(d.path(), b"k", |m| m.version = "v99.98.97".into());
            std::fs::read(d.path().join("manifest.json")).unwrap()
        })
        .unwrap();
        assert!(
            tag_check(&m, Ok(None)).is_err(),
            "no tag: a release is refused"
        );
        assert_eq!(m.channel, Channel::Release);
    }

    #[test]
    fn an_image_covering_a_draft_profile_is_not_uploaded() {
        let d = tempfile::tempdir().unwrap();
        let t640 = super::super::profiles::get("t640-x86-v4-xfs12disk").unwrap();
        staged(d.path(), b"k", |m| {
            m.profiles = vec![azlin_proto::image::CoveredProfile {
                slug: t640.slug.clone(),
                devices_sha256: t640.devices_sha256(),
            }]
        });
        let (_, checks) = local_checks(d.path(), "generic-x86-v1", "v1.2.0");
        let drafts = checks.iter().find(|c| c.name.contains("draft")).unwrap();
        assert!(!drafts.ok, "{drafts:?}");
    }

    /// The rows `upload` commits are the image, its profiles and its signature, in that order, and
    /// each passes the database's own rails one by one. That they go in as ONE transaction is the
    /// C2-8 tests' below (this one runs them a statement at a time and cannot see the difference).
    #[test]
    fn the_upload_rows_are_the_row_its_profiles_and_its_signature_in_order() {
        let d = tempfile::tempdir().unwrap();
        staged(d.path(), b"k", |m| {
            m.profiles = vec![azlin_proto::image::CoveredProfile {
                slug: "qemu-x86-v1-virtio".into(),
                devices_sha256: "ab".into(),
            }]
        });
        let bytes = std::fs::read(d.path().join("manifest.json")).unwrap();
        let m = ImageManifest::parse(&bytes).unwrap();
        let stmts = upload_rows(&m, &bytes, "azlin-image-v1 kid sig", "kid", 5);
        assert_eq!(stmts.len(), 3);
        assert!(stmts[0].sql.starts_with("insert into images("));
        assert!(stmts[1].sql.starts_with("insert into image_profiles("));
        assert!(stmts[2].sql.starts_with("insert into image_sigs("));
        // the rows go through the database's own rails
        let db = super::super::image_schema_tests::database();
        super::super::image_schema_tests::profile(&db, "qemu-x86-v1-virtio", "ab", true);
        for s in &stmts {
            let params: Vec<rusqlite::types::Value> = s
                .args
                .iter()
                .map(|v| match v {
                    azlin_proto::hrana::Value::Integer(i) => rusqlite::types::Value::Integer(*i),
                    azlin_proto::hrana::Value::Text(t) => rusqlite::types::Value::Text(t.clone()),
                    azlin_proto::hrana::Value::Null => rusqlite::types::Value::Null,
                    other => rusqlite::types::Value::Text(format!("{other:?}")),
                })
                .collect();
            db.execute(&s.sql, rusqlite::params_from_iter(params))
                .unwrap_or_else(|e| panic!("{e}: {}", s.sql));
        }
    }

    #[test]
    fn gc_keeps_what_runs_and_the_rollback_target_and_the_newest_media() {
        let img = |v: &str, st: &str| ("generic-x86-v1".to_string(), v.to_string(), st.to_string());
        let images = [
            img("v1.0.0", "retired"),
            img("v1.1.0", "retired"),
            img("v1.2.0", "active"),
            img("v1.3.0", "active"),
        ];
        let plan = gc_plan(&images, &["v1.3.0".to_string()]);
        let has = |t: &str, v: &str| {
            plan.iter()
                .any(|(pt, pv)| pt == &format!("generic-x86-v1/{t}") && pv == v)
        };
        assert!(has("kernel", "v1.0.0") && has("kernel", "v1.1.0"));
        assert!(
            !has("kernel", "v1.2.0"),
            "the rollback target and an active image stay"
        );
        assert!(
            !has("kernel", "v1.3.0") && !has("iso", "v1.3.0"),
            "what runs, with its media"
        );
        assert!(has("iso", "v1.2.0"), "older media go");
    }

    #[test]
    fn the_difference_from_the_active_image_names_inputs_profiles_drivers_and_floor() {
        let d = tempfile::tempdir().unwrap();
        staged(d.path(), b"k", |_| {});
        let new =
            ImageManifest::parse(&std::fs::read(d.path().join("manifest.json")).unwrap()).unwrap();
        let mut old = new.clone();
        old.drivers = vec!["tg3".into()];
        old.floor = Some("v1.0.0".into());
        old.inputs.insert("kernel".into(), "7.2.11 aa".into());
        let diff = manifest_diff(Some(&old), &new);
        assert!(diff.iter().any(|x| x.starts_with("input kernel")));
        assert!(diff.iter().any(|x| x == "driver dropped: tg3"));
        assert!(diff.iter().any(|x| x.starts_with("floor")));
        assert_eq!(manifest_diff(None, &new), ["the first image of its line"]);
    }

    /// `image list`'s `prepared`: the image staged last on this computer, each step read from
    /// its staging folder (the reproduction's record, the signature), and whether Turso has it.
    #[test]
    fn the_prepared_image_is_the_one_staged_last_with_its_steps_from_the_files() {
        let root = tempfile::tempdir().unwrap();
        let older = root.path().join("generic-x86-v1").join("v1.1.0");
        let newer = root.path().join("generic-x86-v1").join("v1.2.0");
        std::fs::create_dir_all(&older).unwrap();
        std::fs::create_dir_all(&newer).unwrap();
        staged(&older, b"k1", |m| m.version = "v1.1.0".into());
        staged(&newer, b"k2", |_| {});
        let at = |dir: &Path, secs: u64| {
            std::fs::File::options()
                .write(true)
                .open(dir.join("manifest.json"))
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        at(&older, 1_000_000);
        at(&newer, 2_000_000);
        let (slug, version, dir) = newest_staged(root.path()).expect("two are staged");
        assert_eq!(
            (slug.as_str(), version.as_str()),
            ("generic-x86-v1", "v1.2.0")
        );
        let p = prepared_of(&dir, &slug, &version, &[], None);
        assert_eq!(p.imported_at, Some(2_000_000));
        assert!(!p.signed && !p.uploaded && p.reproduced.is_none(), "{p:?}");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.differences, ["the first image of its line"]);
        // reproduced, signed and uploaded, each from its own evidence
        let same = |f: &str| Reproduced {
            file: f.into(),
            local: Some("a".into()),
            ci: Some("a".into()),
        };
        std::fs::write(
            dir.join("reproduced.json"),
            serde_json::to_vec(&vec![same("kernel"), same("manifest.json")]).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.join("manifest.sig"), "azlin-image-v1 k sig").unwrap();
        let in_turso = ImageRow {
            image_slug: slug.clone(),
            version: version.clone(),
            ..ImageRow::default()
        };
        let p = prepared_of(&dir, &slug, &version, &[in_turso], None);
        assert!(
            p.signed && p.uploaded && p.reproduced == Some(true),
            "{p:?}"
        );
        assert!(
            newest_staged(&root.path().join("nothing")).is_none(),
            "no staging folder: nothing prepared"
        );
    }

    // ---- the image of a new server ------------------------------------------------------------

    /// An image `version` for `arch` with the files `has`, signed with `key`.
    fn dev_image(
        key: &azlin_proto::relkey::ReleaseKey,
        arch: Arch,
        version: &str,
        has: &[&str],
    ) -> (ImageManifest, String) {
        let mut m = fixture_manifest(version);
        m.image_slug = image_line(arch, arch.baseline());
        m.arch = arch.as_str().into();
        m.cpu_baseline = arch.baseline().as_str().into();
        m.channel = Channel::Dev;
        m.artifacts = has.iter().map(|n| Artifact::of(n, b"bytes")).collect();
        let sig = azlin_proto::image::sign_image(key, &m.to_bytes());
        (m, sig)
    }

    /// Puts the signed manifest `m` live in the row of the image that `row` names.
    async fn live(ctl: &Ctl, row: &ImageManifest, m: &ImageManifest, sig: &str) {
        let mut stmts = upload_rows(row, &m.to_bytes(), sig, "kid", 1);
        for change in [
            "state = 'verified', verified_at = 1",
            "state = 'active', activated_at = 1",
        ] {
            stmts.push(azlin_proto::hrana::Stmt::new(
                format!("update images set {change} where image_slug = ? and version = ?"),
                args![row.image_slug.clone(), row.version.clone()],
            ));
        }
        ctl.client.transaction(&stmts).await.unwrap();
    }

    /// A new server gets the newest image for its own processor that is signed and whole, and is told in
    /// the first step when there is none. Whoever can write into the control database cannot give an ARM64
    /// server the image for x86, which would leave it dead: the signed name counts, not the row's.
    #[test]
    fn a_new_server_gets_the_newest_signed_image_for_its_own_processor() {
        let dir = tempfile::tempdir().unwrap();
        let (key, public) = azlin_proto::relkey::fixture(azlin_proto::relkey::Purpose::Test, 3);
        let trusted = [public];
        super::super::schema::tests::with_db_vars(dir.path(), "dev", &[], |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let (m, sig) = dev_image(&key, Arch::X86, "v1.12.0", &ARTIFACTS);
            live(&ctl, &m, &m, &sig).await;
            let none = newest_for_processor(&ctl, Arch::Arm64, &trusted)
                .await
                .unwrap_err();
            assert!(matches!(none, NoImage::NoneLive(Arch::Arm64)), "{none:?}");
            assert_eq!(
                none.to_string(),
                "there is no storage image for a server with an ARM64 processor yet"
            );

            // the image for x86 in a row that says it is for ARM64
            let (x86, sig) = dev_image(&key, Arch::X86, "v1.11.0", &ARTIFACTS);
            let (row, _) = dev_image(&key, Arch::Arm64, "v1.11.0", &ARTIFACTS);
            live(&ctl, &row, &x86, &sig).await;
            let refused = newest_for_processor(&ctl, Arch::Arm64, &trusted)
                .await
                .unwrap_err();
            assert!(
                matches!(&refused, NoImage::Refused { arch: Arch::Arm64, why } if why.len() == 1),
                "{refused:?}"
            );
            assert!(refused.to_string().contains("generic-x86-v1"), "{refused}");

            for version in ["v1.9.0", "v1.10.0"] {
                let (m, sig) = dev_image(&key, Arch::Arm64, version, &ARTIFACTS);
                live(&ctl, &m, &m, &sig).await;
            }
            // newer, but nothing to write onto a disk
            let (m, sig) = dev_image(&key, Arch::Arm64, "v1.13.0", &["kernel"]);
            live(&ctl, &m, &m, &sig).await;
            for (arch, slug, version) in [
                (Arch::Arm64, "generic-arm64-v80", "v1.10.0"),
                (Arch::X86, "generic-x86-v1", "v1.12.0"),
            ] {
                let got = newest_for_processor(&ctl, arch, &trusted).await.unwrap();
                assert_eq!((got.slug(), got.version()), (slug, version));
            }
        });
    }

    // ---- the upload as one transaction (REVIEW28 C2-8) ----------------------------------------

    use super::super::testing::cuts::{every_cut, in_world, Rig};

    /// A staged image covering `qemu-x86-v1-virtio` (a confirmed checked-in profile) under the
    /// device set "ab".
    struct Shelf {
        dir: tempfile::TempDir,
        bytes: Vec<u8>,
        m: ImageManifest,
    }

    fn shelf() -> Shelf {
        let dir = tempfile::tempdir().unwrap();
        staged(dir.path(), b"k", |m| {
            m.profiles = vec![azlin_proto::image::CoveredProfile {
                slug: "qemu-x86-v1-virtio".into(),
                devices_sha256: "ab".into(),
            }]
        });
        let bytes = std::fs::read(dir.path().join("manifest.json")).unwrap();
        let m = ImageManifest::parse(&bytes).unwrap();
        Shelf { dir, bytes, m }
    }

    impl Shelf {
        fn up(&self) -> Upload<'_> {
            Upload {
                image_slug: "generic-x86-v1",
                version: "v1.2.0",
                stage: self.dir.path(),
                manifest: &self.bytes,
                m: &self.m,
                sig: "azlin-image-v1 kid sig",
                kid: "kid",
            }
        }
    }

    /// The profile `slug` in the control database's `hw_profiles`, under the device set `devices`.
    async fn register_row(ctl: &Ctl, slug: &str, devices: &str, confirmed: bool) {
        let at = if confirmed { "2" } else { "null" };
        let sql = format!(
            "insert into hw_profiles(slug, arch, cpu_level, devices, devices_sha256, drivers, file_sha256, source_commit, created_at, confirmed_at) values(?, 'x86', 'v1', 'lines', ?, '[]', 'f', 'c', 1, {at})"
        );
        ctl.client
            .execute(&sql, args![slug, devices])
            .await
            .unwrap();
    }

    async fn rows_in(ctl: &Ctl, table: &str) -> i64 {
        let sql = format!("select count(*) as n from {table}");
        let rows = ctl.client.query(&sql, vec![]).await.unwrap();
        rows.first().map(|r| r.i64("n")).unwrap()
    }

    /// C2-8: a database that refuses the signature row (a planted trigger, as the profile triggers
    /// refuse a profile row) leaves NO `images` row and no profile row: the version is not burned.
    /// The chunk stored before stays for the next run, which goes through.
    #[test]
    fn c2_8_a_refused_signature_row_leaves_no_image_behind() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf();
        super::super::schema::tests::with_db_vars(dir.path(), "trial", &[], |ctl| async move {
            ctl.apply_schema().await.unwrap();
            register_row(&ctl, "qemu-x86-v1-virtio", "ab", true).await;
            let planted = "create trigger refuse_sig before insert on image_sigs begin select raise(abort, 'planted'); end";
            ctl.client.execute(planted, vec![]).await.unwrap();
            let err = store(&ctl, &shelf.up(), false)
                .await
                .expect_err("the signature row is refused");
            let text = format!("{err:#}");
            assert!(text.contains("nothing was written"), "{text}");
            assert_eq!(rows_in(&ctl, "images").await, 0, "no image row");
            assert_eq!(rows_in(&ctl, "image_profiles").await, 0, "no profile row");
            assert_eq!(rows_in(&ctl, "release_blobs").await, 1, "the chunk stays");
            ctl.client
                .execute("drop trigger refuse_sig", vec![])
                .await
                .unwrap();
            store(&ctl, &shelf.up(), false).await.unwrap();
            assert_eq!(rows_in(&ctl, "images").await, 1);
            assert_eq!(rows_in(&ctl, "image_profiles").await, 1);
            assert_eq!(rows_in(&ctl, "image_sigs").await, 1);
        });
    }

    /// C2-8: the profile checks of the database's own triggers are made in the plan, before a
    /// chunk is stored: a profile it does not know, holds under another device set, keeps a draft
    /// or has retired is refused (also under `--dry-run`), and the one it accepts uploads.
    #[test]
    fn c2_8_a_profile_the_database_judges_otherwise_is_refused_in_the_plan() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf();
        super::super::schema::tests::with_db_vars(dir.path(), "trial", &[], |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let refused = async |want: &str| {
                for dry_run in [true, false] {
                    let err = store(&ctl, &shelf.up(), dry_run)
                        .await
                        .expect_err("the profile is refused");
                    let text = format!("{err:#}");
                    assert!(text.contains(want), "dry_run {dry_run}: {text}");
                }
                assert_eq!(rows_in(&ctl, "release_blobs").await, 0, "nothing stored");
                assert_eq!(rows_in(&ctl, "images").await, 0, "{want}");
            };
            refused("is not registered").await;
            register_row(&ctl, "qemu-x86-v1-virtio", "zz", true).await;
            refused("another device set than the control database's").await;
            let draft = "update hw_profiles set devices_sha256 = 'ab', confirmed_at = null";
            ctl.client.execute(draft, vec![]).await.unwrap();
            refused("a draft in the control database").await;
            let retired = "update hw_profiles set confirmed_at = 2, retired_at = 3";
            ctl.client.execute(retired, vec![]).await.unwrap();
            refused("is retired").await;
            let live = "update hw_profiles set retired_at = null";
            ctl.client.execute(live, vec![]).await.unwrap();
            store(&ctl, &shelf.up(), false).await.unwrap();
            assert_eq!(rows_in(&ctl, "images").await, 1);
        });
    }

    /// C2-8: a transaction whose answer was lost landed whole (one image, its profile, its
    /// signature); the error says the rows may be there, and the run again is told they are.
    #[test]
    fn c2_8_a_commit_whose_answer_was_lost_says_the_rows_may_be_there() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = shelf();
        super::super::faulty_db_tests::with_db_faults(
            dir.path(),
            "trial",
            &[],
            std::sync::Arc::new(|_: &str| false),
            super::super::faulty_db_tests::lose_once("insert into images("),
            None,
            |ctl| async move {
                ctl.apply_schema().await.unwrap();
                register_row(&ctl, "qemu-x86-v1-virtio", "ab", true).await;
                let err = store(&ctl, &shelf.up(), false)
                    .await
                    .expect_err("the answer was lost");
                let text = format!("{err:#}");
                assert!(text.contains("the answer was lost"), "{text}");
                assert_eq!(rows_in(&ctl, "images").await, 1);
                assert_eq!(rows_in(&ctl, "image_profiles").await, 1);
                assert_eq!(rows_in(&ctl, "image_sigs").await, 1);
                let again = store(&ctl, &shelf.up(), false)
                    .await
                    .expect_err("it is there already");
                let text = format!("{again:#}");
                assert!(text.contains("in the control database already"), "{text}");
            },
        );
    }

    // the cut matrix: the upload through every request

    struct ImageWorld {
        ctl: Ctl,
        shelf: Shelf,
    }

    async fn image_world(rig: &Rig) -> ImageWorld {
        let ctl = Ctl::with_token(&rig.url, None, "trial");
        ctl.apply_schema().await.unwrap();
        register_row(&ctl, "qemu-x86-v1-virtio", "ab", true).await;
        ImageWorld {
            ctl,
            shelf: shelf(),
        }
    }

    async fn upload_the_image(_: &Rig, w: &ImageWorld) -> Result<(), String> {
        store(&w.ctl, &w.shelf.up(), false)
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
    }

    /// Asked again after a cut: the image there already - the commit had landed - is the end the
    /// first run reached.
    async fn upload_the_image_again(rig: &Rig, w: &ImageWorld) -> Result<(), String> {
        match upload_the_image(rig, w).await {
            Err(e) if e.contains("in the control database already") => Ok(()),
            other => other,
        }
    }

    /// The image rows, its profile rows and its signature rows.
    async fn image_rows(w: &ImageWorld) -> Result<(i64, i64, i64), String> {
        let mut counts = Vec::new();
        for table in ["images", "image_profiles", "image_sigs"] {
            let sql = format!("select count(*) as n from {table}");
            let rows = w.ctl.client.query(&sql, vec![]).await;
            let rows = rows.map_err(|e| e.to_string())?;
            let row = rows.first().ok_or("the count answered no row")?;
            counts.push(row.int("n").map_err(|e| e.to_string())?);
        }
        Ok((counts[0], counts[1], counts[2]))
    }

    /// The image whole or not there: never the image row without its profile row and its
    /// signature (the burned version).
    async fn the_image_is_whole_or_absent(_: &Rig, w: &ImageWorld) -> Result<(), String> {
        match image_rows(w).await? {
            (0, 0, 0) | (1, 1, 1) => Ok(()),
            other => Err(format!("{other:?} (images, profiles, signatures)")),
        }
    }

    async fn image_summary(_: &Rig, w: &ImageWorld) -> String {
        image_rows(w)
            .await
            .map_or_else(|e| format!("unread: {e}"), |r| format!("{r:?}"))
    }

    /// C2-8 through every request: the image is stored whole or not at all whichever request is
    /// failed, lost or never sent, and a run again ends with it.
    #[test]
    fn c2_8_an_upload_is_whole_after_every_cut() {
        in_world(|| async {
            let ran = every_cut(
                "image_upload",
                image_world,
                upload_the_image,
                upload_the_image_again,
                the_image_is_whole_or_absent,
                image_summary,
            )
            .await;
            assert!(ran.runs >= 6, "{ran:?}");
        });
    }

    /// X-DELTA-OPS-CMD-32: the plans of `image retire` and `image gc` name what they destroy (the
    /// old code set `destructive` by hand and listed no target).
    #[test]
    fn x_delta_ops_cmd_32_the_plans_of_a_retire_and_a_gc_name_what_goes() {
        let dir = tempfile::tempdir().unwrap();
        let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
        super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let retired = retire(&ctl, "generic-x86-v1", "v1.0.0", true)
                .await
                .expect("a plan");
            let swept = gc(&ctl, false).await.expect("a plan");
            for (what, plan) in [("retire", &retired), ("gc", &swept)] {
                assert!(plan.is_destructive() && plan.dry_run, "{what}: {plan:?}");
                assert_eq!(plan.targets().len(), 1, "{what}: {:?}", plan.targets());
                assert_eq!(plan.targets()[0].kind, TargetKind::Database, "{what}");
            }
            assert!(
                retired.targets()[0].words.contains("v1.0.0"),
                "{:?}",
                retired.targets()
            );
        });
    }
}
