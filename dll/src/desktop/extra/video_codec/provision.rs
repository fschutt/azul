//! Hardware video-decode probe ([`probe_hw_decode`]) and driver-provisioning planner ([`ProvisionPlan`]).
//!
//! Probes H.264 hardware decode availability (VideoToolbox on Apple, MediaCodec engine check on
//! Android, `VK_KHR_video_decode_h264` via runtime-loaded Vulkan on Linux/Windows) and builds
//! explicit command lists executed via `pkexec`/`sudo` after user review. Never panics on missing
//! libraries or drivers.

use std::{path::PathBuf, time::Duration};

use azlin_run_program::{find_in, Cap, Env, Input, NotFound, Output, Places, Program, Run, Time, Zeroizing, DESKTOP, NETWORK, SYSTEM};
use azul_css::AzString;

use crate::desktop::platform_settings::PlatformEnv;

/// The codec extension that gpu-video (and every H.264 Vulkan Video decoder)
/// requires on a physical device.
const VK_EXT_VIDEO_DECODE_H264: &[u8] = b"VK_KHR_video_decode_h264";

/// Vulkan Video encode extension (absent on decode-only GPUs such as NVIDIA Maxwell / GTX 9xx).
const VK_EXT_VIDEO_ENCODE_H264: &[u8] = b"VK_KHR_video_encode_h264";

/// Outcome of a hardware-decode probe.
#[derive(Debug, Clone, PartialEq)]
pub struct HwDecodeProbe {
    /// Hardware H.264 decode is usable right now.
    pub available: bool,
    /// Backend that provides (or would provide) it: "VideoToolbox",
    /// "MediaCodec", "Vulkan Video", or "none".
    pub backend: &'static str,
    /// Human-readable detail for a UI / log line.
    pub detail: String,
    /// A driver-install plan exists that could enable it (only meaningful when
    /// `available` is false).
    pub can_remediate: bool,
}

/// Builds an `HwDecodeProbe` from a build-level codec engine check rather than OS service presence alone.
#[cfg(any(target_os = "android", test))]
fn probe_of_engine(backend: &'static str, engine: Result<String, String>) -> HwDecodeProbe {
    match engine {
        Ok(name) => HwDecodeProbe {
            available: true,
            backend,
            detail: name,
            can_remediate: false,
        },
        Err(why) => HwDecodeProbe {
            available: false,
            backend,
            detail: why,
            can_remediate: false,
        },
    }
}

/// Probe whether this machine can hardware-decode H.264 video.
pub fn probe_hw_decode() -> HwDecodeProbe {
    // Apple ships a system codec — but report what the dlopen'd backend
    // actually resolved, not a hard-coded yes (a missing symbol = stub).
    #[cfg(all(any(target_os = "macos", target_os = "ios"), feature = "libloading"))]
    {
        return if super::videotoolbox::is_available() {
            HwDecodeProbe {
                available: true,
                backend: "VideoToolbox",
                detail: String::from("Apple VideoToolbox (built into the OS, runtime-loaded)"),
                can_remediate: false,
            }
        } else {
            HwDecodeProbe {
                available: false,
                backend: "VideoToolbox",
                detail: String::from(
                    "VideoToolbox framework failed to load (see [video] log lines)",
                ),
                can_remediate: false,
            }
        };
    }
    // Apple build without `libloading`: the runtime-loaded backend is not
    // compiled in — the codec is a stub and the probe must say so.
    #[cfg(all(
        any(target_os = "macos", target_os = "ios"),
        not(feature = "libloading")
    ))]
    {
        return HwDecodeProbe {
            available: false,
            backend: "VideoToolbox",
            detail: String::from("built without `libloading` — VideoToolbox backend not compiled"),
            can_remediate: false,
        };
    }
    // Android ships MediaCodec, but the probe says what `VideoDecoder::open` does: it asks the
    // build's own decode engine, proven (a codec really created, or why not), never the OS alone.
    #[cfg(target_os = "android")]
    {
        return probe_of_engine("MediaCodec", super::decode_engine_proven());
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        return match vulkan_has_ext(VK_EXT_VIDEO_DECODE_H264) {
            Some(true) => HwDecodeProbe {
                available: true,
                backend: "Vulkan Video",
                detail: String::from("VK_KHR_video_decode_h264 present"),
                can_remediate: false,
            },
            Some(false) => {
                let plan = ProvisionPlan::detect();
                HwDecodeProbe {
                    available: false,
                    backend: "Vulkan Video",
                    detail: String::from(
                        "Vulkan present but no VK_KHR_video_decode_h264 (driver lacks video \
                         decode)",
                    ),
                    can_remediate: plan.possible,
                }
            }
            None => {
                let plan = ProvisionPlan::detect();
                HwDecodeProbe {
                    available: false,
                    backend: "none",
                    detail: String::from("Vulkan loader not found / no usable GPU"),
                    can_remediate: plan.possible,
                }
            }
        };
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_os = "linux",
        target_os = "windows"
    )))]
    {
        HwDecodeProbe {
            available: false,
            backend: "none",
            detail: String::from("unsupported platform"),
            can_remediate: false,
        }
    }
}

// Vulkan extension probe

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod vk {
    use core::ffi::{c_char, c_void};

    pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
    pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
    pub const VK_SUCCESS: i32 = 0;
    /// `VK_API_VERSION_1_0` for `vkCreateInstance`; device extension queries do not depend on API version.
    pub const VK_API_VERSION_1_0: u32 = 1 << 22;

    pub type VkInstance = *mut c_void;
    pub type VkPhysicalDevice = *mut c_void;

    #[repr(C)]
    pub struct VkApplicationInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub p_application_name: *const c_char,
        pub application_version: u32,
        pub p_engine_name: *const c_char,
        pub engine_version: u32,
        pub api_version: u32,
    }

    #[repr(C)]
    pub struct VkInstanceCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: u32,
        pub p_application_info: *const VkApplicationInfo,
        pub enabled_layer_count: u32,
        pub pp_enabled_layer_names: *const *const c_char,
        pub enabled_extension_count: u32,
        pub pp_enabled_extension_names: *const *const c_char,
    }

    #[repr(C)]
    pub struct VkExtensionProperties {
        pub extension_name: [c_char; 256],
        pub spec_version: u32,
    }

    pub type PfnCreateInstance =
        extern "system" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> i32;
    pub type PfnEnumeratePhysicalDevices =
        extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> i32;
    pub type PfnEnumerateDeviceExtensionProperties = extern "system" fn(
        VkPhysicalDevice,
        *const c_char,
        *mut u32,
        *mut VkExtensionProperties,
    ) -> i32;
    pub type PfnDestroyInstance = extern "system" fn(VkInstance, *const c_void);
}

/// Returns `Some(true)` if any physical device exposes `want`, `Some(false)` if Vulkan initializes
/// without it, or `None` if the Vulkan loader or instance creation fails. Never panics.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn vulkan_has_ext(want: &[u8]) -> Option<bool> {
    use core::ptr;

    use vk::*;

    #[cfg(target_os = "linux")]
    const LIBVULKAN: &str = "libvulkan.so.1";
    #[cfg(target_os = "windows")]
    const LIBVULKAN: &str = "vulkan-1.dll";

    // SAFETY: loading a system library + calling the Vulkan C ABI. Every pointer
    // is checked; all handles come straight from the driver. Worst case on a
    // broken loader is an Err/non-success code we turn into None/false.
    unsafe {
        let lib = crate::desktop::open_first_lib(&[LIBVULKAN])?;
        let create_instance: libloading::Symbol<PfnCreateInstance> =
            lib.get(b"vkCreateInstance\0").ok()?;
        let enum_devices: libloading::Symbol<PfnEnumeratePhysicalDevices> =
            lib.get(b"vkEnumeratePhysicalDevices\0").ok()?;
        let enum_dev_ext: libloading::Symbol<PfnEnumerateDeviceExtensionProperties> =
            lib.get(b"vkEnumerateDeviceExtensionProperties\0").ok()?;
        let destroy_instance: libloading::Symbol<PfnDestroyInstance> =
            lib.get(b"vkDestroyInstance\0").ok()?;

        let app = VkApplicationInfo {
            s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
            p_next: ptr::null(),
            p_application_name: ptr::null(),
            application_version: 0,
            p_engine_name: ptr::null(),
            engine_version: 0,
            api_version: VK_API_VERSION_1_0,
        };
        let ci = VkInstanceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            p_application_info: &app,
            enabled_layer_count: 0,
            pp_enabled_layer_names: ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: ptr::null(),
        };

        let mut instance: VkInstance = ptr::null_mut();
        if create_instance(&ci, ptr::null(), &mut instance) != VK_SUCCESS || instance.is_null() {
            return None;
        }

        let result = (|| {
            let mut dev_count: u32 = 0;
            if enum_devices(instance, &mut dev_count, ptr::null_mut()) != VK_SUCCESS
                || dev_count == 0
            {
                return Some(false);
            }
            let mut devices: Vec<VkPhysicalDevice> = vec![ptr::null_mut(); dev_count as usize];
            if enum_devices(instance, &mut dev_count, devices.as_mut_ptr()) != VK_SUCCESS {
                return Some(false);
            }

            for &dev in devices.iter().take(dev_count as usize) {
                if dev.is_null() {
                    continue;
                }
                let mut ext_count: u32 = 0;
                if enum_dev_ext(dev, ptr::null(), &mut ext_count, ptr::null_mut()) != VK_SUCCESS
                    || ext_count == 0
                {
                    continue;
                }
                let mut props: Vec<VkExtensionProperties> = Vec::with_capacity(ext_count as usize);
                props.resize_with(ext_count as usize, || VkExtensionProperties {
                    extension_name: [0; 256],
                    spec_version: 0,
                });
                if enum_dev_ext(dev, ptr::null(), &mut ext_count, props.as_mut_ptr()) != VK_SUCCESS
                {
                    continue;
                }
                for p in props.iter().take(ext_count as usize) {
                    if ext_name_matches(&p.extension_name, want) {
                        return Some(true);
                    }
                }
            }
            Some(false)
        })();

        destroy_instance(instance, ptr::null());
        // `lib` (and the symbols borrowing it) stay in scope until here, so the
        // calls above were all made against a loaded library.
        result
    }
}

