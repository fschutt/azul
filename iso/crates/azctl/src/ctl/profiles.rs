//! The hardware profiles checked in under `iso/kernel/profiles/`, compiled into azctl: the one list
//! every `--profile` reads, in the help and in the parser alike, and what the image build merges into
//! each arch's kernel. A profile is `<slug>.toml` (azlin_proto::profile) plus `<slug>.config`, its
//! kernel fragment on top of `common.config` and its arch's platform fragment.
//!
//! Adding a server type is a profile file, its fragment, and its line in [`PROFILES`]; the tests
//! below fail until the three agree.

use azlin_proto::args;
use azlin_proto::control::{Node, Site};
use azlin_proto::profile::{Arch, Device, DriverTable, Profile};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::control::Ctl;
use super::out::{self, Action};
use super::signed::Signed;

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
    profile!("dedicated-x86-v3-nvme"),
    profile!("kvm-arm64-v82-virtio"),
    profile!("kvm-x86-v3-virtio"),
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
        anyhow::anyhow!(
            "unknown profile {slug} (the profiles: {})",
            slugs().join(", ")
        )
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
    let mut wanted = Vec::new();
    for slug in &slugs {
        let p = get(slug)?;
        anyhow::ensure!(
            p.arch == arch,
            "profile {slug} is {}, not {}",
            p.arch.as_str(),
            arch.as_str()
        );
        wanted.extend(p.drivers());
        let src = PROFILES
            .iter()
            .find(|s| s.slug == *slug)
            .map(|s| s.fragment)
            .unwrap_or("");
        parts.push((format!("profiles/{slug}.config"), src));
    }
    let (text, seen) = merge_parts(&parts)?;
    wanted.sort();
    wanted.dedup();
    let symbols = drivers()?.symbols_for(&wanted).map_err(|unknown| {
        anyhow::anyhow!(
            "drivers.toml does not know {}: add them with their Kconfig symbols",
            unknown.join(", ")
        )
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

/// The profile a server gets: the one named, else its site's, else what its node row names.
/// Nothing is guessed: without one the command is refused, since a wrong image cannot drive the
/// machine's disks.
pub fn resolve(
    named: Option<&str>,
    site: Option<&Site>,
    node: Option<&Signed<Node>>,
) -> anyhow::Result<String> {
    named
        .map(String::from)
        .or_else(|| site.map(|s| s.profile.clone()))
        .filter(|p| !p.is_empty())
        .or_else(|| node.and_then(|n| n.profile.clone()))
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            out::err(
                out::REFUSED,
                format!(
                    "no hardware profile: name one with --profile ({}), or give the site one \
                     (`azctl site set <site> --profile ...`)",
                    slugs().join(", ")
                ),
            )
        })
}

/// Checks that `slug` is a profile of the control database that is not retired (`profile
/// register` puts it there): a server, site or image never names anything else.
pub async fn require_registered(ctl: &Ctl, slug: &str) -> anyhow::Result<()> {
    let rows = ctl
        .rows(
            "select retired_at from hw_profiles where slug = ?",
            args![slug],
        )
        .await?;
    match rows.first() {
        None => Err(out::err(
            out::REFUSED,
            format!("profile {slug} is not registered: `azctl profile register {slug}` first"),
        )),
        Some(r) if r.get("retired_at").is_some_and(|v| !v.is_empty()) => Err(out::err(
            out::REFUSED,
            format!("profile {slug} is retired: changed hardware gets a new profile"),
        )),
        Some(_) => Ok(()),
    }
}

/// One profile as `profile list` shows it: the checked-in file beside its row in the control
/// database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileView {
    pub slug: String,
    pub arch: String,
    pub cpu_level: String,
    pub draft: bool,
    pub drivers: Vec<String>,
    pub firmware: Vec<String>,
    pub devices_sha256: String,
    /// Whether the control database has the row, confirmed, retired.
    pub registered: bool,
    pub confirmed_at: Option<i64>,
    pub retired_at: Option<i64>,
    /// The row's device hash differs from the file's (the file changed after registering).
    pub differs: bool,
    /// The nodes whose row names this profile.
    pub servers: Vec<String>,
}

