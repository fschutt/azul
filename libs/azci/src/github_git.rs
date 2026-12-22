//! git over https to the repository of the job (`github_api.rs`): `git push`, `git fetch`, `git ls-remote` and `gh pr checkout` as GitHub serves them.
//!
//! What is pushed goes into a repository of azci on this machine: the checkout and the clone of the person stay as they are, and nothing goes to
//! GitHub. That repository reads the objects of the clone, and has its refs written anew for each use: the branches and tags as the clone knows them
//! from the origin, the run's own, and what jobs have pushed (`github_kept.rs`).

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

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

/// Reads one line and adds its bytes to `raw`. `None`: the end of a part.
fn next(from: &mut dyn Read, raw: &mut Vec<u8>) -> Result<Option<Vec<u8>>, Answer> {
    let cut = || Answer::error(400, "azci: the push was cut");
    let mut size = [0u8; 4];
    let mut have = 0;
    while have < size.len() {
        match from.read(&mut size[have..]).map_err(|_| cut())? {
            0 if have == 0 => return Ok(None),
            0 => return Err(cut()),
            some => have += some,
        }
    }
    raw.extend(size);
    let size = std::str::from_utf8(&size).ok().and_then(|text| usize::from_str_radix(text, 16).ok()).ok_or_else(cut)?;
    if size < 4 {
        return Ok(None);
    }
    let mut line = vec![0u8; size - 4];
    from.read_exact(&mut line).map_err(|_| cut())?;
    raw.extend(&line);
    if raw.len() > LONGEST_ORDERS {
        return Err(Answer::error(413, "azci: one push changes too many refs"));
    }
    Ok(Some(line))
}