/// Checks whether the Vulkan driver exposes H.264 encode (`VK_KHR_video_encode_h264`) for `encode_engine`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(not(az_gpu_video), allow(dead_code))]
pub(crate) fn vulkan_encode_h264() -> Option<bool> {
    vulkan_has_ext(VK_EXT_VIDEO_ENCODE_H264)
}

/// Compare a NUL-terminated `extensionName[256]` (as `c_char`) against `want`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn ext_name_matches(name: &[core::ffi::c_char; 256], want: &[u8]) -> bool {
    for (i, &w) in want.iter().enumerate() {
        if name[i] as u8 != w {
            return false;
        }
    }
    // The next byte after the wanted name must be the NUL terminator.
    name.get(want.len()).map(|&c| c as u8 == 0).unwrap_or(false)
}

// Provisioning plan

/// One shell command in a remediation plan, kept as `program` + `args` (not a
/// joined string) so the runner can exec it without a shell and the UI can still
/// render `display`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProvisionCommand {
    /// Human-readable form for display, e.g. `pkexec ubuntu-drivers install`.
    pub display: String,
    /// Program to exec.
    pub program: String,
    /// Arguments passed to `program`.
    pub args: Vec<String>,
    /// Requires elevation (run via `pkexec`/`sudo`).
    pub elevated: bool,
    /// What `program` reads on its standard input: the content of a file that it writes. Empty for the others.
    pub input: String,
}

impl ProvisionCommand {
    fn new(program: &str, args: &[&str], elevated: bool) -> Self {
        let prefix = if elevated { "pkexec " } else { "" };
        let display = format!("{prefix}{program} {}", args.join(" "));
        ProvisionCommand {
            display: display.trim_end().to_string(),
            program: program.to_string(),
            args: args.iter().map(|s| s.to_string()).collect(),
            elevated,
            input: String::new(),
        }
    }

    /// Writes `text` into the file `path` as root, and makes its folder. No shell reads the text.
    #[cfg(any(target_os = "linux", test))]
    fn writes(path: &str, text: String) -> Self {
        ProvisionCommand { input: text, ..Self::new("install", &["-D", "-m", "0644", "/dev/stdin", path], true) }
    }
}

/// A plan to enable hardware decode: the ordered command list plus metadata,
/// built so the app can show the user exactly what will run before executing.
#[derive(Debug, Clone, PartialEq)]
pub struct ProvisionPlan {
    /// A plan could be built for this machine.
    pub possible: bool,
    /// What the plan does + caveats, for the UI.
    pub summary: String,
    /// Running it needs elevation.
    pub needs_elevation: bool,
    /// Elevation mechanism reported to the UI:
    /// - `"pkexec"`: graphical polkit authentication prompt (safe for GUI flows).
    /// - `"sudo"`: requires an interactive terminal tty; GUI should display commands rather than run them.
    /// - `"none"`: no elevation needed or no escalator available.
    pub elevation: String,
    /// A reboot is needed afterwards (driver swap).
    pub needs_reboot: bool,
    /// Commands, in order.
    pub commands: Vec<ProvisionCommand>,
}

impl ProvisionPlan {
    fn none(reason: &str) -> Self {
        ProvisionPlan {
            possible: false,
            summary: reason.to_string(),
            needs_elevation: false,
            elevation: String::from("none"),
            needs_reboot: false,
            commands: Vec::new(),
        }
    }

    fn from_commands(summary: String, needs_reboot: bool, commands: Vec<ProvisionCommand>) -> Self {
        let needs_elevation = commands.iter().any(|c| c.elevated);
        // Report the escalator the app would actually get. pkexec is preferred
        // (graphical, OS-owned prompt); we never collect the secret ourselves.
        let elevation = if needs_elevation {
            elevator().unwrap_or("none").to_string()
        } else {
            String::from("none")
        };
        ProvisionPlan {
            possible: !commands.is_empty(),
            summary,
            needs_elevation,
            elevation,
            needs_reboot,
            commands,
        }
    }

    /// Builds the driver-remediation plan for this host without side effects.
    pub fn detect() -> ProvisionPlan {
        #[cfg(target_os = "linux")]
        {
            linux_plan()
        }
        #[cfg(target_os = "windows")]
        {
            // Vulkan Video decode comes from the vendor GPU driver. winget can
            // fetch NVIDIA's app; AMD/Intel are best via the vendor installer.
            ProvisionPlan::from_commands(
                String::from(
                    "Update your GPU driver to one with Vulkan Video decode. On Windows the \
                     driver comes from the GPU vendor; this opens winget to install it. A reboot \
                     may be required.",
                ),
                true,
                vec![ProvisionCommand::new(
                    "winget",
                    &["install", "--id", "Nvidia.GeForceExperience", "-e"],
                    false,
                )],
            )
        }
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
        {
            ProvisionPlan::none(
                "this platform decodes via a built-in system codec; no driver install applies",
            )
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos",
            target_os = "ios",
            target_os = "android"
        )))]
        {
            ProvisionPlan::none("unsupported platform")
        }
    }

    /// Executes the plan sequentially via `pkexec` or `sudo`, stopping at the first failure.
    /// Call only after user review and consent.
    pub fn run(&self) -> ProvisionRunResult {
        self.run_with_progress(0, self.commands.len(), &mut |_, _, _| {})
    }

    /// Runs the plan like [`run`](Self::run), invoking `on_step(completed, total, cmd_display)`
    /// before each command (`offset`/`total` allow continuous progress across chained plans).
    pub fn run_with_progress(
        &self,
        offset: usize,
        total: usize,
        on_step: &mut dyn FnMut(usize, usize, &str),
    ) -> ProvisionRunResult {
        if !self.possible {
            return ProvisionRunResult {
                ok: false,
                commands_run: 0,
                reboot_required: false,
                message: String::from("no remediation plan for this machine"),
            };
        }
        let elevator = elevator();
        let mut run = 0usize;
        for c in &self.commands {
            on_step(offset + run, total, &c.display);
            let (program, before) = if c.elevated {
                match elevator {
                    Some(e) => match words_for_root(&c.program, &of_the_system) {
                        Ok(before) => (Program::of_the_system(e), before),
                        Err(missing) => {
                            return ProvisionRunResult {
                                ok: false,
                                commands_run: run,
                                reboot_required: false,
                                message: format!("`{missing}` is not in the folders of the system"),
                            }
                        }
                    },
                    None => {
                        return ProvisionRunResult {
                            ok: false,
                            commands_run: run,
                            reboot_required: false,
                            message: String::from(
                                "an elevated step is required but neither pkexec nor sudo is \
                                 available",
                            ),
                        }
                    }
                }
            } else {
                (Program::named(&c.program), Vec::new())
            };
            let because = "a package manager that is ended in the middle leaves the system half installed";
            let env = Env::ours(&[SYSTEM, DESKTOP, NETWORK]);
            let mut command = Run::new(program, before.iter().chain(&c.args), env, Time::NoLimit { because }).out(Output::Dropped).err(Output::Kept(Cap::last(4096)));
            if c.elevated && elevator == Some("sudo") {
                command = command.may_ask_at_the_terminal();
            }
            if !c.input.is_empty() {
                command = command.input(Input::Bytes(Zeroizing::new(c.input.clone().into_bytes())));
            }
            match command.run() {
                Ok(ran) if ran.went_well() => run += 1,
                Ok(ran) => {
                    let said = ran.err.text();
                    let why = said.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("no reason given");
                    return ProvisionRunResult {
                        ok: false,
                        commands_run: run,
                        reboot_required: false,
                        message: format!("`{}` {}: {why}", c.display, ran.end),
                    }
                }
                Err(e) => {
                    return ProvisionRunResult {
                        ok: false,
                        commands_run: run,
                        reboot_required: false,
                        message: format!("`{}`: {e}", c.display),
                    }
                }
            }
        }
        ProvisionRunResult {
            ok: true,
            commands_run: run,
            reboot_required: self.needs_reboot,
            message: if self.needs_reboot {
                String::from("driver installed — reboot now to load it")
            } else {
                String::from("all commands succeeded")
            },
        }
    }
}

/// Initiates an immediate system reboot (`systemctl reboot` or `pkexec systemctl reboot` on Linux,
/// `shutdown /r /t 0` on Windows). Call only on explicit user confirmation; returns `Err` only if
/// reboot initiation failed.
pub fn reboot_now() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if try_spawn(Program::of_the_system("systemctl"), &["reboot"]) {
            return Ok(());
        }
        if let Some(e) = elevator() {
            if try_spawn_as_root(e, "systemctl", &["reboot"]) {
                return Ok(());
            }
        }
        Err(String::from(
            "could not initiate reboot (systemctl reboot refused; try `reboot` manually)",
        ))
    }
    #[cfg(target_os = "windows")]
    {
        if try_spawn(Program::of_the_system("shutdown"), &["/r", "/t", "0"]) {
            return Ok(());
        }
        Err(String::from(
            "could not initiate reboot (shutdown /r failed)",
        ))
    }
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
    {
        // These platforms decode via a built-in codec; a driver-install reboot
        // shouldn't arise. Provided for completeness on desktop macOS.
        #[cfg(target_os = "macos")]
        if let Some(e) = elevator() {
            if try_spawn_as_root(e, "shutdown", &["-r", "now"]) {
                return Ok(());
            }
        }
        Err(String::from("reboot not initiated on this platform"))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    )))]
    {
        Err(String::from("reboot not supported on this platform"))
    }
}

