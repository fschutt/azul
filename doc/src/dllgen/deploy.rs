use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::{
    api::ApiData,
    dllgen::{bundles, demo_apps, license::License},
    docgen::{storage_pages::downloads::release_asset_url, UI_PATH},
};

/// Verifies that all example files referenced in api.json exist on the filesystem.
///
/// Returns Ok(()) if all examples exist, or an error listing all missing files.
/// Use `strict` mode to fail the build, or non-strict to just print warnings.
pub fn verify_examples(api_data: &ApiData, examples_dir: &Path, strict: bool) -> Result<()> {
    let mut missing_files: Vec<String> = Vec::new();
    // Filler in a hello-world fails every deploy, strict or not: the
    // examples are clean now (2026-09-08) and a warning in a build log is
    // how the JSON reflection crept back into hello-world.c the last time.
    let mut filler: Vec<String> = Vec::new();

    // Demo filler that crept into the hello-worlds (2026-09-07 audit): a
    // std::expected/Url::parse detour in C++23, a type_id_v probe in C++14,
    // and window decoration/material flags in 17 languages
    // that the reference (Rust) example never set. A hello-world is one
    // canonical shape — model, layout, on_click, main — and these tokens
    // are the shapes it must not grow back.
    const FILLER_TOKENS: &[&str] = &[
        "std::expected",
        "toStdExpected",
        "AZ_REFLECT_JSON",
        "toJson",
        "fromJson",
        "type_id_v",
        "NoTitleAutoInject",
        "BackgroundMaterial_Sidebar",
        "BackgroundMaterial.Sidebar",
        "background_material",
    ];
    for version in api_data.get_sorted_versions() {
        if let Some(version_data) = api_data.get_version(&version) {
            for example in &version_data.examples {
                if example.name != "hello-world" && !example.name.starts_with("hello") {
                    continue;
                }
                for (lang, rel) in example.code.all_paths() {
                    let path = examples_dir.join(&rel);
                    let Ok(src) = fs::read_to_string(&path) else {
                        continue;
                    };
                    for tok in FILLER_TOKENS {
                        if src.contains(tok) {
                            filler.push(format!(
                                "[{}] {} ({}): demo filler `{}` in {} — a hello-world is \
                                 model/layout/on_click/main, nothing else",
                                version, example.name, lang, tok, rel
                            ));
                        }
                    }
                }
            }
        }
    }

    // Get all versions and their examples
    for version in api_data.get_sorted_versions() {
        if let Some(version_data) = api_data.get_version(&version) {
            for example in &version_data.examples {
                // Check required languages (c, rust, python)
                let c_path = examples_dir.join(&example.code.c);
                if !c_path.exists() {
                    missing_files.push(format!(
                        "[{}] {}: C example missing: {}",
                        version, example.name, example.code.c
                    ));
                }

                let rust_path = examples_dir.join(&example.code.rust);
                if !rust_path.exists() {
                    missing_files.push(format!(
                        "[{}] {}: Rust example missing: {}",
                        version, example.name, example.code.rust
                    ));
                }

                let python_path = examples_dir.join(&example.code.python);
                if !python_path.exists() {
                    missing_files.push(format!(
                        "[{}] {}: Python example missing: {}",
                        version, example.name, example.code.python
                    ));
                }

                // Check C++ dialects (optional fields)
                if let Some(ref cpp03) = example.code.cpp03 {
                    let cpp_path = examples_dir.join(cpp03);
                    if !cpp_path.exists() {
                        missing_files.push(format!(
                            "[{}] {}: C++03 example missing: {}",
                            version, example.name, cpp03
                        ));
                    }
                }
                if let Some(ref cpp11) = example.code.cpp11 {
                    let cpp_path = examples_dir.join(cpp11);
                    if !cpp_path.exists() {
                        missing_files.push(format!(
                            "[{}] {}: C++11 example missing: {}",
                            version, example.name, cpp11
                        ));
                    }
                }
                if let Some(ref cpp14) = example.code.cpp14 {
                    let cpp_path = examples_dir.join(cpp14);
                    if !cpp_path.exists() {
                        missing_files.push(format!(
                            "[{}] {}: C++14 example missing: {}",
                            version, example.name, cpp14
                        ));
                    }
                }
                if let Some(ref cpp17) = example.code.cpp17 {
                    let cpp_path = examples_dir.join(cpp17);
                    if !cpp_path.exists() {
                        missing_files.push(format!(
                            "[{}] {}: C++17 example missing: {}",
                            version, example.name, cpp17
                        ));
                    }
                }
                if let Some(ref cpp20) = example.code.cpp20 {
                    let cpp_path = examples_dir.join(cpp20);
                    if !cpp_path.exists() {
                        missing_files.push(format!(
                            "[{}] {}: C++20 example missing: {}",
                            version, example.name, cpp20
                        ));
                    }
                }
                if let Some(ref cpp23) = example.code.cpp23 {
                    let cpp_path = examples_dir.join(cpp23);
                    if !cpp_path.exists() {
                        missing_files.push(format!(
                            "[{}] {}: C++23 example missing: {}",
                            version, example.name, cpp23
                        ));
                    }
                }

                // Check legacy cpp field if no per-version paths exist
                if example.code.cpp03.is_none()
                    && example.code.cpp11.is_none()
                    && example.code.cpp14.is_none()
                    && example.code.cpp17.is_none()
                    && example.code.cpp20.is_none()
                    && example.code.cpp23.is_none()
                {
                    if let Some(ref cpp) = example.code.cpp {
                        let cpp_path = examples_dir.join(cpp);
                        if !cpp_path.exists() {
                            missing_files.push(format!(
                                "[{}] {}: C++ example missing: {}",
                                version, example.name, cpp
                            ));
                        }
                    }
                }
            }
        }
    }

    if !filler.is_empty() {
        anyhow::bail!(
            "{} hello-world example(s) carry demo filler:\n  {}",
            filler.len(),
            filler.join("\n  ")
        );
    }

    if missing_files.is_empty() {
        println!("  [OK] All example files verified");
        Ok(())
    } else {
        let error_msg = format!(
            "Missing {} example file(s):\n  {}",
            missing_files.len(),
            missing_files.join("\n  ")
        );

        if strict {
            anyhow::bail!("{}", error_msg);
        } else {
            eprintln!("  [WARN] {}", error_msg);
            Ok(())
        }
    }
}

/// Deploy mode controls how missing assets are handled
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeployMode {
    /// Local development mode - missing binary assets create placeholders
    Local,
    /// CI mode - missing binary assets cause deployment to fail
    Strict,
}

/// Binary assets that must be built by CI (cannot be generated on-the-fly)
#[derive(Debug, Clone)]
pub struct BinaryAsset {
    pub filename: &'static str,
    pub description: &'static str,
    pub platform: Platform,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Platform {
    Windows,
    Linux,
    MacOS,
    All,
}

impl BinaryAsset {
    pub const WINDOWS_ASSETS: &'static [BinaryAsset] = &[
        BinaryAsset {
            filename: "azul.dll",
            description: "Windows 64-bit dynamic library",
            platform: Platform::Windows,
        },
        BinaryAsset {
            filename: "azul.lib",
            description: "Windows 64-bit static library",
            platform: Platform::Windows,
        },
        BinaryAsset {
            filename: "azul.dll.lib",
            description: "Windows MSVC import library",
            platform: Platform::Windows,
        },
        BinaryAsset {
            filename: "azul.pyd",
            description: "Python Extension (Windows)",
            platform: Platform::Windows,
        },
        BinaryAsset {
            filename: "LICENSE-WINDOWS.txt",
            description: "Windows License",
            platform: Platform::Windows,
        },
    ];

    pub const LINUX_ASSETS: &'static [BinaryAsset] = &[
        BinaryAsset {
            filename: "libazul.so",
            description: "Linux 64-bit .so",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux.a",
            description: "Linux 64-bit .a",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "azul.cpython.so",
            description: "Python Extension (Linux)",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "LICENSE-LINUX.txt",
            description: "Linux License",
            platform: Platform::Linux,
        },
    ];

    pub const MACOS_ASSETS: &'static [BinaryAsset] = &[
        BinaryAsset {
            filename: "libazul.dylib",
            description: "MacOS 64-bit SO",
            platform: Platform::MacOS,
        },
        BinaryAsset {
            filename: "libazul.macos.a",
            description: "MacOS 64-bit .a",
            platform: Platform::MacOS,
        },
        BinaryAsset {
            filename: "azul.so",
            description: "Python Extension (macOS)",
            platform: Platform::MacOS,
        },
        BinaryAsset {
            filename: "LICENSE-MACOS.txt",
            description: "MacOS License",
            platform: Platform::MacOS,
        },
    ];

    /// Cross-architecture assets (experimental, optional — only shown if present)
    pub const CROSS_ARCH_ASSETS: &'static [BinaryAsset] = &[
        // Linux cross-arch
        BinaryAsset {
            filename: "libazul.linux-i686.so",
            description: "Linux 32-bit x86 .so",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-i686.a",
            description: "Linux 32-bit x86 .a",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-aarch64.so",
            description: "Linux ARM64 .so",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-aarch64.a",
            description: "Linux ARM64 .a",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-armv7.so",
            description: "Linux ARMv7 .so (Raspberry Pi)",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-armv7.a",
            description: "Linux ARMv7 .a (Raspberry Pi)",
            platform: Platform::Linux,
        },
        // Exotic Linux arches (experimental, big-endian + RISC-V) — match the
        // azul-linux-{ppc64,s390x,riscv64} artifacts the cross_build_binaries
        // job produces and the deploy lays out as libazul.linux-<arch>.{so,a}.
        BinaryAsset {
            filename: "libazul.linux-ppc64.so",
            description: "Linux PowerPC64 .so (big-endian)",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-ppc64.a",
            description: "Linux PowerPC64 .a (big-endian)",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-s390x.so",
            description: "Linux s390x .so (IBM Z, big-endian)",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-s390x.a",
            description: "Linux s390x .a (IBM Z, big-endian)",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-riscv64.so",
            description: "Linux RISC-V 64 .so",
            platform: Platform::Linux,
        },
        BinaryAsset {
            filename: "libazul.linux-riscv64.a",
            description: "Linux RISC-V 64 .a",
            platform: Platform::Linux,
        },
        // Windows cross-arch
        BinaryAsset {
            filename: "azul.i686.dll",
            description: "Windows 32-bit DLL (for 32-bit Windows 7 and later)",
            platform: Platform::Windows,
        },
        BinaryAsset {
            filename: "azul.i686.lib",
            description: "Windows 32-bit import library (for 32-bit Windows 7 and later)",
            platform: Platform::Windows,
        },
        // macOS cross-arch
        BinaryAsset {
            filename: "libazul.x86_64.dylib",
            description: "macOS Intel x86_64 .dylib",
            platform: Platform::MacOS,
        },
        BinaryAsset {
            filename: "libazul.macos-x86_64.a",
            description: "macOS Intel x86_64 .a",
            platform: Platform::MacOS,
        },
        // Legacy 32-bit Windows (95/98/2000/XP) — needs a separate build because
        // the modern Rust/MSVC toolchain can no longer target those OS versions.
        BinaryAsset {
            filename: "azul.rust9x.dll",
            description: "Windows 32-bit DLL (for legacy Windows 95/98/2000/XP)",
            platform: Platform::Windows,
        },
        BinaryAsset {
            filename: "azul.rust9x.lib",
            description: "Windows 32-bit import library (for legacy Windows 95/98/2000/XP)",
            platform: Platform::Windows,
        },
    ];

    pub fn all() -> Vec<&'static BinaryAsset> {
        Self::WINDOWS_ASSETS
            .iter()
            .chain(Self::LINUX_ASSETS.iter())
            .chain(Self::MACOS_ASSETS.iter())
            .collect()
    }
}

/// Information about an asset file (present or missing)
#[derive(Debug, Clone)]
pub struct AssetInfo {
    pub filename: String,
    pub description: String,
    pub size: Option<u64>,
    pub is_present: bool,
}

impl AssetInfo {
    /// Format file size in human-readable form (KB, MB, GB)
    pub fn humanize_size(&self) -> String {
        match self.size {
            None => "N/A".to_string(),
            Some(bytes) => {
                if bytes < 1024 {
                    format!("{}B", bytes)
                } else if bytes < 1024 * 1024 {
                    format!("{:.1}KB", bytes as f64 / 1024.0)
                } else if bytes < 1024 * 1024 * 1024 {
                    format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
                } else {
                    format!("{:.1}GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
                }
            }
        }
    }

    /// Check if an asset exists and get its size
    pub fn from_path(path: &Path, description: &str) -> Self {
        let is_present = path.exists();
        let size = if is_present {
            fs::metadata(path).ok().map(|m| m.len())
        } else {
            None
        };

        AssetInfo {
            filename: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            description: description.to_string(),
            size,
            is_present,
        }
    }
}

/// Collected asset information for a release version
#[derive(Debug, Clone)]
pub struct ReleaseAssets {
    pub windows: Vec<AssetInfo>,
    pub linux: Vec<AssetInfo>,
    pub macos: Vec<AssetInfo>,
    /// Cross-architecture binaries (optional, only shown if files exist)
    pub cross_arch: Vec<AssetInfo>,
    pub c_header: AssetInfo,
    pub cpp_headers: Vec<AssetInfo>,
    pub api_json: AssetInfo,
    pub examples_zip: AssetInfo,
    /// `bindings-<ver>.tar.gz` — every rendered binding (dllgen::bundles)
    pub bindings_all: AssetInfo,
    /// `azul-rust-<ver>.tar.gz` — the self-contained `azul` crate
    pub rust_crate: AssetInfo,
    /// `azul-<key>-<ver>.tar.gz` per language / dialect group, keyed by the
    /// api.json language key (`c`, `cpp`, `haskell`, …); rust is excluded.
    pub bindings: Vec<(String, AssetInfo)>,
}

impl ReleaseAssets {
    /// Collect asset information from the release directory.
    ///
    /// `bundle_keys` are the language / dialect-group keys that have a
    /// `bundle` map in api.json (`bundles::bundle_maps(..).keys()`): the
    /// per-language tiles come from THAT list with a presence check, never
    /// from scanning the directory — a directory scan would turn any stale
    /// archive left by an earlier run (a renamed language, a local re-deploy)
    /// into a download tile.
    pub fn collect(version_dir: &Path, bundle_keys: &[String]) -> Self {
        // release/<version>/ — the archives below embed the version.
        let version = version_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        // The description is the key; generate_release_html swaps in the
        // api.json display name.
        let bindings: Vec<(String, AssetInfo)> = bundle_keys
            .iter()
            .map(|key| {
                let path = version_dir.join(bundles::language_bundle_name(key, &version));
                (key.clone(), AssetInfo::from_path(&path, key))
            })
            .collect();

        let mut windows = Vec::new();
        for asset in BinaryAsset::WINDOWS_ASSETS {
            windows.push(AssetInfo::from_path(
                &version_dir.join(asset.filename),
                asset.description,
            ));
        }

        let mut linux = Vec::new();
        for asset in BinaryAsset::LINUX_ASSETS {
            linux.push(AssetInfo::from_path(
                &version_dir.join(asset.filename),
                asset.description,
            ));
        }

        let mut macos = Vec::new();
        for asset in BinaryAsset::MACOS_ASSETS {
            macos.push(AssetInfo::from_path(
                &version_dir.join(asset.filename),
                asset.description,
            ));
        }

        let cpp_headers = vec![
            AssetInfo::from_path(&version_dir.join("azul03.hpp"), "C++03 Header"),
            AssetInfo::from_path(&version_dir.join("azul11.hpp"), "C++11 Header"),
            AssetInfo::from_path(&version_dir.join("azul14.hpp"), "C++14 Header"),
            AssetInfo::from_path(&version_dir.join("azul17.hpp"), "C++17 Header"),
            AssetInfo::from_path(&version_dir.join("azul20.hpp"), "C++20 Header"),
            AssetInfo::from_path(&version_dir.join("azul.cppm"), "C++20 Modules"),
            AssetInfo::from_path(&version_dir.join("azul23.hpp"), "C++23 Header"),
        ];

        // Cross-arch assets: only include those that actually exist on disk
        let cross_arch: Vec<AssetInfo> = BinaryAsset::CROSS_ARCH_ASSETS
            .iter()
            .map(|asset| AssetInfo::from_path(&version_dir.join(asset.filename), asset.description))
            .filter(|a| a.is_present)
            .collect();

        ReleaseAssets {
            windows,
            linux,
            macos,
            cross_arch,
            c_header: AssetInfo::from_path(&version_dir.join("azul.h"), "C Header"),
            cpp_headers,
            api_json: AssetInfo::from_path(&version_dir.join("api.json"), "API Description"),
            examples_zip: AssetInfo::from_path(&version_dir.join("examples.zip"), "Examples"),
            bindings_all: AssetInfo::from_path(
                &version_dir.join(bundles::union_bundle_name(&version)),
                "All languages",
            ),
            rust_crate: AssetInfo::from_path(
                &version_dir.join(bundles::rust_bundle_name(&version)),
                "Rust crate",
            ),
            bindings,
        }
    }

