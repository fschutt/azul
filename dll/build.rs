use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Emit `AZUL_LIFT_BUILD_ID` for the web lift cache (see `main()`). A CI/docker
/// build can override it explicitly; otherwise it's the short git hash, plus a
/// `-dirty` marker when the tree has uncommitted changes.
fn emit_lift_build_id() {
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-env-changed=AZUL_LIFT_BUILD_ID");
    if let Ok(v) = env::var("AZUL_LIFT_BUILD_ID") {
        if !v.is_empty() {
            println!("cargo:rustc-env=AZUL_LIFT_BUILD_ID={v}");
            return;
        }
    }
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!s.is_empty()).then_some(s)
    };
    let id = match git(&["rev-parse", "--short=12", "HEAD"]) {
        Some(hash) => {
            let dirty = git(&["status", "--porcelain"]).is_some_and(|s| !s.is_empty());
            if dirty {
                format!("{hash}-dirty")
            } else {
                hash
            }
        }
        None => "unknown".to_string(),
    };
    println!("cargo:rustc-env=AZUL_LIFT_BUILD_ID={id}");
}

fn main() {
    let target = env::var("TARGET").unwrap_or_default();

    // `az_db_engine`: bundled SQLite (`turso`), enabled for `db-sqlite` except 32-bit Linux
    // (`turso_sync_engine 0.7.2` passes `pos as i64` to `lseek`/`fallocate` where `off_t` is i32
    // on i686/armv7 glibc; keep in sync with Cargo.toml until `fschutt/turso` uses `libc::off_t`).
    // `az_gpu_video`: Vulkan Video decoder (`gpu-video`). Shares one target cfg with Cargo.toml
    // so `mod decode_vulkan` is never compiled without the dependency.
    println!("cargo:rustc-check-cfg=cfg(az_gpu_video)");
    {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
        // Keep in step with dll/Cargo.toml's `[target.'cfg(...)'.dependencies]`
        // for `gpu-video`: x86_64 desktop, and on Linux only glibc (no musl C++
        // toolchain in the cross-compile checks).
        let dep_present =
            arch == "x86_64" && ((os == "linux" && target_env == "gnu") || os == "windows");
        if env::var("CARGO_FEATURE_VIDEO_NATIVE").is_ok() && dep_present {
            println!("cargo:rustc-cfg=az_gpu_video");
        }
    }

    // `az_iroh_engine`: iroh transport; matches Cargo.toml's `[target.'cfg(...)'.dependencies]` cfg.
    println!("cargo:rustc-check-cfg=cfg(az_iroh_engine)");
    {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let family = env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
        let dep_present = matches!(arch.as_str(), "x86_64" | "x86" | "aarch64" | "arm")
            && !family.split(',').any(|f| f == "wasm");
        if env::var("CARGO_FEATURE_IROH").is_ok() && dep_present {
            println!("cargo:rustc-cfg=az_iroh_engine");
        }
    }

    // Local peer discovery for iroh (see extra/iroh/discovery.rs):
    // - `az_iroh_mdns`: multicast sockets (`iroh-mdns-address-lookup`) on all targets except iOS
    //   (iOS requires a restricted multicast entitlement unavailable to personal teams, TN3179).
    // - `az_iroh_bonjour`: system Bonjour (`dns_sd`) on iOS and macOS (compiled on macOS for mDNS tests).
    println!("cargo:rustc-check-cfg=cfg(az_iroh_mdns)");
    println!("cargo:rustc-check-cfg=cfg(az_iroh_bonjour)");
    {
        let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        let engine = {
            let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
            let family = env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
            matches!(arch.as_str(), "x86_64" | "x86" | "aarch64" | "arm")
                && !family.split(',').any(|f| f == "wasm")
                && env::var("CARGO_FEATURE_IROH").is_ok()
        };
        if engine && os != "ios" {
            println!("cargo:rustc-cfg=az_iroh_mdns");
        }
        if engine && (os == "ios" || os == "macos") {
            println!("cargo:rustc-cfg=az_iroh_bonjour");
        }
    }

    // `az_desktop`: desktop module (shells, GPU renderer, clipboard, dialogs, devices) for `cabi_internal` + `desktop` off wasm.
    // `az_engine_stubs`: layout-identical `#[repr(C)]` stubs in `crate::unified` for non-wasm internal builds without `desktop`.
    println!("cargo:rustc-check-cfg=cfg(az_desktop)");
    println!("cargo:rustc-check-cfg=cfg(az_engine_stubs)");
    {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let internal = env::var("CARGO_FEATURE_CABI_INTERNAL").is_ok();
        let desktop = env::var("CARGO_FEATURE_DESKTOP").is_ok();
        if internal && arch != "wasm32" {
            if desktop {
                println!("cargo:rustc-cfg=az_desktop");
            } else {
                println!("cargo:rustc-cfg=az_engine_stubs");
            }
        }
    }

    println!("cargo:rustc-check-cfg=cfg(az_db_engine)");
    {
        let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        let width = env::var("CARGO_CFG_TARGET_POINTER_WIDTH").unwrap_or_default();
        let engine_target = !(os == "linux" && width == "32");
        if env::var("CARGO_FEATURE_DB_SQLITE").is_ok() && engine_target {
            println!("cargo:rustc-cfg=az_db_engine");
        }
    }

    // `az_x11`: X11 windowing backend (`shell2/linux` minus Wayland, `run.rs` loop, and X11
    // eyedropper/monitor/screenshot). Enabled on Linux and on macOS with `x11-macos` (`AZ_BACKEND=x11`
    // against XQuartz). Wayland, D-Bus desktop settings, and AT-SPI stay gated on `target_os = "linux"`.
    println!("cargo:rustc-check-cfg=cfg(az_x11)");
    {
        let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        let x11_on_macos = os == "macos" && env::var("CARGO_FEATURE_X11_MACOS").is_ok();
        if os == "linux" || x11_on_macos {
            println!("cargo:rustc-cfg=az_x11");
        }
    }

    // Build ID for the web lift cache (arch-neutral ref+fn key on clean checkouts;
    // `-dirty` suffix on modified trees to force byte-keying).
    emit_lift_build_id();

    // Fail fast on mutually exclusive allocator features (platform features dlopen
    // at runtime so cross-compilation continues to work).
    if env::var("CARGO_FEATURE_ALLOCATOR_MIMALLOC").is_ok()
        && env::var("CARGO_FEATURE_ALLOCATOR_JEMALLOC").is_ok()
    {
        panic!(
            "azul-dll: features `allocator_mimalloc` and `allocator_jemalloc` are mutually \
             exclusive — enable at most one global allocator (and do not use `--all-features`, \
             which turns on both)."
        );
    }

    check_generated_files();
    compress_debugger_assets();
    bundle_e2e_web_runner();

    if env::var("CARGO_FEATURE_CABI_EXTERNAL").is_ok() {
        // Relative AZ_LINK_PATH entries resolve against the workspace root; the
        // workspace's own target dirs are the local candidates (a `cargo build
        // --release -p azul-dll --features build-dll` puts libazul there).
        let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
        let workspace_root = Path::new(&manifest_dir).parent().unwrap().to_path_buf();
        // Built libs are copied to `target/azul-lib` (under `CARGO_TARGET_DIR` in shared worktrees).
        let mut candidates = vec![workspace_root.join("target/azul-lib")];
        if let Ok(shared) = env::var("CARGO_TARGET_DIR") {
            candidates.push(workspace_root.join(shared).join("azul-lib"));
        }
        candidates.push(workspace_root.join("target/release"));
        candidates.push(workspace_root.join("target/debug"));
        configure_dynamic_linking(&target, &workspace_root, &candidates);
    }

    // Restrict cdylib exports to the azul C API (`Az*`, `az_*`, `PyInit_*`, and on Linux Python
    // builds `Py*`/`_Py*`), hiding ~120 stray dependency `#[no_mangle]` symbols (turso/SQLite
    // extensions, `icon_to_char`) from flat dynamic namespaces. Applies to all shipped cdylibs
    // (`dist` and its implied features); staticlib keeps all symbols for static `db-sqlite` users.
    if env::var("CARGO_FEATURE_DIST").is_ok()
        || env::var("CARGO_FEATURE_BUILD_DLL").is_ok()
        || env::var("CARGO_FEATURE_PYTHON_EXTENSION").is_ok()
        || env::var("CARGO_FEATURE_PHP_EXTENSION").is_ok()
    {
        restrict_cdylib_exports(&target);
    }

    #[cfg(feature = "web-transpiler-static")]
    if env::var("CARGO_FEATURE_WEB_TRANSPILER_STATIC").is_ok() {
        build_in_process_remill(&target);
    }

    #[cfg(target_os = "macos")]
    if env::var("CARGO_FEATURE_PYO3").is_ok() {
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }

    // Use `@rpath/libazul.dylib` for `LC_ID_DYLIB` so downstream executables linked with
    // `-Wl,-rpath,@executable_path` do not record rustc's absolute build-machine path.
    if target.contains("apple-darwin") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libazul.dylib");
    }

    // Python: pyo3 leaves `Py*` undefined for import-time resolution by the interpreter;
    // `azul.so` ships separately from `libazul.so` with no baked-in `Py*` stubs (see `dll/src/lib.rs`).

    if target.contains("ios") {
        configure_ios();
    }
    if target.contains("android") {
        configure_android();
    }

    // The vendor's static speech engine (a build of one's own: no shipped build has the feature).
    if env::var("CARGO_FEATURE_SPEECH_ENGINE_STATIC").is_ok() {
        link_speech_engine_static(&target);
    }
}

