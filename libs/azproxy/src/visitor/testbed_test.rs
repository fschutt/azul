//! What the tests of the sign-in share: servers that really listen, each with its own folder and its own memory, a database, an identity
//! provider and a mail server that are made up, a clock that a test moves, and a browser with cookies.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

use azlin_sdt::text::base64url;
use azul_crypto::{
    compat::{pkce_s256_challenge, Es256Key},
    rng::OsRng,
    sig::SigningKeys,
};
use azul_storage::{testing::TempDir, HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use super::{access, owner, Outside, Visitor};
use crate::{
    clock::Clock,
    commands,
    control::trust,
    fixtures::{container_with, keyset, open, HOST, SITE},
    limits::Limits,
    records::{generate_control_key, public_text},
    relay::backend::{BackendKind, BindValue, QueryResult, RelayError, SqlBackend},
    server::{Server, Shared, Stop},
    site::Site,
    sites::Sites,
    store::Store,
};

pub const NOW: u64 = 1_800_000_000;
/// The origin of the pages of the site: visitors reach it over HTTPS, also when a front hands the request to the plain listener.
pub const ORIGIN: &str = "https://site.example.org";
pub const ISSUER: &str = "https://id.example.org";
/// `test12345`, as phpass and as bcrypt.
pub const PHPASS: &str = "$P$9IQRaTwmfeRo7ud9Fh4E2PdI0S3r.L0";
/// `apache pw`.
pub const BCRYPT: &str = "$2y$05$PhsyBMhC34.1PHeJxZKpo.xTZO2aX4oJ5bMYb.k.UKQm1ysbejbUa";

type Rows = Vec<BTreeMap<&'static str, BindValue>>;

/// A database with one table. It understands the two statements of [`super::people`] and nothing else.
#[derive(Default)]
pub struct Database {
    pub rows: Mutex<Rows>,
    pub asked: Mutex<Vec<String>>,
    pub down: Mutex<bool>,
}

impl SqlBackend for Database {
    fn kind(&self) -> BackendKind {
        BackendKind::MySql
    }

    fn check(&self) -> Result<(), RelayError> {
        Ok(())
    }

    fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
        Ok(())
    }

    fn execute(&self, sql: &str, args: &[BindValue], _cap: usize) -> Result<QueryResult, RelayError> {
        self.asked.lock().unwrap().push(sql.to_string());
        if *self.down.lock().unwrap() {
            return Err(RelayError::Io("connection to 10.0.0.9 refused".to_string()));
        }
        let (columns, rest) = sql.strip_prefix("SELECT ").and_then(|rest| rest.split_once(" FROM `users`")).ok_or_else(|| RelayError::Backend("not this table".to_string()))?;
        let names: Vec<String> = columns.split(", ").map(|name| name.trim_matches('`').to_string()).collect();
        let wanted = rest.strip_prefix(" WHERE `").map(|rest| rest.strip_suffix("` = ? LIMIT 2").expect("a bound value").to_string());
        let most = if wanted.is_some() { 2 } else { 1 };
        let same = |have: &BindValue| match (have, &args[0]) {
            (BindValue::Text(have), BindValue::Text(want)) => have.eq_ignore_ascii_case(want),
            (have, want) => have == want,
        };
        let rows: Vec<Vec<BindValue>> = self.rows.lock().unwrap().iter().filter(|row| wanted.as_ref().is_none_or(|column| same(&row[column.as_str()]))).take(most).map(|row| names.iter().map(|name| row[name.as_str()].clone()).collect()).collect();
        Ok(QueryResult { columns: Vec::new(), rows, affected: 0, last_insert_id: None, truncated: false, found: None })
    }
}

pub fn person(id: i64, login: &str, email: &str, hash: &str, group: &str) -> BTreeMap<&'static str, BindValue> {
    let text = |text: &str| BindValue::Text(text.to_string());
    BTreeMap::from([("id", BindValue::Int(id)), ("login", text(login)), ("email", text(email)), ("hash", text(hash)), ("grp", text(group))])
}

