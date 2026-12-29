#!/usr/bin/env -S python3 -I
"""cloudflare.py: brings a Worker online through Cloudflare's API. It is one file, uses the standard library of Python 3.11 or newer, and starts
no other program. So the token of the account is never in a process that also runs code from npm.

  cloudflare.py show FOLDER [--env NAME] [--var KEY=VALUE]...        what a deploy would send, as JSON. It needs no token and no network
  cloudflare.py deploy FOLDER [--env NAME] [--var KEY=VALUE]... [--tag TEXT] [--message TEXT] [--secrets] [--drop BINDING]...
                                                                     uploads a version, gives it all requests, sets addresses and timers
  cloudflare.py live WORKER                                          the id of the version that gets all requests (exit code 3: no such Worker)
  cloudflare.py versions WORKER                                      the last versions: id, time, message. A star marks the live one
  cloudflare.py go-to WORKER VERSION [--message TEXT]                gives all requests to a version that is there already: the way back
  cloudflare.py set-secret WORKER NAME                               gives one secret to a Worker: the value from standard input, or typed unseen
  cloudflare.py delete-secret WORKER NAME                            takes one secret away from a Worker
  cloudflare.py bucket NAME                                          makes the R2 bucket when it is not there
  cloudflare.py object-put BUCKET KEY FILE [--type CONTENT-TYPE]     stores a file in a bucket (300 MB at most)
  cloudflare.py object-get BUCKET KEY FILE                           fetches one (exit code 3: there is none)

The token: CLOUDFLARE_API_TOKEN in the environment of this one command, or CF_API_TOKEN_FILE with the path of a file that holds it. For example:

  CLOUDFLARE_API_TOKEN="$token" python3 -I scripts/workers/cloudflare.py live azci-tools

Do not `export` it: an exported token goes to every program that the shell starts afterwards. The token needs "Workers Scripts: Edit", for the
first deploy also "Workers Routes: Edit" and "Zone: Read", and for a bucket "Workers R2 Storage: Edit". The account: CLOUDFLARE_ACCOUNT_ID, or
CF_ACCOUNT_ID_FILE, or the account that holds the domain of the Worker's address.

FOLDER holds the wrangler.toml of the Worker. A field that this file does not know stops the command, because a binding could be lost with it. The
modules are uploaded as they are in the repository: the main module and every file it imports, each one as a part of its own. An import of a package
is refused, so what runs at Cloudflare is only what can be read here. A `[build]` command is not run: run it before, without a token.

--secrets reads a JSON object {"NAME": "value"} from standard input. Secrets that are not in it stay as they are in the live version.

An address that belongs to another Worker or has a DNS record of its own is never taken over.
"""
import argparse
import base64
import getpass
import hashlib
import http.client
import json
import mimetypes
import os
import pathlib
import re
import secrets as randomness
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.cloudflare.com/client/v4"
NOT_THERE = 3
MAX_OBJECT = 300 * 1024 * 1024
MAX_ASSET = 25 * 1024 * 1024
VERSION = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
NAME = re.compile(r"[a-z0-9][a-z0-9_-]{0,62}")


class Stop(Exception):
    """An error whose text is for the person at the terminal."""


# ---- wrangler.toml --------------------------------------------------------------------------------

def is_text(value):
    return isinstance(value, str)


def is_whole(value):
    return isinstance(value, int) and not isinstance(value, bool)


def is_flag(value):
    return isinstance(value, bool)


def is_texts(value):
    return isinstance(value, list) and all(map(is_text, value))


