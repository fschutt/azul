//! Release images (`azlin-image-v1`): the manifest the build writes next to an image's kernel, ISO
//! and disk image, its signature by a release key ([`crate::relkey`]), and what a node checks before it installs one.
//!
//! The manifest is produced by the build and signed as stored: CI and the owner's machine produce
//! the same bytes from the same tag (it holds no build time), and nothing re-serialises it before a
//! signature is checked. Its release decisions (`floor`, `min_from`, `approvers_min`) are not build
//! outputs: they come from the release file committed with the tag ([`ReleaseFile`]).
//!
//! A node runs [`check_manifest`] before it fetches the kernel (s3d) and again before
//! `kexec_file_load` (init, which decides): the signature and the channel, the arch, the version
//! against the floors, the CPU level, the drivers of its own disks and NICs, and the kernel's size.
//! [`check_chunk`] and [`check_kernel`] hold every byte to the listed hashes. The phone's approval
//! (check 7) is in `crate::approval`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[cfg(feature = "approvals")]
use crate::keys::KeyError;
use crate::profile::{missing_drivers, parse_image_slug, Arch, CpuLevel, PciFunction};
#[cfg(feature = "approvals")]
use crate::release::handover_allowed;
use crate::release::{is_downgrade, version_key, HandoverFloor, BLOB_CHUNK};

/// The manifest's format and its signature's domain.
pub const FORMAT: &str = "azlin-image-v1";
/// The largest kernel a node stages: `/run` is RAM, and s3d and init share the limit.
pub const KERNEL_CAP: u64 = 64 * 1024 * 1024;
/// The artifacts of an image, by name: the kernel (with its initramfs) is what nodes install, the
/// ISO and the disk image are what new servers boot from.
pub const ARTIFACTS: [&str; 3] = ["kernel", "iso", "disk"];

/// Who made an image: a dev build, or a release build. A release build's node refuses a dev image
/// whatever key signed it, and never installs a release image without a phone's approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Dev,
    Release,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Dev => "dev",
            Channel::Release => "release",
        }
    }
}

/// One profile an image covers, with the device set its manifest was built for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoveredProfile {
    pub slug: String,
    /// `azlin_proto::profile::devices_sha256` of the profile at the build.
    pub devices_sha256: String,
}

/// One file of an image and the SHA-256 of each of its 1 MiB chunks, which are what the control
/// database stores (`release_blobs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// One of [`ARTIFACTS`].
    pub name: String,
    pub size: u64,
    pub sha256: String,
    /// [`BLOB_CHUNK`]: the size of every chunk but the last.
    pub chunk_size: u64,
    pub chunks: Vec<String>,
}

impl Artifact {
    /// The entry of `bytes` as artifact `name`.
    pub fn of(name: &str, bytes: &[u8]) -> Artifact {
        Artifact {
            name: name.to_string(),
            size: bytes.len() as u64,
            sha256: crate::hex(&crate::sha256(bytes)),
            chunk_size: BLOB_CHUNK as u64,
            chunks: bytes
                .chunks(BLOB_CHUNK)
                .map(|c| crate::hex(&crate::sha256(c)))
                .collect(),
        }
    }
}

/// `manifest.json`: everything a node and the owner's review need to know about an image. The
/// field order is the canonical order of the bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageManifest {
    /// [`FORMAT`].
    pub format: String,
    /// `generic-x86-v1` (one image per arch), or a profile slug for a per-class image.
    pub image_slug: String,
    /// An ordered release version for a release image; a dev image may carry a label.
    pub version: String,
    /// `x86` or `arm64`.
    pub arch: String,
    /// The CPU level the image's binaries were built for.
    pub cpu_baseline: String,
    /// The git commit of the tag the image was built from.
    pub commit: String,
    /// The commit's time: every timestamp in the image.
    pub source_date_epoch: i64,
    /// The pinned inputs (`kernel` -> `7.2.12 <sha256>`, `rust` -> `1.99.1`, ...).
    pub inputs: BTreeMap<String, String>,
    pub channel: Channel,
    /// The lowest approver-list `seq` a node running this image accepts (KEYVAULT25 5.5).
    pub approvers_min: u64,
    /// The release keys and approver lists the image was built with. A release image says it
    /// (`azctl image sign` asks for it); a dev image has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<Trust>,
    /// The lowest version that may ever run again on a node that ran this image: a downgrade
    /// permission cannot go below it. None on a dev image without a release file.
    pub floor: Option<String>,
    /// The lowest running version that may hand over to this image directly.
    pub min_from: Option<String>,
    /// The drivers built in (from the kernel's `.config` through `drivers.toml`), sorted.
    pub drivers: Vec<String>,
    /// The firmware built in, `<path> <sha256>`, sorted.
    pub firmware: Vec<String>,
    /// The profiles the image covers, by slug.
    pub profiles: Vec<CoveredProfile>,
    /// The kernel, the ISO and the disk image.
    pub artifacts: Vec<Artifact>,
}

