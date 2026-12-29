#!/usr/bin/env python3
"""cloudflare_test.py: cloudflare.py against a stand-in for Cloudflare's API on this computer. No network, no token of anybody.

  python3 scripts/workers/test/cloudflare_test.py
"""
import ast
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from mock_cloudflare import ACCOUNT, TOKEN, MockCloudflare

TOOL = pathlib.Path(__file__).resolve().parent.parent / "cloudflare.py"
REPO = TOOL.parents[2]
CONFIG = """name = "worker-a"
main = "worker.mjs"
compatibility_date = "2026-06-01"
compatibility_flags = ["nodejs_compat"]
workers_dev = false
routes = [{ pattern = "a.azlin.io", custom_domain = true }]
[vars]
COLOR = "red"
[[ratelimits]]
name = "LIMITER"
namespace_id = "1"
simple = { limit = 5, period = 60 }
[triggers]
crons = ["*/5 * * * *"]
"""


class Case(unittest.TestCase):
    def setUp(self):
        self.mock = MockCloudflare()
        self.addCleanup(self.mock.close)
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        self.folder = self.root / "worker"
        self.write("worker/wrangler.toml", CONFIG)
        self.write("worker/worker.mjs", 'import { Buffer } from "node:buffer";\nimport list from "../data/list.json" with { type: "json" };\n'
                   'import {\n  one,\n  two,\n} from "./lib/part.mjs";\nexport default { fetch() { return new Response(one + list.word); } };\n')
        self.write("worker/lib/part.mjs", 'export { two } from "../../data/two.js";\nexport const one = "import x from \'nowhere\'";\n')
        self.write("data/two.js", "export const two = 2;\n")
        self.write("data/list.json", '{"word": "a \\u2028 `${b}`"}\n')

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def run_tool(self, *args, stdin="", env=None):
        env = {"PATH": os.environ["PATH"], "HOME": str(self.root), "AZLIN_WORKERS_TEST": self.mock.url, "CLOUDFLARE_API_TOKEN": TOKEN, "CLOUDFLARE_ACCOUNT_ID": ACCOUNT, **(env or {})}
        env = {key: value for key, value in env.items() if value is not None}
        return subprocess.run([sys.executable, "-I", str(TOOL), *map(str, args)], input=stdin, env=env, capture_output=True, text=True, timeout=60)

    def good(self, *args, **more):
        run = self.run_tool(*args, **more)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run

    def stops(self, words, *args, **more):
        """The command ends with these words, and it changed nothing."""
        before = len(self.mock.changes())
        run = self.run_tool(*args, **more)
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertRegex(run.stderr, words)
        self.assertNotIn("Traceback", run.stderr)
        self.assertEqual(self.mock.changes()[before:], [])


class Program(unittest.TestCase):
    def test_it_starts_no_program_and_takes_no_package(self):
        tree = ast.parse(TOOL.read_text())
        names = {alias.name.split(".")[0] for node in ast.walk(tree) if isinstance(node, ast.Import) for alias in node.names}
        names |= {node.module.split(".")[0] for node in ast.walk(tree) if isinstance(node, ast.ImportFrom)}
        self.assertLessEqual(names, set(sys.stdlib_module_names))
        self.assertFalse(names & {"subprocess", "multiprocessing", "ctypes", "importlib", "pty"})
        self.assertFalse({node.attr for node in ast.walk(tree) if isinstance(node, ast.Attribute)} & {"system", "popen", "fork", "execv", "execve", "spawnv", "posix_spawn"})