/// `profile list`: every checked-in profile with its registration and its servers.
pub async fn list(ctl: &Ctl) -> anyhow::Result<Vec<ProfileView>> {
    let rows = ctl
        .rows(
            "select slug, devices_sha256, confirmed_at, retired_at from hw_profiles",
            vec![],
        )
        .await?;
    let nodes = ctl.nodes(None).await?;
    let mut out = Vec::new();
    for p in all()? {
        let row = rows.iter().find(|r| r.get("slug") == Some(&p.slug));
        let num = |k: &str| {
            row.and_then(|r| r.get(k))
                .and_then(|v| v.parse::<i64>().ok())
        };
        out.push(ProfileView {
            arch: p.arch.as_str().into(),
            cpu_level: p.cpu_level.as_str().into(),
            draft: p.draft,
            drivers: p.drivers(),
            firmware: p.all_firmware(),
            devices_sha256: p.devices_sha256(),
            registered: row.is_some(),
            confirmed_at: num("confirmed_at"),
            retired_at: num("retired_at"),
            differs: row.is_some_and(|r| r.get("devices_sha256") != Some(&p.devices_sha256())),
            servers: nodes
                .iter()
                .filter(|n| n.profile.as_deref() == Some(p.slug.as_str()))
                .map(|n| n.name.clone())
                .collect(),
            slug: p.slug,
        });
    }
    Ok(out)
}

/// The text of `profile list`.
pub fn list_text(v: &[ProfileView]) -> String {
    let mut t = String::new();
    for p in v {
        let state = match (p.registered, p.draft, p.retired_at, p.differs) {
            (false, _, _, _) => "not registered",
            (_, _, Some(_), _) => "retired",
            (_, _, _, true) => "REGISTERED WITH OTHER DEVICES",
            (_, true, _, _) => "draft",
            _ => "confirmed",
        };
        t.push_str(&format!(
            "{:<24} {:<5} {:<4} {:<30} {}  servers: {}\n",
            p.slug,
            p.arch,
            p.cpu_level,
            state,
            p.drivers.join(","),
            if p.servers.is_empty() {
                "-".into()
            } else {
                p.servers.join(", ")
            }
        ));
    }
    t
}

/// What `profile register` writes: the statement for the row of `p` (its file `text`, the
/// commit), and whether an existing row may be replaced. A confirmed row is never replaced by
/// other content: changed hardware is a new slug. A draft row may be corrected (the capture),
/// unless an image covers it (the database's trigger refuses that).
pub fn register_row(
    p: &Profile,
    text: &str,
    commit: &str,
    now: i64,
    existing: Option<(&str, bool)>,
) -> Result<azlin_proto::hrana::Stmt, String> {
    if p.slug.starts_with("generic-") {
        return Err(format!("{}: generic-* names image lines", p.slug));
    }
    if let Some((sha, confirmed)) = existing {
        if confirmed && sha != p.devices_sha256() {
            return Err(format!(
                "{} is registered and confirmed with another device set: changed hardware needs a new \
                 slug, never a reused one",
                p.slug
            ));
        }
        if confirmed && p.draft {
            return Err(format!("{} is confirmed; the file says draft", p.slug));
        }
    }
    let confirmed_at = (!p.draft).then_some(now);
    Ok(azlin_proto::hrana::Stmt::new(
        "insert into hw_profiles(slug, arch, cpu_level, devices, devices_sha256, drivers, firmware, watchdog, \
         boot_args, file_sha256, source_commit, created_at, confirmed_at) values(?,?,?,?,?,?,?,?,?,?,?,?,?) \
         on conflict(slug) do update set arch = excluded.arch, cpu_level = excluded.cpu_level, devices = \
         excluded.devices, devices_sha256 = excluded.devices_sha256, drivers = excluded.drivers, firmware = \
         excluded.firmware, watchdog = excluded.watchdog, boot_args = excluded.boot_args, file_sha256 = \
         excluded.file_sha256, source_commit = excluded.source_commit, confirmed_at = \
         coalesce(hw_profiles.confirmed_at, excluded.confirmed_at)",
        args![
            p.slug.clone(),
            p.arch.as_str(),
            p.cpu_level.as_str(),
            p.devices_canonical(),
            p.devices_sha256(),
            serde_json::to_string(&p.drivers()).unwrap_or_default(),
            serde_json::to_string(&p.all_firmware()).unwrap_or_default(),
            p.watchdog.clone(),
            p.boot_args.clone(),
            azlin_proto::hex(&azlin_proto::sha256(text.as_bytes())),
            commit,
            now,
            confirmed_at
        ],
    ))
}

