#!/usr/bin/env python3
"""e1-wordpress.py: does WordPress with the SQLite plugin run on the PHP of the store, offline, under the patched Wasmer of the store?

Experiment E1 of the tool breadth work. A check on x86_64 Linux. Nothing is stored and nothing is uploaded. This pass measures no time and no memory.

    scripts/remote.sh run <full sha> ubuntu-24.04 'python3 libs/azci-tools/experiments/e1-wordpress.py' --artifacts $'azci-out/e1/results.txt\nazci-out/e1/server.log'

Stage 1 (with a network): the engine of the run that built it (checked against the pin of tools.json), the PHP package of registry-candidates.json (name php, checked against its
sha256), WordPress and the SQLite Database Integration plugin (each checked against the sha256 below). The tree is written to azci-out/e1/wp: the plugin in wp-content/plugins,
db.php copied from the plugin's db.copy, and a wp-config.php that blocks every outside request.
Stage 2 (no network at all: `sudo unshare -n`, only the loopback is up): `php e1-install.php` installs the site (wp_install, the way wp-cli does it), then `php -S 127.0.0.1:8080`
serves it, and this script asks for the front page, the login page, a login and the dashboard, and a search.
Each result is one line `RESULT | <step> | <verdict> | <detail>`. NETLESS=0 runs stage 2 with the network of the machine."""
import hashlib
import http.cookiejar
import json
import os
import pathlib
import platform
import shutil
import subprocess
import sys
import time
import urllib.parse
import urllib.request
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
OUT = pathlib.Path(os.environ.get("AZCI_OUT", REPO / "azci-out")).resolve() / "e1"
TOOLS = json.loads((REPO / "libs/azci-tools/tools.json").read_text())
CANDIDATES = json.loads((HERE / "registry-candidates.json").read_text())
TARGET = "x86_64-unknown-linux-gnu"
WORDPRESS = ("https://downloads.wordpress.org/release/wordpress-7.2.zip", "1c2cc8b25bf47aedc0bf5efcdd3188280cadab326ef40f2f90f84940517889a7")
PLUGIN = ("https://downloads.wordpress.org/plugin/sqlite-database-integration.3.2.1.zip", "931fb6767b8296e69eb6e681725f4b194cc7faabb9b0976150553d14277bf798")
PORT = 8080
SITE = f"http://127.0.0.1:{PORT}"
PASSWORD = "e1-password-not-a-secret"
START_LIMIT = int(os.environ.get("E1_START_LIMIT", "900"))  # seconds until the first answer of the server

CONFIG = """<?php
define( 'DB_NAME', 'wordpress' );
define( 'DB_USER', 'none' );
define( 'DB_PASSWORD', 'none' );
define( 'DB_HOST', 'none' );
define( 'DB_CHARSET', 'utf8mb4' );
define( 'DB_COLLATE', '' );
define( 'AUTH_KEY', 'e1-auth-key' );
define( 'SECURE_AUTH_KEY', 'e1-secure-auth-key' );
define( 'LOGGED_IN_KEY', 'e1-logged-in-key' );
define( 'NONCE_KEY', 'e1-nonce-key' );
define( 'AUTH_SALT', 'e1-auth-salt' );
define( 'SECURE_AUTH_SALT', 'e1-secure-auth-salt' );
define( 'LOGGED_IN_SALT', 'e1-logged-in-salt' );
define( 'NONCE_SALT', 'e1-nonce-salt' );
define( 'WP_HOME', '%(site)s' );
define( 'WP_SITEURL', '%(site)s' );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
define( 'DISABLE_WP_CRON', true );
define( 'AUTOMATIC_UPDATER_DISABLED', true );
define( 'WP_AUTO_UPDATE_CORE', false );
define( 'FS_METHOD', 'direct' );
define( 'WP_DEBUG', false );
$table_prefix = 'wp_';
if ( ! defined( 'ABSPATH' ) ) {
	define( 'ABSPATH', __DIR__ . '/' );
}
require_once ABSPATH . 'wp-settings.php';
"""

INSTALL = """<?php
define( 'WP_INSTALLING', true );
require '/wp/wp-load.php';
require_once ABSPATH . 'wp-admin/includes/upgrade.php';
$r = wp_install( 'E1', 'admin', 'admin@example.org', true, '', '%(password)s' );
echo is_wp_error( $r ) ? 'install failed: ' . $r->get_error_message() : 'installed ' . get_bloginfo( 'version' ), "\\n";
echo 'sqlite ', defined( 'DB_ENGINE' ) ? DB_ENGINE : 'no DB_ENGINE', "\\n";
"""

lines = []


def result(step, verdict, detail=""):
    line = f"RESULT | {step} | {verdict} | {detail}"
    lines.append(line)
    print(line, flush=True)


def file_digest(path, algo="sha256"):
    h = hashlib.new(algo)
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 22), b""):
            h.update(block)
    return h.hexdigest()


def fetch(url, to, want):
    to.parent.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(url, headers={"User-Agent": "azci-e1"})
    with urllib.request.urlopen(req, timeout=600) as r, open(to, "wb") as f:
        shutil.copyfileobj(r, f)
    got = file_digest(to)
    if got != want:
        raise RuntimeError(f"{url}: sha256 {got}, expected {want}")


