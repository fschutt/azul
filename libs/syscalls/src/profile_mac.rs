//! The beginning of each sandbox profile on a Mac: what a program needs before its first line, and no more. The engine of a job, a native job and the
//! engine of an app all begin with [`START`] and add their own lines, so a line that is too wide is fixed once.
//!
//! A profile is a text for `/usr/bin/sandbox-exec`. Two habits of such texts opened more than we knew (read in the library of macOS 15.5, 29 December
//! 2026):
//!
//! - `(import "system.sb")` takes over whatever Apple writes into that file, now or with the next macOS. Example: all services whose name an app gave
//!   itself, and every number that `sysctl` tells. So there is no import here, and each line names what it opens.
//! - `(version 1)` loads a list of 31 `allow` lines for old profiles, which `(deny default)` does not take back. Example: with it a program asks about
//!   every process of the machine (`process-info*`). Version 3, the newest that Apple's own files use, has six of them, and they are closed here.
//!
//! What a macOS that is newer than these lines needs more is refused, so a program then does not start. That is meant: the try before each job says so.

use std::path::{Component, Path, PathBuf};

/// The common beginning. The last rule that fits counts, so what a profile adds goes after it.
pub static START: &str = r#"(version 3)
(deny default)
; what version 3 opens by itself
(deny file-lock mach-task-exception-port-set mach-task-special-port* process-info-sandbox-container sandbox-check syscall-mig)

; the libraries of macOS. They lie in one big file, which is under /System/Volumes/Preboot and is called /System/Cryptexes/OS
(allow file-read* file-test-existence file-map-executable
  (subpath "/usr/lib") (subpath "/System/Library/Frameworks") (subpath "/System/Library/PrivateFrameworks")
  (subpath "/System/Cryptexes/OS") (subpath "/System/Volumes/Preboot/Cryptexes/OS"))
(allow file-read* file-test-existence (literal "/"))
(allow file-read-metadata file-test-existence
  (path-ancestors "/System/Library/Frameworks") (path-ancestors "/System/Cryptexes/OS") (path-ancestors "/System/Volumes/Preboot/Cryptexes/OS") (path-ancestors "/usr/lib"))
; these three are links into /private
(allow file-read-metadata file-test-existence (literal "/etc") (literal "/tmp") (literal "/var"))
; the loader asks whether the signature of a library is good, and whether it is in a sandbox
(allow system-fcntl (fcntl-command F_ADDFILESIGS_RETURN F_CHECK_LV F_GETPATH F_GETFD F_SETFD F_GETPROTECTIONCLASS F_GETSIGSINFO F_NOCACHE F_SPECULATIVE_READ))
(allow system-mac-syscall (mac-policy-name "AMFI" "vnguard"))
(allow system-mac-syscall (require-all (mac-policy-name "Sandbox") (require-any (mac-syscall-number 2) (mac-syscall-number 67))))
; Apple notes that programs crash at their start without this one. It names no service: those are closed until a profile names them
(allow mach-bootstrap)

(allow file-read* file-test-existence (literal "/dev/random") (literal "/dev/urandom"))
(allow file-read* file-write-data file-test-existence (literal "/dev/null") (literal "/dev/zero"))

; about itself only. The command line and the environment of every other program of the same user are told to whoever has ONE of two rights: this one for
; other programs, or `sysctl-read` for the name `kern.procargs2`. So no profile opens either of them (tried on macOS 15.5: each alone was enough)
(allow process-info* (target self))
(allow signal (target self))
; numbers of the machine: its processor, its memory, the version of macOS. No list of processes
(allow sysctl-read
  (sysctl-name-prefix "hw.") (sysctl-name-prefix "machdep.cpu.")
  (sysctl-name "kern.argmax" "kern.hostname" "kern.maxfilesperproc" "kern.ngroups" "kern.osproductversion" "kern.osproductversioncompat"
    "kern.osrelease" "kern.ostype" "kern.osversion" "kern.secure_kernel" "kern.usrstack64" "kern.version" "machdep.ptrauth_enabled"
    "security.mac.lockdown_mode_state" "sysctl.proc_translated" "vm.loadavg" "vm.pagesize"))

