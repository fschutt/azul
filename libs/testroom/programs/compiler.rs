//! A stand-in for `rustc`, for the tests of a cache of its results. It takes the words that cargo gives to a compiler and writes small files under the names
//! that rustc would give them. What it writes depends on its source, its words and the files beside it in its folder:
//!
//! | file | what it does |
//! |---|---|
//! | `count` | gets one line for each compile |
//! | `calls` | gets the words of each compile, one line for each |
//! | `sysroot` | the folder that `--print sysroot` answers with |
//! | `extra-inputs` | more files that the compile says it has read |
//! | `envdep` | the compile says it has read the variable OUT_DIR with this value |
//! | `bin-exe` | the compile says it has read the variable CARGO_BIN_EXE_tool |
//! | `nondeterministic` | each compile gives another result |
//! | `leak` | its text goes into the result |
//! | `nolist` | the test program that it makes has no list of tests |
//!
//! A source with the word FAIL does not compile. With `--test` the result is a program that lists each word of its source as a test, and writes a line into
//! the file `started` each time it is started.

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(Default)]
struct Call {
    name: String,
    kind: String,
    out: PathBuf,
    /// The end of each file name: `-C extra-filename=-abc123`.
    extra: String,
    emit: Option<String>,
    /// The file for `--emit=dep-info=FILE`: a call that only asks what the source reads.
    inputs: Option<PathBuf>,
    source: PathBuf,
    test: bool,
}

fn call_of(words: &[String]) -> Call {
    let mut call = Call::default();
    let mut before = "";
    for word in words {
        match before {
            "--crate-name" => call.name = word.clone(),
            "--crate-type" => call.kind = word.clone(),
            "--out-dir" => call.out = PathBuf::from(word),
            "-C" => {
                if let Some(extra) = word.strip_prefix("extra-filename=") {
                    call.extra = extra.to_string();
                }
            }
            _ => {}
        }
        if let Some(file) = word.strip_prefix("--emit=dep-info=") {
            call.inputs = Some(PathBuf::from(file));
        } else if let Some(emit) = word.strip_prefix("--emit=") {
            call.emit = Some(emit.to_string());
        } else if word.ends_with(".rs") {
            call.source = PathBuf::from(word);
        }
        call.test |= word == "--test";
        before = word;
    }
    call
}

fn add_line(file: &Path, text: &str) -> io::Result<()> {
    fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(format!("{text}\n").as_bytes())
}

/// The text of a file without the line ends at its end, as the shell gives it.
fn text(file: &Path) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(file)?).trim_end_matches('\n').to_string())
}

fn compile(here: &Path, words: &[String]) -> io::Result<u8> {
    let mut out = io::stdout().lock();
    match words.first().map(String::as_str) {
        Some("-vV") => {
            writeln!(out, "rustc 1.80.0 (fake 2024-01-01)\nbinary: rustc\nrelease: 1.80.0\nhost: x86_64-fake-linux")?;
            return Ok(0);
        }
        Some("--print") => {
            writeln!(out, "{}", here.join("sysroot").display())?;
            return Ok(0);
        }
        _ => {}
    }
    let call = call_of(words);
    let source = call.source.display();
    if let Some(file) = &call.inputs {
        let extra = here.join("extra-inputs");
        let more = if extra.is_file() { text(&extra)? } else { String::new() };
        let mut said = if call.test { format!("x.d: {source}\n") } else { format!("x.d: {source} {more}\n# env-dep:FAKE_VAR=hello\n") };
        if here.join("envdep").is_file() {
            said += &format!("# env-dep:OUT_DIR={}\n", text(&here.join("envdep"))?);
        }
        if here.join("bin-exe").is_file() {
            said += "# env-dep:CARGO_BIN_EXE_tool=/x/tool\n";
        }
        fs::write(file, said)?;
        return Ok(0);
    }
    if call.emit.is_none() {
        return Ok(0);
    }
    let code = text(&call.source)?;
    if code.contains("FAIL") {
        eprintln!("error: it fails");
        return Ok(1);
    }
    add_line(&here.join("count"), "x")?;
    add_line(&here.join("calls"), &words.join(" "))?;
    let other = if here.join("nondeterministic").is_file() { text(&here.join("count"))?.lines().count().to_string() } else { String::new() };
    let (name, extra, to) = (&call.name, &call.extra, call.out.display());
    if call.test {
        let program = call.out.join(format!("{name}{extra}{}", env::consts::EXE_SUFFIX));
        test_program(here, &program, &code, &other)?;
        fs::write(call.out.join(format!("{name}{extra}.d")), format!("{}: {source}\n", program.display()))?;
        eprintln!("warning: fake test compile of {name}");
        return Ok(0);
    }
    let mut body = format!("{name} {code} {other}");
    if here.join("leak").is_file() {
        body += &format!(" {}", text(&here.join("leak"))?);
    }
    fs::write(call.out.join(format!("lib{name}{extra}.rlib")), format!("rlib {body}\n"))?;
    fs::write(call.out.join(format!("lib{name}{extra}.rmeta")), format!("rmeta {body}\n"))?;
    if call.kind == "proc-macro" {
        fs::write(call.out.join(format!("lib{name}{extra}.dylib")), format!("dylib {body} {to}\n"))?;
    }
    fs::write(call.out.join(format!("{name}{extra}.d")), format!("{to}/lib{name}{extra}.rlib: {source}\n"))?;
    eprintln!("warning: fake compile of {name} in {to}");
    io::stderr().write_all(&fs::read(&call.source)?)?;
    Ok(0)
}

/// A test program: `child.rs` as a stand-in, with a list of the words of the source.
fn test_program(here: &Path, program: &Path, code: &str, other: &str) -> io::Result<()> {
    let mut words = vec!["append".to_string(), here.join("started").display().to_string(), "x".to_string(), "asked".to_string(), "--list".to_string()];
    let mut say = |text: String| words.extend(["out".to_string(), text]);
    if here.join("nolist").is_file() {
        say("hello".to_string());
    } else {
        let tests: Vec<&str> = code.split_whitespace().collect();
        for test in &tests {
            say(format!("{test}: test"));
        }
        say(String::new());
        say(format!("{} tests, 0 benchmarks", tests.len()));
    }
    words.extend(["note".to_string(), format!("built from {code} {other}")]);
    // both programs are compiled into the same folder (build.rs)
    let child = Path::new(env!("OUT_DIR")).join(format!("child{}", env::consts::EXE_SUFFIX));
    let made = Command::new(child).arg("stand-in").arg(program).args(words).status()?;
    if made.success() { Ok(()) } else { Err(io::Error::other("the test program was not made")) }
}

fn main() -> ExitCode {
    let mut words = env::args();
    let program = PathBuf::from(words.next().expect("the name of this program"));
    let here = program.parent().expect("it is started with its folder");
    let words: Vec<String> = words.collect();
    match compile(here, &words) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("the stand-in for rustc: {e}");
            ExitCode::FAILURE
        }
    }
}
