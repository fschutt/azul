//! Gate: a library of Windows is loaded from the folder of Windows, and never by its bare name.
//!
//! Asked for `dxgi.dll`, Windows looks beside the program first. A program that a person starts from the Downloads folder then runs a `dxgi.dll` that a
//! web page put there. `azul_core::system_dll::load` asks for the file with its folder; inside the dll, `crate::desktop::system_library` gives the same
//! as a `libloading::Library`. This gate finds the two ways around them:
//!
//! - `windows-loads-by-name`: the functions of Windows that load a library, outside of the files of the list.
//! - `dll-by-name`: a file that opens libraries with `libloading` or `dlopen` and names a `.dll`, without `system_library`.
//!
//! It also reads the starts of our programs: the first act of each is `system_folder_only`, and those that are one file to download keep the import
//! list short with `own_imports!`. The list of a finished program is read by `scripts/ci/windows_imports.py`.

use azul_srcgate::{calls, code, files, idents, strings, workspace, Allow, Budget, Gate, Located, Orphans, Root, Rule};

static ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 500 },
    Root { dir: "core/src", min_files: 20 },
    Root { dir: "dll/src", min_files: 100 },
    Root { dir: "layout/src", min_files: 50 },
    Root { dir: "libs", min_files: 500 },
];

static BY_WINDOWS: &str = "windows-loads-by-name";
static BY_NAME: &str = "dll-by-name";

static OF_WINDOWS: &[&str] = &["LdrLoadDll", "LoadLibraryA", "LoadLibraryExA", "LoadLibraryExW", "LoadLibraryW", "LoadPackagedLibrary"];
static OPENS: &[&str] = &["Library::new", "Library::load_with_flags", "Library::open", "dlopen"];

static ALLOWED: &[Allow] = &[
    Allow::exactly("core/src/system_dll.rs", BY_WINDOWS, 2, "the one way: a full path into the folder of Windows"),
    Allow::exactly("dll/src/desktop/shell2/windows/dlopen.rs", BY_WINDOWS, 2, "a library that the app ships in a folder of its own, by its full path"),
    Allow::exactly("libs/localai/src/loader.rs", BY_WINDOWS, 2, "the runtime of the on-device AI, by its full path"),
];

fn loads_by_windows(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = OF_WINDOWS.iter().flat_map(|name| idents(t, name)).collect();
    lines.sort_unstable();
    lines
}

fn opens(t: &[Located]) -> bool {
    OPENS.iter().any(|path| !calls(t, path).is_empty())
}

fn dll_by_name(t: &[Located]) -> Vec<usize> {
    if !opens(t) || !idents(t, "system_library").is_empty() {
        return Vec::new();
    }
    strings(t, |text| text.trim_end_matches('\0').to_ascii_lowercase().ends_with(".dll"))
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            BY_WINDOWS,
            loads_by_windows,
            &[
                "let h = unsafe { LoadLibraryW(wide.as_ptr()) };",
                "extern \"system\" { fn LoadLibraryExA(name: *const u8, file: *mut c_void, flags: u32) -> *mut c_void; }",
                "use winapi::um::libloaderapi::LoadLibraryA;",
            ],
            &["let dxgi = azul_core::system_dll::load(\"dxgi.dll\")?;", "// LoadLibraryW looks beside the program\nlet text = \"LoadLibraryW\";"],
        ),
        Rule::new(
            BY_NAME,
            dll_by_name,
            &[
                "let lib = libloading::Library::new(\"dxgi.dll\")?;",
                "const NAMES: &[&str] = &[\"libEGL.so.1\", \"libEGL.DLL\"]; fn open(name: &str) { Library::new(name); }",
                "let lib = unsafe { Library::load_with_flags(\"hid.dll\", 0x800) };",
            ],
            &[
                "let lib = crate::desktop::system_library(\"dxgi.dll\")?;",
                "let lib = libloading::Library::new(\"libspeechd.so.2\")?;",
                "fn engine() -> &'static str { \"libcactus.dll\" }",
            ],
        ),
    ]
}

#[test]
fn a_library_of_windows_is_loaded_from_the_folder_of_windows() {
    let gate = Gate { name: "a library of Windows comes from the folder of Windows", roots: ROOTS, rules: rules(), budget: Budget(ALLOWED), orphans: Orphans::Ignore };
    gate.run();
}

/// The files that are only built for Windows open no library themselves, whatever they call it: the name can come from another file.
#[test]
fn the_files_for_windows_open_no_library_themselves() {
    let read = files(&workspace(), ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let for_windows: Vec<_> = read.iter().filter(|file| file.rel.ends_with("windows.rs") || file.rel.contains("/windows/")).collect();
    assert!(for_windows.len() > 20, "only {} files for Windows were found", for_windows.len());
    let opening: Vec<&str> = for_windows.iter().filter(|file| opens(&file.tokens())).map(|file| file.rel.as_str()).collect();
    assert!(opening.is_empty(), "they take `crate::desktop::system_library` or `azul_core::system_dll::load`: {opening:?}");
}

/// Where our programs begin: the file, the line that begins it, and what has to come before anything else.
static STARTS: &[(&str, &str, &str)] = &[
    ("libs/azci/src/main.rs", "fn main()", "azlin_system_dll::system_folder_only()"),
    ("libs/azproxy/src/main.rs", "fn main()", "azlin_system_dll::system_folder_only()"),
    ("libs/azrun/src/main.rs", "fn main()", "azlin_system_dll::system_folder_only()"),
    ("libs/app-identity/src/lib.rs", "pub fn create_app(", "system_folder_only()"),
    ("apps/bridge/src/tray_main.rs", "fn main()", "azlin_app_identity::system_folder_only()"),
];

/// The first statement after the line that begins with `begin`.
fn first_act<'a>(text: &'a str, begin: &str) -> &'a str {
    let mut lines = text.lines().map(str::trim).skip_while(|line| !line.starts_with(begin)).skip(1);
    lines.find(|line| !line.is_empty()).unwrap_or_default()
}

#[test]
fn the_first_act_of_each_program_closes_its_own_folder() {
    for (file, begin, act) in STARTS {
        let source = std::fs::read_to_string(workspace().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let text = code(&source);
        let first = first_act(&text, begin);
        assert!(first.contains(act), "{file}: `{act}` is the first act after `{begin}`, and there is `{first}`");
    }
    for file in ["libs/azci/src/main.rs", "libs/azproxy/src/main.rs", "libs/azrun/src/main.rs"] {
        let source = std::fs::read_to_string(workspace().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(code(&source).contains("azlin_system_dll::own_imports!()"), "{file}: without `own_imports!` bcrypt.dll is loaded from beside the program");
    }
    assert_eq!(first_act("fn a() {}\nfn main() {\n\n    x();\n    y();\n}\n", "fn main()"), "x();");
}
