use std::process::Output;

use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-docker-{name}-{}", std::process::id()));
    fs::create_dir_all(path.join("work/.azci-job")).unwrap();
    Scratch::new(path.canonicalize().unwrap())
}

fn needs_of(script: &str) -> Vec<Result<Needs, String>> {
    let table = Table::built_in();
    shell::commands(script, Shell::Bash).iter().filter(|command| is_docker(command)).map(|command| needs(&table, command)).collect()
}

#[test]
fn a_step_that_calls_docker_is_found_through_the_scripts_it_starts() {
    let root = scratch("calls");
    fs::write(root.join("ci.sh"), "set -e\nbash ./deep.sh\n").unwrap();
    fs::write(root.join("deep.sh"), "sudo docker run alpine true\n").unwrap();
    fs::write(root.join("plain.sh"), "echo docker\n").unwrap();
    for script in ["docker run x", "x=$(docker ps -q)", "time podman run x", "bash ci.sh", "./ci.sh", "source deep.sh"] {
        assert!(calls_docker(&root, script, Shell::Bash), "{script}");
    }
    for script in ["echo docker", "bash plain.sh", "cat docker-compose.yml", "bash ../ci.sh", "bash missing.sh"] {
        assert!(!calls_docker(&root, script, Shell::Bash), "{script}");
    }
}

#[test]
fn the_check_knows_the_tools_and_the_command_of_a_run() {
    let found = needs_of("docker run --rm -v \"$PWD:/app\" -w /app python:3.11 bash -c 'pip list && ./x.sh'\ndocker run alpine/git log -1\ndocker run -v $(pwd)/ci:/ci ubuntu:24.04 /ci/run.sh a\ndocker run $IMAGE x\ndocker run redis redis-cli ping\ndocker run mssql/server\n");
    let programs = |needs: &Needs| needs.commands.iter().map(|command| command.text()).collect::<Vec<_>>();
    let python = found[0].as_ref().unwrap();
    assert_eq!((python.tools.as_slice(), python.note.as_deref()), (["python".to_string()].as_slice(), Some("python:3.11 runs as python 3.13")));
    assert!(programs(python).iter().any(|command| command == "pip list") && programs(python).iter().any(|command| command == "./x.sh"), "{:?}", programs(python));
    assert_eq!(programs(found[1].as_ref().unwrap()), ["git log -1"]);
    assert_eq!(programs(found[2].as_ref().unwrap()), ["./ci/run.sh a"], "a file of the checkout is found below its folder");
    assert_eq!(found[3].as_ref().unwrap().open.as_deref(), Some("$IMAGE"));
    assert_eq!(programs(found[4].as_ref().unwrap()), ["valkey-cli ping"]);
    assert!(found[5].as_ref().unwrap_err().contains("only as a program for Linux"));
}

#[test]
fn strict_tags_make_another_version_an_error() {
    let table = Table { strict_tags: true, ..Table::built_in() };
    let command = &shell::commands("docker run python:3.11 true", Shell::Bash)[0];
    assert_eq!(needs(&table, command).unwrap_err(), "python:3.11 runs as python 3.13, and strict_tags asks for the version of the tag");
    assert!(of_job(&table, "node:20", &[]).is_err() && of_job(&table, "node:24", &[]).is_ok());
    assert!(of_job(&Table::built_in(), "node:24", &["--privileged".to_string()]).unwrap_err().starts_with("the options of the container: --privileged"));
}

/// Runs a script behind the functions, in `work` of the scratch folder. `more` goes between the two.
#[cfg(target_os = "linux")]
fn bash(root: &Path, table: &Table, more: &str, script: &str) -> Output {
    let work = root.join("work");
    fs::write(work.join(FILE), functions(table)).unwrap();
    let text = format!("command_not_found_handle() {{ printf '%s: command not found\\n' \"$1\" >&2; return 127; }}\nexport -f command_not_found_handle\n. \"$PWD/{FILE}\" || exit 99\n{more}\nbash -eu script.sh\n");
    fs::write(work.join("script.sh"), script).unwrap();
    std::process::Command::new("bash").arg("-c").arg(text).current_dir(&work).env_clear().env("PATH", "/usr/local/bin:/usr/bin:/bin").env("HOME", work.join("home")).env("OUT", "side").output().unwrap()
}