/// What a program trusts when it judges a release: its two release keys and the approver lists it was
/// built with. A signed image says it about itself, so azctl knows before anything is stored or goes
/// live whether the servers that run the image can follow (`Trust::follows` in the module approval).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    /// The current release key and the next, as `AZLIN_RELEASE_PUBKEY` lists them.
    pub release_keys: Vec<String>,
    /// The approver lists of `AZLIN_APPROVERS_ANCHOR`, `<number>:<SHA-256>:<SHA-256 of list 1>`.
    pub approver_lists: Vec<String>,
}

/// `iso/releases/<tag>/release.toml`: the release decisions committed with the tag, which the
/// build copies into the manifest so CI and the owner's rebuild agree.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseFile {
    /// [`ImageManifest::floor`].
    pub floor: String,
    /// [`ImageManifest::min_from`].
    pub min_from: String,
    /// [`ImageManifest::approvers_min`].
    pub approvers_min: u64,
    /// The Raft protocol the release's source speaks ([`crate::raft::PROTOCOL`], C06): `release
    /// prepare` keeps a later release's floor at or above the first release of each protocol.
    /// None in a release file from before the field (protocol 5 or lower).
    #[serde(default)]
    pub protocol: Option<u32>,
}

impl ReleaseFile {
    /// Parses the release file of `version` and checks it against the version: both versions
    /// ordered and not above it, and an approver list of at least the genesis one.
    pub fn parse(text: &str, version: &str) -> Result<ReleaseFile, String> {
        let f: ReleaseFile = toml::from_str(text).map_err(|e| format!("release.toml: {e}"))?;
        if version_key(version).is_none() {
            return Err(format!("{version} is not an ordered release version"));
        }
        for (what, v) in [("floor", &f.floor), ("min_from", &f.min_from)] {
            if version_key(v).is_none() {
                return Err(format!(
                    "release.toml: {what} {v:?} is not an ordered release version"
                ));
            }
            if is_downgrade(version, v) {
                return Err(format!(
                    "release.toml: {what} {v} is above the release {version}"
                ));
            }
        }
        if f.approvers_min < 1 {
            return Err("release.toml: approvers_min is 1 (the genesis list) or higher".into());
        }
        Ok(f)
    }
}

impl ImageManifest {
    /// The canonical bytes: pretty JSON in field order, a final newline. Built once, signed and
    /// stored as they are.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = serde_json::to_vec_pretty(self).unwrap_or_default();
        v.push(b'\n');
        v
    }

    /// Parses stored manifest bytes and checks they are well-formed: the format, an image slug
    /// that agrees with the arch and CPU baseline, every artifact chunked as the store chunks it.
    pub fn parse(bytes: &[u8]) -> Result<ImageManifest, String> {
        let m: ImageManifest =
            serde_json::from_slice(bytes).map_err(|e| format!("manifest: {e}"))?;
        if m.format != FORMAT {
            return Err(format!("manifest: format {:?}, not {FORMAT}", m.format));
        }
        let (arch, cpu) = parse_image_slug(&m.image_slug)?;
        if Some(arch) != Arch::parse(&m.arch) || Some(cpu) != CpuLevel::parse(&m.cpu_baseline) {
            return Err(format!(
                "manifest: {} is not a {} {} image",
                m.image_slug, m.arch, m.cpu_baseline
            ));
        }
        // a version that has no order is above and below nothing, so a check against it says nothing
        let floors = [("floor", &m.floor), ("min_from", &m.min_from)];
        for (name, v) in floors
            .into_iter()
            .filter_map(|(n, v)| Some((n, v.as_ref()?)))
        {
            if m.channel == Channel::Release && version_key(v).is_none() {
                return Err(format!("manifest: {name} {v:?} is not an ordered version"));
            }
        }
        for a in &m.artifacts {
            let want = a.size.div_ceil(BLOB_CHUNK as u64);
            if a.chunk_size != BLOB_CHUNK as u64 || a.chunks.len() as u64 != want {
                return Err(format!(
                    "manifest: artifact {} is not chunked in 1 MiB",
                    a.name
                ));
            }
        }
        Ok(m)
    }

    pub fn artifact(&self, name: &str) -> Option<&Artifact> {
        self.artifacts.iter().find(|a| a.name == name)
    }

    /// The SHA-256 of the exact manifest bytes, which a phone's approval names.
    pub fn sha256_of(bytes: &[u8]) -> String {
        crate::hex(&crate::sha256(bytes))
    }
}

/// What an image signature covers: its domain, then the manifest bytes.
pub fn image_message(manifest: &[u8]) -> Vec<u8> {
    let mut m = format!("{FORMAT}\n").into_bytes();
    m.extend_from_slice(manifest);
    m
}

