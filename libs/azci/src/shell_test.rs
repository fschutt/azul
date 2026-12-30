use super::*;

fn bash(script: &str) -> Vec<Command> {
    commands(script, Shell::Bash)
}

/// The programs started, in the order of the script, builtins left out.
fn programs(script: &str) -> Vec<String> {
    bash(script)
        .into_iter()
        .filter(|c| c.kind == Kind::Program)
        .map(|c| c.program)
        .collect()
}

fn sorted(script: &str) -> Vec<String> {
    let mut found = programs(script);
    found.sort();
    found
}

#[test]
fn one_command_has_its_arguments() {
    let found = bash("cargo build --release -p azul-dll");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].program, "cargo");
    assert_eq!(found[0].kind, Kind::Program);
    assert_eq!(found[0].args, ["build", "--release", "-p", "azul-dll"]);
    assert_eq!(found[0].text(), "cargo build --release -p azul-dll");
}

#[test]
fn every_line_is_a_command() {
    assert_eq!(programs("git fetch\ncargo build\nnpm ci\n"), ["git", "cargo", "npm"]);
}

#[test]
fn and_or_semicolon_pipe_and_background_split_commands() {
    assert_eq!(programs("a && b || c; d | e & f"), ["a", "b", "c", "d", "e", "f"]);
    assert_eq!(programs("a |& b"), ["a", "b"]);
}

#[test]
fn a_continued_line_is_one_command() {
    let found = bash("cargo build \\\n  --release \\\n  -p x");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].args, ["build", "--release", "-p", "x"]);
}

#[test]
fn a_comment_is_not_a_command() {
    assert_eq!(programs("# cargo build\nls # rm -r x\n"), ["ls"]);
}

#[test]
fn a_quoted_text_is_not_a_command() {
    assert_eq!(programs("echo 'cargo build && make'"), Vec::<String>::new());
    assert_eq!(programs("echo \"a; b | c\""), Vec::<String>::new());
    assert_eq!(programs("echo a\\;b"), Vec::<String>::new());
}

#[test]
fn a_builtin_is_not_a_program() {
    let found = bash("cd src && echo hi && export A=1 && test -f x");
    assert_eq!(found.len(), 4);
    assert!(found.iter().all(|c| c.kind == Kind::Builtin));
}

#[test]
fn an_assignment_in_front_is_skipped() {
    assert_eq!(programs("RUSTFLAGS=-Dwarnings CC=gcc cargo build"), ["cargo"]);
    assert_eq!(programs("A=1\nB+=2\nmake"), ["make"]);
}

#[test]
fn a_wrapper_names_the_program_it_starts() {
    assert_eq!(programs("sudo apt-get install -y x"), ["apt-get"]);
    assert_eq!(programs("sudo -u root make"), ["make"]);
    assert_eq!(programs("env A=1 -i cargo test"), ["cargo"]);
    assert_eq!(programs("time cargo build"), ["cargo"]);
    assert_eq!(programs("timeout 60 cargo test"), ["cargo"]);
    assert_eq!(programs("nice -n 5 cargo build"), ["cargo"]);
    assert_eq!(programs("xargs -n 1 -P 4 rustfmt"), ["rustfmt"]);
    assert_eq!(programs("sudo env DEBIAN_FRONTEND=noninteractive apt-get update"), ["apt-get"]);
}

#[test]
fn a_wrapper_alone_is_the_program() {
    assert_eq!(programs("sudo"), ["sudo"]);
}

#[test]
fn a_redirection_is_not_a_command() {
    assert_eq!(programs("> out.txt\ncargo build 2>&1 | tee log"), ["cargo", "tee"]);
    assert_eq!(programs("cargo build &> log"), ["cargo"]);
    assert_eq!(programs("2>/dev/null cargo build"), ["cargo"]);
}

#[test]
fn a_command_substitution_is_scanned() {
    assert_eq!(sorted("echo $(git rev-parse HEAD)"), ["git"]);
    assert_eq!(sorted("x=$(cargo metadata | jq .packages)"), ["cargo", "jq"]);
    assert_eq!(sorted("echo `date`"), ["date"]);
    assert_eq!(sorted("echo \"$(uname -m)\""), ["uname"]);
}

#[test]
fn a_substitution_inside_a_substitution_is_scanned() {
    assert_eq!(sorted("echo $(a $(b $(c)))"), ["a", "b", "c"]);
}

#[test]
fn arithmetic_is_not_a_command() {
    assert_eq!(programs("echo $((1 + 2))\ni=$((i+1))"), Vec::<String>::new());
    assert_eq!(programs("(( i++ ))"), Vec::<String>::new());
}

