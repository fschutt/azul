//! Hardware profiles: one server model as it was found on the real machine. A profile decides the
//! arch, the highest CPU level an image for it may require, the drivers (and firmware) its kernel
//! must have built in, the watchdog and the boot loader's extra arguments. It lives in git as
//! `iso/kernel/profiles/<slug>.toml` and is mirrored into the control database's `hw_profiles`.
//!
//! A slug names a profile for good: `<model>-<arch>[-<cpu>]-<storage>`, lower-case letters and
//! digits, at most 40 characters ([`parse_slug`]). Changed hardware gets a new slug, so a slug an
//! image was ever built for always means the same device set ([`devices_sha256`]).
//!
//! An image covers profiles by arch: one image per arch carries the union of the drivers of every
//! profile of that arch. A node refuses an image that cannot drive the disks and NICs it boots
//! with ([`missing_drivers`]), whatever the profile names say.

use std::collections::BTreeMap;

use serde::Deserialize;

/// The longest slug: it is a primary key, a file name and part of every image's manifest.
pub const SLUG_MAX: usize = 40;
/// The longest model or storage part of a slug.
pub const PART_MAX: usize = 16;
/// Model words a profile may not use: `generic-<arch>-<cpu>` names an image line, and the other
/// two read like wildcards.
pub const RESERVED_MODELS: [&str; 3] = ["generic", "any", "none"];

/// The two architectures the node runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Arch {
    /// x86-64.
    X86,
    /// AArch64.
    Arm64,
}

impl Arch {
    pub const ALL: [Arch; 2] = [Arch::X86, Arch::Arm64];

    pub fn parse(s: &str) -> Option<Arch> {
        match s {
            "x86" => Some(Arch::X86),
            "arm64" => Some(Arch::Arm64),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Arch::X86 => "x86",
            Arch::Arm64 => "arm64",
        }
    }

    /// The arch this binary was built for, which a node compares an image's against. None on any
    /// other: such a build installs no image.
    pub fn of_this_build() -> Option<Arch> {
        if cfg!(target_arch = "x86_64") {
            Some(Arch::X86)
        } else if cfg!(target_arch = "aarch64") {
            Some(Arch::Arm64)
        } else {
            None
        }
    }

    /// The CPU level every core of this arch has: what the image binaries are built for.
    pub fn baseline(self) -> CpuLevel {
        match self {
            Arch::X86 => CpuLevel::V1,
            Arch::Arm64 => CpuLevel::V80,
        }
    }

    /// The machine name, as `uname -m` and the image binaries' file names (`azinit-x86_64`) say it.
    pub fn machine(self) -> &'static str {
        match self {
            Arch::X86 => "x86_64",
            Arch::Arm64 => "aarch64",
        }
    }
}

/// What a CPU can run: an x86-64 micro-architecture level, or an Arm architecture version. It is
/// the CPU's capability, not a build flag; an image names the level its binaries need.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CpuLevel {
    /// x86-64 baseline (SSE2).
    V1,
    /// x86-64-v2: SSE4.2, POPCNT, CMPXCHG16B.
    V2,
    /// x86-64-v3: AVX2, BMI2, FMA, MOVBE.
    V3,
    /// x86-64-v4: AVX-512 F/BW/CD/DQ/VL.
    V4,
    /// Armv8.0, every arm64 core (NEON included).
    V80,
    /// Armv8.2: LSE atomics and the rest of what Neoverse N1 has.
    V82,
    /// Armv9.0: SVE2.
    V90,
}

impl CpuLevel {
    pub const ALL: [CpuLevel; 7] = [
        CpuLevel::V1,
        CpuLevel::V2,
        CpuLevel::V3,
        CpuLevel::V4,
        CpuLevel::V80,
        CpuLevel::V82,
        CpuLevel::V90,
    ];

    pub fn parse(s: &str) -> Option<CpuLevel> {
        CpuLevel::ALL.into_iter().find(|l| l.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CpuLevel::V1 => "v1",
            CpuLevel::V2 => "v2",
            CpuLevel::V3 => "v3",
            CpuLevel::V4 => "v4",
            CpuLevel::V80 => "v80",
            CpuLevel::V82 => "v82",
            CpuLevel::V90 => "v90",
        }
    }

    pub fn arch(self) -> Arch {
        match self {
            CpuLevel::V1 | CpuLevel::V2 | CpuLevel::V3 | CpuLevel::V4 => Arch::X86,
            CpuLevel::V80 | CpuLevel::V82 | CpuLevel::V90 => Arch::Arm64,
        }
    }