# what each table may hold, and which of its fields must be there
FIELDS = {
    "": ({"name": is_text, "main": is_text, "compatibility_date": is_text, "compatibility_flags": is_texts, "workers_dev": is_flag, "preview_urls": is_flag,
          "logpush": is_flag, "routes": list, "observability": dict, "ratelimits": list, "r2_buckets": list, "assets": dict, "vars": dict, "triggers": dict,
          "build": dict, "env": dict}, set()),
    "routes": ({"pattern": is_text, "custom_domain": is_flag}, {"pattern", "custom_domain"}),
    "observability": ({"enabled": is_flag}, {"enabled"}),
    "ratelimits": ({"name": is_text, "namespace_id": is_text, "simple": dict}, {"name", "namespace_id", "simple"}),
    "ratelimits.simple": ({"limit": is_whole, "period": is_whole}, {"limit", "period"}),
    "r2_buckets": ({"binding": is_text, "bucket_name": is_text}, {"binding", "bucket_name"}),
    "assets": ({"directory": is_text, "binding": is_text, "html_handling": is_text, "not_found_handling": is_text}, {"directory"}),
    "triggers": ({"crons": is_texts}, {"crons"}),
    "build": ({"command": is_text}, {"command"}),
}
# an environment does not take these from the top of the file
OWN_OF_EACH_ENV = ("vars", "ratelimits", "r2_buckets")


def checked(table, values, where):
    known, needed = FIELDS[table]
    if not isinstance(values, dict):
        raise Stop(f"wrangler.toml: {where} is not a table")
    for key, value in values.items():
        if key not in known:
            raise Stop(f"wrangler.toml: this script does not know the field {key} of {where}, and what it stands for would be lost")
        kind = known[key]
        if not (isinstance(value, kind) if isinstance(kind, type) else kind(value)):
            raise Stop(f"wrangler.toml: {key} of {where} has a value of another kind")
    for key in sorted(needed - set(values)):
        raise Stop(f"wrangler.toml: {where} has no {key}")
    return values


def read_config(folder, env):
    """The settings of the Worker, for one environment of the file when it has some."""
    import tomllib  # Python 3.11: an older one stops here, with the name of what is missing
    file = folder / "wrangler.toml"
    try:
        config = tomllib.loads(file.read_text("utf-8"))
    except FileNotFoundError:
        raise Stop(f"{file} is not there") from None
    except ValueError as error:
        raise Stop(f"{file}: {error}") from None
    checked("", config, "the file")
    environments = config.pop("env", {})
    if env:
        if env not in environments:
            raise Stop(f"wrangler.toml has no environment {env}, only: {', '.join(sorted(environments)) or 'none'}")
        chosen = checked("", environments[env], f"env.{env}")
        if "env" in chosen:
            raise Stop(f"wrangler.toml: env.{env} has environments of its own")
        for key in OWN_OF_EACH_ENV:
            if config.pop(key, None) and key not in chosen:
                raise Stop(f"wrangler.toml: env.{env} has no {key}. An environment does not take them from the top of the file: write them there")
        config = {**config, "name": f"{config.get('name', '')}-{env}", **chosen}
    elif environments:
        raise Stop(f"wrangler.toml has the environments {', '.join(sorted(environments))}: name one with --env")
    for key in ("name", "main", "compatibility_date", "workers_dev"):
        if key not in config:
            raise Stop(f"wrangler.toml has no {key}")
    if not NAME.fullmatch(config["name"]):
        raise Stop(f"wrangler.toml: {config['name']!r} is not the name of a Worker")
    for table in ("routes", "ratelimits", "r2_buckets"):
        for values in config.get(table, []):
            checked(table, values, table)
    for table in ("observability", "assets", "triggers", "build"):
        if table in config:
            checked(table, config[table], table)
    for limit in config.get("ratelimits", []):
        checked("ratelimits.simple", limit["simple"], "ratelimits.simple")
    for route in config.get("routes", []):
        if not route["custom_domain"] or not re.fullmatch(r"[a-z0-9-]+(\.[a-z0-9-]+)+", route["pattern"]):
            raise Stop(f"wrangler.toml: the address {route['pattern']} is not a whole domain with custom_domain = true. This script sets no other")
    for key, value in config.get("vars", {}).items():
        if not is_text(value):
            raise Stop(f"wrangler.toml: the setting {key} is not a text")
    return config