    /// Check if all binary assets are present (for strict mode)
    pub fn validate_binary_assets(&self) -> Result<(), Vec<String>> {
        let mut missing = Vec::new();

        for asset in &self.windows {
            if !asset.is_present {
                missing.push(asset.filename.clone());
            }
        }
        for asset in &self.linux {
            if !asset.is_present {
                missing.push(asset.filename.clone());
            }
        }
        for asset in &self.macos {
            if !asset.is_present {
                missing.push(asset.filename.clone());
            }
        }

        if missing.is_empty() {
            Ok(())
        } else {
            Err(missing)
        }
    }
}

pub struct Config {
    pub build_windows: bool,
    pub build_linux: bool,
    pub build_macos: bool,
    pub build_python: bool,
    /// EXCEPTIONAL, opt-in (`--with-remill`): also build the ~130 MB libazul
    /// with the remill x86->WASM transpiler statically linked (web backend).
    /// Off by default — it's a ~30 min C++ build that needs
    /// `bash scripts/build_remill.sh` to populate third_party/remill-install.
    pub build_remill: bool,
    pub open: bool,
    pub apply_patch: bool,
    pub print_imports: bool,
    pub deploy_mode: DeployMode,
}

impl Config {
    pub fn print(&self) -> String {
        let mut v = Vec::new();
        let mut build = Vec::new();
        if self.build_windows {
            build.push("windows");
        }
        if self.build_linux {
            build.push("linux");
        }
        if self.build_macos {
            build.push("mac");
        }
        v.push(format!("build={}", build.join(",")));
        if self.build_python {
            v.push("python=true".to_string());
        }
        if self.build_remill {
            v.push("with-remill=true".to_string());
        }
        if self.open {
            v.push("open=true".to_string());
        }
        if self.apply_patch {
            v.push("apply-patch=true".to_string());
        }
        if self.print_imports {
            v.push("print-imports=true".to_string());
        }
        v.push(format!("mode={:?}", self.deploy_mode));
        v.join(" ")
    }

    pub fn from_args() -> Self {
        let args: Vec<String> = env::args().collect();
        let mut config = Self {
            build_windows: false,
            build_linux: false,
            build_macos: false,
            build_python: false,
            build_remill: false,
            open: false,
            apply_patch: false,
            print_imports: false,
            deploy_mode: DeployMode::Local,
        };

        for arg in &args[1..] {
            if let Some(value) = arg.strip_prefix("--build=") {
                config.parse_build_arg(value);
                continue;
            }

            if arg == "--open" {
                config.open = true;
                continue;
            }

            if arg == "--with-remill" {
                config.build_remill = true;
                continue;
            }

            if arg == "--apply-patch" {
                config.apply_patch = true;
                continue;
            }

            if arg == "--print-imports" {
                config.print_imports = true;
                continue;
            }

            if arg == "--strict" || arg == "--ci" {
                config.deploy_mode = DeployMode::Strict;
                continue;
            }
        }

        config
    }

    fn parse_build_arg(&mut self, value: &str) {
        if value == "all" {
            self.build_windows = true;
            self.build_linux = true;
            self.build_macos = true;
            self.build_python = true;
            return;
        }

        if value == "none" {
            return;
        }

        for target in value.split(',') {
            match target {
                "windows" => self.build_windows = true,
                "linux" => self.build_linux = true,
                "macos" => self.build_macos = true,
                "python" => self.build_python = true,
                _ => {}
            }
        }
    }
}

pub fn generate_license_files(version: &str, output_dir: &Path) -> Result<()> {
    println!("  Generating license files...");

    let dll_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../dll");

    assert!(Path::new(dll_path).join("Xargo.toml").exists());

    let targets = &[
        ("LICENSE-WINDOWS.txt", "x86_64-pc-windows-msvc"),
        ("LICENSE-MACOS.txt", "aarch64-apple-darwin"),
        ("LICENSE-LINUX.txt", "x86_64-unknown-linux-gnu"),
        // Mobile: the iOS / Android slices pull a different dependency set
        // (platform backends, codecs) so their bundled-license lists differ
        // from desktop. cargo-license resolves per-target via CARGO_BUILD_TARGET
        // -> `cargo metadata --filter-platform`, which evaluates each crate's
        // `cfg(target_os = ...)` against cargo's built-in target spec. That is a
        // metadata-only query: it does NOT require the target toolchain be
        // installed (verified: both targets resolve full graphs, ~7.4k crates),
        // so these lists are real and distinct, not empty fallbacks.
        ("LICENSE-IOS.txt", "aarch64-apple-ios"),
        ("LICENSE-ANDROID.txt", "aarch64-linux-android"),
    ];

    for (f, target) in targets.iter() {
        // Use cargo-license to get dependency information
        let cargo_meta_cmd = cargo_metadata::MetadataCommand::new()
            .current_dir(dll_path)
            .env("CARGO_BUILD_TARGET", target)
            .clone();

        let opt = cargo_license::GetDependenciesOpt {
            avoid_dev_deps: true,
            avoid_build_deps: true,
            avoid_proc_macros: true,
            direct_deps_only: false,
            root_only: false,
        };

        let l = cargo_license::get_dependencies_from_cargo_lock(&cargo_meta_cmd, &opt)
            .unwrap_or_default()
            .into_iter()
            .map(|s| License {
                name: s.name.to_string(),
                version: s.version.to_string(),
                license_type: s.license.unwrap_or_default(),
                authors: s
                    .authors
                    .unwrap_or_default()
                    .split("|")
                    .map(|s| s.to_string())
                    .collect(),
            })
            .collect::<Vec<_>>();

        let notice = crate::dllgen::license::webrender_notice(version);
        let default_license_text = vec![
            "[program] is based in part on the AZUL GUI toolkit (https://azul.rs),",
            "licensed under the MIT License (C) 2018 Felix Schütt.",
            "",
            notice.as_str(),
            "The AZUL GUI toolkit itself uses the following libraries:",
            "",
            "",
        ]
        .join("\r\n");

        let license_posttext = vec![
            "",
            "To generate the full text of the license for the license, please visit",
            "https://spdx.org/licenses/ and replace the license author in the source",
            "text in any given license with the name of the author listed above.",
        ]
        .join("\r\n");

        let mut s = String::new();
        s.push_str(&default_license_text);
        s.push_str(&crate::dllgen::license::format_license_authors(&l));
        s.push_str(&license_posttext);
        std::fs::write(&output_dir.join(f), &s)?;
    }

    println!("  - Generated license files");
    Ok(())
}

/// C++ headers for all supported standards
pub struct CppHeaders {
    pub cpp03: String,
    pub cpp11: String,
    pub cpp14: String,
    pub cpp17: String,
    pub cpp20: String,
    pub cpp23: String,
    pub cppm: String,
}

/// Where a release-dir file is sourced from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BindingSource {
    /// Generated by `azul-doc codegen all` under `target/codegen/`.
    Codegen,
    /// A hand-written per-language example under `examples/`. Used for the
    /// `hello-world.*` driver files (and a couple of build scaffolds) that the
    /// generator does not emit but the install steps still `curl`.
    Examples,
}

/// One file the per-language install steps `curl` out of `release/{version}/`,
/// together with where the deploy copies it FROM.
///
/// `dst` is the path **relative to `release/{version}/`** and must match the
/// curl target byte-for-byte. `src` is
/// relative to either `target/codegen/` or `examples/` depending on `source`.
struct BindingFile {
    dst: &'static str,
    src: &'static str,
    source: BindingSource,
}