/// `profile register <slug>... [--dry-run]`: the checked-in profiles into `hw_profiles` (a draft
/// stays unconfirmed; a confirmed one keeps its device set for good).
pub async fn register(ctl: &Ctl, slugs_wanted: &[String], dry_run: bool) -> anyhow::Result<Action> {
    let wanted: Vec<String> = if slugs_wanted.is_empty() {
        slugs().into_iter().map(String::from).collect()
    } else {
        slugs_wanted.to_vec()
    };
    let mut a = Action::new(
        "profile register",
        dry_run,
        format!(
            "register {} profile(s) in the control database",
            wanted.len()
        ),
    );
    let commit = super::build::iso_dir()
        .map(|d| super::build::git_commit(&d))
        .unwrap_or_default();
    let mut done = Vec::new();
    for slug in &wanted {
        let p = get(slug)?;
        let text = PROFILES
            .iter()
            .find(|s| s.slug == slug)
            .map(|s| s.toml)
            .unwrap_or("");
        let row = ctl
            .rows(
                "select devices_sha256, confirmed_at from hw_profiles where slug = ?",
                args![slug.clone()],
            )
            .await?;
        let existing = row.first().map(|r| {
            (
                r.get("devices_sha256").cloned().unwrap_or_default(),
                r.get("confirmed_at").is_some_and(|v| !v.is_empty()),
            )
        });
        let stmt = register_row(
            &p,
            text,
            &commit,
            azinit::util::now(),
            existing.as_ref().map(|(s, c)| (s.as_str(), *c)),
        )
        .map_err(|e| out::err(out::REFUSED, e))?;
        a.steps.push(format!(
            "{slug}: {} {}",
            if existing.is_some() {
                "update"
            } else {
                "insert"
            },
            if p.draft {
                "(draft: no image covering it is uploaded)"
            } else {
                "(confirmed)"
            }
        ));
        if !dry_run {
            ctl.client.execute_many(std::slice::from_ref(&stmt)).await?;
            done.push(slug.clone());
        }
    }
    a.details = json!({ "profiles": wanted });
    if !dry_run {
        a.finish(json!({ "registered": done }));
    }
    Ok(a)
}

