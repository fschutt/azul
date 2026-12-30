// Shared link helper for the prebuilt libazul (`dll/build.rs` via `include!`,
// and the pre-rendered `azul` crate's `build.rs` via `include_str!` in
// `doc/src/dllgen/deploy.rs`). Only `std` items (`env`, `fs`, `Path`,
// `PathBuf`, `Command`) may be used.
//
// `AZ_LINK_PATH` is the single override:
// - If it names a library file (`libazul.macos.a`, `libazul.x86_64.dylib`,
//   `libazul.so`, `azul.dll`, `azul.lib`), that file is linked directly.
// - If it names directories (comma-separated) or is unset, those directories,
//   `local_dirs`, and system library directories are searched in order; any
//   shared library found takes precedence over a static archive.

// Library file names

/// The canonical shared-library name: what `-lazul` and the dynamic loader
/// look for, and the name a found library is copied to.
fn lib_filename(target: &str) -> &'static str {
    if target.contains("apple") || target.contains("darwin") {
        "libazul.dylib"
    } else if target.contains("windows") {
        "azul.dll"
    } else {
        "libazul.so"
    }
}

/// The canonical static-archive name `-l static=azul` resolves to.
fn static_lib_filename(target: &str) -> &'static str {
    if target.contains("windows") {
        "azul.lib"
    } else {
        "libazul.a"
    }
}

/// Platform suffix in release file names for `target` (`doc/src/dllgen/deploy.rs`):
/// `libazul.x86_64.dylib` / `libazul.macos-x86_64.a` on Intel macOS, and
/// `libazul.linux-<arch>.{so,a}` on non-x86_64 Linux. Returns `None` when the
/// release uses the canonical name or omits the target (iOS, Android).
fn release_suffix(target: &str) -> Option<&'static str> {
    let arch = target.split('-').next().unwrap_or("");
    if target.contains("apple-darwin") {
        return (arch == "x86_64").then_some("x86_64");
    }
    if target.contains("linux") && !target.contains("android") {
        return match arch {
            "i686" | "i586" => Some("linux-i686"),
            "aarch64" => Some("linux-aarch64"),
            a if a.starts_with("armv7") => Some("linux-armv7"),
            "powerpc64" | "powerpc64le" => Some("linux-ppc64"),
            "s390x" => Some("linux-s390x"),
            a if a.starts_with("riscv64") => Some("linux-riscv64"),
            _ => None,
        };
    }
    None
}

/// Shared `libazul` file names for `target`, most specific first.
fn shared_lib_names(target: &str) -> Vec<String> {
    let mut names = Vec::new();
    match release_suffix(target) {
        Some(s) if target.contains("apple") => names.push(format!("libazul.{s}.dylib")),
        Some(s) => names.push(format!("libazul.{s}.so")),
        None => {}
    }
    names.push(lib_filename(target).to_string());
    names
}

/// Static `libazul` file names for `target`, most specific first.
fn static_lib_names(target: &str) -> Vec<String> {
    let mut names = Vec::new();
    if target.contains("apple-darwin") {
        names.push(match release_suffix(target) {
            Some(s) => format!("libazul.macos-{s}.a"),
            None => "libazul.macos.a".to_string(),
        });
    } else if target.contains("linux") && !target.contains("android") {
        names.push(match release_suffix(target) {
            Some(s) => format!("libazul.{s}.a"),
            None => "libazul.linux.a".to_string(),
        });
    }
    names.push(static_lib_filename(target).to_string());
    names
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum LibKind {
    Shared,
    Static,
}

/// Library kind inferred from a file name in `AZ_LINK_PATH`; import libraries
/// (`azul.dll.lib`, `libazul.dll.a`) denote the adjacent DLL.
fn classify_lib_file(path: &Path) -> Option<LibKind> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".dll.lib") || name.ends_with(".dll.a") {
        Some(LibKind::Shared)
    } else if name.ends_with(".a") || name.ends_with(".lib") {
        Some(LibKind::Static)
    } else if name.ends_with(".dylib")
        || name.ends_with(".so")
        || name.contains(".so.")
        || name.ends_with(".dll")
    {
        Some(LibKind::Shared)
    } else {
        None
    }
}

