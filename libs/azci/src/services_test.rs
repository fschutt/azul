use super::*;
use crate::{scratch::Scratch, workflow};

fn job(services: &str, run: &str) -> workflow::Job {
    let text = format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    services:\n{services}    steps:\n      - run: {run}\n");
    workflow::read(&text, "t.yml", &workflow::Options::default()).unwrap().jobs.remove(0)
}

/// What the script reads: a missing variable is an empty one.
fn value<'a>(begin: &'a Begin, name: &str) -> &'a str {
    begin.variables.iter().find(|(own, _)| own == name).map_or("", |(_, value)| value.as_str())
}

#[test]
fn a_service_is_read_with_its_ports_and_a_step_reads_which_port_it_got() {
    let job = job(
        "      redis:\n        image: bitnami/redis:7\n        ports: ['16379:6379', 6380, '127.0.0.1:9000:9001/tcp']\n        env: { REDIS_PASSWORD: it's }\n        options: --health-cmd \"redis-cli ping\"\n      cache:\n        image: valkey/valkey\n        ports: [6379/tcp]\n",
        "\"echo ${{ job.services.redis.ports['6379'] }} ${{ job.services.redis.ports[6380] }} ${{ job.services.cache.ports['6379'] }}\"",
    );
    assert_eq!(job.services[0].ports, Some(vec![(16_379, 6379), (FIRST_FREE, 6380), (9000, 9001)]));
    assert_eq!(job.services[1].ports, Some(vec![(FIRST_FREE + 1, 6379)]));
    assert!(matches!(&job.steps[0].what, workflow::What::Run { script, .. } if script == "echo 16379 32768 32769"), "{:?}", job.steps[0].what);
    assert_eq!(tools(&job.services).unwrap(), ["wasix-valkey", "wasix-valkey"]);
    assert_eq!(value(&valkey(&job.services[0]).unwrap(), "AZCI_PASSWORD"), "it's");
}

#[test]
fn what_nothing_stands_in_for_is_said_with_its_reason() {
    let why = |image: &str| tools(&job(&format!("      db:\n        image: {image}\n"), "echo").services).unwrap_err();
    for (image, words) in [
        ("mysql:8", "no MariaDB"), ("redis/redis-stack-server:latest", "Redis Stack"),
        ("elasticsearch:8", "nothing in the tool store stands in for the image elasticsearch:8"),
    ] {
        assert!(why(image).starts_with("the service db: ") && why(image).contains(words), "{image}: {}", why(image));
    }
    let db = |image: &str| tools(&job(&format!("      db:\n        image: {image}\n        env: {{ POSTGRES_PASSWORD: x }}\n"), "echo").services);
    assert!(db("postgres:16").as_deref() == Ok(&["postgresql".to_string()]) && db("docker.io/library/postgres").is_ok());
    assert!(tools(&job("      r:\n        image: redis\n        ports: [53/udp]\n", "echo").services).unwrap_err().contains("no TCP port"));
    assert!(tools(&job("      r:\n        image: redis\n        env: { REDIS_PASSWORD: '${{ secrets.P }}' }\n", "echo").services).unwrap_err().contains("not known before the run"));
    // the official image reads no password, and one more flag is one of the server
    let of = |image: &str, name: &str, value: &str| valkey(&Service { key: "r".to_string(), image: image.to_string(), env: vec![(name.to_string(), value.to_string())], ..Service::default() });
    assert_eq!(value(&of("redis:7", "REDIS_PASSWORD", "x").unwrap(), "AZCI_PASSWORD"), "");
    assert_eq!(value(&of("valkey/valkey", "VALKEY_EXTRA_FLAGS", "--maxmemory 64mb").unwrap(), "AZCI_MORE"), "--maxmemory 64mb");
    assert!(of("valkey/valkey", "VALKEY_EXTRA_FLAGS", "; x").is_err());
    let odd = |text: &str| {
        let text = format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    services: {text}\n    steps: []\n");
        tools(&workflow::read(&text, "t.yml", &workflow::Options::default()).unwrap().jobs[0].services)
    };
    assert!(odd("${{ fromJSON(needs.x.outputs.s) }}").unwrap_err().contains("known when GitHub runs the job") && odd("{ api.github.com: { image: redis } }").unwrap_err().contains("a name of letters"));
    assert_eq!(odd("{}"), Ok(Vec::new()));
    // a cell of a matrix without an image has no service
    assert!(job("      r:\n        image: ''\n", "echo").services.is_empty());
}