/// Links the static Cactus speech engine (`libcactus.a`) and its C++ runtime (`speech-engine-static`).
///
/// - Resolves `libcactus.a` from `AZUL_CACTUS_LIB_DIR` or `target/speech-engine/static` (populated by
///   `scripts/fetch_whistle.sh --static`; never fetched at build time).
/// - Links libc++ (`std::__1`): system `libc++` on Apple, LLVM 21+ `libc++`/`libc++abi` on Linux (for
///   `std::__hash_memory`; override via `AZUL_CACTUS_CXX_DIR` and `AZUL_CACTUS_CXX_STATIC=1`), and NDK
///   `c++_static` on Android.
/// - Windows archives target MinGW (`__gxx_personality_seh0`), so `windows-gnu` is supported while MSVC,
///   Intel macOS, musl, and Android x86_64 fall back to runtime loading.
fn link_speech_engine_static(target: &str) {
    println!("cargo:rerun-if-env-changed=AZUL_CACTUS_LIB_DIR");
    println!("cargo:rerun-if-env-changed=AZUL_CACTUS_CXX_DIR");
    println!("cargo:rerun-if-env-changed=AZUL_CACTUS_CXX_STATIC");

    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let workspace_root = Path::new(&manifest_dir).parent().expect("the crate sits in the workspace");
    let dir = env::var("AZUL_CACTUS_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| workspace_root.join("target/speech-engine/static"));
    let archive = dir.join("libcactus.a");
    assert!(
        archive.is_file(),
        "speech-engine-static needs {}: run `scripts/fetch_whistle.sh --static` (or name the folder of \
         the archive with AZUL_CACTUS_LIB_DIR)",
        archive.display()
    );
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=cactus");

    if let Ok(cxx_dir) = env::var("AZUL_CACTUS_CXX_DIR") {
        println!("cargo:rustc-link-search=native={cxx_dir}");
    }
    let kind = if env::var("AZUL_CACTUS_CXX_STATIC").is_ok_and(|v| v == "1") { "static=" } else { "" };
    if target.contains("apple") {
        println!("cargo:rustc-link-lib=c++");
    } else if target.contains("android") {
        println!("cargo:rustc-link-lib=static=c++_static");
        println!("cargo:rustc-link-lib=static=c++abi");
    } else if target.contains("linux") && !target.contains("musl") {
        println!("cargo:rustc-link-lib={kind}c++");
        println!("cargo:rustc-link-lib={kind}c++abi");
    } else if target.contains("windows-gnu") {
        println!("cargo:rustc-link-lib={kind}c++");
        println!("cargo:rustc-link-lib={kind}unwind");
    } else {
        panic!(
            "speech-engine-static: the vendor's release has no static engine for {target} (macOS on Intel, \
             musl, Android on x86_64 and Windows MSVC have none): leave the feature off and open the \
             engine's shared library at run time"
        );
    }
}

// Export restriction: keep only the azul C API in the cdylib

/// Emit linker export restrictions so the cdylib exports only `Az*`, `az_*`, and `PyInit_*`.
/// Windows is skipped (DLL resolution is not a flat namespace, avoiding a ~13,900-symbol `.def`).
fn restrict_cdylib_exports(target: &str) {
    let out = env::var("OUT_DIR").expect("OUT_DIR");
    let is_python = env::var("CARGO_FEATURE_PYTHON_EXTENSION").is_ok()
        || env::var("CARGO_FEATURE_PYO3").is_ok();

    if target.contains("apple") || target.contains("darwin") || target.contains("ios") {
        // Mach-O: `-exported_symbols_list` keeps only matching globs (`_` prefix on C symbols).
        // Specific objc2 statics (`*_CLASS_Azul*`, etc.) are listed instead of `*Azul*` so mangled
        // Rust methods stay hidden. Reduces exports from ~285k to ~14k, though ld-prime still
        // exports dependency `#[no_mangle]` strays (turso/limbo, `icon_to_char`) because
        // `-unexported_symbols_list` cannot be combined with `-exported_symbols_list`; these are
        // scoped by Mach-O two-level namespaces and allowlisted in CI.
        let patterns = "_Az*\n_az_*\n_PyInit_*\n*_CLASS_Azul*\n*_IVAR_OFFSET_Azul*\n*\
                        _DROP_FLAG_OFFSET_Azul*\n*_REGISTER_CLASS_Azul*\n";
        let path = format!("{}/azul_exported_symbols.txt", out);
        fs::write(&path, patterns).expect("write exported symbols list");
        println!("cargo:rustc-cdylib-link-arg=-Wl,-exported_symbols_list,{path}");
    } else if target.contains("linux") || target.contains("android") {
        // ELF: rely on rustc's default cdylib anonymous version script, which exports reachable
        // `#[no_mangle]`/`#[export_name]` symbols and hides mangled Rust symbols. Do not add:
        // - a second `--version-script` (GNU ld rejects combining with rustc's anonymous version tag);
        // - `--exclude-libs,ALL` (hides C-ABI exports from rlibs like `AzApp_setHostHandleReleaser`).
        // Dependency `#[no_mangle]` strays (turso/limbo, `icon_to_char`) remain and are allowlisted in CI.
        let _ = is_python;
    }
    // Windows / other: no restriction (see doc comment).
}

// Python: pyo3 leaves `Py*` undefined for import-time resolution; baking fallback stubs into the
// cdylib causes LLVM `dso_local` self-mis-binding and SIGSEGV on pyclass teardown (see `dll/src/lib.rs`).

// Android setup

fn configure_android() {
    // Link the system libraries every Android cdylib needs.
    println!("cargo:rustc-link-lib=android");
    println!("cargo:rustc-link-lib=log");
    // Link NDK camera/media stubs (API 24+) so static-linked builds resolve ACameraManager_*/AImageReader_*.
    // AAudio (API 26+) is dlopened at runtime by extra::audio::aaudio so apps still load on API 24-25.
    println!("cargo:rustc-link-lib=camera2ndk"); // extra::camera::android (API 24)
    println!("cargo:rustc-link-lib=mediandk"); // AImageReader (API 24)

    // Align PT_LOAD segments to 16 KB for Android 15+ (API 35) Play Store compliance.
    // NDK r27 and older default to 4 KB (0x1000); dependents get the same flags via .cargo/config.toml.
    println!("cargo:rustc-cdylib-link-arg=-Wl,-z,max-page-size=16384");
    println!("cargo:rustc-cdylib-link-arg=-Wl,-z,common-page-size=16384");

    // The relocation table in lld's packed form (APS2). An entry takes 24 bytes; packed, the table
    // takes about a sixth. The dynamic linker of Android 6 (API 23) and later unpacks it, and the
    // minimum here is API 24.
    println!("cargo:rustc-cdylib-link-arg=-Wl,--pack-dyn-relocs=android");

    if env::var("ANDROID_NDK_HOME").is_err() && env::var("ANDROID_HOME").is_err() {
        println!(
            "cargo:warning=ANDROID_NDK_HOME / ANDROID_HOME not set. Install with: brew install \
             --cask android-commandlinetools && sdkmanager 'ndk;27.0.12077973'"
        );
    }
}

// In-process remill + LLVM + LLD

/// Compile `dll/src/web/cpp/azul_remill.cpp` and emit link args for remill + LLVM + LLD
/// static libs (enabled only under `web-transpiler-static`, which gates the `cc` crate).
#[cfg(feature = "web-transpiler-static")]
fn build_in_process_remill(target: &str) {
    let is_apple = target.contains("apple") || target.contains("darwin");
    let is_linux = target.contains("linux") && !target.contains("apple");
    if !is_apple && !is_linux {
        // Windows requires MSVC-built remill + LLVM (no ready cxx-common bundle).
        println!(
            "cargo:warning=web-transpiler-static is macOS + Linux only; skipping for {}",
            target
        );
        return;
    }

    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let workspace_root = Path::new(&manifest_dir).parent().unwrap();

    let remill_install = workspace_root.join("third_party/remill-install/install");
    let remill_build = workspace_root.join("third_party/remill-install/build/remill");
    // vcpkg cxx-common bundle path differs per host OS / arch. The
    // bundle on disk is the one matching the build host — scripts/
    // build_remill.sh picks it up at bootstrap time.
    let vcpkg_base = if is_apple {
        workspace_root.join(
            "third_party/cxx-common/vcpkg_macos-13_llvm-17-liftingbits-llvm_xcode-15.0_arm64/\
             installed/arm64-osx-rel",
        )
    } else {
        // Linux x86_64: vcpkg_ubuntu-22.04_llvm-17-liftingbits-llvm_x64-linux.
        // Linux aarch64: vcpkg_ubuntu-22.04_llvm-17-liftingbits-llvm_arm64-linux.
        // (Bundles are produced by trail-of-bits CI per their cxx-common repo.)
        let arch = if target.starts_with("aarch64") {
            "arm64-linux"
        } else {
            "x64-linux"
        };
        let bundle = format!(
            "third_party/cxx-common/vcpkg_ubuntu-22.04_llvm-17-liftingbits-llvm_{arch}/installed/\
             {arch}-rel"
        );
        workspace_root.join(bundle)
    };

    for p in [&remill_install, &remill_build, &vcpkg_base] {
        if !p.exists() {
            panic!(
                "web-transpiler-static requires {} — run `bash scripts/build_remill.sh` from the \
                 workspace root to bootstrap",
                p.display()
            );
        }
    }

    let semantics_dir = remill_install.join("share/remill/17/semantics");
    let build_sem_dir = remill_build.join("lib/Arch");
    let remill_inc = remill_install.join("include");
    let vcpkg_inc = vcpkg_base.join("include");
    let vcpkg_lib = vcpkg_base.join("lib");

    println!("cargo:rerun-if-changed=src/web/cpp/azul_remill.cpp");
    println!("cargo:rerun-if-changed=src/web/cpp/azul_remill.h");

    let mut cc_build = cc::Build::new();
    cc_build
        .cpp(true)
        .file("src/web/cpp/azul_remill.cpp")
        .include("src/web/cpp")
        .include(&remill_inc)
        .include(&vcpkg_inc)
        .flag("-std=c++17")
        .flag("-fPIC");
    if is_apple {
        // macOS SDK path — needed for libc++ headers (cassert, etc.).
        // cc-rs sets --target= but doesn't auto-include the libc++
        // headers from the CommandLineTools SDK.
        let sdk_path = "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk";
        let libcxx_dir = format!("{}/usr/include/c++/v1", sdk_path);
        cc_build
            .flag(&format!("-isysroot{}", sdk_path))
            .flag(&format!("-isystem{}", libcxx_dir));
    } else {
        // Linux: cc-rs auto-detects libstdc++ headers from the
        // installed gcc/clang; no explicit -isystem needed in the
        // common case. The vcpkg LLVM bundle uses libstdc++ on Linux.
        cc_build.flag("-fno-rtti");
    }
    cc_build
        .define("GFLAGS_IS_A_DLL", "0")
        .define("NDEBUG", None)
        .define(
            "REMILL_INSTALL_SEMANTICS_DIR",
            format!("\"{}\"", semantics_dir.display()).as_str(),
        )
        .define(
            "REMILL_BUILD_SEMANTICS_DIR_AARCH64",
            format!("\"{}/AArch64/Runtime\"", build_sem_dir.display()).as_str(),
        )
        .define(
            "REMILL_BUILD_SEMANTICS_DIR_AARCH32",
            format!("\"{}/AArch32/Runtime\"", build_sem_dir.display()).as_str(),
        )
        .define(
            "REMILL_BUILD_SEMANTICS_DIR_X86",
            format!("\"{}/X86/Runtime\"", build_sem_dir.display()).as_str(),
        )
        .define(
            "REMILL_BUILD_SEMANTICS_DIR_SPARC32",
            format!("\"{}/SPARC32/Runtime\"", build_sem_dir.display()).as_str(),
        )
        .define(
            "REMILL_BUILD_SEMANTICS_DIR_SPARC64",
            format!("\"{}/SPARC64/Runtime\"", build_sem_dir.display()).as_str(),
        )
        .define(
            "REMILL_BUILD_SEMANTICS_DIR_PPC64_32ADDR",
            format!("\"{}/PPC/Runtime\"", build_sem_dir.display()).as_str(),
        );
    cc_build.compile("azul_remill_wrapper");

    // Force-load the wrapper archive so C-ABI entry points (`az_remill_*`) survive
    // dead-stripping until `native_remill.rs` extern decls have reachable call sites.
    // macOS ld64: `-Wl,-force_load,<archive>`; GNU ld/lld: `-Wl,--whole-archive <archive> -Wl,--no-whole-archive`.
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR");
    let wrapper_path = format!("{}/libazul_remill_wrapper.a", out_dir);
    if is_apple {
        println!("cargo:rustc-link-arg=-Wl,-force_load,{}", wrapper_path);
    } else {
        println!("cargo:rustc-link-arg=-Wl,--whole-archive");
        println!("cargo:rustc-link-arg={}", wrapper_path);
        println!("cargo:rustc-link-arg=-Wl,--no-whole-archive");
    }

    // Emit static libs required by remill + LLVM + LLD (derived from remill-lift-17 LINK_LIBRARIES
    // plus all compiled LLVM target backends for LLD's InitializeAllTargets, LLVMOption, LLVMLTO, and lld).
    let lib_paths = build_remill_link_libs(&remill_build, &vcpkg_lib);
    for lib in &lib_paths {
        // Force-load is unnecessary because the wrapper directly references these symbols.
        println!("cargo:rustc-link-arg={}", lib.display());
    }

    if is_apple {
        // macOS deployment target — match the cxx-common build.
        println!("cargo:rustc-link-arg=-mmacosx-version-min=12.0");
    } else {
        // Link libstdc++ explicitly on Linux (cc::Build's `.cpp(true)` only adds `-lc++` on macOS).
        println!("cargo:rustc-link-lib=stdc++");
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-link-lib=m");
    }
}

/// Enumerate every static library azul_remill needs to link against.
/// Returns absolute paths so cargo doesn't have to search.
#[cfg(feature = "web-transpiler-static")]
fn build_remill_link_libs(remill_build: &Path, vcpkg_lib: &Path) -> Vec<PathBuf> {
    let mut libs = Vec::new();

    // remill's own static libs (order matters — derived from
    // build.ninja's LINK_LIBRARIES for remill-lift-17).
    for rel in &[
        "lib/BC/libremill_bc.a",
        "lib/OS/libremill_os.a",
        "lib/Arch/libremill_arch.a",
        "lib/Arch/AArch64/libremill_arch_aarch64.a",
        "lib/Arch/Sleigh/libremill_arch_sleigh.a",
        "lib/Arch/SPARC32/libremill_arch_sparc32.a",
        "lib/Arch/SPARC64/libremill_arch_sparc64.a",
        "lib/Arch/X86/libremill_arch_x86.a",
        "lib/Version/libremill_version.a",
        "_deps/sleigh-build/libsla.a",
        "_deps/sleigh-build/libdecomp.a",
        "_deps/sleigh-build/support/libslaSupport.a",
    ] {
        let p = remill_build.join(rel);
        if p.exists() {
            libs.push(p);
        }
    }

    // LLVM target backends (CodeGen, AsmParser, AsmPrinter, Desc,
    // Disassembler, Info, Utils, TargetMCA — not all variants exist
    // per target).
    let llvm_targets = [
        "AArch64",
        "ARM",
        "NVPTX",
        "PowerPC",
        "Sparc",
        "WebAssembly",
        "X86",
    ];
    let llvm_kinds = [
        "CodeGen",
        "AsmParser",
        "AsmPrinter",
        "Desc",
        "Disassembler",
        "Info",
        "Utils",
        "TargetMCA",
    ];
    for t in &llvm_targets {
        for k in &llvm_kinds {
            let p = vcpkg_lib.join(format!("libLLVM{}{}.a", t, k));
            if p.exists() {
                libs.push(p);
            }
        }
    }

    // LLVM core libs (mid-level + analysis + IR + support).
    for name in &[
        "libLLVMPasses.a",
        "libLLVMCoroutines.a",
        "libLLVMIRPrinter.a",
        "libLLVMipo.a",
        "libLLVMVectorize.a",
        "libLLVMFrontendOpenMP.a",
        "libLLVMLinker.a",
        "libLLVMInterpreter.a",
        "libLLVMMCJIT.a",
        "libLLVMExecutionEngine.a",
        "libLLVMOrcTargetProcess.a",
        "libLLVMOrcShared.a",
        "libLLVMRuntimeDyld.a",
        "libLLVMInstrumentation.a",
        "libLLVMCFGuard.a",
        "libLLVMGlobalISel.a",
        "libLLVMMCDisassembler.a",
        "libLLVMAsmPrinter.a",
        "libLLVMSelectionDAG.a",
        "libLLVMCodeGen.a",
        // CodeGenTypes carries LLT (low-level type) which CodeGen
        // references heavily. Often missing if downstream projects
        // enumerate libs by hand — CMake adds it transitively.
        "libLLVMCodeGenTypes.a",
        "libLLVMBitWriter.a",
        "libLLVMObjCARCOpts.a",
        "libLLVMScalarOpts.a",
        "libLLVMAggressiveInstCombine.a",
        "libLLVMInstCombine.a",
        "libLLVMTarget.a",
        "libLLVMTransformUtils.a",
        "libLLVMAnalysis.a",
        "libLLVMProfileData.a",
        "libLLVMSymbolize.a",
        "libLLVMDebugInfoDWARF.a",
        "libLLVMDebugInfoPDB.a",
        "libLLVMObject.a",
        // ObjCopy + ObjectYAML used by lld's IR loading path
        "libLLVMObjCopy.a",
        "libLLVMIRReader.a",
        "libLLVMAsmParser.a",
        "libLLVMBitReader.a",
        "libLLVMCore.a",
        "libLLVMRemarks.a",
        "libLLVMBitstreamReader.a",
        "libLLVMTextAPI.a",
        "libLLVMDebugInfoMSF.a",
        "libLLVMDebugInfoBTF.a",
        "libLLVMMCParser.a",
        "libLLVMMC.a",
        "libLLVMBinaryFormat.a",
        "libLLVMTargetParser.a",
        "libLLVMDebugInfoCodeView.a",
        "libLLVMSupport.a",
        "libLLVMDemangle.a",
        "libLLVMOption.a",
        "libLLVMLTO.a",
    ] {
        let p = vcpkg_lib.join(name);
        if p.exists() {
            libs.push(p);
        }
    }

    // LLD static libs.
    for name in &["liblldWasm.a", "liblldCommon.a"] {
        let p = vcpkg_lib.join(name);
        if p.exists() {
            libs.push(p);
        }
    }

    // Compression + math deps remill + LLVM rely on.
    for name in &[
        "libz3.a",
        "libz.a",
        "libzstd.a",
        "libxed.a",
        "libglog.a",
        "libgflags.a",
    ] {
        let p = vcpkg_lib.join(name);
        if p.exists() {
            libs.push(p);
        }
    }

    libs
}

// Generated file checks

fn check_generated_files() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    // `AZ_CODEGEN_DIR` overrides the generated sources path for read-only checkouts (e.g. git deps).
    println!("cargo:rerun-if-env-changed=AZ_CODEGEN_DIR");
    let codegen_dir = match env::var("AZ_CODEGEN_DIR") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => Path::new(&manifest_dir).join("../target/codegen"),
    };
    // Exposed as an absolute path because `include!` resolves relative paths against the including file.
    let resolved = std::fs::canonicalize(&codegen_dir).unwrap_or_else(|_| codegen_dir.clone());
    println!("cargo:rustc-env=AZ_CODEGEN_DIR_RESOLVED={}", resolved.display());

    let checks: &[(&str, &str)] = &[
        ("CARGO_FEATURE_CABI_INTERNAL", "dll_api_internal.rs"),
        ("CARGO_FEATURE_CABI_EXTERNAL", "dll_api_external.rs"),
        ("CARGO_FEATURE_PYTHON_EXTENSION", "python_api.rs"),
    ];

    for &(feature_env, filename) in checks {
        if env::var(feature_env).is_ok() {
            let path = codegen_dir.join(filename);
            if !path.exists() {
                panic!(
                    "\nMissing generated file: {}\nIn a checkout of the azul repo, run:\n\x20 \
                     cargo run --release -p azul-doc codegen all\nDepending on azul-dll as a bare \
                     `--git` dependency cannot work\n(these sources are generated, not committed) \
                     — clone the repo,\nrun the codegen line above, then depend on it by \
                     `--path`,\nor set AZ_CODEGEN_DIR to a directory holding the generated \
                     files.\n",
                    filename,
                );
            }
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    // reexports.rs is needed when rust_api feature is enabled
    if env::var("CARGO_FEATURE_RUST_API").is_ok() {
        let path = codegen_dir.join("reexports.rs");
        if !path.exists() {
            panic!(
                "\nMissing generated file: reexports.rs\nRun: cargo run --release -p azul-doc \
                 codegen all\n(or set AZ_CODEGEN_DIR — see the note above about git \
                 dependencies)\n",
            );
        }
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let reads_bindings = checks.iter().map(|(feature, _)| *feature).chain(["CARGO_FEATURE_RUST_API"]).any(|feature| env::var(feature).is_ok());
    if reads_bindings {
        check_the_api_of_the_bindings(&manifest_dir, &codegen_dir);
    }
}

/// Stops the build when the bindings were made from another api.json. A package from crates.io has no api.json beside it and is built without this check.
fn check_the_api_of_the_bindings(manifest_dir: &str, codegen_dir: &Path) {
    use sha2::{Digest, Sha256};
    let api = Path::new(manifest_dir).join("../api.json");
    let text = match fs::read(&api) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => panic!("{}: {e}", api.display()),
    };
    println!("cargo:rerun-if-changed={}", api.display());
    let list = codegen_dir.join("inputs.json");
    println!("cargo:rerun-if-changed={}", list.display());
    let digest: String = Sha256::digest(&text).iter().map(|byte| format!("{byte:02x}")).collect();
    let named = env::var("AZ_CODEGEN_DIR").ok().filter(|dir| !dir.is_empty());
    if let Some(sentence) = stops_the_build(&made_from(fs::read_to_string(&list).map_err(|e| e.to_string()), &digest), codegen_dir, named.as_deref()) {
        panic!("{sentence}");
    }
}

include!("build_codegen.rs");

// Dynamic linking (shared with the pre-rendered `azul` crate; see build_link.rs).
include!("build_link.rs");

// iOS setup

fn configure_ios() {
    if env::var("AZ_IOS_SETUP").unwrap_or_default() == "disable" {
        return;
    }

    // xcode-select is required to link an iOS binary, not for `cargo check`; warn instead of
    // panicking so cross-target checks work from non-macOS hosts.
    warn_if_tool_missing("xcode-select", &["-p"], "Run 'xcode-select --install'");
    // ios-deploy is only needed for *device* deploy. Simulator deploy uses
    // `xcrun simctl install/launch` which is part of the Xcode CLT. Warn,
    // do not panic — many devs only target the simulator.
    warn_if_tool_missing(
        "ios-deploy",
        &["--version"],
        "Run 'brew install ios-deploy' to deploy to a physical iPhone. Simulator deploys via \
         'xcrun simctl' do not need it.",
    );
}

fn warn_if_tool_missing(name: &str, args: &[&str], install_hint: &str) {
    match Command::new(name).args(args).status() {
        Ok(s) if s.success() => {}
        _ => println!("cargo:warning='{}' not found — {}", name, install_hint),
    }
}

// Debugger asset compression

/// Brotli-compress debugger UI assets (CSS, JS, HTML) at build time.
/// The compressed files are written to OUT_DIR and included via include_bytes!
/// in debug_server.rs, then served with Content-Encoding: br.
fn compress_debugger_assets() {
    let out_dir = env::var("OUT_DIR").unwrap_or_default();
    if out_dir.is_empty() {
        return;
    }

    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let debugger_dir = Path::new(&manifest_dir).join("src/desktop/shell2/common/debugger");

    let assets = &[
        // AzBuilder's project tree + editor (B4).
        ("debugger-project.js", "debugger-project.js.br"),
        ("debugger.css", "debugger.css.br"),
        ("debugger.js", "debugger.js.br"),
        ("debugger-dnd.js", "debugger-dnd.js.br"),
        ("debugger-export.js", "debugger-export.js.br"),
        ("debugger.html", "debugger.html.br"),
    ];

    for &(src_name, br_name) in assets {
        let src_path = debugger_dir.join(src_name);
        if !src_path.exists() {
            continue;
        }

        println!("cargo:rerun-if-changed={}", src_path.display());
        brotli_compress_file(&src_path, &Path::new(&out_dir).join(br_name));
    }
}

/// Bundle the web e2e harness (`scripts/e2e-web/*.mjs`) as a brotli-compressed TLV stream
/// (`[u32 path_len][path][u32 content_len][content]`) for `AZ_BACKEND=<url> AZ_E2E=<dir|file>`
/// execution (see `src/e2e_web_runner.rs`).
fn bundle_e2e_web_runner() {
    if env::var("CARGO_FEATURE_WEB_E2E_RUNNER").is_err() {
        return;
    }
    let out_dir = env::var("OUT_DIR").unwrap_or_default();
    if out_dir.is_empty() {
        return;
    }
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let src_root = Path::new(&manifest_dir).join("../scripts/e2e-web");

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut collect = |rel_dir: &str| {
        let dir = src_root.join(rel_dir);
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        let mut names: Vec<_> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "mjs"))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort(); // deterministic bundle → stable content hash
        for name in names {
            let p = dir.join(&name);
            println!("cargo:rerun-if-changed={}", p.display());
            let rel = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            files.push((rel, fs::read(&p).unwrap()));
        }
    };
    collect("");
    collect("lib");
    if files.is_empty() {
        panic!(
            "azul-dll: feature web-e2e-runner is enabled but no .mjs files found in {}",
            src_root.display()
        );
    }
    println!("cargo:rerun-if-changed={}", src_root.display());

    let mut tlv = Vec::new();
    for (path, content) in &files {
        tlv.extend_from_slice(&(path.len() as u32).to_le_bytes());
        tlv.extend_from_slice(path.as_bytes());
        tlv.extend_from_slice(&(content.len() as u32).to_le_bytes());
        tlv.extend_from_slice(content);
    }
    let mut compressed = Vec::new();
    let params = brotli::enc::BrotliEncoderParams {
        quality: 11,
        ..Default::default()
    };
    brotli::BrotliCompress(&mut &tlv[..], &mut compressed, &params).unwrap();
    fs::write(Path::new(&out_dir).join("e2e_web_bundle.br"), &compressed).unwrap();
}

fn brotli_compress_file(src: &Path, dst: &Path) {
    let raw = fs::read(src).unwrap();
    let mut compressed = Vec::new();
    let params = brotli::enc::BrotliEncoderParams {
        quality: 11,
        ..Default::default()
    };
    brotli::BrotliCompress(&mut &raw[..], &mut compressed, &params).unwrap();
    fs::write(dst, &compressed).unwrap();
}