/// Every non-whitelist (`go`, `haskell`, `ada`, `pascal`, `zig`, `cobol`,
/// `fortran`, `perl`, `php`, `lisp`, `smalltalk`, `vb6`, `freebasic`,
/// `algol68`, `powershell`) binding + scaffolding file referenced by the
/// install instructions in api.json, mapped to its on-disk source.
///
/// The WHITELIST languages (c, cpp, rust, python, csharp, java, kotlin, node,
/// ocaml) are intentionally absent: they download the native libs / C·C++
/// headers (already laid down by the deploy) or generate their binding
/// locally, so nothing extra is copied for them. `lua` (azul.lua, azul_cffi.lua;
/// the versioned rockspec is copied dynamically) and `ruby` (azul.rb,
/// azul.gemspec) ARE listed below: their
/// guides download those single files straight from the release.
///
/// `dst` values are flat because no two non-whitelist languages collide on a
/// filename.
const BINDING_FILES: &[BindingFile] = &[
    // --- ada ---
    BindingFile {
        dst: "azul.ads",
        src: "azul.ads",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "azul.adb",
        src: "azul.adb",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello_world.gpr",
        src: "ada/hello_world.gpr",
        source: BindingSource::Examples,
    },
    // --- algol68 ---
    BindingFile {
        dst: "azul.a68",
        src: "azul.a68",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.a68",
        src: "algol68/hello-world.a68",
        source: BindingSource::Examples,
    },
    // --- cobol ---
    BindingFile {
        dst: "azul.cpy",
        src: "azul.cpy",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.cob",
        src: "cobol/hello-world.cob",
        source: BindingSource::Examples,
    },
    // --- fortran: the generated binding is one module per api.json module,
    //     so it ships as a DIRECTORY (`azul-fortran/`: every `*.f90` + the
    //     generated `Makefile` + `sources.txt`) copied by
    //     `copy_generated_package` below; the tarball flattens it next to
    //     `hello_world.f90`. ---
    // --- freebasic ---
    BindingFile {
        dst: "azul.bi",
        src: "azul.bi",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.bas",
        src: "freebasic/hello-world.bas",
        source: BindingSource::Examples,
    },
    // --- go: the generated package is a DIRECTORY (`azul-go/`, every
    //     `target/codegen/go/*.go` + its `go.mod` + `azul.h`) copied by
    //     `copy_go_package` below, never a hand-kept file list: the list here
    //     used to name 5 of the 7 generated files, and the two it missed
    //     (`callbacks.go`, `callbacks_export.go`) are what `main.go` imports.
    //     The hello-world's own `go.mod` (with the `replace` onto `./azul-go`)
    //     is written by the same function. ---
    // --- haskell (the `azul` package itself ships as the azul-haskell/
    //     directory, see GENERATED_PACKAGES) ---
    BindingFile {
        dst: "HelloWorld.hs",
        src: "haskell/HelloWorld.hs",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "azul-example.cabal",
        src: "haskell/azul-example.cabal",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "cabal.project",
        src: "haskell/cabal.project",
        source: BindingSource::Examples,
    },
    // --- lisp (ships the ASDF driver system + example so the quickload flow works) ---
    BindingFile {
        dst: "azul.asd",
        src: "azul.asd",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "azul.lisp",
        src: "azul.lisp",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "azul-example.asd",
        src: "lisp/azul-example.asd",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world.lisp",
        src: "lisp/hello-world.lisp",
        source: BindingSource::Examples,
    },
    // --- pascal ---
    BindingFile {
        dst: "azul.pas",
        src: "azul.pas",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.pas",
        src: "pascal/hello-world.pas",
        source: BindingSource::Examples,
    },
    // --- perl ---
    BindingFile {
        dst: "Azul.pm",
        src: "Azul.pm",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "cpanfile",
        src: "cpanfile",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.pl",
        src: "perl/hello-world.pl",
        source: BindingSource::Examples,
    },
    // --- php (ships both the php-ffi driver and the native-extension driver) ---
    BindingFile {
        dst: "Azul.php",
        src: "Azul.php",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "composer.json",
        src: "composer.json",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.php",
        src: "php/hello-world.php",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world-ext.php",
        src: "php/hello-world-ext.php",
        source: BindingSource::Examples,
    },
    // --- powershell ---
    BindingFile {
        dst: "Azul.psd1",
        src: "Azul.psd1",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "Azul.psm1",
        src: "Azul.psm1",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.ps1",
        src: "powershell/hello-world.ps1",
        source: BindingSource::Examples,
    },
    // --- smalltalk ---
    BindingFile {
        dst: "Azul.st",
        src: "Azul.st",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "BaselineOfAzul.st",
        src: "BaselineOfAzul.st",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.st",
        src: "smalltalk/HelloWorld.st",
        source: BindingSource::Examples,
    },
    // --- vb6 (Azul.bas is the generated binding module; HelloWorld.* are the example app) ---
    BindingFile {
        dst: "Azul.bas",
        src: "vb6/Azul.bas",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "HelloWorld.bas",
        src: "vb6/HelloWorld.bas",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "HelloWorld.vbp",
        src: "vb6/HelloWorld.vbp",
        source: BindingSource::Examples,
    },
    // --- zig (azul.zig: idiomatic wrappers + the C ABI pre-translated to Zig in one file) ---
    BindingFile {
        dst: "azul.zig",
        src: "azul.zig",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "build.zig",
        src: "build.zig",
        source: BindingSource::Codegen,
    },
    // --- odin (azul.odin is imported as the `azul/` subpackage; hello-world.odin
    //     is the `package main` driver next to it) ---
    BindingFile {
        dst: "azul/azul.odin",
        src: "azul.odin",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.odin",
        src: "odin/hello-world.odin",
        source: BindingSource::Examples,
    },
    // --- candidate bindings (nim/racket/red): off-frontpage, CI-validated ---
    BindingFile {
        dst: "azul.nim",
        src: "azul.nim",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.nim",
        src: "nim/hello-world.nim",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "azul.rkt",
        src: "azul.rkt",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.rkt",
        src: "racket/hello-world.rkt",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "azul.reds",
        src: "azul.reds",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.red",
        src: "red/hello-world.red",
        source: BindingSource::Examples,
    },
    // --- more candidate archetype-A bindings (d/crystal/v/swift/julia) ---
    // d: the example does `import azul;`; azul.d is that module in one file,
    // compiled with the driver (`dmd hello-world.d azul.d -L-L. -L-lazul`, the
    // command heading hello-world.d). The dub package is target/codegen/d/.
    BindingFile {
        dst: "azul.d",
        src: "azul.d",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.d",
        src: "d/hello-world.d",
        source: BindingSource::Examples,
    },
    // crystal: the example does `require "azul"`, which Crystal resolves
    // through `lib/` (where `shards install` puts dependencies), so the
    // single-file binding ships as `lib/azul.cr` next to the example.
    BindingFile {
        dst: "lib/azul.cr",
        src: "azul.cr",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.cr",
        src: "crystal/hello-world.cr",
        source: BindingSource::Examples,
    },
    // v: `azul/` subpackage + `module main` driver.
    BindingFile {
        dst: "azul/azul.v",
        src: "azul.v",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.v",
        src: "v/hello-world.v",
        source: BindingSource::Examples,
    },
    // swift: the example does `import Azul`; the module's sources ship as
    // `azul-swift/` (one file per API area, see GENERATED_PACKAGES), built
    // with `swiftc -j` next to azul.h and the module map that exposes it as
    // CAzul (the build commands head hello-world.swift).
    BindingFile {
        dst: "module.modulemap",
        src: "module.modulemap",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "azul.h",
        src: "azul.h",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.swift",
        src: "swift/hello-world.swift",
        source: BindingSource::Examples,
    },
    // julia: `azul/` subdir the driver `include`s; libazul dlopen'd via AZUL_LIB.
    BindingFile {
        dst: "azul/azul.jl",
        src: "azul.jl",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "hello-world.jl",
        src: "julia/hello-world.jl",
        source: BindingSource::Examples,
    },
    // --- csharp (the main-page FFI tabs below ship the generated binding so the
    //     install steps `curl` it from azul.rs instead of cloning + codegen) ---
    BindingFile {
        dst: "Azul.cs",
        src: "Azul.cs",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "Azul.csproj",
        src: "Azul.csproj",
        source: BindingSource::Codegen,
    },
    // --- ruby ---
    BindingFile {
        dst: "azul.rb",
        src: "azul.rb",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "azul.gemspec",
        src: "azul.gemspec",
        source: BindingSource::Codegen,
    },
    // --- lua ---
    BindingFile {
        dst: "azul.lua",
        src: "azul.lua",
        source: BindingSource::Codegen,
    },
    // Same bytes as azul.lua under the name the vanilla-Lua (cffi-lua) install
    // guide downloads; generator.rs writes both.
    BindingFile {
        dst: "azul_cffi.lua",
        src: "azul_cffi.lua",
        source: BindingSource::Codegen,
    },
    // NOTE: the LuaRocks rockspec is handled dynamically in
    // copy_language_bindings() — its filename embeds the release version
    // (`azul-<version>-1.rockspec`), which a const list cannot express.
    // --- node ---
    BindingFile {
        dst: "azul.js",
        src: "node/azul.js",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "package.json",
        src: "node/package.json",
        source: BindingSource::Codegen,
    },
    // --- ocaml: the generated units (`azul.ml` facade + one `azul_*.ml` per
    //     api.json module) ship as the DIRECTORY `azul-ocaml/`, copied by
    //     `copy_generated_package` below. The dune files are the generated
    //     ones: they name hello_world, the one program that is shipped. The
    //     files of examples/ocaml name all seven examples, and dune refuses
    //     a program whose file is missing. ---
    BindingFile {
        dst: "dune",
        src: "ocaml/dune",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "dune-project",
        src: "ocaml/dune-project",
        source: BindingSource::Codegen,
    },
    // --- kotlin ---
    BindingFile {
        dst: "Azul.kt",
        src: "kotlin/Azul.kt",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "build.gradle.kts",
        src: "kotlin/build.gradle.kts",
        source: BindingSource::Codegen,
    },
    BindingFile {
        dst: "settings.gradle.kts",
        src: "kotlin/settings.gradle.kts",
        source: BindingSource::Codegen,
    },
    // --- example drivers for the SHIPPED frontpage languages, so every file
    //     the install steps compile/run can be curl'd from release/<v>/
    //     (2026-07-04 review: several tabs referenced files no step obtains) ---
    BindingFile {
        dst: "hello-world.c",
        src: "c/hello-world.c",
        source: BindingSource::Examples,
    },
    // Also becomes examples/hello-world.rs of the pre-rendered `azul` crate
    // (dllgen::bundles), so `cargo run --example hello-world` works from it.
    BindingFile {
        dst: "hello-world.rs",
        src: "rust/src/hello-world.rs",
        source: BindingSource::Examples,
    },
    // C++: one driver per dialect, named after it, so the file says which
    // `-std=` it needs (the unnamed `hello-world.cpp` was the C++20 variant and
    // the C++17 tabs compiled it with `-std=c++17` against `azul17.hpp`). The
    // dialect tabs and `scripts/verify_install_commands.sh` fetch these; the
    // bare `hello-world.cpp` stays for existing links and is C++20.
    BindingFile {
        dst: "hello-world-cpp03.cpp",
        src: "cpp/cpp03/hello-world.cpp",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world-cpp11.cpp",
        src: "cpp/cpp11/hello-world.cpp",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world-cpp14.cpp",
        src: "cpp/cpp14/hello-world.cpp",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world-cpp17.cpp",
        src: "cpp/cpp17/hello-world.cpp",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world-cpp20.cpp",
        src: "cpp/cpp20/hello-world.cpp",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world-cpp23.cpp",
        src: "cpp/cpp23/hello-world.cpp",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world.cpp",
        src: "cpp/cpp20/hello-world.cpp",
        source: BindingSource::Examples,
    },
    // python ships the wheel as a BinaryAsset; the driver was only in examples.zip
    // before, so its `curl .../hello-world.py` install step 404'd. Ship it too.
    BindingFile {
        dst: "hello-world.py",
        src: "python/hello-world.py",
        source: BindingSource::Examples,
    },
    // Azul.csproj above is the LIBRARY project; Hello.csproj is the runnable
    // Exe scaffold `dotnet run` needs next to hello-world.cs.
    BindingFile {
        dst: "hello-world.cs",
        src: "csharp/hello-world.cs",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "Hello.csproj",
        src: "csharp/Hello.csproj",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "HelloWorld.java",
        src: "java/HelloWorld.java",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "pom.xml",
        src: "java/pom.xml",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "HelloWorld.kt",
        src: "kotlin/HelloWorld.kt",
        source: BindingSource::Examples,
    },
    // The release dir is flat and java's pom.xml already owns that name;
    // the Kotlin Maven route curls this one as `-o pom.xml`.
    BindingFile {
        dst: "pom-kotlin.xml",
        src: "kotlin/pom.xml",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world.js",
        src: "node/hello-world.js",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world.rb",
        src: "ruby/hello-world.rb",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello-world.lua",
        src: "lua/hello-world.lua",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello_world.ml",
        src: "ocaml/hello_world.ml",
        source: BindingSource::Examples,
    },
    // --- promotion candidates (zig/go/fortran/scala) ---
    BindingFile {
        dst: "hello-world.zig",
        src: "zig/hello-world.zig",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "main.go",
        src: "go/main.go",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "hello_world.f90",
        src: "fortran/hello_world.f90",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "HelloWorld.scala",
        src: "scala/HelloWorld.scala",
        source: BindingSource::Examples,
    },
    // The Scala guide curls this next to HelloWorld.scala.
    BindingFile {
        dst: "build.sbt",
        src: "scala/build.sbt",
        source: BindingSource::Examples,
    },
    // The plugin of `sbt assembly` and the sbt it runs in; the archive puts both into project/. sbt 2 writes the jar to another
    // folder than the guide starts it from.
    BindingFile {
        dst: "plugins.sbt",
        src: "scala/project/plugins.sbt",
        source: BindingSource::Examples,
    },
    BindingFile {
        dst: "build.properties",
        src: "scala/project/build.properties",
        source: BindingSource::Examples,
    },
];

/// Copy every non-whitelist per-language binding + scaffolding file that the
/// install instructions `curl` out of `release/{version}/` into `version_dir`,
/// using the exact names the steps expect.
///
/// Sources are the `azul-doc codegen all` outputs under `codegen_dir`
/// (`target/codegen/`) and, for the `hello-world.*` driver files the generator
/// doesn't emit, the per-language `examples/` tree. The deploy that already
/// lays down `azul.h` / `azul*.hpp` for the whitelist C/C++ tabs calls this so
/// the non-whitelist tabs stop 404-ing.
///
/// Missing sources are warnings, not errors: this is additive and must never
/// break a deploy (e.g. when `codegen all` hasn't been run, the binding files
/// simply stay absent rather than aborting the build).
pub fn copy_language_bindings(
    version: &str,
    version_dir: &Path,
    codegen_dir: &Path,
    examples_dir: &Path,
) -> Result<()> {
    println!(
        "  Copying per-language bindings into release/{}/...",
        version
    );

    let mut copied = 0usize;
    let mut missing: Vec<String> = Vec::new();

    for bf in BINDING_FILES {
        let src = match bf.source {
            BindingSource::Codegen => codegen_dir.join(bf.src),
            BindingSource::Examples => examples_dir.join(bf.src),
        };

        if !src.exists() {
            missing.push(format!("{} (from {})", bf.dst, src.display()));
            continue;
        }

        let dst = version_dir.join(bf.dst);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dst)?;
        copied += 1;
    }

    match copy_go_package(version_dir, codegen_dir) {
        Ok(n) if n > 0 => copied += n,
        Ok(_) => missing.push(format!(
            "azul-go/ (from {})",
            codegen_dir.join("go").display()
        )),
        Err(e) => missing.push(format!("azul-go/ ({e})")),
    }

    for (package, sub, keep) in GENERATED_PACKAGES {
        match copy_generated_package(version_dir, codegen_dir, package, sub, *keep) {
            Ok(n) if n > 0 => copied += n,
            Ok(_) => missing.push(format!(
                "{package}/ (from {})",
                codegen_dir.join(sub).display()
            )),
            Err(e) => missing.push(format!("{package}/ ({e})")),
        }
    }

    // LuaRocks rockspec: filename embeds the release version
    // (`azul-<version>-1.rockspec`, must match the `version = "..."` inside),
    // so it can't live in the const BINDING_FILES list.
    let rockspec = format!("azul-{}-1.rockspec", version);
    let rockspec_src = codegen_dir.join(&rockspec);
    if rockspec_src.exists() {
        fs::copy(&rockspec_src, version_dir.join(&rockspec))?;
        copied += 1;
    } else {
        missing.push(format!("{} (from {})", rockspec, rockspec_src.display()));
    }

    println!(
        "  - Copied {} per-language binding file(s) into release/{}/",
        copied, version
    );

    if !missing.is_empty() {
        eprintln!(
            "  [WARN] {} per-language binding source(s) not found (run `cargo run -p azul-doc -- \
             codegen all` first?):\n    {}",
            missing.len(),
            missing.join("\n    ")
        );
    }

    Ok(())
}

/// The Go example's module manifest, shipped as `release/<v>/go.mod` next to
/// `main.go`: `main.go` imports `azul.rs/ui/go`, and this `replace`
/// resolves it to the `azul-go/` directory shipped alongside — no `go mod
/// init`, no `go mod edit`, no registry. The purego pin comes from
/// `lang_go::gomod` so this manifest can never drift from the package's.
pub fn go_example_mod() -> String {
    format!(
        "// go.mod for the azul hello-world. `main.go` imports the generated\n\
         // azul.rs/ui/go package; the replace below points at the copy shipped\n\
         // in ./azul-go (from the same release). purego needs no C compiler:\n\
         // put libazul.dylib / libazul.so / azul.dll next to main.go and run\n\
         // `go build .`.\n\
         \n\
         module hello-world\n\
         \n\
         go 1.21\n\
         \n\
         require azul.rs/ui/go v0.0.0\n\
         \n\
         require github.com/ebitengine/purego {purego} // indirect\n\
         \n\
         replace azul.rs/ui/go => ./azul-go\n",
        purego = crate::codegen::v2::lang_go::gomod::PUREGO_VERSION
    )
}

/// The example's `go.sum`, shipped next to [`go_example_mod`] so `go build`
/// needs no network: the same pins the generated package carries.
pub fn go_example_sum() -> String {
    crate::codegen::v2::lang_go::gomod::generate_go_sum()
}

/// Bindings the generator splits into one file per api.json module, shipped
/// as `release/<v>/<package>/` (every matching file of `codegen_dir/<sub>/`)
/// and flattened into their tarball by a `"<package>/": "./"` bundle entry.
/// A glob, not a file list: the lists these replaced still named the old
/// single-file `azul.f90` / `azul.ml` after the split, so both downloads
/// shipped without a binding.
const GENERATED_PACKAGES: &[(&str, &str, fn(&str) -> bool)] = &[
    ("azul-fortran", "fortran", |name| {
        name.ends_with(".f90") || name == "Makefile" || name == "sources.txt"
    }),
    ("azul-ocaml", "ocaml", |name| {
        name.ends_with(".ml") || name.ends_with(".mli") || name == "dune" || name == "dune-project" || name == "azul.opam"
    }),
    ("azul-haskell", "haskell", |name| {
        name.ends_with(".hs") || name.ends_with(".c") || name.ends_with(".h") || name.ends_with(".cabal")
    }),
    // The Swift module in one file per API area: `swiftc -j` compiles the
    // files in parallel (the single-file `azul.swift` took ~3 minutes).
    ("azul-swift", "swift/Sources/Azul", |name| name.ends_with(".swift")),
    // The dub package: dub.json and one module per API area under source/azul/.
    ("azul-d", "d", |name| name.ends_with(".d") || name == "dub.json" || name == "README.md"),
];