    /// The order of the levels within their arch.
    fn rank(self) -> u8 {
        match self {
            CpuLevel::V1 | CpuLevel::V80 => 0,
            CpuLevel::V2 | CpuLevel::V82 => 1,
            CpuLevel::V3 | CpuLevel::V90 => 2,
            CpuLevel::V4 => 3,
        }
    }

    /// Whether a CPU of this level runs code built for `required`: the same arch, and at least
    /// that level. A binary built for a higher level dies with SIGILL, as PID 1 before it can
    /// report anything, so the node checks this before it installs an image.
    pub fn runs(self, required: CpuLevel) -> bool {
        self.arch() == required.arch() && self.rank() >= required.rank()
    }
}

/// The `/proc/cpuinfo` flags each x86-64 level adds to the one below.
const X86_V2: [&str; 6] = ["cx16", "lahf_lm", "popcnt", "sse4_1", "sse4_2", "ssse3"];
const X86_V3: [&str; 9] = [
    "avx", "avx2", "bmi1", "bmi2", "f16c", "fma", "abm", "movbe", "xsave",
];
const X86_V4: [&str; 5] = ["avx512f", "avx512bw", "avx512cd", "avx512dq", "avx512vl"];
/// The `Features` an arm64 core has from Armv8.2 on (LSE atomics, RDM, DC CVAP), and Armv9's SVE2.
const ARM_V82: [&str; 3] = ["atomics", "asimdrdm", "dcpop"];
const ARM_V90: [&str; 1] = ["sve2"];

/// The CPU level of a core with these `/proc/cpuinfo` flags (`flags` on x86, `Features` on
/// arm64): the highest level whose flags, and those of every level below, are all there.
pub fn cpu_level_from_flags(arch: Arch, flags: &[&str]) -> CpuLevel {
    let has = |set: &[&str]| set.iter().all(|f| flags.contains(f));
    match arch {
        Arch::X86 if !has(&X86_V2) => CpuLevel::V1,
        Arch::X86 if !has(&X86_V3) => CpuLevel::V2,
        Arch::X86 if !has(&X86_V4) => CpuLevel::V3,
        Arch::X86 => CpuLevel::V4,
        Arch::Arm64 if !has(&ARM_V82) => CpuLevel::V80,
        Arch::Arm64 if !has(&ARM_V90) => CpuLevel::V82,
        Arch::Arm64 => CpuLevel::V90,
    }
}

/// The CPU level of a machine from its `/proc/cpuinfo`: the lowest of its cores (a process may
/// run on any of them). None when no core lists its flags.
pub fn cpu_level_from_cpuinfo(arch: Arch, cpuinfo: &str) -> Option<CpuLevel> {
    let key = match arch {
        Arch::X86 => "flags",
        Arch::Arm64 => "Features",
    };
    cpuinfo
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key).then_some(v)
        })
        .map(|v| cpu_level_from_flags(arch, &v.split_whitespace().collect::<Vec<_>>()))
        .min_by_key(|l| l.rank())
}

/// A profile slug, taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slug {
    /// The server model as sold (`t640`), or `qemu` / `hcloud` for virtual machines.
    pub model: String,
    pub arch: Arch,
    /// The CPU level, when the slug names one.
    pub cpu: Option<CpuLevel>,
    /// The disk layout as captured (`xfs12disk`, `virtio`).
    pub storage: String,
}