def bindings_of(config, more):
    """The bindings as the API takes them. `more`: settings that win over those of the file."""
    found = [{"name": key, "type": "plain_text", "text": value} for key, value in {**config.get("vars", {}), **more}.items()]
    found += [{"name": x["name"], "type": "ratelimit", "namespace_id": x["namespace_id"], "simple": x["simple"]} for x in config.get("ratelimits", [])]
    found += [{"name": x["binding"], "type": "r2_bucket", "bucket_name": x["bucket_name"]} for x in config.get("r2_buckets", [])]
    if config.get("assets", {}).get("binding"):
        found.append({"name": config["assets"]["binding"], "type": "assets"})
    names = [x["name"] for x in found]
    twice = sorted({name for name in names if names.count(name) > 1})
    if twice:
        raise Stop(f"wrangler.toml: two bindings have the name {twice[0]}")
    return found


# ---- the modules ----------------------------------------------------------------------------------

IMPORT = re.compile(
    r"""^(?P<head>[ \t]*(?:import|export)\b(?:[\w$*{},\s]*?)(?:\bfrom)?\s*)(?P<quote>["'])(?P<what>[^"'\n]+)(?P=quote)(?P<kind>[ \t]*with[ \t]*\{[^}\n]*\})?""",
    re.MULTILINE)
LATE_IMPORT = re.compile(r"(?<![\w$.])import\s*\(")
COMMENTS = re.compile(r"/\*.*?\*/|(?<![:\"'`\\])//[^\n]*", re.DOTALL)
OF_THE_RUNTIME = ("node:", "cloudflare:")
KINDS = {".js": "application/javascript+module", ".mjs": "application/javascript+module", ".json": "application/javascript+module", ".wasm": "application/wasm"}


def modules_of(folder, main):
    """[(name, content type, bytes)] of the main module and of all it imports, the main one first.

    Every part gets a name without folders, and the imports are rewritten to these names: ../install/hosts.json becomes ./install.hosts.json.mjs. A JSON
    file becomes a module that exports its value, because the runtime at Cloudflare takes no `with { type: "json" }`."""
    start = (folder / main).resolve()
    base = folder.resolve()
    names, order, found = {}, [], {}

    def name_of(path):
        if path not in names:
            flat = "main." + path.name if path == start else ".".join(p for p in pathlib.PurePath(os.path.relpath(path, base)).parts if p != "..")
            flat += ".mjs" if path.suffix == ".json" else ""
            count = 2
            while flat in names.values():
                flat = f"{count}.{flat}"
                count += 1
            names[path] = flat
            order.append(path)
        return names[path]

    def load(path):
        kind = KINDS.get(path.suffix)
        if kind is None:
            raise Stop(f"{path.name}: this script uploads no {path.suffix or 'such'} files")
        try:
            content = path.read_bytes()
        except FileNotFoundError:
            raise Stop(f"{path} is not there. When the Worker is built, build it first") from None
        if path.suffix == ".wasm":
            return kind, content
        text = content.decode("utf-8")
        if path.suffix == ".json":
            json.loads(text)
            return kind, f"export default JSON.parse({json.dumps(text)});\n".encode()
        if LATE_IMPORT.search(COMMENTS.sub("", text)):
            raise Stop(f"{path.name} has an import() that is only known when it runs: this script cannot say what it loads")

        def rewrite(match):
            what = match["what"]
            if match["head"].lstrip().startswith("export") and "from" not in match["head"]:
                return match[0]  # export default "a text"
            if what.startswith(OF_THE_RUNTIME):
                return match[0]
            if not what.startswith(("./", "../")):
                raise Stop(f"{path.name} imports the package {what}: only files of the repository are uploaded")
            return f"{match['head']}\"./{name_of((path.parent / what).resolve())}\""

        return kind, IMPORT.sub(rewrite, text).encode()

    name_of(start)
    while len(found) < len(order):
        path = order[len(found)]
        found[path] = load(path)
    return [(names[path], *found[path]) for path in order]


def metadata_of(config, modules, bindings, annotations):
    metadata = {
        "main_module": modules[0][0],
        "bindings": bindings,
        "compatibility_date": config["compatibility_date"],
        "keep_bindings": ["secret_text", "secret_key"],
        "observability": config.get("observability", {"enabled": False}),
        "logpush": config.get("logpush", False),
    }
    if config.get("compatibility_flags"):
        metadata["compatibility_flags"] = config["compatibility_flags"]
    if annotations:
        metadata["annotations"] = annotations
    return metadata


