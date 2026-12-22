"""File operations under a sync root that never follow a link out of it.

POSIX (`FdOps`): every path is walked one segment at a time from an open descriptor of the root,
each step opened with O_NOFOLLOW, and every create, rename and delete names its file relative to
the descriptor of its folder (openat, renameat, unlinkat). A folder swapped for a link between the
scan and the write makes the open fail; it never redirects the write.

Windows has no descriptor-relative calls in Python, so `PathOps` checks every segment with lstat
(links and junctions are reparse points) right before each step. That leaves a window between the
check and the step; the real engine closes it with handle-relative NtCreateFile calls.

`PathOps(checked=False)` is the unsafe mutant: plain paths that follow every link. It may only
touch files under the harness's jail (REFSYNC_JAIL); anything else is refused and recorded, so a
mutant run can never reach a real file of the machine.
"""

import errno
import json
import os
import stat
import sys

O_NOFOLLOW = getattr(os, "O_NOFOLLOW", 0)
O_DIRECTORY = getattr(os, "O_DIRECTORY", 0)
O_NONBLOCK = getattr(os, "O_NONBLOCK", 0)
O_CLOEXEC = getattr(os, "O_CLOEXEC", 0)
O_BINARY = getattr(os, "O_BINARY", 0)
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)


class ThroughLink(Exception):
    """A segment of the path is a link (or not a folder): the write would leave the root."""


class CrossesMount(Exception):
    """A segment of the path is another file system mounted inside the root."""


class JailBreak(Exception):
    """The unsafe mutant tried to touch a file outside the harness's sandbox."""


def _linux_mount_points():
    # Bind mounts of the same file system share st_dev, so only the mount table tells them apart.
    points = set()
    try:
        with open("/proc/self/mountinfo") as f:
            for line in f:
                fields = line.split()
                if len(fields) > 4:
                    points.add(fields[4].replace("\\040", " "))
    except OSError:
        pass
    return points


class FdOps:
    def __init__(self, root, cross_mounts=False):
        # cross_mounts: only the unsafe mutant walks into other file systems.
        self.cross_mounts = cross_mounts
        self.root = os.path.abspath(root)
        self.root_fd = os.open(self.root, os.O_RDONLY | O_DIRECTORY | O_CLOEXEC)
        self.root_dev = os.fstat(self.root_fd).st_dev
        self.mounts = _linux_mount_points() if sys.platform.startswith("linux") else set()

    def close(self):
        os.close(self.root_fd)

    def is_mount(self, rel_dir, st):
        if st.st_dev != self.root_dev:
            return True
        return bool(self.mounts) and os.path.join(self.root, rel_dir) in self.mounts

    def open_dir(self, rel, create=False):
        """A descriptor of the folder `rel` ("" is the root, "a/b" a folder in it)."""
        fd = os.dup(self.root_fd)
        walked = ""
        for seg in [s for s in rel.split("/") if s]:
            walked = f"{walked}{seg}"
            try:
                nfd = os.open(seg, os.O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC, dir_fd=fd)
            except FileNotFoundError:
                if not create:
                    os.close(fd)
                    raise
                try:
                    os.mkdir(seg, 0o755, dir_fd=fd)
                except FileExistsError:
                    pass
                try:
                    nfd = os.open(seg, os.O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC, dir_fd=fd)
                except OSError as e:
                    os.close(fd)
                    raise ThroughLink(walked) from e
            except OSError as e:
                os.close(fd)
                if e.errno in (errno.ELOOP, errno.ENOTDIR, errno.EMLINK):
                    raise ThroughLink(walked) from e
                raise
            os.close(fd)
            fd = nfd
            if not self.cross_mounts and self.is_mount(walked, os.fstat(fd)):
                os.close(fd)
                raise CrossesMount(walked)
            walked += "/"
        return fd

    def close_dir(self, d):
        os.close(d)

    def scandir(self, d):
        with os.scandir(d) as it:
            return list(it)

    def lstat(self, d, name):
        return os.stat(name, dir_fd=d, follow_symlinks=False)

    def readlink(self, d, name):
        return os.readlink(name, dir_fd=d)

    def open_read(self, d, name):
        """A regular file opened without following a link and without blocking on a FIFO."""
        fd = os.open(name, os.O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, dir_fd=d)
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            os.close(fd)
            raise ThroughLink(name)
        return fd

    def create(self, d, name, mode=0o600):
        return os.open(
            name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | O_NOFOLLOW | O_CLOEXEC, mode, dir_fd=d
        )

    def open_dir_child(self, d, name):
        return os.open(name, os.O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC, dir_fd=d)

    def rename(self, d1, n1, d2, n2):
        os.rename(n1, n2, src_dir_fd=d1, dst_dir_fd=d2)

    def unlink(self, d, name):
        os.unlink(name, dir_fd=d)

    def rmdir(self, d, name):
        os.rmdir(name, dir_fd=d)

    def symlink(self, target, d, name):
        os.symlink(target, name, dir_fd=d)

    def fsync_dir(self, d):
        try:
            os.fsync(d)
        except OSError:
            pass  # some file systems (FAT on macOS) refuse fsync on a folder