/// The words between `pkexec` and the arguments. `apt-get` asks nothing while it installs (its questions would wait for a terminal that is not there), and
/// waits for up to ten minutes when the daily update of the system holds its lock.
///
/// `program` with its whole path, as `pkexec` or `sudo` gets it: a bare name is looked for on the person's `PATH` by `pkexec`, so a file
/// `~/bin/apt-get` would run as root. The name of the missing one when the system has it not.
fn words_for_root(program: &str, find: &dyn Fn(&str) -> Result<PathBuf, NotFound>) -> Result<Vec<String>, String> {
    let whole = |name: &str| find(name).map(|path| path.display().to_string()).map_err(|_| name.to_string());
    if program != "apt-get" {
        return Ok(vec![whole(program)?]);
    }
    Ok(vec![whole("env")?, "DEBIAN_FRONTEND=noninteractive".to_string(), whole(program)?, "-o".to_string(), "DPkg::Lock::Timeout=600".to_string()])
}

/// Where the system has the program `name`, whatever `PATH` says.
fn of_the_system(name: &str) -> Result<PathBuf, NotFound> {
    find_in(name, None, Places::OfTheSystem)
}

/// Asks for the restart of the machine. `true`: the system took the order. The person may have to type a password first.
fn try_spawn<W: AsRef<std::ffi::OsStr>>(program: Program, args: &[W]) -> bool {
    Run::new(program, args, Env::ours(&[SYSTEM, DESKTOP]), Time::AtMost(Duration::from_secs(120))).run().is_ok_and(|ran| ran.went_well())
}

/// As [`try_spawn`], through `pkexec` or `sudo`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn try_spawn_as_root(elevator: &'static str, program: &str, args: &[&str]) -> bool {
    let words = words_for_root(program, &of_the_system).map(|mut words| {
        words.extend(args.iter().map(|word| (*word).to_string()));
        words
    });
    words.is_ok_and(|words| try_spawn(Program::of_the_system(elevator), &words))
}

// Reboot-safety gate

/// Whether booting a given kernel can actually reach the current root filesystem.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct RebootSafety {
    /// The target kernel's module set can reach the running root filesystem.
    pub safe: bool,
    /// What was checked / what is missing (for logs and the UI).
    pub detail: String,
}

/// Verifies before rebooting that `kernel_version` includes the storage controller driver backing `/`
/// and `dm-crypt` when root is encrypted (checking `modules.dep` / `modules.builtin` unprivileged).
/// Returns `safe = true` on non-Linux targets.
pub fn reboot_safety_check(kernel_version: &str) -> RebootSafety {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = kernel_version;
        RebootSafety {
            safe: true,
            detail: String::from("not applicable on this platform"),
        }
    }
    #[cfg(target_os = "linux")]
    {
        reboot_safety_of(
            kernel_version,
            root_disk_driver().as_deref(),
            root_is_encrypted(),
            &|module| kernel_has_module(kernel_version, module),
        )
    }
}

/// The verdict of [`reboot_safety_check`] on the facts it reads from the machine: the driver of the
/// storage controller behind `/` (`None`: it could not be resolved), whether `/` is encrypted, and
/// whether `kernel_version` has a module (`has_module`).
#[cfg(any(target_os = "linux", test))]
fn reboot_safety_of(
    kernel_version: &str,
    root_driver: Option<&str>,
    root_encrypted: bool,
    has_module: &dyn Fn(&str) -> bool,
) -> RebootSafety {
    let mut reasons = Vec::new();
    let mut safe = true;

    match root_driver {
        Some(driver) => {
            if has_module(driver) {
                reasons.push(format!(
                    "root-disk driver `{driver}` is in {kernel_version}"
                ));
            } else {
                safe = false;
                reasons.push(format!(
                    "MISSING root-disk driver `{driver}` in {kernel_version} — the disk will \
                     not appear; install linux-modules-extra-{kernel_version}"
                ));
            }
        }
        None => reasons.push(String::from(
            "could not resolve the root disk's driver (check skipped)",
        )),
    }

    if root_encrypted {
        if has_module("dm-crypt") {
            reasons.push(String::from("dm-crypt present (LUKS root)"));
        } else {
            safe = false;
            reasons.push(format!(
                "MISSING dm-crypt in {kernel_version} — encrypted root unreachable"
            ));
        }
    }

    RebootSafety {
        safe,
        detail: reasons.join("; "),
    }
}

/// stdout of `program args...` (trimmed), or None on failure/empty.
#[cfg(target_os = "linux")]
fn capture(program: &str, args: &[&str]) -> Option<String> {
    // `ubuntu-drivers list` looks through all packages, which takes some seconds on a slow disk
    let ran = Run::new(Program::named(program), args, Env::ours(&[SYSTEM, DESKTOP]), Time::AtMost(Duration::from_secs(60))).plain_words().run().ok()?;
    if !ran.went_well() {
        return None;
    }
    let s = ran.out.text().trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Resolves the host storage controller driver backing `/` (e.g. `pata_atiixp`, `ahci`, `nvme`)
/// by walking sysfs ancestors of the root disk to its deepest PCI device function.
#[cfg(target_os = "linux")]
fn root_disk_driver() -> Option<String> {
    let src = capture("findmnt", &["-no", "SOURCE", "/"])?;
    // Inverse device tree (raw, no tree-drawing chars): find the TYPE=disk node.
    let tree = capture("lsblk", &["-rnso", "NAME,TYPE", &src])?;
    let disk = tree.lines().find_map(|line| {
        let mut it = line.split_whitespace();
        let name = it.next()?;
        if it.next() == Some("disk") {
            Some(name.to_string())
        } else {
            None
        }
    })?;
    // e.g. /sys/devices/pci0000:00/0000:00:14.1/ata1/host0/.../block/sda
    let real = std::fs::canonicalize(format!("/sys/block/{disk}")).ok()?;
    for anc in real.ancestors() {
        let name = match anc.file_name().and_then(|s| s.to_str()) {
            Some(n) => n,
            None => continue,
        };
        // A PCI function dir is "dddd:bb:dd.f" — two ':' and a '.'.
        if name.matches(':').count() == 2 && name.contains('.') {
            if let Ok(link) = std::fs::read_link(anc.join("driver")) {
                if let Some(d) = link.file_name().and_then(|s| s.to_str()) {
                    return Some(d.to_string()); // deepest PCI device first -> the controller
                }
            }
        }
    }
    None
}

/// Is `/` backed by a dm-crypt (LUKS) device anywhere in its stack?
#[cfg(target_os = "linux")]
fn root_is_encrypted() -> bool {
    capture("findmnt", &["-no", "SOURCE", "/"])
        .and_then(|src| capture("lsblk", &["-rnso", "TYPE", &src]))
        .map(|types| types.lines().any(|t| t.trim() == "crypt"))
        .unwrap_or(false)
}

/// Returns whether `module` is present for `kernel_version` in `modules.dep` or `modules.builtin`
/// (normalizing `-` and `_`).
#[cfg(target_os = "linux")]
fn kernel_has_module(kernel_version: &str, module: &str) -> bool {
    let base = format!("/lib/modules/{kernel_version}");
    let names = [module.replace('_', "-"), module.replace('-', "_")];
    for index in ["modules.dep", "modules.builtin"] {
        if let Ok(contents) = std::fs::read_to_string(format!("{base}/{index}")) {
            for n in &names {
                if contents.contains(&format!("/{n}.ko")) {
                    return true;
                }
            }
        }
    }
    false
}

/// Returns the highest version-sorted kernel directory under `/lib/modules` (default GRUB target).
#[cfg(target_os = "linux")]
pub fn newest_installed_kernel() -> Option<String> {
    let folders = std::fs::read_dir("/lib/modules").ok()?.flatten().filter(|entry| entry.path().is_dir());
    folders.filter_map(|entry| entry.file_name().into_string().ok()).max_by_key(|name| version_order(name))
}

/// For comparing version names: numbers count as numbers, so `6.8.0-45` comes after `6.8.0-9`.
#[cfg(any(target_os = "linux", test))]
fn version_order(name: &str) -> Vec<(String, u64)> {
    let mut parts = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let (text, behind) = rest.split_at(rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len()));
        let (number, behind) = behind.split_at(behind.find(|c: char| !c.is_ascii_digit()).unwrap_or(behind.len()));
        parts.push((text.to_string(), if number.is_empty() { 0 } else { number.parse().unwrap_or(u64::MAX) }));
        rest = behind;
    }
    parts
}

/// Builds an elevated apt/initramfs repair plan (`linux-modules-extra-<kver>` + `update-initramfs`)
/// when [`reboot_safety_check`] reports missing root-boot drivers; returns an empty plan if already safe.
pub fn repair_kernel_plan(kernel_version: &str) -> ProvisionPlan {
    repair_plan_for(
        kernel_version,
        &reboot_safety_check(kernel_version),
        cfg!(target_os = "linux") && which("apt-get"),
    )
}

/// The plan [`repair_kernel_plan`] makes for `kernel_version` whose reboot safety is `safety`, on a
/// machine that has `apt-get` or not (`apt`).
fn repair_plan_for(kernel_version: &str, safety: &RebootSafety, apt: bool) -> ProvisionPlan {
    if safety.safe {
        return ProvisionPlan::none(&format!(
            "{kernel_version} can already reach root ({}); nothing to repair",
            safety.detail
        ));
    }
    if apt {
        let extra = format!("linux-modules-extra-{kernel_version}");
        return ProvisionPlan::from_commands(
            format!(
                "{kernel_version} cannot reach root: {}. Install {extra} (it carries the \
                 missing driver) and rebuild that kernel's initramfs. Reboot afterwards to \
                 use the repaired kernel.",
                safety.detail
            ),
            true, // a reboot is needed to actually run the repaired kernel
            vec![
                ProvisionCommand::new("apt-get", &["install", "-y", extra.as_str()], true),
                ProvisionCommand::new("update-initramfs", &["-u", "-k", kernel_version], true),
            ],
        );
    }
    ProvisionPlan::none(&format!(
        "no automatic repair available for {kernel_version}: {}",
        safety.detail
    ))
}