/// The orders in front of a push, what the client can (`side-band-64k`), and the bytes that were read.
fn orders(from: &mut dyn Read) -> Result<(Vec<Order>, String, Vec<u8>), Answer> {
    let (mut found, mut can, mut raw) = (Vec::new(), String::new(), Vec::new());
    while let Some(line) = next(from, &mut raw)? {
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
        let is_id = |id: &str| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
        match parts[..] {
            [old, new, full] if is_id(old) && is_id(new) && !full.is_empty() && found.len() < MOST_ORDERS => found.push(Order { new: new.to_string(), full: full.to_string() }),
            _ => return Err(Answer::error(400, "azci: the push cannot be read")),
        }
    }
    Ok((found, can, raw))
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
        let failed = |e: io::Error| broken(format!("git: {e}"));
        let mut child = command.arg("-C").arg(depot).args(words).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(failed)?;
        if let Some(mut to) = child.stdin.take() {
            to.write_all(input.as_bytes()).map_err(failed)?;
        }
        let out = child.wait_with_output().map_err(failed)?;
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(broken(format!("git {}", words.first().unwrap_or(&"")))) }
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
        found
    }

    /// The repository of the pushes with its settings and refs as they have to be now.
    fn depot(&self) -> Result<PathBuf, Answer> {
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
            "[core]\n\trepositoryformatversion = {version}\n\tbare = true\n\thooksPath = /dev/null\n\tlogAllRefUpdates = false\n{extension}[gc]\n\tauto = 0\n[receive]\n\tautogc = false\n\tfsckObjects = true\n\tmaxInputSize = {LARGEST_PUSH}\n\tshallowUpdate = true\n\thideRefs = refs/pull\n[uploadpack]\n\tallowReachableSHA1InWant = true\n\tallowFilter = true\n"
        );
        crate::fsio::write_whole(&depot.join("config"), settings.as_bytes()).map_err(broken)?;
        crate::fsio::write_whole(&depot.join("objects/info/alternates"), format!("{}\n", common.join("objects").display()).as_bytes()).map_err(broken)?;
        match std::fs::read(common.join("shallow")) {
            Ok(cut) => crate::fsio::write_whole(&depot.join("shallow"), &cut).map_err(broken)?,
            Err(_) => _ = std::fs::remove_file(depot.join("shallow")),
        }
        let want = self.refs_for_git();
        let have: BTreeMap<String, String> = self.in_depot(&depot, &["for-each-ref", "--format=%(refname) %(objectname)"], "")?.lines().filter_map(|line| line.split_once(' ')).map(|(name, id)| (name.to_string(), id.to_string())).collect();
        // a branch that was a folder of branches goes before the new one comes
        let gone: String = have.keys().filter(|name| !want.contains_key(*name)).map(|name| format!("delete {name}\n")).collect();
        let new: String = want.iter().filter(|(name, id)| have.get(*name) != Some(id)).map(|(name, id)| format!("update {name} {id}\n")).collect();
        for part in [gone, new] {
            if !part.is_empty() {
                self.in_depot(&depot, &["update-ref", "--no-deref", "--stdin"], &part)?;
            }
        }
        self.in_depot(&depot, &["symbolic-ref", "HEAD", &format!("refs/heads/{}", self.main_branch())], "")?;
        Ok(depot)
    }

    /// Runs one of git's two servers with the input of the client. Its output is a file without a name.
    fn serve(&self, depot: &Path, words: &[&str], asked: &Asked<'_>, first: &[u8], input: &mut dyn Read) -> Result<(File, u64), Answer> {
        let place = self.store.root.join("ci-door");
        crate::private::make_folder(&place).map_err(|e| broken(crate::fsio::io_error(&place, &e)))?;
        let path = place.join(format!("{}.git", crate::door_secrets::word("tmp-").map_err(broken)?));
        let failed = |e: io::Error| broken(crate::fsio::io_error(&path, &e));
        let mut out = crate::private::create_new(&path).map_err(failed)?;
        let back = File::open(&path).map_err(failed);
        let _ = std::fs::remove_file(&path);
        let back = back?;
        out.write_all(first).map_err(failed)?;
        let mut command = Command::new("git");
        repo_steps::without_settings(&mut command);
        if let Some(version) = protocol(asked) {
            command.env("GIT_PROTOCOL", version);
        }
        let mut child = command.args(words).arg(depot).stdin(Stdio::piped()).stdout(out).stderr(Stdio::null()).spawn().map_err(failed)?;
        let sent = child.stdin.take().map(|mut to| io::copy(input, &mut to));
        let good = ended(&mut child);
        // a server that has heard enough closes its ear, and that is no fault
        let cut = matches!(sent, Some(Err(why)) if why.kind() != io::ErrorKind::BrokenPipe);
        if cut || !good {
            return Err(broken("git could not serve this request"));
        }
        let bytes = back.metadata().map_err(failed)?.len();
        Ok((back, bytes))
    }

    /// Where a ref was pushed to; `None`: it is gone.
    fn note_ref(&self, full: &str, id: Option<&str>) -> Result<(), Answer> {
        let real = self.real_ref(full);
        self.change_kept(REFS, full, |one| {
            *one = if id.map(str::to_string) == real { Value::Null } else { json!({"sha": id, "was": real}) };
            Ok(())
        })
    }

    fn push(&self, asked: &Asked<'_>, input: &mut dyn Read) -> Said {
        let (orders, can, raw) = orders(input)?;
        let whole = |body: Vec<u8>| Answer { status: 200, headers: headers_of("git-receive-pack", "result"), body };
        if orders.is_empty() {
            return Ok(Provided::whole(whole(Vec::new())));
        }
        let is_odd = |order: &Order| !crate::github_more::is_ref(&order.full);
        if orders.iter().any(is_odd) {
            // read to its end: git reads no answer before it has said all
            let _ = io::copy(&mut input.take(LARGEST_PUSH), &mut io::sink());
            let why = |order: &Order| if is_odd(order) { "azci keeps branches and tags with plain names" } else { "another ref of the same push was refused" };
            return Ok(Provided::whole(whole(refused(&orders, &why, &can))));
        }
        let depot = self.depot()?;
        let mut all = io::Cursor::new(raw).chain(input);
        let (file, bytes) = self.serve(&depot, &["receive-pack", "--stateless-rpc"], asked, &[], &mut all)?;
        let mut wrote = Vec::new();
        for order in &orders {
            let now = self.in_depot(&depot, &["for-each-ref", "--format=%(objectname)", &order.full], "")?;
            let now = now.lines().next().filter(|_| !now.is_empty());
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
        if self.token(asked) == Some(false) {
            return Ok(Provided::whole(text(401, "Invalid username or token.").with("WWW-Authenticate", "Basic realm=\"GitHub\"")));
        }
        if pushes && (self.pull || self.rights.may_write(&["contents"]) == Some(false)) {
            return Ok(Provided::whole(text(403, &format!("Permission to {}.git denied to github-actions[bot].", self.repository))));
        }
        let folder = self.folder();
        crate::private::make_folder(&folder).map_err(|e| broken(crate::fsio::io_error(&folder, &e)))?;
        let mut said = None;
        // one at a time: the refs that one git reads are not written for another meanwhile
        crate::fsio::locked(&folder.join("pushed"), || {
            said = Some(self.serviced(asked, rest, service, body));
            Ok(())
        })
        .map_err(broken)?;
        let said = said.unwrap_or_else(|| Err(broken("nothing was done")))?;
        // GitHub allows a push by the settings of the repository when the workflow says nothing
        if said.wrote.is_some() && self.rights.may_write(&["contents"]).is_none() { crate::github_api::but(Ok(said), crate::github_api::ALLOWED) } else { Ok(said) }
    }

    fn serviced(&self, asked: &Asked<'_>, rest: &[&str], service: &str, body: &mut dyn Read) -> Said {
        if rest == ["info", "refs"] {
            let depot = self.depot()?;
            // the newer protocol has no line about the service in front
            let newer = service == "git-upload-pack" && protocol(asked).is_some_and(|version| version.split(':').any(|word| word == "version=2"));
            let first = if newer { Vec::new() } else { [packet(format!("# service={service}\n").as_bytes()), b"0000".to_vec()].concat() };
            let (file, bytes) = self.serve(&depot, &[&service[4..], "--stateless-rpc", "--advertise-refs"], asked, &first, &mut io::empty())?;
            return Ok(Provided { reply: Reply::File { headers: headers_of(service, "advertisement"), file, bytes }, wrote: None, unknown: None });
        }
        let packed = asked.head.header("content-encoding").is_some_and(|how| how.eq_ignore_ascii_case("gzip"));
        let mut plain: Box<dyn Read + '_> = if packed { Box::new(flate2::read::MultiGzDecoder::new(body)) } else { Box::new(body) };
        if service == "git-receive-pack" {
            return self.push(asked, &mut plain.take(LARGEST_PUSH + LONGEST_ORDERS as u64));
        }
        let depot = self.depot()?;
        let (file, bytes) = self.serve(&depot, &["upload-pack", "--stateless-rpc"], asked, &[], &mut (&mut plain).take(LARGEST_QUESTION))?;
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
