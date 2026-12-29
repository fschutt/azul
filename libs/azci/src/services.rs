//! `services:` of a job in WASM: the database or the cache that its steps talk to.
//!
//! Each service is a guest of its own beside the steps. What it listens on is a Unix socket in a folder that only this user may open
//! (`--net-loopback` of the engine), never a port of the machine: nobody else reaches it, and two jobs have the same port side by side. The steps
//! of a job on a runner find it at `localhost:PORT` by its `ports:`, those of a job in a container by its name, as at GitHub. A service has no way
//! out, and it ends with its job, however that ends.
//!
//! The image is not run. A package of the tool store stands in for it, and the run says which one, and that its version is another one when it is.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    docker_image::Image,
    expr::{Context, Value},
    job::{Job, Spec, Store},
    runner,
};

/// The first port of the machine that a service gets whose `ports:` names none: GitHub takes a free one, and a step reads which.
const FIRST_FREE: u16 = 32_768;
const MOST: usize = 20;
/// The longest path that the folder of a job is made in, and when one that nobody holds is an old one.
const LONGEST_ABOVE: usize = 72;
const LEFT: Duration = Duration::from_secs(60);
/// The longest that a job waits for a service.
const READY: Duration = Duration::from_secs(300);
/// The end of a service that was asked to end.
const ENDS: Duration = Duration::from_secs(10);

/// Why a job with services does not run on an engine of before.
pub static NO_NETWORK: &str = "the engine of this machine has no network inside of a job (azci update brings a newer one)";

/// A service as the workflow names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service {
    /// Its key: its name in the network of a job in a container.
    pub key: String,
    pub image: String,
    pub env: Vec<(String, String)>,
    /// The port at the job, and the one of the service. `None`: `ports:` names something that is no TCP port.
    pub ports: Option<Vec<(u16, u16)>>,
    /// The words of `options`.
    pub options: String,
    /// Why nobody can say what this service is.
    pub odd: Option<String>,
}

impl Service {
    /// `ports:` of a workflow: `6379`, `6379/tcp`, `16379:6379`, `127.0.0.1:16379:6379`. `None`: a port that is no TCP port.
    pub fn ports_of(texts: &[String], next: &mut u16) -> Option<Vec<(u16, u16)>> {
        let number = |text: &str| text.parse::<u16>().ok().filter(|port| *port > 0);
        texts
            .iter()
            .map(|text| {
                let text = text.strip_suffix("/tcp").unwrap_or(text);
                let parts: Vec<&str> = text.rsplitn(3, ':').collect();
                let own = number(parts.first()?)?;
                let at_job = match parts.get(1) {
                    Some(port) => number(port)?,
                    None => {
                        *next += 1;
                        *next - 1
                    }
                };
                Some((at_job, own))
            })
            .collect()
    }

    /// What `${{ job.services.redis.ports['6379'] }}` is.
    pub fn put(&self, context: &mut Context) {
        for (at_job, own) in self.ports() {
            context.set(&format!("job.services.{}.ports.{own}", self.key), Value::Text(at_job.to_string()));
        }
    }

    fn ports(&self) -> &[(u16, u16)] {
        self.ports.as_deref().unwrap_or_default()
    }

    fn env(&self, name: &str) -> Option<&str> {
        self.env.iter().rev().find(|(there, _)| there == name).map(|(_, value)| value.as_str())
    }
}

/// The first port that is free for the services of a job.
pub fn first_port() -> u16 {
    FIRST_FREE
}

/// How the server of a service begins.
struct Begin {
    /// Always the same text: what the workflow says stands in the variables.
    script: &'static str,
    variables: Vec<(String, String)>,
}

