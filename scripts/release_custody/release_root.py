"""The root key of the updates of the Azlin apps: made once, given out in three parts, kept nowhere else.

Every app holds the hash of this key. The key signs two kinds of text (libs/app-release/src/keys.rs reads them):

- `azlin-release-key 1`: which release key counts, its number and until when. The release key signs the releases.
- `azlin-root-key 1`: the root key after this one. The old and the new one sign it.

So a release key that is lost or stolen is replaced without a new download of the apps, and the root key too.

The owner starts it with release_root.sh. The parts, the screen, the RAM disk and the signer are those of release_key_custody.py. The key is
in the memory of this process and, while azlin_sign makes or uses it, on a RAM disk. It never goes into the keychain, to a disk or onto the
screen but as a part. What is written into FOLDER is public.
"""

import argparse
import datetime
import hashlib
import os
import re
import resource
import signal
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)  # python3 -I leaves the folder of the script out
import release_key_custody as rk  # noqa: E402

rk.KEY_NAME = "root key"
rk.RESTORE_WITH = "release_root.sh name-key"

SUITE = 3
DAY = 86400
DAYS = 800  # until a statement about the release key ends. Once a year it is made again, when the parts are tried.
COMMANDS = ("new", "name-key", "next", "check")


# --- the texts: the same bytes as libs/app-release writes (test_release_root.py compares them) ------------------------


def key_statement(number, issued, days, root, key):
    return "azlin-release-key 1\nnumber %d\nissued %d\nuntil %d\nroot %d %s\nkey %d %s\n" % (number, issued, issued + days * DAY, SUITE, root, SUITE, key)


def root_statement(number, issued, before, root):
    return "azlin-root-key 1\nnumber %d\nissued %d\nbefore %d %s\nroot %d %s\n" % (number, issued, SUITE, before, SUITE, root)


def pin(number, root):
    """The line for UPDATE_ROOT_KEYS in libs/appkit-config/src/anchors.rs."""
    return "%d:%d:%s" % (number, SUITE, hashlib.sha384(bytes.fromhex(root)).hexdigest())


def key_id(public):
    """The id of a public key as azlin_verify prints it."""
    return hashlib.sha384(SUITE.to_bytes(2, "big") + bytes.fromhex(public)).hexdigest()[:32]


# --- the key ----------------------------------------------------------------------------------------------------------


def on_ram(options, work):
    """`work` with a folder on a RAM disk; a disk that stays is said at the end."""
    disk = rk.RamDisk()
    try:
        with disk as folder:
            return work(folder)
    finally:
        if disk.left:
            options.after.append("Eject the RAM disk %s in the Finder. The key is not on it any more." % disk.left)


def make_key(options):
    """A new key: the secret in memory and the public half as hex."""
    signer, _ = rk.find_signer(options.bin)

    def make(folder):
        secret_file, public_file = (os.path.join(folder, name) for name in ("root.key", "root.hex"))
        code, _ = rk.run([signer, "keygen", secret_file, public_file])
        if code:
            raise rk.Stop("azlin_sign made no key (status %d)" % code)
        with open(secret_file, "rb") as file:
            secret = bytearray(file.read(rk.SECRET_BYTES + 1))
        with open(secret_file, "r+b") as file:
            file.write(bytes(len(secret)))
        os.unlink(secret_file)
        if len(secret) != rk.SECRET_BYTES:
            raise rk.Stop("the new key has %d bytes" % len(secret))
        return secret, rk.public_key(public_file)

    return on_ram(options, make)