#[cfg(target_os = "linux")]
fn said(output: &Output) -> (Option<i32>, String, String) {
    (output.status.code(), String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
}

#[cfg(target_os = "linux")]
#[test]
fn the_program_of_the_job_reads_a_command_as_the_check_does() {
    let root = scratch("parity");
    let table = Table::built_in();
    // what would start is written down
    let more = "azci_docker_volume() { azci_vol+=(\"$1\"); }\nexport -f azci_docker_volume\nazci_docker_start() { printf '%s\\n' \"start\" \"$@\" \"env\" ${azci_env[@]+\"${azci_env[@]}\"} \"folder ${azci_folder:-$azci_base}\" \"volumes ${azci_vol[*]-}\" \"input $azci_input\"; }\nexport -f azci_docker_start\n";
    for line in [
        "run --rm -it -v .:/app -e A=1 --env=B=2 -w /app python:3.13 python -c x",
        "run -iv a:/b -eK=V -w=/x ubuntu ls",
        "run --mount type=bind,source=.,target=/m ubuntu ls",
        "run alpine/git log -1",
        "run alpine/git",
        "run node -v",
        "run node",
        "run php:8.3 -v",
        "run redis",
        "run redis redis-cli ping",
        "run redis:9 --port 7",
        "run --entrypoint sh python -c x",
        "run --entrypoint= python ls",
        "run --entrypoint cat node a b",
        "run curlimages/curl https://x.invalid",
        "run hello-world",
        "run docker.io/library/debian:12@sha256:00 true",
        "run ghcr.io/acme/app:1 x",
        "run registry.invalid/python x",
        "run postgres:17",
        "run -- ubuntu true",
        "run --privileged ubuntu true",
        "run --privileged=false ubuntu true",
        "run --pid host ubuntu true",
        "run --pid private ubuntu true",
        "run -d redis",
        "run -itd redis",
        "run --health-cmd x --health-interval 1s ubuntu true",
        "run --what ubuntu",
        "run -Z ubuntu",
        "run --rm=maybe ubuntu",
        "run --name",
        "run -e",
        "run --rm",
        "run UBUNTU;x",
        "container run ubuntu true",
        "pull --platform linux/amd64 python",
        "pull postgres",
        "pull",
        "push x",
        "build .",
        "wat",
        "ps -a",
    ] {
        let words: Vec<String> = line.split(' ').map(str::to_string).collect();
        let quoted: Vec<String> = words.iter().map(|word| shell::quote(word)).collect();
        let (code, out, err) = said(&bash(&root, &table, more, &format!("docker {}\n", quoted.join(" "))));
        let asked = docker_cli::read(&words);
        let row = |name: &str| Image::parse(name).and_then(|image| table.row(&image).cloned());
        let refused = match &asked {
            Err(why) => Some(why.clone()),
            Ok(Asked::Run(run)) => row(&run.image).err(),
            Ok(Asked::Pull(name)) => row(name).err(),
            Ok(Asked::Nothing) => None,
        };
        if let Some(why) = refused {
            assert_eq!((code, err.trim_end()), (Some(125), format!("azci docker: {why}").as_str()), "{line}\n{out}");
            continue;
        }
        assert_eq!(code, Some(0), "{line}: {err}");
        let Ok(Asked::Run(run)) = asked else { continue };
        let row = row(&run.image).unwrap();
        let mut want = vec!["start".to_string()];
        want.extend(started(&row, &run));
        want.push("env".to_string());
        want.extend(run.env.clone());
        want.push(format!("folder {}", if !run.folder.is_empty() { &run.folder } else if row.folder.is_empty() { "/" } else { &row.folder }));
        let mounts = run.mounts.iter().map(|_| ".:/m".to_string());
        want.push(format!("volumes {}", run.volumes.iter().cloned().chain(mounts).collect::<Vec<_>>().join(" ")));
        want.push(format!("input {}", if run.input { "1" } else { "" }));
        assert_eq!(out.lines().collect::<Vec<_>>(), want, "{line}\n{err}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_command_gets_its_folders_and_variables_and_its_exit_code_arrives() {
    let root = scratch("real");
    let table = Table::built_in();
    // the folders of the container are below the scratch folder: the root of this machine is not ours
    let at = root.join("box").display().to_string();
    let home = "azci_real_start=$(declare -f azci_docker_start)\neval \"${azci_real_start//\\/root/$PWD\\/home}\"\nexport -f azci_docker_start\n";
    let run = |script: &str| said(&bash(&root, &table, home, script));
    let work = root.join("work");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join("src/in.txt"), "inside\n").unwrap();

    let (code, out, err) = run(&format!("export SEEN=1 GIVEN='a b'; HIDDEN=x\ndocker run --rm -v \"$PWD/src:{at}/app\" -w {at}/app -e GIVEN -e HIDDEN -e NOBODY -e K='v w' ubuntu bash -c 'cat in.txt; echo made > out.txt; pwd; compgen -e | sort | tr \"\\n\" \" \"; echo; echo \"$GIVEN|$K|${{SEEN-}}|${{HIDDEN-}}\"'\n"));
    assert_eq!(code, Some(0), "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!((lines[0], lines[1], lines[3]), ("inside", format!("{at}/app").as_str(), "a b|v w||"), "{out}");
    let names: BTreeSet<&str> = lines[2].split(' ').filter(|name| !name.is_empty()).collect();
    assert_eq!(names, BTreeSet::from(["GIVEN", "HOME", "HOSTNAME", "K", "PATH", "PWD", "SHLVL"]));
    assert_eq!(fs::read_to_string(work.join("src/out.txt")).unwrap(), "made\n");

    // exit codes
    for (command, code) in [("true", 0), ("bash -c 'echo ok; exit 3'", 3), ("false", 1), ("not-there-x", 127), ("bash -c 'kill -9 $$'", 137), ("bash -c 'exit 126'", 126)] {
        assert_eq!(run(&format!("docker run ubuntu {command}\necho after\n")).0, Some(code), "{command}");
        assert_eq!(run(&format!("docker run ubuntu {command} || echo \"code $?\"\n")).0, Some(0), "{command}");
    }
    // `set -e` of the step does not reach into the container, and the command has no docker of its own
    // (this machine may have a docker of its own: the name must not be the function of the step)
    let (code, out, _) = run("docker run ubuntu sh -c 'false; echo went on'\n! docker run ubuntu bash -c 'declare -F docker'\n");
    assert_eq!((code, out.as_str()), (Some(0), "went on\n"));
    // the input goes to a run with -i only: a loop that reads a list keeps its lines
    let (_, out, _) = run("printf 'a\\nb\\n' | while read -r x; do docker run ubuntu cat; echo \"$x\"; done\necho in | docker run -i ubuntu cat\n");
    assert_eq!(out, "a\nb\nin\n");
    // a named volume is there for the next step
    run(&format!("docker run -v data:{at}/data ubuntu sh -c 'echo kept > {at}/data/f'\n"));
    assert_eq!(run(&format!("docker run -v data:{at}/other ubuntu cat {at}/other/f\n")).1, "kept\n");
    // an environment file
    fs::write(work.join("vars"), "# x\nA=1\n\nGIVEN\nB=x y\r\n").unwrap();
    assert_eq!(run("export GIVEN=g\ndocker run --env-file vars ubuntu sh -c 'echo \"$A$GIVEN$B\"'\n").1, "1gx y\n");
}

#[cfg(target_os = "linux")]
#[test]
fn a_folder_outside_of_the_job_is_not_given() {
    let root = scratch("volumes");
    let table = Table::built_in();
    let at = root.join("box").display().to_string();
    let work = root.join("work");
    fs::create_dir_all(work.join("full")).unwrap();
    fs::create_dir_all(root.join("outside")).unwrap();
    fs::create_dir_all(root.join("used")).unwrap();
    fs::write(root.join("used/file"), "x").unwrap();
    std::os::unix::fs::symlink(root.join("outside"), work.join("away")).unwrap();
    let run = |flags: &str| said(&bash(&root, &table, "", &format!("docker run {flags} ubuntu true\n")));
    for (flags, says) in [
        (format!("-v /etc:{at}/a"), "gives a folder outside of the job"),
        (format!("-v ../outside:{at}/a"), "gives a folder outside of the job"),
        (format!("-v ./away:{at}/a"), "gives a folder outside of the job"),
        (format!("-v ./full/../../outside:{at}/a"), "gives a folder outside of the job"),
        (format!("-v /var/run/docker.sock:{at}/s"), "there is no Docker"),
        ("-v ./full:app".to_string(), "begins with a /"),
        ("-v ./full:/".to_string(), "not its root"),
        (format!("-v :{at}/a"), "names no folder"),
        (format!("-v 'a b:{at}/a'"), "no name of a volume"),
        (format!("-v ./full:{}/used", root.display()), "has files of its own here"),
        (format!("--mount type=npipe,source=.,target={at}/a"), "bind, volume and tmpfs"),
        ("--mount type=bind,source=.".to_string(), "has no target"),
        ("-e 1A=x".to_string(), "is not the name of a variable"),
        ("--env-file nowhere".to_string(), "is not a file"),
    ] {
        let (code, _, err) = run(&flags);
        assert!(code == Some(125) && err.contains(says), "{flags}: {code:?} {err}");
    }
    assert!(!root.join("box/a").exists());
    // the same place twice: the second run gets its own folder; two at the same time are refused
    fs::write(work.join("full/f"), "full").unwrap();
    fs::create_dir_all(work.join("two")).unwrap();
    fs::write(work.join("two/f"), "two").unwrap();
    let (code, out, err) = said(&bash(&root, &table, "", &format!("docker run -v ./full:{at}/a ubuntu cat {at}/a/f; docker run -v ./two:{at}/a ubuntu cat {at}/a/f\ndocker run -v ./full:{at}/b ubuntu sleep 2 & sleep 0.7; docker run -v ./two:{at}/b ubuntu true || echo \" $?\"; wait\n")));
    assert_eq!((code, out.as_str()), (Some(0), "fulltwo 125\n"), "{err}");
    assert!(err.contains("another container that runs now has another folder"), "{err}");
    // a link that had to stand in the folder of the job is gone after the run
    let (code, out, err) = said(&bash(&root, &table, "", &format!("docker run -v .:{at}/w -v ./two:{at}/w/inner ubuntu cat {at}/w/inner/f; test ! -e inner && echo ' gone'\n")));
    assert_eq!((code, out.as_str()), (Some(0), "two gone\n"), "{err}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_note_reaches_the_result_and_a_job_container_sets_up_the_shell() {
    let root = scratch("notes");
    let table = Table::built_in();
    let work = root.join("work");
    let at = root.join("box").display().to_string();
    let (_, _, err) = said(&bash(&root, &table, "", "docker run python:3.9 true; docker run python:3.9 true; docker run python:3.13 true\n"));
    assert!(err.contains("azci docker: note: python:3.9 runs as python 3.13"), "{err}");
    assert_eq!(take_lines(&work, NOTES), ["python:3.9 runs as python 3.13"]);
    assert!(take_lines(&work, NOTES).is_empty());
    // a refusal is written down, however the script hides its code; a run that is fine writes nothing
    let line = "the image postgres is not run: the store has no PostgreSQL server yet (its processes share memory across a fork)";
    for script in ["if docker run postgres true; then echo ok; else echo no; fi", "docker run postgres true || true", "echo \"x $(docker run postgres true)\"", "docker run postgres true | cat"] {
        assert_eq!(said(&bash(&root, &table, "", script)).0, Some(0), "{script}");
        assert_eq!(take_lines(&work, REFUSED), [line], "{script}");
    }
    bash(&root, &table, "", "docker logs x || true; docker stop x || true\n");
    assert_eq!(take_lines(&work, REFUSED), ["docker logs: no container goes on beside a step here"]);
    bash(&root, &table, "", "docker run ubuntu false || true; docker ps; docker rm -f x\n");
    assert!(take_lines(&work, REFUSED).is_empty());
    let strict = Table { strict_tags: true, ..Table::built_in() };
    assert_eq!(said(&bash(&root, &strict, "", "docker run python:3.9 true\n")).0, Some(125));
    // the container of a whole job: its flags are those of the shell of every step
    let set_up = format!("azci_docker_job 'node:24' '-v' './x:{at}/x' '-e' 'K=a b' '--cpus' '2' || exit 125");
    let (code, out, err) = said(&bash(&root, &table, &set_up, &format!("echo \"$K\"; ls -d {at}/x\n")));
    assert_eq!((code, out), (Some(0), format!("a b\n{at}/x\n")), "{err}");
    assert_eq!(said(&bash(&root, &table, "azci_docker_job 'postgres' || exit 125", "true\n")).0, Some(125));
}

#[test]
fn the_text_of_the_functions_has_no_open_place_and_every_function_is_exported() {
    let text = functions(&Table::built_in());
    let open = text.lines().find(|line| line.contains('@') && !line.contains("@}") && !line.contains("$@") && !line.contains("[@]") && !line.contains("%%@*") && !line.contains(":@-") && !line.contains(" @"));
    assert_eq!(open, None);
    let defined: Vec<&str> = TEXT.lines().filter_map(|line| line.split_once("()").map(|(name, _)| name)).filter(|name| name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')).collect();
    assert_eq!(defined.iter().collect::<BTreeSet<_>>(), FUNCTIONS.iter().collect::<BTreeSet<_>>());
    assert!(text.len() < 64 << 10, "{}", text.len());
}
