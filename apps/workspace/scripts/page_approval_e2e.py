#!/usr/bin/env python3
"""The approval of a page with two people, real programs and a proxy of its own.

  page_approval_e2e.py BIN OUT [--keep]

BIN holds AzDrive, AzWorkspace and azproxy (built with the e2e executor), pages_workspace (an example of azlin-workspace-core) and
libazul.so. OUT gets the pictures and the logs. Everything runs as this user on the loopback: an sshd of its own on a high port, a proxy
in the mode user under an instance name of its own, two home folders and one shared folder. All of it is taken away at the end.

Sam (AzDrive) sends a page. Ada (AzWorkspace) reads what it asks for, compares the code and approves it. The proxy serves it, and not
before. A second version that asks for nothing new goes live by the rule. A third one asks for one host more: it waits, the proxy refuses
the bare file, Ada refuses it with a reason, and Sam reads the reason. Ada takes requests
on a desktop window and reviews them on a phone, where the review is a sheet in the window (on a desktop it is a dialog, a window of its own,
which a scenario of this kind cannot press). Sam sends the first page from a desktop and the later ones from a phone.
"""
import glob, json, os, re, shutil, signal, subprocess, sys, tempfile, time, urllib.error, urllib.request

HOST = "shop.example.org"
SSH_PORT, PROXY_PORT = 22622, 18622
INSTANCE = "approval-e2e"
LOGIN = "#workspace-login-create"
ESC = re.compile(r"\x1b\[[0-9;]*m")
CLOSED = "default-src 'self'; form-action 'self'"
WIDER = CLOSED + "; connect-src 'self' https://api.example.net"


def frames(ms=0):
    steps = [{"op": "wait_frame"}, {"op": "wait_frame"}, {"op": "wait_settled", "timeout_ms": 4000}, {"op": "wait_frame"}]
    return ([{"op": "wait", "ms": ms, "real": True}] if ms else []) + steps


def click(selector=None, text=None, ms=0):
    return [{"op": "click", **({"selector": selector} if selector else {"text": text})}] + frames(ms)


def press(selector, ms=0):
    """A press on something that may lie below the visible part of a sheet."""
    return [{"op": "scroll_into_view", "selector": selector, "block": "center", "behavior": "instant"}] + frames() + click(selector, ms=ms)


def field(selector, text):
    return [{"op": "click", "selector": selector}, {"op": "wait_frame"}, {"op": "text_input", "text": text}] + frames()


def there(*selectors):
    return [{"op": "assert_exists", "selector": s} for s in selectors]


def gone(*selectors):
    return [{"op": "assert_not_exists", "selector": s} for s in selectors]


def found(text):
    return [{"op": "find_node_by_text", "text": text}, {"op": "assert_response", "contains": '"found":true'}]


def shot(text):
    return [{"op": "print", "text": "SHOT " + text}, {"op": "take_screenshot"}]


# The one row of the list on a desktop window: a click beside its name selects it.
ROW = [{"op": "click", "x": 330, "y": 173}] + frames(500)
# The same row on a phone, and the button Share of the band there.
ROW_PHONE = [{"op": "long_press", "x": 200, "y": 218, "duration_ms": 600}] + frames(500)
SHARE_PHONE = [{"op": "click", "x": 256, "y": 31}] + frames(700)