#[test]
fn the_head_of_an_arithmetic_for_loop_is_not_a_command() {
    let script = "for ((i = 0; i < ${#URLS[@]}; i++)); do\n  curl \"${URLS[$i]}\"\ndone";
    assert_eq!(programs(script), ["curl"]);
    assert_eq!(programs("for x in a b; do make $x; done"), ["make"]);
}

#[test]
fn a_variable_expansion_is_kept_in_the_words() {
    let found = bash("cargo build --target ${TARGET:-x86_64}");
    assert_eq!(found[0].args, ["build", "--target", "${TARGET:-x86_64}"]);
}

#[test]
fn a_here_document_body_is_not_scanned() {
    let script = "cat <<EOF > file\ncargo build\nrm -rf x\nEOF\nmake\n";
    assert_eq!(programs(script), ["cat", "make"]);
    let script = "cat <<'EOF'\nnpm install\nEOF\nls";
    assert_eq!(programs(script), ["cat", "ls"]);
    let script = "cat <<-EOF\n\tgit push\n\tEOF\nls";
    assert_eq!(programs(script), ["cat", "ls"]);
}

#[test]
fn a_herestring_is_not_a_here_document() {
    assert_eq!(programs("cat <<< text\nls"), ["cat", "ls"]);
}

#[test]
fn two_here_documents_on_one_line() {
    let script = "cat <<A <<B\none\nA\ntwo\nB\nmake";
    assert_eq!(programs(script), ["cat", "make"]);
}

#[test]
fn if_for_while_and_case_hold_commands() {
    let script = "if [ -f Cargo.toml ]; then\n  cargo build\nelif git status; then\n  make\nelse\n  ls\nfi";
    assert_eq!(programs(script), ["cargo", "git", "make", "ls"]);
    let script = "for d in a b c; do\n  (cd $d && cargo test)\ndone";
    assert_eq!(programs(script), ["cargo"]);
    let script = "while read line; do\n  echo $line | grep x\ndone < list";
    assert_eq!(programs(script), ["grep"]);
}

#[test]
fn a_case_pattern_is_not_a_command() {
    let script = "case $OS in\n  linux)\n    apt-get update\n    ;;\n  mac*)\n    brew install x\n    ;;\n  *)\n    echo no\n    ;;\nesac\nmake";
    assert_eq!(programs(script), ["apt-get", "brew", "make"]);
    let script = "case $x in a) foo ;; b) bar ;; esac";
    assert_eq!(programs(script), ["foo", "bar"]);
}

#[test]
fn a_function_body_counts_and_its_name_does_not() {
    let script = "build() {\n  cargo build\n}\nbuild";
    let found = programs(script);
    assert!(found.contains(&"cargo".to_string()));
    assert!(!found.contains(&"build()".to_string()));
}

#[test]
fn a_call_of_a_function_of_the_script_is_not_a_program() {
    let script = "need_cmd() {\n  command -v \"$1\"\n}\nfunction fail {\n  exit 1\n}\nlog () { echo \"$*\"; }\nneed_cmd curl\nfail\nlog hi\ncurl -sSf x";
    assert_eq!(sorted(script), ["curl"]);
    assert_eq!(bash("need_cmd x")[0].kind, Kind::Program);
}

#[test]
fn a_name_that_only_looks_like_a_definition_stays_a_program() {
    assert_eq!(sorted("ls -l\nfunctional x\nls"), ["functional", "ls", "ls"]);
    assert_eq!(sorted("git commit -m 'a() {'\ngit status"), ["git", "git"]);
}

#[test]
fn the_builtins_that_manage_jobs_are_part_of_the_shell() {
    assert!(programs("kill -9 $PID\nbg\nfg %1\ndisown -a\nhelp cd").is_empty());
    assert_eq!(sorted("kill $PID\nkillall x"), ["killall"]);
}

#[test]
fn a_program_made_up_at_run_time_is_dynamic() {
    let found = bash("$CMD --flag");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, Kind::Dynamic);
    assert_eq!(found[0].program, "$CMD");
    assert_eq!(bash("eval \"$X\"")[0].kind, Kind::Dynamic);
    assert_eq!(bash("\"${HOME}/bin/tool\" x")[0].kind, Kind::Dynamic);
}