; the calls of the kernel, by name. All others are refused, so a call that the next macOS brings stays closed until a person has read what it does.
; Tried on macOS 15.5 with shells, git, clang, swift, python, rustc and cargo, which all ran behind it. macOS adds by itself the calls that belong to an
; open rule, for example `connect` when a rule opens a port.
; A program ends when one of these four is refused: host_get_clock_service (/usr/bin/true ends by signal 6), and by Apple's published code
; mach_generate_activity_id, host_create_mach_voucher_trap (libdispatch, voucher.c) and task_restartable_ranges_register (libobjc, objc-cache.mm)
(allow syscall-unix
  (syscall-group-bsdthread) (syscall-group-chflags) (syscall-group-close) (syscall-group-fcntl) (syscall-group-getfsstat) (syscall-group-kevent) (syscall-group-kqueue)
  (syscall-group-mkdir) (syscall-group-pthread) (syscall-group-read) (syscall-group-recv) (syscall-group-rlimit) (syscall-group-select) (syscall-group-send)
  (syscall-group-signal) (syscall-group-sockopt) (syscall-group-stat) (syscall-group-statfs) (syscall-group-ulock) (syscall-group-write)
  (syscall-number
    SYS___disable_threadsignal SYS___mac_syscall SYS___semwait_signal SYS___semwait_signal_nocancel SYS_abort_with_payload SYS_accept SYS_accept_nocancel
    SYS_access SYS_chdir SYS_chmod SYS_chmod_extended SYS_clonefileat SYS_copyfile SYS_csops SYS_csops_audittoken SYS_csrctl SYS_dup SYS_dup2 SYS_execve SYS_exit
    SYS_faccessat SYS_fchdir SYS_fchmod SYS_fchmodat SYS_fclonefileat SYS_fdatasync SYS_fgetattrlist SYS_fgetxattr SYS_flistxattr SYS_flock SYS_fork SYS_fpathconf
    SYS_fremovexattr SYS_fsetattrlist SYS_fsetxattr SYS_fsgetpath SYS_fsync SYS_fsync_nocancel SYS_ftruncate SYS_futimes SYS_getattrlist SYS_getattrlistat
    SYS_getattrlistbulk SYS_getdirentries64 SYS_getdtablesize SYS_getegid SYS_getentropy SYS_geteuid SYS_getgid SYS_getgroups SYS_getitimer SYS_getpeername SYS_getpgid
    SYS_getpgrp SYS_getpid SYS_getppid SYS_getpriority SYS_getrusage SYS_getsid SYS_getsockname SYS_gettid SYS_gettimeofday SYS_getuid SYS_getxattr SYS_ioctl
    SYS_iopolicysys SYS_issetugid SYS_kill SYS_link SYS_linkat SYS_listen SYS_listxattr SYS_lseek SYS_madvise SYS_map_with_linking_np SYS_mincore SYS_mkfifo
    SYS_mlock SYS_mmap SYS_mprotect SYS_mremap_encrypted SYS_msync SYS_msync_nocancel SYS_munlock SYS_munmap SYS_open SYS_open_nocancel SYS_openat SYS_openat_nocancel
    SYS_pathconf SYS_pipe SYS_poll SYS_poll_nocancel SYS_posix_spawn SYS_proc_info SYS_readlink SYS_readlinkat SYS_removexattr SYS_rename SYS_renameat SYS_renameatx_np
    SYS_rmdir SYS_setattrlist SYS_setattrlistat SYS_setitimer SYS_setpgid SYS_setsid SYS_setxattr SYS_shared_region_check_np SYS_shared_region_map_and_slide_2_np
    SYS_shutdown SYS_socket SYS_socketpair SYS_symlink SYS_symlinkat SYS_sync SYS_sysctl SYS_sysctlbyname SYS_thread_selfid SYS_thread_selfusage SYS_truncate SYS_umask
    SYS_unlink SYS_unlinkat SYS_utimes SYS_vfork SYS_wait4 SYS_wait4_nocancel SYS_waitid SYS_waitid_nocancel SYS_workq_kernreturn SYS_workq_open))
