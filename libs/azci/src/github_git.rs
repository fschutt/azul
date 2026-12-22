//! git over https to the repository of the job (`github_api.rs`): `git push`, `git fetch`, `git ls-remote` and `gh pr checkout` as GitHub serves them.
//!
//! What is pushed goes into a repository of azci on this machine: the checkout and the clone of the person stay as they are, and nothing goes to
//! GitHub. That repository reads the objects of the clone, and has its refs written anew for each use: the branches and tags as the clone knows them
//! from the origin, the run's own, and what jobs have pushed (`github_kept.rs`).

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    door::{Asked, Provided, Reply},
    door_http::Answer,
    github_api::{broken, Local, Said},
    github_kept::REFS,
    repo_steps,
};

/// The repository that takes the pushes, in the folder of what this repository has here.
static DEPOT: &str = "pushed.git";
/// The most that one push sends and one fetch gets.
const LARGEST_PUSH: u64 = 1 << 30;
const LARGEST_QUESTION: u64 = 64 << 20;
/// The orders of one push, and the bytes of them.
const MOST_ORDERS: usize = 1_000;
const LONGEST_ORDERS: usize = 1 << 20;
/// The objects that one fetch asks for by name.
const MOST_WANTED: usize = 50_000;
/// What the repository of the pushes has on the disk: over the first number what no ref leads to goes, over the second it takes no push.
const TIDY_FROM: u64 = 2 << 30;
const LARGEST_DEPOT: u64 = 4 << 30;
/// The most memory that git takes for one object: a push of a few bytes can say that it holds a very large one.
pub static LARGEST_IN_MEMORY: (&str, &str) = ("GIT_ALLOC_LIMIT", "1g");
/// A git that serves a job and does not end is ended.
const LIMIT: Duration = Duration::from_secs(900);

/// One line of a push: a ref goes from one object to another. Zeros stand for none.
struct Order {
    new: String,
    full: String,
}

impl Order {
    fn deletes(&self) -> bool {
        self.new.bytes().all(|b| b == b'0')
    }
}

/// A line as git's protocol writes it.
fn packet(text: &[u8]) -> Vec<u8> {
    [format!("{:04x}", text.len() + 4).as_bytes(), text].concat()
}

/// One line of git's protocol.
enum Line {
    Text(Vec<u8>),
    /// The end of a part.
    Break,
    End,
}

fn next(from: &mut dyn Read) -> Result<Line, Answer> {
    let cut = || Answer::error(400, "azci: the request was cut");
    let mut size = [0u8; 4];
    let mut have = 0;
    while have < size.len() {
        match from.read(&mut size[have..]).map_err(|_| cut())? {
            0 if have == 0 => return Ok(Line::End),
            0 => return Err(cut()),
            some => have += some,
        }
    }
    let size = std::str::from_utf8(&size).ok().and_then(|text| usize::from_str_radix(text, 16).ok()).ok_or_else(cut)?;
    if size < 4 {
        return Ok(Line::Break);
    }
    let mut line = vec![0u8; size - 4];
    from.read_exact(&mut line).map_err(|_| cut())?;
    Ok(Line::Text(line))
}

fn is_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The orders in front of a push, and what the client can (`side-band-64k`).
fn orders(from: &mut dyn Read) -> Result<(Vec<Order>, String), Answer> {
    let (mut found, mut can, mut bytes) = (Vec::new(), String::new(), 0);
    while let Line::Text(line) = next(from)? {
        bytes += line.len();
        if bytes > LONGEST_ORDERS {
            return Err(Answer::error(413, "azci: one push changes too many refs"));
        }
        let mut halves = line.splitn(2, |b| *b == 0);
        let order = String::from_utf8_lossy(halves.next().unwrap_or(&[])).trim_end_matches('\n').to_string();
        if let Some(more) = halves.next() {
            can = String::from_utf8_lossy(more).into_owned();
        }
        // a clone with a cut history says where it is cut
        if order.starts_with("shallow ") {
            continue;
        }
        let parts: Vec<&str> = order.splitn(3, ' ').collect();
        match parts[..] {
            [old, new, full] if is_id(old) && is_id(new) && !full.is_empty() && found.len() < MOST_ORDERS => found.push(Order { new: new.to_string(), full: full.to_string() }),
            _ => return Err(Answer::error(400, "azci: the push cannot be read")),
        }
    }
    Ok((found, can))
}