def unzip(archive, folder):
    """Extracts a zip; a name that leaves the folder stops it."""
    root = folder.resolve()
    with zipfile.ZipFile(archive) as z:
        for info in z.infolist():
            target = (root / info.filename).resolve()
            if root != target and root not in target.parents:
                raise RuntimeError(f"{archive}: {info.filename} leaves the folder")
        z.extractall(root)


def engine():
    if os.environ.get("WASMER"):
        return pathlib.Path(os.environ["WASMER"]).resolve()
    pin = next(t for t in TOOLS["tools"] if t["name"] == "wasmer")["engines"][TARGET]
    folder = OUT / "engine-run"
    folder.mkdir(parents=True, exist_ok=True)
    p = subprocess.run(["gh", "run", "download", str(pin["built_in_run"]), "--repo", "fschutt/azul", "-n", "remote-Linux", "-D", str(folder)], capture_output=True, text=True)
    if p.returncode:
        sys.exit(f"gh run download {pin['built_in_run']}: {p.stderr.strip()[-300:]}")
    path = next(folder.rglob(f"wasmer-7.6.0-{TARGET}"), None)
    if path is None:
        sys.exit(f"no engine file in the artifact of run {pin['built_in_run']}")
    got = file_digest(path, "sha384")
    result("engine", "ok" if got == pin["sha384"] else "FAIL", f"run {pin['built_in_run']}, sha384 {got[:16]} {'equal to' if got == pin['sha384'] else 'DIFFERENT from'} the pin of tools.json")
    path.chmod(0o755)
    return path


def stage1():
    wasmer = engine()
    php = next(c for c in CANDIDATES if c["name"] == "php")
    webc = OUT / "php.webc"
    fetch(php["url"], webc, php["sha256"])
    result("php", "ok", f"{php['package']} {php['version']}, {webc.stat().st_size} bytes, sha256 {php['sha256'][:16]}")
    wp, plugin = OUT / "wp", OUT / "plugin.zip"
    archive = OUT / "wordpress.zip"
    fetch(*WORDPRESS[:1], archive, WORDPRESS[1])
    fetch(PLUGIN[0], plugin, PLUGIN[1])
    unpacked = OUT / "unpacked"
    unzip(archive, unpacked)
    shutil.copytree(unpacked / "wordpress", wp, dirs_exist_ok=True)
    unzip(plugin, wp / "wp-content" / "plugins")
    shutil.copyfile(wp / "wp-content/plugins/sqlite-database-integration/db.copy", wp / "wp-content/db.php")
    (wp / "wp-config.php").write_text(CONFIG % {"site": SITE})
    (wp / "e1-install.php").write_text(INSTALL % {"password": PASSWORD})
    result("tree", "ok", f"WordPress 7.2 ({WORDPRESS[1][:16]}) and sqlite-database-integration 3.2.1 ({PLUGIN[1][:16]}) in {wp}")
    return wasmer, webc, wp


def netless():
    if os.environ.get("NETLESS") == "0" or not shutil.which("unshare") or not shutil.which("sudo"):
        return None
    if subprocess.run(["sudo", "-n", "unshare", "-n", "true"], capture_output=True).returncode:
        return None
    return ["sudo", "-n", "unshare", "-n", "--"]


def php_cmd(wasmer, webc, wp, *args, net=False):
    return [str(wasmer), "run", "--cranelift", *(["--net"] if net else []), "--volume", f"{wp}:/wp", str(webc), "--entrypoint", "php", "--", *args]


PROBES = (
    ("version", "echo PHP_VERSION, ' ', PHP_INT_SIZE, ' ', ini_get('memory_limit'), PHP_EOL;", "8.3."),
    ("sqlite on the volume", "$d = new PDO('sqlite:/wp/e1-probe.sqlite'); $d->exec('create table t (a int)'); $d->exec('insert into t values (42)'); echo $d->query('select a from t')->fetchColumn(), PHP_EOL;", "42"),
    ("load WordPress", "define('WP_INSTALLING', true); require '/wp/wp-load.php'; echo 'loaded ', defined('DB_ENGINE') ? DB_ENGINE : 'no DB_ENGINE', PHP_EOL;", "loaded"),
)


def run_php(wasmer, webc, wp, *args, env, name):
    """Runs php under the engine; the whole output goes to <name>.log of the artifact."""
    p = subprocess.run(php_cmd(wasmer, webc, wp, *args), capture_output=True, env=env, timeout=1800, stdin=subprocess.DEVNULL)
    text = (p.stdout + p.stderr).decode("utf-8", "replace")
    (OUT / (name.replace(" ", "-") + ".log")).write_text(text)
    return p.returncode, text


def first_lines(text, n=5, width=300):
    """The first lines of an output: the message comes first, a backtrace after it."""
    return " / ".join(l.strip() for l in text.strip().splitlines()[:n])[:width]


