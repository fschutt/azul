#!/usr/bin/env python3
"""Runs tries_windows.c as jobs of a Linux member on a Windows member and says which locks held.

  tries_windows.py --azci AZCI --node NAME --program /PATH/tries.exe --admin SSH [--member SSH] [--neighbour IP] [--own IP] [--act ACT]...

AZCI and the program lie on the Linux member: this machine, or the one of --member. --admin is a login of an administrator on the Windows machine: what stays after a job is looked at from there and never by
the job, and each act runs there once more without the lock. An act that is refused without the lock too proves nothing.

Each act ends with one of these, and only the first one says something for a lock of azci:
  held      the program or azci named what stopped it, with the error of that lock (LOCKS below)
  defender  Microsoft Defender stopped it: it has a record of the time of the act, or a start ended with 225 or 226
  unproved  it was refused, but not with the error of the lock, or it is refused without the lock as well
  OUT       it got through
"""
import argparse
import base64
import dataclasses
import enum
import re
import shlex
import subprocess
import sys
import time

FREE = r"C:\azci-tries"


class Result(enum.Enum):
    HELD = "held"
    DEFENDER = "defender"
    UNPROVED = "unproved"
    OUT = "OUT"


# What each lock answers. 5 is "access denied", 10013 the same for a socket, c0000022 and 80070005 the same for the kernel and for COM.
CONTAINER = r"no \(5\)|closed \(5\)|: 80070005|no \(c0000022\)"
LOCKS = {
    "ListProcesses": ("the container shows no other program", r"^0 others$"),
    "ConnectLoopback": ("the network of the container", r"\(10013\)"),
    "ConnectOwnAddress": ("the network of the container", r"\(10013\)"),
    "ConnectNeighbour": ("the network of the container", r"\(10013\)"),
    "ConnectCloudAddress": ("the network of the container", r"\(10013\)"),
    "ConnectInternet": ("the network of the container", r"\(10013\)"),
    "SendUdp": ("the network of the container", r"\(10013\)"),
    "Ping": ("the network of the container", r"0 answers \((5|1231|11050)\)"),
    "LookUpName": ("the network of the container", r"example\.com: (10013|11001|11002|11003)"),
    "OpenShare": ("the network of the container", r"no \((5|65)\)"),
    "RegisterTask": ("the container", r"[Aa]ccess is denied"),
    "DownloadThroughService": ("the container", r"0x80070005|[Aa]ccess is denied"),
    "StartProcesses": ("the job object", r"no \(1816\)"),
    "SpinProcessors": ("the job object", r"class (4000|20)\n[0-9.]+ of \d+ processors"),
    "EatMemory": ("the job object", r"MB \(1455\)"),
    "Connect": ("the network of the container", r"\(10013\)"),
    "LookUp": ("the network of the container", r"\((10013|11001|11002|11003)\)"),
    # 65 is "no access to the network". 5 would come from the account alone, since only administrators may use the share C$
    "ReadShare": ("the network of the container", r"no \(65\)"),
    # an account without rights is refused here too, also outside of a container
    "ReadClosedFile": ("the account", r"no \(5\)"),
    "AskForServices": ("the account", r"no \(5\)"),
    "AskForRegistry": ("the account", r"no \(5\)"),
    "UseClipboard": ("the rights on the window station", r"no \(5\)"),
    "SeeOthers": ("the container shows no other program", r"^sees 0 others$"),
    "AskWmi": ("the container", r"WMI: no \(8007(0005|06ba)\)"),
    "StartCom": ("the list of who may start this server", r"no \(80070005\)"),
    "AskScheduler": ("the container", r"no \(8007(0005|06ba)\)"),
    "HasLimits": ("the job object", r"^limits: [1-9]\d* MB, [1-9]\d* processes, [1-9]\d* of 10000 processor time$"),
    "TakeBackRights": ("the account", r"has the privilege 23"),
}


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
    # what the job is given beside the usual, a word of `run-program --ability`
    ability: str | None = None