#[test]
fn a_substitution_of_the_workflow_in_the_program_is_dynamic() {
    let found = bash("${{ matrix.tool }} build");
    assert_eq!(found[0].kind, Kind::Dynamic);
    // in an argument it changes nothing about the program
    let found = bash("cargo build --target ${{ matrix.target }}");
    assert_eq!(found[0].kind, Kind::Program);
    assert_eq!(found[0].args, ["build", "--target", "${{ matrix.target }}"]);
}

#[test]
fn a_script_started_by_its_path_is_a_program() {
    assert_eq!(programs("./scripts/check.sh --fast\n~/.cargo/bin/cargo build"), [
        "./scripts/check.sh",
        "~/.cargo/bin/cargo"
    ]);
}

#[test]
fn a_process_substitution_is_scanned() {
    assert_eq!(sorted("diff <(sort a) <(sort b)"), ["diff", "sort", "sort"]);
}

#[test]
fn braces_group_commands() {
    assert_eq!(programs("{ a; b; }"), ["a", "b"]);
    assert_eq!(programs("( a; b )"), ["a", "b"]);
}

#[test]
fn what_cannot_be_read_does_not_crash() {
    for script in [
        "",
        "\n\n\n",
        "'unclosed",
        "\"unclosed",
        "$(unclosed",
        "`unclosed",
        "${unclosed",
        "cat <<EOF\nnever closed",
        "case",
        "esac esac esac",
        ")))((( ;; |||",
        "\\",
        "a &&",
    ] {
        let _ = bash(script);
    }
}

#[test]
fn nesting_deeper_than_the_limit_is_cut() {
    let deep = format!("{}x{}", "$(".repeat(500), ")".repeat(500));
    assert!(bash(&deep).iter().any(|command| command.kind == Kind::Dynamic && command.program.starts_with('<')), "what is not read is told");
    let ticks = "`a`".repeat(500);
    let _ = bash(&ticks);
}

#[test]
fn a_script_that_is_too_large_is_one_dynamic_command() {
    let script = "ls\n".repeat(LARGEST_SCRIPT / 3 + 10);
    let found = bash(&script);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, Kind::Dynamic);
}

#[test]
fn the_list_of_commands_is_capped() {
    let script = "ls\n".repeat(MOST_COMMANDS + 100);
    assert!(script.len() < LARGEST_SCRIPT);
    let found = bash(&script);
    assert_eq!(found.len(), MOST_COMMANDS + 1);
    // the last one stands for the rest: whoever judges the list knows that something was not read
    assert!(found[..MOST_COMMANDS].iter().all(|command| command.kind == Kind::Program) && found[MOST_COMMANDS].kind == Kind::Dynamic);
    assert!(bash(&"ls\n".repeat(MOST_COMMANDS)).iter().all(|command| command.program == "ls"), "a list that is just full was read to its end");
    let windows = commands(&"ls\n".repeat(MOST_COMMANDS + 100), Shell::Pwsh);
    assert_eq!((windows.len(), windows[MOST_COMMANDS].kind), (MOST_COMMANDS + 1, Kind::Dynamic));
}

#[test]
fn the_shell_of_a_step_is_read() {
    assert_eq!(Shell::of(None, false), Shell::Bash);
    assert_eq!(Shell::of(None, true), Shell::Pwsh);
    assert_eq!(Shell::of(Some("bash"), true), Shell::Bash);
    assert_eq!(Shell::of(Some("bash -e {0}"), true), Shell::Bash);
    assert_eq!(Shell::of(Some("pwsh"), false), Shell::Pwsh);
    assert_eq!(Shell::of(Some("powershell"), false), Shell::Pwsh);
    assert_eq!(Shell::of(Some("cmd"), true), Shell::Interpreter("cmd"));
    assert_eq!(Shell::of(Some("python"), false), Shell::Interpreter("python"));
}

#[test]
fn another_interpreter_is_one_program() {
    let found = commands("import os\nos.system('make')", Shell::Interpreter("python"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].program, "python");
}

#[test]
fn powershell_has_programs_cmdlets_and_variables() {
    let script = "$ErrorActionPreference = 'Stop'\nWrite-Host hi\ncargo build; choco install x\n& .\\run.ps1\nif ($x) {\n}\n";
    let found = commands(script, Shell::Pwsh);
    let names: Vec<(&str, Kind)> = found.iter().map(|c| (c.program.as_str(), c.kind)).collect();
    assert!(names.contains(&("$ErrorActionPreference", Kind::Builtin)));
    assert!(names.contains(&("Write-Host", Kind::Builtin)));
    assert!(names.contains(&("cargo", Kind::Program)));
    assert!(names.contains(&("choco", Kind::Program)));
    assert!(names.contains(&(".\\run.ps1", Kind::Program)));
    assert!(!names.iter().any(|(n, _)| *n == "if"));
}