// One-call startup readiness check (DLL surface)

/// Outcome of applying a remediation (`VideoStartupCheck::remediate`).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct VideoProvisionOutcome {
    /// Every step succeeded.
    pub ok: bool,
    /// A reboot is needed to finish (load the new driver / kernel).
    pub reboot_required: bool,
    /// Human-readable result / error.
    pub message: AzString,
}

impl From<ProvisionRunResult> for VideoProvisionOutcome {
    fn from(r: ProvisionRunResult) -> Self {
        VideoProvisionOutcome {
            ok: r.ok,
            reboot_required: r.reboot_required,
            message: r.message.into(),
        }
    }
}

/// Read-only startup check for hardware video decode readiness.
///
/// Run once at launch before the main event loop to detect missing codecs or drivers; if
/// remediation is needed, `remediate` applies driver or kernel fixes via consent and `pkexec`.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct VideoStartupCheck {
    /// Hardware video decode is usable right now.
    pub hw_decode_ready: bool,
    /// `true` when the default kernel can mount root (no initramfs shell) and the display
    /// initializes reliably (no black-screen handoff on proprietary NVIDIA with UEFI), indicating a safe reboot.
    pub boot_safe: bool,
    /// An automatic remediation exists (driver install and/or kernel repair).
    pub can_remediate: bool,
    /// Applying the remediation will require a reboot.
    pub needs_reboot: bool,
    /// One-line status for a startup banner.
    pub summary: AzString,
    /// Full multi-line report (capability + boot-safety + the exact commands a
    /// remediation would run) for a details pane / consent dialog.
    pub detail: AzString,
}

/// (boot_safe, human detail, a kernel repair is available)
#[cfg(target_os = "linux")]
fn startup_boot_check() -> (bool, String, bool) {
    let (root_safe, root_detail, repairable) = match newest_installed_kernel() {
        Some(k) => {
            let s = reboot_safety_check(&k);
            (
                s.safe,
                format!("kernel {k}: {}", s.detail),
                !s.safe && repair_kernel_plan(&k).possible,
            )
        }
        None => (
            true,
            String::from("no installed-kernel info available"),
            false,
        ),
    };
    // "Safe to reboot" must also mean "won't boot to a black screen".
    let (disp_safe, disp_detail) = display_boot_safe();
    (
        root_safe && disp_safe,
        format!("{root_detail}; display: {disp_detail}"),
        repairable,
    )
}
#[cfg(not(target_os = "linux"))]
fn startup_boot_check() -> (bool, String, bool) {
    (true, String::from("boot-safety check is Linux-only"), false)
}

/// Cross-platform display-safety check (checks NVIDIA/UEFI fbdev on Linux; `true` elsewhere).
#[cfg(target_os = "linux")]
fn display_ok() -> bool {
    display_boot_safe().0
}
#[cfg(not(target_os = "linux"))]
fn display_ok() -> bool {
    true
}

impl VideoStartupCheck {
    /// Run all the readiness checks (call once at startup). Inspection only.
    ///
    /// # Returns
    ///
    /// A new `VideoStartupCheck` instance initialized via `run` (for example `VideoStartupCheck::run(...)`).
    pub fn run() -> VideoStartupCheck {
        let probe = probe_hw_decode();
        let (boot_safe, boot_detail, kernel_repairable) = startup_boot_check();
        // `boot_safe` folds in two failure modes; split them so we message + fix
        // correctly: an unbootable *kernel* (repair plan) vs a *display* that would
        // boot black (driver plan = fbdev driver + X11 net).
        let display_safe = display_ok();

        let driver_plan = ProvisionPlan::detect();
        // Offer the driver plan when decode is missing OR the display would boot
        // black — the plan installs the fbdev driver and stages the X11 net.
        let driver_installable = driver_plan.possible && (!probe.available || !display_safe);

        let can_remediate = kernel_repairable || driver_installable;
        let needs_reboot = !boot_safe || (driver_installable && driver_plan.needs_reboot);

        let summary = if probe.available && boot_safe {
            String::from("Hardware video decode is ready.")
        } else if kernel_repairable {
            String::from(
                "A kernel update left the default kernel unbootable — a one-click repair is \
                 available.",
            )
        } else if !display_safe {
            String::from(
                "Your display would boot to a black screen — a one-click fix (fbdev driver + a \
                 safe fallback session) is available.",
            )
        } else if driver_installable {
            String::from("Hardware video decode is off, but the drivers can be installed.")
        } else {
            format!("Hardware video decode is unavailable: {}", probe.detail)
        };

        let mut detail = format!(
            "hardware decode: available={} backend={} — {}\nboot path: {} {}",
            probe.available,
            probe.backend,
            probe.detail,
            if boot_safe { "OK —" } else { "NOT SAFE —" },
            boot_detail,
        );
        if driver_installable {
            detail.push_str(&format!("\nremediation: {}", driver_plan.summary));
            for c in &driver_plan.commands {
                detail.push_str("\n  ");
                detail.push_str(&c.display);
            }
        }

        VideoStartupCheck {
            hw_decode_ready: probe.available,
            boot_safe,
            can_remediate,
            needs_reboot,
            summary: summary.into(),
            detail: detail.into(),
        }
    }

    /// Applies the driver or boot repairs identified by `run` after user consent, using elevated privileges.
    ///
    /// # Returns
    ///
    /// Resulting `VideoProvisionOutcome` value from `VideoStartupCheck::remediate`.
    pub fn remediate() -> VideoProvisionOutcome {
        Self::remediate_with_progress(&mut |_, _, _| {})
    }

    /// Runs kernel repair (if needed) and driver installation with continuous progress across both
    /// plans via `on_step(completed, total, cmd_display)`.
    ///
    /// Re-probes after kernel repair; if driver installation is no longer needed, progress stops early.
    pub fn remediate_with_progress(
        on_step: &mut dyn FnMut(usize, usize, &str),
    ) -> VideoProvisionOutcome {
        #[cfg(target_os = "linux")]
        let kernel_plan = newest_installed_kernel()
            .map(|k| repair_kernel_plan(&k))
            .filter(|p| p.possible);
        #[cfg(not(target_os = "linux"))]
        let kernel_plan: Option<ProvisionPlan> = None;

        let driver_plan_preview = ProvisionPlan::detect();
        let driver_needed_now = !probe_hw_decode().available || !display_ok();
        let total = kernel_plan.as_ref().map_or(0, |p| p.commands.len())
            + if driver_needed_now && driver_plan_preview.possible {
                driver_plan_preview.commands.len()
            } else {
                0
            };
        let mut done = 0usize;

        if let Some(rp) = &kernel_plan {
            let r = rp.run_with_progress(done, total, on_step);
            if !r.ok {
                return VideoProvisionOutcome::from(r);
            }
            done += rp.commands.len();
        }
        // Re-probe after kernel repair before deciding whether to run the driver plan.
        let need_driver = !probe_hw_decode().available || !display_ok();
        let dp = ProvisionPlan::detect();
        if need_driver && dp.possible {
            return VideoProvisionOutcome::from(dp.run_with_progress(done, total, on_step));
        }
        VideoProvisionOutcome {
            ok: true,
            reboot_required: false,
            message: AzString::from_const_str("nothing to remediate"),
        }
    }
}

/// Read-only hardware video encode capability check with software fallback detection (warns
/// when only software x264 encoding is available).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct VideoEncodeCheck {
    /// `VideoEncoder` encodes H.264 here right now: this build has an encode
    /// engine that loads on this machine, and the hardware encodes. False
    /// wherever `VideoEncoder::open` hands out an invalid handle.
    pub hw_encode_ready: bool,
    /// A software encoder (gstreamer `x264enc`) is available as a fallback.
    pub software_fallback: bool,
    /// Backend providing (or that would provide) hardware encode: "Vulkan Video",
    /// "VideoToolbox", "MediaCodec", or "none".
    pub backend: AzString,
    /// One-line capability summary for a banner / warning.
    pub summary: AzString,
    /// Full multi-line report (hardware + software fallback).
    pub detail: AzString,
}

impl VideoEncodeCheck {
    /// Probes hardware and software H.264 encode support at startup without modifying system
    /// state, noting when only software (x264) encoding is available.
    ///
    /// # Returns
    ///
    /// A new `VideoEncodeCheck` instance initialized via `run` (for example `VideoEncodeCheck::run(...)`).
    pub fn run() -> VideoEncodeCheck {
        let (hw, backend, hw_detail) = probe_hw_encode();
        let build = super::encode_engine_proven();
        let ready = hw && build.is_ok();
        let software_fallback = software_x264_available();
        let summary = if ready {
            format!("Hardware H.264 encode is ready ({backend}).")
        } else if let Err(why) = &build {
            if software_fallback {
                format!(
                    "This build's VideoEncoder cannot encode H.264 ({why}) — recording uses \
                     software (x264) encoding (slower, CPU-bound)."
                )
            } else {
                format!(
                    "No H.264 encoder available: this build's VideoEncoder cannot encode ({why}) \
                     and there is no software x264 (install gstreamer1.0-plugins-ugly)."
                )
            }
        } else if software_fallback {
            String::from(
                "Hardware H.264 encode is NOT available on this GPU — using software (x264) \
                 encoding (slower, CPU-bound).",
            )
        } else {
            String::from(
                "No H.264 encoder available: no hardware encode and no software x264 (install \
                 gstreamer1.0-plugins-ugly).",
            )
        };
        let engine = match &build {
            Ok(engine) => format!("encodes with {engine}"),
            Err(why) => format!("cannot encode ({why})"),
        };
        let detail = format!(
            "VideoEncoder in this build: {engine}\nhardware encode: available={hw} \
             backend={backend} — {hw_detail}\nsoftware fallback (gstreamer x264enc): {}",
            if software_fallback {
                "available"
            } else {
                "NOT found (install gstreamer1.0-plugins-ugly / x264)"
            },
        );
        VideoEncodeCheck {
            hw_encode_ready: ready,
            software_fallback,
            backend: AzString::from_const_str(backend),
            summary: summary.into(),
            detail: detail.into(),
        }
    }
}

