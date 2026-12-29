//! A libazul that lies in the current folder is not the one that a program loads.

use std::{path::Path, time::Duration};

use azlin_run_program::{Env, NotStarted, Program, Run, Time, Why, SYSTEM};

use super::*;
use crate::codegen::v2::bug_classes::{generated, generated_tree};

#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;
use leave_out::{leave_out, Needs};

/// How the languages of the bindings ask for the current folder, and a path that starts there.
const CURRENT_FOLDER: [&str; 12] = [
    "Getwd(",
    "process.cwd",
    "Deno.cwd",
    "GetCurrentDirectory",
    "Environment.CurrentDirectory",
    "Get-Location",
    "Sys.getcwd",
    "getcwd(",
    "Dir.pwd",
    "user.dir",
    "\"./lib",
    "'./lib",
];

/// The part of a generated file that finds and loads the library.
fn loaders() -> Vec<(&'static str, String)> {
    let mut all: Vec<(&'static str, String)> = [
        ("C#", "Azul.cs"),
        ("PowerShell", "Azul.psm1"),
        ("Node", "node/azul.js"),
        ("Ruby", "azul.rb"),
        ("Perl", "Azul.pm"),
        ("Lua", "azul.lua"),
        ("PHP", "Azul.php"),
        ("Racket", "azul.rkt"),
        ("Lisp", "azul.lisp"),
        ("Nim", "azul.nim"),
        ("Julia", "azul.jl"),
        ("Kotlin", "kotlin/Azul.kt"),
    ]
    .into_iter()
    .map(|(language, file)| (language, generated(file)))
    .collect();
    for (language, folder, ending) in [("Go", "go", "go"), ("OCaml", "ocaml", "ml"), ("Java", "java", "java")] {
        let files = generated_tree(folder, &[ending]);
        all.push((language, files.into_iter().map(|(_, text)| text).collect()));
    }
    all
}

#[test]
fn no_binding_looks_for_the_library_in_the_current_folder() {
    let go_run = "if strings.HasPrefix(part, \"go-build\") {";
    for (language, text) in loaders() {
        for (number, line) in text.lines().enumerate() {
            let Some(found) = CURRENT_FOLDER.iter().find(|form| line.contains(**form)) else {
                continue;
            };
            // `go run`: the program lies in the build tool's folder, and the source is where it was started
            let before: Vec<&str> = text.lines().take(number).collect();
            let of_go_run = language == "Go" && before.last().is_some_and(|above| above.trim() == go_run);
            assert!(of_go_run, "{language}, line {}: `{found}` in `{}`", number + 1, line.trim());
        }
    }
}

/// The languages whose loader is made here give no name without a folder to macOS and Windows, which look into the current folder for it.
#[test]
fn macos_and_windows_get_no_bare_name() {
    let go: String = generated_tree("go", &["go"]).into_iter().map(|(_, text)| text).collect();
    let other_systems = go.find("candidates = append(candidates, names...)").expect("the bare names for the other systems");
    let guard = go[..other_systems].rfind("case \"windows\", \"darwin\", \"ios\":").expect("the case of the two systems");
    assert!(go[guard..other_systems].contains("return fmt.Errorf("), "nothing found is an error there");

    for file in ["Azul.cs", "Azul.psm1"] {
        let text = generated(file);
        let ends = text.find("if (windows || macos) throw new").expect("nothing found is an error there");
        let bare = text.find("NativeLibrary.TryLoad(DllName,").expect("the search of the other systems");
        assert!(ends < bare, "{file}");
    }

    let ocaml = generated("ocaml/azul_loader.ml");
    assert!(ocaml.contains("@ (if windows || macos then [] else [file])"), "{ocaml}");

    for (file, two_systems, stop, bare) in [
        ("azul.lua", "if windows or macos then", "error('azul: '", "ffi.load('azul')"),
        ("Azul.php", "if (\\PHP_OS_FAMILY === 'Darwin' || \\PHP_OS_FAMILY === 'Windows') {", "throw new", "return $file;"),
        ("azul.rb", "if windows || macos", "raise LoadError,", "found << file"),
        ("azul.lisp", "(if (or windows macos)", "(error \"azul: ", "\n            file))))"),
        ("azul.nim", "when defined(macosx) or defined(windows):", "quit(\"azul: ", "return file\n"),
        ("azul.jl", "(Sys.iswindows() || Sys.isapple())", "&& return joinpath(@__DIR__, file)", "return file\n"),
        ("azul.rkt", "(if (memq system '(macosx windows))", "(error 'azul", "(system-ffi-lib file)"),
    ] {
        let text = generated(file);
        let guard = text.find(two_systems).unwrap_or_else(|| panic!("{file}: `{two_systems}`"));
        let after = &text[guard..];
        let (ends, asks) = (after.find(stop), after.find(bare));
        assert!(ends.is_some() && ends < asks, "{file}: nothing found is an error on the two systems, and the others ask for `{bare}`");
        assert_eq!(text.matches(bare).count(), 1, "{file}: one place asks for a name without a folder");
    }

    // JNA gets the path that `AzulLibrary` has found, never the name.
    let java: String = generated_tree("java", &["java"]).into_iter().map(|(_, text)| text).collect();
    assert!(java.contains("if (!windows && !macos) return \"azul\";"), "the bare name is for the other systems");
    let kotlin = generated("kotlin/Azul.kt");
    let systems = kotlin.find("windows -> split(System.getenv(\"PATH\"))").expect("the folders of Windows");
    assert!(kotlin[systems..].find("else -> return \"azul\"").is_some(), "the bare name is for the other systems");
    for (language, text) in [("Java", java), ("Kotlin", kotlin)] {
        for named in ["Native.register(\"", "Native.load(\"", "::class.java, \"azul"] {
            assert!(!text.contains(named), "{language}: {named}");
        }
    }
}

