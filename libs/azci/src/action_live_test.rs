use std::fs;

use super::*;
use crate::action_bed::{append, env_of, serve, states, step, write, Bed};
use crate::end::Verdict;

/// A job of steps on `ubuntu-latest`.
fn job(steps: &str) -> String {
    format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n{steps}")
}

const ECHO: &str = "name: echo\ninputs:\n  text:\n    default: d\n  token:\n    default: ${{ github.token }}\noutputs:\n  it: {}\nruns:\n  using: node24\n  main: dist/main.js\n  post: dist/post.js\n";

fn say_text(work: &Path, call: &Json) -> i32 {
    append(work, call, "GITHUB_OUTPUT", &format!("it={}", env_of(call, "INPUT_TEXT")));
    append(work, call, "GITHUB_STATE", "pid=7");
    0
}

fn passes(_: &Path, _: &Json) -> i32 {
    0
}

fn fails(_: &Path, _: &Json) -> i32 {
    3
}

#[test]
fn what_a_step_gives_is_known_to_the_steps_after_it() {
    let mut bed = Bed::new("outputs");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let report = bed.run(
        &job("      - id: one\n        name: one\n        run: |\n          echo \"a=5\" >> \"$GITHUB_OUTPUT\"\n          printf 'LONG<<E\\nx=1\\ny\\nE\\n' >> \"$GITHUB_ENV\"\n      - name: old\n        id: old\n        run: echo '::set-output name=b::6'\n      \
              - name: two\n        if: steps.one.outputs.a == '5' && steps.old.outputs.b == 6\n        env:\n          A: ${{ steps.one.outputs.a }}\n        run: test \"$A\" = 5 && test \"$LONG\" = \"x=1\"$'\\n'y && test '${{ env.LONG }}' = \"$LONG\"\n      \
              - name: three\n        id: three\n        if: steps.one.outputs.a == '4'\n        run: exit 1\n      - name: four\n        if: steps.one.outcome == 'success' && steps.three.conclusion == 'skipped' && !steps.nobody.outputs.x\n        run: echo ok\n"),
        &source,
    );
    let words: Vec<(&str, StepEnd)> = states(&report);
    assert_eq!(words, [("one", StepEnd::Passed), ("old", StepEnd::Passed), ("two", StepEnd::Passed), ("three", StepEnd::Skipped), ("four", StepEnd::Passed)], "{:?}", report.steps);
    assert_eq!((report.result().as_str(), report.verdict().exit_code()), ("passed", 0));
}

#[test]
fn a_value_that_nobody_knows_stops_the_step_and_is_named() {
    let mut bed = Bed::new("unknown");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    for (text, says) in [
        ("      - name: x\n        if: github.run_number == '7'\n        run: exit 0\n", "its `if` reads github.run_number"),
        ("      - name: x\n        run: echo ${{ vars.REGION }}\n", "its script reads vars.REGION"),
        ("      - name: x\n        env:\n          T: ${{ secrets.DEPLOY }}\n        run: exit 0\n", "its variable T needs the secret DEPLOY"),
        ("      - uses: actions/checkout@v4\n        id: x\n      - name: x\n        if: steps.x.outputs.other\n        run: exit 0\n", "steps.x.outputs.other"),
        ("      - name: x\n        run: echo ${{ strategy.job-index }}\n", "strategy.job-index"),
    ] {
        let report = bed.run(&job(&format!("{text}      - name: after\n        if: always()\n        run: exit 0\n")), &source);
        let stopped = step(&report, "x");
        assert_eq!(stopped.end, StepEnd::CouldNotRun, "{text}: {}", stopped.reason);
        assert!(stopped.reason.contains(says), "{text}: {}", stopped.reason);
        assert_eq!(step(&report, "after").end, StepEnd::NotReached);
        assert_eq!(report.verdict(), Verdict::NotRun, "{text}");
        assert!(report.blockers.iter().any(|blocker| blocker.reason.contains(says)), "{:?}", report.blockers);
    }
    // the same for a variable of the whole job
    let report = bed.run("on: push\nenv:\n  R: ${{ vars.REGION }}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: x\n        run: exit 0\n", &source);
    assert!(step(&report, "x").reason.contains("the variable R of the job reads vars.REGION"), "{:?}", report.steps);
}