fn is_word(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= PART_MAX
        && p.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// A word of the CPU-level form (`v` and digits): never a storage part, so a slug cannot be read
/// two ways.
fn looks_like_level(p: &str) -> bool {
    p.len() > 1 && p.starts_with('v') && p[1..].bytes().all(|b| b.is_ascii_digit())
}

/// Takes a profile slug apart: `<model>-<arch>[-<cpu>]-<storage>`, lower-case letters and digits
/// (each part at most 16), at most 40 characters, a CPU level of the slug's own arch, a model that
/// is not reserved, a storage part that is not a CPU level.
pub fn parse_slug(s: &str) -> Result<Slug, String> {
    let bad = |why: &str| Err(format!("profile slug {s:?}: {why}"));
    if s.is_empty() || s.len() > SLUG_MAX {
        return bad(&format!("1 to {SLUG_MAX} characters"));
    }
    let parts: Vec<&str> = s.split('-').collect();
    let (model, arch, cpu, storage) = match parts.as_slice() {
        [m, a, st] => (*m, *a, None, *st),
        [m, a, c, st] => (*m, *a, Some(*c), *st),
        _ => return bad("<model>-<arch>[-<cpu>]-<storage>"),
    };
    if !is_word(model) || !is_word(storage) {
        return bad("each part is 1 to 16 lower-case letters and digits");
    }
    if RESERVED_MODELS.contains(&model) {
        return bad(&format!(
            "the model {model:?} is reserved (generic-<arch>-<cpu> names an image line)"
        ));
    }
    let Some(arch) = Arch::parse(arch) else {
        return bad("the arch is x86 or arm64");
    };
    let cpu = match cpu {
        None => None,
        Some(c) => match CpuLevel::parse(c) {
            Some(l) if l.arch() == arch => Some(l),
            _ => {
                return bad(match arch {
                    Arch::X86 => "an x86 CPU level is v1, v2, v3 or v4",
                    Arch::Arm64 => "an arm64 CPU level is v80, v82 or v90",
                })
            }
        },
    };
    if looks_like_level(storage) {
        return bad("the storage part is missing (the last part is a CPU level)");
    }
    Ok(Slug {
        model: model.to_string(),
        arch,
        cpu,
        storage: storage.to_string(),
    })
}

/// The slug of the generic image line of `arch` built for `cpu`: `generic-x86-v1`.
pub fn image_line(arch: Arch, cpu: CpuLevel) -> String {
    format!("generic-{}-{}", arch.as_str(), cpu.as_str())
}

/// The arch and CPU baseline an image slug stands for: a generic line (`generic-x86-v1`), or a
/// profile's slug for a per-class image (its CPU level, else its arch's baseline).
pub fn parse_image_slug(s: &str) -> Result<(Arch, CpuLevel), String> {
    if let Some(rest) = s.strip_prefix("generic-") {
        let (a, c) = rest
            .split_once('-')
            .ok_or_else(|| format!("image slug {s:?}: generic-<arch>-<cpu>"))?;
        let arch =
            Arch::parse(a).ok_or_else(|| format!("image slug {s:?}: the arch is x86 or arm64"))?;
        let cpu = CpuLevel::parse(c)
            .filter(|l| l.arch() == arch)
            .ok_or_else(|| format!("image slug {s:?}: {c:?} is no CPU level of {a}"))?;
        return Ok((arch, cpu));
    }
    let slug = parse_slug(s)?;
    Ok((slug.arch, slug.cpu.unwrap_or(slug.arch.baseline())))
}

/// The roles a device can have in a profile.
pub const ROLES: [&str; 5] = ["data-hba", "boot", "nic-uplink", "nic-other", "bmc"];

/// One PCI function of a profile: every storage controller (class 01), network controller (02)
/// and IPMI interface (0c07) the capture found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    /// `vendor:device` in lower-case hex, as `lspci -nn` shows it.
    pub pci: String,
    /// The subsystem's `vendor:device`, when the capture showed it.
    #[serde(default)]
    pub subsys: Option<String>,
    /// The PCI class and subclass, four hex digits (`0104` a RAID controller).
    pub class: String,
    /// The kernel driver bound on the live system ("Kernel driver in use").
    pub driver: String,
    /// The linux-firmware paths the driver loads at probe (none for every candidate today).
    #[serde(default)]
    pub firmware: Vec<String>,
    /// What the device is for: one of [`ROLES`].
    pub role: String,
}

/// A profile file as written, before its fields are checked against each other.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile {
    slug: String,
    #[serde(default)]
    draft: bool,
    arch: String,
    cpu_level: String,
    #[serde(default)]
    cpu_signature: Option<String>,
    #[serde(default)]
    cpu_model: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    watchdog: Option<String>,
    #[serde(default)]
    boot_args: String,
    #[serde(default)]
    firmware: Vec<String>,
    #[serde(default)]
    captured_at: Option<toml::value::Datetime>,
    #[serde(default)]
    captured_from: Option<String>,
    #[serde(default, rename = "device")]
    devices: Vec<Device>,
}

/// A checked profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Its slug ([`parse_slug`]): the primary key of `hw_profiles`, never reused.
    pub slug: String,
    /// Written from a specification, not from a capture of the machine. Its drivers are built,
    /// but no image covering it may be uploaded or activated until a capture confirms it.
    pub draft: bool,
    pub arch: Arch,
    /// What the CPU supports; an image for this profile may require at most this level.
    pub cpu_level: CpuLevel,
    /// Family, model and stepping (`06-55-04`): which microcode file the CPU loads. Shown.
    pub cpu_signature: Option<String>,
    /// The CPU's name as `/proc/cpuinfo` shows it. Shown, not checked.
    pub cpu_model: Option<String>,
    /// Who rents the machine out (`rackrental`, `hetzner`); none for local VMs.
    pub provider: Option<String>,
    /// The watchdog identity init prefers in `/sys/class/watchdog/*/identity`.
    pub watchdog: Option<String>,
    /// The boot loader's extra arguments for this model (its consoles), written to the server's
    /// ESP at provisioning, never into the image's built-in command line.
    pub boot_args: String,
    /// The firmware built into the kernel for early loading: the CPU's microcode and any driver
    /// firmware (`intel-ucode/06-55-04`).
    pub firmware: Vec<String>,
    /// When the capture was taken (a TOML date as written).
    pub captured_at: Option<String>,
    /// How the capture was taken (`Debian 13 live via iDRAC virtual media`).
    pub captured_from: Option<String>,
    /// The PCI functions the capture found (`[[device]]`).
    pub devices: Vec<Device>,
}

