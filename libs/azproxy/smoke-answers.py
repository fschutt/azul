#!/usr/bin/env python3
"""What the commands of the owner say, beside what the servers did: two servers of a network, and one of them is off, or takes nothing.

  smoke-answers.py AZPROXY SERVER OUT [--keep]

The bed is the one of smoke-deploy-keys.py: AZPROXY is the program of the owner's computer, SERVER the static one of a server; an sshd and two
proxies of this user on the loopback, taken away at the end. OUT gets the logs.

Every command is asked three times. While the server `two` is off, it ends with 75, names two, and claims nothing for everybody. While two is on
and can write nothing, it ends with 1 and names two. When two is well again, the same command ends with 0. Each time the servers themselves are
asked what they give: `one` has to have what the command says, and nobody may have less than it says.
"""
import importlib.util, os, subprocess, sys, time

sys.dont_write_bytecode = True  # the checkout is read only for a test

HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = importlib.util.spec_from_file_location("deploy_keys_bed", os.path.join(HERE, "smoke-deploy-keys.py"))
KEYS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(KEYS)
HOST, PORTS, words = KEYS.HOST, KEYS.PORTS, KEYS.words
NET = ("--network", "main")
SITE = ("--site", HOST, *NET)
# Exit status: every server did it; one did not; it is not known of one.
DONE, NOT_DONE, NOT_KNOWN = 0, 1, 75
CLAIMS = ("everybody", "every server has", "on every server")
# The sentence that denies it holds the same words.
DENIED = "not on every server"


class Bed(KEYS.Bed):
    def typed(self, text, *args):
        """A command that reads `text` on its standard input."""
        env = {"PATH": os.environ["PATH"], "HOME": self.path("owner"), "AZPROXY_HOME": self.path("owner/azproxy"), "LANG": "C.UTF-8"}
        done = subprocess.run([self.program, *args], env=env, input=text, capture_output=True, text=True, errors="replace", timeout=400)
        self.log.write(f"$ [owner] azproxy {' '.join(args)} < {len(text)} letters\nexit {done.returncode}\n{done.stdout}{done.stderr}\n")
        self.log.flush()
        return done

    def root(self, name):
        return os.path.expanduser(f"~/.local/share/azproxy-deploykeys-{name}")

    def locked(self, name, on):
        """The folders of the server `name` take no new file, or do again."""
        folders = [folder for folder, _, _ in os.walk(self.root(name))]
        for folder in folders:
            os.chmod(folder, 0o500 if on else 0o700)
        return self.note(f"{len(folders)} folders of {name} {'take nothing' if on else 'take files again'}", len(folders) > 3, self.root(name))

    def off(self, name, on):
        """The server is off: nobody answers at its ports and at its ssh port."""
        self.service("stop" if on else "start", name)
        self.out_of_reach(name, on)

    def ends(self, what, done, want, name="two"):
        """The exit status is the one of the worst answer; the server that did not do it is named; and nothing is claimed for everybody."""
        text, claimed = done.stdout + done.stderr, done.stdout.replace(DENIED, "")
        good = done.returncode == want and (want == DONE or (name in text and not any(claim in claimed for claim in CLAIMS)))
        return self.note(f"{what} ends with {want}{'' if want == DONE else f' and names {name}'}", good, words(done))


def commands(bed, round_, want):
    """The commands that only write a record, each with what it writes: `round_` makes each one new."""
    certificate = bed.path("cert")
    bed.ends("a setting", bed.owner("set", "poll-seconds=5", f"sites={round_ + 10}", *NET), want)
    bed.ends("a secret of the site", bed.typed(f"secret {round_}\n", "set", *SITE, "--secret", "API_KEY"), want)
    bed.ends("who may visit", bed.typed('{"mode":"anonymous"}', "access", "set", *SITE), want)
    bed.ends("a certificate", bed.owner("cert", HOST, "--cert", f"{certificate}.pem", "--key", f"{certificate}.key", *NET), want)
    bed.ends("the mode of the site", bed.owner("site", "mode", HOST, "staged", *NET), want)


