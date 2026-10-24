"""What this machine can do for a scenario: its system, the file systems it can make and mount as
a device's root (hdiutil images on macOS, loop devices with sudo on Linux), and its tools."""

import os
import shutil
import subprocess
import sys

MAC_FS = {
    "apfs": "APFS",
    "apfs-cs": "Case-sensitive APFS",
    "hfs": "HFS+",
    "fat32": "MS-DOS FAT32",
    "exfat": "ExFAT",
}
# FAT32 needs about 33 MB before macOS's newfs_msdos takes it.
MIN_SIZE = {"fat32": "40m"}
LINUX_MKFS = {
    "ext4": ["mkfs.ext4", "-q", "-F"],
    # ext4 with case folding (Linux 5.2+): a folder marked +F ignores case like NTFS and APFS.
    "ext4cf": ["mkfs.ext4", "-q", "-F", "-O", "casefold", "-E", "encoding=utf8"],
    "xfs": ["mkfs.xfs", "-q", "-f"],
    "btrfs": ["mkfs.btrfs", "-q", "-f"],
    "fat32": ["mkfs.vfat", "-F", "32"],
    "exfat": ["mkfs.exfat"],
    "ntfs": ["mkfs.ntfs", "-Q", "-F"],
}


def system():
    if sys.platform == "darwin":
        return "macos"
    if sys.platform.startswith("win"):
        return "windows"
    return "linux"


def is_root():
    return hasattr(os, "geteuid") and os.geteuid() == 0


def can_sudo():
    if is_root():
        return True
    if not shutil.which("sudo"):
        return False
    return subprocess.run(["sudo", "-n", "true"], capture_output=True).returncode == 0


def _sudo(cmd):
    return cmd if is_root() else ["sudo", "-n"] + cmd


def fs_supported(kind):
    """Whether a volume of this kind can be made here, and why not."""
    if system() == "macos":
        if kind in MAC_FS:
            return True, ""
        return False, f"macOS makes no {kind} volume (a Linux guest does: run.sh --vm)"
    if system() == "linux":
        if kind not in LINUX_MKFS:
            return False, f"no mkfs for {kind}"
        if not shutil.which(LINUX_MKFS[kind][0]):
            return False, f"{LINUX_MKFS[kind][0]} is not installed"
        if not can_sudo():
            return False, "mounting a loop device needs sudo -n"
        return True, ""
    return False, "volumes are made on macOS and Linux only"


class Volume:
    """A small file system of its own, mounted at `mount`: a removable disk the test can unplug,
    a disk that fills up, a case-sensitive or FAT disk."""

    def __init__(self, spec, image, mount):
        kind, _, size = spec.partition(":")
        self.kind = kind
        self.size = size or MIN_SIZE.get(kind, "32m")
        self.image = image
        self.mount = mount
        self.attached = False
        self.loop = None

    def create(self):
        os.makedirs(self.mount, exist_ok=True)
        if system() == "macos":
            img = self.image + ".dmg"
            if not os.path.exists(img):
                subprocess.run(
                    ["hdiutil", "create", "-size", self.size, "-fs", MAC_FS[self.kind], "-volname", "SYNCCHAOS", "-o", self.image, "-quiet"],
                    check=True,
                )
            self.image = img
        else:
            subprocess.run(["truncate", "-s", self.size.upper(), self.image], check=True)
            subprocess.run(LINUX_MKFS[self.kind] + [self.image], check=True, capture_output=True)
        self.attach()

    def attach(self):
        if system() == "macos":
            subprocess.run(["hdiutil", "attach", self.image, "-nobrowse", "-mountpoint", self.mount, "-quiet"], check=True)
        else:
            opts = "loop"
            if self.kind in ("fat32", "exfat", "ntfs"):
                opts += f",uid={os.getuid()},gid={os.getgid()}"
            subprocess.run(_sudo(["mount", "-o", opts, self.image, self.mount]), check=True)
            if self.kind not in ("fat32", "exfat", "ntfs"):
                subprocess.run(_sudo(["chown", f"{os.getuid()}:{os.getgid()}", self.mount]), check=True)
            if self.kind == "ext4cf" and not os.path.isdir(os.path.join(self.mount, "root")):
                os.mkdir(os.path.join(self.mount, "root"))
                subprocess.run(["chattr", "+F", os.path.join(self.mount, "root")], check=True)
        self.attached = True

    def detach(self, force=True):
        if not self.attached:
            return
        if system() == "macos":
            cmd = ["hdiutil", "detach", self.mount, "-quiet"] + (["-force"] if force else [])
            subprocess.run(cmd, check=False)
        else:
            subprocess.run(_sudo(["umount", "-l", self.mount] if force else ["umount", self.mount]), check=False)
        self.attached = False

    def destroy(self):
        self.detach()
        for p in (self.image,):
            try:
                os.unlink(p)
            except FileNotFoundError:
                pass


def bind_mount(src, dst):
    subprocess.run(_sudo(["mount", "--bind", src, dst]), check=True)


def unmount(path):
    subprocess.run(_sudo(["umount", "-l", path]), check=False)


def mknod_char(path):
    """A device file (needs root): /dev/zero's numbers, so a client that opens it reads for ever."""
    subprocess.run(_sudo(["mknod", path, "c", "1", "5"]), check=True)
    subprocess.run(_sudo(["chown", f"{os.getuid()}:{os.getgid()}", path]), check=True)
