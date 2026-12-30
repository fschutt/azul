//! init's half of an upgrade. s3d downloads and checks a new release, leaves the kernel and its
//! signed checksums in `/run/azlin/next/`, and writes `ready`. init checks them again, copies the
//! kernel into the other ESP slot, records the promotion as pending, loads the kernel with
//! `kexec_file_load` and kexecs into it.
//!
//! After a boot from the pending slot, ten healthy minutes make that slot the cold-boot default
//! (`default_entry` in `limine.conf`). Until then, a cold boot after a watchdog reset or a panic
//! starts the old slot again. That is the rollback, and init reports it when the old slot comes up
//! with a promotion still pending. A release whose s3d keeps crashing is rolled back too
//! ([`crash_loop_rollback`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::mount::MountFlags;

use super::config::{ESP_FLAGS, ESP_MOUNT};
use super::sys;
use azlin_proto::admin_doc::StartedBy;
use azlin_proto::outcome::Read;
use azlin_proto::release::HandoverFloor;
use azlin_proto::units::{NodeClock, Secs, UnixSecs};

use crate::contract::exit::{Bookkeeping, Pending, RollbackWhy, DEFAULT_SOAK};
use crate::contract::files::next;
use crate::s3d::upgrade::{cmdline_value, DOWNGRADE_FILE, KERNEL_MAX, NEXT_DIR};
use crate::util::safe_fs;
use crate::{initlog, initwarn};

/// The largest kernel init stages: the same limit s3d downloads up to.
const KERNEL_CAP: u64 = KERNEL_MAX as u64;
/// `ready` and `file` hold one short line: a version or a file name.
const SMALL_CAP: u64 = 256;

pub(super) fn current_slot() -> String {
    cmdline_value("azlin.slot").unwrap_or_else(|| "a".into())
}

fn other_slot(slot: &str) -> &'static str {
    if slot == "a" {
        "b"
    } else {
        "a"
    }
}

/// init's release floor in the ESP: one line, the highest release this node promoted. The ESP is
/// init's alone (s3d cannot write it), so this is the floor that decides a hand-over.
const FLOOR_FILE: &str = "release-floor";

/// The floor in `esp`. No ESP (a direct kernel boot) or no file yet (the first boot): open. A file
/// that does not read, or holds no ordered version, is unreadable, which refuses every hand-over.
pub fn esp_floor(esp: Option<&Path>) -> HandoverFloor {
    let Some(esp) = esp else {
        return HandoverFloor::Open;
    };
    let p = esp.join(FLOOR_FILE);
    match safe_fs::read_regular_string(&p, SMALL_CAP) {
        Ok(t) => {
            let v = t.trim();
            if azlin_proto::release::version_key(v).is_some() {
                HandoverFloor::At(v.to_string())
            } else {
                HandoverFloor::Unreadable(format!(
                    "{}: {v:?} is not a release version",
                    p.display()
                ))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HandoverFloor::Open,
        Err(e) => HandoverFloor::Unreadable(format!("{}: {e}", p.display())),
    }
}

/// Records `version`, just promoted, as the floor: the highest release this node ran, or an
/// allowed downgrade, which init checked before it staged it. `rw` holds the ESP read-write
/// ([`ESP`]; a fake in the tests).
fn record_floor_with(esp: &Path, version: &str, rw: &EspRw) -> Result<(), String> {
    if azlin_proto::release::version_key(version).is_none() {
        return Ok(());
    }
    let _hold = rw.hold().map_err(|e| format!("remount rw: {e}"))?;
    crate::util::durable::DurableFile::new(esp.join(FLOOR_FILE))
        .replace(format!("{version}\n").as_bytes())
        .map_err(|e| e.to_string())
}

/// The ESP's `azlin/` folder, asked three-way: `Found`, `Absent` (no ESP: a direct kernel boot has none) or `Failed`
/// (the stat fails - EIO on a dying boot disk, ENOTDIR). A failed look is no "no ESP": it was read as one
/// (`Path::is_dir`), and the hand-over then judged the image against an OPEN floor and kexec'd without recording
/// the promotion as pending, which is the one thing a rollback goes by (X-ARCH30-3A-17).
fn esp() -> Read<PathBuf> {
    esp_in(Path::new(ESP_MOUNT))
}

/// [`esp`] for the ESP mounted at `mount`.
fn esp_in(mount: &Path) -> Read<PathBuf> {
    let p = mount.join("azlin");
    match crate::util::present::dir(&p) {
        Ok(true) => Read::Found(p),
        Ok(false) => Read::Absent,
        Err(e) => Read::Failed(format!("{}: {e}", p.display())),
    }
}

/// How long the ESP's remount or flush may take before the caller goes on without it: a dying boot
/// disk (or an iDRAC virtual-media FAT disk) sleeps in the kernel for minutes, and these two calls
/// ran unbounded on the disk worker, under the hold's lock - the worker was parked for the rest of
/// the boot, and with it the rollback, the hand-over, node.toml changes, the end of a format and the
/// reconcilers, while nothing said so but one line at 300 s (X-DELTA-NODE-INIT-9).
const ESP_CALL_LIMIT: Duration = Duration::from_secs(60);

/// Shares the ESP's read-write mount between its writers: the promotion thread, the main loop's
/// staging of a new kernel, and node.toml changes. The ESP is read-write while anyone holds it and
/// goes back to read-only, synced, when the last holder lets go. FAT has no journal, so keeping it
/// read-only otherwise protects it from a crash in the middle of a write. A read-only remount that
/// fails is logged and tried again at the next release. The remount and the flush are bounded
/// ([`ESP_CALL_LIMIT`], `sys::run_bounded` keyed by the hold's own key): a call that hangs is a
/// failed hold or a warning, the next call for the same key is refused at once while it hangs, and
/// the writers' own FAT writes are the only unbounded step left.
pub struct EspRw {
    /// How many [`EspHold`]s are alive, and whether the ESP is mounted read-write now.
    state: std::sync::Mutex<(u32, bool)>,
    /// Remounts the ESP read-write (`true`) or read-only (`false`): [`remount`] for [`ESP`], a fake
    /// in the tests.
    remount: fn(bool) -> std::io::Result<()>,
    /// Flushes the ESP's file system when the last holder lets go: [`esp_flush`], a fake in the tests.
    flush: fn() -> std::io::Result<()>,
    /// How long a remount or a flush may take.
    limit: Duration,
}

/// A hold of the ESP read-write; dropping it lets go.
pub struct EspHold<'a> {
    /// The [`EspRw`] the hold is given back to on drop.
    owner: &'a EspRw,
}

impl EspRw {
    pub const fn new(remount: fn(bool) -> std::io::Result<()>) -> EspRw {
        EspRw::with_flush(remount, esp_flush)
    }

    /// [`EspRw::new`] with the flush of its own.
    pub const fn with_flush(
        remount: fn(bool) -> std::io::Result<()>,
        flush: fn() -> std::io::Result<()>,
    ) -> EspRw {
        EspRw {
            state: std::sync::Mutex::new((0, false)),
            remount,
            flush,
            limit: ESP_CALL_LIMIT,
        }
    }

    /// [`EspRw`] with `limit` for its remount and flush (a test's own).
    #[cfg(test)]
    const fn within(mut self, limit: Duration) -> EspRw {
        self.limit = limit;
        self
    }

    /// `call` on a thread of its own, waited for at most the hold's limit: its answer, or why there
    /// is none (it hangs, or an earlier call of this hold still hangs).
    fn bounded(
        &self,
        what: &str,
        call: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) -> std::io::Result<()> {
        // (a key per hold: the ESP's, or a test's own)
        let key = format!("esp@{:p}:{what}", self);
        match sys::run_bounded(&key, "esp", self.limit, call) {
            sys::Bounded::Done(done) => done,
            other => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                other
                    .unanswered(&format!("the ESP's {what}"), self.limit)
                    .unwrap_or_else(|| format!("the ESP's {what} did not answer")),
            )),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, (u32, bool)> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The ESP read-write until the hold is dropped (remounted read-write by the first holder).
    pub fn hold(&self) -> std::io::Result<EspHold<'_>> {
        let mut st = self.state();
        let (holders, rw) = *st;
        if holders == 0 && !rw {
            let remount = self.remount;
            self.bounded("remount", move || remount(true))?;
            st.1 = true;
        }
        st.0 = holders.saturating_add(1);
        Ok(EspHold { owner: self })
    }

    fn release(&self) {
        let mut st = self.state();
        st.0 = st.0.saturating_sub(1);
        if st.0 > 0 || !st.1 {
            return;
        }
        // The last holder left: flush the ESP's file system - not every disk's (a disk that cannot
        // flush held PID 1 for good, REVIEW28 B7-16) - then go read-only.
        let (flush, remount) = (self.flush, self.remount);
        if let Err(e) = self.bounded("flush", flush) {
            initwarn!("the ESP did not flush: {e}");
        }
        match self.bounded("remount", move || remount(false)) {
            Ok(()) => st.1 = false,
            Err(e) => initwarn!("the ESP stays read-write (tried again at the next release): {e}"),
        }
    }
}

impl Drop for EspHold<'_> {
    fn drop(&mut self) {
        self.owner.release();
    }
}

/// The ESP of this node (`/boot/esp`): hold it to write it. The holders run on the disk worker
/// (`init::worker`) or on the promotion thread, never on init's main thread.
pub static ESP: EspRw = EspRw::new(remount);

/// Flushes the file system of the ESP's mount, and only it ([`sys::syncfs`]). No ESP mounted (a
/// direct kernel boot) is nothing to flush.
fn esp_flush() -> std::io::Result<()> {
    match sys::syncfs(ESP_MOUNT) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The mounted ESP read-write (`true`) or read-only again (`false`); only through [`ESP`].
fn remount(rw: bool) -> std::io::Result<()> {
    let flags = if rw {
        ESP_FLAGS
    } else {
        ESP_FLAGS | MountFlags::RDONLY
    };
    sys::remount(ESP_MOUNT, flags, "")
}

/// The version s3d handed over in `/run/azlin/next/ready`, if any. The directory is s3d's, so the
/// file is read through `safe_fs`, and anything but a small regular file is refused and answered
/// as a failure.
pub fn pending_handoff() -> Option<String> {
    pending_handoff_in(Path::new(NEXT_DIR))
}

/// [`pending_handoff`] of the hand-over directory `dir`.
pub fn pending_handoff_in(dir: &Path) -> Option<String> {
    let ready = dir.join(next::READY);
    match safe_fs::read_regular_string(&ready, SMALL_CAP) {
        Ok(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            initwarn!("upgrade: {}: {e}; refused", ready.display());
            record_failure_in(dir, &format!("{}: {e}", ready.display()));
            None
        }
    }
}

/// init's evidence in the ESP besides the release floor: the highest floor a signed manifest set
/// (`image-floor`: no downgrade permission goes below it) and the newest approver list it accepted
/// (`approvers`: the document itself, so the next list is checked against its approvers).
const IMAGE_FLOOR_FILE: &str = "image-floor";
const APPROVERS_FILE_ESP: &str = "approvers";
/// What a staged image will add to the ESP's evidence once it is promoted (JSON).
const PENDING_EVIDENCE: &str = "pending-evidence";

/// What init holds in the ESP to judge a hand-over: the release floor, the signed floor and the
/// approver list. A file that exists and does not read refuses every hand-over.
#[derive(Debug, Clone)]
pub struct EspEvidence {
    /// The highest release this node promoted ([`esp_floor`]).
    pub floor: HandoverFloor,
    /// The highest manifest floor seen.
    pub signed_floor: Option<String>,
    /// The newest approver list accepted.
    pub approvers: Option<azlin_proto::approval::ApproverSet>,
}

/// The ESP's evidence; an `Err` names a file that exists and does not read.
pub fn esp_evidence(esp: Option<&Path>) -> Result<EspEvidence, String> {
    let floor = esp_floor(esp);
    let Some(esp) = esp else {
        return Ok(EspEvidence {
            floor,
            signed_floor: None,
            approvers: None,
        });
    };
    let read = |name: &str, cap: u64| match safe_fs::read_regular_string(&esp.join(name), cap) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}/{name}: {e}", esp.display())),
    };
    let signed_floor = match read(IMAGE_FLOOR_FILE, SMALL_CAP)? {
        None => None,
        Some(t) if azlin_proto::release::version_key(t.trim()).is_some() => {
            Some(t.trim().to_string())
        }
        Some(t) => {
            return Err(format!(
                "{IMAGE_FLOOR_FILE}: {:?} is not a release version",
                t.trim()
            ))
        }
    };
    let approvers = match read(APPROVERS_FILE_ESP, 1 << 20)? {
        None => None,
        Some(doc) => Some(
            azlin_proto::approval::ApproverSet::parse(&doc)
                .map_err(|e| format!("{APPROVERS_FILE_ESP}: {e}"))?,
        ),
    };
    Ok(EspEvidence {
        floor,
        signed_floor,
        approvers,
    })
}

/// What this machine is, for checks 2, 4 and 5: its arch (compiled in), its CPU level and the
/// drivers bound to its disk and NIC controllers. `cpu` and `pci` are None where nothing was read.
pub struct Machine {
    pub arch: Option<azlin_proto::profile::Arch>,
    pub cpu: Option<azlin_proto::profile::CpuLevel>,
    pub pci: Option<Vec<azlin_proto::profile::PciFunction>>,
}

impl Machine {
    /// The machine init runs on.
    pub fn this() -> Machine {
        let arch = azlin_proto::profile::Arch::of_this_build();
        Machine {
            arch,
            cpu: arch.and_then(crate::s3d::upgrade::cpu_level),
            // what s3d staged passed its check with this machine's functions read (an
            // unreadable sysfs refused the staging there); here a failure checks against none
            pci: Some(
                crate::s3d::upgrade::pci_functions(Path::new("/sys"))
                    .failed_is(Vec::new())
                    .unwrap_or_default(),
            ),
        }
    }
}

/// A hand-over that passed: the kernel to stage and what the ESP keeps once it is promoted.
#[derive(Debug)]
pub struct Handover {
    pub kernel: Vec<u8>,
    /// The signed floor after this image ([`azlin_proto::image::next_signed_floor`]).
    pub signed_floor: Option<String>,
    /// The approver list the approval was checked against, to keep.
    pub approvers: Option<azlin_proto::approval::ApproverSet>,
}

/// Reads and checks the image s3d handed over in `dir`, the same way s3d checked it, and decides
/// itself: checks 1-6 of the signed manifest against this machine and the ESP's floors (a version
/// below what runs or the promoted floor only with a release key's permission in `downgrade.sig`,
/// below a signed floor never), check 7 (the phone's approval against the approver chain, walked
/// from the list the ESP holds) for every release image and on a release build, and the kernel's
/// bytes against the manifest. s3d runs as uid 1000 and faces the internet, so init does not kexec
/// a kernel on its word.
pub fn verify_handover(
    dir: &Path,
    version: &str,
    keys: &[String],
    running: &str,
    esp: &EspEvidence,
    machine: &Machine,
    release_build: bool,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) -> Result<Handover, String> {
    let now = now.get();
    use crate::s3d::upgrade::{APPROVALS_FILE, APPROVERS_FILE, MANIFEST_FILE, MANIFEST_SIG_FILE};
    // the version goes into the ESP's `pending` and into log lines: a plain token only
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-');
    if version.is_empty() || version.len() > 64 || !version.chars().all(plain) || version == ".." {
        return Err(format!("{version:?} is not a release version"));
    }
    let read = |name: &str, cap: u64| {
        let p = dir.join(name);
        safe_fs::read_regular(&p, cap).map_err(|e| format!("{}: {e}", p.display()))
    };
    let optional = |name: &str, cap: u64| match safe_fs::read_regular_string(&dir.join(name), cap) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{name}: {e}")),
    };
    let permission = optional(DOWNGRADE_FILE, azlin_proto::relkey::LINE_MAX)?;
    let manifest = read(MANIFEST_FILE, 1 << 20)?;
    let sig = String::from_utf8(read(MANIFEST_SIG_FILE, azlin_proto::relkey::LINE_MAX)?)
        .map_err(|_| "manifest.sig is not text".to_string())?;
    let view = azlin_proto::image::NodeView {
        arch: machine.arch,
        cpu: machine.cpu,
        pci: machine.pci.as_deref(),
        running,
        floor: &esp.floor,
        signed_floor: esp.signed_floor.as_deref(),
        permission: permission.as_deref(),
        release_build,
    };
    let checked = azlin_proto::image::check_manifest(&manifest, &sig, keys, &view)?;
    let m = &checked.manifest;
    if m.version != version {
        return Err(format!(
            "s3d handed over {version}, the signed manifest is {}",
            m.version
        ));
    }
    let approvers = if m.channel == azlin_proto::image::Channel::Release || release_build {
        let lists: Vec<azlin_proto::approval::ListRow> = match optional(APPROVERS_FILE, 4 << 20)? {
            None => Vec::new(),
            Some(t) => serde_json::from_str::<Vec<serde_json::Value>>(&t)
                .map_err(|e| format!("{APPROVERS_FILE}: {e}"))?
                .iter()
                .map(|v| {
                    // get, not a Value index (the node's library denies indexing, n12)
                    let text =
                        |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                    azlin_proto::approval::ListRow {
                        seq: v.get("seq").and_then(|x| x.as_u64()).unwrap_or(0),
                        doc: text("doc"),
                        sigs: text("sigs"),
                    }
                })
                .collect(),
        };
        let set = azlin_proto::approval::walk_chain(
            esp.approvers.as_ref(),
            &crate::s3d::upgrade::approver_anchors(),
            &lists,
            keys,
            m.approvers_min,
        )
        .map_err(|e| format!("check 7: {e}"))?;
        let approvals = azlin_proto::approval::split_approvals(
            &optional(APPROVALS_FILE, 1 << 20)?.unwrap_or_default(),
        );
        azlin_proto::approval::check_activation(
            &approvals,
            &manifest,
            m,
            &checked.key_id,
            &set,
            now,
        )?;
        Some(set)
    } else {
        None
    };
    let kernel = read(next::KERNEL, KERNEL_CAP)?;
    azlin_proto::image::check_kernel(m, &kernel)?;
    Ok(Handover {
        kernel,
        signed_floor: azlin_proto::image::next_signed_floor(esp.signed_floor.as_deref(), m),
        approvers,
    })
}