def everything(bed):
    if not bed.start():
        return
    made = subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "30", "-subj", f"/CN={HOST}", "-addext", f"subjectAltName=DNS:{HOST}",
                           "-keyout", bed.path("cert.key"), "-out", bed.path("cert.pem")], capture_output=True, text=True)
    bed.note("a certificate for the site", made.returncode == 0, made.stderr)

    print("== both servers are well", flush=True)
    for version in ("one", "two"):
        bed.page(f"version {version}")
        bed.ends(f"the deploy of version {version}", bed.owner("deploy", bed.path("page"), *NET), DONE)
        bed.note(f"both servers give version {version} as soon as the command ends", all(f"version {version}" in bed.get(name) for name in PORTS))
    commands(bed, 0, DONE)
    key = bed.owner("deploy-key", "create", "first", "--may", "live", *SITE)
    bed.ends("a deploy key", key, DONE)

    print("== two is off", flush=True)
    bed.off("two", True)
    bed.page("version three")
    bed.ends("a deploy", bed.owner("deploy", bed.path("page"), *NET), NOT_KNOWN)
    bed.note("one gives version three", "version three" in bed.get("one"))
    bed.ends("a rollback", bed.owner("rollback", *SITE), NOT_KNOWN)
    bed.note("one gives version two again", "version two" in bed.get("one"))
    commands(bed, 1, NOT_KNOWN)
    bed.ends("the stop of a deploy key", bed.owner("deploy-key", "revoke", "first", *SITE), NOT_KNOWN)
    bed.ends("the list of the deploy keys", bed.owner("deploy-key", "list", *SITE), NOT_KNOWN)
    bed.ends("what was changed", bed.owner("changes", *NET), NOT_KNOWN)

    print("== two is there again", flush=True)
    bed.off("two", False)
    bed.wait("two answers", lambda: "version" in bed.get("two"))
    bed.page("version four")
    bed.ends("a deploy", bed.owner("deploy", bed.path("page"), *NET), DONE)
    bed.note("both servers give version four as soon as the command ends", all("version four" in bed.get(name) for name in PORTS))
    commands(bed, 2, DONE)
    bed.ends("the stop of the same deploy key", bed.owner("deploy-key", "revoke", "first", *SITE), DONE)

    print("== two can write nothing", flush=True)
    bed.locked("two", True)
    try:
        bed.page("version five")
        bed.ends("a deploy", bed.owner("deploy", bed.path("page"), *NET), NOT_DONE)
        bed.note("two still gives version four", "version four" in bed.get("two"), bed.get("two")[:300])
        bed.ends("a secret of the site", bed.typed("secret of round 3\n", "set", *SITE, "--secret", "API_KEY"), NOT_DONE)
        bed.ends("a certificate", bed.owner("cert", HOST, "--cert", bed.path("cert.pem"), "--key", bed.path("cert.key"), *NET), NOT_DONE)
        bed.ends("the mode of the site", bed.owner("site", "mode", HOST, "staged", *NET), NOT_DONE)
    finally:
        bed.locked("two", False)

    print("== two can write again", flush=True)
    # It fetches version five from one by itself. A later version would be faster than that, and then two has no version five to go back to.
    bed.wait("two gives version five", lambda: "version five" in bed.get("two"))
    bed.page("version six")
    bed.ends("a deploy", bed.owner("deploy", bed.path("page"), *NET), DONE)
    bed.note("both servers give version six as soon as the command ends", all("version six" in bed.get(name) for name in PORTS))
    bed.ends("a rollback", bed.owner("rollback", *SITE), DONE)
    bed.note("both servers give version five as soon as the command ends", all("version five" in bed.get(name) for name in PORTS))
    time.sleep(12)
    bed.note("and after two looks of the servers at each other", all("version five" in bed.get(name) for name in PORTS))


def main():
    keep = "--keep" in sys.argv
    args = [arg for arg in sys.argv[1:] if arg != "--keep"]
    if len(args) != 3:
        sys.exit(__doc__)
    bed = Bed(*args)
    try:
        everything(bed)
    except Exception as error:  # the servers are taken away whatever happened
        bed.note("the run came to its end", False, repr(error))
    finally:
        bed.stop(keep)
    print(f"{'FAILED: ' + '; '.join(bed.failed) if bed.failed else 'all ok'}")
    sys.exit(1 if bed.failed else 0)


if __name__ == "__main__":
    main()