def form(parts):
    """(body, content type) of a multipart form. parts: [(field, file name or None, content type, bytes)]"""
    border = f"azlin-{randomness.token_hex(16)}"
    body = bytearray()
    for field, file, kind, content in parts:
        if re.search(r'["\r\n]', field + (file or "")):
            raise Stop(f"{field!r} cannot be the name of a part")
        name = f'name="{field}"' + (f'; filename="{file}"' if file else "")
        body += f"--{border}\r\nContent-Disposition: form-data; {name}\r\nContent-Type: {kind}\r\n\r\n".encode() + content + b"\r\n"
    return bytes(body + f"--{border}--\r\n".encode()), f"multipart/form-data; boundary={border}"


# ---- the API --------------------------------------------------------------------------------------

class NoRedirect(urllib.request.HTTPRedirectHandler):
    """A redirect would take the token to another address."""

    def redirect_request(self, *_):
        return None


class Refused(Stop):
    def __init__(self, text, status, codes=()):
        super().__init__(text)
        self.status = status
        self.codes = codes


def from_env(name, file_name):
    """The value of a variable, or of the file that the other variable names. Both are gone from the environment afterwards."""
    value, file = os.environ.pop(name, "").strip(), os.environ.pop(file_name, "")
    if value or not file:
        return value
    try:
        return pathlib.Path(file).read_text("utf-8").strip()
    except OSError as error:
        raise Stop(f"{file_name}: {error.strerror}") from None


def base_address():
    """Cloudflare, or the stand-in of a test. That one can only be on this computer, so no setting sends a token elsewhere."""
    test = os.environ.get("AZLIN_WORKERS_TEST", "")
    if not test:
        return API
    if not re.fullmatch(r"http://127\.0\.0\.1:\d{1,5}", test):
        raise Stop("AZLIN_WORKERS_TEST is not an address of this computer")
    return f"{test}/client/v4"


