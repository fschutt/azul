//! Gate: no value goes into a text that a shell runs.
//!
//! A program that writes `format!("rm -rf {folder}")` for a shell runs whatever stands in `folder`. A name such as `a; reboot` is enough, and a rule for
//! quotes holds only until somebody forgets it. So a value never goes into such a text, quoted or not:
//!
//! - a program is started with its arguments one by one, `azlin_run_program::Run::new(Program::on_path("git"), ["switch", branch], ...)`;
//! - a program of ours gets its data as JSON on the standard input;
//! - in a workflow a value goes into `env:`, and the text reads `"$NAME"`.
//!
//! PowerShell, AppleScript, VBScript, `cmd` and `eval` count as well.
//!
//! `shell_text.txt` beside this file has the places that are left, one line for each file: the number, and behind `|` the rows of the list `shell.md` that
//! say which value it is and what takes its place. The number only falls. A line whose reason has the word "stays" is a place that is right, for
//! example the shell that runs the command which the person typed.
//!
//! What the gate cannot see: a text that has no mark of a shell (`format!("{name} --version")`, given to a function that starts a shell somewhere
//! else), a value that gets into a text through a function of ours, and what a shell script does with its own arguments. Tests are not read.

use azul_srcgate::{files, hits, read, self_test, workspace, Hit, Kept, Orphans, Register, Root, Rule};

#[path = "shell_text_gate/marks.rs"]
mod marks;
#[path = "shell_text_gate/other.rs"]
mod other;
#[path = "shell_text_gate/rust.rs"]
mod rust;

static REGISTER: Kept = Kept {
    file: "libs/srcgate/tests/shell_text.txt",
    places,
    instead: "Start the program with its arguments one by one (libs/run-program), or give the value to a program of ours on its standard input. In a workflow \
              the value goes into `env:`. The beginning of shell_text_gate.rs has examples.",
};

/// css and doc write bindings and pages: their texts are read by people. `doc/src/mobile` prints lines for a shell, so it is read.
static ENGINE: &[Root] = &[
    Root { dir: "core/src", min_files: 20 },
    Root { dir: "dll/src", min_files: 100 },
    Root { dir: "doc/src", min_files: 5 },
    Root { dir: "layout/src", min_files: 50 },
];

/// What is not read of the files that are no Rust: the code of others, tests, and measurements that a person starts by hand.
static LEFT_OUT: &[&str] = &[
    "api/", "css/", "doc/", "examples/", "libs/azci-tools/experiments/", "libs/azci-tools/patches", "libs/azci-tools/wasmer-perf/", "libs/azci/regress/",
    "libs/localai/bench/", "tests/", "webrender/",
];
static TEST_FOLDERS: &[&str] = &["/corpus/", "/fixture/", "/fixtures/", "/test/", "/testbeds/", "/testdata/", "/tests/", "/vendor/"];

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            "puts a value into a text for a shell",
            rust::values_in_shell_text,
            &[
                "let script = format!(\"set -eu\\nrm -rf {folder}\\n\");",
                "format!(\"apt update && apt install -y {}\", names.join(\" \"))",
                "write!(out, \"printf '%s' '{name}' > /etc/name\")",
                "let mut text = String::from(\"set -eu\\n\"); text.push_str(&name);",
                "let mut text = String::from(\"set -eu\\n\"); text.push_str(&format!(\"put {}\\n\", quote(name)));",
                "let mut script = String::from(START); script.push_str(&name);",
                "let line = \"rm -rf \".to_string() + name;",
                "let line = quote(name) + \" 2>/dev/null\";",
                "steps.join(\" && \")",
                "const FETCH: &str = \"curl -fsSL @@FROM@@\"; FETCH.replace(\"@@FROM@@\", address)",
                "format!(\"cat > \\\"$TMP/file\\\" <<'{marker}'\\n{text}\\n{marker}\\n\")",
                "format!(\"$s = New-Object -ComObject WScript.Shell; $s.Run('{path}')\")",
                "format!(\"<string>/bin/sh</string>\\n<string>-c</string>\\n<string>{line}</string>\")",
                "format!(\"[Service]\\nExecStart=/bin/sh -c '{line}'\\n\")",
                "format!(\"display notification \\\"{text}\\\" with title \\\"AzCI\\\"\")",
                "format!(\"Set shell = CreateObject(\\\"WScript.Shell\\\")\\nshell.Run \\\"{path}\\\"\\n\")",
            ],
            &[
                "const SCRIPT: &str = \"set -eu\\nsystemctl restart azproxy\\n\";",
                "format!(\"set -eu\\nflock {LOCK} true\\n\")",
                "format!(\"{name} has no password yet; do it on the website\")",
                "format!(\"set {name} as ${{NAME}} in the settings\")",
                "format!(\"${price:.2}\")",
                "let mut text = String::from(\"Dear \"); text.push_str(&name);",
                "let mut text = String::from(\"set -eu\\n\"); text.push_str(\"umask 077\\n\"); text.push_str(REST);",
                "a.is_some() && b.is_some()",
                "names.join(\"; \")",
                "Run::new(Program::on_path(\"git\"), [\"switch\", branch], env, time)",
            ],
        ),
        Rule::new(
            "starts a shell with a text that was put together",
            rust::shells_with_a_made_text,
            &[
                "Command::new(\"sh\").arg(\"-c\").arg(&line)",
                "Command::new(\"/bin/bash\").args([\"-lc\", line.as_str()])",
                "let mut run = command(\"powershell\"); run.args([\"-NoProfile\", \"-Command\", &script]);",
                "Command::new(\"osascript\").args([\"-e\", &format!(\"say {word}\")])",
                "vec![\"cmd.exe\".to_string(), \"/C\".to_string(), line.to_string()]",
            ],
            &[
                "Command::new(\"sh\").args([\"-c\", \"exec \\\"$@\\\"\", \"sh\", name])",
                "Command::new(\"sh\").arg(\"-c\").arg(SCRIPT)",
                "Command::new(\"git\").args([\"-c\", setting])",
            ],
        ),
    ]
}