/// Checks the hand-over ([`verify_handover`] with the image's release `keys`), copies the kernel
/// into the other slot, records the pending promotion and what the ESP keeps after it, and loads
/// the kernel for kexec.
pub fn stage_and_load(version: &str, keys: &[String]) -> Result<(), String> {
    // Read once, with a size cap. The bytes that are checked are the bytes that are staged and
    // loaded, whatever s3d does to its files afterwards.
    let esp = match esp() {
        Read::Found(p) => Some(p),
        // a direct kernel boot has no ESP: the image goes by kexec without a slot
        Read::Absent => None,
        // not "no ESP": the floor the image is judged against and the pending record a rollback goes by are
        // in that folder, and neither is skipped on a stat that failed (X-ARCH30-3A-17)
        Read::Failed(why) => {
            return Err(format!(
                "the ESP cannot be looked at ({why}): nothing is installed"
            ))
        }
    };
    let evidence = esp_evidence(esp.as_deref())
        .map_err(|e| format!("the ESP's evidence does not read ({e}): nothing is installed"))?;
    if let HandoverFloor::Unreadable(why) = &evidence.floor {
        initwarn!("upgrade: the release floor does not read ({why}): hand-overs need a release key's downgrade permission");
    }
    let handover = verify_handover(
        Path::new(NEXT_DIR),
        version,
        keys,
        azlin_proto::version(),
        &evidence,
        &Machine::this(),
        !crate::s3d::BUILD.is_dev(),
        azlin_proto::units::UnixSecs::new(crate::util::now()),
    )?;
    let bytes = handover.kernel;
    let cur = current_slot();
    let next = other_slot(&cur);
    if let Some(esp) = &esp {
        let pending_evidence = serde_json::json!({
            "signed_floor": handover.signed_floor,
            "approvers": handover.approvers.as_ref().map(|a| a.doc.clone()),
        })
        .to_string();
        let hold = ESP.hold().map_err(|e| format!("remount rw: {e}"))?;
        let slot_dir = esp.join(format!("slot-{next}"));
        let r = std::fs::create_dir_all(&slot_dir)
            .and_then(|_| {
                crate::util::durable::DurableFile::new(slot_dir.join(SLOT_KERNEL)).replace(&bytes)
            })
            .and_then(|_| {
                crate::util::durable::DurableFile::new(slot_dir.join(SLOT_VERSION))
                    .replace(format!("{version}\n").as_bytes())
            })
            // the new release starts with the settings of this one, in a file of its own
            .and_then(|_| super::own_settings::copy(Path::new(ESP_MOUNT), &cur, next))
            .and_then(|_| {
                crate::util::durable::DurableFile::new(esp.join(PENDING_EVIDENCE))
                    .replace(pending_evidence.as_bytes())
            })
            .and_then(|_| {
                crate::util::durable::DurableFile::new(esp.join("pending"))
                    .replace(format!("{next}\n{version}\n").as_bytes())
            });
        drop(hold);
        r.map_err(|e| format!("slot {next}: {e}"))?;
        initlog!("upgrade: {version} written to slot {next}, promotion pending");
    } else {
        initlog!("upgrade: no ESP (direct kernel boot); kexec without a slot");
    }
    let cmdline = crate::s3d::upgrade::kexec_cmdline(
        &std::fs::read_to_string("/proc/cmdline").unwrap_or_default(),
        next,
    );
    load_or_withdraw(esp.as_deref(), &ESP, || {
        let c = std::ffi::CString::new(cmdline.clone()).map_err(|e| e.to_string())?;
        // kexec_file_load takes a file descriptor. Writing the checked bytes to a root-owned
        // file means s3d cannot swap the kernel between the check and the load.
        let staged = Path::new(super::RUN_DIR).join("kexec-kernel");
        crate::util::durable::DurableFile::secret(&staged)
            .replace(&bytes)
            .map_err(|e| format!("{}: {e}", staged.display()))?;
        let f = safe_fs::open_regular(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
        use std::os::fd::AsFd;
        crate::util::sys_raw::kexec_file_load(f.as_fd(), &c)
            .map_err(|e| format!("kexec_file_load: {e}"))
    })?;
    initlog!("upgrade: kernel {version} loaded for kexec ({cmdline})");
    Ok(())
}

/// Runs `load` (the kexec load of the staged kernel); when it fails after the ESP recorded the
/// hand-over, withdraws that ([`withdraw_pending`]). The load's error, and the withdrawal's when
/// that failed too.
fn load_or_withdraw(
    esp: Option<&Path>,
    rw: &EspRw,
    load: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let Err(e) = load() else {
        return Ok(());
    };
    match esp.map(|p| withdraw_pending(p, rw)) {
        Some(Err(w)) => Err(format!("{e}; the pending promotion stays in the ESP: {w}")),
        _ => Err(e),
    }
}

/// What [`stage_and_load`] recorded in the ESP for a hand-over whose kernel did not load goes
/// again: `pending` and the pending evidence (DURABLE27 round 2, a K4 pattern: `pending` stayed,
/// naming a slot this boot never ran, so the next boot reported the rollback of a release that
/// never came up, and a crash loop of the running release read it as that one's). The slot's
/// kernel stays: the slot is not the default, and the next hand-over writes it again.
fn withdraw_pending(esp: &Path, rw: &EspRw) -> Result<(), String> {
    let _hold = rw.hold().map_err(|e| format!("remount rw: {e}"))?;
    for name in ["pending", PENDING_EVIDENCE] {
        crate::util::durable::DurableFile::new(esp.join(name))
            .remove()
            .map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

/// What to do about a release whose s3d keeps crashing or hanging, or that, pending, never served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rollback {
    /// Nothing to roll back to, or a rollback already happened lately: stay, and say why.
    Stay(String),
    /// The release came by kexec and is not promoted: the cold-boot default is still the old
    /// slot, a reboot is the rollback.
    Reboot,
    /// The release was promoted: make `slot` the default again, then reboot.
    SwitchTo(String),
}

/// A rollback that makes the other slot the default is not repeated within this long (no ping-pong
/// between two bad slots). s3d does not hand over to a release it already handed over to for as long
/// (`s3d::upgrade::HANDOVER_QUIET`, REVIEW28 B2-2): one period, one owner, so the old release
/// cannot start the bad one again before init may roll it back once more. A pending release's
/// reboot into the old default changes no default and is not held by it (X-DELTA-NODE2-2).
pub const ROLLBACK_QUIET_SECS: azlin_proto::units::Secs = crate::s3d::upgrade::HANDOVER_QUIET;

/// A promoted release is switched away from automatically only this long after its promotion. A
/// release that ran well that long and then crash-loops (a crash, hang or OOM someone may be
/// provoking) stays: rolling back by itself would hand them an older, maybe vulnerable release
/// (M04). The node stays down and pages; an operator decides.
pub const ROLLBACK_WINDOW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(86_400);

/// What init knows when something sets a rollback off ([`rollback_decision`]): why, and what the
/// ESP and the boot menu say about the slots.
#[derive(Debug, Clone)]
pub struct SlotFacts<'a> {
    /// What set it off: a crash loop, a run of hung starts, or a pending release past its deadline.
    pub why: RollbackWhy,
    /// The slot the ESP's `pending` file names: a kexec'd release before its promotion. Absent: no
    /// such file, or it names nothing. Failed: it does not read.
    pub pending: Read<&'a str>,
    /// The slot this boot runs.
    pub cur: &'a str,
    /// The other slot's kernel: found, absent (the slot holds none) or failed (the stat fails: a slot that cannot be
    /// looked at is no slot without a kernel).
    pub other_kernel: Read<()>,
    /// Seconds since the last rollback; none: never.
    pub last_rollback_age: Option<u64>,
    /// Seconds since `cur` was promoted; none: no record of it.
    pub promoted_age: Option<u64>,
    /// The release the other slot holds; none: not recorded.
    pub other_version: Option<&'a str>,
    /// The slot the boot menu names as the cold-boot default (`limine.conf`'s `default_entry`,
    /// [`default_slot`]); none: it does not read.
    pub default_slot: Option<&'a str>,
    /// The highest floor a signed manifest set (`image-floor`): no release below it runs.
    /// Absent before the first signed manifest; failed when the ESP's evidence does not read
    /// (K5: read as "no floor", a crash loop rolled back below it).
    pub signed_floor: Read<&'a str>,
}

/// The rollback decision, ONE function over what set it off and the marks (ARCH29 C8: it was two
/// patches, X-DELTA-NODE-INIT-5's deadline and X-DELTA-NODE-INIT-10's half promoted slot, and the
/// deadline's check stood inline in the code that reads the ESP, with no test).
///
/// A slot is in one of three states, from the ESP's `pending` file and the boot menu's default:
/// **pending** (`pending` names `cur`, the slot this boot runs, and the menu boots the other slot:
/// the cold-boot default is still the old slot), **half promoted** (`pending` names `cur` and the
/// menu boots `cur` already: the promotion flipped the menu and a later record failed) and
/// **promoted** (anything else - the file is absent, names the other slot, or does not read: a
/// pending file that does not read is no pending slot for a crash loop, as it always was).
///
/// | set off by      | pending  | half promoted | promoted                           |
/// |-----------------|----------|---------------|------------------------------------|
/// | crashes, hangs  | `Reboot` | switch        | switch within the window           |
/// | never healthy   | `Reboot` | `Stay`        | `Stay`; so when `pending` is unread |
///
/// A pending release falls back by a reboot whatever the last rollback was: the cold-boot default is
/// still the old slot, nothing flips, so nothing can ping-pong - and the release that fails now is
/// a different one from the release the last rollback threw out (X-DELTA-NODE2-2: the quiet period
/// held a second, different release that failed within a day of the first on the slot for good). Every cell
/// that makes the other slot the default first checks that no rollback was made within
/// [`ROLLBACK_QUIET_SECS`] (no ping-pong between two bad slots).
/// A switch needs a kernel in the other slot, a promotion recorded within [`ROLLBACK_WINDOW_SECS`]
/// (age 0 for a half promoted slot), a release recorded in the other slot, and that release not
/// below the signed floor (K5: a floor that does not read, or a version that does not compare,
/// stays).
///
/// - A pending release falls back by a reboot into the old default.
/// - A half promoted slot is switched away from, never rebooted into: the menu boots it already, and
///   a reboot would boot the crash-looping slot again and spend the quiet period (X-DELTA-NODE-INIT-10).
/// - The deadline of a pending release (X-DELTA-NODE-INIT-5) is for a release that never served. One
///   that was promoted meanwhile, or half promoted (the promotion thread flips the menu only after
///   the soak), served for its soak: what happens to it later is the crash-loop rule's.
pub fn rollback_decision(f: &SlotFacts<'_>) -> Rollback {
    let cur = f.cur;
    let other = other_slot(cur);
    let pending_here = matches!(&f.pending, Read::Found(p) if *p == cur);
    let half_promoted = pending_here && f.default_slot == Some(cur);
    if matches!(f.why, RollbackWhy::NeverHealthy { .. }) {
        let stays = match &f.pending {
            Read::Found(_) if half_promoted => Some(format!(
                "the boot menu names slot {cur} already: it served for its soak and is promoted \
                 (the promotion is not finished); the deadline of a pending release does not \
                 apply to it"
            )),
            Read::Found(_) if pending_here => None,
            Read::Found(p) => Some(format!(
                "slot {cur} is not pending any more (pending names slot {p}): it was promoted \
                 meanwhile, or the other slot came up"
            )),
            Read::Absent => Some(format!(
                "nothing is pending any more: slot {cur} was promoted meanwhile"
            )),
            Read::Failed(why) => Some(format!(
                "pending does not read ({why}): nothing is known of slot {cur}'s promotion"
            )),
        };
        if let Some(why) = stays {
            return Rollback::Stay(why);
        }
    }
    // a pending release reboots into the old default, which changes no default: no quiet period
    if pending_here && !half_promoted {
        return Rollback::Reboot;
    }
    if let Some(age) = f
        .last_rollback_age
        .filter(|a| *a < ROLLBACK_QUIET_SECS.get())
    {
        return Rollback::Stay(format!(
            "rolled back {age} s ago already: staying on slot {cur} (no ping-pong between two bad \
             slots)"
        ));
    }
    // a half promoted slot was made the default during this boot: promoted as of just now
    let promoted_age = if half_promoted {
        Some(0)
    } else {
        f.promoted_age
    };
    match &f.other_kernel {
        Read::Found(()) => {}
        Read::Absent => {
            return Rollback::Stay(format!(
                "slot {other} holds no kernel: nothing to roll back to"
            ))
        }
        // X-ARCH30-3A-17: the same stay, with the sentence that is true (it said "holds no kernel" for a stat that failed)
        Read::Failed(why) => {
            return Rollback::Stay(format!(
                "slot {other}'s kernel cannot be looked at ({why}): no automatic switch to it"
            ))
        }
    }
    match promoted_age {
        None => {
            return Rollback::Stay(format!(
                "no record of when slot {cur} was promoted: no automatic switch to slot {other}"
            ))
        }
        Some(age) if age > ROLLBACK_WINDOW_SECS.get() => {
            return Rollback::Stay(format!(
                "slot {cur} was promoted {age} s ago, past the {ROLLBACK_WINDOW_SECS} s window: \
                 no automatic switch to an older release",
                ROLLBACK_WINDOW_SECS = ROLLBACK_WINDOW_SECS.get()
            ))
        }
        Some(_) => {}
    }
    let Some(version) = f.other_version else {
        return Rollback::Stay(format!(
            "the release in slot {other} is not recorded: no automatic switch to it"
        ));
    };
    // K5: the floor is checked on what reads. Evidence that does not read is no "no floor" (a
    // hand-over refuses everything on it), and a version that does not parse is no "not below"
    let floor = match &f.signed_floor {
        Read::Found(fl) => Some(*fl),
        Read::Absent => None,
        Read::Failed(why) => {
            return Rollback::Stay(format!(
                "the signed floor does not read ({why}): no automatic switch to slot {other}"
            ))
        }
    };
    if let Some(floor) = floor {
        use azlin_proto::release::version_key;
        match (version_key(version), version_key(floor)) {
            (Some(v), Some(fl)) if v < fl => {
                return Rollback::Stay(format!(
                "slot {other} holds {version}, below the signed floor {floor}: it never runs again"
            ))
            }
            (Some(_), Some(_)) => {}
            _ => {
                return Rollback::Stay(format!(
                    "slot {other} holds {version:?}, which does not compare with the signed floor \
                     {floor:?}: no automatic switch to it"
                ))
            }
        }
    }
    Rollback::SwitchTo(other.to_string())
}

/// The release a slot holds: `slot-<x>/version`, written when the kernel is staged there.
pub(super) const SLOT_VERSION: &str = "version";
/// The kernel a slot holds: `slot-<x>/kernel` in the ESP (the layout of `image/mkdisk.sh` and
/// limine.conf), not the hand-over's file of the same name in `/run/azlin/next`.
pub(super) const SLOT_KERNEL: &str = "kernel";
/// The ESP's record of the last promotion: `<unix secs> <slot> <version>`.
const PROMOTED_FILE: &str = "promoted";

/// Records that `slot` was promoted with `version` now ([`PROMOTED_FILE`]); `rw` holds the ESP
/// read-write ([`ESP`]; a fake in the tests).
fn record_promotion_with(esp: &Path, slot: &str, version: &str, rw: &EspRw) -> Result<(), String> {
    let _hold = rw.hold().map_err(|e| format!("remount rw: {e}"))?;
    let line = format!("{} {slot} {version}\n", crate::util::now());
    crate::util::durable::DurableFile::new(esp.join(PROMOTED_FILE))
        .replace(line.as_bytes())
        .map_err(|e| e.to_string())
}

/// Seconds since `slot` was promoted, from [`PROMOTED_FILE`]; none when it names another slot or
/// does not read.
fn promoted_age(esp: &Path, slot: &str, now: i64) -> Option<u64> {
    let t = safe_fs::read_regular_string(&esp.join(PROMOTED_FILE), SMALL_CAP).ok()?;
    let mut f = t.split_whitespace();
    let at: i64 = f.next()?.parse().ok()?;
    // a stamp ahead of this clock (an RTC behind, no SNTP yet) says nothing about the age: none,
    // so no automatic switch; before, it read as age 0 and put a weeks-old promotion back
    // inside the rollback window (TESTREVIEW27 upgrade.rs:922)
    (f.next()? == slot && at <= now).then(|| now.saturating_sub(at).max(0) as u64)
}

/// The ESP's record of the last rollback: `<unix secs> <from> <to>`.
const ROLLBACK_FILE: &str = "rollback";

/// How long before `now` the rollback in the record `text` (`<unix secs> <from> <to>`) happened;
/// none when the record names no time, or a time ahead of this clock: a stamp from the future says
/// nothing about the age, as [`promoted_age`] reads it (REVIEW28 X-AR2-C8). It was turned into an
/// age of 0, "rolled back just now", with `.max(0)`, so the quiet period after a rollback
/// ([`ROLLBACK_QUIET_SECS`]) held for as long as a stamp from a wrong-RTC boot stayed in the
/// future, and a crash-looping node stayed on its bad slot.
fn rollback_age(text: &str, now: UnixSecs<NodeClock>) -> Option<Secs> {
    let at: i64 = text.split_whitespace().next()?.parse().ok()?;
    now.since(UnixSecs::new(at))
}

/// What the ESP and the boot menu say, read for [`rollback_decision`]; [`SlotFacts`] borrows it. The
/// only place the decision's marks are read: the decision itself is pure.
struct SlotReads {
    pending: Read<String>,
    other_kernel: Read<()>,
    last_rollback_age: Option<Secs>,
    promoted_age: Option<Secs>,
    other_version: Option<String>,
    default_slot: Option<&'static str>,
    signed_floor: Read<String>,
}

/// The kernel `slot` holds in the ESP `esp`: `Found`, `Absent` (no such file) or `Failed` (the stat fails).
fn kernel_in(esp: &Path, slot: &str) -> Read<()> {
    let p = esp.join(format!("slot-{slot}")).join(SLOT_KERNEL);
    match crate::util::present::file(&p) {
        Ok(true) => Read::Found(()),
        Ok(false) => Read::Absent,
        Err(e) => Read::Failed(format!("{}: {e}", p.display())),
    }
}

impl SlotReads {
    /// The marks in the ESP `esp` and the boot menu `conf` as of the unix second `now`, for the slot
    /// `cur`.
    fn read(esp: &Path, conf: &Path, cur: &str, now: UnixSecs<NodeClock>) -> SlotReads {
        let other = other_slot(cur);
        // a pending file that does not read is a state of its own, never an absent file: a release
        // that never served is not given up on what could not be read
        let pending = match std::fs::read_to_string(esp.join("pending")) {
            Ok(text) => match text.lines().next().map(str::trim).filter(|l| !l.is_empty()) {
                Some(slot) => Read::Found(slot.to_string()),
                None => Read::Absent,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Absent,
            Err(e) => Read::Failed(format!("{}/pending: {e}", esp.display())),
        };
        let other_kernel = kernel_in(esp, other);
        let last_rollback_age = std::fs::read_to_string(esp.join(ROLLBACK_FILE))
            .ok()
            .and_then(|t| rollback_age(&t, now));
        let other_version = safe_fs::read_regular_string(
            &esp.join(format!("slot-{other}")).join(SLOT_VERSION),
            SMALL_CAP,
        )
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
        // K5: evidence that does not read stays failed (the decision stays), never "no floor"
        let signed_floor = match esp_evidence(Some(esp)) {
            Ok(e) => match e.signed_floor {
                Some(f) => Read::Found(f),
                None => Read::Absent,
            },
            Err(why) => Read::Failed(why),
        };
        // the menu's default: a pending slot the menu names already is half promoted
        let menu = std::fs::read_to_string(conf)
            .ok()
            .and_then(|text| default_slot(&text));
        SlotReads {
            pending,
            other_kernel,
            last_rollback_age,
            promoted_age: promoted_age(esp, cur, now.get()).map(Secs::new),
            other_version,
            default_slot: menu,
            signed_floor,
        }
    }

    /// The facts [`rollback_decision`] takes: these marks and what set the rollback off.
    fn facts<'a>(&'a self, cur: &'a str, why: RollbackWhy) -> SlotFacts<'a> {
        SlotFacts {
            why,
            pending: self.pending.as_ref().map(String::as_str),
            cur,
            other_kernel: self.other_kernel.clone(),
            last_rollback_age: self.last_rollback_age.map(Secs::get),
            promoted_age: self.promoted_age.map(Secs::get),
            other_version: self.other_version.as_deref(),
            default_slot: self.default_slot,
            signed_floor: self.signed_floor.as_ref().map(String::as_str),
        }
    }
}

/// Called when s3d crash-loops on this slot (`supervisor::CRASH_LOOP_STARTS` failed starts within
/// ten minutes, or `supervisor::HANG_STARTS` starts that hung within three hours), or when a pending
/// release has not served for its soak by its deadline ([`RollbackWhy`]). Reads the marks
/// ([`SlotReads`]), decides with [`rollback_decision`] - the one place the decision is made, the
/// deadline's "is it pending still" included - and returns how to go down, or None to stay; the
/// reason is logged. Without an ESP (a direct kernel boot) there is nothing to roll back to; an ESP
/// that cannot be looked at is said, and no rollback is made now (the loop asks again). When the node
/// goes down for a rollback, the boot status says `rollback:<release>`.
pub fn crash_loop_rollback(why: RollbackWhy) -> Option<sys::Power> {
    let cur = current_slot();
    let esp = match esp() {
        Read::Found(p) => p,
        Read::Absent => return None,
        // no rollback now, and said: the main loop asks again after `ROLLBACK_RECHECK` (it was `None` without a word)
        Read::Failed(why_not) => {
            initwarn!("upgrade: {why} on slot {cur}; no rollback: the ESP cannot be looked at ({why_not})");
            return None;
        }
    };
    let now = crate::util::now();
    let reads = SlotReads::read(&esp, &limine_conf(), &cur, UnixSecs::new(now));
    let decision = rollback_decision(&reads.facts(&cur, why));
    let other = other_slot(&cur);
    let record = |to: &str| -> Result<(), String> {
        let _hold = ESP.hold().map_err(|e| format!("remount rw: {e}"))?;
        crate::util::durable::DurableFile::new(esp.join(ROLLBACK_FILE))
            .replace(format!("{now} {cur} {to}\n").as_bytes())
            .map_err(|e| e.to_string())
    };
    let release = azlin_proto::version();
    match decision {
        Rollback::Stay(reason) => {
            initwarn!("upgrade: {why} on slot {cur}; no rollback: {reason}");
            None
        }
        Rollback::Reboot => {
            initwarn!("upgrade: {why} on slot {cur} before its promotion: rebooting into the default slot {other}");
            if let Err(e) = record(other) {
                initwarn!("upgrade: recording the rollback: {e}");
            }
            super::status::set_upgrade(Some(format!("rollback:{release}")));
            Some(sys::Power::Reboot)
        }
        Rollback::SwitchTo(slot) => {
            initwarn!(
                "upgrade: {why} on slot {cur}: slot {slot} becomes the default again, rebooting"
            );
            match promote(&esp, &slot) {
                Ok(()) => {
                    if let Err(e) = record(&slot) {
                        initwarn!("upgrade: recording the rollback: {e}");
                    }
                    super::status::set_upgrade(Some(format!("rollback:{release}")));
                    Some(sys::Power::Reboot)
                }
                Err(e) => {
                    initwarn!("upgrade: making slot {slot} the default: {e}; staying");
                    None
                }
            }
        }
    }
}

/// Tells s3d the hand-over failed (`next/failed`, written without following anything s3d planted)
/// and takes `ready` away, so the loop does not try again until s3d hands over anew.
pub fn record_failure(why: &str) {
    record_failure_in(Path::new(NEXT_DIR), why);
}

/// [`record_failure`] in the hand-over directory `dir`.
pub fn record_failure_in(dir: &Path, why: &str) {
    let failed = dir.join(next::FAILED);
    if let Err(e) = crate::util::durable::DurableFile::new(&failed).replace(why.as_bytes()) {
        initwarn!("upgrade: {}: {e}", failed.display());
    }
    let ready = dir.join(next::READY);
    match std::fs::remove_file(&ready) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => initwarn!("upgrade: {}: {e}", ready.display()),
    }
}

/// DURABLE27 round 2: the staging files a crash of an earlier boot's init left in the ESP (its
/// floor and evidence files, `pending`, a slot's kernel, and in `also`: limine.conf's directory;
/// a name of its own per replace, so nothing overwrites one) are removed at boot. The ESP is held
/// read-write only when there are some; their paths.
fn remove_esp_leftovers(esp: &Path, also: &[PathBuf], rw: &EspRw) -> Vec<PathBuf> {
    use crate::util::durable::{crash_leftovers, remove_crash_leftovers};
    let mut dirs = vec![esp.to_path_buf()];
    dirs.extend_from_slice(also);
    // X-ARCH30-3A-17 (C, no lint names `is_ok_and`): a folder of the ESP whose file type cannot be read, or an ESP that does
    // not list, is not searched this boot; the staging files a crash left stay (litter, never read by anything) and the next
    // boot looks again
    if let Ok(rd) = std::fs::read_dir(esp) {
        dirs.extend(
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path()),
        );
    }
    dirs.retain(|d| !crash_leftovers(d, None).is_empty());
    if dirs.is_empty() {
        return Vec::new();
    }
    let _hold = match rw.hold() {
        Ok(h) => h,
        Err(e) => {
            initwarn!("upgrade: the ESP's staging files a crash left stay: {e}");
            return Vec::new();
        }
    };
    let gone: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|d| remove_crash_leftovers(d, None))
        .collect();
    initwarn!(
        "upgrade: {} staging file(s) a crash left in the ESP removed: {gone:?}",
        gone.len()
    );
    gone
}