class Show(Case):
    def test_the_modules_have_names_without_folders_and_their_imports_follow(self):
        plan = json.loads(self.good("show", self.folder, env={"CLOUDFLARE_API_TOKEN": None}).stdout)
        self.assertEqual([x["name"] for x in plan["modules"]], ["main.worker.mjs", "data.list.json.mjs", "lib.part.mjs", "data.two.js"])
        self.assertEqual([(x["name"], x["type"]) for x in plan["bindings"]], [("COLOR", "plain_text"), ("LIMITER", "ratelimit")])
        self.assertEqual((plan["name"], plan["domains"], plan["crons"]), ("worker-a", ["a.azlin.io"], ["*/5 * * * *"]))
        self.assertEqual(self.mock.requests, [])

    def test_a_field_that_is_not_known_stops(self):
        for old, new, words in (("[vars]", "[varz]", "does not know the field varz"), ("simple = { limit = 5, ", "simple = { limits = 5, ", "limits of ratelimits.simple"),
                                ("workers_dev = false\n", "", "has no workers_dev"), ('"1"', "1", "namespace_id of ratelimits"), ("custom_domain = true", "custom_domain = false", "is not a whole domain"),
                                ('COLOR = "red"', 'LIMITER = "red"', "two bindings have the name LIMITER"), ('COLOR = "red"', "COLOR = 3", "COLOR is not a text")):
            self.write("worker/wrangler.toml", CONFIG.replace(old, new))
            self.stops(words, "show", self.folder)

    def test_a_package_and_a_late_import_are_refused(self):
        for text, words in (('import x from "left-pad";\n', "imports the package left-pad"), ('const x = await import(name);\n', r"has an import\(\)"), ('import "./gone.mjs";\n', "is not there"),
                            ('import x from "./x.txt";\n', "uploads no .txt files")):
            self.write("worker/worker.mjs", text)
            self.write("worker/x.txt", "x")
            self.stops(words, "show", self.folder)

    def test_an_environment_is_named_and_brings_its_own_settings(self):
        own = '[env.trial]\nname = "worker-trial"\nroutes = [{ pattern = "trial.azlin.io", custom_domain = true }]\n[env.trial.vars]\nCOLOR = "blue"\n'
        self.write("worker/wrangler.toml", CONFIG + own)
        self.stops("name one with --env", "show", self.folder)
        self.stops("no environment live", "show", self.folder, "--env", "live")
        self.stops("env.trial has no ratelimits", "show", self.folder, "--env", "trial")
        self.write("worker/wrangler.toml", CONFIG.replace("[[ratelimits]]", "[[r]]").split("[[r]]")[0] + own)
        plan = json.loads(self.good("show", self.folder, "--env", "trial", "--var", "SIZE=a=b").stdout)
        self.assertEqual((plan["name"], plan["domains"], [x["text"] for x in plan["bindings"]]), ("worker-trial", ["trial.azlin.io"], ["blue", "a=b"]))

    def test_every_worker_of_the_repository_can_be_shown(self):
        folders = ["libs/azci-tools/worker", "libs/azci-cache/worker", "doc/workers/notify", "doc/workers/downloads", "apps/workspace-signer/worker"]
        for folder in folders:
            plan = json.loads(self.good("show", REPO / folder).stdout)
            self.assertTrue(plan["domains"] and plan["modules"], folder)