/// `azlin-image-v1 <key id> <base64 signature>\n` over [`image_message`].
#[cfg(feature = "approvals")]
pub fn sign_image(key: &crate::relkey::ReleaseKey, manifest: &[u8]) -> String {
    format!(
        "{FORMAT} {} {}\n",
        key.key_id(),
        key.sign(&image_message(manifest))
    )
}

/// Verifies an image signature against the trusted release keys; the key id used.
#[cfg(feature = "approvals")]
pub fn verify_image(trusted: &[String], manifest: &[u8], sig: &str) -> Result<String, KeyError> {
    let mut parts = sig.split_whitespace();
    if parts.next() != Some(FORMAT) {
        return Err(KeyError::Encoding);
    }
    let kid = parts.next().ok_or(KeyError::Encoding)?;
    let sig_b64 = parts.next().ok_or(KeyError::Encoding)?;
    if parts.next().is_some() {
        return Err(KeyError::Encoding);
    }
    crate::relkey::verify_by_id(trusted, kid, &image_message(manifest), sig_b64)?;
    Ok(kid.to_string())
}

/// What a node knows about itself when it checks an image.
#[derive(Debug, Clone)]
pub struct NodeView<'a> {
    /// Its own arch (compiled into azinit); None on an arch no image exists for.
    pub arch: Option<Arch>,
    /// Its CPU level from `/proc/cpuinfo`; None when the node stages no kernel (a plain process).
    pub cpu: Option<CpuLevel>,
    /// Its PCI functions; None when the node stages no kernel.
    pub pci: Option<&'a [PciFunction]>,
    /// The release it runs.
    pub running: &'a str,
    /// The highest release it promoted (the ESP's `release-floor`), overridable by a downgrade
    /// permission.
    pub floor: &'a HandoverFloor,
    /// The highest manifest `floor` it has seen (the ESP's `image-floor`): never overridable.
    pub signed_floor: Option<&'a str>,
    /// The operator's downgrade permission for this version, if any.
    pub permission: Option<&'a str>,
    /// A release build: dev images are refused, and approvals are never skipped.
    pub release_build: bool,
}

/// An image that passed [`check_manifest`].
#[derive(Debug, Clone)]
pub struct Checked {
    pub manifest: ImageManifest,
    /// The key whose signature was accepted, which the phone's approval must name.
    pub key_id: String,
}

/// Checks 1 to 6 of a node before it installs an image (the kernel's bytes come later, through
/// [`check_chunk`] and [`check_kernel`]): 1 a release key's signature over the exact bytes, and on
/// a release build the release channel, and a release image never by a test key, in any build; 2 the node's arch; 3 a version the floors allow and a
/// running version not below `min_from`; 4 a CPU baseline the node's CPU runs; 5 every driver bound
/// to the node's disk and NIC controllers built in; 6 a kernel of at most [`KERNEL_CAP`].
#[cfg(feature = "approvals")]
pub fn check_manifest(
    manifest: &[u8],
    sig: &str,
    trusted: &[String],
    view: &NodeView<'_>,
) -> Result<Checked, String> {
    let key_id = verify_image(trusted, manifest, sig).map_err(|e| {
        format!(
            "check 1: the image signature does not verify against this node's release keys ({e})"
        )
    })?;
    let m = ImageManifest::parse(manifest)?;
    if view.release_build && m.channel != Channel::Release {
        return Err(format!(
            "check 1: {} {} is a {} image; a release build installs release images only",
            m.image_slug,
            m.version,
            m.channel.as_str()
        ));
    }
    if m.channel == Channel::Release && crate::relkey::is_test_id(&key_id) {
        return Err(format!(
            "check 1: {} {} is a release image signed with a test key ({key_id})",
            m.image_slug, m.version
        ));
    }
    let Some(arch) = view.arch else {
        return Err("check 2: this node's arch has no images".into());
    };
    if Arch::parse(&m.arch) != Some(arch) {
        return Err(format!(
            "check 2: {} is an {} image, this node is {}",
            m.image_slug,
            m.arch,
            arch.as_str()
        ));
    }
    if m.channel == Channel::Release || view.release_build {
        handover_allowed(
            &m.version,
            view.running,
            view.floor,
            view.permission,
            trusted,
        )
        .map_err(|e| format!("check 3: {e}"))?;
    }
    if let Some(f) = view.signed_floor {
        if version_key(&m.version).is_none() || is_downgrade(&m.version, f) {
            return Err(format!(
                "check 3: {} is below {f}, a floor a signed image set: no permission lifts it",
                m.version
            ));
        }
    }
    if let Some(min) = &m.min_from {
        if version_key(view.running).is_some() && is_downgrade(view.running, min) {
            return Err(format!(
                "check 3: this node runs {}, below {min}: upgrade to {min} first",
                view.running
            ));
        }
    }
    if let (Some(cpu), Some(base)) = (view.cpu, CpuLevel::parse(&m.cpu_baseline)) {
        if !cpu.runs(base) {
            return Err(format!(
                "check 4: the image needs a {} CPU, this one is {}",
                base.as_str(),
                cpu.as_str()
            ));
        }
    }
    if let Some(pci) = view.pci {
        let missing = missing_drivers(pci, &m.drivers);
        if !missing.is_empty() {
            return Err(format!(
                "check 5: the image lacks the drivers of this machine's disks or NICs: {}",
                missing.join(", ")
            ));
        }
    }
    let kernel = m
        .artifact("kernel")
        .ok_or_else(|| "check 6: the manifest lists no kernel".to_string())?;
    if kernel.size > KERNEL_CAP || kernel.size == 0 {
        return Err(format!(
            "check 6: a kernel of {} bytes (at most {KERNEL_CAP})",
            kernel.size
        ));
    }
    Ok(Checked {
        manifest: m,
        key_id,
    })
}