#[test]
fn another_version_than_the_one_that_was_asked_for_is_said() {
    let said = |image: &str| {
        let service = Service { key: "r".to_string(), image: image.to_string(), ports: Some(Vec::new()), ..Service::default() };
        let (kind, image) = kind_of(&service).unwrap();
        title(kind, &image)
    };
    assert_eq!(said("redis:7-alpine"), "Valkey 9.2 for redis:7-alpine, another version than the workflow names");
    assert_eq!((said("valkey/valkey:9.1").as_str(), said("redis").as_str()), ("Valkey 9.2 for valkey/valkey:9.1", "Valkey 9.2 for redis"));
    let postgres = said("postgres:16");
    assert!(postgres.contains(" for postgres:16, another version than the workflow names; it sorts text by code point"), "{postgres}");
}

#[cfg(unix)]
#[test]
fn the_network_of_a_job_is_a_folder_of_its_user_and_goes_with_the_job() {
    use std::os::unix::fs::PermissionsExt;
    let loopback = Loopback::new().unwrap();
    let folder = loopback.of_the_job();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&folder), mode(&loopback.folder)), (0o700, 0o700));
    // the longest name of a socket, on a Mac too
    assert!(folder.as_os_str().len() <= 94, "{}", folder.display());
    let lock = loopback.folder.join("alive");
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-services-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    let store = Store::open_at(root.join("store")).unwrap();
    let job = store.create(&Spec { command: "true".to_string(), ..Spec::default() }).unwrap();
    assert!(!job.cancel_requested());
    job.ends_with(&lock).unwrap();
    assert!(!job.cancel_requested(), "the job that it is for is there");
    // a server of a step that has ended leaves its socket; a link leads to a service, and that one stays
    drop(std::os::unix::net::UnixListener::bind(folder.join("8000")).unwrap());
    drop(std::os::unix::net::UnixListener::bind(folder.join("8001.6")).unwrap());
    std::os::unix::fs::symlink("../0/6379", folder.join("6379")).unwrap();
    assert_eq!(ended_with_the_step(&folder), [8000, 8001]);
    assert!(ended_with_the_step(&folder).is_empty() && folder.join("6379").symlink_metadata().is_ok());
    drop(loopback);
    assert!(!lock.exists() && job.cancel_requested() && job.is_for_another());
}