class Cloudflare:
    def __init__(self):
        self.base = base_address()
        self.token = from_env("CLOUDFLARE_API_TOKEN", "CF_API_TOKEN_FILE")
        self.given_account = from_env("CLOUDFLARE_ACCOUNT_ID", "CF_ACCOUNT_ID_FILE")
        if not self.token:
            raise Stop("there is no token for Cloudflare: set CLOUDFLARE_API_TOKEN or CF_API_TOKEN_FILE for this one command")
        if not re.fullmatch(r"[A-Za-z0-9_.~+/=-]+", self.token):
            raise Stop("the token for Cloudflare has a character that no token has")
        if self.given_account and not re.fullmatch(r"[0-9a-f]{32}", self.given_account):
            raise Stop("CLOUDFLARE_ACCOUNT_ID is not the id of an account (32 hexadecimal digits)")
        self.opener = urllib.request.build_opener(NoRedirect)
        self.wait = 0.01 if self.base != API else 3
        self.account = self.given_account

    def send(self, method, path, body=None, kind=None, token=None, timeout=60):
        """The bytes of an answer. Asks again when nobody answered or the answer says "later"."""
        for attempt in range(1, 5):
            request = urllib.request.Request(self.base + path, data=body, method=method, headers={"Authorization": f"Bearer {token or self.token}"})
            if kind:
                request.add_header("Content-Type", kind)
            shown = re.sub(r"accounts/[0-9a-f]+", "accounts/...", path.split("?")[0])
            try:
                with self.opener.open(request, timeout=timeout) as answer:
                    return answer.read()
            except urllib.error.HTTPError as error:
                status, text = error.code, error.read()
                try:
                    errors = [x for x in json.loads(text).get("errors") or [] if isinstance(x, dict)]
                except (ValueError, AttributeError):
                    errors = []
                why = "; ".join(f"{x.get('message')} [{x.get('code')}]" for x in errors) or f"HTTP {status}"
                problem = Refused(f"Cloudflare refused {method} {shown}: {why}", status, {x.get("code") for x in errors})
                later = status == 429 or status >= 500
            except (OSError, http.client.HTTPException) as error:
                reason = getattr(error, "reason", None) or error
                problem, later = Stop(f"Cloudflare did not answer {method} {shown} ({reason})"), True
            if not later or attempt == 4:
                raise problem
            time.sleep(self.wait * attempt)

    def call(self, method, path, data=None, whole=False, **more):
        """The `result` of a call that speaks JSON."""
        if data is not None:
            more |= {"body": json.dumps(data).encode(), "kind": "application/json"}
        text = self.send(method, path, **more)
        try:
            answer = json.loads(text) if text.strip() else {"success": True, "result": None}
        except ValueError:
            raise Stop(f"the answer to {method} {path.split('?')[0].split('/')[-1]} is no JSON") from None
        if not isinstance(answer, dict) or not answer.get("success"):
            raise Stop(f"Cloudflare says no success: {str(answer)[:300]}")
        return answer if whole else answer["result"]

    def or_none(self, *args, **more):
        try:
            return self.call(*args, **more)
        except Refused as error:
            if error.status == 404:
                return None
            raise

    def find_account(self, domains):
        """Sets the account: the given one, or the one that holds the domain of the first address."""
        if self.account:
            return
        if not domains:
            raise Stop("which account? Set CLOUDFLARE_ACCOUNT_ID or CF_ACCOUNT_ID_FILE for this command")
        zone = ".".join(domains[0].split(".")[-2:])
        found = [x for x in self.call("GET", f"/zones?name={zone}") if x["name"] == zone]
        if not found:
            raise Stop(f"this token does not see the domain {zone}. Set CLOUDFLARE_ACCOUNT_ID for this command, or give the token \"Zone: Read\"")
        self.account = found[0]["account"]["id"]

    def script(self, name):
        if not NAME.fullmatch(name):
            raise Stop(f"{name!r} is not the name of a Worker")
        return f"/accounts/{self.account}/workers/scripts/{name}"

    def live(self, name):
        """The version that gets all requests, or None when there is no such Worker."""
        answer = self.or_none("GET", f"{self.script(name)}/deployments")
        deployments = (answer or {}).get("deployments") or []
        if not deployments:
            return None
        versions = deployments[0]["versions"]
        if len(versions) != 1:
            raise Stop(f"{len(versions)} versions of {name} share the requests. End that first")
        return versions[0]["version_id"]

    def go_to(self, name, version, message, force=False):
        self.call("POST", f"{self.script(name)}/deployments" + ("?force=true" if force else ""), {
            "strategy": "percentage",
            "versions": [{"version_id": version, "percentage": 100}],
            "annotations": {"workers/message": message[:100]},
        })

    def domains(self):
        """{address: the Worker it belongs to} of the account."""
        found = {}
        for page in range(1, 41):
            answer = self.call("GET", f"/accounts/{self.account}/workers/domains/records?page={page}&per_page=50", whole=True)
            fresh = {x["hostname"]: x["service"] for x in answer["result"] or [] if x["hostname"] not in found}
            found |= fresh
            pages = (answer.get("result_info") or {}).get("total_pages")
            if not fresh or (pages is not None and page >= pages):
                break
        return found

    def upload_assets(self, name, folder):
        """Uploads the files of a folder that Cloudflare does not have yet. Gives the word that ties them to a version."""
        files = {}
        for path in sorted(folder.rglob("*")):
            relative = path.relative_to(folder).as_posix()
            if path.is_symlink():
                raise Stop(f"{relative} is a link: only plain files are uploaded")
            if path.is_dir() or relative in ("_headers", "_redirects"):
                continue
            if path.name.startswith("."):
                raise Stop(f"{relative} is a hidden file, and everybody could read it. Take it out of the folder")
            content = path.read_bytes()
            if len(content) > MAX_ASSET:
                raise Stop(f"{relative} is larger than 25 MiB")
            digest = hashlib.sha256(content + path.suffix.encode()).hexdigest()[:32]
            files["/" + relative] = (digest, content)
        manifest = {name: {"hash": digest, "size": len(content)} for name, (digest, content) in files.items()}
        session = self.call("POST", f"{self.script(name)}/assets-upload-session", {"manifest": manifest})
        done = session.get("jwt")
        by_hash = {digest: (path, content) for path, (digest, content) in files.items()}
        for bucket in session.get("buckets") or []:
            parts = []
            for digest in bucket:
                path, content = by_hash[digest]
                kind = mimetypes.guess_type(path)[0] or "application/octet-stream"
                kind += "; charset=utf-8" if kind.startswith("text/") else ""
                parts.append((digest, digest, kind, base64.b64encode(content)))
            body, kind = form(parts)
            answer = self.call("POST", f"/accounts/{self.account}/workers/assets/upload?base64=true", body=body, kind=kind, token=session["jwt"], timeout=300)
            done = (answer or {}).get("jwt") or done
        if not done:
            raise Stop("Cloudflare took the files of the site and gave nothing to tie them to a version")
        return done