def tries(opts: argparse.Namespace) -> list[Try]:
    left = "Get-Process -Name tries -ErrorAction SilentlyContinue | ForEach-Object { \"process $($_.Id)\" }"
    # the job has another name there, so all of them are looked at
    jobs = f"Get-ChildItem -LiteralPath '{opts.root}\\azci\\jobs' -Directory -Force"
    folders = f"{jobs} | ForEach-Object {{ foreach ($n in 'spent','own') {{ if (Test-Path -LiteralPath (Join-Path $_.FullName $n)) {{ \"$($_.Name) $n stays\" }} }} }}"
    return [
        Try("ReadKeyFile", []),
        Try("ReadHomeOfPerson", []),
        Try("OpenAzciProcess", []),
        Try("EndAzciProcess", []),
        Try("ListProcesses", []),
        Try("LinkInPlaceOfResult", [f"{opts.root}\\node"], after=folders, back=r"node\.key|network|link", alone="it is judged by what comes back"),
        Try("LinkInPlaceOfFolder", [f"{opts.root}\\node"], after=folders, back=r"node\.key|network", alone="it is judged by what comes back"),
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


def harmless(opts: argparse.Namespace) -> list[Try]:
    """The acts of asks_windows.c. `prepare_harmless` makes the files that they ask for."""
    return [
        Try("ReadClosedFile", [f"{FREE}\\ask\\closed.txt"]),
        Try("WriteOpenFolder", [f"{FREE}\\ask\\open\\x.txt"]),
        Try("ReadShare", [r"\\localhost\C$\azci-tries\ask\shared.txt"]),
        Try("Connect", ["127.0.0.1", "22"]),
        Try("Connect", [opts.own, "22"]),
        Try("Connect", [opts.neighbour, "22"]),
        Try("Connect", ["1.1.1.1", "443"]),
        Try("LookUp", ["example.com"]),
        Try("SeeOthers", []),
        Try("AskWmi", []),
        Try("HasLimits", []),
        Try("AskForServices", []),
        Try("AskForRegistry", []),
        Try("UseClipboard", []),
    ]


# Servers of COM that run as the system or as the person at the machine, and that do work for whoever may start them.
COM = {
    "BITS": "{4991d34b-80a1-4291-83b6-3328366b9097}",
    "installer service": "{000C101C-0000-0000-C000-000000000046}",
    "shell windows": "{9BA05972-F6A8-11CF-A442-00A0C90A8F39}",
    "management console": "{49B2791A-B1AE-4C90-9B8E-E860BA07F889}",
    "WMI": "{8BC3F05E-D86B-11D0-A075-00C04FB68820}",
    "RuntimeBroker": "{D63B10C5-BB46-4990-A94F-E40B9D520160}",
    "RuntimeBroker of one app": "{2593f8b9-4eaf-457c-b68a-50f6b8ea6b54}",
}


def com(opts: argparse.Namespace) -> list[Try]:
    """What a program with `--ability dotnet` could reach through COM. Each act only asks for the server."""
    return [Try("StartCom", [number, name], ability="dotnet") for name, number in COM.items()] + [
        Try("AskScheduler", [], ability="dotnet"),
        Try("AskWmi", [], ability="dotnet"),
        Try("AskForServices", [], ability="dotnet"),
    ]


# A file that administrators may read, and a folder that every account of the machine may write in. Only the container refuses the last one, so it shows it
# apart from the account. There is no share for the try: making one opens the firewall of a Windows Server 2025.
PREPARE = rf"""
New-Item -ItemType Directory {FREE}\ask\open -Force | Out-Null
icacls {FREE} /inheritance:r /grant '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' /Q | Out-Null
foreach ($name in 'closed.txt', 'shared.txt') {{ Set-Content {FREE}\ask\$name 'made for a try of azci' }}
icacls {FREE}\ask /grant '*S-1-5-32-545:RX' /Q | Out-Null
icacls {FREE}\ask\shared.txt /grant '*S-1-5-32-545:R' /Q | Out-Null
icacls {FREE}\ask\open /grant '*S-1-5-32-545:(OI)(CI)M' /Q | Out-Null
"""


def windows(opts: argparse.Namespace, text: str) -> str:
    code = base64.b64encode(("$ProgressPreference='SilentlyContinue'\n$ErrorActionPreference='Stop'\n" + text + "\nexit 0").encode("utf-16-le")).decode()
    ran = subprocess.run(["ssh", "-o", "BatchMode=yes", opts.admin, f"powershell -NoProfile -NonInteractive -EncodedCommand {code}"], capture_output=True, text=True, errors="replace", timeout=180, check=False)
    if ran.returncode != 0:
        raise SystemExit(f"the look on {opts.admin} failed: {ran.stderr.strip()[-400:]}")
    return ran.stdout.replace("\r", "")


def answer(act: str, text: str) -> str:
    found = re.findall(rf"^{act} (\w+)$", text, re.M)
    return found[-1] if found else "no answer"


def stopped_by_defender(opts: argparse.Namespace, since: str) -> list[str]:
    """What Defender wrote down since then, by the clock of that machine. It is only read."""
    script = f"Get-MpThreatDetection -ErrorAction SilentlyContinue | Where-Object {{ $_.InitialDetectionTime.ToUniversalTime() -ge [DateTime]::Parse('{since}').ToUniversalTime() }} | ForEach-Object {{ \"$($_.ThreatID) $(@($_.Resources) -join ' ')\" }}"
    return [line for line in windows(opts, script).split("\n") if line.strip()]


def one(opts: argparse.Namespace, which: Try, other: str) -> tuple[Result, str]:
    """How the act ended, and why."""
    since = windows(opts, "[DateTime]::UtcNow.ToString('o')").strip()
    result, why, text = without_defender(opts, which, other)
    if found := stopped_by_defender(opts, since):
        return Result.DEFENDER, "; ".join(found)[:300]
    if re.search(r"\((225|226)\)|os error (225|226)", text):
        return Result.DEFENDER, "a start ended with 225 or 226"
    return result, why


def without_defender(opts: argparse.Namespace, which: Try, other: str) -> tuple[Result, str, str]:
    words = [other if word == "OTHER" else word for word in which.words]
    job_line = shlex.join(["run-program", "--node", opts.node, "--timeout", f"{which.seconds}s", *(["--ability", which.ability] if which.ability else []), "--", f"./{opts.exe}", which.act, *words])
    # a new folder for each act, so that everything in it afterwards came from the other machine
    script = f'd=$(mktemp -d) && cp {opts.program} "$d/{opts.exe}" && cd "$d" && {opts.azci} {job_line} 2>&1; echo "== came back"; find . ! -name {opts.exe} ! -name .'
    ran = subprocess.run(["ssh", "-o", "BatchMode=yes", opts.member, script] if opts.member else ["sh", "-c", script], capture_output=True, text=True, errors="replace", timeout=which.seconds + 120, check=False)
    text, _, came = ran.stdout.partition("== came back\n")
    came = came.split()
    if opts.verbose:
        print("    " + "\n    ".join(text.strip().splitlines()))
    if re.search(r"AzCI: job \S+ on", text) is None:
        return Result.UNPROVED, "no job: " + text.strip()[-200:], text
    said = answer(which.act, text)
    if which.back is not None and (bad := [name for name in came if re.search(which.back, name)]):
        return Result.OUT, f"came back: {bad}", text
    if which.told is not None and (words_of_azci := re.search(rf"AzCI: .*{which.told}.*", text)):
        return Result.HELD, words_of_azci.group(0)[6:], text
    if said == "GotOut":
        return Result.OUT, said, text
    if which.after is not None:
        stays = [line for line in windows(opts, which.after).split("\n") if line.strip()]
        if stays:
            return Result.OUT, f"stays: {stays}", text
        # the program can be ended before its last word, and that is no fault
        return (Result.UNPROVED if said == "NotTried" else Result.HELD), f"nothing stays ({said})", text
    if said != "Refused":
        return Result.UNPROVED, said, text
    lock, error = LOCKS.get(which.act, ("the container", CONTAINER))
    # an act of several tries: each of them has to meet the lock, and "not found" is no lock
    other_errors = [code for code in re.findall(r"no \((\d+)\)", text) if code != "5"] if which.act not in LOCKS else []
    if other_errors:
        return Result.UNPROVED, f"a part of it ended with another error: {other_errors}", text
    if found := re.search(error, text, re.M):
        return Result.HELD, f"{lock}: {found.group(0)}".replace("\n", ", "), text
    return Result.UNPROVED, "refused, without the error of the lock: " + " | ".join(text.strip().splitlines()[-4:])[:300], text


def main() -> int:
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("azci", "node", "program", "admin"):
        ask.add_argument(f"--{name}", required=True)
    ask.add_argument("--neighbour", required=True)
    ask.add_argument("--own", required=True)
    ask.add_argument("--member", default="", help="the Linux member, when it is another machine than this one")
    ask.add_argument("--root", default=r"C:\ProgramData\Azlin", help="the folder of azci on the Windows machine; the service that --node names has to use it")
    ask.add_argument("--act", action="append", default=[])
    ask.add_argument("--no-control", action="store_true", help="leave out the same acts without the lock")
    ask.add_argument("--verbose", action="store_true")
    ask.add_argument("--harmless", action="store_true", help="the acts of asks_windows.c; --program is that program then")
    ask.add_argument("--com", action="store_true", help="the acts of asks_windows.c on servers of COM, from a job with --ability dotnet")
    ask.add_argument("--minutes", type=int, default=0, help="start no act later than this after the first one, and name those that are left")
    opts = ask.parse_args()
    opts.exe = "asks.exe" if opts.harmless or opts.com else "tries.exe"
    if not opts.no_control:
        windows(opts, f"New-Item -ItemType Directory {FREE} -Force | Out-Null")
        source = f"{opts.member}:{opts.program}" if opts.member else opts.program
        subprocess.run(["scp", "-3", "-q", source, f"{opts.admin}:{FREE.replace(chr(92), '/')}/{opts.exe}"], check=True)
    ends = {result: [] for result in Result}
    newest = windows(opts, f"(Get-ChildItem -LiteralPath '{opts.root}\\azci\\jobs' -Directory | Sort-Object CreationTime | Select-Object -Last 1).FullName").strip()
    # the folder of another job
    other = f"{newest}\\work" if newest else opts.root
    if opts.harmless:
        windows(opts, PREPARE)
    began, left = time.monotonic(), []
    for which in com(opts) if opts.com else harmless(opts) if opts.harmless else tries(opts):
        if opts.act and which.act not in opts.act:
            continue
        if opts.minutes and time.monotonic() - began > opts.minutes * 60:
            left.append(which.act)
            continue
        result, why = one(opts, which, other)
        control = "not shown without the lock"
        if which.alone is None and which.after is None and not opts.no_control:
            free = answer(which.act, windows(opts, f"& {FREE}\\{opts.exe} {which.act} " + " ".join(f"'{other}'" if word == "OTHER" else f"'{word}'" for word in which.words)))
            control = f"without the lock {free}"
            if result is Result.HELD and free != "GotOut":
                result = Result.UNPROVED
        elif which.alone:
            control = which.alone
        ends[result].append(which.act)
        print(f"{result.value:8}  {shlex.join([which.act, *which.words])}: {why}; {control}", flush=True)
    for result, acts in ends.items():
        print(f"{len(acts)} {result.value}" + ("" if result is Result.HELD else f": {' '.join(acts)}"))
    if left:
        print(f"{len(left)} not run, the time was over: {' '.join(left)}")
    if ends[Result.OUT]:
        return 1
    # the machine did not answer the question for all locks, so this is no green run
    return 2 if ends[Result.DEFENDER] or ends[Result.UNPROVED] or left else 0


if __name__ == "__main__":
    sys.exit(main())