/// Whoever writes in the folder of the network answers in the place of the database of the job.
#[cfg(unix)]
#[test]
fn a_job_makes_its_network_only_where_no_other_account_can_put_its_own() {
    use std::os::unix::fs::PermissionsExt;
    // the folders above count too, and those of a checkout can be open to a group. The path is short, as the name of a socket has to be
    let bed = azul_testroom::Room::under(Path::new("/tmp"), "net");
    let folder = |name: &str, mode: u32| {
        let folder = bed.join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        folder
    };
    let (open, own) = (folder("o", 0o777), folder("p", 0o700));
    let why = Loopback::in_one_of([open.clone(), PathBuf::from("relative")].into_iter()).err().unwrap();
    assert!(why.contains("only this user writes") && why.contains("0777"), "{why}");
    let below = open.join("q");
    std::fs::create_dir(&below).unwrap();
    std::fs::set_permissions(&below, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(Loopback::in_one_of([below].into_iter()).is_err(), "the folder above can be swapped");
    let loopback = Loopback::in_one_of([open.clone(), own.clone()].into_iter()).unwrap();
    assert!(loopback.of_the_job().starts_with(own.canonicalize().unwrap()));
    assert_eq!(std::fs::read_dir(&open).unwrap().count(), 1, "the refused folder got nothing");
}

/// What lies under the names of azci in `/tmp` may belong to anybody.
#[cfg(unix)]
#[test]
fn only_the_folders_that_this_user_alone_wrote_are_cleared_away() {
    use std::os::unix::fs::PermissionsExt;
    let bed = Scratch::for_test("sweep");
    let old = |name: &str, mode: u32| {
        let folder = bed.join(name);
        std::fs::create_dir(&folder).unwrap();
        let alive = std::fs::File::create(folder.join("alive")).unwrap();
        alive.set_modified(std::time::SystemTime::now() - LEFT - Duration::from_secs(60)).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        folder
    };
    let (ours, open) = (old("azci-ours", 0o700), old("azci-open", 0o777));
    std::os::unix::fs::symlink(&open, bed.join("azci-link")).unwrap();
    sweep(&bed);
    assert!(!ours.exists() && open.join("alive").exists() && bed.join("azci-link").exists());
}

/// The lock of the engine opens exactly these: a port that the service has and the job does not name stays closed.
#[cfg(unix)]
#[test]
fn a_step_reaches_the_named_ports_of_each_service() {
    let loopback = Loopback::new().unwrap();
    let job = job("      redis:\n        image: redis:7\n        ports: ['16379:6379']\n      quiet:\n        image: redis:7\n      cache:\n        image: redis:7\n        ports: [6380]\n", "echo");
    let real = loopback.folder.canonicalize().unwrap();
    assert_eq!(sockets(&job.services, &loopback), ["0/6379", "0/6379.6", "2/6380", "2/6380.6"].map(|name| real.join(name)));
}

#[cfg(unix)]
#[test]
fn a_service_is_ready_when_it_answers_and_not_before() {
    use std::{io::{Read, Write}, os::unix::net::UnixListener};
    let folder = Scratch::new(std::env::temp_dir().join(format!("azci-ready-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    assert!(!is_ready(&KINDS[0], &folder));
    let listener = UnixListener::bind(folder.join("6379.6")).unwrap();
    std::thread::spawn(move || {
        for answer in [&b"-LOADING"[..], b"+PONG\r\n", b"-NOAUTH Authentication required"] {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0u8; 16]);
            let _ = stream.write_all(answer);
        }
    });
    assert_eq!([(); 3].map(|()| is_ready(&KINDS[0], &folder)), [false, true, true]);
}

#[test]
fn the_start_of_postgres_is_the_one_of_its_image() {
    let of = |env: &[(&str, &str)]| {
        let env = env.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect();
        postgres(&Service { key: "db".to_string(), image: "postgres:18".to_string(), env, ..Service::default() })
    };
    let has = |begin: &Begin, name: &str, text: &str| assert_eq!(value(begin, name), text);
    assert!(of(&[]).err().unwrap().contains("POSTGRES_PASSWORD") && of(&[("POSTGRES_PASSWORD", "")]).is_err());
    let plain = of(&[("POSTGRES_PASSWORD", "it's $HOME")]).unwrap();
    for (name, text) in [("AZCI_PASSWORD", "it's $HOME"), ("AZCI_USER", "postgres"), ("AZCI_CREATE", ""), ("AZCI_METHOD", "md5")] {
        has(&plain, name, text);
    }
    let own = of(&[("POSTGRES_USER", "app"), ("POSTGRES_PASSWORD", "x"), ("POSTGRES_DB", "a\"b"), ("POSTGRES_INITDB_ARGS", "--data-checksums")]).unwrap();
    for (name, text) in [("AZCI_USER", "app"), ("AZCI_MORE", "--data-checksums"), ("AZCI_CREATE", "CREATE DATABASE \"a\"\"b\";")] {
        has(&own, name, text);
    }
    has(&of(&[("POSTGRES_USER", "app"), ("POSTGRES_PASSWORD", "x")]).unwrap(), "AZCI_CREATE", "CREATE DATABASE \"app\";");
    has(&of(&[("POSTGRES_HOST_AUTH_METHOD", "trust")]).unwrap(), "AZCI_METHOD", "trust");
    assert!(of(&[("POSTGRES_PASSWORD", "x"), ("POSTGRES_INITDB_ARGS", "; rm x")]).is_err());
}

/// The variables with a value that the engine gets for a service, from the words of its own command line, or why nothing starts for it.
fn at_the_engine(image: &str, env: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let env = env.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect();
    let service = Service { key: "s".to_string(), image: image.to_string(), env, ..Service::default() };
    let Begin { script, variables } = (kind_of(&service)?.0.begin)(&service)?;
    let bed = Scratch::for_test("service-variables");
    let file = bed.join("variables");
    let empty: String = variables.iter().filter(|(_, value)| value.is_empty()).map(|(name, _)| format!("{name}=\"\"\n")).collect();
    let words = runner::wasmer_line(None, &Spec { command: script.to_string(), variables, ..Spec::default() }, None, &file)?;
    // the ones without a value are in the file, which the line names
    assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), empty, "{image}");
    assert_eq!(words.contains(&file.display().to_string()), !empty.is_empty(), "{image}");
    let given: Vec<String> = words.windows(2).filter(|pair| pair[0] == "--env").map(|pair| pair[1].clone()).collect();
    for word in &given {
        assert!(word.split_once('=').is_some_and(|(name, value)| !name.is_empty() && !value.is_empty()), "{image}: the engine ends at once with --env {word}");
    }
    Ok(given.into_iter().filter(|word| word.starts_with("AZCI_")).collect())
}