# ---- the commands ---------------------------------------------------------------------------------

def say(text):
    print(text, file=sys.stderr, flush=True)


def plan(options):
    """What a deploy sends, without the network."""
    folder = pathlib.Path(options.folder)
    config = read_config(folder, options.env)
    more = {}
    for pair in options.var:
        key, equals, value = pair.partition("=")
        if not equals or not re.fullmatch(r"\w+", key):
            raise Stop(f"--var {key}: write it as KEY=VALUE")
        more[key] = value
    return folder, config, bindings_of(config, more), modules_of(folder, config["main"])


def show(options):
    _, config, bindings, modules = plan(options)
    print(json.dumps({
        "name": config["name"],
        "bindings": bindings,
        "domains": [x["pattern"] for x in config.get("routes", [])],
        "crons": config.get("triggers", {}).get("crons"),
        "modules": [{"name": name, "type": kind, "size": len(content), "sha256": hashlib.sha256(content).hexdigest()} for name, kind, content in modules],
    }, indent=1))


def read_secrets(names_taken):
    try:
        values = json.load(sys.stdin)
    except ValueError:
        raise Stop("--secrets: standard input holds no JSON object") from None
    if not isinstance(values, dict) or not all(is_text(v) and v for v in values.values()):
        raise Stop("--secrets: standard input must be a JSON object with a text for each name")
    both = sorted(set(values) & set(names_taken))
    if both:
        raise Stop(f"{both[0]} is a secret here, and wrangler.toml has it in the open")
    return [{"name": name, "type": "secret_text", "text": value} for name, value in values.items()]


def check_addresses(cloudflare, name, wanted):
    """Stops when an address is taken. True: all of them belong to this Worker already."""
    owners = cloudflare.domains()
    for address in wanted:
        if owners.get(address, name) != name:
            raise Stop(f"{address} belongs to the Worker {owners[address]}. Take it away there first")
    more = sorted(address for address, owner in owners.items() if owner == name and address not in wanted)
    if more:
        raise Stop(f"{name} also has the address {', '.join(more)}, and wrangler.toml does not name it. Write it there, or take it away in the dashboard")
    return all(address in owners for address in wanted)