/// The files that are no Rust.
fn other_places() -> Vec<Hit> {
    let base = workspace();
    let files = read::tree(&base).unwrap_or_else(|wrong| panic!("{wrong}"));
    let mut found = Vec::new();
    for file in files.iter().filter(|file| !is_left_out(file)) {
        // a picture has no text, and nobody runs it
        let Ok(text) = std::fs::read_to_string(base.join(file)) else { continue };
        let Some(find) = other::finder(file, &text) else { continue };
        found.extend(find(&text).into_iter().map(|(line, text)| Hit { rel: file.clone(), line, rule: "runs a text with a value".to_string(), text }));
    }
    found
}

fn is_left_out(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    let stem = name.split('.').next().unwrap_or(name);
    let is_a_test = stem.starts_with("test_") || stem.ends_with("_test") || stem.ends_with("-test");
    is_a_test || LEFT_OUT.iter().any(|folder| file.starts_with(folder)) || TEST_FOLDERS.iter().any(|folder| file.contains(folder))
}

fn places() -> Vec<Hit> {
    let base = workspace();
    let mut found = Vec::new();
    for roots in [read::PROGRAMS, ENGINE] {
        let read = files(&base, roots, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
        found.extend(hits(&read, &rules()));
    }
    found.retain(|hit| !hit.rel.starts_with("doc/src/") || hit.rel.starts_with("doc/src/mobile/"));
    found.extend(other_places());
    found.sort_by(|a, b| (&a.rel, a.line).cmp(&(&b.rel, b.line)));
    found
}

#[test]
fn no_value_goes_into_a_text_for_a_shell_that_did_not_do_so_before() {
    self_test(&rules());
    REGISTER.check().unwrap_or_else(|wrong| panic!("\n{wrong}"));
}

#[test]
fn each_line_of_the_register_names_its_row() {
    let text = std::fs::read_to_string(workspace().join(REGISTER.file)).unwrap();
    let register = Register::parse(&text).unwrap_or_else(|wrong| panic!("{}: {wrong}", REGISTER.file));
    let names_a_row = |reason: &str| {
        let number = reason.split([',', ':', ' ']).next().and_then(|row| row.strip_prefix("SH"));
        number.is_some_and(|number| number.len() == 3 && number.chars().all(|c| c.is_ascii_digit()))
    };
    let without: Vec<&str> = register.rows().iter().filter(|row| !row.stays.as_deref().is_some_and(names_a_row)).map(|row| row.file.as_str()).collect();
    assert!(without.is_empty(), "behind `|` stands the row of shell.md, for example `| SH036`: {without:?}");
    let to_go = || register.rows().iter().filter(|row| !row.stays.as_deref().is_some_and(|reason| reason.contains("stays")));
    println!("{} places in {} files are still to go", to_go().map(|row| row.count).sum::<usize>(), to_go().count());
}

/// For each language: the name of a file, lines that are found, lines that are not.
#[test]
fn the_other_languages_have_their_cases() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            ".github/workflows/a.yml",
            &["      - run: echo \"${{ github.event.issue.title }}\"", "      - name: x\n        run: |\n          PAGE=\"${{ needs.a.outputs.page }}\"\n"],
            &[
                "      - run: echo \"$TITLE\"\n        env:\n          TITLE: ${{ github.event.issue.title }}\n",
                "      - run: cargo test --target ${{ matrix.target }}",
                "        if: ${{ inputs.all }}",
                "jobs:\n  run:\n    name: ${{ inputs.os }}\n    runs-on: ${{ inputs.os }}\n",
            ],
        ),
        (
            "a.py",
            &["subprocess.run(line, shell = True)", "os.system(line)", "run([\"bash\", \"-c\", f\"cat {name}\"])", "run(['cmd.exe', '/c', script])"],
            &["subprocess.run([\"git\", \"switch\", name])", "run([\"bash\", \"-c\", \"exec true\", name])", "# os.system(line)"],
        ),
        (
            "a.sh",
            &[
                "eval \"$line\"", "bash -c \"cd '$folder' && make\"", "ssh host \"rm -rf $folder now\"", "ssh host \"bash -s\" <<END", "cat > \"$W/hook.sh\" <<END",
                "timeout 5 sh -c \"kill $pid\"",
            ],
            &[
                "bash -c 'cd \"$1\" && make' x \"$folder\"", "ssh \"$host\" uptime", "ssh host 'bash -s' <<'END'", "cat > \"$W/page.html\" <<END", "echo \"retrieval of $x\"",
                "bash -c \"echo \\$HOME\"", "wasmer run bash --include-webc \"$FILE\" --offline",
            ],
        ),
        ("a.mjs", &["execSync(`git switch ${name}`)", "spawn(name, { shell: true })", "new Function(text)"], &["spawn(\"git\", [\"switch\", name])", "page.eval(text)"]),
        ("a.php", &["eval($code);", "echo shell_exec($line);", "eval(\"function $name() { $code }\");", "$f = create_function('$x', $code);"], &["$this->exec($x);", "function exec($x) {", "function create_function($args, $code)"]),
        ("a.ps1", &["Invoke-Expression $line", "irm $address | iex"], &["& $program $argument", "# irm x | iex"]),
    ];
    for (file, planted, clean) in cases {
        let find = other::finder(file, "").unwrap_or_else(|| panic!("no finder for {file}"));
        for text in *planted {
            assert!(!find(text).is_empty(), "{file}: misses {text:?}");
        }
        for text in *clean {
            assert!(find(text).is_empty(), "{file}: finds {text:?}");
        }
    }
    assert!(other::finder("scripts/build", "#!/usr/bin/env bash\n").is_some() && other::finder("scripts/words", "eval \"$x\"\n").is_none());
}

/// Prints a register of what is there now, with the rows of the register that is there: to begin with, or after a finder has changed.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it prints the register; start it by hand")]
fn print_the_register() {
    let text = std::fs::read_to_string(workspace().join(REGISTER.file)).unwrap_or_default();
    let register = Register::parse(&text).unwrap_or_else(|wrong| panic!("{}: {wrong}", REGISTER.file));
    let found = places();
    for same_file in found.chunk_by(|a, b| a.rel == b.rel) {
        let reason = register.rows().iter().find(|row| row.file == same_file[0].rel).and_then(|row| row.stays.as_deref()).unwrap_or("SH");
        println!("{} {} | {reason}", same_file.len(), same_file[0].rel);
        for hit in same_file {
            println!("#    {}: {}", hit.line, hit.text);
        }
    }
}

/// Writes lower numbers into the register, and takes out the files that have no such place any more. It never writes a higher number.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it changes shell_text.txt; start it by hand after a place has gone")]
fn write_the_lower_numbers() {
    REGISTER.write_the_lower_numbers();
}