// Linking

/// Configure link search paths for the prebuilt `libazul`.
///
/// When `AZ_LINK_PATH` does not name a file, searches in order:
/// 1. `AZ_LINK_PATH` directories (comma-separated; relative paths resolve against `base_dir`)
/// 2. `local_dirs` (`target/release` and `target/debug` in-repo, or crate dir and parent)
/// 3. System library directories (Homebrew, apt, dnf)
///
/// Copies any found shared library into `OUT_DIR` so binaries locate it without
/// `DYLD_LIBRARY_PATH` / `LD_LIBRARY_PATH`.
fn configure_dynamic_linking(target: &str, base_dir: &Path, local_dirs: &[PathBuf]) {
    println!("cargo:rerun-if-env-changed=AZ_LINK_PATH");

    // When cabi_internal is also active, dynamic linking is unused
    // (internal bindings take precedence over external declarations).
    if env::var("CARGO_FEATURE_CABI_INTERNAL").is_ok() {
        return;
    }

    // To avoid the cdylib output linking against itself ("can't link a dylib
    // with itself"), we copy the prebuilt dylib into OUT_DIR and point the
    // search path there instead of target/release/.
    let out_dir = env::var("OUT_DIR").unwrap_or_default();

    if target.contains("ios") {
        println!("cargo:warning=link-dynamic on iOS: consider link-static for production");
    } else if target.contains("android") {
        println!("cargo:warning=link-dynamic on Android: place libazul.so in jniLibs/");
    }

    // 1. `AZ_LINK_PATH` (comma-separated): link the first library file,
    //    or add directories to search.
    let env_path = env::var("AZ_LINK_PATH").unwrap_or_default();
    let mut dirs: Vec<(PathBuf, bool)> = Vec::new();
    let mut named_file: Option<(PathBuf, LibKind)> = None;
    for entry in env_path.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let p = Path::new(entry);
        let resolved = if p.is_absolute() {
            p.to_path_buf()
        } else {
            base_dir.join(p)
        };
        if resolved.is_file() {
            match classify_lib_file(&resolved) {
                Some(kind) if named_file.is_none() => named_file = Some((resolved, kind)),
                Some(_) => println!(
                    "cargo:warning=AZ_LINK_PATH names more than one library file; ignoring {}",
                    resolved.display()
                ),
                None => println!(
                    "cargo:warning=AZ_LINK_PATH entry {} is not a library file \
                     (.dylib/.so/.dll/.a/.lib); ignoring it",
                    resolved.display()
                ),
            }
        } else {
            dirs.push((resolved, false));
        }
    }

    // Where Cargo places the final binary (target/{debug,release}/)
    let bin_dir = Path::new(&out_dir)
        .ancestors()
        .find(|p| {
            p.file_name()
                .map(|n| n == "debug" || n == "release")
                .unwrap_or(false)
        })
        .map(|p| p.to_path_buf());

    if let Some((file, kind)) = named_file {
        match kind {
            LibKind::Static => link_static(target, &file, &out_dir),
            LibKind::Shared => link_shared(target, &file, false, &out_dir, bin_dir.as_deref()),
        }
        return;
    }

    // 2. The caller's own candidate dirs — local
    for d in local_dirs {
        dirs.push((d.clone(), false));
    }

    // 3. System library paths — system (no rpath, no copy). Package managers
    //    install the canonical names only.
    if target.contains("apple") {
        dirs.push((PathBuf::from("/opt/homebrew/lib"), true));
        dirs.push((PathBuf::from("/usr/local/lib"), true));
    } else if !target.contains("windows") {
        dirs.push((PathBuf::from("/usr/local/lib"), true));
        dirs.push((PathBuf::from("/usr/lib"), true));
    }

    let shared_names = shared_lib_names(target);
    let static_names = static_lib_names(target);
    let find = |dir: &Path, is_system: bool, names: &[String], canonical: &str| {
        if is_system {
            let p = dir.join(canonical);
            return p.is_file().then_some(p);
        }
        names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
    };

    // A shared library anywhere wins …
    for (dir, is_system) in &dirs {
        if let Some(src) = find(dir, *is_system, &shared_names, lib_filename(target)) {
            link_shared(target, &src, *is_system, &out_dir, bin_dir.as_deref());
            return;
        }
    }
    // … a static archive is linked only when there is no shared library.
    for (dir, is_system) in &dirs {
        if let Some(src) = find(dir, *is_system, &static_names, static_lib_filename(target)) {
            link_static(target, &src, &out_dir);
            return;
        }
    }

    // No matching library found.
    let mut tried = shared_names;
    tried.extend(static_names);
    let searched: Vec<_> = dirs.iter().map(|(p, _)| p.display().to_string()).collect();
    println!("cargo:warning=Could not find libazul (tried {})", tried.join(", "));
    println!("cargo:warning=Set AZ_LINK_PATH to the library file or the directory containing it");
    println!("cargo:warning=Searched: {}", searched.join(", "));
}