/// `$AZCI_MORE` is without quotes: it is several words, and `set -f` keeps a `*` in it as it is.
static VALKEY: &str = "\
set -f
exec valkey-server --bind 0.0.0.0 --port 6379 --protected-mode no --save '' --appendonly no ${AZCI_PASSWORD:+--requirepass \"$AZCI_PASSWORD\"} $AZCI_MORE";

/// What the entrypoint of the image does: a cluster with its user and its database, and then the server. The guest has no rules of a language,
/// so the locale is the one that PostgreSQL brings itself: upper and lower know every letter, and text sorts by code point.
///
/// `pg_hba.conf` takes the place of the lines of initdb, which let every address of the loopback in without a password.
static POSTGRES: &str = "\
set -ef
export PGDATA=/tmp/pgdata
printf %s \"$AZCI_PASSWORD\" > /tmp/pw
initdb -U \"$AZCI_USER\" --pwfile=/tmp/pw -A trust --no-sync --locale=C --locale-provider=builtin --builtin-locale=C.UTF-8 -E UTF8 $AZCI_MORE -D \"$PGDATA\"
printf 'local all all trust\\nhost all all all %s\\n' \"$AZCI_METHOD\" > \"$PGDATA/pg_hba.conf\"
if [ -n \"$AZCI_CREATE\" ]; then
    printf '%s\\n' \"$AZCI_CREATE\" | postgres --single -j -D \"$PGDATA\" postgres
fi
exec postgres -D \"$PGDATA\" -h 0.0.0.0 -p 5432 -k '' -c fsync=off";

/// The engine refuses to start with a variable that has no value (`--env AZCI_MORE=`). An empty one is left out: both scripts read a missing one as empty.
fn variables<const N: usize>(pairs: [(&str, &str); N]) -> Vec<(String, String)> {
    pairs.into_iter().filter(|(_, value)| !value.is_empty()).map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

/// A package of the store that is a server.
struct Kind {
    /// The names of images, without a registry.
    images: &'static [&'static str],
    tool: &'static str,
    /// What a person calls it, with its version.
    title: &'static str,
    /// The first number of the version that a tag names when it asks for this one.
    major: &'static str,
    port: u16,
    /// What is another thing here than in the image, in the words of the log.
    differs: &'static str,
    begin: fn(&Service) -> Result<Begin, String>,
    #[cfg(unix)]
    answers: fn(&mut std::os::unix::net::UnixStream) -> bool,
}

static KINDS: [Kind; 2] = [Kind {
    images: &["redis", "redis/redis", "valkey/valkey", "bitnami/redis", "bitnami/valkey"],
    tool: "wasix-valkey",
    title: "Valkey 9.2",
    major: "9",
    port: 6379,
    differs: "",
    begin: valkey,
    #[cfg(unix)]
    answers: valkey_answers,
}, Kind {
    images: &["postgres", "bitnami/postgresql"],
    tool: "postgresql",
    title: "PostgreSQL 18",
    major: "18",
    port: 5432,
    differs: "; it sorts text by code point, not by the rules of a language",
    begin: postgres,
    #[cfg(unix)]
    answers: postgres_answers,
}];

/// Images that people name and that nothing stands in for yet, with the reason.
static NOT_YET: [(&[&str], &str); 3] = [
    (&["postgis/postgis", "pgvector/pgvector", "timescale/*"], "the tool store has no PostgreSQL with this extension"),
    (&["mysql", "mysql/mysql-server", "mariadb", "bitnami/mysql", "bitnami/mariadb"], "the tool store has no MariaDB"),
    (&["redis/redis-stack", "redis/redis-stack-server"], "the modules of Redis Stack are not in the tool store"),
];

fn valkey(service: &Service) -> Result<Begin, String> {
    // the images of Bitnami read a password from the variables, and the official ones do not
    let reads = Image::parse(&service.image).is_ok_and(|image| image.name.starts_with("bitnami/"));
    let password = service.env("REDIS_PASSWORD").or_else(|| service.env("VALKEY_PASSWORD")).filter(|text| reads && !text.is_empty());
    let more = service.env("VALKEY_EXTRA_FLAGS").unwrap_or("");
    if !more.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_=.: ".contains(&b)) {
        return Err("VALKEY_EXTRA_FLAGS holds more than plain words".to_string());
    }
    Ok(Begin { script: VALKEY, variables: variables([("AZCI_PASSWORD", password.unwrap_or_default()), ("AZCI_MORE", more)]) })
}

#[cfg(unix)]
fn valkey_answers(stream: &mut std::os::unix::net::UnixStream) -> bool {
    use std::io::{Read, Write};
    let mut answer = [0u8; 7];
    // one with a password says `-NOAUTH`, and while it reads its files `-LOADING`
    stream.write_all(b"PING\r\n").is_ok() && stream.read_exact(&mut answer).is_ok() && (answer == *b"+PONG\r\n" || answer.starts_with(b"-NOAUTH"))
}

fn postgres(service: &Service) -> Result<Begin, String> {
    let given = |names: [&str; 2]| names.iter().find_map(|name| service.env(name)).filter(|text| !text.is_empty());
    let user = given(["POSTGRES_USER", "POSTGRESQL_USERNAME"]).unwrap_or("postgres");
    let database = given(["POSTGRES_DB", "POSTGRESQL_DATABASE"]).unwrap_or(user);
    let trusts = service.env("POSTGRES_HOST_AUTH_METHOD") == Some("trust");
    let password = given(["POSTGRES_PASSWORD", "POSTGRESQL_PASSWORD"]);
    if password.is_none() && !trusts {
        return Err("the image does not start without POSTGRES_PASSWORD, and neither does azci".to_string());
    }
    let more = service.env("POSTGRES_INITDB_ARGS").unwrap_or("");
    if !more.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_=. ".contains(&b)) {
        return Err("POSTGRES_INITDB_ARGS holds more than plain words".to_string());
    }
    // the cluster has a database `postgres` from the beginning
    let create = if database == "postgres" { String::new() } else { format!("CREATE DATABASE \"{}\";", database.replace('"', "\"\"")) };
    // `md5` takes the password as it is kept: by SCRAM, or as MD5 where POSTGRES_INITDB_ARGS asks for that
    let method = if trusts { "trust" } else { "md5" };
    let given = [("AZCI_USER", user), ("AZCI_PASSWORD", password.unwrap_or("none")), ("AZCI_CREATE", &create), ("AZCI_METHOD", method), ("AZCI_MORE", more)];
    Ok(Begin { script: POSTGRES, variables: variables(given) })
}