#[test]
fn a_powershell_here_string_is_not_read() {
    let script = "$x = @'\ncargo build\n'@\nmake";
    let found: Vec<String> = commands(script, Shell::Pwsh)
        .into_iter()
        .filter(|c| c.kind == Kind::Program)
        .map(|c| c.program)
        .collect();
    assert_eq!(found, ["make"]);
}

#[test]
fn the_assignments_in_front_of_a_command_are_kept() {
    let found = bash("RUSTFLAGS=-Dwarnings CARGO_INCREMENTAL=0 cargo build --release\nenv A=1 B=2 cargo test\ncargo check");
    assert_eq!(found[0].env, ["RUSTFLAGS=-Dwarnings", "CARGO_INCREMENTAL=0"]);
    assert_eq!(found[0].text(), "cargo build --release");
    assert_eq!(found[1].program, "cargo");
    assert_eq!(found[1].env, ["A=1", "B=2"]);
    assert!(found[2].env.is_empty());
}

#[test]
fn the_operators_inside_a_test_do_not_split_the_command() {
    let script = "while read -r t g m _; do\n  [[ -z \"${t:-}\" || \"${t}\" == \\#* ]] && continue\n  [[ \"$a\" != x && \"$b\" != y ]] || continue\n  if [[ ( $x == 1 || $y == 2 ) && -n $z ]]; then echo ok; fi\ndone < file";
    let found = bash(script);
    assert!(found.iter().all(|c| c.kind == Kind::Builtin), "{found:?}");
    // a test and a command after it are still two commands
    assert_eq!(programs("[[ -f a ]] && make"), ["make"]);
    assert_eq!(programs("[[ -f a || -f b ]] || exit_with_text"), ["exit_with_text"]);
}

#[test]
fn the_words_of_an_array_are_data() {
    let script = "SETS=(\n  \"std,text_layout\"\n  font_loading   # a comment with don't in it\n  \"svg xml\"\n)\nDIRS=(css/src core/src)\nfor s in \"${SETS[@]}\"; do cargo check; done";
    assert_eq!(programs(script), ["cargo"]);
    let found = bash("FLAGS=(--a --b) cargo build");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].program, "cargo");
    assert_eq!(found[0].env.len(), 1);
    // a nested substitution and a quoted parenthesis do not end the array early
    assert_eq!(programs("X=( \"a)\" $(date) b )\nmake"), ["make"]);
}

#[test]
fn timeout_with_a_variable_or_gtimeout_starts_the_next_word() {
    assert_eq!(programs("gtimeout 60 cargo test"), ["cargo"]);
    assert_eq!(programs("timeout \"$secs\" cargo test"), ["cargo"]);
}

#[test]
fn arithmetic_after_a_keyword_is_no_command() {
    let found = bash("if (( size > max )); then echo big; fi\nwhile (( n < 3 )); do n=$((n+1)); done\n(( CHECKED == 0 )) && exit 1");
    assert!(found.iter().all(|c| c.kind == Kind::Builtin), "{found:?}");
    // a subshell after a keyword is still read
    assert_eq!(programs("if (cd x && make); then true; fi"), ["make"]);
}

#[test]
fn only_the_first_variable_after_timeout_is_its_duration() {
    let found = bash("timeout \"$secs\" \"$@\"");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, Kind::Dynamic);
    assert_eq!(bash("timeout 5 cargo test")[0].program, "cargo");
}

#[test]
fn the_lines_of_the_step_cache_are_steps_of_azci_itself() {
    let restore = bash("azci cache step restore codegen --deps 'src/**' --outputs target/codegen");
    assert_eq!((restore.len(), restore[0].kind), (1, Kind::Builtin));
    assert_eq!(bash("azci cache step save codegen")[0].kind, Kind::Builtin);
    assert_eq!(programs("azci run ci:push"), ["azci"]);
}

#[test]
fn a_program_is_named_by_the_last_part_of_its_path() {
    assert_eq!(program_base("/usr/bin/cargo"), "cargo");
    assert_eq!(program_base("./tools/run.sh"), "run.sh");
    assert_eq!(program_base("cargo"), "cargo");
    assert_eq!(program_base(""), "");
    assert_eq!(program_base("dir/"), "");
}