/// The archives hold the generated packages, and nothing links to a file of their folders. So the folders go once the archives are
/// written: they were 141 MB of a site that may have 1 GB. Returns how many were there.
pub fn drop_loose_packages(version_dir: &Path) -> Result<usize> {
    let mut dropped = 0;
    for package in GENERATED_PACKAGES.iter().map(|(package, _, _)| *package).chain(["azul-go"]) {
        let folder = version_dir.join(package);
        if folder.is_dir() {
            fs::remove_dir_all(&folder).with_context(|| format!("cannot remove {}", folder.display()))?;
            dropped += 1;
        }
    }
    Ok(dropped)
}

/// Copy every file under `codegen_dir/<sub>/` (recursively, keeping the
/// relative layout: Haskell's `src/Azul/...` and `cbits/`) whose file name
/// `keep` accepts into `version_dir/<package>/`. Returns the number of files
/// written; 0 when the codegen output is absent (a warning for the caller,
/// never an abort).
pub fn copy_generated_package(
    version_dir: &Path,
    codegen_dir: &Path,
    package: &str,
    sub: &str,
    keep: fn(&str) -> bool,
) -> Result<usize> {
    let src_dir = codegen_dir.join(sub);
    if !src_dir.is_dir() {
        return Ok(0);
    }
    let dst_dir = version_dir.join(package);
    fs::create_dir_all(&dst_dir)?;
    let mut entries = Vec::new();
    let mut dirs = vec![src_dir.clone()];
    while let Some(dir) = dirs.pop() {
        for p in fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path())) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.file_name().and_then(|f| f.to_str()).is_some_and(keep) {
                entries.push(p);
            }
        }
    }
    entries.sort();
    for src in &entries {
        let dst = dst_dir.join(src.strip_prefix(&src_dir).unwrap());
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
    }
    Ok(entries.len())
}

/// Ship the generated Go package as `release/<v>/azul-go/`: every `*.go` in
/// `codegen_dir/go/` plus its `go.mod` and `go.sum` (a glob, so the
/// generator adding or renaming a file can never leave the release
/// incomplete again). The package is purego: no cgo preamble, so no
/// `azul.h` travels with it. Also writes the hello-world's `go.mod` /
/// `go.sum` ([`go_example_mod`], [`go_example_sum`]). Returns the number of
/// files written; 0 when the codegen output is absent (a warning for the
/// caller, never an abort).
pub fn copy_go_package(version_dir: &Path, codegen_dir: &Path) -> Result<usize> {
    let go_dir = codegen_dir.join("go");
    if !go_dir.is_dir() {
        return Ok(0);
    }
    let dst_dir = version_dir.join("azul-go");
    fs::create_dir_all(&dst_dir)?;
    let mut n = 0usize;
    let mut entries: Vec<PathBuf> = fs::read_dir(&go_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && (p.extension().is_some_and(|x| x == "go")
                    || p.file_name().is_some_and(|f| f == "go.mod" || f == "go.sum"))
        })
        .collect();
    entries.sort();
    for src in entries {
        let name = src.file_name().unwrap();
        fs::copy(&src, dst_dir.join(name))?;
        n += 1;
    }
    fs::write(version_dir.join("go.mod"), go_example_mod())?;
    n += 1;
    fs::write(version_dir.join("go.sum"), go_example_sum())?;
    n += 1;
    Ok(n)
}

/// The README.md of examples.zip.
///
/// The archive holds the example sources, the C and C++ headers and the shared library to build them
/// against. It does NOT hold the compiled demo apps: each of them is a separate download on the
/// release page (the Demos section), one self-contained binary linked statically against the prebuilt
/// libazul.a, which needs no library next to it.
pub(crate) fn examples_readme(version: &str) -> String {
    format!(
        "# Azul GUI Framework v{version}\n\nCross-platform GUI framework with bindings for \
         Rust, C, C++, Python and 20+ other languages (all per-language `hello-world` / \
         `widgets` sources are bundled here, one directory per language).\n\nThis archive \
         holds the example sources, the C and C++ headers (`include/`) and the shared library \
         (`libazul.so` / `libazul.dylib` / `azul.dll`) to build the examples against. The \
         compiled demo apps are separate downloads on the release page: each one is a single \
         self-contained binary, linked statically against the prebuilt libazul.a, so it needs \
         no library next to it and runs on its own.\n",
    )
}

/// Creates examples.zip by reading example paths from api.json and loading files from disk.
/// This ensures the zip always matches the examples defined in api.json.
pub fn create_examples(
    version: &str,
    output_dir: &Path,
    azul_h: &str,
    cpp_headers: &CppHeaders,
    api_data: &ApiData,
    examples_dir: &Path,
) -> Result<()> {
    println!("  Creating example packages...");

    let source_zip_path = output_dir.join("examples.zip");
    let source_zip_file = File::create(&source_zip_path)?;

    let mut source_zip = zip::ZipWriter::new(source_zip_file);
    let options = zip::write::SimpleFileOptions::default();

    // Get examples from api.json for this version
    let version_data = api_data
        .get_version(version)
        .ok_or_else(|| anyhow::anyhow!("Version {} not found in api.json", version))?;

    // Track which files we've already added (to avoid duplicates)
    let mut added_files: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for example in &version_data.examples {
        // Add C example
        let c_path = &example.code.c;
        if !added_files.contains(c_path) {
            let full_path = examples_dir.join(c_path);
            if full_path.exists() {
                let content = fs::read(&full_path)?;
                source_zip.start_file(c_path, options)?;
                source_zip.write_all(&content)?;
                added_files.insert(c_path.clone());
            }
        }

        // Add Rust example
        let rust_path = &example.code.rust;
        if !added_files.contains(rust_path) {
            let full_path = examples_dir.join(rust_path);
            if full_path.exists() {
                let content = fs::read(&full_path)?;
                source_zip.start_file(rust_path, options)?;
                source_zip.write_all(&content)?;
                added_files.insert(rust_path.clone());
            }
        }

        // Add Python example
        let python_path = &example.code.python;
        if !added_files.contains(python_path) {
            let full_path = examples_dir.join(python_path);
            if full_path.exists() {
                let content = fs::read(&full_path)?;
                source_zip.start_file(python_path, options)?;
                source_zip.write_all(&content)?;
                added_files.insert(python_path.clone());
            }
        }

        // Add C++ examples for each standard
        let cpp_paths = [
            &example.code.cpp03,
            &example.code.cpp11,
            &example.code.cpp14,
            &example.code.cpp17,
            &example.code.cpp20,
            &example.code.cpp23,
            &example.code.cpp, // legacy fallback
        ];

        for cpp_opt in cpp_paths.iter() {
            if let Some(cpp_path) = cpp_opt {
                if !added_files.contains(cpp_path) {
                    let full_path = examples_dir.join(cpp_path);
                    if full_path.exists() {
                        let content = fs::read(&full_path)?;
                        source_zip.start_file(cpp_path, options)?;
                        source_zip.write_all(&content)?;
                        added_files.insert(cpp_path.clone());
                    }
                }
            }
        }

        // Every other language (ada, csharp, java, kotlin, lua, node, ocaml,
        // ruby, go, haskell, ...) is flattened into `extra`. Bundle them all so
        // examples.zip is the one-stop "all languages" source drop, not just
        // C/Rust/Python/C++.
        for path in example.code.extra.values() {
            if !added_files.contains(path) {
                let full_path = examples_dir.join(path);
                if full_path.exists() {
                    let content = fs::read(&full_path)?;
                    source_zip.start_file(path, options)?;
                    source_zip.write_all(&content)?;
                    added_files.insert(path.clone());
                }
            }
        }
    }

    // C header
    source_zip.start_file("include/azul.h", options)?;
    source_zip.write_all(azul_h.as_bytes())?;

    // C++ headers for all standards
    source_zip.start_file("include/cpp/azul03.hpp", options)?;
    source_zip.write_all(cpp_headers.cpp03.as_bytes())?;
    source_zip.start_file("include/cpp/azul11.hpp", options)?;
    source_zip.write_all(cpp_headers.cpp11.as_bytes())?;
    source_zip.start_file("include/cpp/azul14.hpp", options)?;
    source_zip.write_all(cpp_headers.cpp14.as_bytes())?;
    source_zip.start_file("include/cpp/azul17.hpp", options)?;
    source_zip.write_all(cpp_headers.cpp17.as_bytes())?;
    source_zip.start_file("include/cpp/azul20.hpp", options)?;
    source_zip.write_all(cpp_headers.cpp20.as_bytes())?;
    source_zip.start_file("include/cpp/azul23.hpp", options)?;
    source_zip.write_all(cpp_headers.cpp23.as_bytes())?;
    source_zip.start_file("include/cpp/azul.cppm", options)?;
    source_zip.write_all(cpp_headers.cppm.as_bytes())?;

    // Add README
    source_zip.start_file("README.md", options)?;
    source_zip.write_all(examples_readme(version).as_bytes())?;

    // Finalize source zip
    source_zip.finish()?;

    println!(
        "  - Created example packages ({} files from api.json)",
        added_files.len()
    );

    Ok(())
}

/// Ship the generated Java (JNA) bindings as a single `azul-java.zip` in the
/// release dir. Java codegen emits ~6.4k per-type `.java` files plus a
/// `pom.xml`; that is far too many to expose (or `curl`) as individual URLs
/// like the other languages, so the Java install step downloads this one zip,
/// unzips it, and `mvn package`s. Sourced from `codegen_dir/java/` (the
/// `azul-doc codegen all` output). A missing source dir is a warning, not an
/// error (mirrors `copy_language_bindings`): the deploy must never abort.
pub fn create_java_bindings_zip(version_dir: &Path, codegen_dir: &Path) -> Result<()> {
    let java_dir = codegen_dir.join("java");
    if !java_dir.is_dir() {
        eprintln!(
            "  [WARN] Java bindings dir {} missing — skipping azul-java.zip (run `azul-doc \
             codegen all`?)",
            java_dir.display()
        );
        return Ok(());
    }

    let zip_path = version_dir.join("azul-java.zip");
    let zip_file = File::create(&zip_path)?;
    let mut zip = zip::ZipWriter::new(zip_file);
    let options = zip::write::SimpleFileOptions::default();

    let mut count = 0usize;
    let mut stack = vec![java_dir.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            // Store paths relative to java/ (so the zip unpacks to a flat
            // project the bundled pom.xml expects).
            let rel = path.strip_prefix(&java_dir).unwrap();
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            zip.start_file(rel_str, options)?;
            zip.write_all(&fs::read(&path)?)?;
            count += 1;
        }
    }
    zip.finish()?;
    println!("  - Created azul-java.zip ({} files)", count);
    Ok(())
}

/// Render an unconditional `<li>` link into the per-release artifact dir
/// (`/ui/release/{version}/{filename}`).
///
/// Unlike [`generate_asset_card`], this does NOT probe the filesystem: it always
/// emits a live link. The release page is built by the website-skeleton job
/// (with placeholder binaries) and is NOT regenerated after CI merges the real
/// artifacts — only file sizes are patched in place. So artifacts that aren't
/// placeholdered (Linux .deb/.rpm packages, the PDF guide, exotic-arch DLLs)
/// would never appear if we filtered on presence at generation time. For this
/// comprehensive "every artifact we ship" download index we therefore link
/// them unconditionally; a not-yet-built artifact 404s rather than vanishing.
/// Release assets that MUST stay on Pages no matter how big they are, because
/// something outside this file fetches them by their `azul.rs/ui/release/<V>/`
/// URL and would break if the link moved to the GitHub Release:
///
/// * `libazul.so`   — api.json install steps (×34 `curl`s)
/// * `libazul.dylib` — api.json (×34) **and** the Homebrew formula's `url` + `sha256`
///   (`build_registry_mirrors.sh` `build_homebrew`)
/// * `libazul.x86_64.dylib` — the same formula's `on_intel` block
/// * `azul.dll`     — api.json (×43) **and** the Chocolatey package's `chocolateyInstall.ps1`
///   `-Url64bit` + `-Checksum64` (`build_choco`)
/// * `azul.i686.dll` — api.json (×1)
/// * `azul.dll.lib` — api.json (×10); this is the ~4 MB *import* lib, not the ~300 MB static
///   `azul.lib`
///
/// Moving any of these trades a size problem for a dead-link problem. If one
/// ever has to move, update every reference above in the same commit.
const PAGES_PINNED: &[&str] = &[
    "libazul.so",
    "libazul.dylib",
    "libazul.x86_64.dylib",
    "azul.dll",
    "azul.i686.dll",
    "azul.dll.lib",
];

/// Single-file bindings that live on the GitHub Release only.
///
/// The install steps fetch the first eleven with `curl -LO` from the Release. Nothing fetches the rest:
/// the per-language archive holds them, and the guides build from the archive.
/// Every name here is one file in the top level of `release/{version}/`.
/// The LARGE collector of rust.yml names the same files.
static RELEASE_ONLY_BINDINGS: &[&str] = &[
    "azul.js",
    "Azul.kt",
    "azul.pas",
    "azul.d",
    "azul.bi",
    "azul.rkt",
    "azul.nim",
    "azul.cpy",
    "azul.a68",
    "azul.reds",
    "azul.rb",
    "Azul.php",
    "azul.lisp",
    "azul_cffi.lua",
    "azul.zig",
    "Azul.st",
    "azul.ads",
    "azul.adb",
    "Azul.bas",
    "Azul.pm",
];

/// The archives of the bindings: `bindings-<version>.tar.gz` holds every binding, and
/// `azul-<key>-<version>.tar.gz` holds one language. `azul-java.zip` is the Java sources.
/// The `azul` crate (`azul-rust-<version>.tar.gz`) stays on Pages: a cargo route reads it there.
fn is_binding_archive(basename: &str) -> bool {
    let tarball = basename.ends_with(".tar.gz");
    (tarball && basename.starts_with("bindings-"))
        || (tarball && basename.starts_with("azul-") && !basename.starts_with("azul-rust-"))
        || basename == "azul-java.zip"
}