/// The objects that a fetch asks for.
fn wanted(from: &mut dyn Read) -> Result<BTreeSet<String>, Answer> {
    let mut found = BTreeSet::new();
    loop {
        match next(from)? {
            Line::End => return Ok(found),
            Line::Break => {}
            Line::Text(line) => {
                let Some(id) = line.strip_prefix(b"want ").map(|rest| rest.split(|b| b.is_ascii_whitespace() || *b == 0).next().unwrap_or(&[])) else { continue };
                let id = String::from_utf8_lossy(id).into_owned();
                if !is_id(&id) || found.len() >= MOST_WANTED {
                    return Err(Answer::error(400, "azci: the fetch cannot be read"));
                }
                found.insert(id);
            }
        }
    }
}

/// Git keeps no branch `a` beside a branch `a/b`. Where the clone and the jobs have both, the run's own stays, and else the shorter one.
fn without_collisions(refs: &mut BTreeMap<String, String>, own: Option<&str>) {
    if let Some(own) = own.filter(|own| refs.contains_key(*own)) {
        refs.retain(|name, _| !own.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with('/')));
    }
    let all: BTreeSet<String> = refs.keys().cloned().collect();
    refs.retain(|name, _| !name.match_indices('/').any(|(at, _)| all.contains(&name[..at])));
}

/// The answer to a push that is refused as a whole, as git reads it: a reason beside each ref.
fn refused(orders: &[Order], why: &dyn Fn(&Order) -> &'static str, can: &str) -> Vec<u8> {
    let mut report = packet(b"unpack ok\n");
    for order in orders {
        report.extend(packet(format!("ng {} {}\n", order.full, why(order)).as_bytes()));
    }
    report.extend(b"0000");
    if !can.contains("side-band-64k") {
        return report;
    }
    let mut out: Vec<u8> = report.chunks(60_000).flat_map(|part| packet(&[&[1u8][..], part].concat())).collect();
    out.extend(b"0000");
    out
}

fn shown(full: &str) -> String {
    full.strip_prefix("refs/heads/").map(|name| format!("the branch {name}")).or_else(|| full.strip_prefix("refs/tags/").map(|name| format!("the tag {name}"))).unwrap_or_else(|| full.to_string())
}

