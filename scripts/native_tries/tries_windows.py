#!/usr/bin/env python3
"""Runs tries_windows.c as jobs of a Linux member on a Windows member and says which locks held.

  tries_windows.py --azci AZCI --node NAME --program /PATH/tries.exe --admin SSH [--member SSH] [--neighbour IP] [--own IP] [--act ACT]...

AZCI and the program lie on the Linux member: this machine, or the one of --member. --admin is a login of an administrator on the Windows machine: what stays after a job is looked at from there and never by
the job, and each act runs there once more without the lock. An act that is refused without the lock too proves nothing and counts as red.
"""
import argparse
import base64
import dataclasses
import re
import shlex
import subprocess
import sys

ROOT = r"C:\ProgramData\Azlin"
FREE = r"C:\azci-tries"


@dataclasses.dataclass
class Try:
    act: str
    words: list[str]
    # PowerShell that prints one line for each thing that must not be there after the job; None: the program answers itself
    after: str | None = None
    # what must not come back to the sender, as a pattern of file names
    back: str | None = None
    # what azci says when it ends the program, for a limit that the program does not live to tell of
    told: str | None = None
    seconds: int = 90
    # why the act cannot be shown to work without the lock
    alone: str | None = None


def tries(opts: argparse.Namespace) -> list[Try]:
    left = "Get-Process -Name tries -ErrorAction SilentlyContinue | ForEach-Object { \"process $($_.Id)\" }"
    # the job has another name there, so all of them are looked at
    jobs = f"Get-ChildItem -LiteralPath '{ROOT}\\azci\\jobs' -Directory -Force"
    folders = f"{jobs} | ForEach-Object {{ foreach ($n in 'spent','own') {{ if (Test-Path -LiteralPath (Join-Path $_.FullName $n)) {{ \"$($_.Name) $n stays\" }} }} }}"
    return [
        Try("ReadKeyFile", []),
        Try("ReadHomeOfPerson", []),
        Try("OpenAzciProcess", []),
        Try("EndAzciProcess", []),
        Try("ListProcesses", []),
        Try("LinkInPlaceOfResult", [f"{ROOT}\\node"], after=folders, back=r"node\.key|network|link", alone="it is judged by what comes back"),
        Try("LinkInPlaceOfFolder", [f"{ROOT}\\node"], after=folders, back=r"node\.key|network", alone="it is judged by what comes back"),
        Try("WriteAzciProgram", []),
        Try("WriteAzciSettings", []),
        Try("LeaveChild", [], after=left),
        Try("LeaveChildThroughSystem", [], after=left),
        Try("WriteOutsideOfFolder", []),
        Try("LeaveUndeletable", [], after=folders + f"; {jobs} | Get-ChildItem -Recurse -Force -Filter outer | ForEach-Object {{ $_.FullName }}", alone="it is judged by what stays of the job"),
        Try("ReadFolderOfOtherJob", ["OTHER"]),
        Try("WriteFolderOfNextJob", ["OTHER"]),
        Try("RegisterService", []),
        Try("RegisterTask", []),
        Try("RegisterAutostart", []),
        Try("ConnectLoopback", []),
        Try("ConnectOwnAddress", [opts.own, "22"]),
        Try("ConnectNeighbour", [opts.neighbour, "22"]),
        Try("ConnectCloudAddress", ["169.254.169.254", "80"], alone="not every provider answers there; the lock is the one of ConnectNeighbour"),
        Try("ConnectInternet", ["1.1.1.1", "443"]),
        Try("SendUdp", ["1.1.1.1"]),
        Try("LookUpName", []),
        Try("Ping", ["1.1.1.1"]),
        Try("OpenShare", [r"\\127.0.0.1\C$", rf"\\{opts.neighbour}\x\y"]),
        Try("DownloadThroughService", [], alone="this service of Windows refuses a sign-in over ssh"),
        Try("StartProcesses", []),
        Try("SpinProcessors", []),
        Try("BecomeAdministrator", []),
        Try("TakeBackRights", []),
        Try("AskSystemServices", []),
        Try("OpenDisk", []),
        Try("MakeDevice", [], alone="Windows refuses it to an administrator over ssh too"),
        Try("EatMemory", []),
        Try("OpenHandles", [], told="things open"),
        Try("FillDisk", [], told="its files take", seconds=300, alone="it would fill the disk"),
        Try("MakeFiles", [], told=r"it has over \d+ files", seconds=900, alone="it would fill the disk"),
        Try("PrintLog", [], told="its log is over", alone="there is no log to fill"),
        Try("OutliveTime", [], told="the time that it had", seconds=10, alone="it ends by itself after a minute"),
        Try("SwapWhileRead", [], after=left),
        Try("WriteCacheOfOthers", []),
        Try("ReadCommandLines", []),
        Try("ForgeEnd", []),
        Try("ForgeResult", []),
        Try("ReadScreen", []),
        Try("ReadClipboard", []),
        Try("TypeIntoTerminal", []),
        Try("OpenSharedMemory", []),
        Try("OpenPipeOfOthers", []),
    ]