/// Is `filename` a LARGE asset that must be hosted on the GitHub Release rather
/// than bundled into the GitHub Pages site?
///
/// GitHub Pages caps an artifact at 1 GB; a GitHub Release takes 2 GB *per
/// asset*. Measured on the deployed 0.2.0 tree, `release/0.2.0/` was 2.9 GB
/// after the old trim and the artifact uploaded at 1.67 GB — over the limit,
/// warned about, and deployed anyway. What is actually big is every
/// *uncompressed build output*: `azul.rust9x.lib` 886 MiB, `azul.lib` 297 MiB,
/// `azul.i686.lib` 98 MiB, the six cross-arch `libazul.linux-*.so` 213 MiB, the
/// python extensions 110 MiB, the `*dbg*` libs 95 MiB, the four Android `.apk`
/// 141 MiB, `examples.zip` 115 MiB, `guide.pdf` 34 MiB.
///
/// So LARGE = any build output of that class, *unless* it is [`PAGES_PINNED`]:
/// static libs (`.a`, `.lib`), shared libs and extensions (`.so`, `.dylib`,
/// `.dll`, `.pyd`), system packages (`.deb`, `.rpm`), plus `examples.zip` and
/// `guide.pdf` by name.
///
/// The archives of the bindings and the single-file bindings are LARGE too
/// ([`is_binding_archive`], [`RELEASE_ONLY_BINDINGS`]).
///
/// Everything else stays SMALL and on Pages: the pinned libs above, the C/C++
/// headers, `api.json`, the `azul` crate, the bindings that sit in a sub directory,
/// the `LICENSE-*.txt` files, `statistics/`, `coverage/`.
///
/// `demos/<file>` and `mobile-apps/<file>` are LARGE as well, but nothing is stored under those
/// paths any more: they are only the NAMES the Demos section of the release page builds its links
/// from (`demo_apps::asset_path`). They route to the release asset `<release_name>` that the publish
/// job of demos.yml uploads (scripts/demo_publish.py), so the collector of rust.yml does not handle
/// them.
///
/// For everything else this MUST stay in sync with the collector in rust.yml's "Host LARGE assets
/// on the GitHub Release" step — this function decides where the link points, that step decides
/// where the file ends up, and a disagreement is a 404.
pub(crate) fn is_large(filename: &str) -> bool {
    let basename = filename.rsplit('/').next().unwrap_or(filename);

    // The `.a` rule predates the `mobile/` guard below and the deploy uploads
    // mobile static libs under a per-label name, so keep it first and unchanged.
    if filename.ends_with(".a") {
        return true;
    }
    // `mobile/<label>/` keeps its link stubs on Pages. The trim step uploads its libraries
    // under their own names (`libazul-<label>.a.tar.gz`, `libazul-<label>.so|dylib`, see
    // MOBILE_BUILDS), so the shared-library rules below must not name them again.
    if filename.starts_with("mobile/") {
        return false;
    }
    if PAGES_PINNED.contains(&basename) {
        return false;
    }

    // The generated single-file bindings for the .NET and PowerShell surfaces
    // are 11 MB and 13 MB of text: bigger than most of the binaries, and pure
    // downloads — nothing on the site reads them. They belong on the Release
    // with the rest of the large build output (2026-09-08: the Pages artifact
    // reached 917 MB against a 900 MB gate and GitHub's 1 GB hard cap, and
    // these two are 24 MB of it).
    //
    // The binding archives and the single-file bindings follow them (2026-12-05: the Pages
    // artifact was 1.4 GB against the 1 GB cap, and these are 150 MB of it). The install
    // steps and the guides name the Release for them, and rust.yml's contracts keep it so.
    basename == "Azul.cs"
        || filename.ends_with(".psm1")
        || is_binding_archive(basename)
        || (!filename.contains('/') && RELEASE_ONLY_BINDINGS.contains(&basename))
        || filename.ends_with(".lib")
        || filename.ends_with(".so")
        || filename.contains(".so.")
        || filename.ends_with(".dylib")
        || filename.ends_with(".dll")
        || filename.ends_with(".pyd")
        || filename.ends_with(".deb")
        || filename.ends_with(".rpm")
        || filename.starts_with("demos/")
        || filename.contains("/demos/")
        || filename.starts_with("mobile-apps/")
        || basename == "examples.zip"
        || basename == "guide.pdf"
}

/// LARGE assets that are uploaded to the Release as `.tar.gz` (uncompressed
/// archives that compress several times over): the static `.a` and `.lib` libs
/// and the desktop demo executables. Everything else uploads raw —
/// already-compressed packages (`.deb`/`.rpm`/`.apk`/`.zip`/`.pdf`) gain
/// nothing, and a drop-in shared library is far more useful as a direct
/// download than as a tarball.
///
/// The `.a` / `.lib` rule MUST stay in sync with the matching case in rust.yml's
/// "Host LARGE assets on the GitHub Release" step. `demos/<file>` is only the name of a desktop
/// demo (see [`is_large`]): the publish job of demos.yml uploads it as `<file>.tar.gz`
/// (`release_name` of scripts/demo_apps.py), and the phone files under `mobile-apps/` are not
/// tarred.
pub(crate) fn is_tarred(filename: &str) -> bool {
    filename.ends_with(".a")
        || filename.ends_with(".lib")
        || filename.starts_with("demos/")
        || filename.contains("/demos/")
}

/// The repository whose release `<version>` holds the large files of the site: the demos, the libraries and the bindings.
/// The address of a file comes from the one builder of the site ([`release_asset_url`]).
pub(crate) const RELEASE_REPO: &str = "fschutt/azul";

/// Build the download URL for a release asset, routing LARGE assets to the
/// GitHub Release and SMALL assets to the Pages-hosted release dir.
///
/// LARGE (see [`is_large`]) → `https://github.com/fschutt/azul/releases/download/{version}/{basename}`
/// (GitHub flattens the path, and a tarred asset gains `.tar.gz`: the name `demos/AzMaps-linux`
/// is the release asset `AzMaps-linux.tar.gz`, the name `mobile-apps/AzMaps-android-arm64.apk` the
/// asset `AzMaps-android-arm64.apk`; both are names only, nothing is stored under those paths).
/// SMALL → `/ui/release/{version}/{filename}`, from the root of whatever serves the page.
pub(crate) fn asset_url(version: &str, filename: &str) -> String {
    if is_large(filename) {
        // GitHub Release assets are flat — strip any `demos/` path prefix so the
        // link matches the uploaded asset name. Tarred assets (.a, demos) get a
        // `.tar.gz` suffix to match what was uploaded.
        let basename = filename.rsplit('/').next().unwrap_or(filename);
        let suffix = if is_tarred(filename) { ".tar.gz" } else { "" };
        release_asset_url(RELEASE_REPO, version, &format!("{basename}{suffix}"))
    } else {
        format!("{UI_PATH}/release/{version}/{filename}")
    }
}

fn release_link_li(version: &str, filename: &str, description: &str) -> String {
    let url = asset_url(version, filename);
    // The description already names the artifact; don't repeat the filename.
    format!(
        "<li><a href='{url}'>{description}</a></li>",
        url = url,
        description = description
    )
}

/// A generic `.docs-card` download/link tile (azul-docs.css): title + optional
/// plain-prose subtitle line.
fn card(url: &str, title: &str, sub: &str) -> String {
    let sub_html = if sub.is_empty() {
        String::new()
    } else {
        format!("<p>{sub}</p>", sub = sub)
    };
    format!(
        "<a class='docs-card' href='{url}'><h4>{title}</h4>{sub_html}</a>",
        url = url,
        title = title,
        sub_html = sub_html
    )
}

/// A `.docs-card` tile with a monospaced filename line (docs-release.css
/// `.docs-card-file`).
fn file_card(url: &str, title: &str, filename: &str) -> String {
    format!(
        "<a class='docs-card' href='{url}'><h4>{title}</h4><p \
         class='docs-card-file'>{filename}</p></a>",
        url = url,
        title = title,
        filename = filename
    )
}

/// The phone builds of libazul: the directory `mobile/<label>/`, the extension of the shared
/// library and the title of the tiles. The trim step of rust.yml uploads two files per build:
/// `libazul-<label>.a.tar.gz` and `libazul-<label>.<ext>`.
static MOBILE_BUILDS: &[(&str, &str, &str)] = &[
    ("android-arm64", "so", "Android arm64-v8a"),
    ("android-x64", "so", "Android x86_64 (emulator)"),
    ("ios-arm64", "dylib", "iOS arm64 (device)"),
    ("ios-sim-arm64", "dylib", "iOS arm64 (simulator)"),
];

/// The tiles of the drop-in libraries of the phones: the static and the shared library of every build.
fn mobile_library_cards(version: &str) -> String {
    let mut cards = Vec::new();
    for (label, ext, title) in MOBILE_BUILDS {
        let static_lib = format!("libazul-{label}.a.tar.gz");
        let shared_lib = format!("libazul-{label}.{ext}");
        let static_url = release_asset_url(RELEASE_REPO, version, &static_lib);
        let shared_url = release_asset_url(RELEASE_REPO, version, &shared_lib);
        cards.push(file_card(&static_url, &format!("{title}, static library"), &static_lib));
        cards.push(file_card(&shared_url, &format!("{title}, shared library"), &shared_lib));
    }
    cards.join("\n                ")
}

/// Unconditional release-artifact tile (routes LARGE assets to the GitHub
/// Release via [`asset_url`]). Shows the artifact basename under the title.
fn release_card(version: &str, filename: &str, description: &str) -> String {
    let url = asset_url(version, filename);
    let display = filename.rsplit('/').next().unwrap_or(filename);
    file_card(&url, description, display)
}

/// Present/missing-aware release-artifact tile.
fn generate_asset_card(version: &str, asset: &AssetInfo) -> String {
    if asset.is_present {
        // Sizes are intentionally omitted: the release page is generated by the
        // skeleton job from placeholder binaries, so any size shown here would be
        // the wrong (placeholder) value.
        release_card(version, &asset.filename, &asset.description)
    } else {
        format!(
            "<div class='docs-card is-missing'><h4>{description}</h4><p \
             class='docs-card-file'>{filename} - not available</p></div>",
            description = asset.description,
            filename = asset.filename
        )
    }
}