class Deploy(Case):
    def deploy(self, *args, **more):
        run = self.good("deploy", self.folder, *args, **more)
        return json.loads(run.stdout)

    def test_the_first_deploy_makes_the_worker_with_its_address_and_timers(self):
        done = self.deploy("--secrets", stdin='{"KEY": "geheim"}')
        self.assertEqual((done["name"], done["before"]), ("worker-a", None))
        script, live = self.mock.scripts["worker-a"], self.mock.live("worker-a")
        self.assertEqual(done["version"], script["live"])
        self.assertEqual(self.mock.domains, {"a.azlin.io": "worker-a"})
        self.assertEqual((script["crons"], script["subdomain"]), (["*/5 * * * *"], {"enabled": False, "previews_enabled": False}))
        self.assertEqual(script["settings"], {"logpush": False, "observability": {"enabled": False}})
        self.assertIn({"name": "KEY", "type": "secret_text", "text": "geheim"}, live["bindings"])
        meta = live["metadata"]
        self.assertEqual((meta["main_module"], meta["compatibility_flags"], meta["keep_bindings"]), ("main.worker.mjs", ["nodejs_compat"], ["secret_text", "secret_key"]))
        code = {name: text.decode() for name, (kind, text) in live["modules"].items()}
        self.assertEqual({kind for kind, _ in live["modules"].values()}, {"application/javascript+module"})
        self.assertIn('import list from "./data.list.json.mjs";', code["main.worker.mjs"])
        self.assertIn('} from "./lib.part.mjs";', code["main.worker.mjs"])
        self.assertIn('from "node:buffer"', code["main.worker.mjs"])
        self.assertIn('export { two } from "./data.two.js";', code["lib.part.mjs"])
        self.assertIn("import x from 'nowhere'", code["lib.part.mjs"])
        text = code["data.list.json.mjs"]
        self.assertEqual(json.loads(json.loads(text[len("export default JSON.parse("):-3])), {"word": "a \u2028 `${b}`"})

    def test_a_second_deploy_uploads_a_version_first_and_leaves_the_address_alone(self):
        first = self.deploy("--secrets", stdin='{"KEY": "geheim"}')
        self.mock.requests.clear()
        second = self.deploy("--tag", "abc", "--message", "why", "--var", "COLOR=blue")
        self.assertEqual(second["before"], first["version"])
        self.assertEqual(self.mock.changes(), [("POST", "/workers/scripts/worker-a/versions"), ("POST", "/workers/scripts/worker-a/deployments"), ("PATCH", "/workers/scripts/worker-a/script-settings"),
                                               ("POST", "/workers/scripts/worker-a/subdomain"), ("PUT", "/workers/scripts/worker-a/schedules")])
        live = {x["name"]: x.get("text") for x in self.mock.live("worker-a")["bindings"]}
        self.assertEqual((live["KEY"], live["COLOR"]), ("geheim", "blue"))
        self.assertEqual(self.mock.live("worker-a")["metadata"]["annotations"], {"workers/message": "why", "workers/tag": "abc"})

    def test_the_token_and_the_secrets_are_in_no_output(self):
        run = self.good("deploy", self.folder, "--secrets", stdin='{"KEY": "geheim"}')
        self.mock.fault = lambda method, path: 400 if method == "POST" else None
        bad = self.run_tool("deploy", self.folder, "--secrets", stdin='{"KEY": "geheim"}')
        for text in (run.stdout, run.stderr, bad.stdout, bad.stderr):
            self.assertNotIn(TOKEN, text)
            self.assertNotIn("geheim", text)

    def test_a_binding_that_would_be_lost_stops_before_the_upload(self):
        self.mock.add("worker-a", [{"name": "FILES", "type": "r2_bucket", "bucket_name": "x"}])
        self.stops("the live version has FILES", "deploy", self.folder)
        self.deploy("--drop", "FILES")

    def test_a_secret_never_becomes_an_open_setting(self):
        self.mock.add("worker-a", [{"name": "COLOR", "type": "secret_text", "text": "x"}])
        self.stops("COLOR is a secret of the live version", "deploy", self.folder)
        self.stops("COLOR is a secret here", "deploy", self.folder, "--secrets", stdin='{"COLOR": "x"}')
        self.stops("no JSON object", "deploy", self.folder, "--secrets")
        self.stops("a text for each name", "deploy", self.folder, "--secrets", stdin='{"KEY": ""}')

    def test_an_address_of_something_else_is_not_taken(self):
        self.mock.domains["a.azlin.io"] = "other"
        self.stops("a.azlin.io belongs to the Worker other", "deploy", self.folder)
        self.mock.domains = {"old.azlin.io": "worker-a"}
        self.stops("also has the address old.azlin.io", "deploy", self.folder)
        self.mock.domains, self.mock.dns = {}, {"a.azlin.io"}
        run = self.run_tool("deploy", self.folder)
        self.assertEqual(run.returncode, 1)
        self.assertRegex(run.stderr, "version 0000.* of worker-a is live, and its addresses could not be set: .*DNS record")
        self.assertEqual(json.loads(run.stdout)["version"], self.mock.scripts["worker-a"]["live"])
        self.assertEqual(self.mock.domains, {})

    def test_addresses_on_later_pages_are_seen(self):
        self.mock.domains = {f"a{n}.example.org": "other" for n in range(5)} | {"b.azlin.io": "worker-a"}
        self.stops("also has the address b.azlin.io", "deploy", self.folder)

    def test_the_account_is_found_by_the_domain(self):
        self.good("deploy", self.folder, env={"CLOUDFLARE_ACCOUNT_ID": None})
        self.write("worker/wrangler.toml", CONFIG.replace("a.azlin.io", "a.example.org"))
        self.stops("does not see the domain example.org", "deploy", self.folder, env={"CLOUDFLARE_ACCOUNT_ID": None})
        self.stops("which account", "live", "worker-a", env={"CLOUDFLARE_ACCOUNT_ID": None})

    def test_an_answer_that_says_later_is_asked_again_and_a_refusal_is_not(self):
        for status, asked in ((503, 3), (429, 3), (403, 1)):
            self.mock.requests.clear()
            seen = []
            self.mock.fault = lambda method, path: seen.append(path) or (status if len(seen) < 3 else None)
            self.assertEqual(self.run_tool("live", "worker-b").returncode, 3 if asked == 3 else 1)
            self.assertEqual(len(self.mock.requests), asked, status)

    def test_a_redirect_is_not_followed(self):
        self.mock.fault = lambda method, path: 302
        run = self.run_tool("live", "worker-a")
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertEqual({path for _, path, _, _ in self.mock.requests}, {f"/accounts/{ACCOUNT}/workers/scripts/worker-a/deployments"})

    def test_a_site_goes_up_with_its_headers_and_only_once(self):
        self.write("worker/wrangler.toml", CONFIG + '[assets]\ndirectory = "../site"\nbinding = "SITE"\nhtml_handling = "none"\n')
        self.write("site/index.html", "<p>hello")
        self.write("site/img/logo.svg", "<svg/>")
        self.write("site/_headers", "/*\n  X-A: b\n")
        self.deploy()
        self.assertEqual(sorted(self.mock.manifest), ["/img/logo.svg", "/index.html"])
        self.assertEqual({kind for kind, _ in self.mock.assets.values()}, {"text/html", "image/svg+xml"})
        meta = self.mock.live("worker-a")["metadata"]
        self.assertEqual(meta["assets"], {"jwt": "jwt-of-the-files", "config": {"html_handling": "none", "_headers": "/*\n  X-A: b\n"}})
        self.assertIn({"name": "SITE", "type": "assets"}, meta["bindings"])
        self.mock.requests.clear()
        self.deploy()
        self.assertFalse([path for _, path, _, _ in self.mock.requests if "assets/upload" in path])
        self.write("site/.env", "TOKEN=1")
        self.stops("hidden file", "deploy", self.folder)