/// The profile file a capture (`iso/kernel/probes/capture.sh`) describes: the storage, network
/// and IPMI functions of `lspci -nnk` with their bound drivers and the CPU level of
/// `/proc/cpuinfo`, under `slug`. The roles are guesses for the operator to correct before the
/// review (`data-hba` for storage, `nic-other` for network, `bmc` for IPMI).
pub fn capture_to_profile(capture: &str, slug: &str) -> Result<String, String> {
    let s = azlin_proto::profile::parse_slug(slug)?;
    let section = |name: &str| -> String {
        let mut on = false;
        let mut out = String::new();
        for l in capture.lines() {
            if let Some(h) = l.strip_prefix("== ") {
                on = h.trim() == name;
                continue;
            }
            if on {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    };
    let cpuinfo = section("/proc/cpuinfo");
    let level = azlin_proto::profile::cpu_level_from_cpuinfo(s.arch, &cpuinfo)
        .ok_or("the capture has no /proc/cpuinfo flags")?;
    if let Some(c) = s.cpu {
        if c != level {
            return Err(format!(
                "the slug says {}, the CPU flags say {}",
                c.as_str(),
                level.as_str()
            ));
        }
    }
    let model = cpuinfo.lines().find_map(|l| {
        l.split_once(':')
            .filter(|(k, _)| k.trim() == "model name")
            .map(|(_, v)| v.trim().to_string())
    });
    let devices = lspci_devices(&section("lspci -nnk"));
    if devices.is_empty() {
        return Err("the capture has no storage or network function in lspci -nnk".into());
    }
    let mut t = format!(
        "# Captured with iso/kernel/probes/capture.sh; check every role before the review.\n\
         slug = \"{slug}\"\narch = \"{}\"\ncpu_level = \"{}\"\n",
        s.arch.as_str(),
        level.as_str()
    );
    if let Some(m) = model {
        t.push_str(&format!("cpu_model = {:?}\n", m));
    }
    for d in &devices {
        t.push_str(&format!(
            "\n[[device]]\npci = \"{}\"\n{}class = \"{}\"\ndriver = \"{}\"\nrole = \"{}\"\n",
            d.pci,
            d.subsys
                .as_ref()
                .map(|s| format!("subsys = \"{s}\"\n"))
                .unwrap_or_default(),
            d.class,
            d.driver,
            d.role
        ));
    }
    Profile::parse(&t).map_err(|e| format!("the captured profile does not check: {e}"))?;
    Ok(t)
}

/// The storage (01), network (02) and IPMI (0c07) functions of `lspci -nnk`, with a bound driver.
pub fn lspci_devices(text: &str) -> Vec<Device> {
    let bracket = |l: &str, n: usize| -> Option<String> {
        // the n-th `[....]` group from the end of the line's head (before any `(rev ..)`)
        let groups: Vec<&str> = l
            .split('[')
            .skip(1)
            .filter_map(|g| g.split_once(']').map(|(x, _)| x))
            .collect();
        groups
            .get(groups.len().checked_sub(n + 1)?)
            .map(|g| g.to_string())
    };
    let mut out: Vec<Device> = Vec::new();
    let mut cur: Option<Device> = None;
    let flush = |d: Option<Device>, out: &mut Vec<Device>| {
        if let Some(d) = d.filter(|d| !d.driver.is_empty()) {
            out.push(d);
        }
    };
    for l in text.lines() {
        if !l.starts_with(char::is_whitespace) && !l.trim().is_empty() {
            flush(cur.take(), &mut out);
            let Some((_, rest)) = l.split_once(' ') else {
                continue;
            };
            let (head, _) = rest.split_once(": ").unwrap_or((rest, ""));
            let class = bracket(head, 0).unwrap_or_default();
            let pci = bracket(l.split(" (rev").next().unwrap_or(l), 0).unwrap_or_default();
            let keep = class.starts_with("01") || class.starts_with("02") || class == "0c07";
            if keep && class.len() == 4 && pci.len() == 9 {
                let role = match &class[..2] {
                    "01" => "data-hba",
                    "02" => "nic-other",
                    _ => "bmc",
                };
                cur = Some(Device {
                    pci,
                    subsys: None,
                    class,
                    driver: String::new(),
                    firmware: vec![],
                    role: role.into(),
                });
            }
        } else if let Some(d) = cur.as_mut() {
            let t = l.trim();
            if let Some(sub) = t.strip_prefix("Subsystem:") {
                d.subsys = bracket(sub, 0).filter(|x| x.len() == 9);
            } else if let Some(drv) = t.strip_prefix("Kernel driver in use:") {
                d.driver = drv.trim().to_string();
            }
        }
    }
    flush(cur.take(), &mut out);
    out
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
        assert_eq!(
            files, want,
            "kernel/profiles holds exactly the listed profiles"
        );
        let mut sorted = slugs();
        sorted.sort();
        assert_eq!(sorted, slugs(), "PROFILES is sorted by slug");
        for p in PROFILES {
            let parsed = Profile::parse(p.toml).unwrap_or_else(|e| panic!("{}: {e}", p.slug));
            assert_eq!(parsed.slug, p.slug, "the file's slug is its name");
        }
    }

    /// The decided profiles: the VMs from today's fragments, a rented ARM server as it was read, the
    /// overflow block's KVM virtual servers, the T640 and the rented dedicated servers as drafts until a capture
    /// confirms them.
    #[test]
    fn the_shipped_profiles_are_the_decided_ones_with_the_drafts_marked() {
        let drafts: Vec<(&str, bool)> = all()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    PROFILES.iter().find(|s| s.slug == p.slug).unwrap().slug,
                    p.draft,
                )
            })
            .collect();
        assert_eq!(
            drafts,
            [
                ("dedicated-x86-v3-nvme", true),
                ("kvm-arm64-v82-virtio", false),
                ("kvm-x86-v3-virtio", true),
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
            let merged =
                merged_fragment(arch, &refs).unwrap_or_else(|e| panic!("{}: {e}", arch.as_str()));
            assert!(merged.contains("CONFIG_XFS_FS=y"), "common.config is in");
        }
        let x86: Vec<String> = of_arch(Arch::X86)
            .unwrap()
            .into_iter()
            .map(|p| p.slug)
            .collect();
        let merged = merged_fragment(
            Arch::X86,
            &x86.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .unwrap();
        for want in [
            "CONFIG_SCSI_MPT3SAS=y",
            "CONFIG_TIGON3=y",
            "CONFIG_SATA_AHCI=y",
            "CONFIG_I6300ESB_WDT=y",
            "CONFIG_VT=y",
        ] {
            assert!(
                merged.lines().any(|l| l == want),
                "the x86 image builds {want}"
            );
        }
        assert!(
            merged_fragment(Arch::Arm64, &["t640-x86-v4-xfs12disk"]).is_err(),
            "another arch"
        );
    }

    /// A rented dedicated server comes with one of these cards. The set-up compares the name of the driver that
    /// holds the card there with the names in the image, and stops when it is missing.
    #[test]
    fn the_x86_image_drives_the_network_cards_of_rented_dedicated_servers() {
        let x86 = of_arch(Arch::X86).unwrap();
        let slugs: Vec<&str> = x86.iter().map(|p| p.slug.as_str()).collect();
        let config = merged_fragment(Arch::X86, &slugs).unwrap();
        let built_in = drivers().unwrap().built_in(&config);
        for card in ["igb", "e1000e", "igc", "r8169"] {
            assert!(built_in.iter().any(|d| d == card), "{card}: {built_in:?}");
        }
        // without this option the kernel's config program leaves igc out and says nothing
        assert!(config.lines().any(|l| l == "CONFIG_ETHTOOL_NETLINK=y"));
    }

    /// Every image has a screen by itself: the options stand in the platform's file, not in a profile's.
    /// They came with the profile of the one server that had a screen, and an image without that profile
    /// left the screen dark. With `SYSFB_SIMPLEFB` the drivers here get no picture from the firmware.
    #[test]
    fn every_image_has_a_screen_without_any_profile() {
        let x86 = [
            "VT",
            "VT_CONSOLE",
            "VGA_CONSOLE",
            "FB",
            "FB_EFI",
            "FRAMEBUFFER_CONSOLE",
        ];
        let arm64 = [
            "VT",
            "VT_CONSOLE",
            "DRM",
            "DRM_VIRTIO_GPU",
            "DRM_VIRTIO_GPU_KMS",
            "DRM_FBDEV_EMULATION",
            "DRM_EFIDRM",
            "FRAMEBUFFER_CONSOLE",
        ];
        for (name, platform, wanted) in [
            ("x86", X86_CONFIG, &x86[..]),
            ("arm64", ARM64_CONFIG, &arm64[..]),
        ] {
            let (text, set) = merge_parts(&[
                ("common.config".to_string(), COMMON_CONFIG),
                (name.to_string(), platform),
            ])
            .unwrap();
            for option in wanted {
                assert_eq!(
                    set.get(*option).map(String::as_str),
                    Some("y"),
                    "{name}: {option}"
                );
            }
            // the letters are the kernel's: no program draws on the screen itself
            assert_eq!(
                set.get("FB_DEVICE").map(String::as_str),
                Some("n"),
                "{name}"
            );
            assert!(!text.contains("CONFIG_SYSFB_SIMPLEFB=y"), "{name}");
        }
    }

    /// pstore is in a menu of its own in the kernel's options. Without `MISC_FILESYSTEMS` its two options
    /// have no effect: image/build.sh stops then, so no image could be built, and a kernel's crash would
    /// leave no record.
    #[test]
    fn the_crash_record_has_the_menu_it_is_in() {
        let set = options(COMMON_CONFIG);
        for option in ["MISC_FILESYSTEMS", "PSTORE", "EFI_VARS_PSTORE"] {
            assert!(set.iter().any(|(k, v)| k == option && v == "y"), "{option}");
        }
    }

    #[test]
    fn two_fragments_that_set_one_option_two_ways_are_refused() {
        let same = [
            ("a".to_string(), "CONFIG_VT=y\n"),
            ("b".to_string(), "# c\nCONFIG_VT=y"),
        ];
        let (text, seen) = merge_parts(&same).unwrap();
        assert_eq!(seen.get("VT").map(String::as_str), Some("y"));
        assert!(text.contains("# --- b\n# c\nCONFIG_VT=y\n"), "{text}");
        let clash = [
            ("a".to_string(), "CONFIG_VT=y\n"),
            ("b".to_string(), "CONFIG_VT=n\n"),
        ];
        let why = merge_parts(&clash).unwrap_err().to_string();
        assert!(why.contains("CONFIG_VT is y in a and n in b"), "{why}");
        // the platform fragments leave off what a profile may turn on, so the union cannot conflict
        for (name, f) in [
            ("x86", X86_CONFIG),
            ("arm64", ARM64_CONFIG),
            ("common", COMMON_CONFIG),
        ] {
            for (k, v) in options(f) {
                assert!(
                    !(v == "n" && ["VT", "BLK_DEV_NVME"].contains(&k.as_str())),
                    "{name} turns {k} off"
                );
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

    const CAPTURE: &str = "== lspci -nnk\n\
00:11.5 SATA controller [0106]: Intel Corporation C620 Series Chipset Family SSATA Controller [AHCI mode] [8086:a1d2] (rev 09)\n\
\tSubsystem: Dell C620 Series Chipset Family SSATA Controller [AHCI mode] [1028:0716]\n\
\tKernel driver in use: ahci\n\
02:00.0 Ethernet controller [0200]: Broadcom Inc. and subsidiaries NetXtreme BCM5720 Gigabit Ethernet PCIe [14e4:165f]\n\
\tSubsystem: Dell NetXtreme BCM5720 Gigabit Ethernet PCIe [1028:0716]\n\
\tKernel driver in use: tg3\n\
\tKernel modules: tg3\n\
03:00.0 VGA compatible controller [0300]: Matrox Electronics Systems Ltd. Integrated Matrox G200eW3 Graphics Controller [102b:0536] (rev 04)\n\
\tKernel driver in use: mgag200\n\
18:00.0 Serial Attached SCSI controller [0107]: Broadcom / LSI SAS3008 PCI-Express Fusion-MPT SAS-3 [1000:0097] (rev 02)\n\
\tSubsystem: Dell HBA330 Adapter [1028:1f45]\n\
\tKernel driver in use: mpt3sas\n\
== /proc/cpuinfo\n\
processor\t: 0\n\
model name\t: Intel(R) Xeon(R) Silver 4108 CPU @ 1.80GHz\n\
flags\t\t: fpu cx16 lahf_lm popcnt sse4_1 sse4_2 ssse3 avx avx2 bmi1 bmi2 f16c fma abm movbe xsave avx512f avx512bw avx512cd avx512dq avx512vl\n";

    /// The capture becomes a profile file that checks: the storage and network functions with
    /// their drivers and subsystems, the CPU level from the flags; the VGA function is left out.
    #[test]
    fn a_capture_becomes_a_profile_with_its_disks_nics_and_cpu_level() {
        let text = capture_to_profile(CAPTURE, "t640-x86-v4-xfs12disk").unwrap();
        let p = Profile::parse(&text).unwrap();
        assert!(!p.draft, "a capture is not a draft");
        assert_eq!(p.cpu_level, azlin_proto::profile::CpuLevel::V4);
        assert_eq!(p.drivers(), ["ahci", "mpt3sas", "tg3"]);
        let hba = p.devices.iter().find(|d| d.driver == "mpt3sas").unwrap();
        assert_eq!(
            (hba.pci.as_str(), hba.subsys.as_deref(), hba.class.as_str()),
            ("1000:0097", Some("1028:1f45"), "0107")
        );
        assert!(p.cpu_model.unwrap().contains("Silver 4108"));
        assert!(
            capture_to_profile(CAPTURE, "t640-x86-v3-xfs12disk").is_err(),
            "the flags say v4"
        );
        assert!(
            capture_to_profile(CAPTURE, "T640").is_err(),
            "a slug that does not parse"
        );
    }

    /// A confirmed profile keeps its device set for good; a draft can still be corrected by the
    /// capture; a generic line is no profile.
    #[test]
    fn a_confirmed_profile_is_never_registered_again_with_other_devices() {
        let t640 = get("t640-x86-v4-xfs12disk").unwrap();
        let text = PROFILES.iter().find(|p| p.slug == t640.slug).unwrap().toml;
        assert!(register_row(&t640, text, "c", 1, None).is_ok());
        assert!(
            register_row(&t640, text, "c", 1, Some(("other", false))).is_ok(),
            "a draft is corrected"
        );
        let mut confirmed = t640.clone();
        confirmed.draft = false;
        assert!(register_row(&confirmed, text, "c", 1, Some(("other", true))).is_err());
        assert!(register_row(
            &confirmed,
            text,
            "c",
            1,
            Some((&t640.devices_sha256(), true))
        )
        .is_ok());
    }

    #[test]
    fn site_create_refuses_a_slug_that_is_not_a_profile_and_a_server_without_one_is_refused() {
        use clap::Parser;
        let parse = |args: &[&str]| {
            crate::ctl::Cli::try_parse_from(std::iter::once("azctl").chain(args.iter().copied()))
                .is_ok()
        };
        assert!(!parse(&[
            "site",
            "create",
            "--name",
            "x",
            "--profile",
            "t640-x86-v4-xfs16disk"
        ]));
        assert!(
            !parse(&["server", "add", "--name", "n1", "--dc", "ams1"]),
            "server add needs --profile"
        );
        assert!(parse(&[
            "server",
            "add",
            "--name",
            "n1",
            "--dc",
            "ams1",
            "--profile",
            "t640-x86-v4-xfs12disk"
        ]));
        // nothing named, no site profile, no node profile: refused, never guessed
        assert!(resolve(None, None, None).is_err());
        assert_eq!(
            resolve(Some("qemu-x86-v1-virtio"), None, None).unwrap(),
            "qemu-x86-v1-virtio"
        );
    }

    /// ENTERPRISE27 M42: a kernel panic left nothing for the next boot (no pstore). Every arch's
    /// kernel keeps its crash in the firmware's variable store, which init reads at the next
    /// boot (init/pstore.rs).
    #[test]
    fn m42_every_kernel_keeps_its_crash_for_the_next_boot() {
        for arch in Arch::ALL {
            let slugs: Vec<String> = of_arch(arch).unwrap().into_iter().map(|p| p.slug).collect();
            let refs: Vec<&str> = slugs.iter().map(String::as_str).collect();
            let merged = merged_fragment(arch, &refs).unwrap();
            for want in [
                "CONFIG_PSTORE=y",
                "CONFIG_EFI_VARS_PSTORE=y",
                "CONFIG_EFI=y",
            ] {
                assert!(merged.contains(want), "{}: {want}", arch.as_str());
            }
        }
    }
}