/// Probe hardware H.264 **encode** capability: `(available, backend, detail)`.
fn probe_hw_encode() -> (bool, &'static str, String) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        return (
            true,
            "VideoToolbox",
            String::from("Apple VideoToolbox (built into the OS)"),
        );
    }
    // As the decode probe: what `VideoEncoder::open` does, from the build's own encode engine,
    // proven.
    #[cfg(target_os = "android")]
    {
        let probe = probe_of_engine("MediaCodec", super::encode_engine_proven());
        return (probe.available, probe.backend, probe.detail);
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        return match vulkan_has_ext(VK_EXT_VIDEO_ENCODE_H264) {
            Some(true) => (
                true,
                "Vulkan Video",
                String::from("VK_KHR_video_encode_h264 present"),
            ),
            Some(false) => (
                false,
                "Vulkan Video",
                String::from(
                    "Vulkan present but no VK_KHR_video_encode_h264 (GPU/driver lacks hardware \
                     H.264 encode — e.g. NVIDIA Maxwell / GTX 9xx are decode-only)",
                ),
            ),
            None => (
                false,
                "none",
                String::from("Vulkan loader not found / no usable GPU"),
            ),
        };
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_os = "linux",
        target_os = "windows"
    )))]
    {
        (
            false,
            "none",
            String::from("no hardware-encode backend for this platform"),
        )
    }
}

/// Whether gstreamer's software x264 encoder (`x264enc`) is installed + usable.
fn software_x264_available() -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        // `gst-inspect-1.0 x264enc` exits 0 iff the element is registered.
        // its first start on a machine makes a list of all plugins
        let env = Env::ours(&[SYSTEM, super::GSTREAMER]);
        let ask = Run::new(Program::on_path("gst-inspect-1.0"), ["x264enc"], env, Time::AtMost(Duration::from_secs(30)));
        return ask.out(Output::Dropped).err(Output::Dropped).run().is_ok_and(|ran| ran.went_well());
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// Outcome of [`ProvisionPlan::run`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProvisionRunResult {
    /// Every command succeeded.
    pub ok: bool,
    /// How many commands ran successfully before stopping.
    pub commands_run: usize,
    /// True when installation succeeded and a reboot is required to load the driver.
    pub reboot_required: bool,
    /// Human-readable result / error.
    pub message: String,
}

// Linux specifics

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(target_os = "linux")]
enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

/// Reads unique PCI GPU vendors from `/sys/class/drm/card*/device/vendor` without invoking `lspci`.
#[cfg(target_os = "linux")]
fn detect_gpu_vendors() -> Vec<GpuVendor> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir("/sys/class/drm") {
        Ok(e) => e,
        Err(_) => return out,
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // Match `cardN` exactly (skip connector nodes like `card0-eDP-1`).
        if !name.starts_with("card")
            || name.len() <= 4
            || !name[4..].bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        if let Ok(v) = std::fs::read_to_string(e.path().join("device/vendor")) {
            let vendor = match v.trim() {
                "0x10de" => GpuVendor::Nvidia,
                "0x1002" | "0x1022" => GpuVendor::Amd,
                "0x8086" => GpuVendor::Intel,
                _ => GpuVendor::Other,
            };
            if !out.contains(&vendor) {
                out.push(vendor);
            }
        }
    }
    out
}

/// Checks whether `prog` exists on `PATH` (read via `PlatformEnv::of_process`).
fn which(prog: &str) -> bool {
    which_in(PlatformEnv::of_process().path.as_deref(), prog)
}

/// Whether `prog` is a file in one of the directories of `path` (a `PATH` value).
fn which_in(path: Option<&std::ffi::OsStr>, prog: &str) -> bool {
    path.map(|paths| std::env::split_paths(paths).any(|p| p.join(prog).is_file()))
        .unwrap_or(false)
}

/// The available graphical/terminal privilege escalator, preferring `pkexec`
/// (polkit GUI prompt). It gets the password of the person, so it is not looked for on `PATH`.
fn elevator() -> Option<&'static str> {
    ["pkexec", "sudo"].into_iter().find(|name| of_the_system(name).is_ok())
}

// NVIDIA driver selection and X11 fallback staging on UEFI systems:
// Proprietary drivers without `nvidia-drm` `fbdev` console takeover (< 545) fail to evict
// `simpledrm` under Wayland, causing a black screen until VT switch; prefer >= 545 with prebuilt
// modules and stage a reversible X11 display-manager fallback when needed.

/// True when booted via UEFI (which sets up `simpledrm` before NVIDIA console takeover).
#[cfg(target_os = "linux")]
fn is_uefi() -> bool {
    std::path::Path::new("/sys/firmware/efi").exists()
}

/// Selected NVIDIA driver metapackage, precompiled kernel-module package for the running kernel
/// (avoiding DKMS / kernel upgrades), and whether it supports `nvidia-drm` `fbdev` (>= 545).
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
struct NvidiaDriverChoice {
    branch: u32,
    driver_pkg: String,
    modules_pkg: Option<String>,
    has_fbdev: bool,
}

/// Selects the highest NVIDIA driver branch from `ubuntu-drivers list`, preferring `fbdev`-capable
/// branches (`>= 545`); returns `None` if unavailable.
#[cfg(target_os = "linux")]
fn pick_nvidia_driver() -> Option<NvidiaDriverChoice> {
    let listing = capture("ubuntu-drivers", &["list"])?;
    parse_nvidia_listing(&listing)
}

/// Pure parser for `ubuntu-drivers list` output, split out so it is unit-testable
/// without the binary present.
#[cfg(target_os = "linux")]
fn parse_nvidia_listing(listing: &str) -> Option<NvidiaDriverChoice> {
    let mut best: Option<NvidiaDriverChoice> = None;
    for line in listing.lines() {
        let pkg = line.split(',').next().unwrap_or("").trim();
        // Plain desktop branch only: `nvidia-driver-<N>` parses; `-open`/`-server`
        // suffixes make the parse fail and are skipped.
        let branch = match pkg
            .strip_prefix("nvidia-driver-")
            .and_then(|s| s.parse::<u32>().ok())
        {
            Some(b) => b,
            None => continue,
        };
        let modules_pkg = line
            .split("provided by")
            .nth(1)
            .map(|s| s.trim().trim_end_matches(')').trim().to_string())
            .filter(|s| !s.is_empty());
        let choice = NvidiaDriverChoice {
            branch,
            driver_pkg: pkg.to_string(),
            modules_pkg,
            has_fbdev: branch >= 545,
        };
        // Prefer fbdev console takeover, then the higher branch.
        let key = |c: &NvidiaDriverChoice| (c.has_fbdev, c.branch);
        best = Some(match best {
            Some(cur) if key(&cur) >= key(&choice) => cur,
            _ => choice,
        });
    }
    best
}

/// Apt commands to install a chosen driver + its signed modules for this kernel.
#[cfg(target_os = "linux")]
fn nvidia_install_commands(choice: &NvidiaDriverChoice) -> Vec<ProvisionCommand> {
    let mut install: Vec<String> = vec!["install".into(), "-y".into(), choice.driver_pkg.clone()];
    if let Some(m) = &choice.modules_pkg {
        install.push(m.clone());
    }
    let install_ref: Vec<&str> = install.iter().map(|s| s.as_str()).collect();
    vec![
        ProvisionCommand::new("apt-get", &["update"], true),
        ProvisionCommand::new("apt-get", &install_ref, true),
    ]
}

/// The active display manager, from the systemd alias, for staging a fallback.
#[cfg(target_os = "linux")]
fn detect_display_manager() -> Option<&'static str> {
    let link = std::fs::read_link("/etc/systemd/system/display-manager.service").ok()?;
    let name = link.file_name()?.to_str()?.to_string();
    if name.contains("lightdm") {
        Some("lightdm")
    } else if name.contains("sddm") {
        Some("sddm")
    } else if name.contains("gdm") {
        Some("gdm")
    } else {
        None
    }
}

/// `plasmax11`, `gnome-xorg`: a name that can stand in the settings of a display manager. Those settings also name programs that root starts, one on
/// each line, so a file name with a line break in it would be more than a name.
#[cfg(any(target_os = "linux", test))]
fn is_a_session_name(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
    name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(is_plain)
}

/// Selects an installed X11 session from `/usr/share/xsessions` preferring the active desktop.
#[cfg(target_os = "linux")]
fn x11_fallback_session() -> Option<String> {
    let sessions: Vec<String> = std::fs::read_dir("/usr/share/xsessions")
        .ok()?
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_suffix(".desktop")
                .filter(|s| is_a_session_name(s))
                .map(|s| s.to_string())
        })
        .collect();
    // The desktop the session names is read through the one process reader, as `which` reads
    // `PATH` (a public entry with no app in reach).
    pick_x11_session(
        sessions,
        PlatformEnv::of_process().xdg_current_desktop.as_deref(),
    )
}

/// Chooses an X11 fallback session from `sessions`, matching `current_desktop`, known desktops,
/// or alphabetical order.
#[cfg(target_os = "linux")]
fn pick_x11_session(sessions: Vec<String>, current_desktop: Option<&str>) -> Option<String> {
    if sessions.is_empty() {
        return None;
    }
    if let Some(cur) = current_desktop {
        let cur = cur.to_lowercase();
        if let Some(m) = sessions
            .iter()
            .find(|s| cur.contains(&s.to_lowercase()) || s.to_lowercase().contains(&cur))
        {
            return Some(m.clone());
        }
    }
    for pref in [
        "plasmax11",
        "plasma",
        "cinnamon",
        "xfce",
        "gnome-xorg",
        "mate",
        "lxqt",
    ] {
        if let Some(m) = sessions.iter().find(|s| s.as_str() == pref) {
            return Some(m.clone());
        }
    }
    let mut sessions = sessions;
    sessions.sort();
    sessions.into_iter().next()
}