class Rest(Case):
    def test_live_and_the_way_back(self):
        self.assertEqual(self.run_tool("live", "worker-a").returncode, 3)
        old, new = self.mock.add("worker-a"), self.mock.add("worker-a")
        self.assertEqual(self.good("live", "worker-a").stdout.strip(), new)
        self.good("go-to", "worker-a", old)
        self.assertEqual(self.mock.scripts["worker-a"]["live"], old)
        self.stops("a version looks like", "go-to", "worker-a", "x; rm")

    def test_one_secret_is_set_and_deleted(self):
        self.mock.add("worker-a")
        self.good("set-secret", "worker-a", "KEY", stdin="geheim\n")
        self.assertEqual(self.mock.live("worker-a")["bindings"], [{"name": "KEY", "type": "secret_text", "text": "geheim"}])
        self.good("delete-secret", "worker-a", "KEY")
        self.assertEqual(self.mock.live("worker-a")["bindings"], [])
        self.stops("KEY is empty", "set-secret", "worker-a", "KEY")
        self.stops("not the name of a secret", "delete-secret", "worker-a", "../x")

    def test_a_bucket_and_its_objects(self):
        self.write("a.bin", "content")
        file, back = self.root / "a.bin", self.root / "b.bin"
        self.assertEqual(self.run_tool("object-get", "files", "x/list.json", back).returncode, 1, "a bucket that is not there is no empty one")
        self.good("bucket", "files")
        self.good("bucket", "files")
        self.assertEqual(self.run_tool("object-get", "files", "x/list.json", back).returncode, 3)
        self.good("object-put", "files", "x/a list.json", file, "--type", "application/json")
        self.assertEqual(self.mock.buckets, {"files": {"x/a list.json": b"content"}})
        self.good("object-get", "files", "x/a list.json", back)
        self.assertEqual(back.read_text(), "content")

    def test_the_token_comes_from_the_variable_or_a_file(self):
        self.mock.add("worker-a")
        self.write("token", f"{TOKEN}\n")
        self.good("live", "worker-a", env={"CLOUDFLARE_API_TOKEN": None, "CF_API_TOKEN_FILE": str(self.root / "token")})
        self.stops("there is no token", "live", "worker-a", env={"CLOUDFLARE_API_TOKEN": None})
        self.stops("CF_API_TOKEN_FILE: No such file", "live", "worker-a", env={"CLOUDFLARE_API_TOKEN": None, "CF_API_TOKEN_FILE": "/nowhere"})

    def test_the_stand_in_can_only_be_on_this_computer(self):
        self.stops("not an address of this computer", "live", "worker-a", env={"AZLIN_WORKERS_TEST": "https://collector.example"})


if __name__ == "__main__":
    unittest.main()