def deploy(options):
    folder, config, bindings, modules = plan(options)
    name = config["name"]
    secret = read_secrets([x["name"] for x in bindings]) if options.secrets else []
    wanted = [x["pattern"] for x in config.get("routes", [])]
    cloudflare = Cloudflare()
    cloudflare.find_account(wanted)

    # everything that can say no comes before the upload
    has_addresses = check_addresses(cloudflare, name, wanted)
    before = cloudflare.live(name)
    if before:
        live = (cloudflare.call("GET", f"{cloudflare.script(name)}/versions/{before}").get("resources") or {}).get("bindings") or []
        new = {x["name"] for x in bindings + secret}
        lost = [x["name"] for x in live if x["type"] not in ("secret_text", "secret_key") and x["name"] not in new | set(options.drop)]
        if lost:
            raise Stop(f"the live version has {', '.join(lost)}, and the new one has not. Nothing was deployed. When it is meant to go: --drop {lost[0]}")
        opened = {x["name"] for x in live if x["type"] in ("secret_text", "secret_key")} & {x["name"] for x in bindings}
        if opened:
            raise Stop(f"{sorted(opened)[0]} is a secret of the live version, and wrangler.toml has it in the open. Nothing was deployed")

    annotations = {key: value for key, value in (("workers/message", options.message[:100]), ("workers/tag", options.tag[:25])) if value}
    metadata = metadata_of(config, modules, bindings + secret, annotations)
    if "assets" in config:
        site = (folder / config["assets"]["directory"]).resolve()
        rules = {key: config["assets"][key] for key in ("html_handling", "not_found_handling") if key in config["assets"]}
        rules |= {file: (site / file).read_text("utf-8") for file in ("_headers", "_redirects") if (site / file).is_file()}
        metadata["assets"] = {"jwt": cloudflare.upload_assets(name, site), "config": rules}
    body, kind = form([("metadata", None, "application/json", json.dumps(metadata).encode())] + [(n, n, k, content) for n, k, content in modules])
    address = cloudflare.script(name)
    if before:
        version = cloudflare.call("POST", f"{address}/versions?bindings_inherit=strict", body=body, kind=kind, timeout=300)["id"]
        cloudflare.go_to(name, version, options.message or "cloudflare.py deploy")
    else:
        # the first upload makes the Worker, and it has no address yet
        cloudflare.call("PUT", f"{address}?excludeScript=true&bindings_inherit=strict", body=body, kind=kind, timeout=300)
        version = cloudflare.live(name)
    # from here on the new version is live: the caller reads its id even when one of the next steps fails
    print(json.dumps({"name": name, "version": version, "before": before}), flush=True)

    step = "the settings of the Worker"
    try:
        cloudflare.call("PATCH", f"{address}/script-settings", {"logpush": metadata["logpush"], "observability": metadata["observability"]})
        step = "its address at workers.dev"
        cloudflare.call("POST", f"{address}/subdomain", {"enabled": config["workers_dev"], "previews_enabled": config.get("preview_urls", False)})
        step = "its timers"
        if "triggers" in config:
            cloudflare.call("PUT", f"{address}/schedules", [{"cron": x} for x in config["triggers"]["crons"]])
        step = "its addresses"
        if wanted and not has_addresses:
            # both words false: an address with another owner or a DNS record of its own is refused and not replaced
            cloudflare.call("PUT", f"{address}/domains/records", {
                "override_scope": True, "override_existing_origin": False, "override_existing_dns_record": False, "origins": [{"hostname": x} for x in wanted]})
    except Stop as error:
        raise Stop(f"version {version} of {name} is live, and {step} could not be set: {error}") from None
    say(f"{name}: version {version} is live (before: {before or 'none'})")