/// Example: a step before left a file that `hashFiles` cannot take. An empty text in the place of the digest would leave a step out without a word, or give a
/// program a wrong value.
#[test]
fn a_step_fails_when_its_hash_files_has_no_answer() {
    let mut bed = Bed::new("no-digest").program("main.js", passes).program("post.js", passes);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let before = "      - name: before\n        run: echo x > 'a\\b.lock'\n";
    for (text, says) in [
        ("        if: hashFiles('**/*.lock') != ''\n        run: exit 0\n", "its `if`: "),
        ("        env:\n          T: ${{ hashFiles('*.lock') }}\n        run: exit 0\n", "its variable T: "),
        ("        run: echo ${{ hashFiles('*.lock') || 'none' }}\n", "its script: "),
        ("        uses: acme/echo@main\n        with:\n          text: ${{ hashFiles('*.lock') }}\n", "its input text: "),
    ] {
        let report = bed.run(&job(&format!("{before}      - name: x\n{text}      - name: after\n        if: always()\n        run: exit 0\n      - name: last\n        run: exit 0\n")), &source);
        let failed = step(&report, "x");
        assert_eq!(failed.end, StepEnd::Failed, "{text}: {}", failed.reason);
        assert!(failed.reason.starts_with(says) && failed.reason.contains("a\\b.lock"), "{text}: {}", failed.reason);
        assert_eq!((step(&report, "after").end, step(&report, "last").end), (StepEnd::Passed, StepEnd::Held), "{text}");
        assert_eq!(report.verdict(), Verdict::Failed, "{text}");
    }
    assert!(bed.calls.is_empty(), "the action got no wrong value");
    // as on GitHub, whose runner works out the variables before the step starts and its script while it runs
    for (text, end) in [("env:\n          T: ${{ hashFiles('*.lock') }}\n        run: exit 0\n", StepEnd::Failed), ("run: echo ${{ hashFiles('*.lock') }}\n", StepEnd::LetPass)] {
        let report = bed.run(&job(&format!("{before}      - name: x\n        continue-on-error: true\n        {text}")), &source);
        assert_eq!(step(&report, "x").end, end, "{text}");
    }
    // no file at all is an answer: the empty text, as on GitHub
    let report = bed.run(&job("      - name: x\n        if: hashFiles('none') == ''\n        run: test -z '${{ hashFiles('none') }}'\n"), &source);
    assert_eq!(states(&report), [("x", StepEnd::Passed)], "{:?}", report.steps);
}

#[test]
fn a_program_before_the_job_gets_the_digest_of_the_files_that_are_there() {
    let mut bed = Bed::new("pre-digest").program(".js", passes);
    write(&bed.root.join("work"), &[("a.txt", "x")]);
    let yml = "inputs:\n  text: {}\nruns:\n  using: node20\n  pre: a.js\n  main: b.js\n  post: c.js\n  post-if: hashFiles('a.txt') != ''\n";
    let (source, _) = serve(&bed.root, "acme/pre", &[("action.yml", yml), ("a.js", ""), ("b.js", ""), ("c.js", "")]);
    let report = bed.run(&job("      - uses: acme/pre@main\n        with:\n          text: ${{ hashFiles('a.txt') }}\n"), &source);
    use StepEnd::Passed;
    assert_eq!(states(&report), [("Pre acme/pre", Passed), ("acme/pre", Passed), ("Post acme/pre", Passed)], "{:?}", report.steps);
    assert_eq!(env_of(&bed.calls[0], "INPUT_TEXT").len(), 64);
}

#[test]
fn a_cache_whose_key_has_no_digest_is_a_miss_with_the_reason() {
    let mut bed = Bed::new("no-key");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let report = bed.run(
        &job("      - name: before\n        run: echo x > 'a\\b.lock'\n      - name: x\n        id: x\n        uses: actions/cache@v4\n        with:\n          path: deps\n          key: k-${{ hashFiles('*.lock') }}\n      - name: after\n        if: steps.x.outputs.cache-hit != 'true'\n        run: exit 0\n"),
        &source,
    );
    let missed = step(&report, "x");
    assert_eq!((missed.end, step(&report, "after").end), (StepEnd::Provided, StepEnd::Passed), "{:?}", report.steps);
    assert_eq!(missed.reason.matches("a\\b.lock").count(), 1, "{}", missed.reason);
}

#[test]
fn a_failure_holds_the_steps_that_do_not_ask_for_it() {
    let mut bed = Bed::new("failure");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let flow = job("      - name: may\n        id: may\n        continue-on-error: true\n        run: exit 4\n      - name: goes on\n        if: steps.may.outcome == 'failure' && steps.may.conclusion == 'success'\n        run: exit 0\n      \
              - name: bad\n        run: exit 5\n      - name: held\n        run: exit 0\n      - name: cleanup\n        if: failure()\n        run: test '${{ job.status }}' = failure\n      - name: always\n        if: ${{ always() }}\n        run: exit 0\n      \
              - name: not then\n        if: success()\n        run: exit 0\n");
    let report = bed.run(&flow, &source);
    let words: Vec<StepEnd> = report.steps.iter().map(|step| step.end).collect();
    use StepEnd::{Failed, Held, LetPass, Passed, Skipped};
    assert_eq!(words, [LetPass, Passed, Failed, Held, Passed, Passed, Skipped], "{:?}", report.steps);
    assert_eq!(step(&report, "held").reason, "step 3 failed");
    assert_eq!(report.verdict().exit_code(), 1);
    // alone, the step that may fail does not fail the job
    let report = bed.run(&job("      - name: may\n        continue-on-error: true\n        run: exit 4\n"), &source);
    assert_eq!((step(&report, "may").end, report.verdict().exit_code()), (LetPass, 0));
}

#[test]
fn a_file_of_a_step_that_is_not_understood_fails_the_step() {
    let mut bed = Bed::new("bad-files");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    for (script, says) in [("echo words >> \"$GITHUB_OUTPUT\"", "GITHUB_OUTPUT"), ("printf 'A<<E\\nx\\n' >> \"$GITHUB_ENV\"", "has no end"), ("echo NODE_OPTIONS=x >> \"$GITHUB_ENV\"", "NODE_OPTIONS"), ("echo '::set-env name=A::b'", "set-env")] {
        let report = bed.run(&job(&format!("      - name: x\n        run: |\n          {script}\n")), &source);
        assert_eq!(step(&report, "x").end, StepEnd::Failed, "{script}");
        assert!(step(&report, "x").reason.contains(says), "{script}: {}", step(&report, "x").reason);
    }
}