/// Runs once the boot is up, and handles a promotion the ESP has pending.
///
/// If it is for the slot we booted from, a thread promotes that slot once s3d has been healthy for
/// the soak time (`azlin.soak`, 600 s by default) and logship has shipped this boot's lines up to
/// then (it waits at most 30 minutes for that, and looks at the health again after the wait). The
/// promotion sets the boot menu's default, writes the records that vouch for it, and clears `pending`
/// last ([`promote_and_record`]): a promotion that left a record unwritten stays pending, and the
/// thread's next try or the next boot finishes it. If the old slot came up instead, the new release
/// did not make it: init reports the rollback and clears the pending promotion. Both show in the
/// boot status (`upgrade`).
///
/// Returns what it found ([`Bookkeeping`]): the pending release this boot runs (version and soak), for
/// the main loop's deadline ([`crate::contract::exit::PendingWatch`]: a pending release that never
/// serves for its soak is rolled back, X-DELTA-NODE-INIT-5); nothing pending (no ESP, no `pending`
/// file, or the other slot came up); or NOT KNOWN when the ESP or its `pending` file does not read:
/// an unreadable file is not "nothing pending" (X-DELTA-NODE3-5), the loop asks again and the node
/// counts as pending meanwhile.
pub fn after_boot() -> Bookkeeping {
    if started_by() == StartedBy::Iso {
        initwarn!("iso-in-drive: this server started from the ISO in its drive, which then started the release on its disk: take the ISO out, so that the next start needs only the disk");
    }
    let esp = Path::new(ESP_MOUNT).join("azlin");
    match std::fs::metadata(&esp) {
        Ok(m) if m.is_dir() => {}
        // no ESP to record a promotion on: nothing is pending
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Bookkeeping::Nothing,
        Ok(_) => {
            initwarn!("upgrade: {} is no directory", esp.display());
            return Bookkeeping::Unknown;
        }
        Err(e) => {
            initwarn!("upgrade: {}: {e}", esp.display());
            return Bookkeeping::Unknown;
        }
    }
    remove_esp_leftovers(&esp, &[Path::new(ESP_MOUNT).join("boot/limine")], &ESP);
    let pending = match read_pending_file(&esp) {
        PendingFile::Text(p) => p,
        PendingFile::Absent => return Bookkeeping::Nothing,
        PendingFile::Unreadable(e) => {
            initwarn!("upgrade: {}/pending: {e}; whether a release is pending is not known, and the node counts as pending until it is", esp.display());
            return Bookkeeping::Unknown;
        }
    };
    let mut lines = pending.lines();
    let (slot, version) = (
        lines.next().unwrap_or("").trim().to_string(),
        lines.next().unwrap_or("").trim().to_string(),
    );
    let cur = current_slot();
    if slot != cur {
        initwarn!(
            "upgrade: booted slot {cur} while slot {slot} ({version}) was pending: the new release did not come up; staying on {cur}"
        );
        super::status::set_upgrade(Some(format!("rollback:{version}")));
        let removed = ESP
            .hold()
            .and_then(|_hold| crate::util::durable::DurableFile::new(esp.join("pending")).remove());
        if let Err(e) = removed {
            initwarn!("upgrade: clearing the pending promotion: {e}");
        }
        return Bookkeeping::Nothing;
    }
    let soak = cmdline_value("azlin.soak")
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_SOAK.get());
    let watched = Pending {
        version: version.clone(),
        soak: Secs::new(soak),
    };
    super::status::set_upgrade(Some(format!("pending:{version}")));
    initlog!("upgrade: slot {cur} ({version}) is pending promotion after {soak} s of health");
    // the thread owns its copy; the slot is named again below if the thread cannot start
    let slot = cur.clone();
    let spawned = std::thread::Builder::new()
        .name("promote".into())
        .spawn(move || {
            let mut real = RealPromoter {
                esp,
                slot: slot.clone(),
                version: version.clone(),
            };
            let soak = Duration::from_secs(soak);
            let mut retry = Duration::from_secs(10);
            let mut logs_checked = false;
            loop {
                std::thread::sleep(retry);
                match promotion_pass(&mut real, soak, &mut logs_checked) {
                    Pass::Waiting => {}
                    Pass::Promoted => {
                        initlog!("upgrade: slot {slot} ({version}) promoted to the default");
                        super::status::set_upgrade(Some(format!("promoted:{version}")));
                        return;
                    }
                    Pass::Failed(e) => {
                        // Tried again after 1 min, 2 min, ..., at most every hour.
                        retry =
                            (retry.max(Duration::from_secs(30)) * 2).min(Duration::from_secs(3600));
                        initwarn!(
                            "upgrade: promoting slot {slot}: {e}; again in {} s",
                            retry.as_secs()
                        );
                    }
                }
            }
        });
    if let Err(e) = spawned {
        initwarn!("upgrade: no promotion thread ({e}): slot {cur} stays pending");
    }
    Bookkeeping::Found(watched)
}

/// What this server was switched on from.
pub(super) fn started_by() -> StartedBy {
    started_by_line(&std::fs::read_to_string("/proc/cmdline").unwrap_or_default())
}

/// The same from `line`, the command line of the kernel: the ISO adds a word to it when it starts the
/// release on the disk (`installer/disk.rs`).
pub(super) fn started_by_line(line: &str) -> StartedBy {
    match line
        .split_whitespace()
        .any(|word| word == azlin_proto::iso_start::STILL_THERE)
    {
        true => StartedBy::Iso,
        false => StartedBy::Disk,
    }
}

/// What the ESP's `pending` file says (X-DELTA-NODE3-5): its text, that there is no such file, or why
/// it could not be read. Told apart because only the second is "nothing pending".
#[derive(Debug, PartialEq, Eq)]
enum PendingFile {
    Text(String),
    Absent,
    Unreadable(String),
}