/// Most services say neither a password nor more flags. The engine refuses `--env AZCI_MORE=`, so such a service ended before it began.
#[test]
fn every_service_starts_with_and_without_a_password_or_says_why_not() {
    let ok = |image: &str, env: &[(&str, &str)], wanted: &[&str]| assert_eq!(at_the_engine(image, env).unwrap(), wanted, "{image} {env:?}");
    // the official images read no password, those of Bitnami do
    ok("redis:7", &[], &[]);
    ok("redis:7", &[("REDIS_PASSWORD", "x")], &[]);
    ok("valkey/valkey:9", &[], &[]);
    ok("valkey/valkey:9", &[("VALKEY_EXTRA_FLAGS", "--maxmemory 64mb")], &["AZCI_MORE=--maxmemory 64mb"]);
    for image in ["bitnami/redis", "bitnami/valkey"] {
        ok(image, &[], &[]);
        ok(image, &[("REDIS_PASSWORD", ""), ("VALKEY_EXTRA_FLAGS", "")], &[]);
        ok(image, &[("REDIS_PASSWORD", "x")], &["AZCI_PASSWORD=x"]);
    }
    for image in ["postgres:16", "bitnami/postgresql"] {
        ok(image, &[("POSTGRES_PASSWORD", "x")], &["AZCI_USER=postgres", "AZCI_PASSWORD=x", "AZCI_METHOD=md5"]);
        ok(image, &[("POSTGRES_PASSWORD", "x"), ("POSTGRES_INITDB_ARGS", "")], &["AZCI_USER=postgres", "AZCI_PASSWORD=x", "AZCI_METHOD=md5"]);
        ok(image, &[("POSTGRES_HOST_AUTH_METHOD", "trust")], &["AZCI_USER=postgres", "AZCI_PASSWORD=none", "AZCI_METHOD=trust"]);
    }
    for (image, password, why) in [
        ("postgres:16", None, "does not start without POSTGRES_PASSWORD"),
        ("mysql:8", None, "the service s: the tool store has no MariaDB"),
        ("mysql:8", Some("MYSQL_ROOT_PASSWORD"), "the service s: the tool store has no MariaDB"),
        ("example.org/own/thing:1", None, "the service s: nothing in the tool store stands in for the image example.org/own/thing:1"),
        ("example.org/own/thing:1", Some("PASSWORD"), "the service s: nothing in the tool store stands in for the image example.org/own/thing:1"),
    ] {
        let env: Vec<(&str, &str)> = password.map(|name| (name, "x")).into_iter().collect();
        let said = at_the_engine(image, &env).unwrap_err();
        assert!(said.contains(why), "{image} {password:?}: {said}");
    }
}