/// Asks for a session: a server that takes one asks for the password or lets the user in. While it starts or reads its log again it says 57P03.
#[cfg(unix)]
fn postgres_answers(stream: &mut std::os::unix::net::UnixStream) -> bool {
    use std::io::{Read, Write};
    let words = b"user\0postgres\0database\0postgres\0\0";
    let mut asked = Vec::from((words.len() as u32 + 8).to_be_bytes());
    asked.extend(196_608u32.to_be_bytes());
    asked.extend(words);
    let mut answer = [0u8; 1];
    stream.write_all(&asked).is_ok() && stream.read_exact(&mut answer).is_ok() && answer == *b"R"
}

fn kind_of(service: &Service) -> Result<(&'static Kind, Image), String> {
    let named = |why: String| format!("the service {}: {why}", service.key);
    let image = Image::parse(&service.image).map_err(named)?;
    let name = image.name.strip_prefix("library/").unwrap_or(&image.name).to_string();
    if let Some(kind) = KINDS.iter().find(|kind| kind.images.contains(&name.as_str())) {
        return Ok((kind, image));
    }
    let known = NOT_YET.iter().find(|(names, _)| names.iter().any(|known| known.strip_suffix('*').map_or(*known == name, |start| name.starts_with(start))));
    Err(named(known.map_or_else(|| format!("nothing in the tool store stands in for the image {}", image.text), |(_, why)| (*why).to_string())))
}

/// The tools of the store that the services of a job are, or why one of them is not to be had.
pub fn tools(services: &[Service]) -> Result<Vec<String>, String> {
    if services.len() > MOST {
        return Err(format!("the job has {} services, and at most {MOST} are started", services.len()));
    }
    let of = |service: &Service| {
        if let Some(why) = &service.odd {
            return Err(why.clone());
        }
        if service.ports.is_none() {
            return Err(format!("the service {}: its ports: name something that is no TCP port", service.key));
        }
        if let Some((name, _)) = service.env.iter().find(|(_, value)| value.contains("${{")) {
            return Err(format!("the service {}: {name} is not known before the run, as a secret is not", service.key));
        }
        let (kind, _) = kind_of(service)?;
        (kind.begin)(service).map_err(|why| format!("the service {}: {why}", service.key))?;
        Ok(kind.tool.to_string())
    };
    services.iter().map(of).collect()
}

/// What stands in for the image, in the words of the log.
fn title(kind: &Kind, image: &Image) -> String {
    let asked = image.version().split('.').next().unwrap_or("");
    // Redis 7 and Valkey 9 speak one protocol, and still a job may have wanted the older one
    let other = if asked.is_empty() || asked == kind.major { "" } else { ", another version than the workflow names" };
    format!("{} for {}{other}{}", kind.title, image.text, kind.differs)
}

/// What runs in the place of the images of a job, a line for each service: said at the start of a run.
pub fn told(services: &[Service]) -> Vec<String> {
    services.iter().filter_map(|service| kind_of(service).ok().map(|(kind, image)| format!("the service {} is {}", service.key, title(kind, &image)))).collect()
}

/// The network inside of a job: a folder for its steps, and one for each service.
pub struct Loopback {
    folder: PathBuf,
    /// Held as long as this process lives: a service whose job is gone ends.
    _alive: crate::fsio::Lock,
}