/// Stages a reversible display-manager drop-in selecting an X11 fallback session on UEFI systems
/// when installing proprietary NVIDIA drivers (keeping Wayland selectable).
#[cfg(target_os = "linux")]
fn visible_login_net_commands() -> Vec<ProvisionCommand> {
    if !is_uefi() {
        return Vec::new();
    }
    let dm = match detect_display_manager() {
        Some(d) => d,
        None => return Vec::new(),
    };
    let gdm_settings = match std::fs::read_to_string(GDM_SETTINGS) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        // settings that cannot be read are not replaced
        Err(_) => return Vec::new(),
    };
    let file = x11_fallback_file(dm, x11_fallback_session().as_deref(), &gdm_settings);
    file.map(|(path, text)| ProvisionCommand::writes(path, text)).into_iter().collect()
}

#[cfg(any(target_os = "linux", test))]
const GDM_SETTINGS: &str = "/etc/gdm3/custom.conf";

/// The file that makes the display manager `dm` start with X11, and its whole text. gdm has one settings file, so what stands in it (`gdm_settings`)
/// stays, and the switch comes behind it. `None`: there is no session to start, or gdm has the switch already.
#[cfg(any(target_os = "linux", test))]
fn x11_fallback_file(dm: &str, session: Option<&str>, gdm_settings: &str) -> Option<(&'static str, String)> {
    match dm {
        "lightdm" => {
            let name = session.filter(|name| is_a_session_name(name))?;
            Some((
                "/etc/lightdm/lightdm.conf.d/99-azul-x11-fallback.conf",
                format!(
                    "# azul: guaranteed-visible X11 fallback so nvidia+Wayland cannot boot black. Delete to restore.\n[Seat:*]\nuser-session={name}\nautologin-session={name}\n"
                ),
            ))
        }
        "sddm" => {
            let name = session.filter(|name| is_a_session_name(name))?;
            Some((
                "/etc/sddm.conf.d/99-azul-x11-fallback.conf",
                format!("# azul: guaranteed-visible X11 fallback. Delete to restore.\n[Autologin]\nSession={name}.desktop\n"),
            ))
        }
        "gdm" if gdm_settings.lines().any(|line| line.starts_with("WaylandEnable=false")) => None,
        "gdm" => {
            let line_end = if gdm_settings.is_empty() || gdm_settings.ends_with('\n') { "" } else { "\n" };
            Some((GDM_SETTINGS, format!("{gdm_settings}{line_end}[daemon]\nWaylandEnable=false\n")))
        }
        _ => None,
    }
}

/// Is the proprietary NVIDIA driver bound right now (so the simpledrm handoff and
/// the black-screen risk apply)?
#[cfg(target_os = "linux")]
fn nvidia_proprietary_active() -> bool {
    std::path::Path::new("/proc/driver/nvidia/version").exists()
}

/// Does the installed `nvidia-drm` expose the `fbdev` parameter (console
/// takeover, >= 545)? Reads the loaded module if present, else `modinfo`.
#[cfg(target_os = "linux")]
fn nvidia_drm_has_fbdev() -> bool {
    if std::path::Path::new("/sys/module/nvidia_drm/parameters/fbdev").exists() {
        return true;
    }
    match capture("uname", &["-r"]).and_then(|k| capture("modinfo", &["-k", &k, "nvidia-drm"])) {
        Some(info) => info
            .lines()
            .any(|l| l.starts_with("parm:") && l.contains("fbdev")),
        None => false,
    }
}

/// Is our X11 fallback net already staged (so a boot is guaranteed visible)?
#[cfg(target_os = "linux")]
fn x11_net_present() -> bool {
    [
        "/etc/lightdm/lightdm.conf.d/99-azul-x11-fallback.conf",
        "/etc/sddm.conf.d/99-azul-x11-fallback.conf",
    ]
    .iter()
    .any(|p| std::path::Path::new(p).exists())
        || std::fs::read_to_string(GDM_SETTINGS)
            .map(|s| s.contains("WaylandEnable=false"))
            .unwrap_or(false)
}

/// Checks whether the current UEFI display stack can boot without a `simpledrm` black screen.
#[cfg(target_os = "linux")]
fn display_boot_safe() -> (bool, String) {
    if !nvidia_proprietary_active() {
        return (true, String::from("not on the proprietary NVIDIA driver"));
    }
    if !is_uefi() {
        return (
            true,
            String::from("BIOS/CSM boot — no simple-framebuffer handoff"),
        );
    }
    if nvidia_drm_has_fbdev() {
        return (
            true,
            String::from("nvidia-drm fbdev console takeover present (Wayland boots lit)"),
        );
    }
    if x11_net_present() {
        return (
            true,
            String::from("X11 fallback session staged (nvidia Xorg lights the panel)"),
        );
    }
    (
        false,
        String::from(
            "proprietary NVIDIA on UEFI without nvidia-drm fbdev and no X11 fallback — the \
             desktop boots to a black screen until a VT switch",
        ),
    )
}

/// Builds an elevated NVIDIA driver installation plan, preferring `fbdev` branches and staging
/// an X11 fallback when on UEFI.
#[cfg(target_os = "linux")]
fn nvidia_plan() -> ProvisionPlan {
    let net_note = " A reversible X11-session fallback is also staged as a belt-and-suspenders \
                    guarantee against a black screen (Wayland stays selectable).";

    // Preferred path: ubuntu-drivers tells us which branches fit this GPU.
    if let Some(choice) = pick_nvidia_driver() {
        let mut commands = nvidia_install_commands(&choice);
        let net = visible_login_net_commands();
        let fbdev_note = if choice.has_fbdev {
            "It enables nvidia-drm fbdev console takeover, so the desktop boots lit on UEFI."
        } else {
            "This branch lacks fbdev console takeover, so an X11 fallback is staged to keep it \
             from booting black."
        };
        let net_suffix = if net.is_empty() { "" } else { net_note };
        commands.extend(net);
        return ProvisionPlan::from_commands(
            format!(
                "Install {} plus its signed modules for the running kernel (no DKMS build, no new \
                 kernel pulled), for Vulkan Video H.264/H.265 hardware decode. {} Replaces \
                 nouveau; needs a reboot (MOK enrolment under Secure Boot).{}",
                choice.driver_pkg, fbdev_note, net_suffix
            ),
            true,
            commands,
        );
    }

    // Fallbacks: no ubuntu-drivers listing — use the package manager default but
    // still stage the X11 net where we can (we can't guarantee fbdev).
    let base = String::from(
        "Install the proprietary NVIDIA driver for Vulkan Video H.264/H.265 hardware decode (the \
         open NVK driver does not expose it on this GPU). Replaces nouveau; needs a reboot (MOK \
         enrolment under Secure Boot).",
    );
    if which("ubuntu-drivers") {
        let mut commands = vec![ProvisionCommand::new("ubuntu-drivers", &["install"], true)];
        let net = visible_login_net_commands();
        let s = if net.is_empty() {
            base.clone()
        } else {
            format!("{base}{net_note}")
        };
        commands.extend(net);
        return ProvisionPlan::from_commands(s, true, commands);
    }
    if which("apt-get") || which("apt") {
        let mut commands = vec![
            ProvisionCommand::new("apt-get", &["update"], true),
            ProvisionCommand::new("apt-get", &["install", "-y", "nvidia-driver"], true),
        ];
        let net = visible_login_net_commands();
        let s = if net.is_empty() {
            base.clone()
        } else {
            format!("{base}{net_note}")
        };
        commands.extend(net);
        return ProvisionPlan::from_commands(s, true, commands);
    }
    if which("dnf") {
        return ProvisionPlan::from_commands(
            format!("{base} (Fedora: requires the RPM Fusion nonfree repo.)"),
            true,
            vec![ProvisionCommand::new(
                "dnf",
                &["install", "-y", "akmod-nvidia"],
                true,
            )],
        );
    }
    if which("pacman") {
        return ProvisionPlan::from_commands(
            base,
            true,
            vec![ProvisionCommand::new(
                "pacman",
                &["-S", "--needed", "--noconfirm", "nvidia"],
                true,
            )],
        );
    }
    if which("zypper") {
        return ProvisionPlan::from_commands(
            format!("{base} (openSUSE: requires the NVIDIA repo.)"),
            true,
            vec![ProvisionCommand::new(
                "zypper",
                &["install", "-y", "nvidia-video-G06"],
                true,
            )],
        );
    }
    ProvisionPlan::none(
        "NVIDIA GPU detected but no supported package manager found to install the driver",
    )
}

#[cfg(target_os = "linux")]
fn linux_plan() -> ProvisionPlan {
    let vendors = detect_gpu_vendors();
    let has_apt = which("apt-get") || which("apt");
    let has_dnf = which("dnf");
    let has_pacman = which("pacman");

    if vendors.contains(&GpuVendor::Nvidia) {
        return nvidia_plan();
    }

    if vendors.contains(&GpuVendor::Amd) || vendors.contains(&GpuVendor::Intel) {
        // AMD (RADV) and Intel (ANV) get Vulkan Video decode from recent Mesa —
        // a userspace package update, no reboot.
        let summary = String::from(
            "Update the Mesa Vulkan drivers (RADV for AMD / ANV for Intel), which include Vulkan \
             Video decode in recent versions. This is a userspace package update — no reboot, \
             though you may need to restart the application.",
        );
        if has_apt {
            return ProvisionPlan::from_commands(
                summary,
                false,
                vec![
                    ProvisionCommand::new("apt-get", &["update"], true),
                    ProvisionCommand::new(
                        "apt-get",
                        &["install", "-y", "mesa-vulkan-drivers"],
                        true,
                    ),
                ],
            );
        }
        if has_dnf {
            return ProvisionPlan::from_commands(
                summary,
                false,
                vec![ProvisionCommand::new(
                    "dnf",
                    &["install", "-y", "mesa-vulkan-drivers"],
                    true,
                )],
            );
        }
        if has_pacman {
            let pkg = if vendors.contains(&GpuVendor::Amd) {
                "vulkan-radeon"
            } else {
                "vulkan-intel"
            };
            return ProvisionPlan::from_commands(
                summary,
                false,
                vec![ProvisionCommand::new(
                    "pacman",
                    &["-S", "--needed", "--noconfirm", pkg],
                    true,
                )],
            );
        }
        return ProvisionPlan::none(
            "AMD/Intel GPU detected but no supported package manager found to update Mesa",
        );
    }

    ProvisionPlan::none("no NVIDIA/AMD/Intel GPU detected to provision")
}