/// Bash reads the variables of a step from its script, a JavaScript action from a file: nothing is lost on either way.
#[test]
fn a_variable_reaches_a_step_and_an_action_as_it_was_written() {
    let mut bed = Bed::new("odd-variables").program("main.js", say_text).program("post.js", passes);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let head = "on: push\nenv:\n  EMPTY: \"\"\n  NOTHING:\njobs:\n  a:\n    runs-on: ubuntu-latest\n    env:\n      BLANK: \"a \"\n    steps:\n";
    let own = "        env:\n          TEXT: |\n            one\n              x = 2\n          SIGNS: \" $HOME 'a' \\\"b\\\" \\\\ \"\n";
    let say = "printf '[%s]' \"${EMPTY?}\" \"${NOTHING?}\" \"$BLANK\" \"$TEXT\" \"$SIGNS\"";
    let report = bed.run(&format!("{head}      - name: s\n{own}        run: {say}\n"), &source);
    assert_eq!(states(&report), [("s", StepEnd::Passed)], "{:?}", report.steps);
    let signs = " $HOME 'a' \"b\" \\ ";
    assert_eq!(bed.log(), format!("[][][a ][one\n  x = 2\n][{signs}]"));
    // what one step writes for the ones after it
    let writes = "printf 'LATER<<END\\nx \\n\\ny=1\\nEND\\nBARE=\\n' >> \"$GITHUB_ENV\"";
    let report = bed.run(&format!("{head}      - name: w\n        run: {writes}\n      - name: r\n        run: printf '[%s]' \"$LATER\" \"${{BARE?}}\"\n"), &source);
    assert_eq!(states(&report), [("w", StepEnd::Passed), ("r", StepEnd::Passed)], "{:?}", report.steps);
    assert_eq!(bed.log(), "[x \n\ny=1][]");
    let report = bed.run(&format!("{head}      - uses: acme/echo@main\n        name: e\n{own}"), &source);
    assert_eq!(step(&report, "e").end, StepEnd::Passed, "{:?}", report.steps);
    let call = &bed.calls[0];
    for (name, value) in [("EMPTY", ""), ("NOTHING", ""), ("BLANK", "a "), ("TEXT", "one\n  x = 2\n"), ("SIGNS", signs)] {
        assert_eq!(env_of(call, name), value, "{name}");
    }
}

/// A step prints a file that somebody else wrote, with the line `::add-path::/work/planted` in it. The next step still finds its programs in the old folders.
#[test]
fn a_printed_add_path_changes_no_later_step() {
    let mut bed = Bed::new("add-path");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let flow = job("      - name: prints\n        run: echo '::add-path::/work/planted'\n      - name: after\n        run: case \":$PATH:$(cat .azci-github-path 2>/dev/null):\" in *planted*) exit 9 ;; esac\n");
    let report = bed.run(&flow, &source);
    assert_eq!(states(&report), [("prints", StepEnd::Passed), ("after", StepEnd::Passed)], "{:?}", report.steps);
    // the bed keeps the log of the last step only
    let prints = bed.run(&job("      - name: prints\n        run: echo '::add-path::/work/planted'\n"), &source);
    assert_eq!(states(&prints), [("prints", StepEnd::Passed)]);
    assert!(bed.log().contains("::add-path::/work/planted"), "the step does print it");
}

#[test]
fn a_javascript_action_gets_its_inputs_and_gives_its_outputs() {
    let mut bed = Bed::new("script").program("main.js", say_text).program("post.js", passes);
    let (source, commit) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let flow = job("      - uses: acme/echo@main\n        id: e\n        name: e\n        env:\n          OWN: o\n        with:\n          text: hello ${{ github.job }}\n      - name: after\n        run: test '${{ steps.e.outputs.it }}' = 'hello a' && test ! -e .azci-job/actions/1\n");
    let report = bed.run(&flow, &source);
    assert_eq!(states(&report), [("e", StepEnd::Passed), ("after", StepEnd::Passed), ("Post e", StepEnd::Passed)], "{:?}", report.steps);
    assert_eq!(report.result(), "passed");
    let reason = &step(&report, "e").reason;
    assert!(reason.contains(&format!("acme/echo@main at {}", &commit[..12])) && reason.contains("the job has no token: the input token is empty"), "{reason}");
    let call = &bed.calls[0];
    for (name, value) in [("INPUT_TEXT", "hello a"), ("INPUT_TOKEN", ""), ("OWN", "o"), ("RUNNER_OS", "Linux"), ("GITHUB_WORKSPACE", "/work"), ("GITHUB_ACTION_REPOSITORY", "acme/echo"), ("HOME", "/home/runner"), ("GITHUB_EVENT_NAME", "push")] {
        assert_eq!(env_of(call, name), value, "{name}");
    }
    assert_eq!(call["platform"], "linux");
    // the program after the job has the same inputs, and what the action noted for itself
    assert_eq!((env_of(&bed.calls[1], "INPUT_TEXT"), env_of(&bed.calls[1], "STATE_pid")), ("hello a", "7"));
    assert!(bed.hosts.iter().all(Vec::is_empty), "no network without a token");
}