impl Loopback {
    /// In the folder of the login, else in the one for temporary files. After `su` the first one is that of somebody else.
    pub fn new() -> Result<Loopback, String> {
        let above = [std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from), Some(std::env::temp_dir()), Some(PathBuf::from("/tmp"))];
        Loopback::in_one_of(above.into_iter().flatten())
    }

    /// In the first of these folders in which azci can make one that only this user writes in. Without one the job does not start: whoever writes there
    /// answers in the place of its services.
    fn in_one_of(all: impl Iterator<Item = PathBuf>) -> Result<Loopback, String> {
        let mut whys: Vec<String> = Vec::new();
        for above in all.filter(|above| above.is_absolute()) {
            match Loopback::below(&above) {
                Ok(loopback) => return Ok(loopback),
                Err(why) if whys.contains(&why) => {}
                Err(why) => whys.push(why),
            }
        }
        Err(format!("the job has no folder for its network in which only this user writes: {}", whys.join("; ")))
    }

    fn below(above: &Path) -> Result<Loopback, String> {
        let above = above.canonicalize().map_err(|e| crate::fsio::io_error(above, &e))?;
        // the name of a Unix socket is short
        if above.as_os_str().len() > LONGEST_ABOVE {
            return Err(format!("{}: the path is too long for the network inside of a job", above.display()));
        }
        sweep(&above);
        let folder = crate::private::make_own_folder(&above, &crate::door_secrets::word("azci-")?.chars().take(17).collect::<String>())?;
        let job = folder.join("job");
        crate::private::make_folder(&job).map_err(|e| crate::fsio::io_error(&job, &e))?;
        let alive = crate::fsio::lock_file(&folder.join("alive"))?.ok_or("the lock of the services is taken")?;
        Ok(Loopback { folder, _alive: alive })
    }

    /// The folder of the steps of the job.
    pub fn of_the_job(&self) -> PathBuf {
        self.folder.join("job")
    }

    fn of_a_service(&self, at: usize) -> PathBuf {
        self.folder.join(at.to_string())
    }
}

/// Removes what jobs of this user left that were killed: nobody holds their lock. A server that is still there ends when its folder goes. A folder of another
/// account is not looked into, whatever its name is.
fn sweep(above: &Path) {
    let is_ours = |entry: &std::fs::DirEntry| entry.file_name().to_string_lossy().starts_with("azci-") && crate::private::check_own(&entry.path()).is_ok();
    for entry in std::fs::read_dir(above).into_iter().flatten().flatten().filter(is_ours) {
        let alive = entry.path().join("alive");
        let is_old = alive.symlink_metadata().and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > LEFT);
        if is_old && matches!(crate::fsio::lock_file(&alive), Ok(Some(_))) {
            let _ = crate::own_lane::remove_tree(&entry.path());
        }
    }
}

/// The ports on which a step listened that has ended: the server went with the step, and the next one finds nobody there.
pub fn ended_with_the_step(folder: &Path) -> Vec<u16> {
    let mut ports = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        #[cfg(unix)]
        let is_server = entry.file_type().is_ok_and(|kind| std::os::unix::fs::FileTypeExt::is_socket(&kind));
        #[cfg(not(unix))]
        let is_server = false;
        let name = entry.file_name().to_string_lossy().trim_end_matches(".6").parse::<u16>();
        if let (true, Ok(port)) = (is_server, name) {
            ports.insert(port);
            let _ = std::fs::remove_file(entry.path());
        }
    }
    ports.into_iter().collect()
}

impl Drop for Loopback {
    fn drop(&mut self) {
        let _ = crate::own_lane::remove_tree(&self.folder);
    }
}

/// The services of a job while its steps run.
pub struct Running {
    jobs: Vec<(String, Job)>,
}

/// The folder of each service by its name, for a job in a container: it asks for `redis:6379`.
pub fn by_name(services: &[Service], loopback: &Loopback) -> BTreeMap<String, PathBuf> {
    services.iter().enumerate().map(|(at, service)| (service.key.to_ascii_lowercase(), loopback.of_a_service(at))).collect()
}

/// The two names of a port in a folder of sockets: a server listens on one family of addresses or on both.
fn names_of(port: u16) -> [String; 2] {
    ["", ".6"].map(|end| format!("{port}{end}"))
}