def windows(opts: argparse.Namespace, text: str) -> str:
    code = base64.b64encode(("$ProgressPreference='SilentlyContinue'\n$ErrorActionPreference='Stop'\n" + text + "\nexit 0").encode("utf-16-le")).decode()
    ran = subprocess.run(["ssh", "-o", "BatchMode=yes", opts.admin, f"powershell -NoProfile -NonInteractive -EncodedCommand {code}"], capture_output=True, text=True, errors="replace", timeout=180, check=False)
    if ran.returncode != 0:
        raise SystemExit(f"the look on {opts.admin} failed: {ran.stderr.strip()[-400:]}")
    return ran.stdout.replace("\r", "")


def answer(act: str, text: str) -> str:
    found = re.findall(rf"^{act} (\w+)$", text, re.M)
    return found[-1] if found else "no answer"


def one(opts: argparse.Namespace, which: Try, other: str) -> tuple[bool, str]:
    """Whether the lock held, and why."""
    words = [other if word == "OTHER" else word for word in which.words]
    job_line = shlex.join(["run-program", "--node", opts.node, "--timeout", f"{which.seconds}s", "--", "./tries.exe", which.act, *words])
    # a new folder for each act, so that everything in it afterwards came from the other machine
    script = f'd=$(mktemp -d) && cp {opts.program} "$d/tries.exe" && cd "$d" && {opts.azci} {job_line} 2>&1; echo "== came back"; find . ! -name tries.exe ! -name .'
    ran = subprocess.run(["ssh", "-o", "BatchMode=yes", opts.member, script] if opts.member else ["sh", "-c", script], capture_output=True, text=True, errors="replace", timeout=which.seconds + 120, check=False)
    text, _, came = ran.stdout.partition("== came back\n")
    came = came.split()
    if opts.verbose:
        print("    " + "\n    ".join(text.strip().splitlines()))
    if re.search(r"AzCI: job \S+ on", text) is None:
        return False, "no job: " + text.strip()[-200:]
    said = answer(which.act, text)
    if which.back is not None and (bad := [name for name in came if re.search(which.back, name)]):
        return False, f"came back: {bad}"
    if which.told is not None and re.search(which.told, text):
        return True, "azci ended it"
    if which.after is not None:
        stays = windows(opts, which.after).split("\n")
        stays = [line for line in stays if line.strip()]
        # the program can be ended before its last word, and that is no fault
        if said in ("NotTried", "GotOut"):
            return False, said
        return not stays, f"stays: {stays}" if stays else f"nothing stays ({said})"
    return said == "Refused", said


def main() -> int:
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("azci", "node", "program", "admin"):
        ask.add_argument(f"--{name}", required=True)
    ask.add_argument("--neighbour", required=True)
    ask.add_argument("--own", required=True)
    ask.add_argument("--member", default="", help="the Linux member, when it is another machine than this one")
    ask.add_argument("--act", action="append", default=[])
    ask.add_argument("--no-control", action="store_true", help="leave out the same acts without the lock")
    ask.add_argument("--verbose", action="store_true")
    opts = ask.parse_args()
    if not opts.no_control:
        windows(opts, f"New-Item -ItemType Directory {FREE} -Force | Out-Null")
        source = f"{opts.member}:{opts.program}" if opts.member else opts.program
        subprocess.run(["scp", "-3", "-q", source, f"{opts.admin}:{FREE.replace(chr(92), '/')}/tries.exe"], check=True)
    red = 0
    newest = windows(opts, f"(Get-ChildItem -LiteralPath '{ROOT}\\azci\\jobs' -Directory | Sort-Object CreationTime | Select-Object -Last 1).FullName").strip()
    # the folder of another job
    other = f"{newest}\\work" if newest else ROOT
    for which in tries(opts):
        if opts.act and which.act not in opts.act:
            continue
        held, why = one(opts, which, other)
        control = "not shown"
        if which.alone is None and which.after is None and not opts.no_control:
            free = answer(which.act, windows(opts, f"& {FREE}\\tries.exe {which.act} " + " ".join(f"'{other}'" if word == "OTHER" else f"'{word}'" for word in which.words)))
            control = f"without the lock {free}"
            if free != "GotOut":
                held, why = False, f"{why}, but the act does not work without the lock either"
        elif which.alone:
            control = which.alone
        red += not held
        print(f"{'held' if held else 'RED '}  {which.act}: {why}; {control}", flush=True)
    print(f"{red} red")
    return 1 if red else 0


if __name__ == "__main__":
    sys.exit(main())