(allow syscall-mach
  (machtrap-number
    MSC__kernelrpc_mach_port_allocate_trap MSC__kernelrpc_mach_port_construct_trap MSC__kernelrpc_mach_port_deallocate_trap MSC__kernelrpc_mach_port_destruct_trap
    MSC__kernelrpc_mach_port_get_attributes_trap MSC__kernelrpc_mach_port_guard_trap MSC__kernelrpc_mach_port_insert_member_trap
    MSC__kernelrpc_mach_port_insert_right_trap MSC__kernelrpc_mach_port_mod_refs_trap MSC__kernelrpc_mach_port_request_notification_trap
    MSC__kernelrpc_mach_port_type_trap MSC__kernelrpc_mach_vm_allocate_trap MSC__kernelrpc_mach_vm_deallocate_trap MSC__kernelrpc_mach_vm_map_trap
    MSC__kernelrpc_mach_vm_protect_trap MSC__kernelrpc_mach_vm_purgable_control_trap MSC_host_create_mach_voucher_trap MSC_host_self_trap MSC_mach_msg2_trap MSC_mach_msg_overwrite_trap
    MSC_mach_generate_activity_id MSC_mach_msg_trap MSC_mach_reply_port MSC_mach_timebase_info_trap MSC_mk_timer_create MSC_mk_timer_destroy MSC_semaphore_signal_trap
    MSC_semaphore_timedwait_trap MSC_semaphore_wait_trap MSC_syscall_thread_switch MSC_task_self_trap MSC_thread_get_special_reply_port MSC_thread_self_trap))
(allow syscall-mig
  (kernel-mig-routine _mach_make_memory_entry clock_get_time host_get_clock_service host_info mach_port_get_context_from_user mach_port_get_refs mach_port_is_connection_for_service
    mach_port_set_attributes mach_vm_copy mach_vm_map_external semaphore_create semaphore_destroy task_get_special_port_from_user task_info_from_user
    task_restartable_ranges_register task_restartable_ranges_synchronize thread_info thread_policy_set))
"#;

/// What the engine for WebAssembly needs after [`START`], for the engine of a job (azci) and the one of an app (azrun). Taken from the source of the engine that
/// `Cargo.lock` names (fschutt/wasmer 09723a514c with tokio 1.54.1 and mio 1.2.5), one line for each thing.
///
/// No test on Linux finds a line that is missing here: the engine asks a Mac for other things than Linux (`kqueue` for `epoll`, `shm_open` for
/// `memfd_create`). Only a start of the real engine on a Mac behind the profile shows it. Example: until 30 December 2026 `F_DUPFD_CLOEXEC` was missing,
/// and every job and every app would have ended at its start. So who moves the pin of the engine runs that start again.
///
/// What stays closed though the source has it: `task_set_exception_ports`, which only lets the debugger lldb work and whose answer the engine does not look at;
/// and `IPV6_V6ONLY`, which it sets only when a program listens on an address of IPv6. No profile opens such an address.
pub static ENGINE: &str = r#"
; the compiler of the engine writes code and runs it
(allow dynamic-code-generation)
; the memory that a program shares with its copy after a split is an object with a name (lib/vm/src/mem_object.rs, `/wsm` and a number). The two calls
; that make it and take its name away are on no list of the beginning
(allow ipc-posix-shm* (ipc-posix-name-prefix "/wsm") (ipc-posix-name-prefix "wsm"))
(allow syscall-unix (syscall-number SYS_shm_open SYS_shm_unlink))
; F_DUPFD_CLOEXEC: the runtime copies the handle of its `kqueue`, so that another thread can wake it (mio, waker/selector.rs). Refused: no engine starts
; F_GETFL: whether a file that is mapped may be written (lib/vm/src/mem_object.rs), and the two for files that a program opens to append
; F_SETFL: the same (lib/virtual-fs/src/host_fs.rs), and the pair of sockets of the runtime for signals, which must not wait (mio, uds/mod.rs)
; F_FULLFSYNC: `File::sync_all` and `sync_data` of Rust on a Mac. Refused: each fsync of a program fails, for example that of a database
(allow system-fcntl (fcntl-command F_DUPFD_CLOEXEC F_GETFL F_SETFL F_FULLFSYNC))
"#;