/// Check 6 for one chunk as it arrives: chunk `seq` of `artifact` must have its listed SHA-256,
/// so a wrong chunk is named and the read stops there.
pub fn check_chunk(artifact: &Artifact, seq: usize, bytes: &[u8]) -> Result<(), String> {
    let want = artifact
        .chunks
        .get(seq)
        .ok_or_else(|| format!("{}: chunk {seq} is not in the manifest", artifact.name))?;
    let got = crate::hex(&crate::sha256(bytes));
    if !crate::ct_eq(got.as_bytes(), want.as_bytes()) {
        return Err(format!(
            "{}: chunk {seq} has SHA-256 {got}, the manifest lists {want}",
            artifact.name
        ));
    }
    Ok(())
}

/// Check 6 for the whole kernel: its size and SHA-256 as listed, every chunk too.
pub fn check_kernel(m: &ImageManifest, bytes: &[u8]) -> Result<(), String> {
    let a = m
        .artifact("kernel")
        .ok_or_else(|| "the manifest lists no kernel".to_string())?;
    if bytes.len() as u64 != a.size {
        return Err(format!(
            "kernel: {} bytes, the manifest lists {}",
            bytes.len(),
            a.size
        ));
    }
    for (seq, c) in bytes.chunks(BLOB_CHUNK).enumerate() {
        check_chunk(a, seq, c)?;
    }
    let got = crate::hex(&crate::sha256(bytes));
    if !crate::ct_eq(got.as_bytes(), a.sha256.as_bytes()) {
        return Err(format!(
            "kernel: SHA-256 {got}, the manifest lists {}",
            a.sha256
        ));
    }
    Ok(())
}

/// The `release_blobs` target of an image's artifact: `<image_slug>/<artifact>`.
pub fn blob_target(image_slug: &str, artifact: &str) -> String {
    format!("{image_slug}/{artifact}")
}

/// The bytes of `artifact` of image `image_slug` at `version` from the control database: two rows
/// per query, each chunk held to its listed hash as it arrives, so a wrong chunk is named and the
/// read stops; never more than the listed size, at most [`KERNEL_CAP`] for a kernel.
pub async fn read_artifact<H: crate::hrana::HttpPost>(
    c: &crate::hrana::Client<H>,
    image_slug: &str,
    version: &str,
    artifact: &Artifact,
) -> Result<Vec<u8>, String> {
    use crate::release::BLOB_ROWS_PER_READ;
    if artifact.name == "kernel" && artifact.size > KERNEL_CAP {
        return Err(format!(
            "a kernel of {} bytes (at most {KERNEL_CAP})",
            artifact.size
        ));
    }
    let target = blob_target(image_slug, &artifact.name);
    let mut out: Vec<u8> = Vec::new();
    let mut next: i64 = 0;
    loop {
        let rows = c
            .query(
                &format!(
                    "select seq, bytes from release_blobs where version = ? and target = ? and \
                     seq >= ? order by seq limit {BLOB_ROWS_PER_READ}"
                ),
                crate::args![version, target.clone(), next],
            )
            .await
            .map_err(|e| format!("release_blobs: {e}"))?;
        for r in rows.iter() {
            if r.i64("seq") != next {
                return Err(format!("{target} {version}: chunk {next} is missing"));
            }
            let bytes = r.blob("bytes");
            check_chunk(artifact, next as usize, &bytes).map_err(|e| format!("{version}: {e}"))?;
            out.extend_from_slice(&bytes);
            next += 1;
        }
        if rows.len() < BLOB_ROWS_PER_READ {
            break;
        }
    }
    if out.len() as u64 != artifact.size || out.is_empty() {
        return Err(format!(
            "{target} {version}: {} bytes stored, the manifest lists {}",
            out.len(),
            artifact.size
        ));
    }
    Ok(out)
}

