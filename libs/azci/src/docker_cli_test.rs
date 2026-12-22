use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn run(text: &str) -> Run {
    Run::read(&words(text), true).unwrap()
}

#[test]
fn the_flags_of_docker_run_are_read_in_every_form() {
    let whole = run("--rm -it -v $PWD:/app -e A=1 --env=B --env-file f -w /app --entrypoint sh --name=x -p8080:80 --network host python:3.13 -c 'x y'");
    assert_eq!((whole.image.as_str(), whole.folder.as_str(), whole.input), ("python:3.13", "/app", true));
    assert_eq!((whole.volumes, whole.env, whole.env_files, whole.entry), (words("$PWD:/app"), words("A=1 B"), words("f"), Some("sh".to_string())));
    assert_eq!(whole.words, ["-c", "'x", "y'"], "the command keeps its quotes");
    assert_eq!(run("-iv a:/b -eK=V -w=/x img cmd -v").words, ["cmd", "-v"]);
    let short = run("-iv a:/b -eK=V -w=/x img");
    assert_eq!((short.volumes, short.env, short.folder), (words("a:/b"), words("K=V"), "/x".to_string()));
    assert!(!run("--interactive=false img").input && run("--interactive=true img").input);
    assert_eq!(run("--entrypoint= img a").entry.as_deref(), Some(""));
    assert_eq!(run("-- img a").image, "img");
}

#[test]
fn a_flag_that_asks_for_the_machine_is_refused_with_its_name() {
    for (text, says) in [
        ("--privileged img", "--privileged asks for the kernel"),
        ("--cap-add SYS_ADMIN img", "--cap-add asks for the kernel"),
        ("--device=/dev/kvm img", "--device asks for the kernel"),
        ("--gpus all img", "--gpus asks for the kernel"),
        ("--pid host img", "--pid host asks for the kernel"),
        ("-d img", "--detach starts a container that goes on"),
        ("-itd img", "--detach starts a container that goes on"),
        ("--volumes-from x img", "--volumes-from takes the folders of another container"),
        ("--what img", "--what is not a flag of docker run that is known here"),
        ("-Z img", "-Z is not a flag of docker run that is known here"),
        ("--rm=maybe img", "--rm=maybe: true or false"),
        ("--name", "--name needs a value"),
        ("-e", "-e needs a value"),
        ("--rm", "docker run needs the name of an image"),
    ] {
        let why = Run::read(&words(text), true).unwrap_err();
        assert!(why.starts_with(says), "{text}: {why}");
    }
    assert!(Run::read(&words("--privileged=false --ipc private img"), true).is_ok());
    assert!(Run::read(&words("--cpus 1 --user 1001"), false).is_ok());
    assert_eq!(Run::read(&words("--cpus 1 img"), false).unwrap_err(), "img is not a flag");
}

#[test]
fn the_verbs_are_known_or_refused_by_name() {
    let of = |text: &str| read(&words(text));
    assert!(matches!(of("run img"), Ok(Asked::Run(_))) && matches!(of("container run img"), Ok(Asked::Run(_))));
    assert_eq!(of("pull --quiet --platform linux/amd64 img"), Ok(Asked::Pull("img".to_string())));
    for nothing in ["", "ps -a", "version", "login -u x", "volume create a", "rm -f x", "system prune", "container ls"] {
        assert_eq!(of(nothing), Ok(Asked::Nothing), "{nothing}");
    }
    assert_eq!(of("push x").unwrap_err(), "docker push sends an image to a registry, and azci publishes no images");
    assert!(of("compose up").unwrap_err().contains("compose file") && of("build .").unwrap_err().contains("builds an image"));
    assert_eq!(of("wat").unwrap_err(), "docker wat is not one of the commands that are here: run and pull are");
}

#[test]
fn a_flag_and_a_verb_stand_once() {
    let mut seen = std::collections::BTreeSet::new();
    assert!(FLAGS.iter().all(|flag| seen.insert(flag.long.to_string())) && FLAGS.iter().filter_map(|flag| flag.short).all(|short| seen.insert(format!("-{short}"))));
    assert!(VERBS.iter().all(|(name, _)| seen.insert(format!("verb {name}"))));
}