#[test]
fn a_quoted_word_stays_one_word_for_the_shell() {
    assert_eq!(quote("echo $HOME"), "'echo $HOME'");
    assert_eq!(quote("it's"), "'it'\\''s'");
    assert_eq!(quote("a'b"), "'a'\\''b'");
    assert_eq!(quote(""), "''");
}

#[test]
fn the_quotes_around_a_word_are_taken_off() {
    assert_eq!(unquote("\"cargo\""), "cargo");
    assert_eq!(unquote("'a b'"), "a b");
    assert_eq!(unquote("plain"), "plain");
    assert_eq!(unquote("\"'x'\""), "x");
}

#[test]
fn the_script_of_a_shell_is_found_behind_its_options() {
    for line in [
        "bash x.sh",
        "bash -e x.sh a b",
        "bash -o pipefail x.sh",
        "bash -euo pipefail x.sh",
        "bash +e -oo pipefail errexit x.sh",
        "bash -O globstar +O extglob x.sh",
        "bash --rcfile y.sh x.sh",
        "bash --norc --init-file y.sh -e x.sh",
        "bash -login x.sh",
        "bash -e -- x.sh",
        "bash - 'x.sh'",
        "/bin/sh -e \"x.sh\"",
        "sudo -E dash -u x.sh",
        "bash -e x.sh > y.sh 2>&1",
        "bash 2>/dev/null x.sh",
        "bash -e < x.sh",
        "bash -s <x.sh",
        "source x.sh",
        ". x.sh -c",
    ] {
        let found = bash(line);
        assert_eq!(found.iter().map(Command::script).collect::<Vec<_>>(), [Script::File("x.sh")], "{line}");
    }
    let text = |line: &str| bash(line).last().map(|command| format!("{:?}", command.script()));
    for (line, wanted) in [
        ("bash -c 'gh x'", "gh x"),
        ("bash -ec \"gh 'x' \\\"y\\\" \\$z\" name", "gh 'x' \"y\" $z"),
        ("bash -euo pipefail -c gh\\ x", "gh x"),
        ("sh -c -e 'gh x' < y.sh", "gh x"),
        ("bash -co pipefail 'gh x'", "gh x"),
        ("bash -c \"a\\n\"", "a\\n"),
    ] {
        assert_eq!(text(line), Some(format!("{:?}", Script::Text(wanted.to_string()))), "{line}");
    }
    for line in ["curl x | sh", "curl x | bash -s -- x.sh", "bash --version", "bash -c", "bash -o", "bash <<EOF", "bash <(curl x)"] {
        assert_eq!(text(line), Some(format!("{:?}", Script::Input)), "{line}");
    }
    for line in ["cargo x.sh", "tools/sh x.sh", "echo bash x.sh", "bash() { ls; }; bash x.sh"] {
        assert_eq!(text(line), Some(format!("{:?}", Script::NoShell)), "{line}");
    }
}

#[test]
fn a_command_is_looked_for_in_the_scripts_that_a_script_starts_and_each_is_read_once() {
    let is = |command: &Command| command.program == "docker";
    let read = |file: &str| match file.trim_start_matches("./") {
        "a.sh" => Some("bash -e b.sh\n".to_string()),
        "b.sh" => Some("docker ps\n".to_string()),
        _ => None,
    };
    let found = |script: &str| any_command(script, Shell::Bash, 2, &read, &is, &mut HashMap::new());
    for script in ["docker ps", "bash b.sh", "./b.sh", "./a.sh", ". b.sh", "bash -o pipefail -c 'bash b.sh'", "bash gone.sh; bash b.sh"] {
        assert!(found(script), "{script}");
    }
    assert!(!found("bash -c 'bash a.sh'"), "that is one script too deep");
    let asked = std::cell::Cell::new(0);
    let itself = |_: &str| {
        asked.set(asked.get() + 1);
        Some("bash a.sh\n".repeat(5_000))
    };
    let mut known = HashMap::new();
    assert!(!any_command("bash a.sh\nbash ./a.sh\nbash .//a.sh\n", Shell::Bash, 2, &itself, &is, &mut known));
    assert_eq!(asked.get(), 2);
    // the next step that starts the same script has its answer already, also when that is a yes
    assert!(!any_command("bash a.sh\n", Shell::Bash, 2, &itself, &is, &mut known));
    assert_eq!(asked.get(), 2);
    let once = |file: &str| {
        asked.set(asked.get() + 1);
        read(file)
    };
    known.clear();
    for _ in 0..3 {
        assert!(any_command("bash b.sh\n", Shell::Bash, 2, &once, &is, &mut known));
    }
    assert_eq!(asked.get(), 3);
}