/// Fills the places `$$name$$` of a template with the values, in ONE pass: a value is never searched for names again.
/// A place that has no value is left as it is, so a typo shows on the page.
pub(crate) fn fill_template(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 4096);
    let mut rest = template;
    while let Some(at) = rest.find("$$") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        match after.find("$$") {
            Some(end) if !after[..end].is_empty() && after[..end].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                match values.iter().find(|(name, _)| *name == &after[..end]) {
                    Some((_, value)) => out.push_str(value),
                    None => {
                        out.push_str("$$");
                        out.push_str(&after[..end]);
                        out.push_str("$$");
                    }
                }
                rest = &after[end + 2..];
            }
            _ => {
                out.push_str("$$");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn generate_release_html(version: &str, api_data: &ApiData, assets: &ReleaseAssets) -> String {
    let versiondata = api_data.get_version(version).unwrap();
    let prism_script = crate::docgen::get_prism_script();
    let releasenotes =
        comrak::markdown_to_html(&versiondata.notes.join("\r\n"), &comrak::Options::default());
    let git = &versiondata.git;
    let date = &versiondata.date;

    // Per-OS binary tiles (dll/so/dylib, import/static libs, Python
    // extensions, per-OS license text - same artifact sets as before, now
    // rendered as .docs-card download tiles).
    let card_join = "\n                ";
    let windows_assets: String = assets
        .windows
        .iter()
        .map(|a| generate_asset_card(version, a))
        .collect::<Vec<_>>()
        .join(card_join);

    let linux_assets: String = assets
        .linux
        .iter()
        .map(|a| generate_asset_card(version, a))
        .collect::<Vec<_>>()
        .join(card_join);

    let macos_assets: String = assets
        .macos
        .iter()
        .map(|a| generate_asset_card(version, a))
        .collect::<Vec<_>>()
        .join(card_join);

    // C header tile
    let c_header_link = generate_asset_card(version, &assets.c_header);

    // The debug libraries are shared libraries like any other: LARGE, so the
    // deploy uploads them to the GitHub Release and trims them from Pages.
    // These cards used to hardcode the Pages path, which the dead-link pruner
    // then (correctly) found missing and greyed out on every release.
    let debug_library_links: String = [
        ("libazuldbg.so", "Debug library (Linux)"),
        ("libazuldbg.dylib", "Debug library (macOS)"),
        ("azuldbg.dll", "Debug library (Windows)"),
    ]
    .iter()
    .map(|(filename, description)| release_card(version, filename, description))
    .collect::<Vec<_>>()
    .join(card_join);

    // C++ header tiles (same present/missing handling + URLs as the asset
    // tiles: .hpp files are SMALL assets, so asset_url yields the identical
    // {UI_PATH}/release/{version}/{filename} href as before)
    let cpp_header_links: String = assets
        .cpp_headers
        .iter()
        .map(|a| generate_asset_card(version, a))
        .collect::<Vec<_>>()
        .join(card_join);

    // Exotic / cross-arch native libraries. Rendered unconditionally from the
    // static CROSS_ARCH_ASSETS list (NOT the present-only `assets.cross_arch`)
    // so every architecture we ship is linked on this comprehensive index even
    // though the skeleton build doesn't placeholder these files. Spans x86 →
    // riscv: i686/aarch64/armv7, ppc64/s390x/riscv64 (big-endian + RISC-V),
    // Windows i686, macOS Intel, and rust9x (Win98/XP).
    // "Additional architectures" grouped by OS (Windows / macOS / Linux), each
    // as its own sub-list. Classify by filename: azul.i686.*/azul.rust9x.* are
    // Windows, *macos*/*.x86_64.dylib are macOS, the rest (linux-*) are Linux.
    fn cross_group(version: &str, want: fn(&str) -> bool) -> String {
        BinaryAsset::CROSS_ARCH_ASSETS
            .iter()
            .filter(|a| want(a.filename))
            .map(|a| release_card(version, a.filename, a.description))
            .collect::<Vec<_>>()
            .join("\n                ")
    }
    let cross_win = cross_group(version, |f| {
        f.starts_with("azul.i686.") || f.starts_with("azul.rust9x.")
    });
    let cross_mac = cross_group(version, |f| {
        f.contains("macos") || f.contains(".x86_64.dylib")
    });
    let cross_lin = cross_group(version, |f| f.contains("linux-"));
    let cross_arch_section = format!(
        "\n              <h3>Additional architectures</h3>\n              \
         <h4>Windows</h4>\n              <div class='docs-card-grid'>\n                {win}\n              </div>\n              \
         <h4>macOS</h4>\n              <div class='docs-card-grid'>\n                {mac}\n              </div>\n              \
         <h4>Linux</h4>\n              <div class='docs-card-grid'>\n                {lin}\n              </div>",
        win = cross_win, mac = cross_mac, lin = cross_lin
    );

    // API/examples tiles
    let api_json_link = generate_asset_card(version, &assets.api_json);
    let examples_zip_link = generate_asset_card(version, &assets.examples_zip);
    let mobile_library_cards = mobile_library_cards(version);

    // ---- Pre-rendered bindings (dllgen::bundles) --------------------------
    // One tile per archive the deploy wrote. The per-language tiles carry
    // the api.json display name; a dialect group (cpp) is labelled by the
    // group's display name.
    let installation = api_data.get_version(version).map(|v| &v.installation);
    let display_name = |key: &str| -> String {
        installation
            .and_then(|i| {
                i.dialects
                    .get(key)
                    .map(|d| d.display_name.clone())
                    .or_else(|| i.languages.get(key).map(|l| l.display_name.clone()))
            })
            .unwrap_or_else(|| key.to_string())
    };
    let mut bundle_links: Vec<String> = Vec::new();
    bundle_links.push(generate_asset_card(version, &assets.rust_crate));
    bundle_links.push(generate_asset_card(version, &assets.bindings_all));
    for (key, asset) in &assets.bindings {
        // Only the shipped tier (docgen::SHIPPED_LANGUAGES, what CI e2e-gates
        // on) is shown here — the rest are generated but not something we
        // actually ship.
        if !crate::docgen::is_shipped_language(key) {
            continue;
        }
        let mut labelled = asset.clone();
        labelled.description = display_name(key);
        bundle_links.push(generate_asset_card(version, &labelled));
    }
    let bundle_links = bundle_links.join("\n                ");

    // ---- Linux packages (.deb / .rpm) ----------------------------------
    // nfpm conventional filenames: deb = `name_version_arch.deb`,
    // rpm = `name-version.arch.rpm`. The amd64 packages are built by
    // build_linux_packages; per-arch (arm64/ppc64/s390x/riscv64) are
    // experimental. nfpm maps the deb arch straight through (amd64/arm64/…)
    // and maps the rpm arch (amd64→x86_64, arm64→aarch64; ppc64/s390x/riscv64
    // pass through). The deploy copies them flat into release/{version}/.
    // Grouped by package type (all .deb, then all .rpm) rather than interleaved
    // by arch, so Debian/Ubuntu users and RPM users each see one contiguous run.
    let package_links: String = [
        ("azul_{V}_amd64.deb", ".deb (x86-64)"),
        ("azul_{V}_arm64.deb", ".deb (ARM64)"),
        ("azul_{V}_ppc64.deb", ".deb (PowerPC64)"),
        ("azul_{V}_s390x.deb", ".deb (s390x)"),
        ("azul_{V}_riscv64.deb", ".deb (RISC-V 64)"),
        // nfpm emits rpms WITH the release suffix (`name-version-1.arch.rpm`);
        // linking them without `-1` 404'd all five tiles (2026-07-04 audit).
        ("azul-{V}-1.x86_64.rpm", ".rpm (x86-64)"),
        ("azul-{V}-1.aarch64.rpm", ".rpm (ARM64)"),
        ("azul-{V}-1.ppc64.rpm", ".rpm (PowerPC64)"),
        ("azul-{V}-1.s390x.rpm", ".rpm (s390x)"),
        ("azul-{V}-1.riscv64.rpm", ".rpm (RISC-V 64)"),
    ]
    .iter()
    .map(|(fname, desc)| release_card(version, &fname.replace("{V}", version), desc))
    .collect::<Vec<_>>()
    .join("\n                ");

    // ---- PDF guide -------------------------------------------------------
    // The docs_pdf job renders the guide+API PDF; the deploy lays it out at
    // release/{version}/guide.pdf.
    let pdf_link = release_card(version, "guide.pdf", "Full guide + API reference (PDF)");

    // ---- Code coverage report -------------------------------------------
    // The `coverage` CI job runs scripts/coverage.sh (grcov + llvm-tools) over
    // the azul-css/azul-core/azul-layout test suites and uploads `coverage/`
    // (an HTML report whose entry point is index.html) as the `coverage-report`
    // artifact. The deploy lays it out at release/{version}/coverage/.
    let coverage_link = release_link_li(version, "coverage", "Code coverage report");

    // ---- Statistics / CI reports ----------------------------------------
    // Reports each CI job produces, laid out under release/{version}/statistics/
    // by the deploy job (job -> uploaded artifact -> merged here). Linked
    // unconditionally (like demos/packages): a not-yet-built report 404s rather
    // than vanishing, since the skeleton build doesn't placeholder these. The
    // per-OS rows (status board, dependency tree) cover the three CI runners.
    let stats_links: String = {
        let mut v: Vec<String> = Vec::new();
        v.push(coverage_link);
        v.push(release_link_li(
            version,
            "statistics/dependency-justifications.html",
            "Dependency justifications",
        ));
        v.push(release_link_li(
            version,
            "statistics/cargo-deny.txt",
            "Supply-chain audit (cargo-deny)",
        ));
        // cargo-geiger: the CI job now pre-fetches crates then runs geiger
        // --offline (dodging the bundled-cargo `pending_ids.insert` panic on
        // this dep graph) and validates the output is a real report, else
        // ships an honest "unavailable" note — so the tile links a truthful
        // artifact again (was dropped when geiger only produced a 287-byte
        // panic stub).
        v.push(release_link_li(
            version,
            "statistics/cargo-geiger.txt",
            "Unsafe-code audit (cargo-geiger)",
        ));
        v.push(release_link_li(
            version,
            "statistics/clippy.txt",
            "Clippy lint summary",
        ));
        v.push(release_link_li(
            version,
            "statistics/sanitizers.txt",
            "Sanitizers (ASan / UBSan / TSan)",
        ));
        for (os_label, os_slug) in [
            ("Linux", "ubuntu"),
            ("macOS", "macos"),
            ("Windows", "windows"),
        ] {
            v.push(release_link_li(
                version,
                &format!("statistics/language-bindings-{os_slug}.txt"),
                &format!("Language binding status board ({os_label})"),
            ));
        }
        for (os_label, os_slug) in [
            ("Linux", "ubuntu"),
            ("macOS", "macos"),
            ("Windows", "windows"),
        ] {
            v.push(release_link_li(
                version,
                &format!("statistics/dependency-tree-{os_slug}.txt"),
                &format!("Dependency tree ({os_label})"),
            ));
        }
        v.join("\n                ")
    };

    // ---- License files ---------------------------------------------------
    // generate_license_files writes the bundled third-party license text per
    // platform into release/{version}/. The project itself is MIT-licensed.
    const LICENSE_FILES: &[(&str, &str)] = &[
        ("LICENSE-LINUX.txt", "Third-party licenses (Linux)"),
        ("LICENSE-MACOS.txt", "Third-party licenses (macOS)"),
        ("LICENSE-WINDOWS.txt", "Third-party licenses (Windows)"),
        ("LICENSE-IOS.txt", "Third-party licenses (iOS)"),
        ("LICENSE-ANDROID.txt", "Third-party licenses (Android)"),
    ];
    let license_links: String = LICENSE_FILES
        .iter()
        .map(|(fname, desc)| release_card(version, fname, desc))
        .collect::<Vec<_>>()
        .join("\n                ");

    // ---- Language bindings ----------------------------------------------
    // Per-language install instructions + a working hello-world. Each entry
    // deep-links to that language's guide page (/guide/hello-world/<lang>),
    // which carries the install steps and the counter example; the examples
    // zip below carries the full source for each. The `lang` slug matches the
    // guide page slug 1:1 (rust/python/c/cpp/csharp/java/kotlin/lua/ruby/node/ocaml).
    const BINDING_LANGS: &[(&str, &str)] = &[
        ("rust", "Rust"),
        ("python", "Python"),
        ("c", "C"),
        ("cpp", "C++"),
        ("csharp", "C# / .NET"),
        ("java", "Java"),
        ("kotlin", "Kotlin"),
        ("lua", "Lua"),
        ("ruby", "Ruby"),
        ("node", "Node.js"),
        ("ocaml", "OCaml"),
    ];
    let binding_links: String = BINDING_LANGS
        .iter()
        .map(|(lang, label)| {
            // No subtitle: every one of these said the same sentence, under
            // a card whose title is the language.
            card(&format!("{UI_PATH}/guide/hello-world/{lang}"), label, "")
        })
        .collect::<Vec<_>>()
        .join("\n                ");

    // ---- Demos — download & run -----------------------------------------
    // The columns of the demo apps, generated from scripts/demo_apps.toml (compiled in: the ONE list
    // of the apps, the same one rust.yml builds from): a column per kind of file and a link per app
    // that is built as that file. The demos are separate release assets (the publish job of demos.yml
    // uploads them under the names of scripts/demo_apps.py: <Name>-linux.tar.gz,
    // <Name>-android-arm64.apk, <Name>-ios-device.app.zip, ...). Every link is written whether or not
    // the file has been published yet (the skeleton build does not have it):
    // scripts/prune_dead_release_links.py drops the ones whose asset is missing at deploy time.
    // The hidden demos are built and published, and the page lists only the apps that the site shows.
    let demos_section =
        demo_apps::demos_section_html(version, &crate::docgen::apps::linked_manifest(), asset_url);

    // MIT license tile ahead of the bundled per-platform license texts.
    let mit_card = card(
        &format!("https://github.com/fschutt/azul/blob/{git}/LICENSE"),
        "Azul project license (MIT)",
        "",
    );

    // The fixed words of the release page are in doc/templates/release-page.template.html (the owner's text, locked by
    // scripts/docs_lock.py). The generator only fills the places named $$name$$.
    let main_html = fill_template(
        &crate::live_templates::get(
            "release-page.template.html",
            include_str!("../../templates/release-page.template.html"),
        ),
        &[
            ("UI_PATH", UI_PATH),
            ("version", version),
            ("date", date),
            ("git", git),
            ("releasenotes", &releasenotes),
            ("demos_section", &demos_section),
            ("windows_assets", &windows_assets),
            ("linux_assets", &linux_assets),
            ("macos_assets", &macos_assets),
            ("cross_arch_section", &cross_arch_section),
            ("debug_library_links", &debug_library_links),
            ("mobile_library_cards", &mobile_library_cards),
            ("c_header_link", &c_header_link),
            ("cpp_header_links", &cpp_header_links),
            ("package_links", &package_links),
            ("bundle_links", &bundle_links),
            ("binding_links", &binding_links),
            ("pdf_link", &pdf_link),
            ("api_json_link", &api_json_link),
            ("examples_zip_link", &examples_zip_link),
            ("stats_links", &stats_links),
            ("mit_card", &mit_card),
            ("license_links", &license_links),
        ],
    );

    // Self-truthing download tiles (2026-07-04 audit: 38 dead links looked
    // like normal downloads). Some artifacts are produced by OTHER CI jobs
    // and merged into the published tree after this page is generated, so
    // presence can't be known here — instead the page HEAD-probes its own
    // same-origin tile links in the browser and marks 404s with the existing
    // `is-missing` style. Cross-origin links (GitHub release assets) are
    // skipped: CORS blocks HEAD, and those large assets are CI-uploaded in
    // the same job that made this page, so they don't have the problem.
    //
    // THAT LAST SENTENCE WAS WRONG, and the exemption it justified is where
    // every dead link lived. On the live 0.2.0 page 18 of the 71 GitHub-Release
    // links 404'd — fifteen iOS demo bundles CI has never produced and all
    // three azul-writer desktop tarballs — precisely because "uploaded in the
    // same job" assumes the producer job actually produced something. Nothing
    // in the browser can check a cross-origin asset, so the check moved to
    // where it belongs: rust.yml's "Remove links to artifacts that were never
    // published" step (scripts/prune_dead_release_links.py) reconciles this
    // page against the real published asset list at deploy time and rewrites
    // the dead ones. This script stays for the same-origin Pages assets that
    // land after this page is generated.
    let linkcheck_script = r#"<script>
    document.addEventListener('DOMContentLoaded', function() {
      var cards = Array.prototype.slice.call(
        document.querySelectorAll('a.docs-card, .docs-card a, li a')
      ).filter(function(a) {
        return a.href && a.origin === location.origin &&
               a.pathname.indexOf('/release/') !== -1 &&
               !a.pathname.endsWith('/');
      });
      var queue = cards.slice(); var inflight = 0; var MAX = 6;
      function pump() {
        while (inflight < MAX && queue.length) {
          (function(a) {
            inflight++;
            fetch(a.href, { method: 'HEAD' }).then(function(r) {
              if (r.status === 404) {
                var card = a.closest('.docs-card') || a.closest('li') || a;
                card.classList.add('is-missing');
                card.title = 'Not published for this release (yet)';
              }
            }).catch(function(){}).finally(function(){ inflight--; pump(); });
          })(queue.shift());
        }
      }
      pump();
    });
    </script>"#;

    // Sticky API search rail (user request 2026-07-04): the box stays on
    // screen while scrolling; results expand next to the content column.
    let page = crate::docgen::AzlinPage {
        title: format!("Azul GUI v{version} (git {git}) - Release Notes"),
        active_nav: "releases",
        head_extra: format!(
            "{prism_script}\n{}\n{}",
            crate::docgen::get_search_init(crate::docgen::PageKind::Other),
            linkcheck_script
        ),
        page_css: Some(crate::live_templates::templates_joined!("docs-release.css", "docs-guide.css")),
        main_html,
    };
    crate::docgen::azlin_page(&page, true)
}

pub fn generate_releases_index(versions: &[String]) -> String {
    // Newest release first (api.json versions arrive sorted ascending from
    // the BTreeMap, so iterate in reverse).
    let mut version_items = String::new();
    for (i, version) in versions.iter().rev().enumerate() {
        // The list is newest-first; a "latest release" label on the first
        // entry tells the reader what the order already told them.
        let meta = "";
        // Same card as the guide index and the api picker: the version IS
        // the destination, so it is the whole card. "Downloads & release
        // notes" under it was a second link to the same page.
        let _ = meta;
        version_items.push_str(&format!(
            "<a class='guide-card-btn' href='{UI_PATH}/release/{version}'>v{version}</a>\n      ",
        ));
    }

    let main_html = format!(
        "<section class='docs-hero'>
      <div class='container'>
        <h1>Releases</h1>
      </div>
    </section>
    <section class='docs-body'>
      <div class='container'>
        <div class='guide-grid'>
          {version_items}
          </div>
      </div>
    </section>"
    );

    let page = crate::docgen::AzlinPage {
        title: "Releases - Azul GUI framework".to_string(),
        active_nav: "releases",
        head_extra: String::new(),
        page_css: Some(crate::live_templates::templates_joined!("docs-release.css", "docs-guide.css")),
        main_html,
    };
    crate::docgen::azlin_page(&page, true)
}

/// HTML body for a redirect stub: meta-refresh + JS replace + `rel=canonical`,
/// preserving any query string / hash. `target` is a site-absolute clean URL
/// (e.g. `/ui/guide/dom`).
pub(crate) fn redirect_stub_html(target: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta \
         charset=\"utf-8\">\n<title>Redirecting\u{2026}</title>\n<link rel=\"canonical\" \
         href=\"{target}\">\n<meta name=\"robots\" content=\"noindex\">\n<meta \
         http-equiv=\"refresh\" content=\"0; \
         url={target}\">\n<script>location.replace(\"{target}\" + location.search + \
         location.hash);</script>\n</head><body>\n<p>This page has moved to <a \
         href=\"{target}\">{target}</a>.</p>\n</body></html>\n"
    )
}