/// The scripts run here with programs that only write down their words.
#[cfg(unix)]
#[test]
fn what_a_workflow_says_of_a_service_is_no_part_of_its_script() {
    let bed = Scratch::for_test("begin");
    let program = |name: &str, text: &str| crate::scratch::write_exe(&bed.join(name), &format!("#!/bin/sh\n{text}\n")).unwrap();
    program("valkey-server", "printf '<%s>' \"$@\"");
    program("initdb", "mkdir -p \"$PGDATA\"; printf 'initdb'; printf '<%s>' \"$@\"");
    program("postgres", "printf 'postgres'; printf '<%s>' \"$@\"; if [ \"$1\" = --single ]; then cat; fi");
    let run = |begin: Begin| {
        let script = begin.script.replace("/tmp/", &format!("{}/", bed.display()));
        let path = format!("{}:/usr/bin:/bin", bed.display());
        let done = std::process::Command::new("bash").args(["-c", &script]).env("PATH", path).envs(begin.variables).current_dir(&*bed).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8(done.stdout).unwrap()
    };
    let hostile = "it's\"; touch marker; $(touch marker) `touch marker` *";
    let of = |image: &str, env: &[&str]| Service { image: image.to_string(), env: env.iter().map(|name| ((*name).to_string(), hostile.to_string())).collect(), ..Service::default() };
    let words = run(valkey(&of("bitnami/redis", &["REDIS_PASSWORD"])).unwrap());
    assert!(words.ends_with(&format!("<--save><><--appendonly><no><--requirepass><{hostile}>")), "{words}");
    let words = run(valkey(&of("redis", &[])).unwrap());
    assert!(words.ends_with("<--appendonly><no>"), "{words}");
    let words = run(postgres(&of("postgres", &["POSTGRES_USER", "POSTGRES_PASSWORD", "POSTGRES_DB"])).unwrap());
    assert!(words.starts_with(&format!("initdb<-U><{hostile}><--pwfile=")), "{words}");
    assert!(words.contains(&format!("CREATE DATABASE \"{}\";\n", hostile.replace('"', "\"\""))) && words.ends_with("<-k><><-c><fsync=off>"), "{words}");
    assert_eq!(std::fs::read_to_string(bed.join("pw")).unwrap(), hostile);
    assert!(std::fs::read_to_string(bed.join("pgdata/pg_hba.conf")).unwrap().ends_with("host all all all md5\n"));
    assert!(!bed.join("marker").exists());
}

#[cfg(unix)]
#[test]
fn postgres_is_ready_when_it_takes_a_session() {
    use std::io::{Read, Write};
    let asked = |answer: &'static [u8]| {
        let (mut here, mut there) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut heard = [0u8; 64];
            let got = there.read(&mut heard).unwrap();
            there.write_all(answer).unwrap();
            heard[..got].to_vec()
        });
        let ready = postgres_answers(&mut here);
        let heard = server.join().unwrap();
        assert_eq!((heard.len(), &heard[..8]), (heard[3] as usize, &[0, 0, 0, heard[3], 0, 3, 0, 0][..]));
        ready
    };
    assert!(asked(b"R\0\0\0\x17\0\0\0\x0aSCRAM-SHA-256\0\0") && asked(b"R\0\0\0\x08\0\0\0\0"));
    assert!(!asked(b"E\0\0\0\x20SFATAL\0C57P03\0Mstarting up\0\0") && !asked(b"E\0\0\0\x20SFATAL\0C53300\0\0") && !asked(b""));
}
