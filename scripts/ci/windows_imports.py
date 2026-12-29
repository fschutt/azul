#!/usr/bin/env python3
"""windows_imports.py [--flag-counts] FILE.exe [...]: are all libraries that a Windows program loads at its start those of Windows?

Windows loads the libraries of the import list before the first line of the program runs, and it looks for each one beside the program first. A
`version.dll` that a web page put into the Downloads folder is then loaded by a program that is started from there (tried on Windows Server 2025,
29 December 2026). Two things keep the file of a stranger out:

- the name stands in Windows' own list KnownDLLs: such a library always comes from the folder of Windows, on every version since Windows 10;
- the program carries the word of Microsoft's linker option /DEPENDENTLOADFLAG:0x800 ("only from System32"), which Windows 10 1607 and later follow.

This check asks for the first one and says whether the second one is there. Exit 1 names each other library and the functions that are taken from it.
They have to be got at run time (`own_imports!` and `load` in libs/system-dll), or the crate that needs them has to go. With --flag-counts the
word of the linker is enough: the apps with a window need many libraries of Windows.
"""
import struct
import sys

# HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\KnownDLLs of Windows Server 2025 (10.0.26100), read on 29 December 2026, without the
# parts for 32 bit and ARM programs. `ntdll` is there before every search.
KNOWN = {
    "advapi32", "clbcatq", "combase", "comdlg32", "coml2", "difxapi", "gdi32", "gdiplus", "imagehlp", "imm32", "kernel32", "msctf", "msvcrt",
    "normaliz", "nsi", "ntdll", "ole32", "oleaut32", "psapi", "rpcrt4", "sechost", "setupapi", "shcore", "shell32", "shlwapi", "user32", "wldap32",
    "ws2_32",
}
# Microsoft: "the system uses its copy of the known DLL (and the known DLL's dependent DLLs, if any)". These are such dependents: `combase` needs
# bcryptprimitives, and every library of the list needs kernelbase and ucrtbase.
NEEDED_BY_KNOWN = {"bcryptprimitives", "kernelbase", "ucrtbase"}
DEPENDENT_LOAD_FLAG_SYSTEM32 = 0x800


class NotAProgram(Exception):
    """The file is no Windows program, or it is cut off."""


class Program:
    """The parts of a Windows program (PE file) that this check reads."""

    def __init__(self, data):
        self.data = data
        if data[:2] != b"MZ":
            raise NotAProgram("it does not begin with MZ")
        pe = self.number("<I", 0x3C)
        if data[pe:pe + 4] != b"PE\0\0":
            raise NotAProgram("it has no PE header")
        optional = pe + 24
        magic = self.number("<H", optional)
        if magic not in (0x10B, 0x20B):
            raise NotAProgram(f"an unknown kind of program ({magic:#x})")
        self.is_64_bit = magic == 0x20B
        self.directories = optional + (112 if self.is_64_bit else 96)
        self.directory_count = self.number("<I", self.directories - 4)
        first = optional + self.number("<H", pe + 20)
        self.sections = [struct.unpack_from("<IIII", self.cut(first + 40 * k + 8, 16)) for k in range(self.number("<H", pe + 6))]

    def cut(self, at, size):
        part = self.data[at:at + size]
        if len(part) != size:
            raise NotAProgram("it is cut off")
        return part

    def number(self, kind, at):
        return struct.unpack(kind, self.cut(at, struct.calcsize(kind)))[0]

    def directory(self, index):
        """Where part `index` begins in memory, 0 when the program has none."""
        return self.number("<I", self.directories + 8 * index) if index < self.directory_count else 0

    def place(self, address):
        """The place in the file of an address in memory."""
        for size, start, raw_size, raw in self.sections:
            if start <= address < start + max(size, raw_size):
                return raw + address - start
        raise NotAProgram(f"the address {address:#x} is in no part of the file")

    def text(self, address):
        at = self.place(address)
        end = self.data.find(b"\0", at)
        if end < 0:
            raise NotAProgram("a name has no end")
        return self.data[at:end].decode("ascii", "replace")

    def functions(self, names):
        """The names in a list of functions. A function that is asked for by its number has none: `#12`."""
        width, kind = (8, "<Q") if self.is_64_bit else (4, "<I")
        found, at = [], self.place(names)
        while entry := self.number(kind, at):
            by_number = entry >> (8 * width - 1)
            found.append(f"#{entry & 0xFFFF}" if by_number else self.text((entry & 0x7FFFFFFF) + 2))
            at += width
        return found

    def imports(self):
        """The libraries that are loaded before the program begins: {name: [functions]}."""
        found, table = {}, self.directory(1)
        at = self.place(table) if table else 0
        while table:
            names, _, _, name, addresses = struct.unpack("<IIIII", self.cut(at, 20))
            if not name:
                break
            found.setdefault(self.text(name).lower(), []).extend(self.functions(names or addresses))
            at += 20
        return found

    def looks_in_system32_only(self):
        """Whether /DEPENDENTLOADFLAG:0x800 was given to the linker."""
        table = self.directory(10)
        if not table:
            return False
        at, flag = self.place(table), 0x4E if self.is_64_bit else 0x36
        return self.number("<I", at) >= flag + 2 and self.number("<H", at + flag) == DEPENDENT_LOAD_FLAG_SYSTEM32


def stem(library):
    return library.lower().removesuffix(".dll")


def is_safe(library):
    """`api-ms-win-...` is no file: Windows itself says which library stands behind such a name."""
    name = stem(library)
    return name in KNOWN or name in NEEDED_BY_KNOWN or name.startswith("api-ms-win-")


def check(path, flag_counts=False):
    """The lines about one program, and whether it is good. `flag_counts`: the word of the linker option is enough."""
    with open(path, "rb") as file:
        program = Program(file.read())
    others = {library: functions for library, functions in sorted(program.imports().items()) if not is_safe(library)}
    has_flag = program.looks_in_system32_only()
    lock = "looks for them in System32 only (/DEPENDENTLOADFLAG)" if has_flag else "has no /DEPENDENTLOADFLAG"
    if not others:
        return [f"{path}: good, every library of the import list comes from Windows; the program {lock}"], True
    if flag_counts and has_flag:
        return [f"{path}: good, the program {lock}; not in KnownDLLs: {', '.join(others)}"], True
    lines = [f"{path}: these libraries are looked for beside the program first; the program {lock}"]
    return lines + [f"  {library}: {', '.join(sorted(set(functions)))}" for library, functions in others.items()], False


def main(args):
    flag_counts = "--flag-counts" in args
    paths = [arg for arg in args if arg != "--flag-counts"]
    if not paths or any(path.startswith("-") for path in paths):
        print(__doc__)
        return 2
    good = True
    for path in paths:
        try:
            lines, is_good = check(path, flag_counts)
        except (OSError, NotAProgram) as why:
            lines, is_good = [f"{path}: could not be read: {why}"], False
        print("\n".join(lines))
        good &= is_good
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