// Install progress: streams command output and parses apt `APT::Status-Fd` lines into overall
// percentage and current step text.

/// State of a (possibly background) provisioning install.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisionState {
    /// Not started.
    Idle,
    /// A command is currently running.
    Running,
    /// All commands succeeded.
    Succeeded,
    /// A command failed (see `message`); the install stopped.
    Failed,
}

/// Which phase an apt `Status-Fd` line reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AptPhase {
    /// Downloading archives (`dlstatus:`).
    Download,
    /// Unpacking / configuring (`pmstatus:`).
    Install,
    /// An error line (`pmerror:`).
    Error,
    /// A conffile prompt (`pmconffile:`).
    ConfFile,
}

/// One parsed apt `Status-Fd` line.
#[derive(Debug, Clone, PartialEq)]
pub struct AptStatus {
    /// The phase this line reports.
    pub phase: AptPhase,
    /// apt's own 0..100 percent for that phase.
    pub percent: f32,
    /// Human-readable description (e.g. "Setting up nvidia-driver-535").
    pub description: String,
}

/// Parses an apt `-o APT::Status-Fd=N` line (`kind:item:percent:description`), splitting on at most
/// three colons so URLs in `description` stay intact; returns `None` for non-status lines.
pub fn parse_apt_status_line(line: &str) -> Option<AptStatus> {
    let mut parts = line.splitn(4, ':');
    let kind = parts.next()?;
    let phase = match kind {
        "dlstatus" => AptPhase::Download,
        "pmstatus" => AptPhase::Install,
        "pmerror" => AptPhase::Error,
        "pmconffile" => AptPhase::ConfFile,
        _ => return None,
    };
    let _item = parts.next()?;
    let percent = parts.next()?.trim().parse::<f32>().ok()?;
    let description = parts.next().unwrap_or("").trim().to_string();
    Some(AptStatus {
        phase,
        percent: percent.clamp(0.0, 100.0),
        description,
    })
}

/// Maps an apt status update to a 0..100 intra-command percentage (`Download` fills 0..50,
/// `Install` fills 50..100).
pub fn command_percent(status: &AptStatus) -> f32 {
    match status.phase {
        AptPhase::Download => status.percent * 0.5,
        AptPhase::Install => 50.0 + status.percent * 0.5,
        // Error/conffile don't move the bar.
        AptPhase::Error | AptPhase::ConfFile => 0.0,
    }
}

/// Overall 0..100 across the whole plan: completed commands count full, the
/// in-flight command contributes its own fraction.
pub fn overall_percent(completed_steps: usize, total_steps: usize, cmd_percent: f32) -> u32 {
    if total_steps == 0 {
        return 100;
    }
    let cmd = cmd_percent.clamp(0.0, 100.0);
    let done = (completed_steps.min(total_steps)) as f32 * 100.0;
    let overall = (done + cmd) / total_steps as f32;
    overall.clamp(0.0, 100.0).round() as u32
}

#[cfg(test)]
#[path = "provision_test.rs"]
mod env_tests;

#[cfg(test)]
mod provision_tests {
    use super::*;