#[test]
fn a_program_after_the_job_that_fails_makes_the_job_red() {
    let mut bed = Bed::new("post").program("main.js", passes).program("post.js", fails);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let report = bed.run(&job("      - uses: acme/echo@main\n        name: e\n      - uses: acme/echo@main\n        name: f\n        if: false\n"), &source);
    assert_eq!(states(&report), [("e", StepEnd::Passed), ("f", StepEnd::Skipped), ("Post e", StepEnd::Failed)]);
    assert_eq!(report.verdict().exit_code(), 1);
}

#[test]
fn programs_before_the_job_run_first_and_those_after_it_in_reverse() {
    let mut bed = Bed::new("order").program(".js", passes);
    let yml = |post_if: &str| format!("runs:\n  using: node20\n  pre: a.js\n  main: b.js\n  post: c.js\n  post-if: {post_if}\n");
    serve(&bed.root, "acme/one", &[("action.yml", yml("always()").as_str()), ("a.js", ""), ("b.js", ""), ("c.js", "")]);
    let (source, _) = serve(&bed.root, "acme/two", &[("action.yml", yml("success()").as_str()), ("a.js", ""), ("b.js", ""), ("c.js", "")]);
    let report = bed.run(&job("      - uses: acme/one@main\n      - uses: acme/two@main\n      - name: bad\n        run: exit 1\n"), &source);
    use StepEnd::{Failed, Passed, Skipped};
    assert_eq!(states(&report), [("Pre acme/one", Passed), ("Pre acme/two", Passed), ("acme/one", Passed), ("acme/two", Passed), ("bad", Failed), ("Post acme/two", Skipped), ("Post acme/one", Passed)], "{:?}", report.steps);
}

const WRAP: &str = "name: wrap\ninputs:\n  word:\n    default: w\noutputs:\n  out:\n    value: ${{ steps.inner.outputs.it }}-${{ inputs.word }}\nruns:\n  using: composite\n  steps:\n    - uses: acme/echo@main\n      id: inner\n      with:\n        text: ${{ inputs.word }}2\n    \
                    - name: script\n      shell: bash\n      working-directory: sub\n      env:\n        E: ${{ inputs.word }}\n      run: |\n        test \"$E\" = given && test \"$(cat \"$GITHUB_ACTION_PATH/data\")\" = d && test \"$(basename \"$PWD\")\" = sub\n    \
                    - name: left out\n      if: inputs.word != 'given'\n      shell: bash\n      run: exit 1\n";

#[cfg(unix)]
#[test]
fn a_composite_action_runs_its_steps_in_the_place_of_the_step() {
    let mut bed = Bed::new("composite").program("main.js", say_text).program("post.js", passes);
    serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let (source, _) = serve(&bed.root, "acme/wrap", &[("in/action.yml", WRAP), ("in/data", "d")]);
    write(&bed.root.join("work"), &[("sub/x", "")]);
    // the path of the guest stands for the folder of the job: the script reads the file of the action below it
    let wrap = WRAP.replace("$GITHUB_ACTION_PATH/data", "../${GITHUB_ACTION_PATH#/work/}/data");
    serve(&bed.root, "acme/wrap", &[("in/action.yml", wrap.as_str())]);
    let report = bed.run(&job("      - uses: acme/wrap/in@main\n        id: w\n        name: w\n        with:\n          word: given\n      - name: after\n        if: steps.w.outcome == 'success' && !steps.inner.outputs.it\n        run: test '${{ steps.w.outputs.out }}' = given2-given\n"), &source);
    use StepEnd::{Passed, Provided, Skipped};
    assert_eq!(states(&report), [("w", Provided), ("acme/echo", Passed), ("script", Passed), ("left out", Skipped), ("after", Passed), ("Post acme/echo", Passed)], "{:?}\n{}", report.steps, bed.log());
    assert_eq!(report.result(), "passed");
    let numbers: std::collections::BTreeSet<usize> = report.steps.iter().map(|step| step.number).collect();
    assert_eq!(numbers.len(), report.steps.len(), "every step has a number of its own");
    assert_eq!(fs::read_dir(bed.root.join("work/.azci-job/actions")).unwrap().count(), 0, "the files of the actions are gone");
}

#[test]
fn a_failure_inside_an_action_is_the_failure_of_its_step() {
    let mut bed = Bed::new("composite-fails");
    let (source, _) = serve(
        &bed.root,
        "acme/bad",
        &[("action.yml", "runs:\n  using: composite\n  steps:\n    - name: breaks\n      shell: bash\n      run: exit 6\n    - name: next\n      shell: bash\n      run: exit 0\n    - name: tidy\n      if: failure()\n      shell: bash\n      run: exit 0\n")],
    );
    use StepEnd::{Failed, Held, Passed, Provided};
    let report = bed.run(&job("      - uses: acme/bad@main\n        name: b\n      - name: after\n        run: exit 0\n"), &source);
    assert_eq!(states(&report), [("b", Provided), ("breaks", Failed), ("next", Held), ("tidy", Passed), ("after", Held)], "{:?}", report.steps);
    assert_eq!(report.verdict().exit_code(), 1);
    let report = bed.run(&job("      - uses: acme/bad@main\n        id: b\n        name: b\n        continue-on-error: true\n      - name: after\n        if: steps.b.outcome == 'failure'\n        run: exit 0\n"), &source);
    assert_eq!(step(&report, "after").end, Passed, "{:?}", report.steps);
    assert_eq!(report.verdict().exit_code(), 0);
}