fn hex_pair(s: &str) -> bool {
    let Some((v, d)) = s.split_once(':') else {
        return false;
    };
    let hex4 = |p: &str| {
        p.len() == 4
            && p.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    hex4(v) && hex4(d)
}

/// A firmware path as linux-firmware names it: relative, no `..`.
fn firmware_path_ok(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

impl Profile {
    /// Parses and checks a profile file: its slug follows the grammar and agrees with its arch
    /// and CPU level, every device line is well-formed, and nothing turns the CPU mitigations off.
    pub fn parse(text: &str) -> Result<Profile, String> {
        let f: ProfileFile = toml::from_str(text).map_err(|e| format!("profile file: {e}"))?;
        let slug = parse_slug(&f.slug)?;
        let at = |why: String| format!("profile {}: {why}", f.slug);
        let arch =
            Arch::parse(&f.arch).ok_or_else(|| at(format!("arch {:?} is x86 or arm64", f.arch)))?;
        if arch != slug.arch {
            return Err(at(format!(
                "arch {} disagrees with the slug's {}",
                arch.as_str(),
                slug.arch.as_str()
            )));
        }
        let cpu_level = CpuLevel::parse(&f.cpu_level)
            .filter(|l| l.arch() == arch)
            .ok_or_else(|| {
                at(format!(
                    "cpu_level {:?} is no CPU level of {}",
                    f.cpu_level,
                    arch.as_str()
                ))
            })?;
        if slug.cpu.is_some_and(|c| c != cpu_level) {
            return Err(at(format!(
                "cpu_level {} disagrees with the slug",
                cpu_level.as_str()
            )));
        }
        if f.boot_args
            .split_whitespace()
            .any(|a| a == "mitigations=off")
        {
            return Err(at(
                "boot_args turn the CPU mitigations off; they stay on everywhere".into(),
            ));
        }
        if f.boot_args
            .split_whitespace()
            .any(|a| a.starts_with("azlin."))
        {
            return Err(at(
                "boot_args name an azlin.* key; init and the image own those".into(),
            ));
        }
        if let Some(bad) = f.firmware.iter().find(|p| !firmware_path_ok(p)) {
            return Err(at(format!("firmware {bad:?} is not a linux-firmware path")));
        }
        if f.devices.is_empty() {
            return Err(at(
                "no [[device]]: a profile lists its storage controllers and NICs".into(),
            ));
        }
        for d in &f.devices {
            let dev = |why: &str| at(format!("device {}: {why}", d.pci));
            if !hex_pair(&d.pci) || d.subsys.as_deref().is_some_and(|s| !hex_pair(s)) {
                return Err(dev("pci and subsys are vendor:device in lower-case hex"));
            }
            if d.class.len() != 4
                || !d
                    .class
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return Err(dev("class is four lower-case hex digits"));
            }
            if d.driver.is_empty()
                || !d
                    .driver
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            {
                return Err(dev("driver is a kernel driver name"));
            }
            if !ROLES.contains(&d.role.as_str()) {
                return Err(dev(&format!(
                    "role {:?} is one of {}",
                    d.role,
                    ROLES.join(", ")
                )));
            }
            if let Some(bad) = d.firmware.iter().find(|p| !firmware_path_ok(p)) {
                return Err(dev(&format!(
                    "firmware {bad:?} is not a linux-firmware path"
                )));
            }
        }
        Ok(Profile {
            slug: f.slug,
            draft: f.draft,
            arch,
            cpu_level,
            cpu_signature: f.cpu_signature,
            cpu_model: f.cpu_model,
            provider: f.provider,
            watchdog: f.watchdog,
            boot_args: f.boot_args,
            firmware: f.firmware,
            captured_at: f.captured_at.map(|d| d.to_string()),
            captured_from: f.captured_from,
            devices: f.devices,
        })
    }

    /// The drivers this profile's devices need, sorted, each once.
    pub fn drivers(&self) -> Vec<String> {
        let mut v: Vec<String> = self.devices.iter().map(|d| d.driver.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Everything to build into the kernel for early loading: the profile's own firmware and
    /// its devices', sorted, each once.
    pub fn all_firmware(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .firmware
            .iter()
            .chain(self.devices.iter().flat_map(|d| d.firmware.iter()))
            .cloned()
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// [`devices_canonical`] of this profile.
    pub fn devices_canonical(&self) -> String {
        devices_canonical(&self.devices)
    }

    /// [`devices_sha256`] of this profile: what the signed manifest names.
    pub fn devices_sha256(&self) -> String {
        devices_sha256(&self.devices)
    }
}

/// One device's canonical line: `pci subsys class driver`, `-` for an unknown subsystem.
pub fn device_line(d: &Device) -> String {
    format!(
        "{} {} {} {}",
        d.pci,
        d.subsys.as_deref().unwrap_or("-"),
        d.class,
        d.driver
    )
}

/// The canonical form of a device set: one [`device_line`] per device, sorted, each ending in a
/// newline. Two files listing the same devices in another order or with other comments have the
/// same form.
pub fn devices_canonical(devices: &[Device]) -> String {
    let mut lines: Vec<String> = devices.iter().map(device_line).collect();
    lines.sort();
    lines.dedup();
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// The SHA-256 of [`devices_canonical`], in hex: names a device set in the manifest and in
/// `hw_profiles`.
pub fn devices_sha256(devices: &[Device]) -> String {
    crate::hex(&crate::sha256(devices_canonical(devices).as_bytes()))
}

/// `iso/kernel/drivers.toml`: every driver a profile may name, and the Kconfig symbols (without
/// `CONFIG_`) that build it in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverTable(pub BTreeMap<String, Vec<String>>);

impl DriverTable {
    pub fn parse(text: &str) -> Result<DriverTable, String> {
        let map: BTreeMap<String, Vec<String>> =
            toml::from_str(text).map_err(|e| format!("drivers.toml: {e}"))?;
        for (driver, symbols) in &map {
            if symbols.is_empty() {
                return Err(format!("drivers.toml: {driver} names no Kconfig symbol"));
            }
            if let Some(s) = symbols.iter().find(|s| {
                s.is_empty()
                    || s.starts_with("CONFIG_")
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            }) {
                return Err(format!(
                    "drivers.toml: {driver}: {s:?} is a Kconfig symbol without CONFIG_"
                ));
            }
        }
        Ok(DriverTable(map))
    }

    /// The symbols `drivers` need, sorted, each once; or every driver the table does not know,
    /// which fails the build.
    pub fn symbols_for(&self, drivers: &[String]) -> Result<Vec<String>, Vec<String>> {
        let unknown: Vec<String> = drivers
            .iter()
            .filter(|d| !self.0.contains_key(*d))
            .cloned()
            .collect();
        if !unknown.is_empty() {
            return Err(unknown);
        }
        let mut v: Vec<String> = drivers
            .iter()
            .filter_map(|d| self.0.get(d))
            .flatten()
            .cloned()
            .collect();
        v.sort();
        v.dedup();
        Ok(v)
    }

    /// The drivers a kernel built with `config` (its `.config`) has built in: those whose every
    /// symbol is `=y` there. This is the manifest's `drivers` list.
    pub fn built_in(&self, config: &str) -> Vec<String> {
        let on: std::collections::BTreeSet<&str> = config
            .lines()
            .filter_map(|l| l.trim().strip_prefix("CONFIG_")?.strip_suffix("=y"))
            .collect();
        self.0
            .iter()
            .filter(|(_, symbols)| symbols.iter().all(|s| on.contains(s.as_str())))
            .map(|(d, _)| d.clone())
            .collect()
    }
}

/// One PCI function as sysfs shows it on a running node: its class and the driver bound to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PciFunction {
    /// `/sys/bus/pci/devices/<addr>/class`: `0x010400`.
    pub class: String,
    /// The name of the `driver` link's target, when a driver is bound.
    pub driver: Option<String>,
}

impl PciFunction {
    /// A storage (class 01) or network (02) controller: what the node must keep driving.
    pub fn is_disk_or_nic(&self) -> bool {
        let c = self.class.trim().trim_start_matches("0x");
        c.starts_with("01") || c.starts_with("02")
    }
}

/// The drivers bound now to this machine's storage and network controllers that `built_in` (an
/// image's manifest `drivers`) lacks, sorted. Not empty: the image could not drive the disks or
/// the NICs this machine boots with, and is refused.
pub fn missing_drivers(functions: &[PciFunction], built_in: &[String]) -> Vec<String> {
    let mut v: Vec<String> = functions
        .iter()
        .filter(|f| f.is_disk_or_nic())
        .filter_map(|f| f.driver.clone())
        .filter(|d| !built_in.contains(d))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The device line of one PCI function as sysfs gives it (`vendor`, `device`, `subsystem_vendor`,
/// `subsystem_device` as `0x8086`, `class` as `0x010400`, the bound driver's name): the form of
/// [`device_line`], for the functions a profile lists (storage 01, network 02, IPMI 0c07); None
/// for any other.
pub fn sysfs_device_line(
    vendor: &str,
    device: &str,
    sub_vendor: &str,
    sub_device: &str,
    class: &str,
    driver: Option<&str>,
) -> Option<String> {
    let hex4 = |s: &str| {
        let h = s.trim().trim_start_matches("0x").to_ascii_lowercase();
        (h.len() == 4 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
    };
    let c = class.trim().trim_start_matches("0x").to_ascii_lowercase();
    let class4 = c.get(..4)?.to_string();
    if !(class4.starts_with("01") || class4.starts_with("02") || class4 == "0c07") {
        return None;
    }
    let pci = format!("{}:{}", hex4(vendor)?, hex4(device)?);
    let subsys = match (hex4(sub_vendor), hex4(sub_device)) {
        (Some(v), Some(d)) => format!("{v}:{d}"),
        _ => "-".into(),
    };
    Some(format!("{pci} {subsys} {class4} {}", driver.unwrap_or("-")))
}

/// The storage and network controllers no driver is bound to: an error event at boot and a red
/// row of the configuration check.
pub fn unbound(functions: &[PciFunction]) -> Vec<&PciFunction> {
    functions
        .iter()
        .filter(|f| f.is_disk_or_nic() && f.driver.is_none())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_follow_the_grammar() {
        for ok in [
            "t640-x86-v4-xfs12disk",
            "qemu-arm64-v80-virtio",
            "qemu-x86-v1-virtio",
            "hcloud-x86-v3-virtio",
            "ax42-x86-nvme2",
            "rx170-arm64-v82-nvme2",
        ] {
            assert!(parse_slug(ok).is_ok(), "{ok}: {:?}", parse_slug(ok));
        }
        let s = parse_slug("t640-x86-v4-xfs12disk").unwrap();
        assert_eq!(
            (s.model.as_str(), s.arch, s.cpu, s.storage.as_str()),
            ("t640", Arch::X86, Some(CpuLevel::V4), "xfs12disk")
        );
        assert_eq!(parse_slug("ax42-x86-nvme2").unwrap().cpu, None);
        for bad in [
            "",
            "T640-x86-v4-xfs12disk",   // upper case
            "t640_x86-v4-xfs12disk",   // underscore
            "t640-x86-v4",             // no storage: the last part is a level
            "t640-x86-v80-xfs12disk",  // an arm level on x86
            "qemu-arm64-v4-virtio",    // an x86 level on arm
            "t640-amd64-v4-xfs12disk", // no such arch
            "generic-x86-v1-virtio",   // reserved model
            "any-x86-disk",
            "none-arm64-disk",
            "t640-x86-v4-xfs12disk-extra", // five parts
            "t640--v4-xfs12disk",
            "abcdefghijklmnopq-x86-disk", // a 17-character model
            "aaaaaaaaaaaaaaaa-arm64-v90-bbbbbbbbbbbbbbbb", // 43 characters
            "t640-x86-v4-v9",             // a storage part of the level form
        ] {
            assert!(parse_slug(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn cpu_flags_map_to_the_x86_64_levels() {
        let v2 = "cx16 lahf_lm popcnt sse4_1 sse4_2 ssse3";
        let v3 = format!("{v2} avx avx2 bmi1 bmi2 f16c fma abm movbe xsave");
        let v4 = format!("{v3} avx512f avx512bw avx512cd avx512dq avx512vl");
        let level =
            |f: &str| cpu_level_from_flags(Arch::X86, &f.split_whitespace().collect::<Vec<_>>());
        assert_eq!(level("fpu sse sse2"), CpuLevel::V1);
        assert_eq!(level(v2), CpuLevel::V2);
        assert_eq!(level(&v3), CpuLevel::V3);
        assert_eq!(level(&v4), CpuLevel::V4);
        // one flag short of a level is the level below
        assert_eq!(level(&v3.replace(" movbe", "")), CpuLevel::V2);
        assert_eq!(level(&v4.replace(" avx512vl", "")), CpuLevel::V3);
        // AVX-512 without the v3 flags is not v4
        assert_eq!(
            level(&format!("{v2} avx512f avx512bw avx512cd avx512dq avx512vl")),
            CpuLevel::V2
        );
    }

    #[test]
    fn arm64_features_map_to_the_armv8_levels() {
        let level =
            |f: &str| cpu_level_from_flags(Arch::Arm64, &f.split_whitespace().collect::<Vec<_>>());
        // the cortex-a72 QEMU emulates for the arm64 dev VM
        assert_eq!(
            level("fp asimd evtstrm aes pmull sha1 sha2 crc32 cpuid"),
            CpuLevel::V80
        );
        // Neoverse N1
        assert_eq!(
            level("fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp cpuid asimdrdm lrcpc dcpop asimddp ssbs"),
            CpuLevel::V82
        );
        assert_eq!(
            level("fp asimd atomics asimdrdm dcpop sve sve2"),
            CpuLevel::V90
        );
    }

    #[test]
    fn the_lowest_core_decides_the_cpu_level_of_a_machine() {
        let cpuinfo = "processor\t: 0\nflags\t\t: cx16 lahf_lm popcnt sse4_1 sse4_2 ssse3\n\n\
                       processor\t: 1\nflags\t\t: fpu sse2\n";
        assert_eq!(
            cpu_level_from_cpuinfo(Arch::X86, cpuinfo),
            Some(CpuLevel::V1)
        );
        assert_eq!(cpu_level_from_cpuinfo(Arch::X86, "processor : 0\n"), None);
        let arm = "processor\t: 0\nFeatures\t: fp asimd atomics asimdrdm dcpop\n";
        assert_eq!(
            cpu_level_from_cpuinfo(Arch::Arm64, arm),
            Some(CpuLevel::V82)
        );
    }

    #[test]
    fn a_cpu_runs_images_built_for_its_level_or_below_and_only_its_arch() {
        assert!(CpuLevel::V4.runs(CpuLevel::V1));
        assert!(CpuLevel::V3.runs(CpuLevel::V3));
        assert!(!CpuLevel::V2.runs(CpuLevel::V3));
        assert!(CpuLevel::V82.runs(CpuLevel::V80));
        assert!(!CpuLevel::V80.runs(CpuLevel::V82));
        assert!(!CpuLevel::V90.runs(CpuLevel::V1), "another arch");
        assert!(!CpuLevel::V4.runs(CpuLevel::V80), "another arch");
    }

    #[test]
    fn the_image_line_names_its_arch_and_cpu_level() {
        assert_eq!(image_line(Arch::X86, CpuLevel::V1), "generic-x86-v1");
        assert_eq!(
            parse_image_slug("generic-arm64-v80"),
            Ok((Arch::Arm64, CpuLevel::V80))
        );
        assert_eq!(
            parse_image_slug("t640-x86-v4-xfs12disk"),
            Ok((Arch::X86, CpuLevel::V4))
        );
        assert_eq!(
            parse_image_slug("ax42-x86-nvme2"),
            Ok((Arch::X86, CpuLevel::V1))
        );
        assert!(parse_image_slug("generic-x86-v80").is_err());
        assert!(parse_image_slug("generic-x86").is_err());
    }

    const T640: &str = r#"
slug = "t640-x86-v4-xfs12disk"
draft = true
arch = "x86"
cpu_level = "v4"
cpu_signature = "06-55-04"
provider = "rackrental"
watchdog = "iTCO_wdt"
boot_args = "console=tty0 console=ttyS1,115200"
firmware = ["intel-ucode/06-55-04"]
captured_at = 2026-11-02

[[device]]
pci = "14e4:165f"
class = "0200"
driver = "tg3"
role = "nic-other"

[[device]]
pci = "1000:0097"
subsys = "1028:1f49"
class = "0107"
driver = "mpt3sas"
role = "data-hba"
"#;

    #[test]
    fn a_profile_file_parses_and_its_slug_agrees_with_its_fields() {
        let p = Profile::parse(T640).unwrap();
        assert!(p.draft);
        assert_eq!((p.arch, p.cpu_level), (Arch::X86, CpuLevel::V4));
        assert_eq!(p.drivers(), ["mpt3sas", "tg3"]);
        assert_eq!(p.all_firmware(), ["intel-ucode/06-55-04"]);
        assert_eq!(p.captured_at.as_deref(), Some("2026-11-02"));
        for (from, to) in [
            ("arch = \"x86\"", "arch = \"arm64\""),
            ("cpu_level = \"v4\"", "cpu_level = \"v3\""),
            ("class = \"0200\"", "class = \"02\""),
            ("pci = \"14e4:165f\"", "pci = \"14E4:165F\""),
            ("role = \"nic-other\"", "role = \"uplink\""),
            ("driver = \"tg3\"", "driver = \"tg3 \""),
            ("driver = \"tg3\"", "driver = \"Tg3\""),
            (
                "firmware = [\"intel-ucode/06-55-04\"]",
                "firmware = [\"../etc/shadow\"]",
            ),
            ("watchdog = ", "watchdogs = "),
        ] {
            let text = T640.replace(from, to);
            assert!(Profile::parse(&text).is_err(), "{to} parsed");
        }
    }

    #[test]
    fn a_profile_that_turns_cpu_mitigations_off_is_refused() {
        let text = T640.replace("console=tty0", "mitigations=off console=tty0");
        let why = Profile::parse(&text).unwrap_err();
        assert!(why.contains("mitigations"), "{why}");
    }

    #[test]
    fn the_device_hash_is_the_sorted_device_lines() {
        let p = Profile::parse(T640).unwrap();
        assert_eq!(
            p.devices_canonical(),
            "1000:0097 1028:1f49 0107 mpt3sas\n14e4:165f - 0200 tg3\n"
        );
        let mut reversed = p.devices.clone();
        reversed.reverse();
        assert_eq!(
            devices_sha256(&reversed),
            p.devices_sha256(),
            "the order does not count"
        );
        let mut other = p.devices.clone();
        other[0].driver = "bnxt_en".into();
        assert_ne!(devices_sha256(&other), p.devices_sha256());
        assert_eq!(p.devices_sha256().len(), 64);
    }

    const DRIVERS: &str = r#"
tg3 = ["NET_VENDOR_BROADCOM", "TIGON3"]
mpt3sas = ["SCSI_LOWLEVEL", "SCSI_MPT3SAS"]
"#;

    #[test]
    fn a_profile_driver_without_a_kconfig_symbol_fails_the_build() {
        let table = DriverTable::parse(DRIVERS).unwrap();
        let p = Profile::parse(T640).unwrap();
        assert_eq!(
            table.symbols_for(&p.drivers()),
            Ok(vec![
                "NET_VENDOR_BROADCOM".into(),
                "SCSI_LOWLEVEL".into(),
                "SCSI_MPT3SAS".into(),
                "TIGON3".into()
            ])
        );
        let with_unknown = [p.drivers(), vec!["qede".to_string()]].concat();
        assert_eq!(
            table.symbols_for(&with_unknown),
            Err(vec!["qede".to_string()])
        );
        assert!(DriverTable::parse("tg3 = []").is_err());
        assert!(DriverTable::parse("tg3 = [\"CONFIG_TIGON3\"]").is_err());
    }

    #[test]
    fn the_drivers_an_image_has_built_in_come_from_its_config() {
        let table = DriverTable::parse(DRIVERS).unwrap();
        let config = "CONFIG_NET_VENDOR_BROADCOM=y\nCONFIG_TIGON3=y\nCONFIG_SCSI_LOWLEVEL=y\n# CONFIG_SCSI_MPT3SAS is not set\n";
        assert_eq!(table.built_in(config), ["tg3"]);
    }

    #[test]
    fn a_sysfs_function_reads_as_a_profile_device_line() {
        assert_eq!(
            sysfs_device_line(
                "0x1000",
                "0x0097",
                "0x1028",
                "0x1f45",
                "0x010700\n",
                Some("mpt3sas")
            )
            .as_deref(),
            Some("1000:0097 1028:1f45 0107 mpt3sas")
        );
        assert_eq!(
            sysfs_device_line("0x14e4", "0x165f", "", "", "0x020000", None).as_deref(),
            Some("14e4:165f - 0200 -")
        );
        assert_eq!(
            sysfs_device_line(
                "0x102b",
                "0x0536",
                "0x1028",
                "0x0716",
                "0x030000",
                Some("mgag200")
            ),
            None
        );
    }

    #[test]
    fn the_drivers_bound_to_disks_and_nics_must_be_built_in() {
        let f = |class: &str, driver: Option<&str>| PciFunction {
            class: class.into(),
            driver: driver.map(String::from),
        };
        let machine = [
            f("0x010700", Some("mpt3sas")),
            f("0x020000", Some("tg3")),
            f("0x030000", Some("mgag200")), // VGA: not checked
            f("0x0c0330", Some("xhci_hcd")),
            f("0x020000", None),
        ];
        let built: Vec<String> = vec!["tg3".into(), "megaraid_sas".into()];
        assert_eq!(missing_drivers(&machine, &built), ["mpt3sas"]);
        assert!(missing_drivers(&machine, &["mpt3sas".into(), "tg3".into()]).is_empty());
        assert_eq!(unbound(&machine).len(), 1, "the NIC without a driver");
    }
}