/// The image a node installs from the active images of its profile and arch: the one at its
/// desired version. None is an error naming both; nothing falls back to another version or
/// source.
pub fn pick_image<'a, T>(
    active: &'a [T],
    version_of: impl Fn(&T) -> &str,
    desired: &str,
    profile: &str,
) -> Result<&'a T, String> {
    active
        .iter()
        .find(|r| version_of(r) == desired)
        .ok_or_else(|| {
            format!("no active image for profile {profile} at {desired}: nothing is installed")
        })
}

/// The floor a node keeps after it promoted image `m`: the higher of what it held and the
/// manifest's own.
pub fn next_signed_floor(held: Option<&str>, m: &ImageManifest) -> Option<String> {
    match (held, m.floor.as_deref()) {
        (Some(h), Some(f)) if is_downgrade(h, f) => Some(f.to_string()),
        (Some(h), _) => Some(h.to_string()),
        (None, f) => f.map(String::from),
    }
}

#[cfg(all(test, feature = "approvals"))]
mod tests {
    use super::*;
    use crate::relkey::{key_id, Purpose, ReleaseKey};

    fn manifest(version: &str, channel: Channel) -> ImageManifest {
        let kernel: Vec<u8> = (0..(BLOB_CHUNK * 2 + 10))
            .map(|i| (i % 253) as u8)
            .collect();
        ImageManifest {
            format: FORMAT.into(),
            image_slug: "generic-x86-v1".into(),
            version: version.into(),
            arch: "x86".into(),
            cpu_baseline: "v1".into(),
            commit: "c0ffee".into(),
            source_date_epoch: 1_792_237_172,
            inputs: [("kernel".to_string(), "7.2.12 bb18".to_string())].into(),
            channel,
            approvers_min: 1,
            trust: None,
            floor: Some("v1.1.0".into()),
            min_from: Some("v1.0.0".into()),
            drivers: vec!["mpt3sas".into(), "tg3".into(), "virtio-pci".into()],
            firmware: vec![],
            profiles: vec![CoveredProfile {
                slug: "qemu-x86-v1-virtio".into(),
                devices_sha256: "ab".repeat(32),
            }],
            artifacts: vec![Artifact::of("kernel", &kernel)],
        }
    }

    fn key(n: u8) -> (ReleaseKey, String) {
        crate::relkey::fixture(Purpose::Release, n)
    }

    /// A key of the suites and the local environment signs dev images, on a dev build only. It
    /// never signs a release image, in no build, whoever trusts it.
    #[test]
    fn a_test_key_never_signs_a_release_image() {
        let (k, pk) = crate::relkey::fixture(Purpose::Test, 3);
        let trusted = std::slice::from_ref(&pk);
        let floor = HandoverFloor::Open;
        let mut dev_view = view(&floor);
        dev_view.release_build = false;
        let release = manifest("v1.2.0", Channel::Release).to_bytes();
        let sig = sign_image(&k, &release);
        for v in [&dev_view, &view(&floor)] {
            let why = check_manifest(&release, &sig, trusted, v).unwrap_err();
            assert!(why.contains("signed with a test key"), "{why}");
        }
        let dev = manifest("v1.2.0", Channel::Dev).to_bytes();
        let sig = sign_image(&k, &dev);
        assert!(check_manifest(&dev, &sig, trusted, &dev_view).is_ok());
        assert!(check_manifest(&dev, &sig, trusted, &view(&floor)).is_err());
        // what a release build trusts of a list that names the key: nothing
        assert!(crate::relkey::release_only(vec![pk]).is_empty());
    }

    /// The rotation: the image that carries the next pair is signed with the current key, the
    /// image after it with the next one, and then the old key signs nothing any more.
    #[test]
    fn a_rotation_leaves_no_node_behind_and_ends_the_old_key() {
        let ((old, old_pk), (next, next_pk), (new, new_pk)) = (key(1), key(2), key(3));
        let floor = HandoverFloor::Open;
        let image = |v: &str, k: &ReleaseKey| {
            let bytes = manifest(v, Channel::Release).to_bytes();
            let sig = sign_image(k, &bytes);
            (bytes, sig)
        };
        let before = [old_pk, next_pk.clone()];
        let after = [next_pk, new_pk];
        let takes = |trusted: &[String], (bytes, sig): (Vec<u8>, String)| {
            check_manifest(&bytes, &sig, trusted, &view(&floor)).is_ok()
        };
        assert!(
            takes(&before, image("v1.2.0", &old)),
            "the image that carries the new pair"
        );
        assert!(takes(&after, image("v1.3.0", &next)));
        assert!(!takes(&after, image("v1.3.0", &old)), "the old key is over");
        // a node that skipped the image with the new pair still takes the next key's image
        assert!(takes(&before, image("v1.3.0", &next)));
        assert!(!takes(&before, image("v1.3.0", &new)));
    }