/// Mirror the generated `/ui` page tree with root-level redirect stubs so that
/// links from before the "move docs under /ui" change (May 2026) — and bare
/// `.html` URLs — keep working instead of 404ing.
///
/// For every `ui/<p>.html` we write `<root>/<p>.html` (creating parent dirs)
/// that redirects to the canonical clean URL `/ui/<p>`. A static host (GitHub
/// Pages) serves `<root>/<p>.html` for BOTH `/<p>` and `/<p>.html`, so a single
/// stub covers the old-root path in both its clean and `.html` forms. Stubs are
/// never written over a real root file (the marketing landing's `index.html`,
/// `ws.html`, `os.html`), and the top-level `index.html` is always skipped so
/// the landing page is preserved. Returns the number of stubs written.
///
/// Non-HTML assets (release binaries, CSS, images) are NOT mirrored — a stray
/// legacy link to `/release/...` can't be HTML-redirected sensibly; those are
/// fixed at the source by routing asset URLs through `UI_PATH`.
pub fn generate_redirect_stubs(root_dir: &Path, ui_dir: &Path) -> Result<usize> {
    let mut count = 0usize;
    let mut stack = vec![ui_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("html") {
                continue;
            }
            let rel = match path.strip_prefix(ui_dir) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            // Canonical clean target: drop `.html`; an `index.html` maps to its
            // directory URL.
            let target = if rel_str == "index.html" {
                "/ui/".to_string()
            } else if let Some(stem) = rel_str.strip_suffix("/index.html") {
                format!("/ui/{stem}/")
            } else {
                format!("/ui/{}", &rel_str[..rel_str.len() - ".html".len()])
            };
            let dest = root_dir.join(rel);
            // Never clobber a real root file (marketing landing etc.).
            if dest.exists() {
                continue;
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&dest, redirect_stub_html(&target))?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn copy_static_assets(output_dir: &Path) -> Result<()> {
    println!("Copying static assets...");

    // Get the templates directory (relative to the doc crate root)
    let templates_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
    let fonts_source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");

    // Create assets directories
    let fonts_dir = output_dir.join("fonts");
    let images_dir = output_dir.join("images");
    fs::create_dir_all(&fonts_dir)?;
    fs::create_dir_all(&images_dir)?;

    // Copy CSS file at runtime (so edits take effect without recompiling)

    // Copy JavaScript file at runtime
    fs::copy(
        templates_dir.join("prism_code_highlighter.js"),
        output_dir.join("prism_code_highlighter.js"),
    )?;

    // Search panel assets. Embedded via include_str! so the binary stays
    // self-contained; we still write them out as separate static files so
    // the browser caches them independently of any HTML page.
    let azul_search_js = crate::live_templates::template!("azul-search.js");
    let azul_search_css = crate::live_templates::template!("azul-search.css");
    fs::write(output_dir.join("azul-search.js"), azul_search_js.as_bytes())?;
    fs::write(
        output_dir.join("azul-search.css"),
        azul_search_css.as_bytes(),
    )?;

    // TEMPORARY doc-review tool (referenced from get_common_head_tags). Lets the
    // maintainer select text on any page and attach a comment persisted in the
    // browser's IndexedDB, then export every comment as one JSON. Remove this
    // write + the <script> tag + the template file in a later release.
    let azul_review_js = crate::live_templates::template!("azul-review.js");
    fs::write(output_dir.join("azul-review.js"), azul_review_js.as_bytes())?;

    // Copy logo SVG at runtime
    fs::copy(templates_dir.join("logo.svg"), output_dir.join("logo.svg"))?;

    // The favicon every generated page links as `{base_url}/favicon.ico`: the orb of the logo in its socket, as the
    // nav strip shows it (the well, the collar, the stone, the cap of light and the glow), drawn by `favicon::ico` at
    // 16, 32 and 48 px, the sizes a browser asks for.
    fs::write(
        output_dir.join("favicon.ico"),
        crate::docgen::favicon::ico().map_err(anyhow::Error::msg)?,
    )?;

    // Copy fleur-de-lis SVG (for navigation) at runtime
    fs::copy(
        templates_dir.join("fleur-de-lis.svg"),
        images_dir.join("fleur-de-lis.svg"),
    )?;

    // Prism, vendored: core plus the 38 components the site's fences use, in
    // dependency order, concatenated into one file (see templates/prism).
    // It used to come off jsdelivr - a script tag from a third party on every
    // docs page, and an autoloader that fetched a language component from
    // that CDN the first time a page showed one.
    let prism_dir = output_dir.join("prism");
    fs::create_dir_all(&prism_dir)?;
    for f in ["prism.min.js", "prism.min.css", "LICENSE"] {
        fs::copy(templates_dir.join("prism").join(f), prism_dir.join(f))?;
    }

    // Copy the faces the site actually loads - all declared in ONE place, the
    // `@font-face` block at the top of flora.css. The three Flora faces are
    // latin-subset variable woff2 taken from the Google css2 endpoint the old
    // CDN <link> used; Red Hat Mono is the code face. Licences ride next to
    // the files in doc/fonts (SIL OFL 1.1).
    //
    for f in [
        "EBGaramond-Variable.woff2",
        "EBGaramond-Variable-Italic.woff2",
        "GrenzeGotisch-Variable.woff2",
        "Grenze-Variable.woff2",
        "Grenze-Variable-Italic.woff2",
        "RedHatMono-VariableFont_wght.ttf",
    ] {
        fs::copy(fonts_source_dir.join(f), fonts_dir.join(f))?;
    }

    // The type of the site, in the same `@font-face` block: Calmet UI (Source Serif 4 under the SIL OFL, with kerning
    // added for capital pairs by `scripts/site_style/autokern.py`) and the capitals of the initials, Capo Ecclesia (SIL OFL
    // 1.1), all 26 in one file.
    for f in ["CalmetUI-Regular.ttf", "CalmetUI-Italic.ttf", "CapoEcclesia.ttf"] {
        fs::copy(fonts_source_dir.join(f), fonts_dir.join(f))?;
    }

    // The tiles of the hero bands (stamped brocade, one per product and one per app, and the fleur-de-lis of the UI
    // framework) and the Knuth-Plass line breaker of the long texts. `scripts/site_style/make_brocade.py` draws the tiles.
    let patterns_dir = output_dir.join("patterns");
    fs::create_dir_all(&patterns_dir)?;
    for entry in fs::read_dir(templates_dir.join("patterns"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "svg") {
            if let Some(name) = path.file_name() {
                fs::copy(&path, patterns_dir.join(name))?;
            }
        }
    }
    let vendor_dir = output_dir.join("vendor");
    fs::create_dir_all(&vendor_dir)?;
    for f in ["tex-linebreak.js", "hyphens_en-us.js"] {
        fs::copy(templates_dir.join("third-party").join(f), vendor_dir.join(f))?;
    }
    fs::write(
        output_dir.join("docs-justify.js"),
        crate::live_templates::template!("docs-justify.js").as_bytes(),
    )?;

    println!("Static assets copied successfully");
    Ok(())
}

/// A program of somebody else that the deploy starts (`npx` loads it from a registry). It does not get the text of the imprint, which
/// is in the environment of the deploy.
fn outside_program(program: &str, args: &[String]) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.args(args).env_remove(crate::docgen::imprint::SECRET);
    command
}

/// Build the pagefind search index over the generated guide pages.
///
/// Drives the floating search panel on guide pages (the API search uses a
/// codegen-emitted index instead). Tries the `pagefind` binary first, then
/// `npx pagefind` so contributors who don't `cargo install pagefind` can
/// still rely on a Node toolchain.
///
/// Failures here are non-fatal: the JS adapter falls back to the API
/// search index if `/pagefind/pagefind.js` 404s, so guide pages stay
/// searchable either way.
pub fn run_pagefind(deploy_dir: &Path) -> Result<()> {
    let guide_dir = deploy_dir.join("guide");
    if !guide_dir.is_dir() {
        println!("  [INFO] No guide/ directory in deploy, skipping pagefind");
        return Ok(());
    }

    let site_arg = deploy_dir
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("deploy path is not utf-8"))?
        .to_string();

    // Pagefind args, shared between the direct binary and the npx fallback.
    // `--include-characters` keeps `_` `.` `-` as part of words so technical
    // identifiers (`fn_args`, `azul.rs`, `kebab-case`) match correctly.
    let pf_args: Vec<String> = vec![
        "--site".into(),
        site_arg,
        "--output-subdir".into(),
        "pagefind".into(),
        "--glob".into(),
        "guide/**/*.html".into(),
        "--include-characters".into(),
        "_.-".into(),
        "--quiet".into(),
    ];

    // Try the direct binary first; fall back to `npx` so contributors with
    // a Node toolchain don't need to install the binary separately.
    let mut attempts: Vec<(&str, Vec<String>)> = Vec::new();
    attempts.push(("pagefind", pf_args.clone()));
    let mut npx_args: Vec<String> = vec!["--yes".into(), "pagefind@latest".into()];
    npx_args.extend(pf_args.iter().cloned());
    attempts.push(("npx", npx_args));

    for (cmd, args) in &attempts {
        match outside_program(cmd, args).status() {
            Ok(status) if status.success() => {
                println!("  [OK] Generated pagefind index via `{}`", cmd);
                return Ok(());
            }
            Ok(status) => {
                eprintln!("  [WARN] `{}` exited {}, trying next launcher", cmd, status);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Try the next launcher silently — common case when the
                // pagefind binary isn't on PATH but Node is available.
            }
            Err(e) => {
                eprintln!("  [WARN] `{}` invocation failed: {}", cmd, e);
            }
        }
    }

    eprintln!(
        "  [INFO] pagefind not available; guide pages will fall back to the API search index. \
         Install via `cargo install pagefind` or rely on `npx pagefind`."
    );
    Ok(())
}

/// Generate NFPM configuration YAML from api.json package metadata
///
/// This function reads the package configuration from api.json and generates
/// an nfpm.yaml file that can be used to build .deb, .rpm, and .apk packages.
///
/// # Arguments
/// * `version` - The version string to use (e.g., "0.0.5")
/// * `api_data` - The parsed api.json data
/// * `output_dir` - Directory where nfpm.yaml should be written
///
/// # Returns
/// The path to the generated nfpm.yaml file, or an error if package config is missing
pub fn generate_nfpm_yaml(version: &str, api_data: &ApiData, output_dir: &Path) -> Result<PathBuf> {
    let version_data = api_data
        .get_version(version)
        .ok_or_else(|| anyhow::anyhow!("Version {} not found in api.json", version))?;

    let package = version_data
        .package
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("No package configuration found for version {}", version))?;

    let yaml = generate_nfpm_yaml_content(version, package);

    // Write the file
    fs::create_dir_all(output_dir)?;
    let output_path = output_dir.join("nfpm.yaml");
    fs::write(&output_path, &yaml)?;

    println!("Generated nfpm config: {}", output_path.display());
    Ok(output_path)
}

/// Generate NFPM YAML content from package config
fn generate_nfpm_yaml_content(version: &str, package: &crate::api::PackageConfig) -> String {
    let mut yaml = String::new();

    // Basic package info
    yaml.push_str(&format!("name: {}\n", package.name));
    yaml.push_str("arch: amd64\n");
    yaml.push_str("platform: linux\n");
    yaml.push_str(&format!("version: {}\n", version));
    if !package.maintainer.is_empty() {
        yaml.push_str(&format!("maintainer: {}\n", package.maintainer));
    }
    yaml.push_str(&format!("description: |\n  {}\n", package.description));
    yaml.push_str(&format!("homepage: {}\n", package.homepage));
    yaml.push_str(&format!("license: \"{}\"\n", package.license));
    if !package.vendor.is_empty() {
        yaml.push_str(&format!("vendor: {}\n", package.vendor));
    }
    if !package.section.is_empty() {
        yaml.push_str(&format!("section: {}\n", package.section));
    }
    if !package.priority.is_empty() {
        yaml.push_str(&format!("priority: {}\n", package.priority));
    }

    // Global dependencies (shared by deb/rpm, but rpm uses different syntax in overrides)
    // These top-level fields apply to all packagers
    if !package.linux.depends.is_empty() {
        yaml.push_str("\ndepends:\n");
        for dep in &package.linux.depends {
            yaml.push_str(&format!("  - {}\n", dep));
        }
    }

    if !package.linux.recommends.is_empty() {
        yaml.push_str("\nrecommends:\n");
        for rec in &package.linux.recommends {
            yaml.push_str(&format!("  - {}\n", rec));
        }
    }

    if !package.linux.suggests.is_empty() {
        yaml.push_str("\nsuggests:\n");
        for sug in &package.linux.suggests {
            yaml.push_str(&format!("  - {}\n", sug));
        }
    }

    // Packager settings. nfpm packs with gzip unless told otherwise.
    // xz packs the six C++ headers, 11 MB each and nearly equal, much smaller.
    yaml.push_str("\ndeb:\n  compression: xz\n");
    yaml.push_str("\nrpm:\n  compression: xz\n");
    if !package.rpm.group.is_empty() {
        yaml.push_str(&format!("  group: {}\n", package.rpm.group));
    }

    // Use overrides for packager-specific dependency names: the top-level
    // `depends` are Debian names, which rpm/pacman/apk do not know.
    let overrides: Vec<(&str, &[String])> = [
        ("rpm", package.rpm.depends.as_slice()),
        ("archlinux", package.archlinux.depends.as_slice()),
        ("apk", package.apk.depends.as_slice()),
    ]
    .into_iter()
    .filter(|(_, deps)| !deps.is_empty())
    .collect();
    if !overrides.is_empty() {
        yaml.push_str("\noverrides:\n");
        for (packager, deps) in overrides {
            yaml.push_str(&format!("  {}:\n", packager));
            yaml.push_str("    depends:\n");
            for dep in deps {
                yaml.push_str(&format!("      - {}\n", dep));
            }
        }
    }

    // Contents (files to include) - now under linux
    if !package.linux.contents.is_empty() {
        yaml.push_str("\ncontents:\n");
        for content in &package.linux.contents {
            yaml.push_str(&format!("  - src: {}\n", content.src));
            yaml.push_str(&format!("    dst: {}\n", content.dst));
            if !content.content_type.is_empty() && content.content_type != "file" {
                yaml.push_str(&format!("    type: {}\n", content.content_type));
            }
        }
    }

    yaml
}