def signature_of(secret, public, text, options):
    """The signature of `text`, checked with azlin_verify."""
    signer, verifier = rk.find_signer(options.bin)

    def sign(folder):
        key, message, signature = (os.path.join(folder, name) for name in ("secret.key", "text", "text.sig"))
        with open(message, "w", encoding="ascii", newline="") as file:
            file.write(text)
        file = os.open(key, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
        try:
            os.unlink(key)  # before the key is in it: the file has no name while it holds the key
            os.write(file, secret)
            os.lseek(file, 0, os.SEEK_SET)
            code, _ = rk.run([signer, "sign", "/dev/fd/%d" % file, message, signature], keep=(file,))
        finally:
            os.lseek(file, 0, os.SEEK_SET)
            os.write(file, bytes(len(secret)))
            os.close(file)
        if code:
            raise rk.Stop("azlin_sign did not work (status %d). Nothing was signed" % code)
        code, said = rk.run([verifier, public, message, signature])
        if code or said.decode("ascii", "replace").strip() != "verified: suite 3, key " + key_id(public):
            raise rk.Stop("the signature does not verify with the root key %s" % key_id(public))
        with open(signature, "rb") as file:
            return file.read(rk.MOST_FILE_BYTES)

    return on_ram(options, sign)


# --- the files --------------------------------------------------------------------------------------------------------


class Folder:
    """The new folder with the public files, and what of a new key left the program. When the run does not end well, the folder goes again and the
    owner reads what to destroy: after the screen is closed, or the words would go with it."""

    def __init__(self, path):
        self.path, self.names, self.given = os.path.abspath(path), [], rk.Given()
        try:
            os.mkdir(self.path, 0o755)
        except OSError as error:
            raise rk.Stop("%s could not be made (%s). It has to be a new folder" % (self.path, error.strerror)) from None

    def write(self, name, content):
        data = content.encode("ascii") if isinstance(content, str) else content
        file = os.open(os.path.join(self.path, name), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
        self.names.append(name)
        with os.fdopen(file, "wb") as out:
            out.write(data)
            out.flush()
            os.fsync(out.fileno())

    def __enter__(self):
        return self

    def __exit__(self, kind, *_):
        if kind is None:
            return
        for name in self.names:
            os.unlink(os.path.join(self.path, name))
        os.rmdir(self.path)
        if self.given.out:
            rk.say("NOT FINISHED. Copies of part %s of today may exist (sheets, sticks, printed pages)." % ", ".join(map(str, sorted(self.given.out))))
            rk.say("Destroy them all. Then start again: the next run makes another key.")


def write_statement(folder, secret, public, number, options):
    """The statement about release key `number` and its signature."""
    key = rk.public_key(options.key)
    text = key_statement(number, int(time.time()), options.days, public, key)
    folder.write("release-key-%d.txt" % number, text)
    folder.write("release-key-%d.txt.sig" % number, signature_of(secret, public, text, options))


def named_before(options):
    """{number: public key} of the release keys that the statements beside the public key of the root name."""
    found = {}
    folder = os.path.dirname(os.path.abspath(options.public))
    for name in os.listdir(folder):
        match = re.match(r"^release-key-([0-9]+)\.txt$", name)
        if match:
            with open(os.path.join(folder, name), encoding="ascii") as file:
                lines = dict(line.split(" ", 1) for line in file.read().splitlines() if " " in line)
            found[int(match.group(1))] = lines.get("key", "").split(" ")[-1]
    return found


def check_number(options, number):
    """One number stands for one release key, for ever: the apps tell only by it which key is the newer one."""
    known, key = named_before(options), rk.public_key(options.key)
    if known.get(number, key) != key:
        raise rk.Stop("release key %d is another key. This one gets the number %d" % (number, max(known) + 1))
    if known and number < max(known):
        raise rk.Stop("release key %d is in use. A lower number is refused by every app that has seen it" % max(known))


def until(days):
    return (datetime.date.today() + datetime.timedelta(days=days)).isoformat()


# --- the commands -----------------------------------------------------------------------------------------------------


def give_out(screen, secret, public, given, options):
    """The three parts of the new root, each read back. What to say when it is done."""
    parts = rk.make_parts(secret, key_id(public))
    date = datetime.date.today().isoformat()
    for part in parts:
        rk.give_part(screen, part, date, given, options.printer)
        rk.wipe(part.share)
    rows = ["GOOD: all three parts of the ROOT key are right, each was read back. Set %s, key %s." % (parts[0].set_name(), key_id(public))]
    if given.loose:
        rows += ["DESTROY every other sheet, page and stick of today: copies of part %s were begun and not read back." % ", ".join(map(str, sorted(given.loose)))]
    return rows + ["Close the envelopes, marked ROOT, and take them to three places, none of them one where a part of the release key lies."]


def intro(screen, title, rows):
    rows = [title, ""] + rows + [
        "",
        "Before you start:",
        "  - you are alone, no call, no shared or recorded screen",
        "  - three envelopes, marked ROOT 1, 2 and 3 and with the date of today",
        "  - the phone stays away: no photo of a part",
        "",
        "Ctrl-C stops at any time.",
    ]
    if rk.file_vault_is_off():
        rows += ["", "FileVault is off on this Mac. Turn it on first: System Settings, Privacy & Security, FileVault."]
    screen.ask(screen.show(rows), "Enter to make the key: ")


def command_new(options):
    rk.find_signer(options.bin)
    rk.public_key(options.key)
    with Folder(options.folder) as folder:
        with rk.Screen() as screen:
            intro(screen, "ROOT KEY OF THE UPDATES IN THREE PARTS", ["Every app will hold the hash of this key. It names the release key, and signs nothing else.", "It is in no keychain: the three parts are all there is. Any two restore it."])
            screen.show(["Making the key and signing with it ..."])
            secret, public = make_key(options)
            folder.write("root-1.hex", public + "\n")
            folder.write("pin.txt", pin(1, public) + "\n")
            write_statement(folder, secret, public, 1, options)
            said = give_out(screen, secret, public, folder.given, options)
            rk.wipe(secret)
        options.after += said + [
            "The files in %s are public. The line for UPDATE_ROOT_KEYS (pin.txt):" % folder.path,
            "  " + pin(1, public),
            "Release key 1 counts until %s. Name it again before: release_root.sh name-key 1 FOLDER --root root-1.hex" % until(options.days),
        ]
    return 0


def command_name_key(options):
    check_number(options, options.number)
    with Folder(options.folder) as folder:
        with rk.Screen() as screen:
            _, _, secret = rk.ask_pair(screen, options)
            screen.show(["The parts give the root key. Signing the statement ..."])
            write_statement(folder, secret, rk.public_key(options.public), options.number, options)
            rk.wipe(secret)
        options.after += [
            "GOOD: release key %d (key id %s) counts until %s. Bring the parts back to their places." % (options.number, key_id(rk.public_key(options.key)), until(options.days)),
            "The files in %s are public." % folder.path,
        ]
    return 0


def command_next(options):
    before = rk.public_key(options.public)
    if options.key_number is None:
        options.key_number = max(named_before(options), default=1)
    check_number(options, options.key_number)
    with Folder(options.folder) as folder:
        with rk.Screen() as screen:
            _, _, old = rk.ask_pair(screen, options)
            intro(screen, "THE ROOT KEY AFTER THIS ONE", ["Two parts of the root key of today are read. The new root key is number %d." % options.number, "Both sign the step from one to the other. Every app takes it with its next update."])
            screen.show(["Making the key and signing with both ..."])
            secret, public = make_key(options)
            text = root_statement(options.number, int(time.time()), before, public)
            folder.write("root-%d.hex" % options.number, public + "\n")
            folder.write("pin.txt", pin(options.number, public) + "\n")
            folder.write("root-%d.txt" % options.number, text)
            folder.write("root-%d.txt.before.sig" % options.number, signature_of(old, before, text, options))
            folder.write("root-%d.txt.root.sig" % options.number, signature_of(secret, public, text, options))
            rk.wipe(old)
            write_statement(folder, secret, public, options.key_number, options)
            said = give_out(screen, secret, public, folder.given, options)
            rk.wipe(secret)
        options.after += said + [
            "The files in %s are public. The line to ADD to UPDATE_ROOT_KEYS (pin.txt):" % folder.path,
            "  " + pin(options.number, public),
            "Keep the parts of the old root until every app that is in use has the step: without it nobody can make it again.",
        ]
    return 0


def command_check(options):
    with rk.Screen() as screen:
        first, second, secret = rk.ask_pair(screen, options)
        rk.wipe(secret)
    options.after.append("GOOD: parts %d and %d of set %s give the root key %s. Bring them back to their places." % (first.number, second.number, first.set_name(), options.key_id))
    return 0


def read_arguments(arguments):
    parser = argparse.ArgumentParser(prog="release_root", description="The root key of the updates: made once, in three parts, any two restore it. Guide: ROOT_KEY.md")
    parser.add_argument("command", choices=COMMANDS)
    parser.add_argument("words", nargs="*", metavar="NUMBER FOLDER", help="new FOLDER, name-key NUMBER FOLDER, next NUMBER FOLDER")
    parser.add_argument("--root", dest="public", help="the public key of the root of today (root-1.hex)")
    parser.add_argument("--key", default=rk.PUBLIC_FILE, help="the public key of the release key")
    parser.add_argument("--key-number", type=int, help="next: the number of the release key; the highest one beside --root when it is not said")
    parser.add_argument("--days", type=int, default=DAYS, help="until the statement about the release key ends")
    parser.add_argument("--bin", help="folder with your own build of azlin_sign and azlin_verify")
    parser.add_argument("--printer", help="address of the printer: ipps://...")
    options = parser.parse_intermixed_args(arguments)
    wanted = {"new": 1, "name-key": 2, "next": 2, "check": 0}[options.command]
    if len(options.words) != wanted:
        parser.error("%s takes %s" % (options.command, ("no words", "FOLDER", "NUMBER FOLDER")[wanted]))
    if wanted == 2:
        least = 2 if options.command == "next" else 1
        if not re.match(r"^[1-9][0-9]{0,5}$", options.words[0]) or int(options.words[0]) < least:
            parser.error("the number is %d or higher" % least)
        options.number = int(options.words[0])
    if wanted:
        options.folder = options.words[-1]
    if options.command != "new" and not options.public:
        parser.error("name the public key of the root with --root")
    if options.command == "new" and options.public:
        parser.error("new makes the first root: it takes no --root")
    if not 30 <= options.days <= 1200:
        parser.error("--days is 30 to 1200")
    return options


def main(arguments):
    options = read_arguments(arguments)
    options.after = []  # what is said when the screen is closed, however the command ends
    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    for ending in rk.ENDINGS:
        signal.signal(ending, rk.leave)
    signal.signal(signal.SIGTSTP, signal.SIG_IGN)
    try:
        rk.check_place()
        if options.public:
            options.key_id = key_id(rk.public_key(options.public))
        return {"new": command_new, "name-key": command_name_key, "next": command_next, "check": command_check}[options.command](options)
    except KeyboardInterrupt:
        if any(text.startswith("GOOD") for text in options.after):
            return 0
        rk.say("Stopped.")
        return 130
    except rk.Stop as why:
        rk.say("STOP: %s" % (str(why)[0].upper() + str(why)[1:]))
        return 1
    except Exception as error:  # a traceback could show what the program held
        trace = error.__traceback__
        while trace.tb_next:
            trace = trace.tb_next
        rk.say("STOP: an error in the program (%s, line %d)" % (type(error).__name__, trace.tb_lineno))
        return 1
    finally:
        for text in options.after:
            rk.say(text)


if __name__ == "__main__":
    os._exit(main(sys.argv[1:]))
