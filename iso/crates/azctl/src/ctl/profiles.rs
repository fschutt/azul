//! The hardware profiles checked in under `iso/kernel/profiles/`, compiled into azctl: the one list
//! every `--profile` reads, in the help and in the parser alike, and what the image build merges into
//! each arch's kernel. A profile is `<slug>.toml` (azlin_proto::profile) plus `<slug>.config`, its
//! kernel fragment on top of `common.config` and its arch's platform fragment.
//!
//! Adding a server type is a profile file, its fragment, and its line in [`PROFILES`]; the tests
//! below fail until the three agree.

use azlin_proto::profile::{Arch, DriverTable, Profile};

/// One checked-in profile: its slug, its file and its kernel fragment.
pub struct ProfileSource {
    /// The slug, which is also the file name.
    pub slug: &'static str,
    /// `profiles/<slug>.toml`.
    pub toml: &'static str,
    /// `profiles/<slug>.config`.
    pub fragment: &'static str,
}

macro_rules! profile {
    ($slug:literal) => {
        ProfileSource {
            slug: $slug,
            toml: include_str!(concat!("../../../../kernel/profiles/", $slug, ".toml")),
            fragment: include_str!(concat!("../../../../kernel/profiles/", $slug, ".config")),
        }
    };
}

/// Every profile, sorted by slug.
pub const PROFILES: &[ProfileSource] = &[
    profile!("hcloud-x86-v3-virtio"),
    profile!("qemu-arm64-v80-virtio"),
    profile!("qemu-x86-v1-virtio"),
    profile!("t640-x86-v4-xfs12disk"),
];

/// `kernel/drivers.toml`: the drivers a profile may name and their Kconfig symbols.
pub const DRIVERS_TOML: &str = include_str!("../../../../kernel/drivers.toml");
/// `kernel/common.config`: what every image's kernel has.
pub const COMMON_CONFIG: &str = include_str!("../../../../kernel/common.config");
/// `kernel/x86.config` and `kernel/arm64.config`: each arch's platform.
pub const X86_CONFIG: &str = include_str!("../../../../kernel/x86.config");
pub const ARM64_CONFIG: &str = include_str!("../../../../kernel/arm64.config");

/// Every slug, in [`PROFILES`]' order: the values of every `--profile`.
pub fn slugs() -> Vec<&'static str> {
    PROFILES.iter().map(|p| p.slug).collect()
}

/// The values every `--profile` takes, so the help lists exactly what the code accepts.
pub fn slug_parser() -> clap::builder::PossibleValuesParser {
    clap::builder::PossibleValuesParser::new(PROFILES.iter().map(|p| p.slug))
}

/// The checked-in profile `slug`, parsed. An unknown slug names the known ones.
pub fn get(slug: &str) -> anyhow::Result<Profile> {
    let src = PROFILES.iter().find(|p| p.slug == slug).ok_or_else(|| {
        anyhow::anyhow!("unknown profile {slug} (the profiles: {})", slugs().join(", "))
    })?;
    Profile::parse(src.toml).map_err(|e| anyhow::anyhow!(e))
}

/// Every checked-in profile, parsed.
pub fn all() -> anyhow::Result<Vec<Profile>> {
    PROFILES.iter().map(|p| get(p.slug)).collect()
}

/// The checked-in profiles of `arch`, drafts included: the build builds their drivers, but no image
/// covering a draft is uploaded or activated.
pub fn of_arch(arch: Arch) -> anyhow::Result<Vec<Profile>> {
    Ok(all()?.into_iter().filter(|p| p.arch == arch).collect())
}

/// The drivers table.
pub fn drivers() -> anyhow::Result<DriverTable> {
    DriverTable::parse(DRIVERS_TOML).map_err(|e| anyhow::anyhow!(e))
}

/// The platform fragment of `arch`.
pub fn arch_fragment(arch: Arch) -> &'static str {
    match arch {
        Arch::X86 => X86_CONFIG,
        Arch::Arm64 => ARM64_CONFIG,
    }
}