/// What a git prints that reads `input`; `None`: it failed.
pub fn fed(command: &mut Command, input: &str) -> io::Result<Option<String>> {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let to = child.stdin.take();
    // both ways at once: git answers while it still reads
    let (sent, out) = std::thread::scope(|all| {
        let sent = all.spawn(move || to.map_or(Ok(()), |mut to| to.write_all(input.as_bytes())));
        let out = child.wait_with_output();
        (sent.join(), out)
    });
    let out = out?;
    let good = out.status.success() && matches!(sent, Ok(Ok(())));
    Ok(good.then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
}

/// Waits for a git that has got all of its input.
fn ended(child: &mut Child) -> bool {
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if began.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

impl Local {
    /// Where the objects of what was pushed lie: every look at the clone reads them too.
    pub fn pushed_objects(&self) -> Option<PathBuf> {
        Some(self.folder().join(DEPOT).join("objects")).filter(|folder| folder.is_dir())
    }

    fn in_depot(&self, depot: &Path, words: &[&str], input: &str) -> Result<String, Answer> {
        let mut command = Command::new("git");
        repo_steps::without_settings(&mut command);
        // `depot` writes the refs as files
        command.env(LARGEST_IN_MEMORY.0, LARGEST_IN_MEMORY.1).env("GIT_DEFAULT_REF_FORMAT", "files");
        let failed = |e: io::Error| broken(format!("git: {e}"));
        fed(command.arg("-C").arg(depot).args(words), input).map_err(failed)?.ok_or_else(|| broken(format!("git {}", words.first().unwrap_or(&""))))
    }

    /// The refs as GitHub would have them for this run.
    fn refs_for_git(&self) -> BTreeMap<String, String> {
        let here = self.refs_here();
        let mut found: BTreeMap<String, String> = ["heads", "tags"].into_iter().flat_map(|kind| self.objects(kind).into_iter().map(move |(name, id, _)| (format!("refs/{kind}/{name}"), id))).collect();
        // the run is on what the person has here, also before it was pushed
        if let (false, Some(full), Some(sha)) = (self.pull, self.facts.field("ref"), self.facts.field("sha").and_then(|sha| self.commit_of(sha))) {
            if (full.starts_with("refs/heads/") || full.starts_with("refs/tags/")) && !here.contains_key(full) && (full.starts_with("refs/heads/") || !found.contains_key(full)) {
                found.insert(full.to_string(), sha);
            }
        }
        for one in self.items().unwrap_or_default().iter().filter(|one| one["pull"] == true) {
            if let Some(sha) = one["head_sha"].as_str().and_then(|sha| self.commit_of(sha)) {
                found.insert(format!("refs/pull/{}/head", one["number"]), sha);
            }
        }
        without_collisions(&mut found, self.facts.field("ref"));
        found
    }

    /// The repository of the pushes with its settings and refs as they have to be now, and those refs.
    fn depot(&self) -> Result<(PathBuf, BTreeMap<String, String>), Answer> {
        let depot = self.folder().join(DEPOT);
        let failed = |path: &Path, e: &io::Error| broken(crate::fsio::io_error(path, e));
        let common = PathBuf::from(self.git_line(&["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok_or_else(|| broken("the clone is no git repository"))?);
        let format = self.git_line(&["rev-parse", "--show-object-format"]).unwrap_or_else(|| "sha1".to_string());
        if !depot.join("HEAD").is_file() {
            crate::private::make_folder(&depot).map_err(|e| failed(&depot, &e))?;
            self.in_depot(&depot, &["init", "-q", "--bare", "--template=", &format!("--object-format={format}")], "")?;
        }
        // written each time: what stands there is never what a job has put there
        let (version, extension) = if format == "sha256" { (1, "[extensions]\n\tobjectformat = sha256\n") } else { (0, "") };
        let settings = format!(
            "[core]\n\trepositoryformatversion = {version}\n\tbare = true\n\thooksPath = /dev/null\n\tlogAllRefUpdates = false\n\talternateRefsPrefixes = refs/none/\n{extension}[gc]\n\tauto = 0\n[receive]\n\tautogc = false\n\tfsckObjects = true\n\tmaxInputSize = {LARGEST_PUSH}\n\tshallowUpdate = false\n\thideRefs = refs/pull\n[uploadpack]\n\tallowReachableSHA1InWant = true\n"
        );
        crate::fsio::write_whole(&depot.join("config"), settings.as_bytes()).map_err(broken)?;
        crate::fsio::write_whole(&depot.join("objects/info/alternates"), format!("{}\n", common.join("objects").display()).as_bytes()).map_err(broken)?;
        match std::fs::read(common.join("shallow")) {
            Ok(cut) => crate::fsio::write_whole(&depot.join("shallow"), &cut).map_err(broken)?,
            Err(_) => _ = std::fs::remove_file(depot.join("shallow")),
        }
        self.drop_old_refs()?;
        let want = self.refs_for_git();
        // written as one file: what the pushes before have left there goes
        crate::own_lane::remove_tree(&depot.join("refs")).map_err(broken)?;
        crate::private::make_folder(&depot.join("refs")).map_err(|e| failed(&depot, &e))?;
        let packed: String = want.iter().map(|(name, id)| format!("{id} {name}\n")).collect();
        crate::fsio::write_whole(&depot.join("packed-refs"), format!("# pack-refs with: sorted \n{packed}").as_bytes()).map_err(broken)?;
        crate::fsio::write_whole(&depot.join("HEAD"), format!("ref: refs/heads/{}\n", self.main_branch()).as_bytes()).map_err(broken)?;
        Ok((depot, want))
    }

    /// Whether everything that a fetch asks for by name is history of the refs: the clone has more, which the person has shown to nobody.
    fn may_have(&self, depot: &Path, refs: &BTreeMap<String, String>, ids: &BTreeSet<String>) -> Result<bool, Answer> {
        let known: BTreeSet<&String> = refs.values().collect();
        let others: String = ids.iter().filter(|id| !known.contains(id)).map(|id| format!("{id}\n")).collect();
        if others.is_empty() {
            return Ok(true);
        }
        let kinds = self.in_depot(depot, &["cat-file", "--batch-check=%(objecttype)"], &others)?;
        Ok(kinds.lines().all(|kind| kind == "commit") && self.in_depot(depot, &["rev-list", "--max-count=1", "--stdin", "--not", "--all"], &others)?.is_empty())
    }

    /// A file without a name, for writing and for reading.
    fn scratch(&self) -> Result<(File, File), Answer> {
        let place = self.store.root.join("ci-door");
        crate::private::make_folder(&place).map_err(|e| broken(crate::fsio::io_error(&place, &e)))?;
        let path = place.join(format!("{}.git", crate::door_secrets::word("tmp-").map_err(broken)?));
        let failed = |e: io::Error| broken(crate::fsio::io_error(&path, &e));
        let to = crate::private::create_new(&path).map_err(failed)?;
        let back = File::open(&path).map_err(failed);
        let _ = std::fs::remove_file(&path);
        Ok((to, back?))
    }

    /// What the client sends, whole: a slow one keeps nobody waiting but itself.
    fn received(&self, asked: &Asked<'_>, body: &mut dyn Read, most: u64) -> Result<File, Answer> {
        let packed = asked.head.header("content-encoding").is_some_and(|how| how.eq_ignore_ascii_case("gzip"));
        let mut plain: Box<dyn Read + '_> = if packed { Box::new(flate2::read::MultiGzDecoder::new(body)) } else { Box::new(body) };
        let (mut to, back) = self.scratch()?;
        let bytes = io::copy(&mut (&mut plain).take(most + 1), &mut to).map_err(|e| broken(format!("the request: {e}")))?;
        if bytes > most { Err(Answer::error(413, "azci: the request is too large")) } else { Ok(back) }
    }

    /// Runs one of git's two servers with the input of the client. Its output is a file without a name.
    fn serve(&self, depot: &Path, words: &[&str], asked: &Asked<'_>, first: &[u8], input: Stdio) -> Result<(File, u64), Answer> {
        let (mut out, back) = self.scratch()?;
        let failed = |e: io::Error| broken(format!("git: {e}"));
        out.write_all(first).map_err(failed)?;
        let mut command = Command::new("git");
        repo_steps::without_settings(&mut command);
        command.env(LARGEST_IN_MEMORY.0, LARGEST_IN_MEMORY.1);
        if let Some(version) = protocol(asked) {
            command.env("GIT_PROTOCOL", version);
        }
        let mut child = command.args(words).arg(depot).stdin(input).stdout(out).stderr(Stdio::null()).spawn().map_err(failed)?;
        if !ended(&mut child) {
            return Err(broken("git could not serve this request"));
        }
        let bytes = back.metadata().map_err(failed)?.len();
        Ok((back, bytes))
    }

    /// Where a ref was pushed to; `None`: it is gone.
    fn note_ref(&self, full: &str, id: Option<&str>) -> Result<(), Answer> {
        let real = self.real_ref(full);
        self.change_kept(REFS, full, |one| {
            *one = if id.map(str::to_string) == real { Value::Null } else { self.moved(id, real) };
            Ok(())
        })
    }

    fn push(&self, asked: &Asked<'_>, mut input: File) -> Said {
        let (orders, can) = orders(&mut BufReader::new(&input))?;
        let whole = |body: Vec<u8>| Answer { status: 200, headers: headers_of("git-receive-pack", "result"), body };
        if orders.is_empty() {
            return Ok(Provided::whole(whole(Vec::new())));
        }
        let is_odd = |order: &Order| !crate::github_more::is_ref(&order.full);
        if orders.iter().any(is_odd) {
            let why = |order: &Order| if is_odd(order) { "azci keeps branches and tags with plain names" } else { "another ref of the same push was refused" };
            return Ok(Provided::whole(whole(refused(&orders, &why, &can))));
        }
        let (depot, _) = self.depot()?;
        let objects = depot.join("objects");
        if crate::own_lane::bytes_of(&objects) > TIDY_FROM {
            self.in_depot(&depot, &["gc", "-q", "--prune=now"], "")?;
            if crate::own_lane::bytes_of(&objects) > LARGEST_DEPOT {
                return Ok(Provided::whole(whole(refused(&orders, &|_| "azci keeps no more pushes of this repository: delete branches that jobs have pushed", &can))));
            }
        }
        input.rewind().map_err(|e| broken(format!("the push: {e}")))?;
        let (file, bytes) = self.serve(&depot, &["receive-pack", "--stateless-rpc"], asked, &[], input.into())?;
        let refs = self.in_depot(&depot, &["for-each-ref", "--format=%(refname) %(objectname)"], "")?;
        let refs: BTreeMap<&str, &str> = refs.lines().filter_map(|line| line.split_once(' ')).collect();
        let mut wrote = Vec::new();
        for order in &orders {
            let now = refs.get(order.full.as_str()).copied();
            if order.deletes() && now.is_none() {
                self.note_ref(&order.full, None)?;
                wrote.push(format!("{} is gone, on this machine: nothing went to GitHub", shown(&order.full)));
            } else if now == Some(order.new.as_str()) {
                self.note_ref(&order.full, Some(&order.new))?;
                wrote.push(format!("{} at {}, pushed to this machine: nothing went to GitHub", shown(&order.full), &order.new[..10]));
            }
        }
        Ok(Provided { reply: Reply::File { headers: headers_of("git-receive-pack", "result"), file, bytes }, wrote: (!wrote.is_empty()).then(|| wrote.join("; ")), unknown: None })
    }

    /// A call of git over https; `rest` is what follows the name of the repository.
    pub fn git_over_https(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Said {
        let service = match rest {
            ["info", "refs"] => asked.asks("service").unwrap_or(""),
            _ => rest.first().copied().unwrap_or(""),
        };
        let pushes = match service {
            "git-receive-pack" => true,
            "git-upload-pack" => false,
            _ => return Err(Answer::error(403, "Please upgrade your git client.")),
        };
        let login = self.token(asked);
        // a checkout that keeps no login leaves a push without one
        if login == Some(false) || (pushes && login.is_none() && self.no_login && !asked.person) {
            return Ok(Provided::whole(text(401, "Invalid username or token.").with("WWW-Authenticate", "Basic realm=\"GitHub\"")));
        }
        if pushes && (self.pull || (!asked.person && self.rights.may_write(&["contents"]) == Some(false))) {
            return Ok(Provided::whole(text(403, &format!("Permission to {}.git denied to github-actions[bot].", self.repository))));
        }
        let folder = self.folder();
        crate::private::make_folder(&folder).map_err(|e| broken(crate::fsio::io_error(&folder, &e)))?;
        let input = match rest {
            ["info", "refs"] => None,
            _ => Some(self.received(asked, body, if pushes { LARGEST_PUSH + LONGEST_ORDERS as u64 } else { LARGEST_QUESTION })?),
        };
        // one at a time: the refs that one git reads are not written for another meanwhile
        let held = crate::fsio::lock_file_for(&folder.join("pushed.lock"), LIMIT).map_err(broken)?;
        if held.is_none() {
            return Err(Answer::error(503, "azci: other jobs of this repository push and fetch for too long"));
        }
        let said = self.serviced(asked, service, input)?;
        // GitHub allows a push by the settings of the repository when the workflow says nothing
        if said.wrote.is_some() && !asked.person && self.rights.may_write(&["contents"]).is_none() { crate::github_api::but(Ok(said), crate::github_api::ALLOWED) } else { Ok(said) }
    }

    fn serviced(&self, asked: &Asked<'_>, service: &str, input: Option<File>) -> Said {
        let Some(mut input) = input else {
            let (depot, _) = self.depot()?;
            // the newer protocol has no line about the service in front
            let newer = service == "git-upload-pack" && protocol(asked).is_some_and(|version| version.split(':').any(|word| word == "version=2"));
            let first = if newer { Vec::new() } else { [packet(format!("# service={service}\n").as_bytes()), b"0000".to_vec()].concat() };
            let (file, bytes) = self.serve(&depot, &[&service[4..], "--stateless-rpc", "--advertise-refs"], asked, &first, Stdio::null())?;
            return Ok(Provided { reply: Reply::File { headers: headers_of(service, "advertisement"), file, bytes }, wrote: None, unknown: None });
        };
        if service == "git-receive-pack" {
            return self.push(asked, input);
        }
        let ids = wanted(&mut BufReader::new(&input))?;
        let (depot, refs) = self.depot()?;
        if !self.may_have(&depot, &refs, &ids)? {
            let body = packet(b"ERR upload-pack: not our ref");
            return Ok(Provided::whole(Answer { status: 200, headers: headers_of(service, "result"), body }));
        }
        input.rewind().map_err(|e| broken(format!("the fetch: {e}")))?;
        let (file, bytes) = self.serve(&depot, &["upload-pack", "--stateless-rpc"], asked, &[], input.into())?;
        Ok(Provided { reply: Reply::File { headers: headers_of(service, "result"), file, bytes }, wrote: None, unknown: None })
    }
}

fn protocol<'a>(asked: &'a Asked<'_>) -> Option<&'a str> {
    asked.head.header("git-protocol").filter(|version| version.len() <= 200 && version.bytes().all(|b| b.is_ascii_alphanumeric() || b"=:-_.".contains(&b)))
}

fn text(status: u16, words: &str) -> Answer {
    Answer { status, headers: vec![("Content-Type".to_string(), "text/plain; charset=utf-8".to_string())], body: words.as_bytes().to_vec() }
}

fn headers_of(service: &str, what: &str) -> Vec<(String, String)> {
    vec![("Content-Type".to_string(), format!("application/x-{service}-{what}")), ("Cache-Control".to_string(), "no-cache, max-age=0, must-revalidate".to_string())]
}

#[cfg(test)]
#[path = "github_git_test.rs"]
mod tests;