/// An identity provider. [`Provider::login`] is what the person does there.
pub struct Provider {
    key: Es256Key,
    /// The claims of the person who signs in there, over the ones that every token has.
    pub claims: Mutex<Value>,
    codes: Mutex<BTreeMap<String, (String, String)>>,
    pub issuer: Mutex<String>,
}

impl Provider {
    fn new() -> Provider {
        Provider { key: Es256Key::generate(&mut OsRng).unwrap(), claims: Mutex::new(json!({})), codes: Mutex::default(), issuer: Mutex::new(ISSUER.to_string()) }
    }

    /// Signs the person in at the address the browser was sent to; the answer is the path at the site that the browser comes back to.
    pub fn login(&self, address: &str) -> String {
        let query = address.strip_prefix("https://id.example.org/authorize?").expect("the address of the provider");
        let field = |name: &str| query.split('&').find_map(|part| part.strip_prefix(&format!("{name}="))).unwrap_or("").to_string();
        assert_eq!((field("response_type"), field("code_challenge_method"), field("client_id")), ("code".to_string(), "S256".to_string(), "shop".to_string()));
        assert_eq!(field("redirect_uri"), "https%3A%2F%2Fsite.example.org%2F_azl%2Fauth%2Fcallback");
        let code = format!("code-{}", self.codes.lock().unwrap().len());
        self.codes.lock().unwrap().insert(code.clone(), (field("nonce"), field("code_challenge")));
        format!("/_azl/auth/callback?code={code}&state={}", field("state"))
    }

    fn token(&self, body: &str) -> Option<String> {
        let field = |name: &str| body.split('&').find_map(|part| part.strip_prefix(&format!("{name}="))).unwrap_or("").to_string();
        let (nonce, challenge) = self.codes.lock().unwrap().remove(&field("code"))?;
        if pkce_s256_challenge(&field("code_verifier")) != challenge {
            return None;
        }
        let mut claims = json!({"iss": *self.issuer.lock().unwrap(), "aud": "shop", "sub": "person-7", "iat": NOW, "exp": NOW + 300, "nonce": nonce});
        for (name, value) in self.claims.lock().unwrap().as_object().unwrap() {
            claims[name] = value.clone();
        }
        let signed = format!("{}.{}", base64url(br#"{"alg":"ES256","kid":"k1"}"#), base64url(claims.to_string().as_bytes()));
        Some(format!("{signed}.{}", base64url(&self.key.sign(signed.as_bytes()).unwrap())))
    }
}

/// The provider as the program reaches it.
struct Reached(Arc<Provider>);

impl Transport for Reached {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let point = self.0.key.public_sec1();
        let (status, value) = match call.url.as_str() {
            "https://id.example.org/.well-known/openid-configuration" => (200, json!({"issuer": ISSUER, "authorization_endpoint": "https://id.example.org/authorize", "token_endpoint": "https://id.example.org/token", "jwks_uri": "https://id.example.org/keys"})),
            "https://id.example.org/keys" => (200, json!({"keys": [{"kty": "EC", "crv": "P-256", "kid": "k1", "x": base64url(&point[1..33]), "y": base64url(&point[33..])}]})),
            "https://id.example.org/token" => {
                let login = call.headers.iter().find(|(name, _)| name == "Authorization").map(|(_, value)| value.as_str());
                assert_eq!(login, Some(format!("Basic {}", azlin_sdt::text::base64_std(b"shop:s%2Fcret")).as_str()));
                match self.0.token(std::str::from_utf8(&call.body).unwrap()) {
                    Some(token) => (200, json!({"id_token": token, "access_token": "x"})),
                    None => (400, json!({"error": "invalid_grant"})),
                }
            }
            _ => (404, json!({})),
        };
        Ok(HttpReply { status, headers: Vec::new(), body: value.to_string().into_bytes() })
    }
}

/// One server of the site.
pub struct Node {
    pub store: Store,
    pub shared: Arc<Shared>,
    pub sites: Arc<Sites>,
    pub addr: SocketAddr,
    stop: Stop,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct Bed {
    dir: TempDir,
    pub keys: SigningKeys,
    pub clock: Arc<AtomicU64>,
    pub database: Arc<Database>,
    pub provider: Arc<Provider>,
    /// The address and the text of each mail.
    pub mails: Arc<Mutex<Vec<(String, String)>>>,
    pub nodes: Vec<Node>,
    /// The `sdt.toml` of the site, after its first lines.
    more: String,
    kind: &'static str,
    /// The requests that reached the app behind the proxy: the method, the target as it came, and the cookies.
    pub app: Arc<Mutex<Vec<String>>>,
}

/// An app: it notes what reaches it and answers everything with one page.
fn runner(socket: &std::path::Path, seen: Arc<Mutex<Vec<String>>>) {
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let Ok(request) = azrun::http::read_request(&mut reader, 65_536) else { continue };
            if request.header("X-Azrun-Site").is_none() {
                let _ = azrun::http::write_answer(&mut stream, 200, &[("Content-Type", "application/json".to_string())], b"{\"ok\":true}");
                continue;
            }
            seen.lock().unwrap().push(format!("{} {} {}", request.method, request.target, request.header("Cookie").unwrap_or("-")));
            let _ = azrun::http::write_answer(&mut stream, 200, &[("Content-Type", "text/html".to_string())], b"<h1>secret of the app</h1>");
        }
    });
}