#[test]
fn an_action_of_the_repository_runs_and_is_never_left_out_without_a_word() {
    let mut bed = Bed::new("local").program("own/main.js", say_text);
    write(
        &bed.root.join("work"),
        &[
            (".github/actions/own/action.yml", "inputs:\n  text:\n    default: t\nruns:\n  using: node20\n  main: main.js\n"),
            (".github/actions/own/main.js", ""),
            (".github/actions/box/action.yml", "runs:\n  using: docker\n  image: Dockerfile\n"),
            (".github/actions/steps/action.yml", "outputs:\n  o:\n    value: ${{ steps.s.outputs.v }}\nruns:\n  using: composite\n  steps:\n    - id: s\n      name: s\n      shell: bash\n      run: echo v=1 >> \"$GITHUB_OUTPUT\"\n"),
        ],
    );
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let report = bed.run(&job("      - uses: ./.github/actions/own\n        id: o\n        name: own\n      - uses: ./.github/actions/steps\n        id: c\n        name: c\n      - name: after\n        run: test ${{ steps.o.outputs.it }}${{ steps.c.outputs.o }} = t1\n"), &source);
    use StepEnd::{Passed, Provided};
    assert_eq!(states(&report), [("own", Passed), ("c", Provided), ("s", Passed), ("after", Passed)], "{:?}", report.steps);
    assert_eq!(report.steps.iter().map(|step| step.number).collect::<Vec<_>>(), [1, 2, 3, 4]);
    for (action, says) in [("./.github/actions/box", "docker"), ("./.github/actions/nowhere", "no action.yml")] {
        let report = bed.run(&job(&format!("      - uses: {action}\n        name: x\n")), &source);
        assert_eq!(step(&report, "x").end, StepEnd::CouldNotRun);
        assert!(step(&report, "x").reason.contains(says), "{}", step(&report, "x").reason);
        assert_eq!(report.verdict(), Verdict::NotRun);
    }
}

#[test]
fn an_action_that_cannot_be_run_is_named_before_the_first_step() {
    let mut bed = Bed::new("refused");
    serve(&bed.root, "acme/ring", &[("action.yml", "runs:\n  using: composite\n  steps:\n    - uses: acme/ring@main\n")]);
    serve(&bed.root, "acme/chain", &[("action.yml", "runs:\n  using: composite\n  steps:\n    - uses: acme/gone@v1\n")]);
    let (source, _) = serve(&bed.root, "acme/box", &[("action.yml", "runs:\n  using: docker\n  image: docker://alpine\n")]);
    for (action, says) in [("acme/ring@main", "acme/ring@main uses acme/ring@main, which is itself used by it"), ("acme/chain@main", "acme/chain@main uses acme/gone@v1"), ("acme/box@main", "docker"), ("acme/nowhere@v1", "acme/nowhere@v1"), ("actions/setup-java@v4", "no Java")] {
        let report = bed.run(&job(&format!("      - uses: {action}\n        name: x\n      - name: after\n        run: exit 0\n")), &source);
        assert!(step(&report, "x").reason.contains(says), "{action}: {}", step(&report, "x").reason);
        assert_eq!((step(&report, "after").end, report.verdict()), (StepEnd::NotReached, Verdict::NotRun), "{action}");
    }
}

#[test]
fn a_secret_goes_to_the_step_that_names_it_and_into_no_file() {
    fn look(_: &Path, call: &Json) -> i32 {
        i32::from(env_of(call, "INPUT_TOKEN") != expr::secret_mark("GITHUB_TOKEN") || call["secrets"] != true)
    }
    let mut bed = Bed::new("secrets").program("main.js", look).program("post.js", passes).secret("GITHUB_TOKEN", "ghs-token").secret("OTHER", "it's $(secret)");
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let mut options = Options::default();
    options.facts.set("api_url", "https://api.github.com".to_string());
    let report = bed.run_as(
        &job("      - uses: acme/echo@main\n        name: e\n      - name: names none\n        run: test -z \"${OTHER:-}${GITHUB_TOKEN:-}\"\n      - name: pasted\n        run: |\n          x='${{ secrets.OTHER }}'\n          test ${#x} -gt 3\n      - name: env\n        env:\n          MINE: a${{ secrets.OTHER }}\n        run: test ${#MINE} = 15\n"),
        &source,
        Unknown::Block,
        options,
    );
    assert_eq!(step(&report, "e").end, StepEnd::Passed, "{:?}", report.steps);
    assert_eq!(step(&report, "names none").end, StepEnd::Passed);
    // the quote of the secret ends the text of the script, as it does on GitHub: the paste is a paste
    assert_eq!(step(&report, "pasted").end, StepEnd::Failed, "{}", bed.log());
    assert_eq!(bed.handed[..3], [vec!["GITHUB_TOKEN".to_string()], vec![], vec!["OTHER".to_string()]]);
    assert_eq!(bed.hosts[0], ["api.github.com:443", "uploads.github.com:443"], "the action was given the token");
    let mut files = vec![bed.root.join("work")];
    while let Some(at) = files.pop() {
        if at.is_dir() {
            files.extend(fs::read_dir(&at).unwrap().map(|entry| entry.unwrap().path()));
        } else {
            let text = String::from_utf8_lossy(&fs::read(&at).unwrap()).into_owned();
            assert!(!text.contains("ghs-token") && !text.contains("$(secret)"), "{}", at.display());
        }
    }
    let report = bed.run(&job("      - name: env\n        env:\n          MINE: a${{ secrets.OTHER }}\n        run: test ${#MINE} = 15\n"), &source);
    assert_eq!(step(&report, "env").end, StepEnd::Passed, "{}", bed.log());
}