/// Stage and link a static archive under `OUT_DIR/azul-static` as `-l static=azul`
/// so platform-suffixed archives link cleanly and adjacent `.dylib` files do not
/// shadow `.a` on ld64.
fn link_static(target: &str, src: &Path, out_dir: &str) {
    let link_dir = Path::new(out_dir).join("azul-static");
    let _ = fs::create_dir_all(&link_dir);
    let dst = link_dir.join(static_lib_filename(target));
    let _ = fs::remove_file(&dst);
    // A symlink avoids copying a multi-hundred-MB archive on every build.
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(src, &dst).is_ok();
    #[cfg(not(unix))]
    let linked = false;
    if !linked {
        if let Err(e) = fs::copy(src, &dst) {
            panic!("could not stage {} for linking: {e}", src.display());
        }
    }
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:warning=Linking against {} [static]", src.display());
    println!("cargo:rustc-link-search=native={}", link_dir.display());
    println!("cargo:rustc-link-lib=static=azul");
    emit_static_system_deps(target, src);
}

/// Link a shared library found at `src` (any file name; for MSVC, the DLL or
/// its import library).
fn link_shared(target: &str, src: &Path, is_system: bool, out_dir: &str, bin_dir: Option<&Path>) {
    // An import library stands for the DLL next to it.
    let src = if target.contains("windows")
        && src.extension().is_some_and(|e| e == "lib" || e == "a")
    {
        src.parent().unwrap_or(Path::new(".")).join(lib_filename(target))
    } else {
        src.to_path_buf()
    };
    let dir = src.parent().unwrap_or(Path::new(".")).to_path_buf();

    // MSVC resolves `-l dylib=NAME` as `NAME.lib`. Releases ship the import library
    // as `azul.dll.lib` alongside `azul.dll`, while `azul.lib` is the static archive,
    // so linking `"azul"` would pick the static archive or fail when only the DLL is present.
    // GNU ld searches `libazul.dll.a` and `azul.dll` directly with `"azul"`.
    let dylib_link_name = if target.contains("windows-msvc") {
        "azul.dll"
    } else {
        "azul"
    };

    // Inform the user which library we're linking against
    let dir_str = dir.display().to_string();
    let kind = if is_system {
        "system"
    } else if dir_str.contains("/debug") || dir_str.ends_with("/debug") {
        "local (debug)"
    } else {
        "local"
    };
    println!("cargo:warning=Linking against {} [{}]", src.display(), kind);

    if !is_system {
        // Verify the local dylib is not older than the FFI API definition.
        // If it is, the struct layouts or exported symbols have changed and
        // linking against it will cause undefined symbol errors or memory corruption.
        if let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") {
            let api_json = Path::new(&manifest_dir).join("../doc/api.json");
            if let (Ok(dylib_meta), Ok(api_meta)) = (fs::metadata(&src), fs::metadata(&api_json)) {
                if let (Ok(dylib_time), Ok(api_time)) = (dylib_meta.modified(), api_meta.modified()) {
                    if api_time > dylib_time {
                        panic!(
                            "\n\n================================================================================\n\
                            FATAL: Your pre-compiled dynamic library is out of date!\n\
                            ================================================================================\n\n\
                            The API definition (doc/api.json) was modified more recently than the library:\n  {}\n\n\
                            This causes ABI mismatches, leading to linker errors or memory corruption.\n\
                            Please rebuild the dynamic library before building the client app:\n\n    \
                            cargo build --release -p azul-dll --features build-dll\n\n\
                            ================================================================================\n\n",
                            src.display()
                        );
                    }
                }
            }
        }
    }

    if dir_str.contains("/debug") && !dir_str.contains("/release") {
        println!(
            "cargo:warning=Note: linking against debug build of libazul — \
            consider building with: cargo build --release -p azul-dll --features build-dll"
        );
    }

    if is_system {
        // System library: link directly, no rpath, no copy.
        // At runtime the system linker finds it in the standard paths.
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=dylib={dylib_link_name}");
        return;
    }

    refuse_to_overwrite_the_linked_library(&dir, out_dir, target);

    // Copy local libraries to `OUT_DIR` under the canonical name so platform-suffixed
    // dylibs link as `-lazul` without cdylib self-linking.
    let link_dir = PathBuf::from(out_dir);
    let dst = link_dir.join(lib_filename(target));
    // A static archive staged by an earlier static build must not shadow it.
    let _ = fs::remove_dir_all(link_dir.join("azul-static"));
    // Copy the MSVC import library next to the copied DLL.
    if target.contains("windows-msvc") {
        let import_lib = dir.join("azul.dll.lib");
        if import_lib.exists() {
            warn_when_failed(copy_library(&import_lib, &link_dir.join("azul.dll.lib")));
        }
    }
    if src != dst && src.exists() {
        let copied = copy_library(&src, &dst);
        if copied.is_ok() && target.contains("apple") {
            // Point the install name at this `OUT_DIR` copy so dev/test binaries load it
            // instead of the empty stub cdylib that Cargo writes into `target/<profile>/deps/`.
            warn_when_failed(set_install_name(Path::new("install_name_tool"), &dst));
        }
        warn_when_failed(copied);
    }
    // Rebuild and re-copy when the source dylib changes so the `OUT_DIR` copy never goes stale.
    if src.exists() {
        println!("cargo:rerun-if-changed={}", src.display());
    }
    println!("cargo:rustc-link-search=native={}", link_dir.display());
    println!("cargo:rustc-link-lib=dylib={dylib_link_name}");

    // Copy the dylib to common output directories so the binary
    // finds it at runtime regardless of where cargo places it.
    if let Some(bd) = bin_dir {
        let lib_name = lib_filename(target);
        // target/{release,debug}/
        let dst1 = bd.join(lib_name);
        if src != dst1 && src.exists() {
            warn_when_failed(copy_library(&src, &dst1));
        }
        // target/{release,debug}/examples/ (may not exist on a first build)
        let examples_dir = bd.join("examples");
        if fs::create_dir_all(&examples_dir).is_ok() && src.exists() {
            warn_when_failed(copy_library(&src, &examples_dir.join(lib_name)));
        }
        // target/{release,debug}/deps/
        let deps_dir = bd.join("deps");
        if deps_dir.is_dir() && src.exists() {
            warn_when_failed(copy_library(&src, &deps_dir.join(lib_name)));
        }
    }
}