/// The settings of the mode with the site's own users.
pub fn users() -> Value {
    json!({"mode": "users", "title": "Shop", "require": ["/members/*"], "users": {"table": "users", "id": "id", "login": "login", "login2": "email", "hash": "hash", "kinds": ["phpass", "bcrypt"], "claims": {"user.email": "email", "user.group": "grp"}}})
}

pub fn provider(mode: &str) -> Value {
    json!({"mode": mode, "require": ["/members/*"], "idp": {"issuer": ISSUER, "client_id": "shop", "client_secret": "s/cret", "name": "Keycloak", "claims": {"user.email": "email", "user.group": "groups", "editor": "groups=editors"}}})
}

impl Bed {
    /// `count` servers of one site with `settings`.
    pub fn new(count: usize, settings: &Value) -> Bed {
        Bed::with(count, settings, "static", "\n[[rewrite]]\nfrom = \"/open\"\nto = \"/members/index.html\"\n")
    }

    /// One server of a site that is an app.
    pub fn app(settings: &Value) -> Bed {
        Bed::app_with(settings, "")
    }

    /// The same with `more` in its `sdt.toml`.
    pub fn app_with(settings: &Value, more: &str) -> Bed {
        Bed::with(1, settings, "wasix", &format!("\n[routes]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n{more}", "f2".repeat(32)))
    }

    /// Servers of a site of the kind `kind`, with `more` in its `sdt.toml`.
    pub fn with(count: usize, settings: &Value, kind: &'static str, more: &str) -> Bed {
        let dir = TempDir::new("azproxy-visitor");
        let (public, keys) = generate_control_key(&mut OsRng).unwrap();
        let clock = Arc::new(AtomicU64::new(NOW));
        let database = Arc::new(Database::default());
        *database.rows.lock().unwrap() = vec![person(7, "anna", "anna@example.org", PHPASS, "editors"), person(8, "bob", "bob@example.org", BCRYPT, "readers"), person(9, "carl", "carl@example.org", "plain", "readers")];
        let (provider, mails) = (Arc::new(Provider::new()), Arc::new(Mutex::new(Vec::new())));
        let mut bed = Bed { dir, keys, clock, database, provider, mails, nodes: Vec::new(), more: more.to_string(), kind, app: Arc::default() };
        for number in 0..count {
            let store = Store::new(bed.dir.path().join(format!("node-{number}")));
            commands::make_keys(&store, commands::Keys::Missing, &mut Vec::new()).unwrap();
            trust(&store, &public_text(&public), false).unwrap();
            store.ensure_site(HOST).unwrap();
            let node = bed.start(store);
            bed.nodes.push(node);
        }
        bed.change(&owner::Change::Settings(settings.clone()));
        bed
    }