    fn view<'a>(floor: &'a HandoverFloor) -> NodeView<'a> {
        NodeView {
            arch: Some(Arch::X86),
            cpu: Some(CpuLevel::V3),
            pci: None,
            running: "v1.1.0",
            floor,
            signed_floor: None,
            permission: None,
            release_build: true,
        }
    }

    /// CI and the owner's machine must produce the same bytes: the manifest carries no build
    /// time, and its bytes are a pure function of its fields.
    #[test]
    fn two_builds_of_the_same_tag_write_the_same_manifest_bytes() {
        let a = manifest("v1.2.0", Channel::Release).to_bytes();
        let b = manifest("v1.2.0", Channel::Release).to_bytes();
        assert_eq!(a, b);
        assert!(a.ends_with(b"\n"));
        let back = ImageManifest::parse(&a).unwrap();
        assert_eq!(back.to_bytes(), a, "parse and write are inverse");
        let text = String::from_utf8(a).unwrap();
        assert!(!text.contains("built_at"), "no build time");
        assert!(text.find("\"format\"").unwrap() < text.find("\"artifacts\"").unwrap());
        assert!(
            ImageManifest::parse(text.replace("azlin-image-v1", "azlin-image-v2").as_bytes())
                .is_err()
        );
        assert!(ImageManifest::parse(
            text.replace("\"arch\": \"x86\"", "\"arch\": \"arm64\"")
                .as_bytes()
        )
        .is_err());
    }

    #[test]
    fn a_release_manifest_names_ordered_versions_only() {
        for (floor, min_from) in [("latest", "v1.0.0"), ("v1.0.0", "v1.0.0\nmanifest  ab")] {
            let mut m = manifest("v1.2.0", Channel::Release);
            m.floor = Some(floor.into());
            m.min_from = Some(min_from.into());
            assert!(
                ImageManifest::parse(&m.to_bytes()).is_err(),
                "{floor:?} {min_from:?}"
            );
        }
    }

    #[test]
    fn an_image_signature_is_not_a_release_or_downgrade_signature() {
        let (k, pk) = key(3);
        let bytes = manifest("v1.2.0", Channel::Release).to_bytes();
        let sig = sign_image(&k, &bytes);
        assert!(sig.starts_with("azlin-image-v1 "));
        assert_eq!(
            verify_image(std::slice::from_ref(&pk), &bytes, &sig).ok(),
            Some(key_id(&pk))
        );
        let mut other = bytes.clone();
        other[10] ^= 1;
        assert!(verify_image(std::slice::from_ref(&pk), &other, &sig).is_err());
        // the same key over the same bytes in another domain does not pass
        let downgrade = crate::release::sign_downgrade(&k, "v1.2.0");
        assert!(verify_image(std::slice::from_ref(&pk), &bytes, &downgrade).is_err());
        assert!(
            crate::release::verify_downgrade(std::slice::from_ref(&pk), "v1.2.0", &sig).is_err()
        );
        let (_, stranger) = key(4);
        assert!(verify_image(&[stranger], &bytes, &sig).is_err());
    }

    #[test]
    fn the_release_decisions_come_from_the_release_file() {
        let f = ReleaseFile::parse(
            "floor = \"v1.1.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\n",
            "v1.2.0",
        )
        .unwrap();
        assert_eq!(
            (f.floor.as_str(), f.min_from.as_str(), f.approvers_min),
            ("v1.1.0", "v1.0.0", 1)
        );
        for bad in [
            "floor = \"v1.3.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\n",
            "floor = \"v1.1.0\"\nmin_from = \"v-x\"\napprovers_min = 1\n",
            "floor = \"v1.1.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 0\n",
            "floor = \"v1.1.0\"\nmin_from = \"v1.0.0\"\napprovers_min = 1\nbuilt_at = 3\n",
        ] {
            assert!(ReleaseFile::parse(bad, "v1.2.0").is_err(), "{bad}");
        }
        assert!(ReleaseFile::parse(
            "floor = \"v1\"\nmin_from = \"v1\"\napprovers_min = 1\n",
            "v-dev"
        )
        .is_err());
    }

    #[test]
    fn a_release_build_refuses_a_dev_manifest_whatever_signed_it() {
        let (k, pk) = key(3);
        let floor = HandoverFloor::Open;
        let dev = manifest("v1.2.0", Channel::Dev).to_bytes();
        let why = check_manifest(
            &dev,
            &sign_image(&k, &dev),
            std::slice::from_ref(&pk),
            &view(&floor),
        )
        .unwrap_err();
        assert!(why.starts_with("check 1"), "{why}");
        let mut dev_view = view(&floor);
        dev_view.release_build = false;
        assert!(
            check_manifest(&dev, &sign_image(&k, &dev), &[pk], &dev_view).is_ok(),
            "a dev build takes it"
        );
    }

    /// There is an image for each of the two processors, both of one release and signed with one key. A node
    /// takes the one for its own processor and refuses the other, in both directions.
    #[test]
    fn a_node_refuses_the_image_for_the_other_processor() {
        let (k, pk) = key(3);
        let trusted = std::slice::from_ref(&pk);
        let floor = HandoverFloor::Open;
        for image in Arch::ALL {
            let mut m = manifest("v1.2.0", Channel::Release);
            m.image_slug = crate::profile::image_line(image, image.baseline());
            m.arch = image.as_str().into();
            m.cpu_baseline = image.baseline().as_str().into();
            let bytes = m.to_bytes();
            let sig = sign_image(&k, &bytes);
            let judged_by = |arch: Option<Arch>| {
                let mut v = view(&floor);
                v.arch = arch;
                v.cpu = arch.map(Arch::baseline);
                check_manifest(&bytes, &sig, trusted, &v)
            };
            for node in Arch::ALL {
                match judged_by(Some(node)) {
                    Ok(taken) => {
                        assert_eq!((node, taken.manifest.arch.as_str()), (image, node.as_str()))
                    }
                    Err(why) => assert!(node != image && why.starts_with("check 2"), "{why}"),
                }
            }
            assert!(judged_by(None).is_err(), "a processor without images");
        }
    }

    #[test]
    fn init_refuses_a_cpu_baseline_above_its_own_cpu() {
        let (k, pk) = key(3);
        let floor = HandoverFloor::Open;
        let mut m = manifest("v1.2.0", Channel::Release);
        m.image_slug = "generic-x86-v4".into();
        m.cpu_baseline = "v4".into();
        let bytes = m.to_bytes();
        let why =
            check_manifest(&bytes, &sign_image(&k, &bytes), &[pk], &view(&floor)).unwrap_err();
        assert!(why.starts_with("check 4"), "{why}");
    }

    #[test]
    fn init_refuses_an_image_without_the_driver_of_its_own_disk_controller() {
        let (k, pk) = key(3);
        let floor = HandoverFloor::Open;
        let bytes = manifest("v1.2.0", Channel::Release).to_bytes();
        let sig = sign_image(&k, &bytes);
        let pci = [
            PciFunction {
                class: "0x010400".into(),
                driver: Some("megaraid_sas".into()),
            },
            PciFunction {
                class: "0x020000".into(),
                driver: Some("tg3".into()),
            },
        ];
        let mut v = view(&floor);
        v.pci = Some(&pci);
        let why = check_manifest(&bytes, &sig, std::slice::from_ref(&pk), &v).unwrap_err();
        assert!(
            why.starts_with("check 5") && why.contains("megaraid_sas"),
            "{why}"
        );
        let ok = [PciFunction {
            class: "0x010700".into(),
            driver: Some("mpt3sas".into()),
        }];
        v.pci = Some(&ok);
        assert!(check_manifest(&bytes, &sig, &[pk], &v).is_ok());
    }

    #[test]
    fn a_downgrade_permission_below_a_signed_floor_is_refused() {
        let (k, pk) = key(3);
        let floor = HandoverFloor::Open;
        let bytes = manifest("v1.2.0", Channel::Release).to_bytes();
        let sig = sign_image(&k, &bytes);
        let permission = crate::release::sign_downgrade(&k, "v1.2.0");
        let mut v = view(&floor);
        v.running = "v1.3.0";
        assert!(check_manifest(&bytes, &sig, std::slice::from_ref(&pk), &v)
            .unwrap_err()
            .starts_with("check 3"));
        v.permission = Some(&permission);
        assert!(
            check_manifest(&bytes, &sig, std::slice::from_ref(&pk), &v).is_ok(),
            "the permission allows v1.2.0"
        );
        v.signed_floor = Some("v1.2.5");
        let why = check_manifest(&bytes, &sig, &[pk], &v).unwrap_err();
        assert!(why.contains("no permission lifts it"), "{why}");
        let m = manifest("v1.2.0", Channel::Release);
        assert_eq!(
            next_signed_floor(Some("v1.0.0"), &m).as_deref(),
            Some("v1.1.0")
        );
        assert_eq!(
            next_signed_floor(Some("v1.5.0"), &m).as_deref(),
            Some("v1.5.0")
        );
        assert_eq!(next_signed_floor(None, &m).as_deref(), Some("v1.1.0"));
    }

    #[test]
    fn a_node_below_min_from_does_not_hand_over() {
        let (k, pk) = key(3);
        let floor = HandoverFloor::Open;
        let bytes = manifest("v1.2.0", Channel::Release).to_bytes();
        let mut v = view(&floor);
        v.running = "v0.9.0";
        let why = check_manifest(&bytes, &sign_image(&k, &bytes), &[pk], &v).unwrap_err();
        assert!(why.contains("upgrade to v1.0.0 first"), "{why}");
    }

    #[test]
    fn a_node_takes_the_active_image_of_its_profile_at_its_desired_version() {
        let active = [(1, "v1.1.0"), (2, "v1.2.0")];
        let got = pick_image(&active, |r| r.1, "v1.2.0", "qemu-x86-v1-virtio").unwrap();
        assert_eq!(got.0, 2);
    }

    #[test]
    fn a_node_with_no_active_image_for_its_profile_installs_nothing() {
        let none: [(i64, &str); 0] = [];
        let why = pick_image(&none, |r| r.1, "v1.2.0", "t640-x86-v4-xfs12disk").unwrap_err();
        assert!(
            why.contains("t640-x86-v4-xfs12disk") && why.contains("v1.2.0"),
            "{why}"
        );
        let other = [(1, "v1.1.0")];
        assert!(
            pick_image(&other, |r| r.1, "v1.2.0", "p").is_err(),
            "no other version instead"
        );
    }

    /// The store the node reads: `release_blobs` rows, answered as sqld answers Hrana.
    #[cfg(not(target_family = "wasm"))]
    #[derive(Default, Clone)]
    struct Blobs(std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<i64, Vec<u8>>>>);

    #[cfg(not(target_family = "wasm"))]
    impl crate::hrana::HttpPost for Blobs {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
        > {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let mut results = Vec::new();
            for r in v["requests"].as_array().unwrap() {
                if r["type"] != "execute" {
                    results.push(serde_json::json!({"type": "ok", "response": {"type": "close"}}));
                    continue;
                }
                let from: i64 = r["stmt"]["args"][2]["value"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                let rows: Vec<serde_json::Value> = self
                    .0
                    .lock()
                    .unwrap()
                    .range(from..)
                    .take(crate::release::BLOB_ROWS_PER_READ)
                    .map(|(seq, b)| {
                        serde_json::json!([
                            {"type": "integer", "value": seq.to_string()},
                            {"type": "blob", "base64": crate::b64(b)}
                        ])
                    })
                    .collect();
                let result =
                    serde_json::json!({"cols": [{"name": "seq"}, {"name": "bytes"}], "rows": rows});
                results.push(serde_json::json!({"type": "ok", "response": {"type": "execute", "result": result}}));
            }
            let body = serde_json::to_vec(&serde_json::json!({ "results": results })).unwrap();
            Box::pin(async move { Ok((200, body)) })
        }
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn the_node_reads_the_kernel_chunk_by_chunk_and_stops_at_a_wrong_one() {
        let kernel: Vec<u8> = (0..(BLOB_CHUNK * 2 + 10))
            .map(|i| (i % 253) as u8)
            .collect();
        let a = Artifact::of("kernel", &kernel);
        let store = Blobs::default();
        for (i, c) in kernel.chunks(BLOB_CHUNK).enumerate() {
            store.0.lock().unwrap().insert(i as i64, c.to_vec());
        }
        let c = crate::hrana::Client::new(store.clone(), "http://127.0.0.1:1", None);
        let back = crate::hrana::ready(read_artifact(&c, "generic-x86-v1", "v1.2.0", &a)).unwrap();
        assert_eq!(back, kernel);
        store.0.lock().unwrap().insert(1, vec![0; BLOB_CHUNK]);
        let why =
            crate::hrana::ready(read_artifact(&c, "generic-x86-v1", "v1.2.0", &a)).unwrap_err();
        assert!(why.contains("chunk 1"), "{why}");
        store.0.lock().unwrap().remove(&1);
        assert!(
            crate::hrana::ready(read_artifact(&c, "generic-x86-v1", "v1.2.0", &a)).is_err(),
            "a gap"
        );
        assert_eq!(
            blob_target("generic-x86-v1", "kernel"),
            "generic-x86-v1/kernel"
        );
    }

    #[test]
    fn a_wrong_chunk_is_named_and_the_read_stops() {
        let m = manifest("v1.2.0", Channel::Release);
        let kernel: Vec<u8> = (0..(BLOB_CHUNK * 2 + 10))
            .map(|i| (i % 253) as u8)
            .collect();
        assert_eq!(check_kernel(&m, &kernel), Ok(()));
        let a = m.artifact("kernel").unwrap();
        let chunks: Vec<&[u8]> = kernel.chunks(BLOB_CHUNK).collect();
        assert_eq!(check_chunk(a, 1, chunks[1]), Ok(()));
        let why = check_chunk(a, 1, chunks[0]).unwrap_err();
        assert!(why.contains("chunk 1"), "{why}");
        assert!(check_chunk(a, 3, chunks[0]).is_err(), "past the end");
        let mut bad = kernel.clone();
        bad[BLOB_CHUNK + 5] ^= 1;
        assert!(check_kernel(&m, &bad).unwrap_err().contains("chunk 1"));
        assert!(
            check_kernel(&m, &kernel[..BLOB_CHUNK]).is_err(),
            "a short kernel"
        );
    }
}