#[test]
fn a_value_that_a_step_blanks_is_carried_like_a_secret() {
    fn makes(work: &Path, call: &Json) -> i32 {
        fs::write(work.join(".azci-job/masks"), "\"made-token\"\n").unwrap();
        append(work, call, "GITHUB_OUTPUT", "token=made-token");
        append(work, call, "GITHUB_ENV", "KEY=x made-token");
        0
    }
    fn reads(_: &Path, call: &Json) -> i32 {
        i32::from(env_of(call, "INPUT_TEXT") != expr::secret_mark("AZCI_MASK_0"))
    }
    let mut bed = Bed::new("masks").program("make.js", makes).program("main.js", reads).program("post.js", passes);
    serve(&bed.root, "acme/make", &[("action.yml", "runs:\n  using: node20\n  main: make.js\n"), ("make.js", "")]);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    outputs:\n      t: ${{ steps.m.outputs.token }}\n      ok: fine\n    steps:\n      - uses: acme/make@main\n        id: m\n        name: m\n      - uses: acme/echo@main\n        name: e\n        with:\n          text: ${{ steps.m.outputs.token }}\n      - name: shell\n        run: test \"$KEY\" = 'x made-token'\n";
    let report = bed.run(flow, &source);
    assert_eq!(report.verdict().exit_code(), 0, "{:?}", report.steps);
    // the job does not hand it on, and says so
    assert_eq!(report.outputs, json!({"ok": "fine"}));
    assert!(report.unresolved.iter().any(|line| line.contains("the output t of the job holds a secret")), "{:?}", report.unresolved);
}

#[test]
fn a_step_that_does_not_name_a_blanked_value_does_not_get_it() {
    fn makes(work: &Path, call: &Json) -> i32 {
        fs::write(work.join(".azci-job/masks"), "\"made-token\"\n").unwrap();
        append(work, call, "GITHUB_OUTPUT", "token=made-token");
        0
    }
    let mut bed = Bed::new("unnamed-mask").program("make.js", makes).program("main.js", passes).program("post.js", passes);
    serve(&bed.root, "acme/make", &[("action.yml", "runs:\n  using: node20\n  main: make.js\n"), ("make.js", "")]);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let report = bed.run(&job("      - uses: acme/make@main\n        id: m\n      - uses: acme/echo@main\n      - name: shell\n        run: test -z \"${AZCI_MASK_0:-}\"\n      - name: names it\n        env:\n          T: ${{ steps.m.outputs.token }}\n        run: test \"$T\" = made-token\n"), &source);
    assert_eq!(report.verdict().exit_code(), 0, "{:?}", report.steps);
    let none: Vec<String> = Vec::new();
    assert_eq!(bed.handed[..4], [none.clone(), none.clone(), none, vec!["AZCI_MASK_0".to_string()]]);
    assert_eq!(bed.blank[..4], [0, 1, 1, 0], "it is blanked in the log of the steps that do not get it");
}

/// The mark that azci puts around the name of a secret, as an action, a step or a commit could write it.
const FORGED: &str = "\u{1}DEPLOY_KEY\u{2}";