    fn outside(&self) -> Outside {
        let (provider, mails, database) = (Arc::clone(&self.provider), Arc::clone(&self.mails), Arc::clone(&self.database));
        Outside {
            provider: Arc::new(move |_, _| Ok(Box::new(Reached(Arc::clone(&provider))) as Box<dyn Transport>)),
            mail: Arc::new(move |_, to, text| {
                mails.lock().unwrap().push((to.to_string(), text.to_string()));
                Ok(())
            }),
            database: Some(Arc::new(move || Ok(Arc::clone(&database) as Arc<dyn SqlBackend>))),
        }
    }

    /// Starts a server on the folder of `store`: a new process, as far as its memory goes.
    pub fn start(&self, store: Store) -> Node {
        let site = store.site(HOST).unwrap();
        let folder = self.dir.path().join(format!("version-{}", azlin_sdt::text::hex(&blake(store.root().display().to_string().as_bytes()))));
        if !folder.exists() {
            let keys = keyset();
            let text = crate::fixtures::authored(&self.more).replace("kind = \"static\"", &format!("kind = \"{}\"", self.kind)).replace(&format!("hosts = [\"{HOST}\"]"), &format!("hosts = [\"{HOST}\", \"{WWW}\"]"));
            let files: [(&str, &[u8]); 5] = [("index.html", b"<h1>front</h1>"), ("members/index.html", b"<h1>members</h1>"), ("style.css", b"body{}"), ("static/a.css", b"a{}"), ("index.php", b"<?php")];
            let (bytes, _) = container_with(&keys, &text, SITE, 1, &files);
            crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
        }
        let mut shared = Shared::new(Some(Site::load(&folder).unwrap()));
        shared.visitor = Arc::new(Visitor::with_outside(self.outside()));
        let shared = Arc::new(shared);
        let _ = shared.visitor.look(&site, self.now());
        let socket = site.proxy().root().join("azrun.sock");
        if self.kind == "wasix" && !socket.exists() {
            runner(&socket, Arc::clone(&self.app));
        }
        let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
        sites.add(HOST, Arc::clone(&shared));
        let time = Arc::clone(&self.clock);
        let clock: Clock = Arc::new(move || time.load(Ordering::SeqCst));
        let server = Server::bind("127.0.0.1", 0, Arc::clone(&sites), Limits::default(), clock).unwrap().with_trusted(crate::proxy_protocol::Trusted::parse("127.0.0.1").unwrap());
        let (addr, stop) = (server.addr(), server.stop_handle());
        Node { store: site, shared, sites, addr, stop, thread: Some(std::thread::spawn(move || server.run())) }
    }

    pub fn now(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }

    pub fn wait(&self, seconds: u64) {
        self.clock.fetch_add(seconds, Ordering::SeqCst);
    }

    /// The fingerprints of the servers.
    pub fn ids(&self) -> Vec<String> {
        self.nodes.iter().map(|node| crate::control::proxy_fingerprint(&Store::new(node.store.base_root())).unwrap()).collect()
    }

    /// The signed text of the settings after `change`, made from what the first server holds.
    pub fn signed(&self, change: &owner::Change) -> String {
        self.signed_twice(change).0
    }

    /// The same settings with two signatures.
    pub fn signed_twice(&self, change: &owner::Change) -> (String, String) {
        let now = self.now();
        let held = access::held(&self.nodes[0].store, now).unwrap();
        let next = owner::next(HOST, &self.ids().into_iter().map(crate::records::ForServer::alone).collect::<Vec<_>>(), held.as_ref(), change, now, &mut OsRng).unwrap();
        let sign = || access::sign(&next, &self.keys, now, &mut OsRng).unwrap().to_string();
        (sign(), sign())
    }

    /// Gives a signed text to one server, which takes it at its next look.
    pub fn give(&self, node: usize, text: &str) {
        let node = &self.nodes[node];
        let proxy = Store::new(node.store.base_root());
        access::accept(&proxy, text, access::From::Peer, self.now()).unwrap();
        let _ = node.shared.visitor.look(&node.store, self.now());
    }

    pub fn change(&self, change: &owner::Change) {
        let text = self.signed(change);
        for node in 0..self.nodes.len() {
            self.give(node, &text);
        }
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser { bed: self, cookies: BTreeMap::new(), node: 0, address: VISITOR }
    }
}