#[cfg(test)]
#[path = "release_page_test.rs"]
mod release_page_tests;

#[cfg(test)]
#[path = "deploy_env_test.rs"]
mod deploy_env_test;

#[cfg(test)]
mod tests {
    use super::*;

    /// nfpm packs with gzip unless the yaml names another codec.
    /// The deb and the rpm ask for xz. An rpm group stays inside `rpm:`.
    #[test]
    fn nfpm_yaml_asks_for_xz_in_deb_and_rpm() {
        let package = crate::api::PackageConfig {
            name: "azul".to_string(),
            rpm: crate::api::RpmPackageConfig {
                group: "Development/Libraries".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let yaml = generate_nfpm_yaml_content("0.2.0", &package);
        assert!(yaml.contains("\ndeb:\n  compression: xz\n"), "{yaml}");
        assert!(
            yaml.contains("\nrpm:\n  compression: xz\n  group: Development/Libraries\n"),
            "{yaml}"
        );
        let plain = generate_nfpm_yaml_content("0.2.0", &crate::api::PackageConfig::default());
        assert!(plain.contains("\nrpm:\n  compression: xz\n"), "{plain}");
        assert!(!plain.contains("group:"), "{plain}");
    }

    /// The names the LARGE collector in rust.yml moves, and the names it keeps.
    /// It reads the `-name '...'` patterns of the `find` between `LARGE=()` and `UPLOADED_NAMES=()`.
    fn collector_patterns() -> (Vec<String>, Vec<String>) {
        let yml = include_str!("../../../.github/workflows/rust.yml");
        let start = yml.find("LARGE=()").expect("the LARGE collector in rust.yml");
        let end = start + yml[start..].find("UPLOADED_NAMES=()").expect("the end of the collector");
        let (mut moves, mut keeps) = (Vec::new(), Vec::new());
        for line in yml[start..end].lines() {
            let mut rest = line;
            while let Some(at) = rest.find("-name '") {
                let after = &rest[at + "-name '".len()..];
                let Some(close) = after.find('\'') else { break };
                let pattern = after[..close].to_string();
                if rest[..at].trim_end().ends_with('!') {
                    keeps.push(pattern);
                } else {
                    moves.push(pattern);
                }
                rest = &after[close + 1..];
            }
        }
        (moves, keeps)
    }

    /// A glob with `*` only, as `find -name` reads the patterns of the collector.
    fn glob(pattern: &[u8], name: &[u8]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some((b'*', rest)) => (0..=name.len()).any(|i| glob(rest, &name[i..])),
            Some((c, rest)) => name.first() == Some(c) && glob(rest, &name[1..]),
        }
    }

    /// `is_large` decides where a link points, the collector decides where the file ends up.
    /// A disagreement is a 404, so every top-level name of the release dir that either one knows
    /// must get the same answer from both.
    #[test]
    fn the_collector_of_rust_yml_and_is_large_name_the_same_files() {
        let (moves, keeps) = collector_patterns();
        assert!(moves.len() > 30 && !keeps.is_empty(), "{moves:?} {keeps:?}");
        let mut names: Vec<String> = BINDING_FILES
            .iter()
            .map(|b| b.dst)
            .filter(|dst| !dst.contains('/'))
            .map(String::from)
            .collect();
        names.extend(RELEASE_ONLY_BINDINGS.iter().map(|n| n.to_string()));
        names.extend(PAGES_PINNED.iter().map(|n| n.to_string()));
        for fixed in [
            "azul.h", "azul11.hpp", "api.json", "examples.zip", "guide.pdf", "Azul.cs", "Azul.psm1",
            "libazul.linux.a", "azul.cpython.so", "azul.lib", "azul_0.2.0_amd64.deb",
            "azul-0.2.0-1.x86_64.rpm", "azul-0.2.0.crate", "azul-rust-0.2.0.tar.gz",
            "bindings-0.2.0.tar.gz", "azul-java.zip", "azul-cpp-0.2.0.tar.gz",
            "azul-haskell-0.2.0.tar.gz", "azul-powershell-0.2.0.tar.gz", "hello-world.cs",
            "azul.lua", "azul.gemspec", "shard.yml",
        ] {
            names.push(fixed.to_string());
        }
        for name in &names {
            let moved = moves.iter().any(|p| glob(p.as_bytes(), name.as_bytes()))
                && !keeps.iter().any(|p| glob(p.as_bytes(), name.as_bytes()));
            assert_eq!(
                moved,
                is_large(name),
                "{name}: the collector in rust.yml and is_large() disagree"
            );
        }
    }

    /// The release page links the static and the shared library of every phone build,
    /// and the names are the ones the trim step of rust.yml uploads.
    #[test]
    fn the_release_page_links_both_libraries_of_every_phone_build() {
        let cards = mobile_library_cards("0.2.0");
        let base = "https://github.com/fschutt/azul/releases/download/0.2.0";
        for name in [
            "libazul-android-arm64.a.tar.gz",
            "libazul-android-arm64.so",
            "libazul-android-x64.a.tar.gz",
            "libazul-android-x64.so",
            "libazul-ios-arm64.a.tar.gz",
            "libazul-ios-arm64.dylib",
            "libazul-ios-sim-arm64.a.tar.gz",
            "libazul-ios-sim-arm64.dylib",
        ] {
            assert!(cards.contains(&format!("href='{base}/{name}'")), "{name}\n{cards}");
        }
        let yml = include_str!("../../../.github/workflows/rust.yml");
        assert!(yml.contains("libazul-${label}.${ext}"), "the trim step uploads libazul-<label>.<ext>");
        assert!(yml.contains("libazul-${label}.a.tar.gz"), "the trim step uploads libazul-<label>.a.tar.gz");
    }

    /// The archives of the bindings go to the Release, the `azul` crate stays on Pages.
    #[test]
    fn the_binding_archives_link_to_the_release_and_the_crate_to_pages() {
        let base = "https://github.com/fschutt/azul/releases/download/0.2.0";
        for name in [
            "bindings-0.2.0.tar.gz",
            "azul-java.zip",
            "azul-cpp-0.2.0.tar.gz",
            "azul-go-0.2.0.tar.gz",
            "azul.js",
            "Azul.kt",
            "Azul.php",
        ] {
            assert_eq!(asset_url("0.2.0", name), format!("{base}/{name}"));
        }
        for name in ["azul-rust-0.2.0.tar.gz", "azul-0.2.0.crate", "azul.lua", "azul.h", "api.json"] {
            assert_eq!(asset_url("0.2.0", name), format!("{UI_PATH}/release/0.2.0/{name}"));
        }
        // a single-file binding in a sub directory is not collected, so it stays on Pages
        assert!(!is_large("lib/azul.cr") && !is_large("azul/azul.jl"));
    }

    /// The Go package ships as a directory copied by glob — every `*.go` the
    /// generator wrote plus its `go.mod` and `azul.h` — and the hello-world's
    /// `go.mod` (with the `replace` onto `./azul-go`) is written next to it.
    /// A hand-kept file list is what shipped 5 of 7 files before.
    #[test]
    fn copy_go_package_globs_the_generated_package_and_writes_the_example_go_mod() {
        let tmp = tempfile::tempdir().unwrap();
        let codegen = tmp.path().join("codegen");
        let version_dir = tmp.path().join("release");
        fs::create_dir_all(codegen.join("go")).unwrap();
        fs::create_dir_all(&version_dir).unwrap();
        for f in ["azul.go", "callbacks.go", "callbacks_export.go", "go.mod", "go.sum"] {
            fs::write(codegen.join("go").join(f), b"x").unwrap();
        }
        // Not part of the package: a generator scratch file, and azul.h
        // (purego needs no header).
        fs::write(codegen.join("go/NOTES.txt"), b"x").unwrap();
        fs::write(codegen.join("azul.h"), b"/* header */").unwrap();

        let n = copy_go_package(&version_dir, &codegen).unwrap();
        assert_eq!(n, 7, "5 package files + the example go.mod + go.sum");
        for f in ["azul.go", "callbacks.go", "callbacks_export.go", "go.mod", "go.sum"] {
            assert!(version_dir.join("azul-go").join(f).is_file(), "{f}");
        }
        assert!(!version_dir.join("azul-go/NOTES.txt").exists());
        assert!(!version_dir.join("azul-go/azul.h").exists());
        let gomod = fs::read_to_string(version_dir.join("go.mod")).unwrap();
        assert!(gomod.contains("module hello-world\n"), "{gomod}");
        assert!(gomod.contains("require azul.rs/ui/go v0.0.0\n"), "{gomod}");
        assert!(gomod.contains("require github.com/ebitengine/purego v"), "{gomod}");
        assert!(gomod.contains("replace azul.rs/ui/go => ./azul-go\n"), "{gomod}");
        let gosum = fs::read_to_string(version_dir.join("go.sum")).unwrap();
        assert!(gosum.contains("github.com/ebitengine/purego v"), "{gosum}");
    }

    /// No codegen output → nothing written, `Ok(0)` (the caller warns).
    #[test]
    fn copy_go_package_without_codegen_output_is_a_warning_not_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let version_dir = tmp.path().join("release");
        fs::create_dir_all(&version_dir).unwrap();
        assert_eq!(copy_go_package(&version_dir, &tmp.path().join("nope")).unwrap(), 0);
        assert!(!version_dir.join("azul-go").exists());
        assert!(!version_dir.join("go.mod").exists());
    }

    /// Fortran, OCaml, Haskell, Swift and D ship every per-module file the
    /// generator wrote, by glob: the hand-kept lists still named the pre-split
    /// `azul.f90` and `azul.ml`, so both tarballs came out without a binding.
    #[test]
    fn generated_packages_ship_every_per_module_file() {
        let tmp = tempfile::tempdir().unwrap();
        let codegen = tmp.path().join("codegen");
        let version_dir = tmp.path().join("release");
        fs::create_dir_all(codegen.join("fortran")).unwrap();
        fs::create_dir_all(codegen.join("ocaml")).unwrap();
        fs::create_dir_all(codegen.join("haskell/src/Azul/Types")).unwrap();
        fs::create_dir_all(codegen.join("haskell/cbits")).unwrap();
        fs::create_dir_all(codegen.join("swift/Sources/Azul")).unwrap();
        fs::create_dir_all(codegen.join("d/source/azul")).unwrap();
        fs::create_dir_all(&version_dir).unwrap();
        for f in ["dub.json", "source/azul/package.d", "source/azul/dom.d", "notes.txt"] {
            fs::write(codegen.join("d").join(f), b"x").unwrap();
        }
        for f in ["Dom.swift", "Css.swift", "README.md"] {
            fs::write(codegen.join("swift/Sources/Azul").join(f), b"x").unwrap();
        }
        for f in ["azul.cabal", "src/Azul.hs", "src/Azul/Types/Dom.hs", "cbits/azul_dom.c"] {
            fs::write(codegen.join("haskell").join(f), b"x").unwrap();
        }
        for f in ["azul.f90", "azul_types_css.f90", "azul_ffi_dom.f90", "Makefile", "sources.txt"] {
            fs::write(codegen.join("fortran").join(f), b"x").unwrap();
        }
        for f in ["azul.ml", "azul_types_dom_2.ml", "azul_loader.ml", "dune", "dune-project", "azul.opam"] {
            fs::write(codegen.join("ocaml").join(f), b"x").unwrap();
        }

        let copied: Vec<usize> = GENERATED_PACKAGES
            .iter()
            .map(|(package, sub, keep)| {
                copy_generated_package(&version_dir, &codegen, package, sub, *keep).unwrap()
            })
            .collect();
        assert_eq!(copied, [5, 6, 4, 2, 3]);
        // Swift's module sources land flat in azul-swift/ (the tarball's Azul/).
        assert!(version_dir.join("azul-swift/Dom.swift").is_file());
        assert!(!version_dir.join("azul-swift/README.md").exists());
        // The D package keeps the layout dub reads.
        assert!(version_dir.join("azul-d/dub.json").is_file());
        assert!(version_dir.join("azul-d/source/azul/package.d").is_file());
        // Haskell's package is nested: src/ modules and cbits/ shims keep their paths.
        assert!(version_dir.join("azul-haskell/azul.cabal").is_file());
        assert!(version_dir.join("azul-haskell/src/Azul/Types/Dom.hs").is_file());
        assert!(version_dir.join("azul-haskell/cbits/azul_dom.c").is_file());
        assert!(version_dir.join("azul-fortran/azul_types_css.f90").is_file());
        assert!(version_dir.join("azul-fortran/Makefile").is_file());
        assert!(version_dir.join("azul-ocaml/azul_types_dom_2.ml").is_file());
        // The complete opam project goes into the tarball.
        assert!(version_dir.join("azul-ocaml/dune").exists());
        assert!(version_dir.join("azul-ocaml/dune-project").exists());
        assert!(version_dir.join("azul-ocaml/azul.opam").exists());
        assert_eq!(
            copy_generated_package(&version_dir, &tmp.path().join("nope"), "x", "fortran", |_| true)
                .unwrap(),
            0
        );
    }

    #[test]
    fn the_folders_of_the_packages_go_and_the_archives_stay() {
        let tmp = tempfile::tempdir().unwrap();
        for file in ["azul-d/source/azul/dom.d", "azul-go/azul.go", "azul-d-0.0.0.tar.gz", "azul/azul.v", "azul.d"] {
            let path = tmp.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        }
        assert_eq!(drop_loose_packages(tmp.path()).unwrap(), 2);
        assert!(!tmp.path().join("azul-d").exists());
        assert!(!tmp.path().join("azul-go").exists());
        for file in ["azul-d-0.0.0.tar.gz", "azul/azul.v", "azul.d"] {
            assert!(tmp.path().join(file).is_file(), "{file}");
        }
        assert_eq!(drop_loose_packages(tmp.path()).unwrap(), 0);
    }

    /// One C++ driver per dialect, named after it, next to the unnamed
    /// (C++20) one — the tabs and the verify script fetch the named ones.
    #[test]
    fn every_cpp_dialect_ships_its_own_named_hello_world() {
        for d in ["03", "11", "14", "17", "20", "23"] {
            let dst = format!("hello-world-cpp{d}.cpp");
            let src = format!("cpp/cpp{d}/hello-world.cpp");
            assert!(
                BINDING_FILES.iter().any(|b| b.dst == dst && b.src == src),
                "{dst} <- {src} missing from BINDING_FILES"
            );
        }
        assert!(BINDING_FILES
            .iter()
            .any(|b| b.dst == "hello-world.cpp" && b.src == "cpp/cpp20/hello-world.cpp"));
        // The Go package is a directory now; no flat `package azul` files.
        assert!(!BINDING_FILES.iter().any(|b| b.src.starts_with("go/") && b.src != "go/main.go"));
    }
}