/// Reads `pending` in the ESP directory `esp`: a missing file is [`PendingFile::Absent`], any other
/// failure [`PendingFile::Unreadable`].
fn read_pending_file(esp: &Path) -> PendingFile {
    match std::fs::read_to_string(esp.join("pending")) {
        Ok(p) => PendingFile::Text(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PendingFile::Absent,
        Err(e) => PendingFile::Unreadable(e.to_string()),
    }
}

/// Moves the staged image's evidence (`pending-evidence`) into the ESP once it is promoted: the
/// signed floor only ever rises, the approver list only moves to a higher `seq`. `rw` holds the
/// ESP read-write ([`ESP`]; a fake in the tests).
fn record_evidence_with(esp: &Path, rw: &EspRw) -> Result<(), String> {
    let p = esp.join(PENDING_EVIDENCE);
    let text = match safe_fs::read_regular_string(&p, 2 << 20) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let held = esp_evidence(Some(esp))?;
    let _hold = rw.hold().map_err(|e| format!("remount rw: {e}"))?;
    if let Some(f) = v.get("signed_floor").and_then(serde_json::Value::as_str) {
        let higher = held
            .signed_floor
            .as_deref()
            .is_none_or(|h| azlin_proto::release::is_downgrade(h, f));
        if higher {
            crate::util::durable::DurableFile::new(esp.join(IMAGE_FLOOR_FILE))
                .replace(format!("{f}\n").as_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    if let Some(doc) = v.get("approvers").and_then(serde_json::Value::as_str) {
        let set = azlin_proto::approval::ApproverSet::parse(doc)?;
        if held.approvers.as_ref().is_none_or(|h| h.seq < set.seq) {
            crate::util::durable::DurableFile::new(esp.join(APPROVERS_FILE_ESP))
                .replace(doc.as_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    std::fs::remove_file(&p).map_err(|e| e.to_string())
}

/// The boot menu on the ESP: the cold-boot default is its `default_entry:` line.
fn limine_conf() -> PathBuf {
    Path::new(ESP_MOUNT).join("boot/limine/limine.conf")
}

/// Makes `slot` the cold-boot default in limine.conf and clears the pending promotion.
fn promote(esp: &Path, slot: &str) -> Result<(), String> {
    promote_with(&limine_conf(), esp, slot, &ESP)
}

/// [`promote`] of the limine.conf at `conf`, `rw` holding the ESP read-write ([`ESP`]; a fake in
/// the tests). Slot a is limine.conf's first entry, b its second (iso/image/limine.conf). A slot
/// that is neither, or a limine.conf without a `default_entry:` line, is refused and leaves the
/// pending promotion: a "promotion" that changed nothing would leave a later rollback booting the
/// same crash-looping slot (TESTREVIEW27 upgrade.rs:788).
fn promote_with(conf: &Path, esp: &Path, slot: &str, rw: &EspRw) -> Result<(), String> {
    // the release in that slot is not read here, so the menu names none
    let new = menu_text(conf, slot, None)?;
    let hold = rw.hold().map_err(|e| format!("remount rw: {e}"))?;
    let r = crate::util::durable::DurableFile::new(conf)
        .replace(new.as_bytes())
        .and_then(|_| crate::util::durable::DurableFile::new(esp.join("pending")).remove());
    drop(hold);
    r.map_err(|e| e.to_string())
}

/// The slot a limine.conf's `default_entry:` names: slot a is the first entry, b the second
/// ([`menu_text`]); none for any other number, no such line or text that is no number.
pub(super) fn default_slot(conf: &str) -> Option<&'static str> {
    let value = conf
        .lines()
        .find_map(|l| l.trim_start().strip_prefix("default_entry:"))?;
    match value.trim() {
        "1" => Some("a"),
        "2" => Some("b"),
        _ => None,
    }
}

/// The sentence that the boot loader shows while it starts `version`: the first thing on the server's
/// screen after its firmware. `image/menu.sh` writes it into a new image.
fn starting(version: Option<&str>) -> String {
    match version {
        Some(v) => format!("interface_branding: Azlin Storage {v} is starting"),
        None => "interface_branding: Azlin Storage is starting".to_string(),
    }
}

/// The text of the limine.conf at `conf` with `slot` as its default entry and `version`, the release in
/// that slot, in the sentence the boot loader shows ([`starting`]; an older image's menu has no such line
/// and gets none). An error when `slot` is neither a nor b, or the file has no `default_entry:` line to
/// change.
fn menu_text(conf: &Path, slot: &str, version: Option<&str>) -> Result<String, String> {
    let text = std::fs::read_to_string(conf).map_err(|e| format!("{}: {e}", conf.display()))?;
    let entry = match slot {
        "a" => 1,
        "b" => 2,
        other => return Err(format!("slot {other:?} is neither a nor b")),
    };
    if !text
        .lines()
        .any(|l| l.trim_start().starts_with("default_entry:"))
    {
        return Err(format!(
            "{}: no default_entry: line, so nothing would change",
            conf.display()
        ));
    }
    Ok(text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("default_entry:") {
                format!("default_entry: {entry}")
            } else if l.trim_start().starts_with("interface_branding:") {
                starting(version)
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n")
}

/// The promotion of `slot` (`version`) in an order a failure can be tried again from (REVIEW28
/// B7-11): the boot menu's default first, then the records that vouch for it - the promotion, the
/// release floor, the image's signed floor and approver list (`pending-evidence`) - and the
/// `pending` marker LAST. It used to go with the menu, and a record that then failed (the ESP busy,
/// a FAT error) was only warned of: at the next boot `after_boot` found no `pending`, the evidence
/// was never applied and the release floor stayed behind. Now `pending` stays until every record
/// is written; the thread tries the whole again, and so does the next boot, which finds it.
fn promote_and_record(esp: &Path, slot: &str, version: &str) -> Result<(), String> {
    promote_and_record_with(&limine_conf(), esp, slot, version, &ESP)
}

/// [`promote_and_record`] of the limine.conf at `conf`, `rw` holding the ESP read-write.
fn promote_and_record_with(
    conf: &Path,
    esp: &Path,
    slot: &str,
    version: &str,
    rw: &EspRw,
) -> Result<(), String> {
    let new = menu_text(conf, slot, Some(version))?;
    let _hold = rw.hold().map_err(|e| format!("remount rw: {e}"))?;
    crate::util::durable::DurableFile::new(conf)
        .replace(new.as_bytes())
        .map_err(|e| format!("{}: {e}", conf.display()))?;
    record_promotion_with(esp, slot, version, rw)
        .map_err(|e| format!("recording the promotion: {e}"))?;
    record_floor_with(esp, version, rw)
        .map_err(|e| format!("recording {version} as the release floor: {e}"))?;
    record_evidence_with(esp, rw)
        .map_err(|e| format!("recording {version}'s signed floor and approver list: {e}"))?;
    crate::util::durable::DurableFile::new(esp.join("pending"))
        .remove()
        .map_err(|e| format!("clearing the pending promotion: {e}"))
}

/// What the promotion thread needs of the world: the real one ([`RealPromoter`]), a fake in the
/// tests.
trait Promoter {
    /// How long s3d has served without a break; none when it does not serve.
    fn healthy_for(&self) -> Option<Duration>;
    /// Waits for logship to ship this boot's lines up to now, at most 30 minutes; whether it did.
    fn wait_for_logs(&mut self) -> bool;
    /// The promotion ([`promote_and_record`]).
    fn promote_and_record(&mut self) -> Result<(), String>;
}

/// What one look of the promotion thread came to.
#[derive(Debug, PartialEq, Eq)]
enum Pass {
    /// Not yet: s3d has not served for the soak.
    Waiting,
    /// The slot is the default and every record is written.
    Promoted,
    /// The promotion failed (why); it is tried again.
    Failed(String),
}

/// One look of the promotion thread. Promotes when s3d has served for `soak`, after logship has
/// shipped the boot's first lines (waited for once, at most 30 minutes) - and after the release has
/// been looked at AGAIN: the wait can take half an hour, and a release that degraded meanwhile
/// would have become the cold-boot default on a health reading from before it (REVIEW28 B7-11).
fn promotion_pass(p: &mut impl Promoter, soak: Duration, logs_checked: &mut bool) -> Pass {
    let healthy = |p: &dyn Fn() -> Option<Duration>| p().is_some_and(|h| h >= soak);
    if !healthy(&|| p.healthy_for()) {
        return Pass::Waiting;
    }
    // The new release's first-boot lines reach Turso before the slot counts as good.
    if !*logs_checked {
        *logs_checked = true;
        if !p.wait_for_logs() {
            initwarn!(
                "upgrade: logship did not confirm this boot's lines within 30 minutes; promoting anyway"
            );
        }
        if !healthy(&|| p.healthy_for()) {
            initwarn!("upgrade: the release stopped serving while logship was waited for; the soak starts again");
            return Pass::Waiting;
        }
    }
    match p.promote_and_record() {
        Ok(()) => Pass::Promoted,
        Err(e) => Pass::Failed(e),
    }
}

/// This node's ESP, health and ring.
struct RealPromoter {
    esp: PathBuf,
    slot: String,
    version: String,
}

impl Promoter for RealPromoter {
    fn healthy_for(&self) -> Option<Duration> {
        super::health::healthy_for()
    }

    fn wait_for_logs(&mut self) -> bool {
        let upto = super::ring::counters().0;
        super::ring::wait_shipped(upto, Duration::from_secs(30 * 60))
    }

    fn promote_and_record(&mut self) -> Result<(), String> {
        promote_and_record(&self.esp, &self.slot, &self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::relkey::{fixture, Purpose, ReleaseKey};
    use azlin_proto::units::UnixSecs;

    static CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());
    static FAIL_RO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn fake_remount(rw: bool) -> std::io::Result<()> {
        CALLS.lock().unwrap().push(rw);
        if !rw && FAIL_RO.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            FAIL_RO.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return Err(std::io::Error::from(rustix::io::Errno::BUSY));
        }
        Ok(())
    }

    static ESP_TEST: EspRw = EspRw::new(fake_remount);

    fn no_remount(_rw: bool) -> std::io::Result<()> {
        Ok(())
    }

    /// An ESP hold for the tests that write evidence: no remount, and none counted in [`CALLS`]
    /// (the tests of the hold itself read it).
    static ESP_QUIET: EspRw = EspRw::new(no_remount);

    static WITHDRAW_CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

    fn withdraw_remount(rw: bool) -> std::io::Result<()> {
        WITHDRAW_CALLS.lock().unwrap().push(rw);
        Ok(())
    }

    /// DURABLE27 round 2 (a K4 pattern): the hand-over writes `pending` to the ESP before the
    /// kernel is loaded for kexec. A load that failed left it there, naming a slot this boot never
    /// ran: the next boot reported the rollback of a release that never came up. Through the
    /// load's own wrapper: a failed load withdraws `pending` and the pending evidence (the ESP
    /// read-write only then), a load that worked keeps them.
    #[test]
    fn round2_a_kernel_that_does_not_load_withdraws_the_pending_promotion() {
        static ESP_W: EspRw = EspRw::new(withdraw_remount);
        let esp = tempfile::tempdir().unwrap();
        let pending = esp.path().join("pending");
        let evidence = esp.path().join(PENDING_EVIDENCE);
        let write = || {
            std::fs::write(&pending, b"b\n1.2.0\n").unwrap();
            std::fs::write(&evidence, b"{}").unwrap();
        };
        write();
        let r = load_or_withdraw(Some(esp.path()), &ESP_W, || Ok(()));
        assert_eq!(r, Ok(()));
        assert!(
            pending.exists() && evidence.exists(),
            "a loaded kernel's promotion went"
        );
        assert!(WITHDRAW_CALLS.lock().unwrap().is_empty());
        let r = load_or_withdraw(Some(esp.path()), &ESP_W, || {
            Err("kexec_file_load: EPERM".to_string())
        });
        assert_eq!(r, Err("kexec_file_load: EPERM".to_string()));
        assert!(
            !pending.exists(),
            "a kernel that did not load stays pending"
        );
        assert!(!evidence.exists());
        assert_eq!(*WITHDRAW_CALLS.lock().unwrap(), vec![true, false]);
        // without an ESP (a direct kernel boot) there is nothing to withdraw
        let r = load_or_withdraw(None, &ESP_W, || Err("kexec_file_load: EPERM".to_string()));
        assert_eq!(r, Err("kexec_file_load: EPERM".to_string()));
    }

    static LEFT_CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

    fn left_remount(rw: bool) -> std::io::Result<()> {
        LEFT_CALLS.lock().unwrap().push(rw);
        Ok(())
    }

    /// DURABLE27 round 2: a crash between a staging file's write and its rename left it in the
    /// ESP for good (a name of its own per replace). The boot removes each, in the ESP and its
    /// slot directories, with the ESP read-write only then; a boot with none never remounts it.
    #[test]
    fn round2_the_staging_files_a_crash_left_in_the_esp_go_at_boot() {
        static ESP_LEFT: EspRw = EspRw::new(left_remount);
        let esp = tempfile::tempdir().unwrap();
        std::fs::write(esp.path().join(IMAGE_FLOOR_FILE), b"1.0.0\n").unwrap();
        let limine = tempfile::tempdir().unwrap();
        let also = [limine.path().to_path_buf()];
        assert!(remove_esp_leftovers(esp.path(), &also, &ESP_LEFT).is_empty());
        assert!(
            LEFT_CALLS.lock().unwrap().is_empty(),
            "the ESP was remounted read-write for nothing"
        );
        let pending = esp.path().join("pending.0123456789abcdef.0.new");
        std::fs::write(&pending, b"b\n").unwrap();
        std::fs::create_dir_all(esp.path().join("slot-b")).unwrap();
        let kernel = esp
            .path()
            .join("slot-b")
            .join("kernel.0123456789abcdef.4.new");
        std::fs::write(&kernel, b"half a kernel").unwrap();
        let conf = limine.path().join("limine.conf.0123456789abcdef.1.new");
        std::fs::write(&conf, b"half a boot menu").unwrap();
        let gone = remove_esp_leftovers(esp.path(), &also, &ESP_LEFT);
        assert_eq!(gone.len(), 3, "{gone:?}");
        assert!(!pending.exists() && !kernel.exists() && !conf.exists());
        assert!(esp.path().join(IMAGE_FLOOR_FILE).exists());
        assert_eq!(*LEFT_CALLS.lock().unwrap(), vec![true, false]);
    }

    /// A crash-looping s3d on slot b, promoted an hour ago, with release 1.2.0 in slot a.
    fn facts() -> SlotFacts<'static> {
        SlotFacts {
            why: RollbackWhy::Crashes(5),
            pending: Read::Absent,
            cur: "b",
            other_kernel: Read::Found(()),
            last_rollback_age: None,
            promoted_age: Some(3600),
            other_version: Some("1.2.0"),
            default_slot: None,
            signed_floor: Read::Found("1.1.0"),
        }
    }

    #[test]
    fn a_crash_looping_release_before_its_promotion_reboots_into_the_old_default() {
        let f = SlotFacts {
            pending: Read::Found("b"),
            promoted_age: None,
            ..facts()
        };
        assert_eq!(rollback_decision(&f), Rollback::Reboot);
    }

    /// X-DELTA-NODE-INIT-5, from the main loop's question to the slot's decision: a pending release
    /// that exits 75 at every start (no crash loop to the window) is given up by the deadline, and
    /// the decision for that slot - pending, so the cold-boot default is still the old one - is a
    /// reboot into it. The same deadline for a slot that is not pending any more (it was promoted
    /// meanwhile) stays: before the decision was one function the job checked that inline, in the
    /// code that reads the ESP, and no test saw it. A rollback within the quiet period still stays.
    #[test]
    fn x_delta_node_init_5_the_deadline_of_a_pending_release_ends_in_a_reboot_into_the_old_slot() {
        use crate::contract::exit::{rollback_reason, CrashWindow, PendingWatch, EX_TEMPFAIL};
        let mut exits = CrashWindow::default();
        for i in 0..40u64 {
            exits.record_exit(Secs::new(i * 60), Some(EX_TEMPFAIL));
        }
        let mut watch = PendingWatch::new(&Pending {
            version: "2.0.0".into(),
            soak: DEFAULT_SOAK,
        });
        let hour = Secs::new(3600);
        let why = rollback_reason(Some(&exits), Some(&mut watch), hour, hour, None)
            .expect("an hour after the hand-over, never healthy");
        assert!(matches!(why, RollbackWhy::NeverHealthy { .. }), "{why:?}");
        let pending = SlotFacts {
            why,
            pending: Read::Found("b"),
            promoted_age: None,
            ..facts()
        };
        assert_eq!(rollback_decision(&pending), Rollback::Reboot);
        // promoted meanwhile (the promotion thread cleared `pending`, the promotion is recorded): it
        // served for its soak, the deadline is not its rule
        let promoted = SlotFacts {
            pending: Read::Absent,
            promoted_age: Some(30),
            ..pending.clone()
        };
        let Rollback::Stay(said) = rollback_decision(&promoted) else {
            panic!("a deadline switched a promoted release away");
        };
        assert!(said.contains("nothing is pending"), "{said}");
        // a rollback within the day does not hold a pending release: it falls back by a reboot into
        // the old default, which changes no default, and it is not the release the last rollback
        // threw out (X-DELTA-NODE2-2; it used to stay on the slot for good)
        let again = SlotFacts {
            last_rollback_age: Some(3600),
            ..pending
        };
        assert_eq!(rollback_decision(&again), Rollback::Reboot);
    }

    /// X-DELTA-NODE-INIT-10: since 73183c5c the promotion flips the menu FIRST and clears `pending`
    /// LAST, so for as long as a later record fails (the ESP busy, an FAT error) or the removal does -
    /// the thread retries at 60 s, 120 s, ... up to an hour - `pending` names a slot the menu already
    /// boots. A crash loop in that window was rolled back by `Reboot`: "rebooting into the default
    /// slot", which is the crash-looping one, a `rollback` record, the 24 h quiet period spent, and the
    /// next crash loop `Stay`. The slot the menu names is a promoted slot as of this boot's promotion, and
    /// the other slot becomes the default again. The facts are those of the real files of a promotion
    /// whose evidence record fails (the b7_11 test's), read as `crash_loop_rollback` reads them.
    #[test]
    fn x_delta_node_init_10_a_pending_slot_the_menu_names_already_is_switched_away_from_not_rebooted_into(
    ) {
        for (text, want) in [
            ("default_entry: 1\n", Some("a")),
            ("default_entry: 2\n", Some("b")),
            ("  default_entry:2\ntimeout: 5\n", Some("b")),
            ("default_entry: 3\n", None),
            ("default_entry: b\n", None),
            ("timeout: 5\n", None),
            ("", None),
        ] {
            assert_eq!(default_slot(text), want, "{text:?}");
        }
        assert_eq!(
            default_slot(include_str!("../../../../image/limine.conf")),
            Some("a"),
            "the image's menu boots slot a until a promotion says otherwise"
        );
        // a promotion whose last record fails: the menu names b, pending names b, the promotion is recorded
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("limine.conf");
        std::fs::write(&conf, include_str!("../../../../image/limine.conf")).unwrap();
        std::fs::write(d.path().join("pending"), "b\n1.3.0\n").unwrap();
        std::fs::write(d.path().join(PENDING_EVIDENCE), b"{ not json").unwrap();
        std::fs::create_dir(d.path().join("slot-a")).unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_KERNEL), b"kernel").unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_VERSION), b"1.2.0\n").unwrap();
        promote_and_record_with(&conf, d.path(), "b", "1.3.0", &ESP_QUIET).unwrap_err();
        // read the way crash_loop_rollback reads them
        let reads = SlotReads::read(d.path(), &conf, "b", UnixSecs::new(crate::util::now()));
        let facts = reads.facts("b", RollbackWhy::Crashes(5));
        assert_eq!(facts.default_slot, Some("b"));
        assert_eq!(facts.pending, Read::Found("b"));
        assert!(facts.promoted_age.is_some(), "the promotion was recorded");
        assert_eq!(
            rollback_decision(&facts),
            Rollback::SwitchTo("a".into()),
            "the menu boots this slot already: a reboot would boot it again"
        );
        // without the record of the promotion (it was the record that failed) the slot is promoted as of now
        let unrecorded = SlotFacts {
            promoted_age: None,
            ..facts.clone()
        };
        assert_eq!(
            rollback_decision(&unrecorded),
            Rollback::SwitchTo("a".into())
        );
        // the menu still names the other slot, or does not read: a pending slot is a reboot, as before
        for default_slot in [Some("a"), None] {
            let f = SlotFacts {
                default_slot,
                ..facts.clone()
            };
            assert_eq!(rollback_decision(&f), Rollback::Reboot, "{default_slot:?}");
        }
        // the quiet period holds for the half-promoted slot too, and so does the rest of the rules
        let again = SlotFacts {
            last_rollback_age: Some(3600),
            ..facts.clone()
        };
        assert!(matches!(rollback_decision(&again), Rollback::Stay(_)));
        let alone = SlotFacts {
            other_kernel: Read::Absent,
            ..facts
        };
        assert!(matches!(rollback_decision(&alone), Rollback::Stay(_)));
    }

    /// X-DELTA-NODE2-2: the quiet period of a rollback was keyed on the age of the last record alone,
    /// before the state of the slot. Release v2 crash-loops on node A and is rolled back at 10:50; the
    /// fix, v3, is handed over at 12:05, is pending, and crash-loops, hangs or never serves: the
    /// decision answered `Stay("rolled back 4500 s ago already")` for every cause, and the main loop
    /// took the answer for the rest of the boot (the next test), so the node stayed on v3, s3d down,
    /// until someone reset it (the cold-boot default is the old release). A pending release falls
    /// back by a reboot into the old default, which flips nothing and cannot ping-pong. Through the
    /// marks the way `crash_loop_rollback` reads them from the ESP and the menu (the real files, a
    /// rollback record of 75 minutes ago), for every cause; the control at the same age is every
    /// state that makes the other slot the default, which stays in its quiet period.
    #[test]
    fn x_delta_node2_2_a_pending_release_that_fails_within_a_day_of_a_rollback_is_rolled_back() {
        let d = tempfile::tempdir().unwrap();
        let now = crate::util::now();
        let conf = d.path().join("limine.conf");
        std::fs::write(&conf, include_str!("../../../../image/limine.conf")).unwrap();
        // v3 is pending on slot b; slot a holds v1 (above the signed floor) and a kernel
        std::fs::write(d.path().join("pending"), "b\n3.0.0\n").unwrap();
        std::fs::create_dir(d.path().join("slot-a")).unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_KERNEL), b"kernel").unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_VERSION), b"1.2.0\n").unwrap();
        // v2 was rolled back 4,500 s ago
        std::fs::write(
            d.path().join(ROLLBACK_FILE),
            format!("{} b a\n", now - 4500),
        )
        .unwrap();
        let reads = SlotReads::read(d.path(), &conf, "b", UnixSecs::new(now));
        let age = reads.last_rollback_age.map(Secs::get);
        assert!(
            age.is_some_and(|a| (4500..4510).contains(&a)),
            "the record's age: {age:?}"
        );
        // the deadline as the loop makes it: the watch the bookkeeping built, no s3d at all
        // (X-DELTA-NODE2-3), 3,100 s of kernel uptime
        let mut up = crate::contract::exit::Upgrade::new();
        up.bookkeeping_done(
            Bookkeeping::Found(Pending {
                version: "3.0.0".into(),
                soak: DEFAULT_SOAK,
            }),
            std::time::Instant::now(),
        );
        let never = up
            .rollback_due(
                None,
                Secs::new(3100),
                Secs::new(3100),
                None,
                std::time::Instant::now(),
            )
            .expect("the pending release's deadline");
        assert!(
            matches!(never, RollbackWhy::NeverHealthy { .. }),
            "{never:?}"
        );
        for why in [RollbackWhy::Crashes(5), RollbackWhy::Hangs(3), never] {
            let facts = reads.facts("b", why);
            assert_eq!(facts.pending, Read::Found("b"));
            assert_eq!(
                rollback_decision(&facts),
                Rollback::Reboot,
                "{why:?}: a pending release that failed 75 minutes after a rollback was left on the slot"
            );
        }
        // the quiet period still holds the cells that make the other slot the default: this slot
        // promoted (the pending mark gone) and crash-looping within a day of the rollback stays
        std::fs::remove_file(d.path().join("pending")).unwrap();
        std::fs::write(
            d.path().join(PROMOTED_FILE),
            format!("{} b 3.0.0\n", now - 600),
        )
        .unwrap();
        let reads = SlotReads::read(d.path(), &conf, "b", UnixSecs::new(now));
        let Rollback::Stay(why) = rollback_decision(&reads.facts("b", RollbackWhy::Crashes(5)))
        else {
            panic!("a promoted release was switched away from within a day of a rollback");
        };
        assert!(why.contains("rolled back"), "{why}");
    }

    /// X-DELTA-NODE3-5 (Linux-only, like `init/`): `after_boot` read the ESP's `pending` file with every
    /// error but "not found" answered as "nothing pending" for the whole boot. The read is told apart now:
    /// a file that is not there is `Absent` (nothing pending), its text is `Text`, and any other failure -
    /// here a directory where the file should be, which reads with an error that is not "not found" - is
    /// `Unreadable`, which `after_boot` answers as [`Bookkeeping::Unknown`]. RED by the old read (an
    /// unreadable file answered with nothing): there is no `Unreadable` to find.
    #[test]
    fn x_delta_node3_5_a_pending_file_that_does_not_read_is_not_an_absent_one() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_pending_file(d.path()), PendingFile::Absent);
        std::fs::write(d.path().join("pending"), "b\n3.0.0\n").unwrap();
        assert_eq!(
            read_pending_file(d.path()),
            PendingFile::Text("b\n3.0.0\n".into())
        );
        std::fs::remove_file(d.path().join("pending")).unwrap();
        std::fs::create_dir(d.path().join("pending")).unwrap();
        assert!(
            matches!(read_pending_file(d.path()), PendingFile::Unreadable(_)),
            "a pending file that does not read was taken for none"
        );
    }

    /// X-ARCH30-3A-17 (upgrade.rs `esp()`; Linux-only like `init/`): the ESP's folder was looked at with `Path::is_dir`, which
    /// reads a stat that FAILS as "no ESP: a direct kernel boot". The hand-over then judged the image against an OPEN floor
    /// (neither the release floor nor the signed floor) and kexec'd without recording the promotion as pending, the one thing a
    /// rollback goes by. Now the look is three-way: found, absent (a direct kernel boot, as before), or failed, which refuses
    /// the hand-over before anything is read or written ("nothing is installed") and is said by a rollback that cannot be made.
    /// Through the two functions init calls (`stage_and_load`, `crash_loop_rollback`), with a planted EIO on the look of
    /// `/boot/esp/azlin`. RED by reasoning: the old look was `Path::is_dir`, which no plant reaches, so the hand-over went on
    /// to read `/run/azlin/next` and failed there with a sentence about a manifest, and the plant never fired.
    #[test]
    fn x_arch30_3a_17_an_esp_that_cannot_be_looked_at_refuses_the_handover_and_is_no_direct_boot() {
        let folder = Path::new(ESP_MOUNT).join("azlin");
        let planted = crate::util::present::fault::plant(&folder);
        let e = stage_and_load("9.9.9", &[]).expect_err(
            "a hand-over whose ESP cannot be looked at was staged as if there were none",
        );
        assert!(e.contains("the ESP cannot be looked at"), "{e}");
        assert!(e.contains("nothing is installed"), "{e}");
        assert!(e.contains(&folder.display().to_string()), "{e}");
        assert_eq!(
            planted.fired(),
            1,
            "the hand-over's look did not go through util::present"
        );
        // a rollback that cannot look at the ESP makes none, and the look is the typed one
        assert!(crash_loop_rollback(RollbackWhy::Crashes(5)).is_none());
        assert_eq!(
            planted.fired(),
            2,
            "the rollback's look did not go through util::present"
        );
        drop(planted);
    }

    /// The three answers of the ESP look ([`esp_in`]) on a folder of its own: no folder is no ESP (a direct kernel boot),
    /// the folder is found, and a mount point that is a regular file - the stat of `<file>/azlin` fails with ENOTDIR, as root
    /// too - is a failed look, which names the path.
    #[test]
    fn x_arch30_3a_17_the_esp_look_tells_found_absent_and_failed_apart() {
        let mount = tempfile::tempdir().unwrap();
        assert_eq!(esp_in(mount.path()), Read::Absent);
        std::fs::create_dir(mount.path().join("azlin")).unwrap();
        assert_eq!(
            esp_in(mount.path()),
            Read::Found(mount.path().join("azlin"))
        );
        let file = mount.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        let Read::Failed(why) = esp_in(&file) else {
            panic!("a stat that fails was read as 'no ESP'");
        };
        assert!(
            why.contains(&file.join("azlin").display().to_string()),
            "{why}"
        );
    }

    /// X-ARCH30-3A-17 (upgrade.rs, the other slot's kernel; Linux-only like `init/`): `other_bootable` was `is_file()`, which
    /// reads a stat that FAILS as "the slot holds no kernel", and the rollback stayed with "slot a holds no kernel: nothing to
    /// roll back to" - a sentence about a slot nobody could look at, which sends the operator to re-flash a slot that may be
    /// fine. The stay is the same (no switch to a slot that cannot be looked at) and the sentence is true now; a slot with no
    /// kernel still says the old one and a slot with a kernel is switched to. Through the marks as `crash_loop_rollback` reads
    /// them (`SlotReads::read`) and decides (`rollback_decision`): a regular file where `slot-a/` should be makes the stat of
    /// `slot-a/kernel` fail with ENOTDIR, as root too. RED by reasoning: the old field was a bool, so the failed look said
    /// "holds no kernel".
    #[test]
    fn x_arch30_3a_17_a_slot_whose_kernel_cannot_be_looked_at_is_not_a_slot_that_holds_none() {
        let d = tempfile::tempdir().unwrap();
        let now = crate::util::now();
        let conf = d.path().join("limine.conf");
        std::fs::write(&conf, include_str!("../../../../image/limine.conf")).unwrap();
        // slot b was promoted ten minutes ago and crash-loops; slot a is where it would go back to
        std::fs::write(
            d.path().join(PROMOTED_FILE),
            format!("{} b 3.0.0\n", now - 600),
        )
        .unwrap();
        let decide = || {
            let reads = SlotReads::read(d.path(), &conf, "b", UnixSecs::new(now));
            let decision = rollback_decision(&reads.facts("b", RollbackWhy::Crashes(5)));
            (reads.other_kernel.clone(), decision)
        };
        // no slot-a at all: it holds no kernel (the old sentence, still true)
        let (kernel, decision) = decide();
        assert_eq!(kernel, Read::Absent);
        let Rollback::Stay(why) = decision else {
            panic!("{decision:?}");
        };
        assert!(why.contains("holds no kernel"), "{why}");
        // a regular file where the folder should be: the stat of slot-a/kernel fails
        std::fs::write(
            d.path().join("slot-a"),
            b"a file where the folder should be",
        )
        .unwrap();
        let (kernel, decision) = decide();
        assert!(matches!(kernel, Read::Failed(_)), "{kernel:?}");
        let Rollback::Stay(why) = decision else {
            panic!("{decision:?}");
        };
        assert!(why.contains("cannot be looked at"), "{why}");
        assert!(
            !why.contains("holds no kernel"),
            "a stat that failed was told as 'holds no kernel': {why}"
        );
        // control: slot a holds a kernel and its release: the switch is made
        std::fs::remove_file(d.path().join("slot-a")).unwrap();
        std::fs::create_dir(d.path().join("slot-a")).unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_KERNEL), b"kernel").unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_VERSION), b"1.2.0\n").unwrap();
        let (kernel, decision) = decide();
        assert_eq!(kernel, Read::Found(()));
        assert_eq!(decision, Rollback::SwitchTo("a".into()));
    }

    /// What a cell of the rollback truth table comes to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Do {
        Reboot,
        Switch,
        Stay,
    }

    /// The kind of `r`; a switch is to slot a (the tests' current slot is b).
    fn done(r: &Rollback) -> Do {
        match r {
            Rollback::Reboot => Do::Reboot,
            Rollback::SwitchTo(slot) => {
                assert_eq!(slot, "a", "cur is b: the other slot is a");
                Do::Switch
            }
            Rollback::Stay(_) => Do::Stay,
        }
    }

    /// The `pending` mark of a cell: "b" names this slot, "a" the other one, "" is no file and "!"
    /// a file that does not read.
    fn pend(code: &str) -> Read<&'static str> {
        match code {
            "b" => Read::Found("b"),
            "a" => Read::Found("a"),
            "" => Read::Absent,
            _ => Read::Failed("Input/output error".into()),
        }
    }

    /// ARCH29 C8: ONE decision over what set the rollback off and what the ESP and the boot menu say
    /// about the slot (X-DELTA-NODE-INIT-5's deadline and X-DELTA-NODE-INIT-10's half promoted slot
    /// were two patches, the deadline's check inline in the code that reads the ESP). Every cell of
    /// (why x pending x menu) is written out. This slot is b, promoted an hour ago; slot a holds
    /// 1.2.0, above the floor. RED by reasoning: `SlotFacts` has no `why` on the old code, and
    /// the cells of a deadline with a half promoted slot (a switch, where the release had served)
    /// and of one with a pending file that does not read were nobody's.
    #[test]
    fn x_delta_node_init_5_10_c8_every_cell_of_the_rollback_truth_table() {
        let crashes = RollbackWhy::Crashes(5);
        let hangs = RollbackWhy::Hangs(3);
        let never = RollbackWhy::NeverHealthy {
            after: Secs::new(3600),
            deadline: Secs::new(3000),
        };
        use Do::{Reboot as R, Stay as S, Switch as W};
        // (set off by, `pending`, the menu boots, what is done)
        let table: [(RollbackWhy, &str, Option<&str>, Do); 36] = [
            // a crash loop: a pending slot is a reboot unless the menu boots it already (then it is
            // promoted as of this boot); every other state is a promoted slot's switch
            (crashes, "b", None, R),
            (crashes, "b", Some("a"), R),
            (crashes, "b", Some("b"), W),
            (crashes, "a", None, W),
            (crashes, "a", Some("a"), W),
            (crashes, "a", Some("b"), W),
            (crashes, "", None, W),
            (crashes, "", Some("a"), W),
            (crashes, "", Some("b"), W),
            (crashes, "!", None, W),
            (crashes, "!", Some("a"), W),
            (crashes, "!", Some("b"), W),
            // starts that hang: the same slot rules
            (hangs, "b", None, R),
            (hangs, "b", Some("a"), R),
            (hangs, "b", Some("b"), W),
            (hangs, "a", None, W),
            (hangs, "a", Some("a"), W),
            (hangs, "a", Some("b"), W),
            (hangs, "", None, W),
            (hangs, "", Some("a"), W),
            (hangs, "", Some("b"), W),
            (hangs, "!", None, W),
            (hangs, "!", Some("a"), W),
            (hangs, "!", Some("b"), W),
            // the deadline of a pending release that never served: only a slot that IS pending is
            // rolled back (by a reboot); promoted meanwhile, half promoted (it served), pending on the
            // other slot, or a pending file nobody could read, it stays
            (never, "b", None, R),
            (never, "b", Some("a"), R),
            (never, "b", Some("b"), S),
            (never, "a", None, S),
            (never, "a", Some("a"), S),
            (never, "a", Some("b"), S),
            (never, "", None, S),
            (never, "", Some("a"), S),
            (never, "", Some("b"), S),
            (never, "!", None, S),
            (never, "!", Some("a"), S),
            (never, "!", Some("b"), S),
        ];
        for (why, pending, menu, want) in table {
            let f = SlotFacts {
                why,
                pending: pend(pending),
                default_slot: menu,
                ..facts()
            };
            assert_eq!(
                done(&rollback_decision(&f)),
                want,
                "{why:?}, pending {pending:?}, the menu boots {menu:?}"
            );
        }
        // the rules after the state: the quiet period holds for every state that makes the other
        // slot the default and for every cause - a PENDING release is no such state: its reboot
        // into the old default flips nothing, so a rollback a minute ago does not hold it
        // (X-DELTA-NODE2-2: a different release that failed within a day of a rollback was never
        // rolled back) - and a slot without a kernel beside it leaves only a pending release
        // something to do (its cold-boot default is the other slot already)
        for why in [crashes, hangs, never] {
            for (pending, menu, state) in [
                ("b", Some("a"), "pending"),
                ("b", Some("b"), "half promoted"),
                ("", Some("b"), "promoted"),
            ] {
                let base = SlotFacts {
                    why,
                    pending: pend(pending),
                    default_slot: menu,
                    ..facts()
                };
                let quiet = SlotFacts {
                    last_rollback_age: Some(60),
                    ..base.clone()
                };
                assert_eq!(
                    done(&rollback_decision(&quiet)),
                    if state == "pending" {
                        Do::Reboot
                    } else {
                        Do::Stay
                    },
                    "{why:?}, {state}, rolled back a minute ago"
                );
                let alone = SlotFacts {
                    other_kernel: Read::Absent,
                    ..base
                };
                let want = if state == "pending" {
                    Do::Reboot
                } else {
                    Do::Stay
                };
                assert_eq!(
                    done(&rollback_decision(&alone)),
                    want,
                    "{why:?}, {state}, no kernel in the other slot"
                );
            }
        }
    }

    /// ARCH29 C8, the table of `rollback_decision`'s doc comment, every cell, from the evidence the main
    /// loop has to the decision: the cause is made by the REAL trigger (`rollback_reason` over a
    /// `CrashWindow` and a `PendingWatch`: five failed starts, three hung starts in three hours, a
    /// pending release that exits 75 and never serves past its deadline), the slot's state by the
    /// marks the ESP and the menu hold (pending, half promoted, promoted, and a pending file that does
    /// not read), and the rules after the state - the quiet period, the other slot's kernel, the
    /// signed floor - for every cause. NODE-INIT-5 (the deadline), NODE-INIT-10 (the half promoted
    /// slot) and NODE-DATA-5 (the hung starts) were three patches; this is their one table. RED by
    /// reasoning: on the code before the one function the `never healthy x half promoted` cell was a
    /// switch (the deadline's guard ran in the code that reads the ESP and let it through).
    #[test]
    fn x_delta_node_init_5_10_node_data_5_c8_the_doc_table_from_the_window_to_the_decision() {
        use crate::contract::exit::{
            rollback_reason, CrashWindow, PendingWatch, EX_FAILED, EX_SOFTWARE, EX_TEMPFAIL,
        };
        let min = |m: u64| Secs::new(m * 60);
        let pending = Pending {
            version: "2.0.0".into(),
            soak: DEFAULT_SOAK,
        };
        // the three causes, each made by the trigger the main loop asks
        let crashes = {
            let mut w = CrashWindow::default();
            for t in 0..5 {
                w.record_exit(Secs::new(100 + t), Some(EX_FAILED));
            }
            rollback_reason(Some(&w), None, min(5), min(5), None)
        };
        let hangs = {
            let mut w = CrashWindow::default();
            for m in [20, 40, 60] {
                w.record_exit(min(m), Some(EX_SOFTWARE));
            }
            rollback_reason(Some(&w), None, min(61), min(61), None)
        };
        let never = {
            let mut w = CrashWindow::default();
            for i in 0..30 {
                w.record_exit(Secs::new(i * 100), Some(EX_TEMPFAIL));
            }
            let mut watch = PendingWatch::new(&pending);
            rollback_reason(Some(&w), Some(&mut watch), min(60), min(60), None)
        };
        assert_eq!(crashes, Some(RollbackWhy::Crashes(5)));
        assert_eq!(hangs, Some(RollbackWhy::Hangs(3)));
        assert!(
            matches!(never, Some(RollbackWhy::NeverHealthy { .. })),
            "{never:?}"
        );
        let causes = [
            ("crashes", crashes.expect("five failed starts")),
            ("hangs", hangs.expect("three hung starts")),
            ("never healthy", never.expect("past the deadline")),
        ];
        // the states, as (pending file, the menu's default), cur is b
        // the doc table: (cause, state) -> what is done; the unread pending file is the doc's
        // "promoted" column for a crash loop and a stay for the deadline
        use Do::{Reboot as R, Stay as S, Switch as W};
        let states = [
            ("pending", "b", Some("a")),
            ("half promoted", "b", Some("b")),
            ("promoted", "", Some("b")),
            ("pending file unread", "!", Some("b")),
        ];
        let table = [
            ("crashes", [R, W, W, W]),
            ("hangs", [R, W, W, W]),
            ("never healthy", [R, S, S, S]),
        ];
        for (cause, row) in table {
            let why = causes.iter().find(|(c, _)| *c == cause).unwrap().1;
            for ((state, pending_mark, menu), want) in states.iter().zip(row) {
                let f = SlotFacts {
                    why,
                    pending: pend(pending_mark),
                    default_slot: *menu,
                    ..facts()
                };
                assert_eq!(
                    done(&rollback_decision(&f)),
                    want,
                    "{cause} x {state}: {:?}",
                    rollback_decision(&f)
                );
            }
        }
        // the rules after the state, for every cause: a rollback a minute ago stays whatever the
        // state that would make the other slot the default (a switch, a stay); a pending slot is
        // none of those - it reboots into the old default whatever the last rollback was
        // (X-DELTA-NODE2-2). A slot promoted past the window, a release below the signed floor, or
        // a floor that does not read stay too - for the states that switch (a pending slot
        // reboots into the old default whatever the other slot holds)
        for (cause, why) in causes {
            for (state, pending_mark, menu) in states {
                let base = SlotFacts {
                    why,
                    pending: pend(pending_mark),
                    default_slot: menu,
                    ..facts()
                };
                let quiet = SlotFacts {
                    last_rollback_age: Some(60),
                    ..base.clone()
                };
                let base_does = done(&rollback_decision(&base));
                assert_eq!(
                    done(&rollback_decision(&quiet)),
                    if base_does == R { R } else { S },
                    "{cause} x {state}: a minute after a rollback"
                );
                let switches = base_does == W;
                for (what, f) in [
                    (
                        "promoted past the window",
                        SlotFacts {
                            promoted_age: Some(ROLLBACK_WINDOW_SECS.get() + 1),
                            ..base.clone()
                        },
                    ),
                    (
                        "the other release below the floor",
                        SlotFacts {
                            signed_floor: Read::Found("1.3.0"),
                            ..base.clone()
                        },
                    ),
                    (
                        "a floor that does not read",
                        SlotFacts {
                            signed_floor: Read::Failed("EIO".into()),
                            ..base.clone()
                        },
                    ),
                ] {
                    // a half promoted slot is promoted as of now: its age is not in the marks
                    let expected = if switches
                        && !(what == "promoted past the window" && state == "half promoted")
                    {
                        S
                    } else {
                        done(&rollback_decision(&base))
                    };
                    assert_eq!(
                        done(&rollback_decision(&f)),
                        expected,
                        "{cause} x {state}: {what}"
                    );
                }
            }
        }
    }

    /// The marks as `crash_loop_rollback` reads them (`SlotReads::read`, the one place the decision's
    /// files are read) and what the table makes of them: a `pending` that is absent, empty, names this
    /// slot or the other one, and one that does not read - a directory where the file should be -
    /// which is a state of its own: a release that never served is not given up on what could not be
    /// read, and a crash loop reads it as no pending slot, as it always did.
    #[test]
    fn x_delta_node_init_5_10_c8_the_marks_are_read_into_the_table() {
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("limine.conf");
        std::fs::write(&conf, "default_entry: 1\n").unwrap();
        std::fs::create_dir(d.path().join("slot-a")).unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_KERNEL), b"kernel").unwrap();
        std::fs::write(d.path().join("slot-a").join(SLOT_VERSION), b"1.2.0\n").unwrap();
        let never = RollbackWhy::NeverHealthy {
            after: Secs::new(3600),
            deadline: Secs::new(3000),
        };
        let decide = |why: RollbackWhy| {
            let reads = SlotReads::read(d.path(), &conf, "b", UnixSecs::new(1_000_000));
            let pending = reads.pending.clone();
            (pending, rollback_decision(&reads.facts("b", why)))
        };
        let said = |r: &Rollback| match r {
            Rollback::Stay(why) => why.clone(),
            other => format!("{other:?}"),
        };
        // no file: nothing is pending, and there is no record of a promotion either
        let (pending, now_never) = decide(never);
        assert_eq!(pending, Read::Absent);
        assert!(
            said(&now_never).contains("nothing is pending"),
            "{now_never:?}"
        );
        let (_, crash) = decide(RollbackWhy::Crashes(5));
        assert!(said(&crash).contains("no record"), "{crash:?}");
        // this slot is pending (the menu boots slot a): both causes are a reboot into it
        let file = d.path().join("pending");
        std::fs::write(&file, "b\n1.3.0\n").unwrap();
        for why in [never, RollbackWhy::Crashes(5), RollbackWhy::Hangs(3)] {
            let (pending, r) = decide(why);
            assert_eq!(pending, Read::Found("b".to_string()));
            assert_eq!(r, Rollback::Reboot, "{why:?}");
        }
        // an empty file names nothing
        std::fs::write(&file, "\n").unwrap();
        assert_eq!(decide(never).0, Read::Absent);
        // the other slot is the pending one: this one is not
        std::fs::write(&file, "a\n1.3.0\n").unwrap();
        let (pending, r) = decide(never);
        assert_eq!(pending, Read::Found("a".to_string()));
        assert!(said(&r).contains("not pending any more"), "{r:?}");
        // a file that does not read: its own state
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let (pending, r) = decide(never);
        assert!(matches!(pending, Read::Failed(_)), "{pending:?}");
        assert!(said(&r).contains("does not read"), "{r:?}");
        let (_, crash) = decide(RollbackWhy::Crashes(5));
        assert!(
            said(&crash).contains("no record"),
            "a crash loop takes it for no pending slot: {crash:?}"
        );
    }

    #[test]
    fn a_crash_looping_promoted_release_makes_the_other_slot_the_default_again() {
        assert_eq!(rollback_decision(&facts()), Rollback::SwitchTo("a".into()));
        let f = SlotFacts {
            cur: "a",
            last_rollback_age: Some(ROLLBACK_QUIET_SECS.get() + 1),
            ..facts()
        };
        assert_eq!(rollback_decision(&f), Rollback::SwitchTo("b".into()));
    }

    #[test]
    fn no_rollback_without_a_kernel_in_the_other_slot_or_right_after_one() {
        let f = SlotFacts {
            other_kernel: Read::Absent,
            ..facts()
        };
        assert!(matches!(rollback_decision(&f), Rollback::Stay(_)));
        // a promoted slot that crash-loops within a day of a rollback stays: the switch would make
        // the other slot the default again (no ping-pong between two bad slots)
        let f = SlotFacts {
            last_rollback_age: Some(3600),
            ..facts()
        };
        let Rollback::Stay(why) = rollback_decision(&f) else {
            panic!("a second rollback within a day");
        };
        assert!(why.contains("rolled back"), "{why}");
        // a pending release is another matter (X-DELTA-NODE2-2): its reboot into the old default
        // flips nothing and it is not the release the last rollback threw out
        let pending = SlotFacts {
            pending: Read::Found("b"),
            last_rollback_age: Some(3600),
            ..facts()
        };
        assert_eq!(rollback_decision(&pending), Rollback::Reboot);
    }

    /// M04: a crash, hang or OOM loop someone can provoke made the other slot the default at any
    /// time after a promotion, whatever it held. A node now switches back only within a day of
    /// the promotion, and never to a release that is unknown or below the signed floor: it stays
    /// (down, paging) and an operator decides.
    #[test]
    fn a_crash_loop_never_rolls_back_past_the_window_or_below_the_floor() {
        let late = SlotFacts {
            promoted_age: Some(ROLLBACK_WINDOW_SECS.get() + 1),
            ..facts()
        };
        let Rollback::Stay(why) = rollback_decision(&late) else {
            panic!("a rollback weeks after the promotion");
        };
        assert!(why.contains("window"), "{why}");
        let unrecorded = SlotFacts {
            promoted_age: None,
            ..facts()
        };
        assert!(matches!(rollback_decision(&unrecorded), Rollback::Stay(_)));
        let below = SlotFacts {
            signed_floor: Read::Found("1.3.0"),
            ..facts()
        };
        let Rollback::Stay(why) = rollback_decision(&below) else {
            panic!("a rollback below the signed floor");
        };
        assert!(why.contains("below the signed floor"), "{why}");
        let unknown = SlotFacts {
            other_version: None,
            ..facts()
        };
        assert!(matches!(rollback_decision(&unknown), Rollback::Stay(_)));
        // no signed floor yet: the window alone decides
        let open = SlotFacts {
            signed_floor: Read::Absent,
            ..facts()
        };
        assert_eq!(rollback_decision(&open), Rollback::SwitchTo("a".into()));
    }

    /// K5 (TESTREVIEW27 init/upgrade.rs:886): the floor check of a crash-loop rollback fails
    /// closed. A release in the other slot whose version does not parse is not "not below the
    /// floor" (`is_downgrade` said false and the node switched to it), and evidence that does not
    /// read is not "no floor" (the rollback read it as `.ok()`, while a hand-over refuses
    /// everything on it). Both stay; with the same facts read, the rollback goes ahead.
    #[test]
    fn a_rollback_stays_when_the_other_slots_version_or_the_floor_does_not_read() {
        assert_eq!(
            rollback_decision(&facts()),
            Rollback::SwitchTo("a".into()),
            "setup: the facts read and allow the switch"
        );
        let garbage = SlotFacts {
            other_version: Some("garbage"),
            ..facts()
        };
        let Rollback::Stay(why) = rollback_decision(&garbage) else {
            panic!("K5: a version that does not parse was taken as above the floor");
        };
        assert!(why.contains("does not compare"), "{why}");
        let unread = SlotFacts {
            signed_floor: Read::Failed("/esp/approvers: Input/output error".into()),
            ..facts()
        };
        let Rollback::Stay(why) = rollback_decision(&unread) else {
            panic!("K5: an unreadable floor was taken as none");
        };
        assert!(why.contains("does not read"), "{why}");
        // without a floor a version that does not parse is judged by the window alone, as before
        let open = SlotFacts {
            other_version: Some("garbage"),
            signed_floor: Read::Absent,
            ..facts()
        };
        assert_eq!(rollback_decision(&open), Rollback::SwitchTo("a".into()));
    }

    #[test]
    fn the_promotion_record_names_its_slot_and_age() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PROMOTED_FILE), "1000 b 1.3.0\n").unwrap();
        assert_eq!(promoted_age(dir.path(), "b", 4600), Some(3600));
        assert_eq!(promoted_age(dir.path(), "a", 4600), None, "another slot's");
        std::fs::write(dir.path().join(PROMOTED_FILE), "garbage").unwrap();
        assert_eq!(promoted_age(dir.path(), "b", 4600), None);
    }

    /// TESTREVIEW27 (upgrade.rs:922): a promotion stamped ahead of this clock has no age (not 0),
    /// so a crash loop under a clock that runs behind is no reason to switch back to the older
    /// slot.
    #[test]
    fn a_promotion_stamped_in_the_future_has_no_age() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PROMOTED_FILE), "5600 b 1.3.0\n").unwrap();
        assert_eq!(promoted_age(dir.path(), "b", 4600), None, "1000 s ahead");
        assert_eq!(promoted_age(dir.path(), "b", 5600), Some(0), "just now");
        let facts = SlotFacts {
            why: RollbackWhy::Crashes(5),
            pending: Read::Absent,
            default_slot: None,
            cur: "b",
            other_kernel: Read::Found(()),
            last_rollback_age: None,
            promoted_age: promoted_age(dir.path(), "b", 4600),
            other_version: Some("1.2.0"),
            signed_floor: Read::Absent,
        };
        assert!(
            matches!(rollback_decision(&facts), Rollback::Stay(_)),
            "a future promotion stamp switched slots"
        );
    }

    /// REVIEW28 X-AR2-C8: the record of the last rollback, like the promotion's, has no age when
    /// its stamp is ahead of this clock. It read as age 0 (`.max(0)`), so the 24 h quiet rule held
    /// for as long as the stamp stayed in the future and a crash-looping node written during a
    /// wrong-RTC boot stayed on its bad slot.
    #[test]
    fn x_ar2_c8_a_rollback_stamped_in_the_future_has_no_age() {
        let at = |t: i64| UnixSecs::<NodeClock>::new(t);
        assert_eq!(
            rollback_age("1000 b a\n", at(4600)),
            Some(Secs::new(3600)),
            "an hour ago"
        );
        assert_eq!(rollback_age("4600 b a\n", at(4600)), Some(Secs::ZERO));
        assert_eq!(
            rollback_age("5600 b a\n", at(4600)),
            None,
            "1000 s ahead of the clock"
        );
        assert_eq!(rollback_age("garbage", at(4600)), None);
        assert_eq!(rollback_age("", at(4600)), None);
        // through the decision: with a future stamp the crash loop rolls back, with a recent one
        // (the same stamp read on a clock that has caught up) it stays
        let facts = |age: Option<Secs>| SlotFacts {
            last_rollback_age: age.map(Secs::get),
            ..facts()
        };
        assert_eq!(
            rollback_decision(&facts(rollback_age("5600 b a", at(4600)))),
            Rollback::SwitchTo("a".into()),
            "a future stamp held the quiet period"
        );
        let Rollback::Stay(why) = rollback_decision(&facts(rollback_age("5600 b a", at(5700))))
        else {
            panic!("a rollback 100 s ago was repeated");
        };
        assert!(why.contains("rolled back"), "{why}");
    }

    /// TESTREVIEW27 (upgrade.rs:1306): a manifest signed with a strange version (a line break, a
    /// path) that s3d hands over under that same version - so no mismatch refuses it - is refused
    /// by the plain-token check itself.
    #[test]
    fn a_signed_manifest_with_a_strange_version_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public];
        let esp = open_esp();
        // the control: a plain version signed the same way is taken
        handover(d.path(), "v2.1.0", b"k", &k, Channel::Dev);
        verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0),
        )
        .expect("a plain version");
        for bad in ["v3\nslot b", "../v3", "v3 x"] {
            handover(d.path(), bad, b"k", &k, Channel::Dev);
            let why = verify_handover(
                d.path(),
                bad,
                &keys,
                "v1",
                &esp,
                &machine(),
                false,
                UnixSecs::new(0),
            )
            .expect_err(bad);
            assert!(why.contains("is not a release version"), "{bad:?}: {why}");
        }
    }

    #[test]
    fn the_esp_stays_read_write_while_anyone_writes_and_goes_read_only_after_the_last() {
        CALLS.lock().unwrap().clear();
        {
            let a = ESP_TEST.hold().unwrap();
            let b = ESP_TEST.hold().unwrap(); // The promotion, while a node.toml change writes.
            drop(a);
            assert_eq!(
                *CALLS.lock().unwrap(),
                vec![true],
                "read-only under a writer"
            );
            drop(b);
        }
        assert_eq!(*CALLS.lock().unwrap(), vec![true, false]);
        // A read-only remount that fails is tried again when the next holder leaves.
        CALLS.lock().unwrap().clear();
        FAIL_RO.store(1, std::sync::atomic::Ordering::SeqCst);
        drop(ESP_TEST.hold().unwrap());
        drop(ESP_TEST.hold().unwrap());
        assert_eq!(*CALLS.lock().unwrap(), vec![true, false, false]);
    }

    static FLUSHES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

    fn flush_and_remount(rw: bool) -> std::io::Result<()> {
        FLUSHES
            .lock()
            .unwrap()
            .push(if rw { "remount rw" } else { "remount ro" });
        Ok(())
    }

    fn flush_esp_alone() -> std::io::Result<()> {
        FLUSHES.lock().unwrap().push("flush the ESP");
        Ok(())
    }

    /// REVIEW28 B7-16: the last holder of the ESP flushed with the global sync(2), which waits for
    /// every mounted disk, and one that cannot flush held it for good. It flushes the ESP's file
    /// system alone now, once, after the last holder and before the read-only remount - and not at
    /// a holder that leaves while another writes. Mutation check, written down and run by hand: put
    /// the global flush back in `release` and the flush of the ESP alone is not called.
    #[test]
    fn b7_16_the_last_holder_flushes_the_esp_alone_then_goes_read_only() {
        static ESP_FLUSH: EspRw = EspRw::with_flush(flush_and_remount, flush_esp_alone);
        FLUSHES.lock().unwrap().clear();
        let a = ESP_FLUSH.hold().unwrap();
        let b = ESP_FLUSH.hold().unwrap();
        drop(a);
        assert_eq!(*FLUSHES.lock().unwrap(), ["remount rw"], "a writer is left");
        drop(b);
        assert_eq!(
            *FLUSHES.lock().unwrap(),
            ["remount rw", "flush the ESP", "remount ro"]
        );
    }

    fn key() -> (ReleaseKey, String) {
        fixture(Purpose::Release, 7)
    }

    use azlin_proto::image::{Artifact, Channel, CoveredProfile, ImageManifest, FORMAT};

    /// A hand-over as s3d leaves it: the kernel, the signed manifest of a `channel` image at
    /// `version`, no approval.
    fn handover(
        dir: &Path,
        version: &str,
        kernel: &[u8],
        signer: &ReleaseKey,
        channel: Channel,
    ) -> Vec<u8> {
        let m = ImageManifest {
            format: FORMAT.into(),
            image_slug: "generic-x86-v1".into(),
            version: version.into(),
            arch: "x86".into(),
            cpu_baseline: "v1".into(),
            commit: "c".into(),
            source_date_epoch: 1,
            inputs: Default::default(),
            channel,
            approvers_min: 1,
            trust: None,
            floor: (channel == Channel::Release).then(|| "v1".to_string()),
            min_from: None,
            drivers: vec!["virtio-pci".into()],
            firmware: vec![],
            profiles: vec![CoveredProfile {
                slug: "qemu-x86-v1-virtio".into(),
                devices_sha256: "0".repeat(64),
            }],
            artifacts: vec![Artifact::of("kernel", kernel)],
        };
        let bytes = m.to_bytes();
        for f in ["approvals", "approvers.json", DOWNGRADE_FILE] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        std::fs::write(dir.join("kernel"), kernel).unwrap();
        std::fs::write(dir.join("manifest.json"), &bytes).unwrap();
        std::fs::write(
            dir.join("manifest.sig"),
            azlin_proto::image::sign_image(signer, &bytes),
        )
        .unwrap();
        bytes
    }

    fn open_esp() -> EspEvidence {
        EspEvidence {
            floor: HandoverFloor::Open,
            signed_floor: None,
            approvers: None,
        }
    }

    fn machine() -> Machine {
        Machine {
            arch: Some(azlin_proto::profile::Arch::X86),
            cpu: Some(azlin_proto::profile::CpuLevel::V2),
            pci: Some(vec![azlin_proto::profile::PciFunction {
                class: "0x020000".into(),
                driver: Some("virtio-pci".into()),
            }]),
        }
    }

    #[test]
    fn init_kexecs_only_a_kernel_the_release_key_signed_for_that_version() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public.clone()];
        let esp = open_esp();
        handover(d.path(), "v2.1.0", b"the kernel", &k, Channel::Dev);
        let ok = verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0),
        )
        .unwrap();
        assert_eq!(ok.kernel, b"the kernel");
        // the kernel s3d leaves is not the one listed
        std::fs::write(d.path().join("kernel"), b"another kernel").unwrap();
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_err());
        // s3d names another version than the signed manifest
        handover(d.path(), "v2.0.9", b"the kernel", &k, Channel::Dev);
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_err());
        // a key the image does not trust, or none at all
        let (other, _) = fixture(Purpose::Release, 8);
        handover(d.path(), "v2.1.0", b"the kernel", &other, Channel::Dev);
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_err());
        handover(d.path(), "v2.1.0", b"the kernel", &k, Channel::Dev);
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &[],
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_err());
        // this machine is arm64: an x86 image is refused (check 2)
        let arm = Machine {
            arch: Some(azlin_proto::profile::Arch::Arm64),
            cpu: None,
            pci: None,
        };
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &arm,
            false,
            UnixSecs::new(0)
        )
        .is_err());
        // its disk controller's driver is not in the image (check 5)
        let hba = Machine {
            pci: Some(vec![azlin_proto::profile::PciFunction {
                class: "0x010400".into(),
                driver: Some("megaraid_sas".into()),
            }]),
            ..machine()
        };
        let why = verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &esp,
            &hba,
            false,
            UnixSecs::new(0),
        )
        .unwrap_err();
        assert!(why.contains("megaraid_sas"), "{why}");
    }

    /// s3d is the half that asks; init has the last word on which version runs. A validly signed
    /// older release is refused against what runs and against the ESP floor, unless the release
    /// key's permission for that version is handed over with it.
    #[test]
    fn init_refuses_a_validly_signed_older_release_without_a_downgrade_permission() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public];
        handover(d.path(), "v2.0.9", b"the old kernel", &k, Channel::Dev);
        let esp = open_esp();
        // a release build judges the version of any image
        let why = verify_handover(
            d.path(),
            "v2.0.9",
            &keys,
            "v2.1.0",
            &esp,
            &machine(),
            true,
            UnixSecs::new(0),
        )
        .unwrap_err();
        assert!(
            why.contains("check 1"),
            "a dev image on a release build is refused first: {why}"
        );
        let floor = EspEvidence {
            floor: HandoverFloor::At("v2.1.0".into()),
            ..open_esp()
        };
        handover(d.path(), "v2.0.9", b"the old kernel", &k, Channel::Release);
        let why = verify_handover(
            d.path(),
            "v2.0.9",
            &keys,
            "v2.0.0",
            &floor,
            &machine(),
            false,
            UnixSecs::new(0),
        )
        .unwrap_err();
        assert!(why.contains("below"), "{why}");
        std::fs::write(
            d.path().join(DOWNGRADE_FILE),
            azlin_proto::release::sign_downgrade(&k, "v2.0.9"),
        )
        .unwrap();
        let why = verify_handover(
            d.path(),
            "v2.0.9",
            &keys,
            "v2.1.0",
            &floor,
            &machine(),
            false,
            UnixSecs::new(0),
        )
        .unwrap_err();
        assert!(
            why.contains("check 7"),
            "the permission passes check 3; the approval is next: {why}"
        );
        // a signed floor holds against the permission
        let signed = EspEvidence {
            signed_floor: Some("v2.1.0".into()),
            ..floor
        };
        handover(d.path(), "v2.0.9", b"the old kernel", &k, Channel::Release);
        std::fs::write(
            d.path().join(DOWNGRADE_FILE),
            azlin_proto::release::sign_downgrade(&k, "v2.0.9"),
        )
        .unwrap();
        let why = verify_handover(
            d.path(),
            "v2.0.9",
            &keys,
            "v2.1.0",
            &signed,
            &machine(),
            false,
            UnixSecs::new(0),
        )
        .unwrap_err();
        assert!(why.contains("no permission lifts it"), "{why}");
    }

    #[test]
    fn a_dev_image_needs_no_approval_on_a_dev_build() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        handover(d.path(), "v-chaos-3", b"k", &k, Channel::Dev);
        assert!(verify_handover(
            d.path(),
            "v-chaos-3",
            &[public],
            "v2",
            &open_esp(),
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_ok());
    }

    #[test]
    fn a_release_build_refuses_a_dev_image_before_check_7() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        handover(d.path(), "v3", b"k", &k, Channel::Dev);
        let why = verify_handover(
            d.path(),
            "v3",
            &[public],
            "v2",
            &open_esp(),
            &machine(),
            true,
            UnixSecs::new(0),
        )
        .unwrap_err();
        assert!(why.starts_with("check 1"), "{why}");
    }

    /// The phone's approval and the approver chain travel with the hand-over, and init checks them
    /// itself: with them the release image is staged, without them it is not, and the list it
    /// accepted is what the ESP keeps once the image is promoted.
    #[test]
    fn a_node_refuses_an_image_without_a_phone_approval() {
        use azlin_proto::approval::*;
        let d = tempfile::tempdir().unwrap();
        let (current, current_pk) = key();
        let (next, next_pk) = fixture(Purpose::Release, 9);
        let keys = vec![current_pk.clone(), next_pk];
        let bytes = handover(d.path(), "v3", b"k", &current, Channel::Release);
        let why = verify_handover(
            d.path(),
            "v3",
            &keys,
            "v2",
            &open_esp(),
            &machine(),
            true,
            UnixSecs::new(100),
        )
        .unwrap_err();
        assert!(why.contains("check 7"), "{why}");
        let phone = approval_key_from_seed([5; 32]).unwrap();
        let doc = format!(
            "{APPROVERS_FORMAT}\nseq=1\nprev_sha256=none\napprover=phone-1 p256-ecdsa {} 1 the phone\n",
            approver_public_key(&phone)
        );
        let sigs = format!(
            "{}{}",
            sign_approvers_release(&current, &doc),
            sign_approvers_release(&next, &doc)
        );
        let lists = serde_json::json!([{"seq": 1, "doc": doc, "sigs": sigs}]);
        let m = ImageManifest::parse(&bytes).unwrap();
        let unsigned = statement(&[
            ("image_slug", m.image_slug.clone()),
            ("version", m.version.clone()),
            ("arch", m.arch.clone()),
            ("channel", "release".into()),
            ("floor", "v1".into()),
            ("manifest_sha256", ImageManifest::sha256_of(&bytes)),
            (
                "image_sig_key_id",
                azlin_proto::release::key_id(&current_pk),
            ),
            ("not_after", "1000".into()),
            ("nonce", "0".repeat(64)),
            ("created", "1".into()),
            ("expires", "121".into()),
            ("requester", "mac".into()),
            ("approver", "phone-1".into()),
            ("approver_set", "1".into()),
            ("method", "face".into()),
            ("tier", "strong".into()),
            ("approved_at", "5".into()),
        ]);
        std::fs::write(
            d.path().join("approvals"),
            sign_activation(&phone, &unsigned),
        )
        .unwrap();
        std::fs::write(d.path().join("approvers.json"), lists.to_string()).unwrap();
        let ok = verify_handover(
            d.path(),
            "v3",
            &keys,
            "v2",
            &open_esp(),
            &machine(),
            true,
            UnixSecs::new(100),
        )
        .unwrap();
        assert_eq!(ok.approvers.map(|a| a.seq), Some(1));
        assert_eq!(ok.signed_floor.as_deref(), Some("v1"));
        // past not_after, no new install starts
        assert!(verify_handover(
            d.path(),
            "v3",
            &keys,
            "v2",
            &open_esp(),
            &machine(),
            true,
            UnixSecs::new(1001)
        )
        .is_err());
    }

    #[test]
    fn the_esp_floor_is_open_only_when_no_file_was_ever_written() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(esp_floor(None), HandoverFloor::Open);
        assert_eq!(esp_floor(Some(d.path())), HandoverFloor::Open);
        std::fs::write(d.path().join(FLOOR_FILE), "v2.1\n").unwrap();
        assert_eq!(esp_floor(Some(d.path())), HandoverFloor::At("v2.1".into()));
        std::fs::write(d.path().join(FLOOR_FILE), "\u{0}garbage").unwrap();
        assert!(matches!(
            esp_floor(Some(d.path())),
            HandoverFloor::Unreadable(_)
        ));
    }

    #[test]
    fn a_handover_without_its_evidence_or_with_a_strange_version_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public];
        let esp = open_esp();
        handover(d.path(), "v3", b"k", &k, Channel::Dev);
        std::fs::remove_file(d.path().join("manifest.sig")).unwrap();
        assert!(verify_handover(
            d.path(),
            "v3",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_err());
        handover(d.path(), "v3", b"k", &k, Channel::Dev);
        std::fs::remove_file(d.path().join("manifest.json")).unwrap();
        assert!(verify_handover(
            d.path(),
            "v3",
            &keys,
            "v1",
            &esp,
            &machine(),
            false,
            UnixSecs::new(0)
        )
        .is_err());
        for bad in ["v3\nslot b", "", "../v3", "v3 x"] {
            handover(d.path(), "v3", b"k", &k, Channel::Dev);
            assert!(
                verify_handover(
                    d.path(),
                    bad,
                    &keys,
                    "v1",
                    &esp,
                    &machine(),
                    false,
                    UnixSecs::new(0)
                )
                .is_err(),
                "{bad:?}"
            );
        }
    }

    /// TESTREVIEW27 (upgrade.rs:1327): the promotion's own write of the evidence
    /// (`record_evidence`, with the ESP's hold faked): the signed floor only ever rises and the
    /// approver list only moves to a higher `seq` - a lower or equal one changes nothing - and
    /// the pending evidence is used up either way.
    #[test]
    fn promotion_never_lowers_the_signed_floor_or_the_approver_seq() {
        use azlin_proto::approval::APPROVERS_FORMAT;
        let d = tempfile::tempdir().unwrap();
        let doc = |seq: u64, tag: &str| {
            let prev = if seq == 1 {
                "none".to_string()
            } else {
                "ab".repeat(32)
            };
            format!("{APPROVERS_FORMAT}\nseq={seq}\nprev_sha256={prev}\n{tag}")
        };
        let promote_evidence = |floor: &str, approvers: &str| {
            let pending = serde_json::json!({"signed_floor": floor, "approvers": approvers});
            std::fs::write(d.path().join(PENDING_EVIDENCE), pending.to_string()).unwrap();
            record_evidence_with(d.path(), &ESP_QUIET).unwrap();
            assert!(
                !d.path().join(PENDING_EVIDENCE).exists(),
                "the pending evidence is used up"
            );
            let e = esp_evidence(Some(d.path())).unwrap();
            (
                e.signed_floor.unwrap_or_default(),
                e.approvers.map(|a| (a.seq, a.doc)).unwrap_or_default(),
            )
        };
        // nothing held yet: both taken
        assert_eq!(
            promote_evidence("v1.2.0", &doc(2, "")),
            ("v1.2.0".into(), (2, doc(2, "")))
        );
        // lower: nothing changes
        assert_eq!(
            promote_evidence("v1.1.9", &doc(1, "")),
            ("v1.2.0".into(), (2, doc(2, ""))),
            "a lower floor or seq lowered the held one"
        );
        // the same seq with another list (a phone added): the held one stays
        let phone = azlin_proto::approval::approval_key_from_seed([5; 32]).unwrap();
        let other = doc(
            2,
            &format!(
                "approver=phone-1 p256-ecdsa {} 1 the phone\n",
                azlin_proto::approval::approver_public_key(&phone)
            ),
        );
        assert_eq!(
            promote_evidence("v1.2.0", &other),
            ("v1.2.0".into(), (2, doc(2, ""))),
            "an equal seq replaced the held list"
        );
        // higher: replaced
        assert_eq!(
            promote_evidence("v1.3.0", &doc(3, "")),
            ("v1.3.0".into(), (3, doc(3, "")))
        );
    }

    /// TESTREVIEW27 (upgrade.rs:788): the promotion sets its slot's entry in the image's own
    /// limine.conf (a the first, b the second) and clears the pending promotion; a limine.conf
    /// without a `default_entry:` line, or a slot that is neither, is refused and keeps it.
    #[test]
    fn promote_sets_its_slots_default_entry_and_fails_without_the_line() {
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("limine.conf");
        let image = include_str!("../../../../image/limine.conf");
        let entry = |text: &str| {
            text.lines()
                .find_map(|l| l.trim_start().strip_prefix("default_entry:"))
                .map(|v| v.trim().to_string())
        };
        assert_eq!(entry(image).as_deref(), Some("1"));
        for (slot, want) in [("b", "2"), ("a", "1")] {
            std::fs::write(&conf, image).unwrap();
            std::fs::write(d.path().join("pending"), format!("{slot}\nv3\n")).unwrap();
            promote_with(&conf, d.path(), slot, &ESP_QUIET).unwrap();
            let text = std::fs::read_to_string(&conf).unwrap();
            assert_eq!(entry(&text).as_deref(), Some(want), "{text}");
            assert!(text.contains("azlin.slot=a") && text.contains("azlin.slot=b"));
            assert!(!d.path().join("pending").exists(), "the promotion is done");
        }
        // no default_entry line: refused, the pending promotion stays
        let without: String = image
            .lines()
            .filter(|l| !l.contains("default_entry"))
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(&conf, &without).unwrap();
        std::fs::write(d.path().join("pending"), "b\nv3\n").unwrap();
        let why = promote_with(&conf, d.path(), "b", &ESP_QUIET).unwrap_err();
        assert!(why.contains("default_entry"), "{why}");
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), without);
        assert!(d.path().join("pending").exists());
        // a slot that is neither
        std::fs::write(&conf, image).unwrap();
        assert!(promote_with(&conf, d.path(), "c", &ESP_QUIET).is_err());
        assert_eq!(
            entry(&std::fs::read_to_string(&conf).unwrap()).as_deref(),
            Some("1")
        );
    }

    /// The first thing on a server's screen is the boot loader's sentence, with the release that starts:
    /// after a promotion the new one, and none after a rollback, which does not read which release is in
    /// the old slot. A menu without the line (an older image's) stays without it.
    #[test]
    fn the_boot_loader_says_which_release_starts() {
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("limine.conf");
        let image = include_str!("../../../../image/limine.conf");
        let said = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|l| l.contains("interface_branding"))
                .map(str::to_string)
                .collect()
        };
        assert_eq!(
            said(image),
            [starting(None)],
            "image/menu.sh looks for this line"
        );
        std::fs::write(&conf, image).unwrap();
        let new = menu_text(&conf, "b", Some("1.3.0")).unwrap();
        assert_eq!(
            said(&new),
            ["interface_branding: Azlin Storage 1.3.0 is starting"]
        );
        std::fs::write(&conf, &new).unwrap();
        assert_eq!(
            said(&menu_text(&conf, "a", None).unwrap()),
            [starting(None)]
        );
        std::fs::write(&conf, "default_entry: 1\n").unwrap();
        assert_eq!(
            menu_text(&conf, "b", Some("1.3.0")).unwrap(),
            "default_entry: 2\n"
        );
    }

    /// The owner stood in front of a server with a dark screen: its boot menu named a serial port as the
    /// only console, and the boot loader had set a graphics mode that the kernel has no driver for. Both
    /// slots name the screen, last, so that it is /dev/console, and every serial port that servers have,
    /// and a server started by its BIOS keeps the text screen.
    #[test]
    fn both_slots_start_with_the_screen_and_every_serial_port() {
        let image = include_str!("../../../../image/limine.conf");
        let lines = |start: &str| -> Vec<&str> {
            image
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with(start))
                .collect()
        };
        let slots = lines("cmdline:");
        assert_eq!(slots.len(), 2, "{slots:?}");
        for line in slots {
            let consoles: Vec<&str> = line
                .split_whitespace()
                .filter_map(|w| w.strip_prefix("console="))
                .collect();
            assert_eq!(consoles.last(), Some(&"tty0"), "{line}");
            for port in ["ttyS0,115200", "ttyS1,115200", "ttyAMA0,115200"] {
                assert!(consoles.contains(&port), "{port}: {line}");
            }
            assert!(line.contains(" consoleblank=0 "), "{line}");
        }
        assert_eq!(lines("textmode: yes").len(), 2, "one for each slot");
    }

    /// A promotion thread's world, scripted: the health readings in order (the last one repeats),
    /// what the wait for logship does to them, and what the promotion answers.
    struct Scripted {
        healthy: Vec<Option<Duration>>,
        reads: std::cell::Cell<usize>,
        waited: u32,
        shipped: bool,
        promoted: u32,
        answer: Result<(), String>,
    }

    impl Scripted {
        fn new(healthy: Vec<Option<Duration>>) -> Scripted {
            Scripted {
                healthy,
                reads: std::cell::Cell::new(0),
                waited: 0,
                shipped: true,
                promoted: 0,
                answer: Ok(()),
            }
        }
    }

    impl Promoter for Scripted {
        fn healthy_for(&self) -> Option<Duration> {
            let i = self.reads.get();
            self.reads.set(i + 1);
            self.healthy
                .get(i)
                .or(self.healthy.last())
                .copied()
                .flatten()
        }
        fn wait_for_logs(&mut self) -> bool {
            self.waited += 1;
            self.shipped
        }
        fn promote_and_record(&mut self) -> Result<(), String> {
            self.promoted += 1;
            self.answer.clone()
        }
    }

    /// REVIEW28 B7-11 (a), through the thread's own look: the release has served for the soak, the
    /// wait for logship takes half an hour, and the release degraded meanwhile - it was promoted on
    /// the reading from before the wait. Now it is read again after the wait: not healthy, no
    /// promotion, and the next look (the soak served again) promotes without waiting a second time.
    #[test]
    fn b7_11_a_release_that_degraded_while_logship_was_waited_for_is_not_promoted() {
        let soak = Duration::from_secs(600);
        let secs = |s| Some(Duration::from_secs(s));
        // before the wait: 700 s of service; after it: 5 s (it broke and came back)
        let mut p = Scripted::new(vec![secs(700), secs(5), secs(900)]);
        let mut logs = false;
        assert_eq!(promotion_pass(&mut p, soak, &mut logs), Pass::Waiting);
        assert_eq!((p.waited, p.promoted), (1, 0), "waited, not promoted");
        assert!(logs, "the wait is made once");
        assert_eq!(promotion_pass(&mut p, soak, &mut logs), Pass::Promoted);
        assert_eq!(
            (p.waited, p.promoted),
            (1, 1),
            "no second wait, one promotion"
        );
        // a release that serves throughout is promoted at once, after one wait
        let mut p = Scripted::new(vec![secs(700)]);
        let mut logs = false;
        assert_eq!(promotion_pass(&mut p, soak, &mut logs), Pass::Promoted);
        assert_eq!((p.waited, p.promoted), (1, 1));
        // logship that does not confirm in half an hour does not hold the promotion back
        let mut p = Scripted::new(vec![secs(700)]);
        p.shipped = false;
        assert_eq!(promotion_pass(&mut p, soak, &mut false), Pass::Promoted);
        // not serving long enough, or not at all: waiting, no wait for logship yet
        for h in [secs(599), None] {
            let mut p = Scripted::new(vec![h]);
            assert_eq!(promotion_pass(&mut p, soak, &mut false), Pass::Waiting);
            assert_eq!((p.waited, p.promoted), (0, 0));
        }
        // a promotion that fails is reported and tried again at the next look
        let mut p = Scripted::new(vec![secs(700)]);
        p.answer = Err("recording the promotion: EIO".into());
        let mut logs = false;
        assert_eq!(
            promotion_pass(&mut p, soak, &mut logs),
            Pass::Failed("recording the promotion: EIO".into())
        );
        assert_eq!(
            promotion_pass(&mut p, soak, &mut logs),
            Pass::Failed("recording the promotion: EIO".into())
        );
        assert_eq!((p.waited, p.promoted), (1, 2));
    }

    /// REVIEW28 B7-11 (b), through `promote_and_record_with`, the sequence the thread runs: the
    /// boot menu's default is set first, then the records, and `pending` goes LAST. A record that
    /// fails (here the image's evidence does not parse) leaves `pending`, the default already
    /// set and the records before it written; the next try, with the evidence readable, finishes:
    /// the signed floor and approver list are in the ESP, and `pending` is gone. On the old code the
    /// menu's rewrite took `pending` with it, the failed record was only warned of, and the next
    /// boot found nothing to finish.
    #[test]
    fn b7_11_pending_goes_last_and_a_record_that_fails_leaves_it_for_the_next_try() {
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("limine.conf");
        std::fs::write(&conf, include_str!("../../../../image/limine.conf")).unwrap();
        std::fs::write(d.path().join("pending"), "b\n1.3.0\n").unwrap();
        std::fs::write(d.path().join(PENDING_EVIDENCE), b"{ not json").unwrap();
        let err = promote_and_record_with(&conf, d.path(), "b", "1.3.0", &ESP_QUIET).unwrap_err();
        assert!(err.contains("signed floor and approver list"), "{err}");
        assert!(
            d.path().join("pending").exists(),
            "pending stays until every record is written"
        );
        let menu = std::fs::read_to_string(&conf).unwrap();
        assert!(
            menu.lines().any(|l| l.trim() == "default_entry: 2"),
            "the default is already slot b: {menu}"
        );
        assert!(
            d.path().join(PROMOTED_FILE).exists(),
            "the promotion is recorded"
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join(FLOOR_FILE))
                .unwrap()
                .trim(),
            "1.3.0",
            "and so is the release floor"
        );
        assert!(
            !d.path().join(IMAGE_FLOOR_FILE).exists(),
            "the evidence is not"
        );
        // the next try: the evidence reads
        let pending = serde_json::json!({"signed_floor": "v1.3.0"});
        std::fs::write(d.path().join(PENDING_EVIDENCE), pending.to_string()).unwrap();
        promote_and_record_with(&conf, d.path(), "b", "1.3.0", &ESP_QUIET).unwrap();
        assert!(
            !d.path().join("pending").exists(),
            "done: pending goes last"
        );
        assert!(!d.path().join(PENDING_EVIDENCE).exists());
        assert_eq!(
            std::fs::read_to_string(d.path().join(IMAGE_FLOOR_FILE))
                .unwrap()
                .trim(),
            "v1.3.0"
        );
        // a refused slot or a menu without the line changes and records nothing
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("pending"), "c\n1.3.0\n").unwrap();
        let conf2 = other.path().join("limine.conf");
        std::fs::write(&conf2, include_str!("../../../../image/limine.conf")).unwrap();
        assert!(promote_and_record_with(&conf2, other.path(), "c", "1.3.0", &ESP_QUIET).is_err());
        assert!(other.path().join("pending").exists());
        assert!(!other.path().join(PROMOTED_FILE).exists());
    }

    #[test]
    fn the_esp_evidence_keeps_the_higher_floor_and_refuses_one_that_does_not_read() {
        let d = tempfile::tempdir().unwrap();
        let e = esp_evidence(Some(d.path())).unwrap();
        assert_eq!((e.signed_floor, e.approvers), (None, None));
        std::fs::write(d.path().join(IMAGE_FLOOR_FILE), "v1.1.0\n").unwrap();
        assert_eq!(
            esp_evidence(Some(d.path()))
                .unwrap()
                .signed_floor
                .as_deref(),
            Some("v1.1.0")
        );
        std::fs::write(d.path().join(IMAGE_FLOOR_FILE), "garbage").unwrap();
        assert!(
            esp_evidence(Some(d.path())).is_err(),
            "an unreadable signed floor refuses everything"
        );
    }

    static REMOUNT_HANGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

    /// A remount of a dying boot disk: sleeps in the kernel until the test lets it go.
    fn hanging_remount(_rw: bool) -> std::io::Result<()> {
        while REMOUNT_HANGS.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// X-DELTA-NODE-INIT-9: the ESP's remount ran unbounded on the disk worker, under the hold's
    /// lock; a boot disk that hung in D state parked the worker for the rest of the boot (the
    /// rollback of a crash-looping release, a hand-over, a node.toml change, the end of a format and
    /// the reconcilers all wait on it), the watchdog was fed all the same, and docs said the calls
    /// were bounded. The hold's remount is bounded now: a hold that cannot get the ESP read-write is
    /// an error after the limit, the next hold is refused AT ONCE while the first call hangs (one
    /// stuck thread, not one per request), and the flush is bounded the same way.
    #[test]
    fn x_delta_node_init_9_a_remount_that_hangs_costs_the_limit_once_and_then_nothing() {
        static ESP_HANG: EspRw = EspRw::new(hanging_remount).within(Duration::from_millis(150));
        REMOUNT_HANGS.store(true, std::sync::atomic::Ordering::SeqCst);
        let began = std::time::Instant::now();
        let first = ESP_HANG.hold();
        let first = first.err().expect("a remount that hangs is no hold");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the worker was parked for {:?}",
            began.elapsed()
        );
        assert_eq!(first.kind(), std::io::ErrorKind::TimedOut);
        assert!(first.to_string().contains("remount"), "{first}");
        // the next request does not wait for the same hung call
        let again = std::time::Instant::now();
        let second = ESP_HANG.hold().err().expect("still hung");
        assert!(
            again.elapsed() < Duration::from_millis(100),
            "refused at once, not another wait: {:?}",
            again.elapsed()
        );
        assert!(
            second.to_string().contains("still hangs") || second.to_string().contains("remount"),
            "{second}"
        );
        // the disk answers at last: its thread returns, and the ESP can be held again
        REMOUNT_HANGS.store(false, std::sync::atomic::Ordering::SeqCst);
        let until = std::time::Instant::now() + Duration::from_secs(5);
        let held = loop {
            match ESP_HANG.hold() {
                Ok(h) => break h,
                Err(_) if std::time::Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => panic!("the ESP is never held again: {e}"),
            }
        };
        drop(held);
    }
}