/// Copies a library. The error names both files and what the system said.
///
/// `AZ_LINK_PATH` can name the library in `target/release/deps`, where one of the copies goes. A file that is copied
/// onto itself is empty afterwards, and `fs::copy` calls that a success. So the same path, also through a symlink, is left
/// as it is. Cargo also makes `target/release/libazul.so` and the one in `deps` two names of one file (a hard link):
/// the old name is removed first, and the library keeps its bytes under the other one.
fn copy_library(from: &Path, to: &Path) -> Result<(), String> {
    if let (Ok(from), Ok(to)) = (fs::canonicalize(from), fs::canonicalize(to)) {
        if from == to {
            return Ok(());
        }
    }
    let removed = match fs::remove_file(to) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    match removed.and_then(|()| fs::copy(from, to)) {
        Ok(_) => Ok(()),
        Err(e) => Err(format!(
            "could not copy {} to {}: {e}. Programs may load an older or an empty libazul",
            from.display(),
            to.display()
        )),
    }
}

/// Writes the path of a library for macOS into the library: a program that links it looks for it there.
/// `tool` is `install_name_tool`, which comes with the developer tools of Apple.
fn set_install_name(tool: &Path, library: &Path) -> Result<(), String> {
    let why = match Command::new(tool).arg("-id").arg(library).arg(library).output() {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => format!("it ended with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()),
        Err(e) => format!("it could not be started: {e}"),
    };
    Err(format!(
        "{} could not set the install name of {}, {why}. Programs may load the empty stub library instead",
        tool.display(),
        library.display()
    ))
}

/// Shows a failed step as a warning of cargo, which is one line. The build goes on, because on Windows
/// a copy also fails while a program that runs holds the old DLL.
fn warn_when_failed(step: Result<(), String>) {
    if let Err(why) = step {
        println!("cargo:warning={}", why.replace(['\r', '\n'], " "));
    }
}

/// Refuses a link-dynamic build whose stub cdylib would overwrite the library it links.
fn refuse_to_overwrite_the_linked_library(found_in: &Path, out_dir: &str, target: &str) {
    // Only azul-dll is a cdylib; the pre-rendered `azul` crate (same file) is an rlib.
    if env::var("CARGO_PKG_NAME").map_or(true, |name| name != "azul-dll") {
        return;
    }
    // OUT_DIR is <target-dir>/<profile>/build/<crate>-<hash>/out.
    let Some(profile_dir) = Path::new(out_dir).ancestors().nth(3) else {
        return;
    };
    let same_dir = match (fs::canonicalize(found_in), fs::canonicalize(profile_dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => found_in == profile_dir,
    };
    if !same_dir {
        return;
    }
    panic!(
        "\n\n================================================================================\n\
         FATAL: Refusing to build azul-dll for 'link-dynamic' into {dir}\n\
         ================================================================================\n\n\
         Cargo is about to overwrite your pre-compiled {lib} with an empty stub!\n\n\
         Because `azul-dll` is configured as a `cdylib`, Cargo will output a new \n\
         {lib} to {dir} whenever you build a crate that depends on it. \n\
         Since the `build-dll` feature is not set, Cargo will write an empty stub, \n\
         permanently destroying your real library.\n\n\
         To bypass this locally, you have two options:\n\n\
         Option 1: Use a different target directory (Recommended)\n\
         Tell Cargo to put the build artifacts in a different folder so it doesn't \n\
         overwrite the DLL. It will automatically find and link the real DLL:\n\n    \
         CARGO_TARGET_DIR=target/demo cargo build ...\n\n\
         Option 2: Switch to Static Linking\n\
         Change `features = [\"link-dynamic\"]` to `features = [\"link-static\"]` in your \n\
         consumer's Cargo.toml. This statically links the engine, avoiding the issue.\n\n\
         (Note: `cargo check` is refused too, as a build script cannot distinguish it \n\
         from a build).\n\n",
        dir = found_in.display(),
        lib = lib_filename(target),
    );
}

/// One system library a prebuilt `libazul.a` needs, as the compiler that built it names it.
#[derive(Clone, Debug, PartialEq)]
enum NativeLib {
    /// `-framework Foundation` (Apple)
    Framework(String),
    /// `-lSystem`, `-lc++`, or an MSVC `kernel32.lib`
    Library(String),
    /// `-L/some/dir`
    SearchPath(String),
}

/// Parses the tail of `rustc --print native-static-libs` output into link directives,
/// returning unrecognized linker arguments separately instead of dropping them.
fn parse_native_static_libs(text: &str) -> (Vec<NativeLib>, Vec<String>) {
    let mut libs = Vec::new();
    let mut ignored = Vec::new();
    let mut words = text.split_whitespace();
    while let Some(w) = words.next() {
        if w == "-framework" {
            match words.next() {
                Some(name) => libs.push(NativeLib::Framework(name.to_string())),
                None => ignored.push(w.to_string()),
            }
        } else if let Some(dir) = w.strip_prefix("-L").filter(|d| !d.is_empty()) {
            libs.push(NativeLib::SearchPath(dir.to_string()));
        } else if let Some(name) = w.strip_prefix("-l").filter(|n| !n.is_empty()) {
            libs.push(NativeLib::Library(name.to_string()));
        } else if let Some(name) = w.strip_suffix(".lib").filter(|n| !n.is_empty()) {
            libs.push(NativeLib::Library(name.to_string()));
        } else {
            ignored.push(w.to_string());
        }
    }
    (libs, ignored)
}

/// Sidecar `<archive>.native-libs` path holding `rustc --print native-static-libs` output
/// written by release builds for targets without a built-in list below (such as iOS and Android).
fn native_libs_file(archive: &Path) -> PathBuf {
    let mut name = archive.file_name().unwrap_or_default().to_os_string();
    name.push(".native-libs");
    archive.with_file_name(name)
}

/// The system DLLs a Windows consumer of a prebuilt `azul.lib` names when no `azul.lib.native-libs` says better (see
/// `emit_static_system_deps`).
static WINDOWS_SYSTEM_LIBS: [&str; 15] = [
    "user32", "gdi32", "shell32", "ole32", "oleaut32", "opengl32", "dwmapi", "advapi32", "shcore",
    "bcrypt", "winmm", "ws2_32", "userenv", "ntdll", "crypt32",
];

/// Emit link flags for system libraries required by a prebuilt static archive.
///
/// Unlike Cargo crate dependencies, a prebuilt `.a` carries no `#[link]` metadata, so executables
/// (unlike cdylibs, which resolve symbols at load time) fail to link without these dependencies.
fn emit_static_system_deps(target: &str, archive: &Path) {
    // The archive's own list, when its builder wrote one (see `native_libs_file`): exact, and the
    // only list that exists for a target the built-in ones below do not cover.
    let listed = native_libs_file(archive);
    if let Ok(text) = fs::read_to_string(&listed) {
        println!("cargo:rerun-if-changed={}", listed.display());
        let (libs, ignored) = parse_native_static_libs(&text);
        for lib in libs {
            match lib {
                NativeLib::Framework(f) => println!("cargo:rustc-link-lib=framework={f}"),
                NativeLib::Library(l) => println!("cargo:rustc-link-lib=dylib={l}"),
                NativeLib::SearchPath(p) => println!("cargo:rustc-link-search=native={p}"),
            }
        }
        for w in ignored {
            println!("cargo:warning={}: ignoring `{w}`", listed.display());
        }
        return;
    }
    println!("cargo:rerun-if-changed={}", listed.display());
    if target.contains("apple") {
        // Camera (AVCaptureDevice*/AVMediaType*), the CoreMedia/CoreVideo
        // sample-buffer path, CF types used throughout, and Security for the
        // keyring backend.
        for fw in [
            // vImage frame resampler (`vImageScale_ARGB8888`,
            // desktop/extra/resample/macos.rs)
            "Accelerate",
            "AVFoundation",
            "CoreMedia",
            "CoreVideo",
            "CoreFoundation",
            "CoreGraphics",
            "CoreText",
            "Security",
            // netdev/n0-dns-resolver under the iroh transport: SCNetworkInterface*, SCDynamicStore*
            "SystemConfiguration",
            "IOKit",
            "AppKit",
            "Foundation",
            "QuartzCore",
            "Metal",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
        println!("cargo:rustc-link-lib=dylib=objc");
    } else if target.contains("windows") {
        // Prebuilt `.lib` archives carry no `#[link]` metadata, so list all Windows system
        // import libraries required by `azul.lib` (such as `advapi32` for keyring, `shcore`
        // for per-monitor DPI, `bcrypt` for `getrandom`, `crypt32` for TLS verification)
        // plus standard system DLLs so downstream apps link cleanly.
        for lib in WINDOWS_SYSTEM_LIBS.iter() {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    } else if target.contains("linux") {
        // X11/Wayland/EGL entry points are loaded with `dlopen` at runtime, so only
        // libc-adjacent libraries and `libstdc++` (for C++ objects such as the Vulkan
        // allocator wrapper compiled with exceptions, requiring `__gxx_personality_v0`) are
        // needed at link time.
        for lib in ["dl", "pthread", "m", "stdc++"] {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    }
}
