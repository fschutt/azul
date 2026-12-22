use super::*;
use crate::{scratch::Scratch, workflow};

fn job(services: &str, run: &str) -> workflow::Job {
    let text = format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    services:\n{services}    steps:\n      - run: {run}\n");
    workflow::read(&text, "t.yml", &workflow::Options::default()).unwrap().jobs.remove(0)
}

#[test]
fn a_service_is_read_with_its_ports_and_a_step_reads_which_port_it_got() {
    let job = job(
        "      redis:\n        image: redis:7-alpine\n        ports: ['16379:6379', 6380, '127.0.0.1:9000:9001/tcp']\n        env: { REDIS_PASSWORD: it's }\n        options: --health-cmd \"redis-cli ping\"\n      cache:\n        image: valkey/valkey\n        ports: [6379/tcp]\n",
        "\"echo ${{ job.services.redis.ports['6379'] }} ${{ job.services.redis.ports[6380] }} ${{ job.services.cache.ports['6379'] }}\"",
    );
    assert_eq!(job.services[0].ports, Some(vec![(16_379, 6379), (FIRST_FREE, 6380), (9000, 9001)]));
    assert_eq!(job.services[1].ports, Some(vec![(FIRST_FREE + 1, 6379)]));
    assert!(matches!(&job.steps[0].what, workflow::What::Run { script, .. } if script == "echo 16379 32768 32769"), "{:?}", job.steps[0].what);
    assert_eq!(tools(&job.services).unwrap(), ["wasix-valkey", "wasix-valkey"]);
    assert!(valkey(&job.services[0]).unwrap().ends_with("--requirepass 'it'\\''s'"), "{}", valkey(&job.services[0]).unwrap());
}

#[test]
fn what_nothing_stands_in_for_is_said_with_its_reason() {
    let why = |image: &str| tools(&job(&format!("      db:\n        image: {image}\n"), "echo").services).unwrap_err();
    for (image, words) in [
        ("postgres:16", "one user at a time"), ("docker.io/library/postgres", "one user at a time"), ("mysql:8", "no MariaDB"), ("redis/redis-stack-server:latest", "Redis Stack"),
        ("elasticsearch:8", "nothing in the tool store stands in for the image elasticsearch:8"),
    ] {
        assert!(why(image).starts_with("the service db: ") && why(image).contains(words), "{image}: {}", why(image));
    }
    assert!(tools(&job("      r:\n        image: redis\n        ports: [53/udp]\n", "echo").services).unwrap_err().contains("no TCP port"));
    assert!(tools(&job("      r:\n        image: redis\n        env: { REDIS_PASSWORD: '${{ secrets.P }}' }\n", "echo").services).unwrap_err().contains("not known before the run"));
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
    drop(loopback);
    assert!(!lock.exists() && job.cancel_requested());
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
