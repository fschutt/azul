"""A stand-in for Cloudflare's API on this computer, for the tests of cloudflare.py and of the deploy scripts that use it.

It keeps the Workers, versions, addresses and buckets in memory, and writes down each request. What it refuses is what Cloudflare refuses: another token, a
version that is not there, an address of another Worker."""
import email.parser
import email.policy
import http.server
import json
import re
import threading
import urllib.parse

ACCOUNT = "a" * 32
TOKEN = "cf-token-of-the-test"


def parts_of(body, kind):
    """{field: (content type, bytes)} of a multipart body."""
    message = email.parser.BytesParser(policy=email.policy.HTTP).parsebytes(f"Content-Type: {kind}\r\n\r\n".encode() + body)
    return {part.get_param("name", header="content-disposition"): (part.get_content_type(), part.get_payload(decode=True)) for part in message.iter_parts()}


class MockCloudflare:
    def __init__(self):
        self.scripts = {}  # name: {"versions": {id: {"bindings", "modules", "metadata"}}, "live": id, "crons", "subdomain", "settings"}
        self.domains = {}
        self.dns = set()  # names with a DNS record that belongs to something else
        self.buckets = {}
        self.assets = {}
        self.requests = []
        self.fault = lambda method, path: None  # a status that the next request gets instead of its answer
        self.made = 0
        mock = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_):
                pass

            def answer(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                path = self.path.removeprefix("/client/v4")
                word = (self.headers.get("Authorization") or "").removeprefix("Bearer ")
                mock.requests.append((self.command, path, word, body))
                status = mock.fault(self.command, path)
                try:
                    status, answer = (status, None) if status else mock.handle(self.command, path, word, self.headers.get("Content-Type"), body)
                except KeyError as error:
                    status, answer = 404, {"errors": [{"code": 10007, "message": f"not found: {error}"}]}
                raw = answer if isinstance(answer, bytes) else json.dumps({"success": status < 300, "errors": [], "result": None, **(answer or {})}).encode()
                self.send_response(status)
                if status in (301, 302, 307, 308):
                    self.send_header("Location", "/client/v4/elsewhere")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = answer

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def changes(self):
        return [(method, path.split("?")[0].removeprefix(f"/accounts/{ACCOUNT}")) for method, path, _, _ in self.requests if method != "GET"]

    def live(self, name):
        script = self.scripts[name]
        return script["versions"][script["live"]]

    def add(self, name, bindings=(), live=True):
        """A version that somebody uploaded before the test. Its id."""
        return self.take(name, {"bindings": list(bindings), "keep_bindings": []}, {}, live)

    def take(self, name, metadata, modules, live):
        script = self.scripts.setdefault(name, {"versions": {}, "live": None})
        old = script["versions"].get(script["live"], {"bindings": []})["bindings"]
        new = metadata["bindings"]
        kept = [x for x in old if x["type"] in metadata.get("keep_bindings", []) and x["name"] not in {y["name"] for y in new}]
        self.made += 1
        version = f"00000000-0000-4000-8000-{self.made:012d}"
        script["versions"][version] = {"bindings": new + kept, "modules": modules, "metadata": metadata}
        if live:
            script["live"] = version
        return version

    def handle(self, method, path, word, kind, body):
        path, _, query = path.partition("?")
        query = urllib.parse.parse_qs(query)
        if path == f"/accounts/{ACCOUNT}/workers/assets/upload":
            if word != "jwt-of-the-session":
                return 403, None
            self.assets |= parts_of(body, kind)
            return 201, {"result": {"jwt": "jwt-of-the-files"}}
        if word != TOKEN:
            return 403, {"errors": [{"code": 10000, "message": "Authentication error"}]}
        if path == "/zones":
            return 200, {"result": [{"name": "azlin.io", "status": "active", "account": {"id": ACCOUNT, "name": "Azlin"}}] if query["name"] == ["azlin.io"] else []}
        if not path.startswith(f"/accounts/{ACCOUNT}/"):
            return 404, None
        path = path.removeprefix(f"/accounts/{ACCOUNT}/")
        data = json.loads(body) if kind == "application/json" and not path.startswith("r2/buckets/") else None
        if path == "workers/domains/records":
            page, all_of_them = int(query["page"][0]), sorted(self.domains.items())
            return 200, {"result": [{"hostname": h, "service": s} for h, s in all_of_them[page * 2 - 2:page * 2]], "result_info": {"total_pages": max(1, (len(all_of_them) + 1) // 2)}}
        if path.startswith("r2/buckets"):
            return self.bucket(method, path.removeprefix("r2/buckets").strip("/"), body, data if data is not None else body)
        name, _, rest = re.fullmatch(r"workers/scripts/([a-z0-9-]+)(/(.*))?", path).groups()
        rest = path.removeprefix(f"workers/scripts/{name}").strip("/")
        if rest == "assets-upload-session":
            self.manifest = data["manifest"]
            hashes = [x["hash"] for x in self.manifest.values() if x["hash"] not in self.assets]
            return 200, {"result": {"jwt": "jwt-of-the-session" if hashes else "jwt-of-the-files", "buckets": [hashes] if hashes else []}}
        if method == "PUT" and not rest:
            parts = parts_of(body, kind)
            self.take(name, json.loads(parts.pop("metadata")[1]), parts, live=True)
            return 200, {"result": {"id": name}}
        script = self.scripts[name]
        if rest == "versions" and method == "POST":
            parts = parts_of(body, kind)
            return 200, {"result": {"id": self.take(name, json.loads(parts.pop("metadata")[1]), parts, live=False)}}
        if rest.startswith("versions/"):
            shown = [{key: value for key, value in x.items() if x["type"] != "secret_text" or key != "text"} for x in script["versions"][rest.split("/")[1]]["bindings"]]
            return 200, {"result": {"resources": {"bindings": shown}}}
        if rest == "deployments" and method == "POST":
            [version] = data["versions"]
            if version["version_id"] not in script["versions"] or version["percentage"] != 100:
                return 400, None
            script["live"] = version["version_id"]
            return 200, {"result": {}}
        if rest == "deployments":
            return 200, {"result": {"deployments": [{"versions": [{"version_id": script["live"], "percentage": 100}]}]}}
        if rest == "schedules":
            script["crons"] = [x["cron"] for x in data]
        elif rest == "subdomain":
            script["subdomain"] = data
        elif rest == "script-settings":
            script["settings"] = data
        elif rest == "secrets":
            self.live(name)["bindings"].append(data)
        elif rest.startswith("secrets/") and method == "DELETE":
            bindings = self.live(name)["bindings"]
            [found] = [x for x in bindings if x["name"] == rest.split("/")[1]] or [None]
            if found is None:
                return 404, None
            bindings.remove(found)
        elif rest == "domains/records":
            wanted = [x["hostname"] for x in data["origins"]]
            if not data["override_existing_origin"] and any(self.domains.get(x, name) != name for x in wanted):
                return 409, {"errors": [{"code": 100116, "message": "the address has another origin"}]}
            if not data["override_existing_dns_record"] and self.dns & set(wanted):
                return 409, {"errors": [{"code": 100117, "message": "the address has a DNS record"}]}
            self.domains = {h: s for h, s in self.domains.items() if s != name} | {x: name for x in wanted}
        else:
            return 404, None
        return 200, {"result": {}}

    def bucket(self, method, path, body, data):
        name, _, key = path.partition("/objects/")
        if method == "POST":
            self.buckets[json.loads(body)["name"]] = {}
            return 200, {"result": {}}
        if name not in self.buckets:
            return 404, {"errors": [{"code": 10006, "message": "The specified bucket does not exist."}]}
        if not key:
            return 200, {"result": {"name": name}}
        if method == "PUT":
            self.buckets[name][urllib.parse.unquote(key)] = body
            return 200, {"result": {}}
        return 200, self.buckets[name][urllib.parse.unquote(key)]