/// `(symbol, value)` of every `CONFIG_` line of a fragment, without the prefix.
pub fn options(fragment: &str) -> Vec<(String, String)> {
    fragment
        .lines()
        .map(str::trim)
        .filter_map(|l| l.strip_prefix("CONFIG_")?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The kernel fragment of the image of `arch` covering `slugs`: `common.config`, the arch's
/// platform, then each profile's fragment in slug order. A symbol set to two different values is
/// an error: one image cannot hold both, which is when profiles need images of their own. Every
/// symbol the profiles' drivers need (drivers.toml) must be `=y` in it.
pub fn merged_fragment(arch: Arch, slugs: &[&str]) -> anyhow::Result<String> {
    let mut slugs: Vec<&str> = slugs.to_vec();
    slugs.sort();
    slugs.dedup();
    let mut parts: Vec<(String, &str)> = vec![
        ("common.config".into(), COMMON_CONFIG),
        (format!("{}.config", arch.as_str()), arch_fragment(arch)),
    ];
    let mut drivers = Vec::new();
    for slug in &slugs {
        let p = get(slug)?;
        anyhow::ensure!(p.arch == arch, "profile {slug} is {}, not {}", p.arch.as_str(), arch.as_str());
        drivers.extend(p.drivers());
        let src = PROFILES.iter().find(|s| s.slug == *slug).map(|s| s.fragment).unwrap_or("");
        parts.push((format!("profiles/{slug}.config"), src));
    }
    let (text, seen) = merge_parts(&parts)?;
    drivers.sort();
    drivers.dedup();
    let symbols = drivers()?.symbols_for(&drivers).map_err(|unknown| {
        anyhow::anyhow!("drivers.toml does not know {}: add them with their Kconfig symbols", unknown.join(", "))
    })?;
    let off: Vec<String> = symbols
        .into_iter()
        .filter(|s| seen.get(s).map(String::as_str) != Some("y"))
        .collect();
    anyhow::ensure!(
        off.is_empty(),
        "the profiles' drivers need CONFIG_{} =y in a fragment of {}",
        off.join(", CONFIG_"),
        arch.as_str()
    );
    Ok(text)
}

/// The fragments `parts` (name, text) one after the other, and the value each symbol takes. A
/// symbol two fragments set to different values is an error naming both.
pub fn merge_parts(
    parts: &[(String, &str)],
) -> anyhow::Result<(String, std::collections::BTreeMap<String, String>)> {
    let mut seen: std::collections::BTreeMap<String, (String, String)> = Default::default();
    let mut text = String::new();
    for (name, fragment) in parts {
        for (k, v) in options(fragment) {
            match seen.get(&k) {
                Some((v0, from)) if *v0 != v => anyhow::bail!(
                    "CONFIG_{k} is {v0} in {from} and {v} in {name}: one image cannot hold both \
                     (give the profiles images of their own)"
                ),
                _ => {
                    seen.insert(k, (v, name.clone()));
                }
            }
        }
        text.push_str(&format!("# --- {name}\n{fragment}"));
        if !fragment.ends_with('\n') {
            text.push('\n');
        }
    }
    Ok((text, seen.into_iter().map(|(k, (v, _))| (k, v)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kernel_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel")
    }

    /// The list is the directory: a profile file without its line in [`PROFILES`] (or the other way
    /// round) would be a server type the help never offers or a slug without a file.
    #[test]
    fn every_profile_file_is_in_the_one_list_and_parses() {
        let mut files: Vec<String> = std::fs::read_dir(kernel_dir().join("profiles"))
            .expect("kernel/profiles")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        files.sort();
        let mut want: Vec<String> = PROFILES
            .iter()
            .flat_map(|p| [format!("{}.config", p.slug), format!("{}.toml", p.slug)])
            .collect();
        want.sort();
        assert_eq!(files, want, "kernel/profiles holds exactly the listed profiles");
        let mut sorted = slugs();
        sorted.sort();
        assert_eq!(sorted, slugs(), "PROFILES is sorted by slug");
        for p in PROFILES {
            let parsed = Profile::parse(p.toml).unwrap_or_else(|e| panic!("{}: {e}", p.slug));
            assert_eq!(parsed.slug, p.slug, "the file's slug is its name");
        }
    }

    /// The decided profiles of 2026-10-21: the VMs from today's fragments, Hetzner Cloud and the
    /// T640 as drafts until a capture confirms them.
    #[test]
    fn the_shipped_profiles_are_the_decided_ones_with_the_drafts_marked() {
        let drafts: Vec<(&str, bool)> = all()
            .unwrap()
            .iter()
            .map(|p| (PROFILES.iter().find(|s| s.slug == p.slug).unwrap().slug, p.draft))
            .collect();
        assert_eq!(
            drafts,
            [
                ("hcloud-x86-v3-virtio", true),
                ("qemu-arm64-v80-virtio", false),
                ("qemu-x86-v1-virtio", false),
                ("t640-x86-v4-xfs12disk", true),
            ]
        );
    }

    /// Each arch's image holds the union of its profiles: every driver they name is in
    /// drivers.toml and built in by the merged fragments, and no option takes two values.
    #[test]
    fn every_arch_merges_its_profiles_into_one_kernel_without_conflicts() {
        for arch in Arch::ALL {
            let slugs: Vec<String> = of_arch(arch).unwrap().into_iter().map(|p| p.slug).collect();
            assert!(!slugs.is_empty(), "{} has profiles", arch.as_str());
            let refs: Vec<&str> = slugs.iter().map(String::as_str).collect();
            let merged = merged_fragment(arch, &refs).unwrap_or_else(|e| panic!("{}: {e}", arch.as_str()));
            assert!(merged.contains("CONFIG_XFS_FS=y"), "common.config is in");
        }
        let x86: Vec<String> = of_arch(Arch::X86).unwrap().into_iter().map(|p| p.slug).collect();
        let merged = merged_fragment(Arch::X86, &x86.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        for want in ["CONFIG_SCSI_MPT3SAS=y", "CONFIG_TIGON3=y", "CONFIG_SATA_AHCI=y", "CONFIG_I6300ESB_WDT=y", "CONFIG_VT=y"] {
            assert!(merged.lines().any(|l| l == want), "the x86 image builds {want}");
        }
        assert!(merged_fragment(Arch::Arm64, &["t640-x86-v4-xfs12disk"]).is_err(), "another arch");
    }

    #[test]
    fn two_fragments_that_set_one_option_two_ways_are_refused() {
        let same = [("a".to_string(), "CONFIG_VT=y\n"), ("b".to_string(), "# c\nCONFIG_VT=y")];
        let (text, seen) = merge_parts(&same).unwrap();
        assert_eq!(seen.get("VT").map(String::as_str), Some("y"));
        assert!(text.contains("# --- b\n# c\nCONFIG_VT=y\n"), "{text}");
        let clash = [("a".to_string(), "CONFIG_VT=y\n"), ("b".to_string(), "CONFIG_VT=n\n")];
        let why = merge_parts(&clash).unwrap_err().to_string();
        assert!(why.contains("CONFIG_VT is y in a and n in b"), "{why}");
        // the platform fragments leave off what a profile may turn on, so the union cannot conflict
        for (name, f) in [("x86", X86_CONFIG), ("arm64", ARM64_CONFIG), ("common", COMMON_CONFIG)] {
            for (k, v) in options(f) {
                assert!(!(v == "n" && ["VT", "BLK_DEV_NVME"].contains(&k.as_str())), "{name} turns {k} off");
            }
        }
    }

    /// The T640 loads its microcode early from the kernel: the profile names the file and the
    /// fragment keeps the firmware loader that allnoconfig turns off.
    #[test]
    fn the_t640_profile_loads_its_microcode_early() {
        let t640 = get("t640-x86-v4-xfs12disk").unwrap();
        assert_eq!(t640.all_firmware(), ["intel-ucode/06-55-04"]);
        let src = PROFILES.iter().find(|p| p.slug == t640.slug).unwrap();
        assert!(options(src.fragment).contains(&("FW_LOADER".into(), "y".into())));
        assert!(!src.fragment.contains("mitigations=off"));
    }
}