/// The act itself, with the resolver as `azul.js` has it: somebody stands in an unpacked archive that holds a libazul for each system, and starts a
/// program that is installed elsewhere.
#[test]
fn a_library_planted_in_the_current_folder_is_not_taken() {
    let tmp = tempfile::tempdir().expect("a folder");
    let (installed, archive, named) = (tmp.path().join("installed"), tmp.path().join("holiday"), tmp.path().join("named"));
    for folder in [&installed, &archive, &named] {
        std::fs::create_dir(folder).expect("a folder");
    }
    for file in ["libazul.so", "libazul.dylib", "azul.dll"] {
        std::fs::write(archive.join(file), "planted").expect("written");
        std::fs::write(named.join(file), "wanted").expect("written");
    }
    let mut b = CodeBuilder::new("  ");
    node_dll_name(&mut b);
    let resolver = b.finish();
    let (functions, _) = resolver.split_once("const DLL_NAME =").expect("the last line of the resolver");
    let script = format!(
        "{functions}\nlet found;\ntry {{ found = _resolveDllPath(process.argv[2], JSON.parse(process.argv[3])); }} catch (e) {{ found = 'none: ' + e.message; \
         }}\nconsole.log(found);\n"
    );
    std::fs::write(installed.join("azul.js"), script).expect("written");
    let ask = |system: &str, env: &str| -> Result<String, NotStarted> {
        let words = [installed.join("azul.js").into_os_string(), system.into(), env.into()];
        let ran = Run::new(Program::on_path("node"), words, Env::ours(&[SYSTEM]), Time::AtMost(Duration::from_secs(60))).folder(&archive).run()?;
        assert!(ran.went_well(), "node {}: {}", ran.end, ran.err.text());
        Ok(ran.out.text().trim().to_string())
    };
    match ask("linux", "{}") {
        Ok(answer) => assert_eq!(answer, "libazul.so", "Linux looks for a bare name in its own folders only"),
        Err(NotStarted { why: Why::NoSuchProgram, .. }) => {
            leave_out(Needs::Node, "node is not on this machine; the tests of the text still ran");
            return;
        }
        Err(why) => panic!("{why}"),
    }
    let ask = |system: &str, env: &str| ask(system, env).expect("it started before");
    for (system, file, path) in [("darwin", "libazul.dylib", r#"{"DYLD_LIBRARY_PATH":":"}"#), ("win32", "azul.dll", r#"{"PATH":".;;"}"#)] {
        let answer = ask(system, path);
        // (a computer that has libazul installed for macOS answers with that one)
        let installed_one = Path::new(&answer).is_absolute() && !Path::new(&answer).starts_with(&archive);
        assert!(installed_one || answer.starts_with(&format!("none: azul: {file} was not found")), "{system}: {answer}");
        let wanted = format!("{{\"AZ_LIB_DIR\":{:?}}}", named.to_str().expect("a path of plain text"));
        assert_eq!(ask(system, &wanted), format!("{}/{file}", named.display()), "the folder that the person names");
    }
}