/// The sockets of the services that a step on a runner finds at `localhost:PORT`. The steps have links to them in their own folder.
pub fn sockets(services: &[Service], loopback: &Loopback) -> Vec<PathBuf> {
    let of = |(at, service): (usize, &Service)| service.ports().iter().flat_map(|(_, own)| names_of(*own)).map(|name| loopback.of_a_service(at).join(name)).collect::<Vec<_>>();
    services.iter().enumerate().flat_map(of).collect()
}

/// Starts the services and waits until each one answers. `like`: what every guest of the job has. `via`: the way of a service to the door, which
/// is closed to it.
#[cfg(unix)]
pub fn start(store: &Store, like: &Spec, services: &[Service], in_container: bool, loopback: &Loopback, via: &mut dyn FnMut(&str) -> Result<crate::door_guest::Via, String>, say: &dyn Fn(&str)) -> Result<Running, String> {
    let mut running = Running { jobs: Vec::new() };
    for (at, service) in services.iter().enumerate() {
        let (kind, image) = kind_of(service)?;
        let folder = loopback.of_a_service(at);
        crate::private::make_folder(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
        if !in_container {
            for (at_job, own) in service.ports() {
                for (at_job_name, own_name) in names_of(*at_job).into_iter().zip(names_of(*own)) {
                    let link = loopback.of_the_job().join(at_job_name);
                    std::os::unix::fs::symlink(folder.join(own_name), &link).map_err(|_| format!("the service {}: the port {at_job} of the job is taken by another service", service.key))?;
                }
            }
        }
        let tools = crate::tool_use::fetch_for_job(store, &[kind.tool.to_string()], &mut crate::secrets::Wanted::default())?;
        let Begin { script, variables } = (kind.begin)(service)?;
        let spec = Spec { command: script.to_string(), tools, packages: Vec::new(), variables, seed: None, outputs: false, trace: false, ..like.clone() };
        let job = runner::prepare(store, &spec, crate::rights::Asked::Judged, |_| Ok(()))?;
        job.ends_with(&loopback.folder.join("alive")).map_err(|e| e.to_string())?;
        crate::door_guest::note(&job.work(), Some(&crate::door_guest::Via { loopback: Some(folder), ..via(&format!("service {}", service.key))? }))?;
        runner::launch(store, &job, &[])?;
        running.jobs.push((format!("{}: {}", service.key, title(kind, &image)), job));
    }
    for (at, service) in services.iter().enumerate() {
        let (kind, _) = kind_of(service)?;
        let (said, job) = &running.jobs[at];
        let began = Instant::now();
        let folder = loopback.of_a_service(at);
        loop {
            if is_ready(kind, &folder) {
                break;
            }
            if job.state().status.is_final() || began.elapsed() > READY {
                let why = if began.elapsed() > READY { format!("it did not answer in {} s", READY.as_secs()) } else { "it ended".to_string() };
                return Err(format!("the service {said}: {why}; its log: azci logs {}\n{}", job.code, crate::stepwise::last_lines(&job.log_path())));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let at_job: Vec<String> = if in_container { vec![format!("{}:{}", service.key, kind.port)] } else { service.ports().iter().map(|(at_job, _)| format!("localhost:{at_job}")).collect() };
        let place = if at_job.is_empty() { "no port of it is open to the job".to_string() } else { at_job.join(", ") };
        say(&format!("the service {said}: ready after {:.1} s, {place} (azci logs {})", began.elapsed().as_secs_f64(), job.code));
    }
    Ok(running)
}

#[cfg(not(unix))]
pub fn start(_: &Store, _: &Spec, _: &[Service], _: bool, _: &Loopback, _: &mut dyn FnMut(&str) -> Result<crate::door_guest::Via, String>, _: &dyn Fn(&str)) -> Result<Running, String> {
    Err("services: need Unix sockets, which this system does not have for azci".to_string())
}

#[cfg(unix)]
fn is_ready(kind: &Kind, folder: &Path) -> bool {
    [kind.port.to_string(), format!("{}.6", kind.port)].iter().any(|name| {
        std::os::unix::net::UnixStream::connect(folder.join(name)).is_ok_and(|mut stream| {
            let wait = Some(Duration::from_secs(2));
            stream.set_read_timeout(wait).is_ok() && stream.set_write_timeout(wait).is_ok() && (kind.answers)(&mut stream)
        })
    })
}

impl Drop for Running {
    fn drop(&mut self) {
        for (_, job) in &self.jobs {
            let _ = job.request_cancel();
        }
        let began = Instant::now();
        while began.elapsed() < ENDS && self.jobs.iter().any(|(_, job)| !job.state().status.is_final()) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
#[path = "services_test.rs"]
mod tests;