def get(opener, path, data=None):
    req = urllib.request.Request(SITE + path, data=data, headers={"User-Agent": "azci-e1"})
    try:
        with opener.open(req, timeout=120) as r:
            return r.status, r.read().decode("utf-8", "replace"), r.geturl()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace"), path


def stage2(wasmer, webc, wp):
    """Inside the network namespace: the loopback up, the install, the server, the requests."""
    subprocess.run(["ip", "link", "set", "lo", "up"], capture_output=True)
    env = dict(os.environ)
    for name, code, want in PROBES:
        code_, text = run_php(wasmer, webc, wp, "-r", code, env=env, name="probe-" + name)
        result("probe " + name, "ok" if code_ == 0 and want in text else "FAIL", f"exit {code_} | {first_lines(text)}")
    code_, text = run_php(wasmer, webc, wp, "/wp/e1-install.php", env=env, name="install")
    result("install", "ok" if code_ == 0 and "installed 7.2" in text else "FAIL", f"exit {code_} | {first_lines(text)}")
    db = wp / "wp-content/database/.ht.sqlite"
    result("database file", "ok" if db.is_file() and db.stat().st_size > 100000 else "FAIL", f"{db} {db.stat().st_size if db.is_file() else 'missing'} bytes")
    if code_ != 0:
        return
    log = open(OUT / "server.log", "wb")
    server = subprocess.Popen(php_cmd(wasmer, webc, wp, "-S", f"127.0.0.1:{PORT}", "-t", "/wp", net=True), stdout=log, stderr=subprocess.STDOUT, env=env, stdin=subprocess.DEVNULL)
    try:
        jar = http.cookiejar.CookieJar()
        opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
        deadline = time.monotonic() + START_LIMIT
        status, body = None, ""
        while time.monotonic() < deadline and server.poll() is None:
            try:
                status, body, _ = get(opener, "/")
                break
            except Exception:  # noqa: the server is not up yet
                time.sleep(1)
        result("front page", "ok" if status == 200 and "Hello world!" in body else "FAIL", f"status {status} | {len(body)} bytes | Hello world! {'in' if 'Hello world!' in body else 'not in'} the page")
        if status is None:
            return
        status, body, _ = get(opener, "/wp-login.php")
        result("login page", "ok" if status == 200 and 'name="log"' in body else "FAIL", f"status {status} | {len(body)} bytes")
        form = urllib.parse.urlencode({"log": "admin", "pwd": PASSWORD, "wp-submit": "Log In", "redirect_to": SITE + "/wp-admin/", "testcookie": "1"}).encode()
        status, body, url = get(opener, "/wp-login.php", form)
        names = sorted(c.name[:22] for c in jar)
        result("login", "ok" if any(c.name.startswith("wordpress_logged_in") for c in jar) else "FAIL", f"status {status} | ended at {url[len(SITE):]} | cookies {names}")
        status, body, _ = get(opener, "/wp-admin/")
        result("dashboard", "ok" if status == 200 and "Dashboard" in body else "FAIL", f"status {status} | {len(body)} bytes | Dashboard {'in' if 'Dashboard' in body else 'not in'} the page")
        status, body, _ = get(opener, "/?s=hello")
        result("search", "ok" if status == 200 and "Hello world!" in body else "FAIL", f"status {status} | {len(body)} bytes")
    finally:
        server.terminate()
        try:
            server.wait(timeout=30)
        except subprocess.TimeoutExpired:
            server.kill()
        log.close()
        tail = (OUT / "server.log").read_text(errors="replace").strip().splitlines()[-12:]
        result("server log", "info", f"{(OUT / 'server.log').stat().st_size} bytes; the last lines: " + " // ".join(l[:90] for l in tail))


def main():
    if "--stage2" in sys.argv:
        wasmer, webc, wp = (pathlib.Path(a) for a in sys.argv[2:5])
        stage2(wasmer, webc, wp)
        (OUT / "results-stage2.txt").write_text("\n".join(lines) + "\n")
        return
    if platform.machine() != "x86_64" or not sys.platform.startswith("linux"):
        sys.exit("x86_64 Linux only: not run on arm64")
    OUT.mkdir(parents=True, exist_ok=True)
    wasmer, webc, wp = stage1()
    prefix = netless()
    result("network", "info", "stage 2 has no network at all (unshare -n, only the loopback)" if prefix else "stage 2 has the network of the machine: unshare is not usable here")
    cmd = [*(prefix or []), "env", f"HOME={os.environ.get('HOME', '/root')}", f"PATH={os.environ['PATH']}", sys.executable, str(pathlib.Path(__file__).resolve()), "--stage2", str(wasmer), str(webc), str(wp)]
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=5400)
    print(p.stdout, end="")
    if p.stderr.strip():
        print(p.stderr[-1500:], file=sys.stderr)
    lines.extend(l for l in p.stdout.splitlines() if l.startswith("RESULT"))
    bad = [l for l in lines if l.startswith("RESULT") and "| FAIL |" in l]
    result("e1", "ok" if not bad and p.returncode == 0 else "FAIL", f"{len(bad)} steps failed | not run on arm64")
    (OUT / "results.txt").write_text("\n".join(lines) + "\n")


main()