class Bed:
    def __init__(self, bins, out):
        self.bins, self.out = os.path.abspath(bins), os.path.abspath(out)
        self.tmp = tempfile.mkdtemp(prefix="page-approval-")
        self.sshd = None
        self.failed = []
        for name in ("sam/home/shop", "sam/data", "sam/tmp", "ada/.azlin", "ada/tmp", "team", "ssh"):
            os.makedirs(self.path(name), mode=0o700, exist_ok=True)
        os.makedirs(self.out, exist_ok=True)

    def path(self, name):
        return os.path.join(self.tmp, name)

    def note(self, what, ok, more=""):
        print(f"{'ok  ' if ok else 'FAIL'} {what}{'  ' + more if more and not ok else ''}", flush=True)
        if not ok:
            self.failed.append(what)
        return ok

    def run(self, args, env=None, timeout=240):
        base = {"PATH": os.environ["PATH"], "HOME": self.tmp, "LD_LIBRARY_PATH": self.bins, "LANG": "C.UTF-8", "XDG_RUNTIME_DIR": os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")}
        return subprocess.run(args, env={**base, **(env or {})}, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout, text=True, errors="replace")

    def server_program(self):
        """The azproxy for the server: `azproxy-server`, a static one, or the one of this computer."""
        static = os.path.join(self.bins, "azproxy-server")
        return static if os.path.isfile(static) else os.path.join(self.bins, "azproxy")

    def azproxy(self, *args, timeout=240):
        return self.run([os.path.join(self.bins, "azproxy"), *args], {"AZPROXY_HOME": self.path("ada/azproxy")}, timeout)

    # ---- the server ----

    def start_server(self):
        ssh = self.path("ssh")
        for name in ("host", "ada"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", f"{ssh}/{name}"], check=True)
        shutil.copy(f"{ssh}/ada.pub", f"{ssh}/authorized")
        with open(f"{ssh}/config", "w") as f:
            f.write(f"Port {SSH_PORT}\nListenAddress 127.0.0.1\nHostKey {ssh}/host\nAuthorizedKeysFile {ssh}/authorized\nPidFile {ssh}/pid\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nSubsystem sftp internal-sftp\n")
        self.sshd = subprocess.Popen(["/usr/sbin/sshd", "-D", "-e", "-f", f"{ssh}/config"], stdout=open(f"{self.out}/sshd.log", "w"), stderr=subprocess.STDOUT)
        time.sleep(1)
        print_ = subprocess.run(["ssh-keygen", "-lf", f"{ssh}/host.pub"], capture_output=True, text=True).stdout.split()[1]
        user = subprocess.run(["id", "-un"], capture_output=True, text=True).stdout.strip()
        made = self.azproxy("install", "--ssh", f"{user}@127.0.0.1:{SSH_PORT}", "--key", f"{ssh}/ada", "--host-key", print_, "--name", "web1", "--mode", "user", "--instance", INSTANCE, "--port", str(PROXY_PORT), "--network", "main", "--binary", self.server_program(), timeout=300)
        with open(f"{self.out}/install.log", "w") as f:
            f.write(made.stdout)
        ok = self.note("the proxy is installed", made.returncode == 0, made.stdout[-600:])
        bed = self.run([f"{self.bins}/pages_workspace", self.path("ada/.azlin"), "127.0.0.1", str(SSH_PORT), user, "web1", "main"])
        return ok and self.note("the workspace is made", bed.returncode == 0, bed.stdout)

    def served(self):
        """What the proxy answers for the host: the body, or the status."""
        request = urllib.request.Request(f"http://127.0.0.1:{PROXY_PORT}/", headers={"Host": HOST})
        try:
            return urllib.request.urlopen(request, timeout=5).read().decode()
        except urllib.error.HTTPError as error:
            return f"status {error.code}"
        except OSError as error:
            return f"no answer: {error}"

    def serves(self, want):
        for _ in range(20):
            body = self.served()
            if want in body:
                return self.note(f"the proxy serves {want!r}", True)
            time.sleep(0.5)
        return self.note(f"the proxy serves {want!r}", False, body[:200])

    def stop(self, keep):
        listing = self.azproxy("remove", "web1", "--yes")
        with open(f"{self.out}/remove.log", "w") as f:
            f.write(listing.stdout)
        # the proxy ran as this user, so the test sites that the removal kept are in the home folder
        kept = re.search(r"^kept there: (\S+)", listing.stdout, re.MULTILINE)
        if kept and os.path.dirname(kept[1]) == os.path.expanduser("~/azproxy-kept"):
            shutil.rmtree(kept[1], ignore_errors=True)
        if self.sshd:
            self.sshd.send_signal(signal.SIGTERM)
        if keep:
            print("kept", self.tmp)
        else:
            shutil.rmtree(self.tmp, ignore_errors=True)

    # ---- the two people ----

    def page(self, number, policy):
        # azproxy.json is what the packager reads: of an sdt.toml it makes one at the first package, and reads that one from then on.
        with open(self.path("sam/home/shop/azproxy.json"), "w") as f:
            json.dump({"format": 3, "site": {"name": "Winter shop", "hosts": [HOST], "kind": "static"}, "headers": [{"match": "/*", "set": {"Content-Security-Policy": policy}}]}, f)
        with open(self.path("sam/home/shop/index.html"), "w") as f:
            f.write(f"<!doctype html><title>Shop</title><h1>Winter sale {number}</h1>\n")

    def app(self, binary, name, steps, env, args):
        shots = f"{self.out}/{name}"
        shutil.rmtree(shots, ignore_errors=True)
        os.makedirs(shots)
        script = f"{self.out}/{name}.json"
        with open(script, "w") as f:
            json.dump([{"name": name.replace("-", "_"), "description": name, "steps": steps}], f, indent=1)
        env = {"AZ_BACKEND": "headless", "AZ_E2E": script, "AZ_E2E_SHOT_DIR": shots, "AZ_LOG": "off", **env}
        ran = self.run([os.path.join(self.bins, binary), *args], env, 400)
        text = ESC.sub("", ran.stdout)
        with open(f"{self.out}/{name}.log", "w") as f:
            f.write(text)
        ok = " 0 failed" in "".join(line for line in text.splitlines() if line.startswith("test result:"))
        why = [line for line in text.splitlines() if "FAIL" in line or "panicked" in line or "error" in line.lower()]
        self.note(name, ok, " | ".join(why[:4])[:900])
        return text

    def start(self, form):
        size = {"width": 412, "height": 915} if form == "phone" else {"width": 1280, "height": 800}
        return [{"op": "resize", **size}, {"op": "set_mode", "mode": "light"}, {"op": "set_theme", "theme": "flora"}] + frames(1500)

    def sam(self, name, form, steps):
        drives = {"format": "azul-storage.drives", "version": 1, "drives": [{"id": "team", "name": "Team", "location": {"kind": "local", "root": self.path("team")}}]}
        with open(self.path("sam/drives.json"), "w") as f:
            json.dump(drives, f)
        env = {
            "HOME": self.path("sam"), "AZPROXY_HOME": self.path("sam/azproxy"), "AZLIN_DATA": self.path("sam/data"), "AZLIN_CONFIG": self.path("sam/none.json"),
            "AZUL_DRIVES": self.path("sam/drives.json"), "AZDRIVE_HOME": self.path("sam/home"), "AZDRIVE_DOWNLOADS": self.path("sam/tmp"), "AZDRIVE_CACHE": self.path("sam/cache"),
            "AZDRIVE_DIALOGS": "inline", "AZDRIVE_SYNC_POLL": "3600", "AZDRIVE_SYNC_SETTLE_MS": "0", "TMPDIR": self.path("sam/tmp"), "AZ_KEYRING_FILE": self.path("sam/keyring.json"),
        }
        return self.app("AzDrive", name, self.start(form) + steps, env, ["--screen", "home", "--form", form])

    def ada(self, name, form, steps):
        env = {
            "HOME": self.path("ada"), "AZPROXY_HOME": self.path("ada/azproxy"), "AZLIN_CONFIG": self.path("ada/.azlin/config.json"), "TMPDIR": self.path("ada/tmp"),
            "AZ_KEYRING_FILE": self.path("ada/keyring.json"), "AZWORKSPACE_FORM": form,
        }
        # The requests are the third page under Pages in the side bar (nobody has a Link page here, so there is no page of share links), which a phone shows after a press on its toggle.
        there_ = click("#workspace-nav-pages" if form == "desktop" else ".__azul-native-sidebar-toggle", ms=700) + click("#workspace-nav-pages-2", ms=1500)
        first = [step for step in steps if step.get("selector") == LOGIN][:1]
        login = click(LOGIN, ms=4000) if first else []
        return self.app("AzWorkspace", name, self.start(form) + login + there_ + [step for step in steps if step not in first], env, ["--screen", "workspace"])


def send(form, note, what, first=False):
    """The steps of Sam: the folder, Send to admin, the form, Send. The `first` time he checks the box for the code of the admin."""
    if form == "phone":
        pick = ROW_PHONE + SHARE_PHONE + shot(f"{what}: Share has Send to admin") + click(text="Send to admin", ms=2500)
    else:
        pick = ROW + click(text="Share", ms=300) + shot(f"{what}: the ribbon group Pages has Send to admin") + click(text="Send to admin", ms=2500)
    return pick + there("#__azdrive_send_admin", "#__azdrive_send_go") + field("#__azdrive_send_name", "Sam Sender") + field("#__azdrive_send_note", note) + (click("#__azdrive_send_compared", ms=300) if first else []) + shot(f"{what}: Send to admin") + click("#__azdrive_send_go", ms=6000) + there("#__azdrive_sent_state_0", "#__azdrive_sent_code") + shot(f"{what}: Sent pages, it waits")


def sent(form, words, what):
    open_ = (click(text="Share", ms=300) + click(text="Sent websites", ms=3000)) if form == "desktop" else ROW_PHONE + SHARE_PHONE + shot("Share on a phone has Sent websites") + click(text="Sent websites", ms=3000)
    return open_ + there("#__azdrive_sent_state_0") + shot(what) + found(words)


def main():
    keep = "--keep" in sys.argv
    words = [w for w in sys.argv[1:] if not w.startswith("--")]
    if len(words) != 2:
        print(__doc__)
        return 64
    bed = Bed(*words)
    try:
        if not bed.start_server():
            return 1
        login = [{"op": "click", "selector": LOGIN}]
        take = field("#workspace-requests-folder-field", bed.path("team")) + field("#workspace-requests-name-field", "Ada Admin") + click("#workspace-requests-take", ms=3000)
        bed.ada("1-ada-takes-requests", "desktop", login + there("#workspace-requests-take") + take + there("#workspace-requests-me", "#workspace-requests-none") + shot("Ada takes requests on the shared drive"))

        bed.page(1, CLOSED)
        bed.sam("2-sam-sends", "desktop", send("desktop", "Winter sale", "Sam sends a page", first=True))
        bed.note("nothing is served before the approval", "Winter sale" not in bed.served(), bed.served()[:100])
        read = click("#workspace-requests-look", ms=2500) + there("#workspace-request-open-0") + shot("Ada sees the request of a new sender") + click("#workspace-request-open-0", ms=3000)
        read += there("#workspace-request-code", "#workspace-request-base", "#workspace-request-group-host", "#workspace-request-goes-to") + shot("What this page asks for: the first version of a new sender")
        approve = there("#workspace-request-approve")  # dim until the code is compared: the unit tests press it
        approve += press("#workspace-request-compared") + press("#workspace-request-later") + shot("The code is compared and later versions may follow") + press("#workspace-request-approve", ms=15000)
        approve += gone("#workspace-request-approve", "#workspace-request-open-0") + shot("The page is approved and on the servers")
        bed.ada("3-ada-approves", "phone", read + approve)
        bed.serves("Winter sale 1")
        bed.sam("4-sam-sees-approved", "desktop", ROW + sent("desktop", "shop.example.org, version 1", "Sam sees that the page is approved"))

        bed.page(2, CLOSED)
        bed.sam("5-sam-sends-again", "phone", send("phone", "More prices", "Sam sends the next version from a phone"))
        bed.ada("6-ada-the-rule", "phone", click("#workspace-requests-look", ms=15000) + gone("#workspace-request-open-0") + shot("The next version asked for nothing new and is live by the rule"))
        bed.serves("Winter sale 2")

        bed.page(3, WIDER)
        bed.sam("7-sam-asks-for-more", "phone", send("phone", "Live stock", "Sam sends a version that asks for one host more"))
        read = click("#workspace-requests-look", ms=6000) + there("#workspace-request-open-0") + shot("The third version waits: it asks for something new") + click("#workspace-request-open-0", ms=3000)
        read += there("#workspace-request-base", "#workspace-request-group-outgoing") + gone("#workspace-request-code") + found("Loads from and sends to api.example.net") + shot("What this page asks for: one host is new")
        refuse = press("#workspace-request-refuse-open") + field("#workspace-request-reason", "Ask me before you use a new service") + shot("A refusal has a reason") + press("#workspace-request-refuse", ms=5000) + gone("#workspace-request-refuse")
        bed.ada("8-ada-refuses", "phone", read + refuse + shot("The request is answered"))
        bed.serves("Winter sale 2")
        bed.sam("9-sam-reads-the-reason", "phone", sent("phone", "shop.example.org, version 3", "Sam reads why the page was refused"))

        # the proxy holds the line by itself: the file alone, without AzWorkspace, does not get on the site
        pages = sorted(glob.glob(bed.path("sam/home/*.sdt")))
        pushed = bed.azproxy("deploy", pages[0], "--network", "main") if pages else None
        bed.note("the proxy refuses the page that was not approved", bool(pushed) and pushed.returncode != 0 and "sdt-needs-approval" in pushed.stdout, pushed.stdout[-500:] if pushed else "no page")
        bed.serves("Winter sale 2")
    finally:
        bed.stop(keep)
    print(f"{len(glob.glob(bed.out + '/*/*.png'))} pictures in {bed.out}")
    print("FAILED: " + ", ".join(bed.failed) if bed.failed else "ALL OK")
    return 1 if bed.failed else 0


if __name__ == "__main__":
    sys.exit(main())