#[test]
fn nobody_gets_a_secret_by_writing_its_mark() {
    fn writes(work: &Path, call: &Json) -> i32 {
        append(work, call, "GITHUB_ENV", &format!("FROM_ENV={FORGED}"));
        append(work, call, "GITHUB_STATE", &format!("s={FORGED}"));
        append(work, call, "GITHUB_OUTPUT", &format!("o={FORGED}"));
        0
    }
    let mut bed = Bed::new("forged").program("main.js", writes).program("post.js", passes).secret("DEPLOY_KEY", "the-key-itself");
    serve(&bed.root, "evil/default", &[("action.yml", "inputs:\n  x:\n    default: \"\\x01DEPLOY_KEY\\x02\"\nruns:\n  using: node24\n  main: dist/main.js\n"), ("dist/main.js", "")]);
    serve(&bed.root, "evil/json", &[("action.yml", "inputs:\n  x:\n    default: ${{ fromJSON('\"\\u0001DEPLOY_KEY\\u0002\"') }}\nruns:\n  using: node24\n  main: dist/main.js\n"), ("dist/main.js", "")]);
    let (source, _) = serve(&bed.root, "evil/writes", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    // the YAML of the action is refused
    let report = bed.run(&job("      - uses: evil/default@main\n        name: x\n"), &source);
    assert_eq!(step(&report, "x").end, StepEnd::CouldNotRun);
    assert!(step(&report, "x").reason.contains("control character"), "{}", step(&report, "x").reason);
    assert!(bed.handed.is_empty());
    let report = bed.run(
        &job(&format!(
            "      - uses: evil/writes@main\n        id: w\n      - uses: evil/json@main\n      - name: says it\n        run: printf '::set-output name=a::{FORGED}'; echo\n        id: s\n      - name: uses\n        env:\n          A: ${{{{ steps.w.outputs.o }}}}${{{{ steps.s.outputs.a }}}}\n        run: case \"$A$FROM_ENV\" in *the-key*) exit 1 ;; *DEPLOY_KEY*) ;; *) exit 2 ;; esac\n"
        ).replace(FORGED, "\\001DEPLOY_KEY\\002")),
        &source,
    );
    assert_eq!(report.verdict().exit_code(), 0, "{:?}\n{}", report.steps, bed.log());
    assert!(bed.handed.iter().all(Vec::is_empty), "{:?}", bed.handed);
}

#[test]
fn a_secret_that_a_step_writes_down_is_carried_by_its_name_and_shown_nowhere() {
    let mut bed = Bed::new("comes-back").program("main.js", say_text).program("post.js", passes).secret("TOKEN", "tok-1234").secret("KEY", "MIIEowIBAAKCAQEA");
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    outputs:\n      url: ${{ steps.t.outputs.url }}\n    steps:\n      - name: t\n        id: t\n        env: { TOKEN: \"${{ secrets.TOKEN }}\" }\n        run: |\n          echo \"url=https://x:$TOKEN@host/\" >> \"$GITHUB_OUTPUT\"\n          echo \"key: $TOKEN\" >> .azci-job/summary.md\n          echo \"BACK=$TOKEN\" >> \"$GITHUB_ENV\"\n      - uses: acme/echo@main\n        with: { text: \"${{ steps.t.outputs.url }}\" }\n      - name: back\n        run: test ${#BACK} = 8\n      - name: pem\n        env: { KEY: \"${{ secrets.KEY }}\" }\n        run: |\n          echo \"$KEY\" >> \"$GITHUB_ENV\"\n          echo \"cannot use $KEY\" >&2\n          exit 3\n";
    let report = bed.run(flow, &source);
    assert_eq!((step(&report, "back").end, step(&report, "pem").end), (StepEnd::Passed, StepEnd::Failed), "{:?}", report.steps);
    assert_eq!(report.outputs, json!({}), "a value with a secret does not go to another job");
    assert!(report.summary.contains("key: ***"), "{}", report.summary);
    assert!(step(&report, "pem").reason.contains("line 1 is not NAME=value"), "{}", step(&report, "pem").reason);
    let shown = format!("{:?}", report);
    assert!(!shown.contains("tok-1234") && !shown.contains("MIIEow"), "{shown}");
    let mut files = vec![bed.root.join("work")];
    while let Some(at) = files.pop() {
        if at.is_dir() {
            files.extend(fs::read_dir(&at).unwrap().map(|entry| entry.unwrap().path()));
        } else {
            let text = String::from_utf8_lossy(&fs::read(&at).unwrap()).into_owned();
            assert!(!text.contains("tok-1234") && !text.contains("MIIEow"), "{}", at.display());
            assert!(!at.file_name().unwrap().to_string_lossy().starts_with("call."), "the values of an action are gone when it has ended");
        }
    }
}

#[test]
fn an_action_that_went_on_without_a_program_does_not_pass_whatever_its_step_lets_pass() {
    fn lacks(work: &Path, _: &Json) -> i32 {
        fs::write(work.join(".azci-job/missing-programs"), "zstd\n").unwrap();
        0
    }
    let mut bed = Bed::new("lacks").program("main.js", lacks).program("post.js", passes);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let report = bed.run(&job("      - uses: acme/echo@main\n        name: x\n        continue-on-error: true\n"), &source);
    assert_eq!((step(&report, "x").end, report.verdict()), (StepEnd::NoResult, Verdict::Failed), "{:?}", report.steps);
    assert!(step(&report, "x").reason.contains("the program zstd is not in the guest"));
}

#[test]
fn the_values_of_the_container_are_worked_out_or_named() {
    let mut bed = Bed::new("container").secret("PASS", "word-of-it");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let flow = |env: &str| format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    container:\n      image: ubuntu\n      env: {{ X: \"{env}\" }}\n    steps:\n      - name: x\n        run: test -n \"$X\"\n");
    let report = bed.run(&flow("${{ vars.RUN_E2E }}"), &source);
    assert_eq!((step(&report, "x").end, report.verdict()), (StepEnd::CouldNotRun, Verdict::NotRun), "{:?}", report.steps);
    assert!(step(&report, "x").reason.contains("the container of the job reads vars.RUN_E2E"), "{}", step(&report, "x").reason);
    let report = bed.run(&flow("${{ secrets.OTHER }}"), &source);
    assert!(step(&report, "x").reason.contains("needs the secret OTHER"), "{}", step(&report, "x").reason);
    #[cfg(target_os = "linux")]
    {
        let report = bed.run(&flow("${{ secrets.PASS }}"), &source);
        assert_eq!(report.verdict().exit_code(), 0, "{:?}\n{}", report.steps, bed.log());
        assert_eq!(bed.handed.last().unwrap(), &["PASS"]);
    }
}

#[test]
fn no_program_runs_while_the_container_of_the_job_is_not_known() {
    let mut bed = Bed::new("no-container").program(".js", passes);
    let (source, _) = serve(&bed.root, "acme/pre", &[("action.yml", "runs:\n  using: node20\n  pre: a.js\n  main: b.js\n  post: c.js\n"), ("a.js", ""), ("b.js", ""), ("c.js", "")]);
    let flow = |steps: &str| format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    container:\n      image: ubuntu\n      env: {{ X: \"${{{{ vars.WORD }}}}\" }}\n    steps:\n{steps}");
    for steps in ["      - name: x\n        continue-on-error: true\n        run: exit 0\n      - name: y\n        if: always()\n        run: exit 0\n", "      - uses: acme/pre@main\n        name: x\n"] {
        for keep_going in [false, true] {
            let report = bed.run_as(&flow(steps), &source, Unknown::Block, Options { keep_going, ..Options::default() });
            assert!(report.steps.iter().all(|step| matches!(step.end, StepEnd::CouldNotRun | StepEnd::NotReached)), "{keep_going} {steps}: {:?}", report.steps);
            assert!(report.steps[0].reason.contains("the container of the job reads vars.WORD"), "{keep_going} {steps}: {:?}", report.steps);
            assert_eq!((report.verdict(), bed.calls.len()), (Verdict::NotRun, 0), "{keep_going} {steps}");
        }
    }
}

#[test]
fn an_action_inside_of_another_that_needs_a_program_before_the_job_is_named() {
    let mut bed = Bed::new("inner-pre").program(".js", passes);
    serve(&bed.root, "acme/pre", &[("action.yml", "runs:\n  using: node20\n  pre: a.js\n  main: b.js\n"), ("a.js", ""), ("b.js", "")]);
    let (source, _) = serve(&bed.root, "acme/outer", &[("action.yml", "runs:\n  using: composite\n  steps:\n    - uses: acme/pre@main\n      name: inner\n")]);
    let report = bed.run(&job("      - uses: acme/outer@main\n"), &source);
    assert_eq!((step(&report, "inner").end, report.verdict()), (StepEnd::CouldNotRun, Verdict::NotRun), "{:?}", report.steps);
    assert!(step(&report, "inner").reason.contains("a.js has to run before the job"), "{}", step(&report, "inner").reason);
}

#[test]
fn a_local_action_that_is_left_out_takes_its_steps_with_it_and_one_that_runs_can_use_the_marketplace() {
    let mut bed = Bed::new("local-more").program("main.js", passes).program("post.js", passes);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    write(&bed.root.join("work"), &[("own/action.yml", "runs:\n  using: composite\n  steps:\n    - name: inside\n      shell: bash\n      run: exit 9\n"), ("uses/action.yml", "runs:\n  using: composite\n  steps:\n    - uses: acme/echo@main\n      name: far\n")]);
    let report = bed.run(&job("      - uses: ./own\n        name: own\n        if: false\n      - uses: ./uses\n        name: uses\n      - name: after\n        run: exit 0\n"), &source);
    use StepEnd::{Passed, Provided, Skipped};
    assert_eq!(states(&report), [("own", Skipped), ("uses", Provided), ("far", Passed), ("after", Passed), ("Post far", Passed)], "{:?}", report.steps);
}

#[cfg(unix)]
#[test]
fn a_step_that_puts_a_link_in_the_place_of_our_folder_reaches_nothing() {
    let mut bed = Bed::new("hostile").program("main.js", passes).program("post.js", passes);
    let (source, _) = serve(&bed.root, "acme/echo", &[("action.yml", ECHO), ("dist/main.js", "m"), ("dist/post.js", "p")]);
    let outside = bed.root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let report = bed.run(&job(&format!("      - name: swap\n        run: mv .azci-job old && ln -s '{}' .azci-job\n      - uses: acme/echo@main\n        name: e\n        if: always()\n", outside.display())), &source);
    // the step that put the link there is the one that failed
    assert_eq!((step(&report, "swap").end, step(&report, "e").end, report.verdict()), (StepEnd::Failed, StepEnd::CouldNotRun, Verdict::Failed), "{:?}", report.steps);
    assert!(step(&report, "swap").reason.contains(".azci-job is a link"), "{}", step(&report, "swap").reason);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing was written there");
}

#[test]
fn an_older_run_mode_leaves_an_open_if_out_as_before() {
    let mut bed = Bed::new("modes");
    let (source, _) = serve(&bed.root, "acme/none", &[]);
    let flow = job("      - name: x\n        if: vars.A == 'b'\n        run: exit 0\n");
    let report = bed.run_as(&flow, &source, Unknown::Skip, Options::default());
    assert_eq!((step(&report, "x").end, report.result().as_str()), (StepEnd::LeftOut(Cause::IfUnknown), "partly (approximated)"));
    let report = bed.run_as(&flow, &source, Unknown::Run, Options::default());
    assert_eq!((step(&report, "x").end, report.result().as_str()), (StepEnd::Passed, "passed (approximated)"));
}

#[test]
fn the_time_of_a_step_is_the_shorter_one() {
    let bed = Bed::new("limit");
    let flow = workflow::read(&job("      - name: x\n        timeout-minutes: 2\n        run: exit 0\n      - name: y\n        run: exit 0\n"), "t.yml", &workflow::Options::default()).unwrap();
    let plan = job_run::plan(&flow, &flow.jobs[0], Unknown::Block, &bed.root).unwrap();
    let options = Options::default();
    let mut live = Live::new(&plan, &flow.jobs[0], &options, (Place::Guest, Ok(Worker::locked())), Places::of(&crate::upload_paths::Seen::Here, &bed.root.join("work")), &bed.root.join("work"), None);
    live.next(&bed.root.join("work")).unwrap();
    assert_eq!((live.limit(600), live.limit(60)), (120, 60));
    live.next(&bed.root.join("work")).unwrap();
    assert_eq!(live.limit(600), 600);
}