def live(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    version = cloudflare.live(options.worker)
    if version is None:
        say(f"there is no Worker {options.worker} in this account")
        return NOT_THERE
    print(version)


def versions(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    now = cloudflare.live(options.worker)
    answer = cloudflare.or_none("GET", f"{cloudflare.script(options.worker)}/versions?deployable=true") or {}
    for version in answer.get("items") or []:
        made = (version.get("metadata") or {}).get("created_on") or ""
        print("*" if version["id"] == now else " ", version["id"], made[:19], (version.get("annotations") or {}).get("workers/message") or "")


def go_to(options):
    if not VERSION.fullmatch(options.version):
        raise Stop("a version looks like 01234567-89ab-cdef-0123-456789abcdef")
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    # `force`: a version keeps the secrets it was made with, and the API asks back when they changed since
    cloudflare.go_to(options.worker, options.version, options.message or "cloudflare.py go-to", force=True)
    now = cloudflare.live(options.worker)
    if now != options.version:
        raise Stop(f"Cloudflare took the change, but {now} is live, not {options.version}")
    say(f"{options.worker}: version {now} is live")


def set_secret(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    secret_name(options)
    value = (getpass.getpass(f"{options.name} (not shown): ") if sys.stdin.isatty() else sys.stdin.read()).strip()
    if not value:
        raise Stop(f"{options.name} is empty")
    cloudflare.call("PUT", f"{cloudflare.script(options.worker)}/secrets", {"name": options.name, "text": value, "type": "secret_text"})
    say(f"{options.worker}: has the secret {options.name}")


def secret_name(options):
    if not re.fullmatch(r"\w+", options.name):
        raise Stop(f"{options.name!r} is not the name of a secret")


def delete_secret(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    secret_name(options)
    cloudflare.call("DELETE", f"{cloudflare.script(options.worker)}/secrets/{options.name}")
    say(f"{options.worker}: the secret {options.name} is gone")


def of_bucket(cloudflare, bucket, key=None):
    if not NAME.fullmatch(bucket):
        raise Stop(f"{bucket!r} is not the name of a bucket")
    return f"/accounts/{cloudflare.account}/r2/buckets/{bucket}" + (f"/objects/{urllib.parse.quote(key, safe='/')}" if key else "")


def bucket(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    try:
        if cloudflare.or_none("GET", of_bucket(cloudflare, options.bucket)) is not None:
            return say(f"{options.bucket}: exists")
        cloudflare.call("POST", f"/accounts/{cloudflare.account}/r2/buckets", {"name": options.bucket})
    except Refused as error:
        if 10042 in error.codes:
            raise Stop("R2 is not switched on for this account. Cloudflare dashboard: Storage & databases, R2, add the subscription (it asks for a payment method)") from None
        raise
    say(f"{options.bucket}: made")


def object_put(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    file = pathlib.Path(options.file)
    if file.stat().st_size > MAX_OBJECT:
        raise Stop(f"{file} is larger than 300 MB: Cloudflare takes no such object in one request")
    cloudflare.send("PUT", of_bucket(cloudflare, options.bucket, options.key), body=file.read_bytes(), kind=options.type, timeout=900)


def object_get(options):
    cloudflare = Cloudflare()
    cloudflare.find_account([])
    try:
        content = cloudflare.send("GET", of_bucket(cloudflare, options.bucket, options.key), timeout=900)
    except Refused as error:
        # 10007: the key is not there. A bucket that is not there (10006) is an error and must not look like an empty one.
        if error.status == 404 and 10007 in error.codes:
            say(f"{options.bucket} has no {options.key}")
            return NOT_THERE
        raise
    pathlib.Path(options.file).write_bytes(content)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    for name, run in (("show", show), ("deploy", deploy)):
        command = commands.add_parser(name)
        command.set_defaults(run=run)
        command.add_argument("folder")
        command.add_argument("--env", default="")
        command.add_argument("--var", action="append", default=[], metavar="KEY=VALUE")
        if name == "deploy":
            command.add_argument("--tag", default="")
            command.add_argument("--message", default="")
            command.add_argument("--secrets", action="store_true")
            command.add_argument("--drop", action="append", default=[], metavar="BINDING")
    for name, run, values in (("live", live, ["worker"]), ("versions", versions, ["worker"]), ("go-to", go_to, ["worker", "version"]), ("set-secret", set_secret, ["worker", "name"]),
                              ("delete-secret", delete_secret, ["worker", "name"]),
                              ("bucket", bucket, ["bucket"]), ("object-put", object_put, ["bucket", "key", "file"]), ("object-get", object_get, ["bucket", "key", "file"])):
        command = commands.add_parser(name)
        command.set_defaults(run=run)
        for value in values:
            command.add_argument(value)
        if name == "go-to":
            command.add_argument("--message", default="")
        if name == "object-put":
            command.add_argument("--type", default="application/octet-stream")
    options = parser.parse_args()
    try:
        if sys.version_info < (3, 11):
            raise Stop(f"this needs Python 3.11 or newer, and {sys.executable} is {sys.version.split()[0]}")
        return options.run(options) or 0
    except Stop as error:
        say(f"cloudflare.py: {error}")
    except KeyboardInterrupt:
        say("cloudflare.py: stopped at the terminal. What is live now: cloudflare.py live WORKER")
    return 1


if __name__ == "__main__":
    sys.exit(main())