    /// Verifies `probe_hw_decode` never panics and preserves `available => !can_remediate`.
    #[test]
    fn probe_runs_and_is_self_consistent() {
        let p = probe_hw_decode();
        // available <=> not remediable (you don't offer an install when it works).
        if p.available {
            assert!(!p.can_remediate);
        }
        assert!(!p.backend.is_empty());
        assert!(!p.detail.is_empty());
        eprintln!(
            "[provision] hw-decode available={} backend={} detail={:?} remediate={}",
            p.available, p.backend, p.detail, p.can_remediate
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_detects_a_gpu_vendor() {
        // CI containers may have no /sys GPU node; only assert structure.
        let vendors = detect_gpu_vendors();
        eprintln!("[provision] gpu vendors: {vendors:?}");
    }

    /// Verifies `ProvisionPlan::detect` produces consistent commands, summary, and elevation fields.
    #[cfg(target_os = "linux")]
    #[test]
    fn plan_is_well_formed_when_possible() {
        let plan = ProvisionPlan::detect();
        eprintln!(
            "[provision] possible={} elevation={} reboot={} cmds={}",
            plan.possible,
            plan.needs_elevation,
            plan.needs_reboot,
            plan.commands.len()
        );
        for c in &plan.commands {
            assert!(
                !c.display.is_empty(),
                "every command renders for the consent UI"
            );
            assert!(!c.program.is_empty());
            eprintln!("  - {} (elevated={})", c.display, c.elevated);
        }
        if plan.possible {
            assert!(!plan.commands.is_empty());
            assert!(!plan.summary.is_empty());
            // possible plans always touch system packages → elevation.
            assert!(plan.needs_elevation);
            // ...and the escalator must be named (this box has pkexec — the
            // secure graphical path).
            assert!(plan.elevation == "pkexec" || plan.elevation == "sudo");
        } else {
            assert_eq!(plan.elevation, "none");
        }
        // possible == (commands non-empty) invariant.
        assert_eq!(plan.possible, !plan.commands.is_empty());
    }

    #[test]
    fn elevated_command_display_includes_pkexec() {
        let c = ProvisionCommand::new("ubuntu-drivers", &["install"], true);
        assert_eq!(c.display, "pkexec ubuntu-drivers install");
        assert_eq!(c.program, "ubuntu-drivers");
        assert_eq!(c.args, vec!["install"]);
        let plain = ProvisionCommand::new("winget", &["install", "x"], false);
        assert_eq!(plain.display, "winget install x");
    }

    /// With `~/bin` first in `PATH`, `pkexec apt-get` would run `~/bin/apt-get` as root.
    #[test]
    fn a_program_for_root_is_named_by_its_whole_path() {
        let find = |name: &str| if name == "dracut" { Err(NotFound::Nowhere) } else { Ok(PathBuf::from(format!("/usr/bin/{name}"))) };
        assert_eq!(words_for_root("ubuntu-drivers", &find), Ok(vec!["/usr/bin/ubuntu-drivers".to_string()]));
        let words = words_for_root("apt-get", &find).unwrap();
        assert_eq!(words, ["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", "/usr/bin/apt-get", "-o", "DPkg::Lock::Timeout=600"]);
        assert_eq!(words_for_root("dracut", &find), Err("dracut".to_string()));
    }

    /// apt Status-Fd lines parse into phase + percent + a description that keeps
    /// its embedded colons (URLs); non-status chatter yields None.
    #[test]
    fn apt_status_lines_parse() {
        let dl = parse_apt_status_line("dlstatus:1:13.3766:Hole http://archive.ubuntu.com/x")
            .expect("dlstatus parses");
        assert_eq!(dl.phase, AptPhase::Download);
        assert!((dl.percent - 13.3766).abs() < 0.001);
        assert_eq!(dl.description, "Hole http://archive.ubuntu.com/x");

        let pm =
            parse_apt_status_line("pmstatus:nvidia-driver-535:50.0:Setting up nvidia-driver-535")
                .expect("pmstatus parses");
        assert_eq!(pm.phase, AptPhase::Install);
        assert_eq!(pm.percent, 50.0);

        assert_eq!(
            parse_apt_status_line("pmerror:pkg:0:boom").unwrap().phase,
            AptPhase::Error
        );
        assert_eq!(
            parse_apt_status_line("pmconffile:/etc/x:0:prompt")
                .unwrap()
                .phase,
            AptPhase::ConfFile
        );
        // Plain apt output / arbitrary lines are not status lines.
        assert!(parse_apt_status_line("Unpacking nvidia-driver-535 ...").is_none());
        assert!(parse_apt_status_line("").is_none());
    }

    /// Download fills the lower half of a command, install the upper half.
    #[test]
    fn command_percent_splits_download_and_install() {
        let dl = AptStatus {
            phase: AptPhase::Download,
            percent: 100.0,
            description: String::new(),
        };
        assert_eq!(command_percent(&dl), 50.0);
        let pm0 = AptStatus {
            phase: AptPhase::Install,
            percent: 0.0,
            description: String::new(),
        };
        assert_eq!(command_percent(&pm0), 50.0);
        let pm100 = AptStatus {
            phase: AptPhase::Install,
            percent: 100.0,
            description: String::new(),
        };
        assert_eq!(command_percent(&pm100), 100.0);
    }

    /// Overall percent counts finished commands as full and adds the in-flight
    /// command's fraction; degenerate inputs clamp.
    #[test]
    fn overall_percent_combines_steps_and_command() {
        // 2-command plan: command 0 fully done, command 1 at 50% -> (100+50)/2 = 75.
        assert_eq!(overall_percent(1, 2, 50.0), 75);
        // Zero progress on step 0 -> 0.
        assert_eq!(overall_percent(0, 2, 0.0), 0);
        // Everything done.
        assert_eq!(overall_percent(2, 2, 100.0), 100);
        // No steps -> trivially complete; out-of-range clamps.
        assert_eq!(overall_percent(0, 0, 0.0), 100);
        assert_eq!(overall_percent(5, 2, 999.0), 100);
    }

    /// The kernel can boot when the module set of the target has the driver of the disk behind `/` (and
    /// `dm-crypt` when `/` is encrypted); a target without one is not safe and says which is missing.
    #[test]
    fn a_kernel_reaches_root_when_it_has_the_root_disk_driver_and_dm_crypt_if_encrypted() {
        let with = |modules: &'static [&'static str]| move |m: &str| modules.contains(&m);

        let ok = reboot_safety_of("6.8.0-1", Some("ahci"), false, &with(&["ahci"]));
        assert!(ok.safe, "{}", ok.detail);
        assert!(ok.detail.contains("`ahci` is in 6.8.0-1"), "{}", ok.detail);

        let bare = reboot_safety_of("0.0.0-nonexistent-generic", Some("nvme"), false, &with(&[]));
        assert!(!bare.safe, "a kernel with no module of the disk must be unsafe: {}", bare.detail);
        assert!(
            bare.detail.contains("MISSING root-disk driver `nvme`")
                && bare.detail.contains("linux-modules-extra-0.0.0-nonexistent-generic"),
            "{}",
            bare.detail
        );

        let luks = reboot_safety_of("6.8.0-1", Some("nvme"), true, &with(&["nvme"]));
        assert!(!luks.safe && luks.detail.contains("MISSING dm-crypt"), "{}", luks.detail);
        let luks = reboot_safety_of("6.8.0-1", Some("nvme"), true, &with(&["nvme", "dm-crypt"]));
        assert!(luks.safe && luks.detail.contains("dm-crypt present"), "{}", luks.detail);

        // A disk whose driver cannot be resolved does not fail the check (it is skipped, and says so).
        let unknown = reboot_safety_of("6.8.0-1", None, false, &with(&[]));
        assert!(unknown.safe && unknown.detail.contains("check skipped"), "{}", unknown.detail);
    }

    /// The one-call startup check is self-consistent and produces a non-empty
    /// summary/detail; on this (now-repaired) box the boot path is safe.
    #[test]
    fn startup_check_is_self_consistent() {
        let c = VideoStartupCheck::run();
        eprintln!(
            "[startup] hw_ready={} boot_safe={} remediable={} reboot={} :: {}",
            c.hw_decode_ready,
            c.boot_safe,
            c.can_remediate,
            c.needs_reboot,
            c.summary.as_str()
        );
        assert!(!c.summary.as_str().is_empty());
        assert!(!c.detail.as_str().is_empty());
        // Ready and boot-safe implies no remediation needed.
        if c.hw_decode_ready && c.boot_safe {
            assert!(!c.can_remediate);
        }
    }

    /// A kernel that cannot reach root gets an apt/initramfs repair plan (when apt is there); one that can
    /// needs no repair.
    #[test]
    fn repair_plan_targets_modules_extra() {
        let safe = RebootSafety { safe: true, detail: String::from("fine") };
        let broken = RebootSafety { safe: false, detail: String::from("MISSING root-disk driver `ahci`") };

        let none = repair_plan_for("6.8.0-1", &safe, true);
        assert!(!none.possible, "a bootable kernel needs no repair");

        let plan = repair_plan_for("0.0.0-nonexistent-generic", &broken, true);
        assert!(plan.possible, "a broken kernel on apt should be repairable");
        let cmds: Vec<&str> = plan.commands.iter().map(|c| c.display.as_str()).collect();
        let joined = cmds.join(" | ");
        assert!(
            joined.contains("linux-modules-extra-0.0.0-nonexistent-generic"),
            "got: {joined}"
        );
        assert!(joined.contains("update-initramfs"), "got: {joined}");
        assert!(plan.needs_elevation && plan.needs_reboot);

        let no_apt = repair_plan_for("0.0.0-nonexistent-generic", &broken, false);
        assert!(!no_apt.possible, "no apt, no automatic repair");
    }

    /// The running kernel reaches root (`safe = true`) on this machine, whose `/lib/modules` is read; a kernel with no
    /// module tree fails (`safe = false`).
    ///
    /// Ignored unless the feature `real-machine-tests` is on: the check names the driver of the storage controller behind `/`
    /// from sysfs (`root_disk_driver`: the deepest PCI function of the root disk), and a machine that has none - a disk on
    /// the Hyper-V bus, a container, a network root - skips it and calls every kernel safe (the hermetic `reboot_safety_of`
    /// tests pin that down). A CI runner is one or the other by the VM it gets (six runners of `ubuntu-22.04`: three with an
    /// NVMe disk on a PCI function, three with a SCSI disk on the Hyper-V bus), so this test is red on one run in two. Run it
    /// on a real Linux desktop with
    /// `cargo test -p azul-dll --lib --features real-machine-tests reboot_safety_passes_running_kernel -- --nocapture`.
    #[cfg(target_os = "linux")]
    #[test]
    #[cfg_attr(not(feature = "real-machine-tests"), ignore = "needs a real Linux desktop: a root disk behind a PCI storage controller, which a CI runner has on one run in two")]
    fn reboot_safety_passes_running_kernel_fails_a_bare_one() {
        if let Some(kver) = capture("uname", &["-r"]) {
            let r = reboot_safety_check(&kver);
            eprintln!("[reboot-safety] {kver}: safe={} — {}", r.safe, r.detail);
            assert!(r.safe, "running kernel must reach root: {}", r.detail);
        }
        let bad = reboot_safety_check("0.0.0-nonexistent-generic");
        assert!(
            !bad.safe,
            "a kernel with no module tree must be unsafe: {}",
            bad.detail
        );
    }

    /// On this machine (its `/lib/modules`, its apt) a broken kernel gets an apt/initramfs repair plan and the running kernel needs no repair.
    ///
    /// Ignored unless the feature `real-machine-tests` is on, for the reason of `reboot_safety_passes_running_kernel_fails_a_bare_one`:
    /// a machine whose root disk has no PCI storage controller gives no verdict about a bare kernel, so no repair plan. Run it on a
    /// real Linux desktop with
    /// `cargo test -p azul-dll --lib --features real-machine-tests the_repair_plan_of_this_machine -- --nocapture`.
    #[cfg(target_os = "linux")]
    #[test]
    #[cfg_attr(not(feature = "real-machine-tests"), ignore = "needs a real Linux desktop: a root disk behind a PCI storage controller, which a CI runner has on one run in two")]
    fn the_repair_plan_of_this_machine_leaves_its_running_kernel_alone_and_fixes_a_bare_one() {
        if let Some(kver) = capture("uname", &["-r"]) {
            assert!(
                !repair_kernel_plan(&kver).possible,
                "the running (bootable) kernel needs no repair"
            );
        }
        let plan = repair_kernel_plan("0.0.0-nonexistent-generic");
        if which("apt-get") {
            assert!(plan.possible, "a broken kernel on apt should be repairable");
            let cmds: Vec<&str> = plan.commands.iter().map(|c| c.display.as_str()).collect();
            let joined = cmds.join(" | ");
            assert!(
                joined.contains("linux-modules-extra-0.0.0-nonexistent-generic"),
                "got: {joined}"
            );
            assert!(joined.contains("update-initramfs"), "got: {joined}");
            assert!(plan.needs_elevation && plan.needs_reboot);
        }
    }

    /// Verifies `parse_nvidia_listing` prefers `fbdev` branches (`>= 545`), then highest version,
    /// skipping `-open`/`-server` variants.
    #[cfg(target_os = "linux")]
    #[test]
    fn nvidia_picker_prefers_fbdev_then_highest() {
        let listing = "\
nvidia-driver-535, (kernel modules provided by linux-modules-nvidia-535-generic-hwe-24.04)
nvidia-driver-580, (kernel modules provided by linux-modules-nvidia-580-generic-hwe-24.04)
nvidia-driver-535-server, (kernel modules provided by \
                       linux-modules-nvidia-535-server-generic-hwe-24.04)
nvidia-driver-580-open, (kernel modules provided by \
                       linux-modules-nvidia-580-open-generic-hwe-24.04)";
        let choice = parse_nvidia_listing(listing).expect("a branch is chosen");
        assert_eq!(
            choice.driver_pkg, "nvidia-driver-580",
            "the fbdev branch wins"
        );
        assert!(choice.has_fbdev);
        assert_eq!(
            choice.modules_pkg.as_deref(),
            Some("linux-modules-nvidia-580-generic-hwe-24.04"),
            "the signed-modules package is parsed"
        );

        // A 535-only box still gets a plan (535), but flagged no-fbdev so the net
        // is the thing that keeps it from booting black.
        let only535 = "nvidia-driver-535, (kernel modules provided by \
                       linux-modules-nvidia-535-generic-hwe-24.04)";
        let c = parse_nvidia_listing(only535).unwrap();
        assert_eq!(c.branch, 535);
        assert!(!c.has_fbdev);

        // Non-NVIDIA lines yield None.
        assert!(parse_nvidia_listing("intel-microcode, (x)\n").is_none());
    }

    /// The install commands for a chosen driver carry both the driver metapackage
    /// and the signed-modules package, all elevated.
    #[cfg(target_os = "linux")]
    #[test]
    fn nvidia_install_commands_include_driver_and_modules() {
        let choice = NvidiaDriverChoice {
            branch: 580,
            driver_pkg: "nvidia-driver-580".into(),
            modules_pkg: Some("linux-modules-nvidia-580-generic-hwe-24.04".into()),
            has_fbdev: true,
        };
        let joined = nvidia_install_commands(&choice)
            .iter()
            .map(|c| c.display.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(joined.contains("nvidia-driver-580"), "{joined}");
        assert!(
            joined.contains("linux-modules-nvidia-580-generic-hwe-24.04"),
            "{joined}"
        );
    }

    /// Display-safety is self-consistent and always reports a non-empty reason.
    #[cfg(target_os = "linux")]
    #[test]
    fn display_boot_safety_is_self_consistent() {
        let (safe, detail) = display_boot_safe();
        assert!(!detail.is_empty());
        eprintln!("[display] safe={safe} — {detail}");
    }
}