class PathOps:
    """Path-based operations. checked=True refuses links and reparse points segment by segment
    (Windows); checked=False follows everything (the unsafe mutant, jailed)."""

    def __init__(self, root, checked=True, jail=None, record=None):
        self.root = os.path.abspath(root)
        self.checked = checked
        self.jail = os.path.realpath(jail) if jail else None
        self.record = record
        self.root_dev = os.stat(self.root).st_dev
        self.mounts = set()

    def close(self):
        pass

    def _guard(self, path):
        if self.jail is None:
            return path
        real = os.path.realpath(path)
        if not (real == self.jail or real.startswith(self.jail + os.sep)):
            if self.record:
                with open(self.record, "a") as f:
                    f.write(json.dumps({"path": real}) + "\n")
            raise JailBreak(real)
        return path

    def _is_link(self, st):
        return stat.S_ISLNK(st.st_mode) or bool(getattr(st, "st_file_attributes", 0) & REPARSE)

    def is_mount(self, rel_dir, st):
        return st.st_dev != self.root_dev

    def open_dir(self, rel, create=False):
        path = self.root
        walked = ""
        for seg in [s for s in rel.replace("\\", "/").split("/") if s]:
            path = os.path.join(path, seg)
            walked += seg
            if self.checked:
                try:
                    st = os.lstat(path)
                except FileNotFoundError:
                    if not create:
                        raise
                    os.mkdir(path)
                    st = os.lstat(path)
                if self._is_link(st) or not stat.S_ISDIR(st.st_mode):
                    raise ThroughLink(walked)
                if st.st_dev != self.root_dev:
                    raise CrossesMount(walked)
            elif create:
                os.makedirs(self._guard(path), exist_ok=True)
            walked += "/"
        if not self.checked and not os.path.isdir(path):
            raise FileNotFoundError(path)
        return path

    def close_dir(self, d):
        pass

    def scandir(self, d):
        with os.scandir(d) as it:
            return list(it)

    def lstat(self, d, name):
        if self.checked:
            return os.lstat(os.path.join(d, name))
        return os.stat(os.path.join(d, name))

    def readlink(self, d, name):
        return os.readlink(os.path.join(d, name))

    def open_read(self, d, name):
        path = os.path.join(d, name)
        if self.checked:
            st = os.lstat(path)
            if self._is_link(st) or not stat.S_ISREG(st.st_mode):
                raise ThroughLink(name)
            fd = os.open(path, os.O_RDONLY | O_BINARY | O_NONBLOCK)
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                os.close(fd)
                raise ThroughLink(name)
            return fd
        # The mutant opens whatever the name points at, blocking on a FIFO like a naive client.
        return os.open(self._guard(path), os.O_RDONLY | O_BINARY)

    def create(self, d, name, mode=0o600):
        path = os.path.join(d, name)
        return os.open(self._guard(path), os.O_WRONLY | os.O_CREAT | os.O_EXCL | O_BINARY, mode)

    def open_dir_child(self, d, name):
        return os.path.join(d, name)

    def rename(self, d1, n1, d2, n2):
        os.replace(self._guard(os.path.join(d1, n1)), self._guard(os.path.join(d2, n2)))

    def unlink(self, d, name):
        os.unlink(self._guard(os.path.join(d, name)))

    def rmdir(self, d, name):
        os.rmdir(self._guard(os.path.join(d, name)))

    def symlink(self, target, d, name):
        os.symlink(target, self._guard(os.path.join(d, name)))

    def fsync_dir(self, d):
        pass

    def open_in_place(self, d, name):
        """The mutant's download: truncates and rewrites the existing file, through any link or
        hard link it is."""
        return os.open(self._guard(os.path.join(d, name)), os.O_WRONLY | os.O_CREAT | os.O_TRUNC | O_BINARY, 0o644)