fn blake(bytes: &[u8]) -> [u8; 8] {
    azul_crypto::hash::blake3_256(bytes)[..8].try_into().unwrap()
}

/// An answer.
#[derive(Clone, Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// The other host that every site of the bed names. Nothing runs there until a test puts it there.
pub const WWW: &str = "www.site.example.org";

/// The address of a visitor.
pub const VISITOR: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 9);

/// Sends a request as a front does that says for whom it asks: with a PROXY header, version 2.
pub fn talk_as(addr: SocketAddr, visitor: Ipv4Addr, request: &[u8]) -> String {
    talk(addr, &[proxy_header(visitor), request.to_vec()].concat())
}

/// The PROXY header, version 2, for a visitor.
pub fn proxy_header(visitor: Ipv4Addr) -> Vec<u8> {
    let mut bytes = b"\r\n\r\n\0\r\nQUIT\n\x21\x11\0\x0c".to_vec();
    bytes.extend_from_slice(&visitor.octets());
    bytes.extend_from_slice(&[127, 0, 0, 1, 0x9c, 0x40, 0, 80]);
    bytes
}

/// Sends the bytes of a request as they are.
pub fn talk(addr: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(request).unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A browser: it keeps cookies and says where its requests come from.
pub struct Browser<'a> {
    bed: &'a Bed,
    pub cookies: BTreeMap<String, String>,
    /// The server that the name of the site leads to at the moment.
    pub node: usize,
    pub address: Ipv4Addr,
}

impl Browser<'_> {
    pub fn send(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Reply {
        self.send_to(HOST, method, path, headers, body)
    }

    /// A request with another `Host`.
    pub fn send_to(&mut self, host: &str, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Reply {
        let mut text = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        if !self.cookies.is_empty() {
            let line: Vec<String> = self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
            text.push_str(&format!("Cookie: {}\r\n", line.join("; ")));
        }
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = body {
            text.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        text.push_str("\r\n");
        text.push_str(body.unwrap_or(""));
        let answer = talk_as(self.bed.nodes[self.node].addr, self.address, text.as_bytes());
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
        let mut lines = head.lines();
        let status = lines.next().and_then(|line| line.split(' ').nth(1)).and_then(|code| code.parse().ok()).unwrap_or(0);
        let headers: Vec<(String, String)> = lines.filter_map(|line| line.split_once(": ")).map(|(name, value)| (name.to_string(), value.to_string())).collect();
        // The cookies of a rollout (`azp-`) are not of the sign-in.
        for (_, value) in headers.iter().filter(|(name, value)| name == "Set-Cookie" && !value.starts_with("azp-")) {
            assert!(value.ends_with("; Path=/; Secure; HttpOnly; SameSite=Lax"), "{value}");
            let (name, rest) = value.split_once('=').unwrap();
            assert!(name.starts_with("__Host-"), "{name}");
            let (value, rest) = rest.split_once(';').unwrap();
            if rest.contains("Max-Age=0;") {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_string(), value.to_string());
            }
        }
        Reply { status, headers, body: body.to_string() }
    }

    /// Opens a page.
    pub fn open(&mut self, path: &str) -> Reply {
        self.send("GET", path, &[("Accept", "text/html,*/*")], None)
    }

    /// A `fetch` of the page's script.
    pub fn post(&mut self, path: &str, body: &Value) -> Reply {
        self.send("POST", path, &[("Content-Type", "application/json"), ("Origin", ORIGIN), ("Sec-Fetch-Site", "same-origin")], Some(&body.to_string()))
    }

    /// A form of a page.
    pub fn form(&mut self, path: &str, body: &str) -> Reply {
        self.send("POST", path, &[("Content-Type", "application/x-www-form-urlencoded"), ("Origin", ORIGIN)], Some(body))
    }

    pub fn sign_in(&mut self, login: &str, password: &str) -> Reply {
        self.post("/_azl/auth/site", &json!({"login": login, "password": password}))
    }

    /// The token of the session, `None` when nobody is signed in.
    pub fn token(&mut self) -> Option<String> {
        self.post("/_azl/auth/token", &json!({})).json()["token"].as_str().map(str::to_string)
    }
}