/// The settings of a socket, for a profile that opens a port or a socket file. The names are all that a profile can say: on which level of the network a
/// number is meant, it does not ask. Example: number 1 is `SO_DEBUG` and `TCP_NODELAY`.
pub static SOCKETS: &str = r#"(allow socket-option-get socket-option-set
  (socket-option-name SO_BROADCAST SO_DEBUG SO_ERROR SO_KEEPALIVE SO_LINGER SO_NOSIGPIPE SO_NREAD SO_RCVBUF SO_RCVTIMEO SO_REUSEADDR SO_REUSEPORT
    SO_SNDBUF SO_SNDTIMEO SO_TYPE))
"#;

/// The names under which a program can ask for a place, beside the real one.
///
/// macOS looks at a path twice: first at the text as the program wrote it, before it follows a link (`file-test-existence`), and then at the file where it
/// really lies. So a rule that knows the real name only refuses a program that writes the other one. Example: `/etc` is a link to `/private/etc`, and with
/// a rule for `/private/etc/hosts` alone `open("/etc/hosts")` ended with "Operation not permitted" (macOS 15.5, 30 December 2026).
///
/// `written` is the path as the program gets it, `real` the same one with all links followed. For `/tmp/job` and `/private/tmp/job` the answer is `/tmp/job`.
/// It is the same answer for `/private/tmp/job` twice, because the system itself tells programs such places by their short names, for example
/// `/var/folders/zz/x/T` as the folder for temporary files. A path with `..` in it is left out: which place that is depends on the links before it.
#[must_use]
pub fn other_names(written: &Path, real: &Path) -> Vec<PathBuf> {
    let below = real.strip_prefix("/private").ok().filter(|below| ["etc", "tmp", "var"].iter().any(|link| below.starts_with(link)));
    let short = below.map(|below| Path::new("/").join(below));
    let is_one = |name: &PathBuf| name.is_absolute() && name != real && !name.components().any(|part| part == Component::ParentDir);
    let mut names: Vec<PathBuf> = Some(written.to_path_buf()).into_iter().chain(short).filter(is_one).collect();
    names.dedup();
    names
}

/// The rule for one of [`other_names`], which `param` stands for: a program may ask for it, and the links in it are followed. No file really lies under such
/// a name, so what the program gets there is decided by the rule for the real one.
#[must_use]
pub fn rule_of_another_name(param: &str) -> String {
    format!("(allow file-read-metadata file-test-existence (subpath (param \"{param}\")) (path-ancestors (param \"{param}\")))\n")
}

/// The rules of a profile that open something as a whole, without a path, a name or a number. For the tests of each profile: what stands in this list is
/// decided by a person, one by one. Example: `(allow process-fork)` is in it, and `(allow file-read* (literal "/"))` is not.
#[must_use]
pub fn open_as_a_whole(profile: &str) -> Vec<&str> {
    let rules = profile.split("(allow ").skip(1);
    rules.filter_map(|rule| rule.split_once(')').map(|(names, _)| names)).filter(|names| !names.contains('(')).map(str::trim).collect()
}

/// What is wrong with a profile as a text: a bracket or a quotation mark that has no partner, or an import.
///
/// # Errors
///
/// A sentence that says it.
pub fn checked(profile: &str) -> Result<(), String> {
    let rules: String = profile.lines().filter(|line| !line.trim_start().starts_with(';')).map(|line| format!("{line}\n")).collect();
    let mut open = 0u32;
    for (number, piece) in rules.split('"').enumerate() {
        // every second piece is the text between two marks
        for letter in piece.chars().filter(|_| number % 2 == 0) {
            open = match letter {
                '(' => open + 1,
                ')' => open.checked_sub(1).ok_or("a bracket is closed that was never opened")?,
                _ => open,
            };
        }
    }
    if open > 0 {
        return Err(format!("{open} brackets are not closed"));
    }
    if rules.matches('"').count() % 2 != 0 {
        return Err("a quotation mark has no partner".to_string());
    }
    if rules.contains("(import") {
        return Err("an import opens what another file says".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[path = "profile_mac_test.rs"]
mod tests;
